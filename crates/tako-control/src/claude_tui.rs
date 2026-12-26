//! claude_tui — エージェント TUI の画面状態検出とプロンプト送達確認（Issue #32 / #120）
//!
//! spawn / send のプロンプト送達を「書いて祈る」から「見て・貼って・送って・確かめる」へ
//! 変えるための部品。実 TUI（claude v2.1.198 / codex 0.144.1 / agy 1.1.0）の
//! tmux capture で採取した画面を根拠にしている。
//!
//! - **対象 TUI**（Issue #120 で codex / agy に拡張）: 検出パターンは 3 種の**和集合**で、
//!   送達フロー（PromptFlow / deliver_via_tmux）はエージェント非依存。
//!   入力欄プロンプトは claude `❯`(U+276F) / codex `›`(U+203A) / agy `>`(ASCII)。
//!   `>` はシェルの PS2 等と衝突しうるため「`>` 単独 or `> `＋内容」のみ入力欄とみなす
//! - **検出**: 画面テキスト（`visible_lines` / `capture-pane`）から TUI 状態を判定する純関数群。
//!   信頼ダイアログは選択カーソルに `❯` を含むため「`❯` があれば送信可」という旧判定は誤爆する
//! - **送達**: テキスト本体は bracketed paste で貼り付け、送信の Enter は貼り付けと分離した
//!   単独キーとして遅延送信する（一括書き込みは改行が「送信」と解釈されず入力欄に残留する）。
//!   送信後に入力欄が空へ戻ったことを検証し、残っていれば Enter を単独再送する
//! - **事前信頼**: claude の `.claude.json`（`config_json_paths` が解決。既定は
//!   `~/.claude/.claude.json`）の `projects.<cwd>.hasTrustDialogAccepted` を spawn 前に
//!   立てることで信頼ダイアログ自体を出さない。ダイアログ検出 → 承諾はそのフォールバック
//!   （codex / agy の事前信頼は `orchestrator::agent::ensure_trusted` が対応）
//!
//! 検出はヒューリスティック（TUI の文言はバージョンで変わり得る）だが、誤検知時の副作用が
//! 無害になるよう設計している: 空の入力欄への Enter は claude / codex / agy いずれも no-op
//! （3 種とも実測確認済み）。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::config_io::AgentConfigWrite;
use crate::orchestrator::agent::TrustWriteError;

// --- 画面状態の検出（純関数） ---

// --- 選択肢ダイアログ検知（#319 permission → #748 で一般化） ---

/// 選択肢ダイアログの種別（Issue #748）。
///
/// **存在判定は構造**（`tako_core::dialog`）、**種別だけが文言**という切り分けにしている。
/// 文言リストで種別が分からなくても `Select` に落ちるだけで、ダイアログとしては
/// 検知され続ける（未知のダイアログを素通りさせない = #530 の教訓）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    /// ツール実行の承認要求（Allow once / Do you want to proceed?）
    Permission,
    /// フォルダ信頼（tako が自動承諾する）
    Trust,
    /// Bypass Permissions の確認（tako が ↓ + Enter で承諾する）
    Bypass,
    /// usage limit / rate limit 到達時の対処選択
    /// （claude「What do you want to do?」/ codex「Approaching rate limits」）
    UsageLimit,
    /// plan モードの実行確認（`Would you like to proceed?`）
    PlanConfirm,
    /// auto mode の安全確認がこのセッションで使えないときの確認（#2841。
    /// `Auto mode can't check actions in this session`）。選択カーソルも番号も無く、
    /// 確定キーの案内（`Enter to stay in auto mode · shift+Tab to leave … · Esc to cancel`）の
    /// キーで答える。`ChoiceDialog::answer_keys` が選択肢ごとのキーを持つ
    AutoModeUnchecked,
    /// 人（または master・外部のフロントエンド）が打ったスラッシュコマンドが開いた
    /// Claude Code のローカルの窓（#3086。`/login`・`/model`・`/config`・`/export`・`/memory` ほか）。
    /// **AI の問いではない**: 答えるとログインが始まる・既定のモデルが替わる・設定が切り替わる。
    /// 見分けは画面の構造（[`command_window`]）で、それ以外は従来どおり `Select`
    CommandWindow,
    /// それ以外の選択（`/model` のモデル選択・`/mcp` の一覧・AskUserQuestion 等）。
    /// 打った行のエコーが画面に見えない窓（版の古い claude・背の高い窓）もここに落ちる
    Select,
}

impl DialogKind {
    /// JSON / イベント行に載せる機械可読 slug
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Trust => "trust",
            Self::Bypass => "bypass",
            Self::UsageLimit => "usage_limit",
            Self::PlanConfirm => "plan_confirm",
            Self::AutoModeUnchecked => "auto_mode_unchecked",
            Self::CommandWindow => "command_window",
            Self::Select => "select",
        }
    }

    /// [`Self::as_str`] の逆（watch が応答の JSON の `kind` から種別へ戻す。知らない slug は None）
    pub fn from_slug(slug: &str) -> Option<Self> {
        [
            Self::Permission,
            Self::Trust,
            Self::Bypass,
            Self::UsageLimit,
            Self::PlanConfirm,
            Self::AutoModeUnchecked,
            Self::CommandWindow,
            Self::Select,
        ]
        .into_iter()
        .find(|k| k.as_str() == slug)
    }

    /// master 向けの推奨アクション（worker_status / watch の JSON にそのまま載せる）
    pub fn recommended_action(self) -> &'static str {
        match self {
            // tako 自身が承諾するので master は待てばよい（勝手に respond しない）
            Self::Trust | Self::Bypass => "auto_accept",
            // 解除まで待つ選択肢を選ぶ（他の選択肢は課金・モデル変更を伴う）
            Self::UsageLimit => "respond_wait",
            // 人が開いた窓は人に任せる（#3086。語彙は watch のエラーの `needs_human` と同じ）。
            // master が自分で開いた窓なら respond で番号 / ラベルを明示すれば選べる
            Self::CommandWindow => "needs_human",
            _ => "respond",
        }
    }

    /// tako が自動で承諾する種別か（master が触ってはいけないもの）
    pub fn auto_accepted(self) -> bool {
        matches!(self, Self::Trust | Self::Bypass)
    }

    /// master へ添える案内（原因と答え方。#2841）。案内の無い種別は None。
    /// `choice_dialog.note`（worker_status / read / respond の下見）と watch の `note:` の行が同じ文を使う
    pub fn note(self) -> Option<crate::ReplyNote> {
        match self {
            Self::AutoModeUnchecked => Some(crate::ReplyNote::DialogAutoModeUnchecked),
            Self::CommandWindow => Some(crate::ReplyNote::DialogCommandWindow),
            _ => None,
        }
    }
}

/// 画面に実在する選択肢ダイアログの構造化情報（Issue #748）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceDialog {
    /// 種別（文言由来。不明なら `Select`）
    pub kind: DialogKind,
    /// ダイアログ本文（罫線の内側だけを連結したもの）
    pub title: String,
    /// 選択肢（表示順）
    pub options: Vec<tako_core::dialog::ChoiceOption>,
    /// ハイライト位置（`options` の添字）
    pub highlighted: Option<usize>,
    /// 番号キーで選べるか（false = `↑`/`↓` 移動 + Enter が必要）
    pub numbered: bool,
    /// 選択カーソルが画面に描かれているか（#1143）。
    /// **false = ダイアログがペインより高くてカーソル行が画面外**（`highlighted` も None）。
    /// 番号キーでは確定できるので respond は動く。
    /// キーの案内で答えるダイアログ（`answer_keys` が Some）では**案内の行が描かれているか**
    /// （false = ペインより高くて案内が画面外。選択肢は実測の既定の並び = #2841）
    pub cursor_visible: bool,
    /// 選択肢ごとの確定キー（#2841。`options` と同じ長さ・同じ順。キー名は
    /// `tako_core::backend::key_name_bytes` の語彙で、案内の綴りを落とせない選択肢は None）。
    /// **None = 番号キーか矢印 + Enter で答える従来の形**。Some のとき respond はそのキーを 1 つ送る
    pub answer_keys: Option<Vec<Option<String>>>,
    /// 見えている並びの外に隠れた選択肢（#3088。claude がスクロールさせて描く並び）。
    /// 隠れた選択肢は `options` に入らないので respond では選べない
    pub hidden: tako_core::dialog::HiddenOptions,
    /// 窓を開いたスラッシュコマンド（#3086。`/login` など・引数は除く）。
    /// `kind` が [`DialogKind::CommandWindow`] のときだけ Some
    pub slash_command: Option<String>,
}

impl ChoiceDialog {
    /// worker_status / read / watch が返す共通の JSON 形（形が食い違うと master の分岐が壊れる）
    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "kind": self.kind.as_str(),
            "title": self.title,
            "numbered": self.numbered,
            "highlighted": self.highlighted,
            "recommended_action": self.kind.recommended_action(),
            "auto_accepted": self.kind.auto_accepted(),
            // #1143: 狭いペインでは選択カーソルが画面外へ出る（null = 描かれていない）
            "cursor_visible": self.cursor_visible,
            // #1143 / #2302: 1 つでもラベルが `…` で切り詰められているか、説明との境目が
            // 読めないか（true なら master は**番号で** respond する）
            "labels_truncated": self.labels_truncated(),
            "options": self.options.iter().enumerate().map(|(i, o)| {
                let mut option = json!({
                    "number": o.number,
                    "label": o.label,
                    "highlighted": o.highlighted,
                    // #1143 / #2302: 元のラベルを画面から確定できない（ラベル一致で選ばない）
                    "label_truncated": o.label_truncated,
                });
                // #2841: キーの案内で答えるダイアログだけ、その選択肢を確定するキー（null = 送れない綴り）
                if let Some(keys) = &self.answer_keys {
                    option["key"] = json!(keys.get(i).cloned().flatten());
                }
                option
            }).collect::<Vec<_>>(),
            // #2841: 種別ごとの案内（原因と答え方。null = 案内の無い種別）。表示言語は組んだその場
            "note": self.kind.note().map(String::from),
            // #3088: スクロールする並びの外に隠れた選択肢（null = 隠れていない）
            "hidden_options": hidden_options_json(self.hidden),
            // #3086: 窓を開いたスラッシュコマンド（kind = command_window のときだけ。他は null）。
            // respond の応答の `command`（#319 の後方互換 = title）とは別の欄
            "slash_command": self.slash_command,
        })
    }

    /// 選択肢のラベル一覧（エラーメッセージ・後方互換の `PermissionDialog` 用）
    pub fn labels(&self) -> Vec<String> {
        self.options.iter().map(|o| o.label.clone()).collect()
    }

    /// 1 つでもラベルが切り詰められているか、説明との境目が読めないか（#1143 / #2302）
    pub fn labels_truncated(&self) -> bool {
        self.options.iter().any(|o| o.label_truncated)
    }
}

/// 画面から選択肢ダイアログを検知する（Issue #748）。
///
/// 存在判定は `tako_core::dialog::detect_choice_list`（構造）、種別は文言。
/// permission だけを見ていた `detect_permission_dialog` の一般化で、
/// usage limit の対処選択・`/model`・`/mcp`・plan 確認・AskUserQuestion を
/// **同じ形**で拾えるようにする（実採取画面は `tako_core::dialog` のテスト参照）
pub fn detect_choice_dialog(lines: &[String]) -> Option<ChoiceDialog> {
    // #2841: 選択肢の並びを持たない（キーの案内で答える）auto mode の確認を先に見る。
    // 錨は文言（見出しの行・案内の動詞）なので、並びの構造検知より先に見ても他の画面を奪わない
    if let Some(dialog) = auto_mode_unchecked_dialog(lines) {
        return Some(dialog);
    }
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let list = tako_core::dialog::detect_choice_list(&refs)?;
    let mut kind = classify_dialog(lines, &list);
    // #3086: 文言で種別の決まらなかった選択（`Select`）のうち、スラッシュコマンドが開いた窓を分ける。
    // 承認・plan 確認・上限・信頼・auto mode の確認は窓の形でも種別を変えない（先に決まっている）
    let mut slash_command = None;
    if kind == DialogKind::Select && !issue3086_legacy() {
        if let Some(window) =
            command_window(lines).filter(|w| list.cursor_row.is_none_or(|row| row > w.top_row))
        {
            kind = DialogKind::CommandWindow;
            slash_command = Some(window.command);
        }
    }
    Some(ChoiceDialog {
        kind,
        title: list.header.join(" ").trim().to_string(),
        options: list.options,
        highlighted: list.highlighted,
        numbered: list.numbered,
        cursor_visible: list.cursor_row.is_some(),
        answer_keys: None,
        hidden: list.hidden,
        slash_command,
    })
}

// --- スラッシュコマンドが開いた窓（#3086） ---

/// [`issue3086_legacy`] の env（`1` = 修正前と同じく、窓を `select`・`respond` として返し、
/// 窓の間の `keys: ["Escape"]` も断る）。検証プロセスの内側でだけ読む
pub const ISSUE3086_LEGACY_ENV: &str = "TAKO_3086_LEGACY";

/// #3086 の判定を使わず修正前へ戻すか（**門はここ 1 か所**）。検証プロセスでなければ常に偽
/// （本番の GUI・daemon・CLI では env を読まない）。値は覚えない（テストが `run_alone!` の子で
/// 切り替えられるよう、呼ぶたびに読む）
pub fn issue3086_legacy() -> bool {
    issue3086_legacy_in(tako_core::paths::is_verification_process())
}

/// [`issue3086_legacy`] の本体（門の答えを受ける。本番 = 偽で env を読まないことをテストが直に確かめる）
fn issue3086_legacy_in(verification: bool) -> bool {
    if !verification {
        return false;
    }
    matches!(
        std::env::var(ISSUE3086_LEGACY_ENV)
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1" | "true" | "on")
    )
}

/// スラッシュコマンドが開いた Claude Code のローカルの窓（#3086）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandWindow {
    /// 窓を開いたコマンド（打った行のエコーの先頭の語。`/login`。引数は除く）
    pub command: String,
    /// 窓の上端の罫線の行（`lines` の添字）
    pub top_row: usize,
}

/// 画面にスラッシュコマンドが開いたローカルの窓が出ているかを、画面の構造だけで見る（#3086）。
///
/// **窓の検知はこの 1 実装**（選択肢として読める窓の種別 = [`detect_choice_dialog`] と、
/// 選択肢として読めない窓の間の送信 = #3087 の両方がここを通す）。Claude Code 2.1.323 の写し
/// （`/login`・`/model`・`/config`・`/export`・`/memory`・`/hooks`・`/permissions`・`/resume`・
/// `/effort`・`/add-dir`・`/ide`・`/usage`）で成り立つ形:
///
/// ```text
/// ❯ /login                         ← 0 桁目の打った行のエコー（罫線に挟まれた入力欄ではない）
///                                  ← 空行
/// ───────────────────────────────  ← 0 桁目の全幅の罫線（窓の上端）
///   Login
///   ❯ 1. Claude account with subscription · …
///   Esc to cancel                  ← 窓の下に入力欄が無い
/// ```
///
/// 画面で**最も下の** 0 桁目の `❯` の行を見るので、窓が閉じて入力欄（`❯`）が戻った画面・
/// 入力欄に `/login` と打っただけの画面（罫線に挟まれている）・補完の一覧は窓にならない。
/// AI の問い（AskUserQuestion）の形（見出しの `☐` / `☒`・`Type something.`・`Chat about this`）と、
/// 文言で種別の決まるダイアログ（承認・plan の確認・上限・信頼・Bypass・auto mode の確認 =
/// [`classify_dialog`] が `Select` 以外を返すもの）も窓にしない（スキルのコマンドの直後に AI が問うた・
/// 承認を求めた画面を窓と読まない）。
///
/// 見えないもの: 背の高い窓でエコーが画面の上へ流れた形（`/theme`・`/status`・`/plugin`）と、
/// 窓の上にエコーを描かない古い claude（2.1.220 / 2.1.258 の `/model`・`/mcp`）は None。
/// codex（`›`）・agy（`>`）の窓は写しが無いので見ない
pub fn command_window(lines: &[String]) -> Option<CommandWindow> {
    let end = lines.iter().rposition(|l| !l.trim().is_empty())? + 1;
    // 画面で最も下の 0 桁目の `❯`（入力欄か、会話に残った発話のエコー）
    let echo_row = lines[..end].iter().rposition(|l| l.starts_with('❯'))?;
    let command = slash_command_of(lines[echo_row].strip_prefix('❯')?)?;
    // 罫線に挟まれていれば入力欄（`/login` と打っただけで送っていない）
    if framed_prompt_at(lines, echo_row) {
        return None;
    }
    // エコーの続き（長い引数の折り返し = 字下げした行）→ 空行 → 0 桁目の全幅の罫線
    let mut row = echo_row + 1;
    while row < end && lines[row].starts_with("  ") && !lines[row].contains('⎿') {
        row += 1;
    }
    let blank_start = row;
    while row < end && lines[row].trim().is_empty() {
        row += 1;
    }
    if row == blank_start || row >= end || !is_window_top_rule(&lines[row]) {
        return None;
    }
    let top_row = row;
    let body = &lines[top_row + 1..end];
    if body.iter().all(|l| l.trim().is_empty()) || looks_like_ask_user_question(body) {
        return None;
    }
    // AI のターンとアプリの確認（承認・plan の確認・上限・信頼・Bypass・auto mode の確認）は、
    // スキルのコマンドの直後に出てエコーの下に描かれても窓ではない。種別は [`classify_dialog`] の 1 実装
    if auto_mode_unchecked_dialog(lines).is_some() {
        return None;
    }
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    if tako_core::dialog::detect_choice_list(&refs)
        .is_some_and(|list| classify_dialog(lines, &list) != DialogKind::Select)
    {
        return None;
    }
    Some(CommandWindow { command, top_row })
}

/// エコーの中身（`❯` の後ろ）がスラッシュコマンドならその名前（`/login`）
fn slash_command_of(content: &str) -> Option<String> {
    let token = content.split_whitespace().next()?;
    let name = token.strip_prefix('/')?;
    let valid = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'));
    valid.then(|| token.to_string())
}

/// 窓の上端の罫線か（0 桁目から始まる横線だけの行。字下げした罫線 = plan の確認の枠などは採らない）。
/// 定義は入力欄の行を選ぶ 1 実装（`tako_core::screen::find_prompt_row`。#3087）と共有する
fn is_window_top_rule(line: &str) -> bool {
    tako_core::screen::is_window_top_rule(line)
}

// --- 窓の間の送信（#3087） ---

/// 送達フロー・器越しの送達が、貼り付けも Enter も送らずに待つ画面（#3087）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendBlock {
    /// スラッシュコマンドの窓が開いている（[`command_window`] の 1 実装。`command` は開いたコマンド）
    CommandWindow { command: String },
    /// 窓のカーソル行（字下げした `❯`）や窓の上のエコーだけが見え、入力欄が隠れている
    /// （エコーが画面の上へ流れた背の高い `/theme`・`/plugin` = 窓の検知に載らない形。
    /// [`tako_core::screen::PromptRow::Hidden`]）
    HiddenInput,
}

impl SendBlock {
    /// 窓を開いたコマンド（分かるときだけ）
    pub fn command(&self) -> Option<&str> {
        match self {
            Self::CommandWindow { command } => Some(command),
            Self::HiddenInput => None,
        }
    }
}

/// いまの画面へ字も Enter も送ってはいけないか（#3087。送達フロー = tako-app の `WaitPromptReady` と
/// 器越しの [`deliver_via_tmux`] がこの 1 実装を通す）。
///
/// 見るのは Claude Code の記号 `❯` だけ（codex `›` / agy `>` のローカルの窓は写しが無いので今のまま。
/// ASCII の `>` を含めると less / vim に描かれた引用の行 `  > …` を窓のカーソル行と読む）。
/// 選択肢ダイアログ（`is_choice_dialog`）の扱いは呼び手のまま（#530 / #748）で、ここは見ない
pub fn send_block(lines: &[String]) -> Option<SendBlock> {
    if tako_core::screen::issue3087_legacy() {
        return None;
    }
    if let Some(window) = command_window(lines) {
        return Some(SendBlock::CommandWindow {
            command: window.command,
        });
    }
    match tako_core::screen::find_prompt_row(lines, |t| t.starts_with('❯')) {
        tako_core::screen::PromptRow::Hidden => Some(SendBlock::HiddenInput),
        tako_core::screen::PromptRow::Input(_) | tako_core::screen::PromptRow::Absent => None,
    }
}

/// 入力欄の読めない画面へ、汎用の送信（`await_prompt` でない改行つきの送信）が時間を置いて
/// 貼ってよいか（#3087。tako-app の送達フローの 1 か所が呼ぶ）。
///
/// 汎用の送信は「claude TUI でなくても 2 秒待って貼る」（器のペインのシェル・vim などの全画面 TUI
/// への送信。器のクライアントは代替画面に居るのでシェルでもこの経路に乗る）。**Claude Code のペインと
/// 分かっているとき**（`claude_pane` = 直前の走査で claude が見えた）だけ貼らない: 入力欄が読めない
/// Claude Code の画面は窓（記号も字も見えない `/status` を含む）か起動途中で、貼った字は窓へ入る。
/// 入力欄を描けない短いペイン（`short_pane`）は窓と見分けられないので今までどおり貼る（#1940）。
/// 分からないペイン（走査の前・claude 以外）は今までどおり
pub fn blind_paste_allowed(claude_pane: bool, short_pane: bool) -> bool {
    tako_core::screen::issue3087_legacy() || !claude_pane || short_pane
}

/// AskUserQuestion の形か（見出しのタブの `☐` / `☒`・自由入力の選択肢・「Chat about this」）
fn looks_like_ask_user_question(body: &[String]) -> bool {
    let header = body.iter().find(|l| !l.trim().is_empty());
    header.is_some_and(|l| l.contains('☐') || l.contains('☒'))
        || body.iter().any(|l| {
            let t = l.trim();
            t.ends_with("Type something.") || t.ends_with("Chat about this")
        })
}

/// `choice_dialog.hidden_options` の形（#3088）。隠れていなければ null、隠れていれば
/// `{"above": A, "below": B}`。各側は 0 = 隠れていない・正の数 = 隠れた数・null = 隠れているが
/// 数は画面から読めない（窓の端の矢印だけ）
pub fn hidden_options_json(hidden: tako_core::dialog::HiddenOptions) -> serde_json::Value {
    use tako_core::dialog::HiddenCount;
    if !hidden.any() {
        return serde_json::Value::Null;
    }
    let side = |count: HiddenCount| match count {
        HiddenCount::None => json!(0),
        HiddenCount::Known(n) => json!(n),
        HiddenCount::Unknown => serde_json::Value::Null,
    };
    json!({ "above": side(hidden.above), "below": side(hidden.below) })
}

/// auto mode の確認の見出しの行（#2841。claude 2.1.319 / 2.1.322 の実採取。trim して**完全一致**）。
///
/// 同じ文で始まる行がほかに 2 つある: 答えた後に会話へ残る `⏺ Auto mode can't check actions in this
/// session. Its safety check …`（記号つき・句点で続く）と、auto mode に留まった後の操作ごとの承認
/// ダイアログの `Auto mode can't check actions in this session, so this one needs your approval`
/// （kind=permission で並びの検知が拾う）。どちらも完全一致しないので、見出しだけを錨にできる
pub const AUTO_MODE_UNCHECKED_TITLE: &str = "Auto mode can't check actions in this session";

/// auto mode の確認の確定キーの案内に必ず入る動詞（`Enter to stay in auto mode · …`）
const AUTO_MODE_UNCHECKED_STAY: &str = "stay in auto mode";

/// 案内の行にだけ現れる字面（本文の `You can stay in auto mode …` には `to` が付かない）
const AUTO_MODE_UNCHECKED_HINT_MARK: &str = "to stay in auto mode";

/// 案内の行が画面外のとき（ダイアログがペインより高い = 80 桁 × 16 行で実測）に使う選択肢の並び。
/// claude 2.1.322 の実測（案内 `Enter to stay in auto mode · shift+Tab to leave for accept edits mode
/// and stop · Esc to cancel`。偽の Messages API で 110 / 80 / 60 桁を採った）。案内が見えていれば
/// **画面の案内が正**で、こちらは使わない
const AUTO_MODE_UNCHECKED_MEASURED: [(&str, &str); 3] = [
    ("Enter", "stay in auto mode"),
    ("shift+Tab", "leave for accept edits mode and stop"),
    ("Esc", "cancel"),
];

/// `TAKO_2841_LEGACY=1` で #2841 前（auto mode の確認を検知しない）へ戻す（A/B 用）
fn legacy_2841() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_2841_LEGACY").is_ok_and(|v| v == "1"))
}

/// auto mode の安全確認が使えないときの確認を検知する（#2841）。
///
/// claude 2.1.319 / 2.1.322 は auto mode の安全確認（サーバー側の分類器）がこのセッションで
/// 届かないと、確認が要る最初の操作で次の画面を出して入力欄を奪う（偽の Messages API =
/// `ANTHROPIC_BASE_URL` のゲートウェイ経由で再現。実採取は tests/fixtures/issue2841-*）:
///
/// ```text
/// ──────────────────────────────────────────────
///   Auto mode can't check actions in this session
///
///   Auto mode's safety check runs on the server. Your requests go through
///   127.0.0.1:51034, and the check isn't getting through.
///   …（auto mode に留まる / accept edits へ移る の説明）…
///
///   Enter to stay in auto mode · shift+Tab to leave for accept edits mode and stop · Esc to cancel
/// ```
///
/// 選択カーソルも番号も無いので並びの構造検知（`tako_core::dialog`）には載らない（入力欄も
/// 無いので、修正前は状態照会が waiting へ上がらず watch も `WORKER_DIALOG` を出せなかった）。
/// 錨は 2 つで、どちらか 1 つあればよい:
///
/// - 見出しの行（[`AUTO_MODE_UNCHECKED_TITLE`] と完全一致）の**真上が罫線**（ダイアログの箱の上端）
/// - 下端の段落（最後の空行より下）が `stay in auto mode` を含む確定キーの案内
///
/// 錨より下に入力欄（プロンプト行）が描かれていれば採らない（答えた後・会話の本文）。
/// 選択肢は案内の行から読む（[`tako_core::dialog::parse_key_hint_choices`]）。ペインより高くて
/// 案内が画面外なら（見出しだけ見える）実測の並び [`AUTO_MODE_UNCHECKED_MEASURED`] を使い、
/// `cursor_visible: false` で申告する。既定の答え（Enter で確定するもの）を `highlighted` にする
fn auto_mode_unchecked_dialog(lines: &[String]) -> Option<ChoiceDialog> {
    if legacy_2841() {
        return None;
    }
    let end = lines.iter().rposition(|l| !l.trim().is_empty())? + 1;
    let title_row = lines[..end]
        .iter()
        .rposition(|l| l.trim() == AUTO_MODE_UNCHECKED_TITLE)
        .filter(|&row| row > 0 && tako_core::dialog::is_rule_line(&lines[row - 1]));
    // 下端の段落 = 最後の空行より下（狭いペインで折り返された案内は空白でつないで読む）
    let hint_start = lines[..end]
        .iter()
        .rposition(|l| l.trim().is_empty())
        .map_or(0, |row| row + 1);
    let hint_text = lines[hint_start..end]
        .iter()
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join(" ");
    let hint = tako_core::dialog::parse_key_hint_choices(&hint_text)
        .filter(|choices| choices.iter().any(|c| c.action == AUTO_MODE_UNCHECKED_STAY));
    let anchor = match (title_row, hint.is_some()) {
        (Some(row), _) => row,
        (None, true) => hint_start,
        (None, false) => return None,
    };
    // 見出しだけで採るのは**案内が画面の下へ切れている**ときだけ。案内の文が見出しより下に描かれて
    // いるのに下端の段落が案内でなければ、ダイアログの後ろに何かが続いている（確認の表示中に claude が
    // 終わってシェルへ戻った画面の残り等。シェルのプロンプトは入力欄の記号ではないので下の検査を抜ける）
    if hint.is_none()
        && lines[anchor..end]
            .iter()
            .any(|l| l.contains(AUTO_MODE_UNCHECKED_HINT_MARK))
    {
        return None;
    }
    // 錨より下に入力欄があれば、それは答えた後の会話（ダイアログは入力欄を奪う）
    if lines[anchor..end]
        .iter()
        .any(|l| prompt_content(l).is_some())
    {
        return None;
    }
    let cursor_visible = hint.is_some();
    let choices: Vec<(String, Option<String>)> = match hint {
        Some(choices) => choices.into_iter().map(|c| (c.action, c.key)).collect(),
        None => AUTO_MODE_UNCHECKED_MEASURED
            .iter()
            .map(|(key, action)| (action.to_string(), tako_core::dialog::hint_key_name(key)))
            .collect(),
    };
    // 既定の答え = Enter で確定する選択肢
    let highlighted = choices
        .iter()
        .position(|(_, key)| key.as_deref() == Some("Enter"));
    let options = choices
        .iter()
        .enumerate()
        .map(|(i, (label, _))| tako_core::dialog::ChoiceOption {
            number: None,
            label: label.clone(),
            highlighted: Some(i) == highlighted,
            label_truncated: false,
        })
        .collect();
    Some(ChoiceDialog {
        kind: DialogKind::AutoModeUnchecked,
        title: auto_mode_unchecked_title(lines, title_row, hint_start),
        options,
        highlighted,
        numbered: false,
        cursor_visible,
        answer_keys: Some(choices.into_iter().map(|(_, key)| key).collect()),
        hidden: tako_core::dialog::HiddenOptions::default(),
        slash_command: None,
    })
}

/// auto mode の確認の本文のうち master に要る部分 = 見出しと、その次の段落（原因。#2841）。
///
/// 原因の段落は理由ごとに変わる（ゲートウェイ経由 / 実験的 beta の無効化 / 組織の方針 /
/// サーバー側の停止 など。2.1.322 のバイナリ内の文）ので画面から写す。続く「留まる / 移る」の
/// 説明は `note`（[`DialogKind::note`]）が答え方として持つので載せない。見出しが画面外なら見出しの文だけ
fn auto_mode_unchecked_title(
    lines: &[String],
    title_row: Option<usize>,
    hint_start: usize,
) -> String {
    let Some(row) = title_row else {
        return AUTO_MODE_UNCHECKED_TITLE.to_string();
    };
    let cause: Vec<&str> = lines[row + 1..hint_start.max(row + 1)]
        .iter()
        .map(|l| l.trim())
        .skip_while(|l| l.is_empty())
        .take_while(|l| !l.is_empty())
        .collect();
    match cause.is_empty() {
        true => AUTO_MODE_UNCHECKED_TITLE.to_string(),
        false => format!("{AUTO_MODE_UNCHECKED_TITLE} {}", cause.join(" ")),
    }
}

/// ダイアログの種別を文言で分類する。判定順は「復帰手段が特殊なものから」
fn classify_dialog(lines: &[String], list: &tako_core::dialog::ChoiceList) -> DialogKind {
    if is_trust_dialog(lines) {
        return DialogKind::Trust;
    }
    if is_bypass_dialog(lines) {
        return DialogKind::Bypass;
    }
    // usage limit の対処選択。文言は claude v2.1.220 のバイナリ内文字列
    // （「What do you want to do?」「Stop and wait for limit to reset」
    // 「Wait for limit to reset」）と codex の実採取（「Approaching rate limits」）由来
    let limit_option = list
        .options
        .iter()
        .any(|o| o.label.to_lowercase().contains("wait for limit to reset"));
    let limit_title = list
        .header
        .iter()
        .any(|h| h.contains("What do you want to do?"))
        && lines.iter().any(|l| l.contains("limit"));
    // 狭いペインでは見出しも選択肢も claude 自身が折り返すので、物理行で外れたら
    // 結合した論理行でも見る（#1123）。**選択肢の構造そのもの**（`tako_core::dialog`）を
    // 狭幅で読み直すのは別の話なので、ここでは種別の手がかりだけを広げる
    let limit_wrapped = !limit_option
        && !limit_title
        && tako_core::limit_resume::unwrap_wrapped_lines(lines)
            .iter()
            .any(|l| {
                l.contains("Approaching rate limits")
                    || l.to_lowercase().contains("wait for limit to reset")
                    || (l.contains("What do you want to do?") && l.contains("limit"))
            });
    if lines.iter().any(|l| l.contains("Approaching rate limits"))
        || limit_option
        || limit_title
        || limit_wrapped
    {
        return DialogKind::UsageLimit;
    }
    if lines.iter().any(|l| {
        l.contains("Allow once")
            || l.contains("Allow for this session")
            || l.contains("Always allow")
            || l.contains("Do you want to proceed?")
    }) {
        return DialogKind::Permission;
    }
    // plan モードの実行確認（実採取: 「Claude has written up a plan and is ready to
    // execute. Would you like to proceed?」）
    if lines
        .iter()
        .any(|l| l.contains("ready to execute") || l.contains("Would you like to proceed?"))
    {
        return DialogKind::PlanConfirm;
    }
    DialogKind::Select
}

/// Claude Code / codex / agy の permission ダイアログ（ツール実行の承認要求）の構造化情報
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionDialog {
    /// 承認を求めている操作の説明（画面から抽出した要約行）
    pub command: String,
    /// 選択肢のリスト（表示順。番号は含まず、テキスト部分のみ）
    pub options: Vec<String>,
    /// 現在ハイライトされている選択肢のインデックス（0-based。`❯` / `>` マーカー位置）
    pub highlighted: Option<usize>,
}

/// 画面から permission ダイアログを検知し、構造化情報を返す。
///
/// 検知パターン（実採取画面由来。claude v2.x / codex 0.x / agy 1.x）:
/// - 「Allow once」または「Allow for this session」を含む選択肢行
/// - agy の「Do you want to proceed?」+ 選択肢
/// - **ダイアログが入力欄を奪っていること**（`is_choice_dialog`。#577）
/// - 信頼ダイアログ（`is_trust_dialog`）は除外（別経路で自動承諾済み）
/// - rate limit ダイアログ（`Approaching rate limits`）は除外（#157 で WORKER_ERROR）
///
/// **「実在検査」であることが本関数の契約**（#577）。worker の停止種別を
/// question から permission へ格上げする根拠になるため、文言だけで判定すると
/// エージェントが本文に書いた「Do you want to proceed? / 1. はい / 2. いいえ」を
/// ダイアログと誤認し、`WORKER_IDLE` が永久に出なくなる（#571 と同じ不検知）。
/// そこで「画面最下部のプロンプト行が選択カーソル」= 入力欄がダイアログに
/// 奪われている状態を必要条件にする。生成中・通常応答中は入力欄が最下部に
/// 見えている（claude は busy 中も入力を受け付ける）ので構造で切り分けられる
pub fn detect_permission_dialog(lines: &[String]) -> Option<PermissionDialog> {
    let dialog = detect_choice_dialog(lines)?;
    if dialog.kind != DialogKind::Permission {
        // trust / bypass は別経路で自動承諾、usage limit は #157 の WORKER_ERROR、
        // その他の選択は #748 の `choice_dialog` が扱う
        return None;
    }
    Some(PermissionDialog {
        command: dialog.title.clone(),
        options: dialog.labels(),
        highlighted: dialog.highlighted,
    })
}

/// 選択ダイアログが表示されているか（Issue #530 → #748 で番号なしも対象）。
///
/// **文言ではなく構造で判定する**のが要点。`is_trust_dialog` / `is_bypass_dialog` は
/// 既知の文言に依存するため、未知のダイアログを素通りさせる。実際 `CLAUDE_CONFIG_DIR`
/// を切り替えた初回起動では claude がテーマ選択（`❯ 2. Dark mode ✔`）とログイン方法選択
/// （`❯ 1. Claude account with subscription …`）を出し、これらの選択カーソル行が
/// 入力欄（`❯`）と同じ字面のため `input_line` が「入力欄あり」と誤認していた。
/// その結果プロンプトがダイアログに食われて消え、後段の「入力欄が空 = 送信成功」判定が
/// 偽陽性になる（#530 の根因）。
///
/// 判定の実装は `tako_core::dialog`（番号つき / 番号なしの 2 経路）に 1 本化してある。
/// **入力欄判定・送達フロー・worker 状態がすべて同じ関数を通る**のが要点で、
/// 片方だけ古い判定を使っていると `/mcp` の一覧行が入力欄に見える（#748 の観測 1）
pub fn is_choice_dialog(lines: &[String]) -> bool {
    // #2841: 並びを持たない auto mode の確認も入力欄を奪うダイアログ（`detect_choice_dialog` と同値に保つ）
    if auto_mode_unchecked_dialog(lines).is_some() {
        return true;
    }
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    tako_core::dialog::is_choice_dialog(&refs)
}

/// claude TUI の画面状態
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeScreen {
    /// 信頼確認ダイアログ表示中（キー入力はダイアログに食われる。プロンプト送信不可）
    TrustDialog,
    /// 番号付き選択ダイアログ表示中（テーマ選択・ログイン方法選択等。Issue #530）。
    /// 信頼ダイアログと同様にキー入力を食うのでプロンプト送信不可。ただし内容が
    /// 不明なため自動承諾はしない（勝手に選択を確定させると意図しない設定が入る）
    ChoiceDialog,
    /// 入力欄（❯）が空で送信可能
    Ready,
    /// 入力欄にテキストが残っている（Enter が「送信」と解釈されなかった等）
    InputPending,
    /// 応答生成中に見える（入力欄が見えない場合のみ。入力欄が見えていれば claude は
    /// busy 中でも入力を受け付ける = Ready / InputPending を優先する）
    Busy,
    /// claude TUI と判定できない（シェル・別 TUI・起動前）
    Unknown,
}

/// 画面から claude TUI の状態を判定する
pub fn detect(lines: &[String]) -> ClaudeScreen {
    if is_trust_dialog(lines) {
        return ClaudeScreen::TrustDialog;
    }
    if is_choice_dialog(lines) {
        return ClaudeScreen::ChoiceDialog;
    }
    match input_line(lines) {
        Some(content) if input_content_is_empty(content) => ClaudeScreen::Ready,
        Some(_) => ClaudeScreen::InputPending,
        None if is_busy(lines) => ClaudeScreen::Busy,
        None => ClaudeScreen::Unknown,
    }
}

/// 信頼確認ダイアログが表示されているか。
/// claude（v2.1.198: 「❯ 1. Yes, I trust this folder」）・旧文言
/// （"Do you trust the files in this folder?"）に加え、codex
/// （"Do you trust the contents of this directory?"）と agy
/// （"Do you trust the contents of this project?"）を拾う（Issue #120）。
/// いずれも承諾候補が選択済みで Enter 承諾できる。
/// 誤検知して Enter を送っても、通常画面の空入力欄では no-op なので無害。
/// agy の**許可**ダイアログ（"Do you want to proceed?"）はここに含めない
/// （コマンド実行の自動承諾はしない。skip_permissions opt-in か master の対応に委ねる）
pub fn is_trust_dialog(lines: &[String]) -> bool {
    lines.iter().any(|l| {
        l.contains("trust this folder")
            || l.contains("trust the files")
            || l.contains("trust the contents")
    })
}

/// Bypass Permissions 確認ダイアログが表示されているか（Issue #407）。
/// `claude --dangerously-skip-permissions` の初回起動で表示される:
/// ```text
/// WARNING: Claude Code running in Bypass Permissions mode
/// ...
/// ❯ 1. No, exit
///   2. Yes, I accept
/// ```
/// 既定選択が「No, exit」のため、信頼ダイアログと異なり Enter だけでは突破できず、
/// 「↓ + Enter」で「Yes, I accept」を確定する必要がある
pub fn is_bypass_dialog(lines: &[String]) -> bool {
    lines
        .iter()
        .any(|l| l.contains("Bypass Permissions mode") || l.contains("Bypass permissions mode"))
        && lines.iter().any(|l| l.contains("Yes, I accept"))
}

// --- 自動承諾（信頼 / Bypass ダイアログ）の 1 手（Issue #1236） ---

/// 自動承諾で Enter を送る上限（#1236 以前から 3。承諾しても消えないダイアログを
/// 無限に叩かないための予算）
pub const AUTO_ACCEPT_CONFIRMS: u32 = 3;

/// 自動承諾でカーソル移動を送る上限（#1236）。実採取の信頼 / Bypass ダイアログは
/// 2〜4 択なので 1 手で足りるが、キーを飲まれた場合の読み直しぶんを見込む
pub const AUTO_ACCEPT_MOVES: u32 = 6;

/// 自動承諾で送る「次の 1 手」（#1236）。
///
/// 旧実装は**素の Enter を送るだけ**だった。番号つきの旧ダイアログは既定が
/// `❯ 1. Yes, I trust this folder` なのでそれで承諾できていたが、claude 2.x の
/// 番号なしダイアログは**既定が `No, exit`** なので Enter は拒否側を確定し、
/// claude が終了してプロンプトがシェルへ流れる（worker が黙って死ぬ）。
///
/// そこで respond（`dispatch::respond_via` の番号なし経路）と**同じ規則**にする:
/// ハイライトを読む → 承諾側でなければ矢印で動かす → **承諾側に乗ったことを
/// 確認してから** Enter。移動の判断は [`tako_core::dialog::confirm_step`] の 1 実装
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptStep {
    /// ハイライトを承諾側へ動かす（送ったら画面を採り直して読み直す）
    Move {
        /// `"Down"` / `"Up"`
        key: &'static str,
        /// 送る回数
        steps: usize,
    },
    /// ハイライトが承諾側に乗っている = Enter で確定してよい
    Confirm,
    /// 承諾側を特定できない = **何も送らない**（理由コードは診断ログへ）
    Blocked(&'static str),
}

/// 承諾側の選択肢の添字を返す（#1236）。
///
/// 判定はラベルの字面（`Yes, I trust this folder` / `Yes, continue` /
/// `Yes, proceed` / `Yes, I accept` = 実採取の 4 種はすべて `Yes` 始まり）。
/// **一意でなければ None**（`Yes, and always allow …` が並ぶ許可ダイアログのような
/// 形で「どれか」を勝手に確定しないため。そもそも許可ダイアログは
/// [`is_trust_dialog`] に一致しないので自動承諾の対象外）
fn accept_option_index(options: &[tako_core::dialog::ChoiceOption]) -> Option<usize> {
    let mut found = None;
    for (i, o) in options.iter().enumerate() {
        let label = o.label.trim().to_lowercase();
        // `yes` 単独 / `yes,` / `yes ` のみを承諾側とみなす（`yesterday` 等を除く）
        let accepts = label == "yes"
            || label.starts_with("yes,")
            || label.starts_with("yes ")
            || label.starts_with("yes:");
        if accepts {
            if found.is_some() {
                return None; // 複数一致 = どれが承諾側か決められない
            }
            found = Some(i);
        }
    }
    found
}

/// 信頼 / Bypass ダイアログを**承諾側で確定する**ための次の 1 手を決める（#1236）。
///
/// 呼び出し側は `Move` を送ったら画面を採り直して**もう一度呼ぶ**。
/// `Confirm` が返るのは承諾側にハイライトが乗っていることを画面で確認できたときだけで、
/// `Blocked` のあいだは Enter を送らない（上限回数まで待って諦める）。
///
/// 送達フローの tick（tako-app）と器越しのループ（[`deliver_via_tmux`]）が
/// この 1 実装を共有する
pub fn accept_step(lines: &[String]) -> AcceptStep {
    accept_step_with(lines, legacy_auto_accept())
}

/// [`accept_step`] の本体（A/B のフラグを引数で受ける版。テストは env を触らない）。
///
/// `legacy = true` は **#1236 前の挙動**（ハイライトを見ずに素の Enter）
pub fn accept_step_with(lines: &[String], legacy: bool) -> AcceptStep {
    if legacy {
        return AcceptStep::Confirm;
    }
    let Some(dialog) = detect_choice_dialog(lines) else {
        // 文言は信頼ダイアログだが選択肢の構造が読めない（描画途中・未知の形）。
        // ここで Enter を送ると既定が拒否側の画面でエージェントを終了させる
        return AcceptStep::Blocked("no_choice_list");
    };
    if !dialog.kind.auto_accepted() {
        return AcceptStep::Blocked("not_auto_accepted");
    }
    let Some(target) = accept_option_index(&dialog.options) else {
        return AcceptStep::Blocked("no_accept_option");
    };
    match tako_core::dialog::confirm_step(dialog.options.len(), dialog.highlighted, target) {
        tako_core::dialog::ConfirmStep::Confirm => AcceptStep::Confirm,
        tako_core::dialog::ConfirmStep::Move { key, steps } => AcceptStep::Move { key, steps },
        tako_core::dialog::ConfirmStep::Blocked(b) => AcceptStep::Blocked(b.as_str()),
    }
}

/// `TAKO_1236_LEGACY=1` で **#1236 前の自動承諾**（ハイライトを見ずに素の Enter）へ戻す。
/// 同一バイナリで A/B を取る入口
fn legacy_auto_accept() -> bool {
    std::env::var_os("TAKO_1236_LEGACY").is_some()
}

/// 入力欄の内容を返す。会話ログの送信済みメッセージも同じプロンプト文字で始まるため、
/// 入力欄 = **画面の一番下にある**プロンプト行とみなし、プロンプト文字以降を trim して返す。
/// プロンプト文字は claude `❯` / codex `›` / agy `>` の和集合（Issue #120）。
/// ASCII の `>` はシェルの PS2・リダイレクト・引用と衝突しうるため
/// 「`>` 単独 or `> `＋内容」の形のみ入力欄とみなす。
/// プロンプト行が無ければ None（エージェント TUI ではない）。
///
/// 番号付き選択ダイアログ（`is_choice_dialog`）の選択カーソルは同じ字面だが
/// 入力欄ではないため None を返す（Issue #530。ここを Some で返していたため
/// プロンプトがダイアログに食われていた）。
///
/// どの行が入力欄かは `tako_core::screen::find_prompt_row` の 1 実装（#3087。read の
/// `input_status` と同じ行を指す）: 字下げした記号（スラッシュコマンドの窓のカーソル行
/// `  ❯ All events`）と、窓の上に残った打った行のエコー `❯ /hooks` は入力欄ではない（None）。
/// 修正前はそれらを入力欄と読み、送達フローが窓へ本文と Enter を打ち込んでいた
pub fn input_line(lines: &[String]) -> Option<&str> {
    if is_choice_dialog(lines) {
        return None;
    }
    if tako_core::screen::issue3087_legacy() {
        return bottom_prompt_content(lines);
    }
    let at = input_prompt_row(lines).input()?;
    prompt_content(&lines[at])
}

/// 入力欄の行（記号は claude `❯` / codex `›` / agy `>` の和集合。#3087 の 1 実装へ渡す）
fn input_prompt_row<S: AsRef<str>>(lines: &[S]) -> tako_core::screen::PromptRow {
    tako_core::screen::find_prompt_row(lines, |t| prompt_content(t).is_some())
}

/// 画面最下部のプロンプト記号行の内容（選択ダイアログのガード無し。内部用）
fn bottom_prompt_content(lines: &[String]) -> Option<&str> {
    lines.iter().rev().find_map(|l| prompt_content(l))
}

/// 1 行がエージェント TUI の入力欄（プロンプト行）ならその内容を返す
fn prompt_content(line: &str) -> Option<&str> {
    let t = line.trim_start();
    t.strip_prefix('❯')
        .or_else(|| t.strip_prefix('›'))
        .or_else(|| match t.strip_prefix('>') {
            Some(rest) if rest.is_empty() || rest.starts_with(' ') => Some(rest),
            _ => None,
        })
        .map(str::trim)
}

/// claude がメッセージキューの滞留時に入力欄へ出すヒント（#572）。
/// claude v2.1.220 のバイナリ内文字列および実採取画面の両方で確認済み
pub const QUEUED_MESSAGES_HINT: &str = "Press up to edit queued messages";

/// 入力欄に **ユーザー入力の代わりに** 表示されるプレースホルダの先頭（実採取画面より）。
///
/// claude はこれらを **dim（`ESC[2m`）** で描画する = ユーザーが打った文字ではない。
/// ここに載っていないプレースホルダを「残留テキスト」と誤認すると、Enter 単独送達
/// （#95）が永久に空振りし、送達検証も偽陰性になる（#572 の master の観測がこれ）
const INPUT_PLACEHOLDERS: &[&str] = &[
    // 空欄時の使用例（`Try "fix the build"` 等）
    "Try \"",
    // キューに未送信メッセージがある（#572）
    QUEUED_MESSAGES_HINT,
];

/// 入力欄の内容が「空」か。空の入力欄は `❯ ` 単独、または dim のプレースホルダ付きで
/// 描画される（実画面採取より）。
/// Enter 単独送達（Issue #95）の残留判定にも使うため公開
pub fn input_content_is_empty(content: &str) -> bool {
    content.is_empty() || is_input_placeholder(content)
}

/// 入力欄の内容が claude のプレースホルダ（ユーザー入力ではない）か（#572）
pub fn is_input_placeholder(content: &str) -> bool {
    INPUT_PLACEHOLDERS.iter().any(|p| content.starts_with(p))
}

/// claude のメッセージキューに **未送信のまま滞留した** メッセージがあるか（#572）。
///
/// busy 中に打った指示は claude のキューへ入り、通常はターン終了時に送信される。
/// ところがターン終了の直前に入ったものはドレインされずキューに残り、以後 Enter を
/// 何回送っても送信されない（入力欄自体は空なので Enter は no-op）。
/// この状態で claude は入力欄に `QUEUED_MESSAGES_HINT` を出すので、それを根拠に検知する。
///
/// 判定は「画面最下部のプロンプト行の内容がヒント文言」= 入力欄が空でキューが非空。
/// ユーザーが何か打ち始めるとヒントは消えるため、**滞留していても検知できない状態**は
/// 「ユーザーが今まさに入力中」= 触ってはいけない状態と一致する（自動復旧の安全弁）
pub fn queued_messages_pending(lines: &[String]) -> bool {
    bottom_prompt_content(lines).is_some_and(|c| c.starts_with(QUEUED_MESSAGES_HINT))
}

/// 画面が「もう動いていない」と言えるか（#572）。
///
/// `is_busy` はスピナー行の文言に依存するため、生成中でもその行が画面外・別表示に
/// なっていると false を返す（実測: 実 claude の 120 行リスト生成中に false）。
/// キュー救出のように **誤って割り込むと壊れる** 判定では、文言ではなく
/// **画面が一定時間まったく変化していないこと** を主たる根拠にする
pub fn screen_settled(before: &[String], after: &[String]) -> bool {
    before == after && !is_busy(after)
}

// --- 入力欄の dim 判定（#572。文言に依存しない構造判定） ---

/// 先頭が SGR（`ESC[<数字と ; >*m`）ならその「パラメータ部」と全体のバイト長を返す。
/// SGR 以外のエスケープ（`ESC[2J` 等）で本文を食い潰さないよう、
/// パラメータが数字と `;` だけで終端が `m` のときに限って SGR とみなす
fn sgr_at(s: &str) -> Option<(&str, usize)> {
    let body = s.strip_prefix("\u{1b}[")?;
    let end = body.find(|c: char| !c.is_ascii_digit() && c != ';')?;
    if body.as_bytes()[end] != b'm' {
        return None;
    }
    Some((&body[..end], "\u{1b}[".len() + end + 1))
}

/// エスケープ付き（`capture-pane -p -e`）の 1 行から SGR を取り除く
pub fn strip_sgr(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(i) = rest.find('\u{1b}') {
        out.push_str(&rest[..i]);
        match sgr_at(&rest[i..]) {
            Some((_, len)) => rest = &rest[i + len..],
            None => {
                out.push('\u{1b}');
                rest = &rest[i + '\u{1b}'.len_utf8()..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// エスケープ付き画面から、**入力欄のテキストが全て dim か**を判定する（#572）。
///
/// claude は「ユーザーが打った文字」を通常輝度、「プレースホルダ / AI のゴースト提案」を
/// dim（`ESC[2m`）で描画する（#107 が GUI 側で使っている性質と同じ）。文言リストは
/// AI 生成のゴースト提案（例: `now do 1 to 50`）を原理的に網羅できないため、
/// tmux 経路でも属性を根拠にする。
///
/// 戻り値: `None` = 入力欄が見つからない / 内容が空、`Some(true)` = 全て dim
/// （＝ユーザー入力ではない）、`Some(false)` = 通常輝度の文字を含む（＝ユーザー入力あり）
pub fn input_text_is_all_dim(escaped_lines: &[String]) -> Option<bool> {
    // 素の行で入力欄の位置を決め、同じ行を属性つきで見る。位置は #3087 の 1 実装（窓のカーソル行・
    // 窓の上のエコーを入力欄と読まない = 器越しの Enter 単独送達が窓へ Enter を送り直さない）
    let idx = if tako_core::screen::issue3087_legacy() {
        escaped_lines
            .iter()
            .rposition(|l| prompt_content(&strip_sgr(l)).is_some())?
    } else {
        let plain: Vec<String> = escaped_lines.iter().map(|l| strip_sgr(l)).collect();
        input_prompt_row(&plain).input()?
    };
    let raw = &escaped_lines[idx];

    let mut dim = false;
    let mut seen_prompt = false;
    let mut has_dim = false;
    let mut has_normal = false;
    // **属性の適用順に注意**: エスケープの手前の文字は「そのエスケープを適用する前」の
    // 属性で描かれている。先に SGR を反映すると 1 チャンク分ずれる
    let mut classify = |chunk: &str, dim: bool, seen_prompt: &mut bool| {
        for ch in chunk.chars() {
            if !*seen_prompt {
                if ch == '❯' || ch == '›' || ch == '>' {
                    *seen_prompt = true;
                }
                continue;
            }
            if ch.is_whitespace() {
                continue;
            }
            if dim {
                has_dim = true;
            } else {
                has_normal = true;
            }
        }
    };
    let mut rest = raw.as_str();
    while let Some(i) = rest.find('\u{1b}') {
        classify(&rest[..i], dim, &mut seen_prompt);
        match sgr_at(&rest[i..]) {
            Some((params, len)) => {
                for p in params.split(';') {
                    match p {
                        "2" => dim = true,
                        // 0（リセット）/ 22（通常輝度）/ 空（= 0 相当）
                        "0" | "22" | "" => dim = false,
                        _ => {}
                    }
                }
                rest = &rest[i + len..];
            }
            // SGR ではないエスケープ（tmux -e は出さない想定）は 1 バイト読み飛ばす
            None => rest = &rest[i + '\u{1b}'.len_utf8()..],
        }
    }
    classify(rest, dim, &mut seen_prompt);
    if !has_dim && !has_normal {
        return None; // 入力欄は空
    }
    Some(!has_normal)
}

/// エスケープ付き画面から「入力欄にユーザーが打った実テキストがあるか」を判定する（#572）。
/// dim だけの内容（プレースホルダ / ゴースト提案）は **無い** と扱う
pub fn input_has_user_text(escaped_lines: &[String]) -> bool {
    matches!(input_text_is_all_dim(escaped_lines), Some(false))
}

/// 応答生成中に見えるか（advisory）。claude / codex の「esc to interrupt」ヒント、
/// agy の「esc to cancel」＋スピナー行「Generating...」、または
/// スピナーの経過秒表示（`(2s · thinking)` / `Baked for 3s` / `Working (3s` 等）を拾う
pub fn is_busy(lines: &[String]) -> bool {
    lines.iter().any(|l| {
        l.contains("esc to interrupt")
            || l.contains("esc to cancel")
            || l.contains("Generating")
            || has_elapsed_marker(l)
    })
}

/// 生成中の**強いシグナル**（中断ヒントが画面に出ている）。#1067
///
/// [`is_busy`] は経過秒トークン（`for 3s`）も拾う advisory なので、
/// **生成が終わった後も画面に残る**完了行（実測: `✻ Brewed for 2s · done 9:22 PM`）を
/// busy と読んでしまう。アイドルなペインを永久に busy と申告するので、
/// **「人の操作でプロセスを終わらせてよいか」の判断には使えない**（#1067 で実測）。
///
/// ここでは中断の案内（= その瞬間に中断できる何かが走っている）だけを見る。
/// 取りこぼしても他の関門（キュー滞留・入力欄の下書き）が残るので、
/// 誤って「busy でない」と言う側より**誤って「busy」と言い続ける側**を避ける
pub fn interrupt_hint_visible(lines: &[String]) -> bool {
    lines.iter().any(|l| {
        l.contains("esc to interrupt") || l.contains("esc to cancel") || l.contains("Generating")
    })
}

/// 「3s」のような経過秒トークンを含むか（`for 3s` / `(2s · thinking)`）
fn has_elapsed_marker(line: &str) -> bool {
    line.split(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .any(|tok| {
            tok.len() >= 2
                && tok.ends_with('s')
                // 切り出し安全: 末尾の 1 バイトは直前の ends_with('s') で ASCII
                && tok[..tok.len() - 1].chars().all(|c| c.is_ascii_digit())
        })
}

/// 生成中の**ライブなスピナー行**を返す（#719）。
///
/// claude は生成中、会話の下に `✻ Manifesting… (5m 16s · ↓ 16.4k tokens)` の 1 行を
/// 出す（実採取画面）。「何をしているか」「経過時間」「受信トークン数」が全部
/// 入っているので、チャットビューはこれをそのまま見せる（独自に数え直さない）。
///
/// 呼び出し側は**入力ボックスより上の行だけ**を渡すこと。フッターの `(→4h44m)`
/// のような括弧つき表示を拾わないための約束
pub fn activity_line(lines: &[String]) -> Option<String> {
    // 下から探して最初に見つかったものが「いまの」スピナー行
    lines.iter().rev().take(20).find_map(|line| {
        let t = line.trim();
        // 経過時間つきの短い 1 行だけを相手にする（本文の混入を避ける）
        if t.chars().count() > 120 || !t.contains('(') || !has_elapsed_marker(t) {
            return None;
        }
        // 先頭のスピナー記号（✻ ✽ ✢ · * 等）と余白を落として本文だけにする
        let body = t.trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
        (!body.is_empty()).then(|| body.to_string())
    })
}

/// プロンプト照合用の先頭断片（最初の非空行の先頭 10 文字）。
/// 画面上での折り返し・省略に耐えるよう短い断片で照合する
pub fn prompt_head(prompt: &str) -> String {
    prompt
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim_start()
        .chars()
        .take(10)
        .collect()
}

/// 貼り付けたテキストが入力欄へ反映されたか。マルチラインの bracketed paste は
/// `[Pasted text #N +M lines]` に畳まれるため、その表示も反映とみなす
pub fn text_in_input(lines: &[String], prompt: &str) -> bool {
    input_line(lines).is_some_and(|content| content_holds_prompt(content, prompt))
}

/// 入力欄の中身がプロンプトの断片（先頭 10 文字）か paste の畳み表示を含むか
fn content_holds_prompt(content: &str, prompt: &str) -> bool {
    let head = prompt_head(prompt);
    (!head.is_empty() && content.contains(head.as_str())) || content.contains("[Pasted text")
}

/// 入力欄（画面で最も下のプロンプト記号の行）にまだプロンプト断片 / paste 表示が残っているか。
///
/// **送信の Enter の後の確認には直接使わない**（#3085）。最も下のプロンプト記号の行は、
/// スラッシュコマンドが窓を開くと会話に残った打った行のエコー `❯ /resume` になるので、
/// それを残りと読んで窓へ Enter を打ち込む。Enter の後は [`residual_after_enter`] を通す
/// （これは罫線の無い入力欄と A/B の修正前の判定として、その中から呼ばれる）
pub fn input_residual(lines: &[String], prompt: &str) -> bool {
    text_in_input(lines, prompt)
}

// --- 送信の Enter の後の残りの確認（#3085） ---

/// [`residual_after_enter`] の A/B の env（`1` = 修正前と同じく、画面で最も下のプロンプト記号の行を
/// 入力欄の残りと読む）。検証プロセスの内側でだけ読む（[`issue3085_legacy`]）
pub const ISSUE3085_LEGACY_ENV: &str = "TAKO_3085_LEGACY";

/// #3085 の判定を使わず修正前へ戻すか（**門はここ 1 か所**）。検証プロセスでなければ常に偽
/// （本番の GUI・daemon・CLI では env を読まない）。値は覚えない（テストが `run_alone!` の子で
/// 切り替えられるよう、呼ぶたびに読む）
pub fn issue3085_legacy() -> bool {
    issue3085_legacy_in(tako_core::paths::is_verification_process())
}

/// [`issue3085_legacy`] の本体（門の答えを受ける。本番 = 偽で env を読まないことをテストが直に確かめる）
fn issue3085_legacy_in(verification: bool) -> bool {
    if !verification {
        return false;
    }
    matches!(
        std::env::var(ISSUE3085_LEGACY_ENV)
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1" | "true" | "on")
    )
}

/// 入力欄の形（#3085）。送信の Enter の**前**に [`input_box_shape`] で控え、Enter の後の残りの確認
/// （[`residual_after_enter`]）を同じ形の入力欄に限る
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputBoxShape {
    /// 上下を罫線（`────`）に挟まれたプロンプト行（claude 2.x・agy の入力欄の実採取）
    Framed,
    /// 罫線に挟まれていないプロンプト行（codex `›` ほか）。Enter の後も従来どおり
    /// 画面で最も下のプロンプト記号の行を見る
    Bare,
}

/// いまの入力欄（[`input_line`] と同じ行。#3087）の形。入力欄が無い・選択肢ダイアログ・
/// スラッシュコマンドの窓なら None
pub fn input_box_shape(lines: &[String]) -> Option<InputBoxShape> {
    if is_choice_dialog(lines) {
        return None;
    }
    let at = if tako_core::screen::issue3087_legacy() {
        lines.iter().rposition(|l| prompt_content(l).is_some())?
    } else {
        input_prompt_row(lines).input()?
    };
    Some(if framed_prompt_at(lines, at) {
        InputBoxShape::Framed
    } else {
        InputBoxShape::Bare
    })
}

/// 送信の Enter の**後**に、入力欄に本文が残っているか（= Enter を送り直すか。#3085）。
///
/// `before` は Enter の**前**に [`input_box_shape`] で控えた入力欄の形。
///
/// - 罫線つき（claude 2.x・agy）なら、**罫線に挟まれた入力欄**に本文が残っているときだけ残りと読む。
///   そういう入力欄が見えない（スラッシュコマンドが窓を開いた・選択肢ダイアログ・窓がまだ描かれず
///   エコーだけ）なら残りではない = Enter を送り直さない。Enter の後に入力欄が消えたこと自体が、
///   コマンドが届いた証拠
/// - 罫線なし・不明（Enter の前に入力欄を読めなかった）なら従来どおり [`input_residual`]
///
/// 修正前は罫線つきでも画面で最も下のプロンプト記号の行を見ていたので、窓の上に残った打った行の
/// エコー `❯ /resume` を入力欄の残りと読み、開いた窓へ Enter を最大 4 回打ち込んでいた
/// （`/resume` は会話の開き直し・`/effort` は確定・`/login` の Paste code へ空の Enter）。
/// GUI の送達フロー（tako-app の `VerifySubmitted`）と器越しの [`deliver_via_tmux`] がこの 1 実装を通る
pub fn residual_after_enter(lines: &[String], prompt: &str, before: Option<InputBoxShape>) -> bool {
    residual_after_enter_with(lines, prompt, before, issue3085_legacy())
}

/// [`residual_after_enter`] の本体（A/B のフラグを引数で受ける版。テストは env を触らない）。
/// `legacy = true` は修正前（Enter の前の形を見ずに最も下のプロンプト記号の行）
pub fn residual_after_enter_with(
    lines: &[String],
    prompt: &str,
    before: Option<InputBoxShape>,
    legacy: bool,
) -> bool {
    if legacy {
        // 修正前は「画面で最も下のプロンプト記号の行」をそのまま読んでいた。#3087 で [`input_line`]
        // 自体が窓の上のエコーを入力欄と読まなくなったので、#3085 の A/B の腕はその読み方を
        // ここで明示して再現する（腕の意味を #3087 の修正で変えない）
        return !is_choice_dialog(lines)
            && bottom_prompt_content(lines).is_some_and(|c| content_holds_prompt(c, prompt));
    }
    if before != Some(InputBoxShape::Framed) {
        return input_residual(lines, prompt);
    }
    framed_input_content(lines).is_some_and(|content| content_holds_prompt(content, prompt))
}

/// 罫線に挟まれた入力欄（最も下のもの）の中身。そういう入力欄が無い・選択肢ダイアログなら None
fn framed_input_content(lines: &[String]) -> Option<&str> {
    if is_choice_dialog(lines) {
        return None;
    }
    (0..lines.len())
        .rev()
        .find_map(|i| prompt_content(&lines[i]).filter(|_| framed_prompt_at(lines, i)))
}

/// `at` 行（プロンプト記号の行）が入力欄の枠に収まっているか（#3085）。判定の本体は #3087 で
/// 入力欄の行を選ぶ 1 実装の隣（`tako_core::screen::prompt_row_framed`）へ移した
fn framed_prompt_at(lines: &[String], at: usize) -> bool {
    tako_core::screen::prompt_row_framed(lines, at, |t| prompt_content(t).is_some())
}

/// 入力欄の枠の罫線か（横線だけ・角なし。本体は `tako_core::screen::is_input_frame_rule`）
#[cfg(test)]
fn is_input_frame_rule(line: &str) -> bool {
    tako_core::screen::is_input_frame_rule(line)
}

// --- 設定ファイル（.claude.json）の場所（Issue #558） ---

/// claude が読み書きする `.claude.json` のパスを解決する。
///
/// **claude は config ディレクトリ配下の `.claude.json` を使う**
/// （`$CLAUDE_CONFIG_DIR/.claude.json`、未設定なら `~/.claude/.claude.json`）。
/// v2.1.220 で実測: 未信頼フォルダの信頼を承諾すると
/// `~/.claude/.claude.json` の `projects` に記録され、ホーム直下の
/// `~/.claude.json` は一切変化しない。tako は長らくホーム直下へ書いていたため、
/// 事前信頼（#32）と bypass 事前承認（#407）が無効化されていた（#558）。
///
/// 返すのは書き込み対象のパス列（先頭が主）。ホーム直下の旧ファイルは
/// **既に存在する場合だけ**併せて更新する（旧バージョンの claude を使う環境への互換。
/// 存在しないなら新規作成はしない = 現行 claude が読まないファイルを増やさない）。
///
/// `config_dir` は呼び出し側が知っている config ディレクトリ（アカウント指定の
/// `CLAUDE_CONFIG_DIR` 等）。None なら環境変数 → 既定 `~/.claude` の順に解決する
pub fn config_json_paths(config_dir: Option<&str>) -> Vec<PathBuf> {
    let dir = config_dir
        .map(|d| PathBuf::from(crate::orchestrator::expand_tilde(d)))
        .or_else(env_config_dir)
        .or_else(default_config_dir);
    let home = crate::orchestrator::agent_config_home();
    let legacy_exists = home
        .as_ref()
        .is_some_and(|h| h.join(".claude.json").is_file());
    resolve_config_json_paths(dir, home.as_deref(), legacy_exists)
}

/// `CLAUDE_CONFIG_DIR` からの解決。**検証プロセスでは見ない**（#944 / #1030 / #1253）:
/// 検証プロセスの環境変数はユーザーの生きた config dir を指しているので、
/// 読んだ瞬間に本番の `.claude.json` へ書きに行ってしまう。
/// config dir を明示する引数（#558 の経路）は検証プロセスでもそのまま効く
/// （テストが一時ディレクトリを指して書き先を確かめる経路がここに乗っている）
fn env_config_dir() -> Option<PathBuf> {
    if tako_core::paths::is_verification_process() {
        return None;
    }
    std::env::var_os(crate::orchestrator::CLAUDE_CONFIG_DIR_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// 既定の config dir（`<ホーム>/.claude`）。ホームはテストで隔離される
fn default_config_dir() -> Option<PathBuf> {
    crate::orchestrator::agent_config_home().map(|h| h.join(".claude"))
}

/// `config_json_paths` の解決規則そのもの（ファイルシステムに触らない純関数）。
/// 実在判定は呼び出し側が済ませて `legacy_exists` で渡す
fn resolve_config_json_paths(
    config_dir: Option<PathBuf>,
    home: Option<&Path>,
    legacy_exists: bool,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = config_dir {
        paths.push(dir.join(".claude.json"));
    }
    // 旧世代の置き場所（ホーム直下）。現行 claude は読まないが、既存環境では
    // 旧バージョンの claude が残っている可能性があるので存在すれば併せて更新する
    if let Some(home) = home {
        let legacy = home.join(".claude.json");
        if legacy_exists && !paths.contains(&legacy) {
            paths.push(legacy);
        }
    }
    paths
}

/// 書き込み対象が 1 つも解決できないときのエラー文言（Bypass の事前承認は stderr だけなので日本語）
fn no_config_path_err() -> String {
    TrustWriteError::ClaudeConfigPathUnknown.text_in(tako_core::i18n::Lang::Ja)
}

// --- 事前信頼（Issue #32 問題 1） ---

/// spawn 前の事前信頼: claude の `.claude.json` の
/// `projects.<cwd>.hasTrustDialogAccepted` を true にする。claude 起動前に呼ぶことで
/// 信頼ダイアログ自体を出さない（実機でスキップされることを確認済み）。
/// 実行中の別 claude が設定ファイルを書き戻すレースで負ける可能性があるため
/// best-effort とし、失敗しても呼び出し側はダイアログ検出 → 承諾のフォールバックで継続する。
/// 戻り値: 新たに書き込んだ / 既に信頼済みなら Ok(true)
pub fn ensure_trusted(cwd: &str) -> Result<bool, TrustWriteError> {
    ensure_trusted_in(None, cwd)
}

/// config ディレクトリを明示する版（Issue #558）。アカウント指定で
/// `CLAUDE_CONFIG_DIR` を注入して spawn する場合、信頼はその config dir 配下の
/// `.claude.json` に書かないと効かない
pub fn ensure_trusted_in(config_dir: Option<&str>, cwd: &str) -> Result<bool, TrustWriteError> {
    let paths = config_json_paths(config_dir);
    if paths.is_empty() {
        return Err(TrustWriteError::ClaudeConfigPathUnknown);
    }
    let mut ok = false;
    let mut last_err = None;
    for path in &paths {
        match ensure_trusted_at(path, cwd) {
            Ok(_) => ok = true,
            Err(e) => last_err = Some(e),
        }
    }
    // 主（config dir 配下）が書ければ成功。旧ファイル側の失敗だけなら握り潰さず
    // 呼び出し側の警告に載せる
    if ok {
        Ok(true)
    } else {
        Err(last_err.unwrap_or(TrustWriteError::ClaudeConfigPathUnknown))
    }
}

// --- Bypass Permissions 事前承認（Issue #407） ---

/// `--dangerously-skip-permissions` の初回確認ダイアログを抑制する。
/// `.claude.json` のルートに `bypassPermissionsModeAccepted: true` を書き込む。
/// claude CLI のソースで `ensureAgentsBypassConsent` がこのフラグを参照し、
/// true ならダイアログ表示自体をスキップする（v2.1.215 で実測確認済み）。
/// ensure_trusted と同様に best-effort: 失敗時は deliver_via_tmux のダイアログ検出
/// → 承諾がフォールバックする
pub fn ensure_bypass_accepted() -> Result<bool, String> {
    ensure_bypass_accepted_in(None)
}

/// config ディレクトリを明示する版（Issue #558）
pub fn ensure_bypass_accepted_in(config_dir: Option<&str>) -> Result<bool, String> {
    let paths = config_json_paths(config_dir);
    if paths.is_empty() {
        return Err(no_config_path_err());
    }
    let mut ok = false;
    let mut last_err = None;
    for path in &paths {
        match ensure_bypass_accepted_at(path) {
            Ok(_) => ok = true,
            Err(e) => last_err = Some(e),
        }
    }
    if ok {
        Ok(true)
    } else {
        Err(last_err.unwrap_or_else(no_config_path_err))
    }
}

fn ensure_bypass_accepted_at(path: &Path) -> Result<bool, String> {
    ensure_bypass_accepted_with(path, &AgentConfigWrite::from_env())
}

/// [`ensure_bypass_accepted_at`] の書き方（A/B の腕と注入）を引数で受ける版（#3045）。
/// 断りの文は日本語（stderr の診断だけに載る）
fn ensure_bypass_accepted_with(path: &Path, w: &AgentConfigWrite<'_>) -> Result<bool, String> {
    write_claude_json(path, w, |root| {
        let obj = root
            .as_object_mut()
            .ok_or_else(|| TrustWriteError::TopLevelNotObject {
                path: path.display().to_string(),
            })?;
        if obj
            .get("bypassPermissionsModeAccepted")
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            return Ok(false);
        }
        obj.insert("bypassPermissionsModeAccepted".into(), json!(true));
        Ok(true)
    })
    .map_err(|e| e.text_in(tako_core::i18n::Lang::Ja))?;
    Ok(true)
}

/// #1886 の A/B（同一バイナリで修正前 = Windows でも作業 dir の文字列をそのまま鍵にする）
pub const TRUST_KEY_LEGACY_ENV: &str = "TAKO_1886_LEGACY";

/// claude が `.claude.json` の `projects` の鍵に使う作業 dir の形（#1886）。
///
/// Windows の claude は作業 dir の `\` を `/` にした形を鍵にする（CI のランナーで claude 2.1.319 が自分で書いた鍵は
/// `C:/Users/…/work`、tako が書いていた鍵は同じパスの `C:\Users\…\work` で、違いは区切りだけだった）。
/// `\` 区切りの鍵は信頼済みと読まれず、信頼の確認が出て、確認が通るまで hooks module（tako mod）も読まれない。
/// unix はそのまま。判定は [`claude_project_key_in`]（OS と A/B を引数で受ける = macOS でも Windows の形を検査できる）。
///
/// #2843: 作業 dir が 8.3 の短い形（`C:\Users\<利用者名の頭>~1\…`）のときは長い形へ戻した鍵を返す（境界 B34
/// `long_path::long_form`）。事前信頼が書く鍵の組は [`claude_project_keys`]（長い形の鍵が先頭 = この関数の答え）
pub fn claude_project_key(cwd: &str) -> String {
    claude_project_keys(cwd).swap_remove(0)
}

/// 事前信頼で書く鍵の組（#2843）。
///
/// claude は作業 dir を正規化せず、**自分のプロセスの作業 dir の形**で鍵を引く（Windows CI の実測 = 短い形の cwd の
/// ConPTY から直に起こした claude は短い形の鍵、ペインの PowerShell 5.1 から打った claude は長い形の鍵で信頼を書いた。
/// PowerShell は位置を長い形にする）。worker の spawn・handoff・git resolve はペインのシェルへ起動コマンドを打つので
/// 既定のシェル（PowerShell）では長い形、位置を正規化しないシェル（cmd.exe）や直起動では渡した形になる。
/// どちらで起こされても確認が出ないよう、長い形の鍵を先頭に、渡された形の鍵が違えばそれも並べる。
/// 戻せないパス（存在しない・8.3 の名前が無いボリューム）と長い形の作業 dir は #1886 の答えの 1 本のまま。
/// A/B は `TAKO_2843_LEGACY=1`（長い形へ戻さない = 渡された形の 1 本）と `TAKO_1886_LEGACY=1`（文字列そのまま）
pub fn claude_project_keys(cwd: &str) -> Vec<String> {
    let legacy = std::env::var_os(TRUST_KEY_LEGACY_ENV).is_some_and(|v| !v.is_empty());
    if legacy {
        // #1886 の修正前の腕は作業 dir の文字列そのまま（短い形も戻さない）
        return vec![cwd.to_string()];
    }
    let long = tako_core::platform::long_path::long_form(cwd);
    claude_project_keys_in(cwd, &long, cfg!(windows))
}

/// [`claude_project_keys`] の本体（純関数。`long` は長い形へ戻した作業 dir = 戻せなければ `cwd` と同じ）
pub fn claude_project_keys_in(cwd: &str, long: &str, windows: bool) -> Vec<String> {
    let primary = claude_project_key_in(long, windows, false);
    let given = claude_project_key_in(cwd, windows, false);
    if given == primary {
        vec![primary]
    } else {
        vec![primary, given]
    }
}

/// [`claude_project_key`] の形の本体。Windows は verbatim の前置き（`\\?\`）を剥がしてから `\` を `/` にする
/// （claude の作業 dir は前置きを持たない）
pub fn claude_project_key_in(cwd: &str, windows: bool, legacy: bool) -> String {
    if !windows || legacy {
        return cwd.to_string();
    }
    tako_core::platform::path::strip_verbatim_str(cwd).replace('\\', "/")
}

fn ensure_trusted_at(path: &Path, cwd: &str) -> Result<bool, TrustWriteError> {
    ensure_keys_trusted_at(path, &claude_project_keys(cwd))
}

/// 鍵の組（[`claude_project_keys`]）をすべて信頼済みにする。どれも済んでいれば書かない
fn ensure_keys_trusted_at(path: &Path, keys: &[String]) -> Result<bool, TrustWriteError> {
    ensure_keys_trusted_with(path, keys, &AgentConfigWrite::from_env())
}

/// [`ensure_keys_trusted_at`] の書き方（A/B の腕と注入）を引数で受ける版（#3045）
fn ensure_keys_trusted_with(
    path: &Path,
    keys: &[String],
    w: &AgentConfigWrite<'_>,
) -> Result<bool, TrustWriteError> {
    let shown = || path.display().to_string();
    write_claude_json(path, w, |root| {
        let obj = root
            .as_object_mut()
            .ok_or_else(|| TrustWriteError::TopLevelNotObject { path: shown() })?;
        let projects = obj
            .entry("projects")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| TrustWriteError::FieldNotObject {
                path: shown(),
                field: "projects".to_string(),
            })?;
        let mut changed = false;
        for key in keys {
            let entry = projects
                .entry(key.clone())
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or_else(|| TrustWriteError::FieldNotObject {
                    path: shown(),
                    field: format!("projects.{key}"),
                })?;
            if entry
                .get("hasTrustDialogAccepted")
                .and_then(|v| v.as_bool())
                == Some(true)
            {
                continue; // 既に信頼済み
            }
            entry.insert("hasTrustDialogAccepted".into(), json!(true));
            changed = true;
        }
        // どの鍵も既に信頼済みなら false（書き込み不要）
        Ok(changed)
    })?;
    Ok(true)
}

/// `.claude.json` を読み、`edit` で直して置き換える（read-modify-write）。`edit` は直したら `true`、
/// 直すものが無ければ `false`（= 書かない）を返す。無いファイルは `{}` から組む。
/// **置き場が無ければ作る**（書くと決まったときだけ）。
///
/// 実ユーザーの `~/.claude` は claude 自身が作るので普段は在るが、まっさらな環境
/// （claude を一度も起動していない / config dir を明示した初回）では**無い**。
/// 作らないと rename が NotFound で落ち、事前信頼が黙って効かない
/// （#944 の検証で判明。codex / agy の `ensure_*_trusted_at` は元から作っていた）。
///
/// claude 本体も読み書きするファイルなので、書き込み（書き込みごとに固有の一時ファイル・sync_all・
/// mode の引き継ぎ・tako の中の錠・置き換える直前の読み直し）は共通の書き手
/// [`crate::config_io::update_agent_config`] の 1 実装を通す（#3045。前は固定の tmp 名・錠なし・
/// fsync なしで、並べた spawn が同じ `.claude.json` を壊しえた）
fn write_claude_json(
    path: &Path,
    w: &AgentConfigWrite<'_>,
    mut edit: impl FnMut(&mut serde_json::Value) -> Result<bool, TrustWriteError>,
) -> Result<bool, TrustWriteError> {
    crate::config_io::update_agent_config_with(path, w, |text| {
        let mut root: serde_json::Value = match text {
            Some(s) => serde_json::from_str(s).map_err(|e| TrustWriteError::Parse {
                path: path.display().to_string(),
                reason: tako_core::load_issue::JsonReason::of(&e),
            })?,
            None => json!({}),
        };
        if !edit(&mut root)? {
            return Ok(None);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| TrustWriteError::DirCreateAt {
                dir: parent.display().to_string(),
                error: e.to_string(),
            })?;
        }
        let serialized = serde_json::to_string_pretty(&root)
            .map_err(|e| TrustWriteError::Serialize(e.to_string()))?;
        Ok(Some(serialized))
    })
    .map_err(|e| TrustWriteError::from_config_write(path, e))
}

// --- tmux 経由の送達確認つき配送 ---

/// 送達レポート（E2E 検証とログ用。規約により送信テキスト自体は含めない）
#[derive(Debug, Default, Clone, Copy)]
pub struct DeliveryReport {
    /// 承諾した信頼ダイアログの回数
    pub trust_dialogs_accepted: u32,
    /// 入力欄残留に対する Enter 単独再送の回数
    pub enter_retries: u32,
    /// 入力欄が空へ戻ったことを確認できたか（false = 未検証のまま打ち切り）
    pub verified: bool,
    /// claude のメッセージキューから取り出して送った回数（#572。`Up` → `Enter`）
    pub queued_drained: u32,
}

/// キュー滞留からの復旧で取り出しに使うキー（#572）。claude 自身が
/// `Press up to edit queued messages` と案内している操作をそのまま使う
pub const QUEUE_RECALL_KEY: &str = "Up";

/// 復旧の試行上限（1 回の送達につき）。滞留が解けない場合に無限に叩かない
pub const QUEUE_DRAIN_MAX: u32 = 4;

/// tmux セッションへの送達確認つきプロンプト配送。
/// capture-pane で画面を見ながら 信頼ダイアログ承諾 → 貼り付け（bracketed paste）→
/// 分離 Enter → 入力欄の空検証 → Enter 単独再送 を行う。
/// `wait_ready` = true で claude TUI の入力欄（❯）表示まで待ってから貼る
/// （spawn / await_prompt 用）。false は現画面へ即貼り付け（シェル等の汎用送信。
/// 信頼ダイアログが見えている場合の承諾だけは行う）。
/// `text` が空（改行のみ含む）なら Enter 単独送達（Issue #95）: 貼り付けを
/// スキップして Enter を送り、入力欄が空へ戻るまで単独再送する
/// （入力欄に残留したテキストの送信代行）。
///
/// **ブロッキング関数**（内部で sleep する）。UI スレッドから直接呼ばず、
/// バックグラウンドスレッドで実行すること
pub fn deliver_via_tmux(
    socket: Option<&str>,
    session: &str,
    text: &str,
    wait_ready: bool,
) -> Result<DeliveryReport, String> {
    let text = text.trim_end_matches(['\n', '\r']); // 送信の Enter は分離して送るため末尾改行は落とす
    let mut report = DeliveryReport::default();
    // 自動承諾で送ったカーソル移動の回数（#1236。無限に叩かないための予算）
    let mut accept_moves: u32 = 0;

    // ① 信頼ダイアログの処理と（必要なら）入力欄待ち
    let ready_deadline = Instant::now()
        + if wait_ready {
            Duration::from_secs(60)
        } else {
            Duration::from_secs(4)
        };
    loop {
        let lines = tako_core::tmux::capture_session(socket, session)?;
        // 信頼ダイアログ（#32）と Bypass Permissions 確認ダイアログ（#407）の自動承諾。
        // #1236: **素の Enter を送ってはいけない**。claude 2.x の番号なし信頼ダイアログは
        // 既定ハイライトが `No, exit` なので、Enter は拒否側を確定して claude を終了させる。
        // ハイライトを読み → 承諾側へ矢印で動かし → 乗ったことを確認してから Enter
        // （判断は `accept_step` の 1 実装。respond の番号なし経路と同じ規則）
        if is_trust_dialog(&lines) || is_bypass_dialog(&lines) {
            let what = if is_bypass_dialog(&lines) {
                "Bypass 確認"
            } else {
                "信頼"
            };
            if report.trust_dialogs_accepted >= AUTO_ACCEPT_CONFIRMS
                || accept_moves >= AUTO_ACCEPT_MOVES
            {
                return Err(format!("{what}ダイアログを承諾しても消えない"));
            }
            match accept_step(&lines) {
                AcceptStep::Confirm => {
                    tako_core::tmux::send_key(socket, session, "Enter")?;
                    report.trust_dialogs_accepted += 1;
                    std::thread::sleep(Duration::from_millis(700));
                }
                AcceptStep::Move { key, steps } => {
                    for _ in 0..steps {
                        tako_core::tmux::send_key(socket, session, key)?;
                        accept_moves += 1;
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
                AcceptStep::Blocked(reason) => {
                    // 承諾側を特定できない画面（描画途中・未知の形）。待って読み直す。
                    // 猶予を過ぎたら**諦める**（Enter を送って誤確定するより良い）
                    if Instant::now() >= ready_deadline {
                        crate::diag::persist_log(&format!(
                            "[auto-accept] session={session} kind={what} blocked={reason} \
                             （ハイライトを確認できないため Enter を送らずに諦めた。#1236）"
                        ));
                        return Err(format!(
                            "{what}ダイアログの承諾側を特定できない（{reason}）。\
                             ペインで選択を確定してから再送する"
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
            continue;
        }
        // 未知の番号付き選択ダイアログ（テーマ選択・ログイン方法選択等。#530）。
        // 内容が不明なため自動承諾はせず、消えるまで待つ。ここで貼るとテキストが
        // ダイアログに食われて消え、後段の空検証が偽陽性になる。
        // Enter 単独送達（text 空。#95）は「Enter を送れ」という明示要求なので対象外
        let choice_dialog = !text.is_empty() && is_choice_dialog(&lines);
        // #3087: スラッシュコマンドの窓・窓のカーソル行だけが見える画面には、本文も Enter も送らない
        // （Enter 単独送達も含む。窓の Enter は選択の確定・検索の確定になる）
        let window = send_block(&lines);
        if !choice_dialog && window.is_none() && input_line(&lines).is_some() {
            break; // エージェント TUI の入力欄あり → 貼り付け可
        }
        if Instant::now() >= ready_deadline {
            if let Some(window) = window {
                return Err(format!(
                    "スラッシュコマンドの窓（{}）が入力欄を隠したまま（タイムアウト）。\
                     Escape で閉じてから再送する",
                    window.command().unwrap_or("command_window")
                ));
            }
            if choice_dialog {
                return Err(
                    "選択ダイアログ（テーマ・ログイン方法等）が表示されたままで入力欄が現れない\
                     （タイムアウト）。ペインで選択を確定してから再送する"
                        .into(),
                );
            }
            if wait_ready {
                return Err("claude TUI の入力欄が現れない（タイムアウト）".into());
            }
            break; // 汎用送信: claude TUI でなくても貼り付けは通す（シェル等）
        }
        std::thread::sleep(Duration::from_millis(300));
    }

    // ①' Enter 単独送達（Issue #95）: 入力欄の残留テキストの送信代行。
    //    素の CR 1 発は claude TUI に取りこぼされることがある（busy 中に
    //    入力欄へ溜まったテキスト等）ため、入力欄が空へ戻るまで再送する。
    //
    //    #572: 「入力欄が空に見えない」原因の大半は残留ではなく **claude の dim
    //    プレースホルダ**（キュー滞留ヒント / ゴースト提案）だった。素の文字列だけを
    //    見ると残留と区別できず、Enter を 5 回空撃ちして未検証で終わっていた。
    //    ここでは属性つき採取（`-e`）で dim を見て「ユーザーが打った実テキスト」だけを
    //    残留とみなし、キューに未送信メッセージがあるなら Up で取り出して送る
    if text.is_empty() {
        tako_core::tmux::send_key(socket, session, "Enter")?;
        let mut prev_plain: Option<Vec<String>> = None;
        loop {
            std::thread::sleep(Duration::from_millis(700));
            let styled = tako_core::tmux::capture_session_styled(socket, session)?;
            let plain: Vec<String> = styled.iter().map(|l| strip_sgr(l)).collect();

            // キュー滞留（#572）: 入力欄は本当に空なので Enter は no-op。
            // claude 自身の案内どおり Up で取り出してから Enter で送る。
            // **生成中には絶対に触らない**（送り直しても再キューされるだけで、
            // ターン終了時に claude 自身がドレインする。実測: probe v9）。
            // 生成中かは文言ではなく「画面が 700ms 変化していない」で見る（#572）
            let settled = prev_plain
                .as_ref()
                .is_some_and(|before| screen_settled(before, &plain));
            if settled && queued_messages_pending(&plain) && report.queued_drained < QUEUE_DRAIN_MAX
            {
                tako_core::tmux::send_key(socket, session, QUEUE_RECALL_KEY)?;
                std::thread::sleep(Duration::from_millis(500));
                tako_core::tmux::send_key(socket, session, "Enter")?;
                report.queued_drained += 1;
                prev_plain = None; // 画面が動くので安定判定をやり直す
                continue;
            }

            // 入力欄に「ユーザーが打った実テキスト」が無ければ送信済み。
            // dim だけの内容（プレースホルダ / ゴースト提案）は残留ではない（#572）
            if !input_has_user_text(&styled) {
                // キューが残っているなら、生成中かどうかを 1 回だけ見極める
                // （生成中なら claude 自身がドレインするので触らない）
                if queued_messages_pending(&plain)
                    && prev_plain.is_none()
                    && report.queued_drained < QUEUE_DRAIN_MAX
                {
                    prev_plain = Some(plain);
                    continue;
                }
                report.verified = true;
                return Ok(report);
            }
            if report.enter_retries >= 4 {
                return Ok(report); // verified = false のまま返す（呼び出し側がログ）
            }
            tako_core::tmux::send_key(socket, session, "Enter")?;
            report.enter_retries += 1;
            prev_plain = None;
        }
    }

    // ② 本体を bracketed paste で貼り付け（アプリが要求していれば tmux -p が括りを付ける）
    tako_core::tmux::paste_text(socket, session, text)?;

    // ③ 反映確認（最大 3 秒）: 入力欄 or 画面のどこかに断片が見えるまで
    let head = prompt_head(text);
    let reflect_deadline = Instant::now() + Duration::from_secs(3);
    let mut reflected = false;
    // #3085: 送信の Enter の前の入力欄の形（⑤ の残りの確認をこの形の入力欄に限る）
    let mut shape_before_enter = None;
    while Instant::now() < reflect_deadline {
        let lines = tako_core::tmux::capture_session(socket, session)?;
        shape_before_enter = input_box_shape(&lines);
        if text_in_input(&lines, text)
            || (!head.is_empty() && lines.iter().any(|l| l.contains(head.as_str())))
        {
            reflected = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    // ④ 送信の Enter は貼り付けと分離した単独キーとして遅延送信する
    //    （貼り付けバーストに混ざると「次の行」と解釈される）
    std::thread::sleep(Duration::from_millis(400));
    tako_core::tmux::send_key(socket, session, "Enter")?;

    // ⑤ 検証: 入力欄が空へ戻ったか。残っていれば Enter を単独再送（最大 4 回）。
    //    **入力欄が空であること単体は送信の証拠にならない**（貼り付け自体が届いて
    //    いなければ最初から空。Issue #530 の偽陽性）。③ で反映を確認できたときのみ
    //    verified を立てる。
    //    #3085: 残りは Enter の前に入力欄だった形（罫線に挟まれた行）でだけ見る。
    //    スラッシュコマンドが開いた窓の上のエコー `❯ /resume` を残りと読んで窓へ Enter を打たない
    loop {
        std::thread::sleep(Duration::from_millis(700));
        let lines = tako_core::tmux::capture_session(socket, session)?;
        if !residual_after_enter(&lines, text, shape_before_enter) {
            report.verified = reflected;
            return Ok(report);
        }
        if report.enter_retries >= 4 {
            return Ok(report); // verified = false のまま返す（呼び出し側がログ）
        }
        tako_core::tmux::send_key(socket, session, "Enter")?;
        report.enter_retries += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    /// #1067: 「生成が終わった後も残る完了行」を busy と読まないこと。
    /// 実採取（claude 2.1.258 を SIGTERM で終わらせる直前のアイドル画面）
    #[test]
    fn 完了行を生成中と読まない() {
        let idle = screen(
            "⏺ 了解しました。合言葉「TAKO1067ZEBRA」を覚えました。\n\
             \n\
             ✻ Brewed for 2s · done 9:22 PM\n\
             ────────────────────────────────\n\
             ❯ \n\
             ────────────────────────────────\n\
               [Opus 5 (1M context) · xH]  ▸ 2.1.258\n\
               ctx   6% ░░░░░░░░░░\n\
               ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents",
        );
        // advisory な is_busy はここで true になる（経過秒 `2s` を拾う）
        assert!(
            is_busy(&idle),
            "is_busy は advisory なので完了行でも true（この事実が #1067 の理由）"
        );
        // プロセスを終わらせてよいかの判断はこちらを使う
        assert!(
            !interrupt_hint_visible(&idle),
            "アイドル画面を生成中と読んではいけない"
        );

        let generating = screen(
            "✻ Manifesting… (5m 16s · ↓ 16.4k tokens)\n\
             ────────────────────────────────\n\
             ❯ \n\
             ────────────────────────────────\n\
               esc to interrupt",
        );
        assert!(interrupt_hint_visible(&generating));
        // codex / agy の言い方も拾う
        assert!(interrupt_hint_visible(&screen("  esc to cancel")));
        assert!(interrupt_hint_visible(&screen("Generating...")));
        assert!(!interrupt_hint_visible(&screen("$ ls\nCargo.toml")));
    }

    // 実 claude TUI（v2.1.198）の tmux capture-pane から採取（個人情報はサニタイズ済み）

    const TRUST_DIALOG: &str = r#"────────────────────────────────────────────────
 Accessing workspace:

 /private/tmp/example/workdir

 Quick safety check: Is this a project you created or one you trust? (Like your own code, a
 well-known open source project, or work from your team). If not, take a moment to review what's in
 this folder first.

 Claude Code'll be able to read, edit, and execute files here.

 Security guide

 ❯ 1. Yes, I trust this folder
   2. No, exit

 Enter to confirm · Esc to cancel"#;

    const READY_PLACEHOLDER: &str = r#"╭─── Claude Code v2.1.198 ───────────────────────╮
│  Welcome back ユーザー!                        │
╰────────────────────────────────────────────────╯
────────────────────────────────────────────────────
❯ Try "refactor <filepath>"
────────────────────────────────────────────────────
  ctx   0% ░░░░░░░░░░"#;

    /// キュー滞留の実採取画面（claude v2.1.220。#572 のプローブ out572d/D-idle より）。
    /// 背景色つきの `❯` 行が **未送信のキュー**、最下部の dim 行が空の入力欄
    const QUEUED_STRANDED: &str = r#"⏺ 応答本文の最後の行

✻ Cooked for 4s

────────────────────────────────────────────────────────────────────────
❯ Write a numbered list from 1 to 50, one short English sentence each.
  ❯ ASCIIBURSTD572 fix it now
────────────────────────────────────────────────────────────────────────
❯ Press up to edit queued messages
────────────────────────────────────────────────────────────────────────
  ctx   5% ░░░░░░░░░░"#;

    const READY_BARE: &str = r#"❯ say only: ok

⏺ ok

✻ Baked for 3s

────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────
  ctx  20% ██░░░░░░░░"#;

    const INPUT_PENDING: &str = r#"────────────────────────────────────────────────────
❯ say only: ok
────────────────────────────────────────────────────
  ctx   0% ░░░░░░░░░░"#;

    const INPUT_PENDING_PASTED: &str = r#"────────────────────────────────────────────────────
❯ [Pasted text #1 +3 lines]
────────────────────────────────────────────────────
  paste again to expand"#;

    const INPUT_PENDING_STUCK: &str = r#"────────────────────────────────────────────────────
❯ first line of burstsecond line of burstsay only: BURST2
────────────────────────────────────────────────────
  ctx  20% ██░░░░░░░░"#;

    /// claude 2.x の信頼ダイアログ（**番号なし・選択肢 2 つ**の実採取。#1223）。
    /// 版によって番号なしで出るぶんが漏れていた形。既定は `No, exit` なので
    /// ラベル一致の検証なしに Enter を送ってはいけない
    const TRUST_DIALOG_NO_NUMBER: &str = r#" Quick safety check: Is this a project you created or one you trust? (Like your own code, a well-known open source
 project, or work from your team). If not, take a moment to review what's in this folder first.

 Claude Code'll be able to read, edit, and execute files here.

 Security guide

 > No, exit
   Yes, I trust this folder

 Enter to confirm · Esc to cancel"#;

    /// auto mode の環境学習の確認（**番号つき 3 択の下に空の入力欄がある**実採取。#1263）。
    /// 既定アカウント（`~/.claude`）を初めて auto mode で使う worker で 1 回は必ず出る。
    /// ダイアログの 6 行は 2026-09-09 の worker ペインの実採取（Issue #1263 本文）
    const TEACH_AUTO_MODE_DIALOG: &str = r#"  Teach auto mode about your environment?

  Auto mode works better when it knows your environment. Takes about a minute.

  ❯ 1. Yes
    2. Not now
    3. Don't show again

  Enter to confirm · Esc to cancel
────────────────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────────────────
  claude-opus-5 · ctx 12%"#;

    #[test]
    fn 信頼ダイアログを検出する() {
        let lines = screen(TRUST_DIALOG);
        assert!(is_trust_dialog(&lines));
        assert_eq!(detect(&lines), ClaudeScreen::TrustDialog);
        // ダイアログの選択カーソル ❯ を入力欄と誤認しない（旧実装の誤爆点）
        assert_ne!(detect(&lines), ClaudeScreen::Ready);
    }

    #[test]
    fn 旧文言の信頼ダイアログも検出する() {
        let lines = screen("Do you trust the files in this folder?\n❯ 1. Yes, proceed");
        assert!(is_trust_dialog(&lines));
    }

    #[test]
    fn 空入力欄をreadyと判定する() {
        // プレースホルダ付き（起動直後）と素の ❯（送信直後）の両方
        assert_eq!(detect(&screen(READY_PLACEHOLDER)), ClaudeScreen::Ready);
        assert_eq!(detect(&screen(READY_BARE)), ClaudeScreen::Ready);
    }

    #[test]
    fn 入力欄は画面最下部の行を採用する() {
        // READY_BARE は会話ログに送信済みメッセージの ❯ 行を含むが、
        // 入力欄は一番下の空の ❯ 行
        assert_eq!(input_line(&screen(READY_BARE)), Some(""));
    }

    #[test]
    fn 入力欄のテキスト残留を検出する() {
        let lines = screen(INPUT_PENDING);
        assert_eq!(detect(&lines), ClaudeScreen::InputPending);
        assert!(input_residual(&lines, "say only: ok"));
        // 別のプロンプトの断片では残留と判定しない
        assert!(!input_residual(&lines, "全く別のテキスト"));
    }

    #[test]
    fn マルチライン貼り付けはpasted_text表示で反映と判定する() {
        let lines = screen(INPUT_PENDING_PASTED);
        assert!(text_in_input(&lines, "line one\nline two\nline three"));
        assert!(input_residual(&lines, "line one\nline two\nline three"));
    }

    #[test]
    fn 改行が食われた残留テキストも先頭断片で検出する() {
        // 一括書き込みで改行が連結された実採取画面（Issue #32 問題 2 の再現）
        let lines = screen(INPUT_PENDING_STUCK);
        assert!(input_residual(
            &lines,
            "first line of burst\nsecond line of burst\nsay only: BURST2"
        ));
    }

    #[test]
    fn シェル画面はunknownと判定する() {
        let lines = screen("$ ls\nfoo bar\n$ ");
        assert_eq!(detect(&lines), ClaudeScreen::Unknown);
        assert_eq!(input_line(&lines), None);
    }

    #[test]
    fn 入力欄の空判定はプレースホルダも空とみなす() {
        // Enter 単独送達（Issue #95）の残留判定: 空 / プレースホルダ = 送信済み
        assert!(input_content_is_empty(""));
        assert!(input_content_is_empty("Try \"refactor <filepath>\""));
        assert!(!input_content_is_empty("PR #73 をマージして"));
        // 画面と組み合わせた判定（入力欄行 → 空 / 残留）
        assert_eq!(
            input_line(&screen(READY_PLACEHOLDER)).map(input_content_is_empty),
            Some(true)
        );
        assert_eq!(
            input_line(&screen(INPUT_PENDING)).map(input_content_is_empty),
            Some(false)
        );
        // ❯ 行が無い画面（シェル等）は None = 検証不能
        assert_eq!(
            input_line(&screen("$ ls")).map(input_content_is_empty),
            None
        );
    }

    #[test]
    fn キュー滞留のヒントは残留テキストではなく空とみなす() {
        // #572: claude はキューに未送信メッセージがあると入力欄へ dim のヒントを出す。
        // 旧実装はこれを「残留テキスト」と誤認し、Enter 単独送達（#95）が
        // 永久に空振りしていた（master の「Enter 代行が発火しない」の正体）
        assert!(input_content_is_empty(QUEUED_MESSAGES_HINT));
        assert_eq!(
            input_line(&screen(QUEUED_STRANDED)).map(input_content_is_empty),
            Some(true)
        );
    }

    #[test]
    fn キュー滞留を検知する() {
        // #572: 入力欄が空 + キュー非空 = 人間が busy 中に打った指示が未送信のまま残っている
        assert!(queued_messages_pending(&screen(QUEUED_STRANDED)));
        // 通常の空欄・入力中・シェルでは発火しない
        assert!(!queued_messages_pending(&screen(READY_PLACEHOLDER)));
        assert!(!queued_messages_pending(&screen(INPUT_PENDING)));
        assert!(!queued_messages_pending(&screen("$ ls")));
    }

    #[test]
    fn sgrを取り除ける() {
        assert_eq!(strip_sgr("\u{1b}[2mdim\u{1b}[0m text"), "dim text");
        assert_eq!(strip_sgr("plain"), "plain");
        assert_eq!(strip_sgr("\u{1b}[38;5;231m❯\u{1b}[39m a"), "❯ a");
        assert_eq!(strip_sgr("\u{1b}[m reset"), " reset");
        // SGR 以外のエスケープで本文を食い潰さない（`m` を含む語がある行）
        assert_eq!(strip_sgr("\u{1b}[2Jsome message"), "\u{1b}[2Jsome message");
    }

    #[test]
    fn 入力欄のdim判定でゴースト提案とユーザー入力を分ける() {
        // #572: 文言リストでは AI 生成のゴースト提案（`now do 1 to 50` 等）を
        // 網羅できない。属性（dim）を根拠にすることで文言非依存にする
        let ghost = vec!["\u{1b}[39m❯ \u{1b}[2mnow do 1 to 50\u{1b}[0m".to_string()];
        assert_eq!(input_text_is_all_dim(&ghost), Some(true));
        assert!(!input_has_user_text(&ghost));

        let hint = vec![
            "\u{1b}[38;5;246m❯ \u{1b}[2m\u{1b}[39mPress up to edit queued messages\u{1b}[0m"
                .to_string(),
        ];
        assert_eq!(input_text_is_all_dim(&hint), Some(true));
        assert!(!input_has_user_text(&hint));

        let user = vec!["\u{1b}[39m❯ HUMANTYPED busy message alpha".to_string()];
        assert_eq!(input_text_is_all_dim(&user), Some(false));
        assert!(input_has_user_text(&user));

        // 空欄は None（判定材料なし）
        assert_eq!(input_text_is_all_dim(&["❯ ".to_string()]), None);
        // ❯ 行が無ければ None
        assert_eq!(input_text_is_all_dim(&["$ ls".to_string()]), None);
        // 一部だけ dim（ゴースト補完 + 手入力）はユーザー入力ありとみなす
        let mixed = vec!["❯ \u{1b}[2mghost\u{1b}[22m real".to_string()];
        assert_eq!(input_text_is_all_dim(&mixed), Some(false));
        assert!(input_has_user_text(&mixed));
        // 入力欄は **画面最下部** のプロンプト行（キュー行に引きずられない）
        let with_queue = vec![
            "\u{1b}[48;5;237m❯ \u{1b}[38;5;231mqueued message\u{1b}[39m".to_string(),
            "\u{1b}[38;5;246m❯ \u{1b}[2m\u{1b}[39mPress up to edit queued messages\u{1b}[0m"
                .to_string(),
        ];
        assert_eq!(input_text_is_all_dim(&with_queue), Some(true));
    }

    #[test]
    fn busyはスピナー経過秒とescヒントで判定する() {
        assert!(is_busy(&screen("✽ Coalescing… (2s · thinking)")));
        assert!(is_busy(&screen("✻ Baked for 3s")));
        assert!(is_busy(&screen("Press esc to interrupt")));
        assert!(!is_busy(&screen("$ ls -la")));
        // 「80s」のような単語も経過秒とみなす誤検知は許容（advisory 用途のため）
    }

    #[test]
    fn prompt_headはマルチラインの最初の非空行から取る() {
        assert_eq!(
            prompt_head("\n\n  こんにちは世界これはテスト\n次の行"),
            "こんにちは世界これは"
        );
        assert_eq!(prompt_head("short"), "short");
        assert_eq!(prompt_head(""), "");
    }

    // --- #558: .claude.json の場所（claude は config dir 配下を読む） ---

    #[test]
    fn 設定ファイルはconfig_dir配下を主にする() {
        // 実測（claude v2.1.220）: 信頼の承諾は `<config dir>/.claude.json` に記録され、
        // ホーム直下の `~/.claude.json` は変化しない。旧実装はホーム直下だけへ
        // 書いていたため事前信頼が無効化されていた（#558）
        let paths = resolve_config_json_paths(
            Some(PathBuf::from("/opt/cfg")),
            Some(Path::new("/home/u")),
            false,
        );
        assert_eq!(paths, vec![PathBuf::from("/opt/cfg/.claude.json")]);
    }

    #[test]
    fn 旧ファイルは存在するときだけ併記する() {
        // 旧バージョンの claude が残っている環境への互換。存在しないなら
        // 現行 claude が読まないファイルを新規作成しない
        let with_legacy = resolve_config_json_paths(
            Some(PathBuf::from("/home/u/.claude")),
            Some(Path::new("/home/u")),
            true,
        );
        assert_eq!(
            with_legacy,
            vec![
                PathBuf::from("/home/u/.claude/.claude.json"),
                PathBuf::from("/home/u/.claude.json"),
            ]
        );
        let without_legacy = resolve_config_json_paths(
            Some(PathBuf::from("/home/u/.claude")),
            Some(Path::new("/home/u")),
            false,
        );
        assert_eq!(
            without_legacy,
            vec![PathBuf::from("/home/u/.claude/.claude.json")]
        );
    }

    #[test]
    fn config_dirがホーム直下を指しても重複しない() {
        // 病的な設定（CLAUDE_CONFIG_DIR=~ 等）でも同じパスを 2 回書かない
        let paths = resolve_config_json_paths(
            Some(PathBuf::from("/home/u")),
            Some(Path::new("/home/u")),
            true,
        );
        assert_eq!(paths, vec![PathBuf::from("/home/u/.claude.json")]);
    }

    #[test]
    fn ensure_trusted_inはconfig_dir配下へ書く() {
        let dir = std::env::temp_dir().join(format!("tako-t558-{}", std::process::id()));
        let cfg = dir.join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();

        assert_eq!(
            ensure_trusted_in(Some(cfg.to_str().unwrap()), "/work/proj"),
            Ok(true)
        );
        let written: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(cfg.join(".claude.json")).unwrap())
                .unwrap();
        assert_eq!(
            written["projects"]["/work/proj"]["hasTrustDialogAccepted"],
            true
        );

        // bypass 事前承認も同じ config dir 配下へ
        assert_eq!(
            ensure_bypass_accepted_in(Some(cfg.to_str().unwrap())),
            Ok(true)
        );
        let written: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(cfg.join(".claude.json")).unwrap())
                .unwrap();
        assert_eq!(written["bypassPermissionsModeAccepted"], true);
        // 既存の信頼エントリを潰していない
        assert_eq!(
            written["projects"]["/work/proj"]["hasTrustDialogAccepted"],
            true
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1886: Windows の claude は作業 dir の `\` を `/` にした形を `projects` の鍵にする（CI のランナーで
    /// claude 2.1.319 が書いた鍵との突き合わせ）。verbatim の前置きは剥がす。unix と A/B はそのまま
    #[test]
    fn issue1886_windowsの事前信頼の鍵はclaudeの形に寄せる() {
        let cwd = r"C:\Users\winuser\tako 1886 データ\work";
        assert_eq!(
            claude_project_key_in(cwd, true, false),
            "C:/Users/winuser/tako 1886 データ/work"
        );
        assert_eq!(
            claude_project_key_in(r"\\?\C:\Users\winuser\work", true, false),
            "C:/Users/winuser/work"
        );
        assert_eq!(
            claude_project_key_in("C:/Users/winuser/work", true, false),
            "C:/Users/winuser/work",
            "既に / 区切りならそのまま"
        );
        assert_eq!(
            claude_project_key_in(cwd, true, true),
            cwd,
            "A/B は修正前の形"
        );
        assert_eq!(
            claude_project_key_in("/work/proj", false, false),
            "/work/proj"
        );
        // 書き込みの鍵は claude_project_key の 1 本（unix ではテストの鍵そのまま = 既存のテストの前提）
        assert_eq!(claude_project_key("/work/proj"), "/work/proj");
    }

    /// #3031 の c: ドライブ直下のフォルダ名が多バイト文字の作業 dir でも信頼の鍵の計算が落ちない
    /// （修正前は verbatim の判定が 8 バイト目 = 「発」の途中で `split_at` して panic した）
    #[test]
    fn issue3031_ドライブ直下が日本語の作業dirでも信頼の鍵を作れる() {
        let cases: &[(&str, &str)] = &[
            (r"D:\開発\app", "D:/開発/app"),
            (r"\\?\D:\開発\app", "D:/開発/app"),
            // 最初に見つけたファズの入力（8 バイト目が「❯」の途中）
            ("size:~/❯-p 22", "size:~/❯-p 22"),
        ];
        for (cwd, want) in cases {
            let got = std::panic::catch_unwind(|| claude_project_key_in(cwd, true, false));
            assert_eq!(got.as_deref().ok(), Some(*want), "{cwd:?}");
            let keys = std::panic::catch_unwind(|| claude_project_keys_in(cwd, cwd, true));
            assert_eq!(keys.ok(), Some(vec![want.to_string()]), "{cwd:?}");
        }
    }

    /// `TAKO_3031_LEGACY` を立てて、panic しても必ず戻す（#2400 の作法）
    struct Legacy3031Env;

    impl Legacy3031Env {
        fn set() -> Self {
            tako_core::test_child::assert_alone("Legacy3031Env::set");
            // SAFETY: 子のプロセスにはこのテストしか居ない（上の assert_alone）
            unsafe { std::env::set_var("TAKO_3031_LEGACY", "1") };
            Self
        }
    }

    impl Drop for Legacy3031Env {
        fn drop(&mut self) {
            // tako:env-write-ok 戻すだけ（作る側の set が assert_alone で子の中を確かめている）
            // SAFETY: 同上
            unsafe { std::env::remove_var("TAKO_3031_LEGACY") };
        }
    }

    /// #3031 の c の A/B: `TAKO_3031_LEGACY=1`（修正前の `split_at`）では同じ作業 dir の鍵の計算が
    /// panic する = 上のテストの入力は修正前を実際に落とす。ASCII だけの作業 dir は旧アームでも同じ鍵
    #[test]
    fn issue3031_legacy_envでは信頼の鍵の計算が文字の途中で落ちる() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue3031_legacy_envでは信頼の鍵の計算が文字の途中で落ちる)
        {
            return;
        }
        let ascii = r"\\?\C:\Users\winuser\work";
        let now = claude_project_key_in(ascii, true, false);
        let _legacy = Legacy3031Env::set();
        for cwd in [r"D:\開発\app", "size:~/❯-p 22"] {
            let got = std::panic::catch_unwind(|| claude_project_key_in(cwd, true, false));
            assert!(
                got.is_err(),
                "旧アームで {cwd:?} が panic しない（注入が効いていない）"
            );
        }
        assert_eq!(claude_project_key_in(ascii, true, false), now);
    }

    /// #2843: 短い形を長い形へ戻す段（境界 B34）を足しても、`~` を含まない作業 dir の鍵は #1886 の答えのまま。
    /// unix は `~` を含んでも変えない（短い形が実機で長い形の鍵になることは
    /// `tests/issue2843_short_path_trust_windows.rs` が Windows で確かめる）
    #[test]
    fn issue2843_長い形の作業dirの鍵は1886の答えのまま() {
        for cwd in [
            r"C:\Users\winuser\tako 1886 データ\work",
            r"\\?\C:\Users\winuser\work",
            "C:/Users/winuser/work",
            "/work/proj",
        ] {
            assert_eq!(
                claude_project_key(cwd),
                claude_project_key_in(cwd, cfg!(windows), false),
                "{cwd}"
            );
        }
        if !cfg!(windows) {
            for cwd in ["/home/testuser/a~1/work", "/work/LONGFO~1"] {
                assert_eq!(claude_project_key(cwd), cwd);
                assert_eq!(claude_project_keys(cwd), vec![cwd.to_string()]);
            }
        }
    }

    /// #2843: 短い形の作業 dir は長い形の鍵を先頭に、渡された形の鍵も並べる（claude は自分のプロセスの作業 dir の
    /// 形で引く = シェル経由は長い形・直起動は渡した形）。戻せない・戻す必要が無いときは 1 本
    #[test]
    fn issue2843_短い形は長い形の鍵と渡された形の鍵の両方を書く() {
        let short = r"C:\work\LONGFO~1\proj";
        let long = r"C:\work\long folder\proj";
        assert_eq!(
            claude_project_keys_in(short, long, true),
            vec![
                "C:/work/long folder/proj".to_string(),
                "C:/work/LONGFO~1/proj".to_string()
            ]
        );
        // `/` 区切り・verbatim の短い形も渡された形の鍵は claude の形（`/` 区切り・前置きなし）
        assert_eq!(
            claude_project_keys_in("C:/work/LONGFO~1/proj", long, true)[1],
            "C:/work/LONGFO~1/proj"
        );
        assert_eq!(
            claude_project_keys_in(r"\\?\C:\work\LONGFO~1\proj", long, true)[1],
            "C:/work/LONGFO~1/proj"
        );
        // 戻せない（OS が答えない = long は入力のまま）・長い形・区切りだけ違う形は 1 本
        assert_eq!(
            claude_project_keys_in(short, short, true),
            vec!["C:/work/LONGFO~1/proj".to_string()]
        );
        assert_eq!(
            claude_project_keys_in(long, long, true),
            vec!["C:/work/long folder/proj".to_string()]
        );
        assert_eq!(
            claude_project_keys_in("C:/work/long folder/proj", long, true),
            vec!["C:/work/long folder/proj".to_string()]
        );
        // unix は渡された形の 1 本
        assert_eq!(
            claude_project_keys_in("/work/proj", "/work/proj", false),
            vec!["/work/proj".to_string()]
        );
    }

    /// #2843: 鍵が 2 本のとき、両方を信頼済みにし、両方とも済んでいれば書かない
    #[test]
    fn issue2843_事前信頼は鍵の組をすべて信頼済みにする() {
        let scratch = tako_core::test_residue::ScratchDir::new("issue2843-trust");
        let path = scratch.path().join(".claude.json");
        std::fs::write(
            &path,
            r#"{"projects":{"/b":{"hasTrustDialogAccepted":true,"history":[1]}}}"#,
        )
        .unwrap();
        // 鍵の組そのものは OS で決まる（unix では 1 本）ので、書き込みの段へは 2 本の組を外から与える
        let keys = vec!["/a".to_string(), "/b".to_string(), "/c".to_string()];
        ensure_keys_trusted_at(&path, &keys).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let root: serde_json::Value = serde_json::from_str(&text).unwrap();
        for key in &keys {
            assert_eq!(
                root["projects"][key]["hasTrustDialogAccepted"], true,
                "{key}"
            );
        }
        assert_eq!(
            root["projects"]["/b"]["history"],
            json!([1]),
            "既存の鍵を保つ"
        );
        // どの鍵も済んでいれば書かない（中身を詰めた形に置き換えても、そのまま残る）
        let compact = serde_json::to_string(&root).unwrap();
        std::fs::write(&path, &compact).unwrap();
        ensure_keys_trusted_at(&path, &keys).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), compact);
    }

    #[test]
    fn ensure_trustedは新規エントリを追加し既存キーを保持する() {
        let dir = std::env::temp_dir().join(format!("tako-trust-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("claude.json");
        std::fs::write(
            &path,
            r#"{"installMethod":"brew","projects":{"/existing":{"hasTrustDialogAccepted":false,"history":[1,2]}}}"#,
        )
        .unwrap();

        // 新規プロジェクトの追加
        assert_eq!(ensure_trusted_at(&path, "/new/project"), Ok(true));
        // 既存プロジェクト（false）の昇格
        assert_eq!(ensure_trusted_at(&path, "/existing"), Ok(true));
        // 冪等
        assert_eq!(ensure_trusted_at(&path, "/new/project"), Ok(true));

        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["installMethod"], "brew"); // 無関係キーを保持
        assert_eq!(
            root["projects"]["/new/project"]["hasTrustDialogAccepted"],
            true
        );
        assert_eq!(
            root["projects"]["/existing"]["hasTrustDialogAccepted"],
            true
        );
        assert_eq!(root["projects"]["/existing"]["history"], json!([1, 2])); // 既存の他キーを保持

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_trustedは置き場ごと無くても作る() {
        // まっさらな環境（claude を一度も起動していない = `~/.claude` が無い）でも
        // 事前信頼が効くこと。rename は親が無いと NotFound で落ちる（#944）
        let dir = std::env::temp_dir().join(format!("tako-944-nodir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("missing").join(".claude.json");
        assert_eq!(ensure_trusted_at(&path, "/fresh"), Ok(true));
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["projects"]["/fresh"]["hasTrustDialogAccepted"], true);
        // bypass の事前承諾も同じ 1 実装を通る
        let path2 = dir.join("missing2").join(".claude.json");
        assert_eq!(ensure_bypass_accepted_at(&path2), Ok(true));
        assert!(path2.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_trustedはファイル不在でも新規作成する() {
        let dir = std::env::temp_dir().join(format!("tako-trust-new-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("claude.json");
        assert_eq!(ensure_trusted_at(&path, "/fresh"), Ok(true));
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["projects"]["/fresh"]["hasTrustDialogAccepted"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- #407: Bypass Permissions 事前承認 ---

    // claude v2.1.215 の実画面（tmux capture-pane -p -J より採取。2026-07-21）
    const BYPASS_DIALOG: &str = r#"
────────────────────────────────────────────────────────────────────────────────
  WARNING: Claude Code running in Bypass Permissions mode

  In Bypass Permissions mode, Claude Code will not ask for your approval
  before running potentially dangerous commands.
  This mode should only be used in a sandboxed container/VM that has
  restricted internet access and can easily be restored if damaged.

  By proceeding, you accept all responsibility for actions taken while running
  in Bypass Permissions mode.

  https://code.claude.com/docs/en/security

  ❯ 1. No, exit
    2. Yes, I accept

  Enter to confirm · Esc to cancel"#;

    #[test]
    fn bypassダイアログを検出する() {
        let lines = screen(BYPASS_DIALOG);
        assert!(is_bypass_dialog(&lines));
        // 信頼ダイアログとは誤認しない
        assert!(!is_trust_dialog(&lines));
        // permission ダイアログとも誤認しない
        assert!(detect_permission_dialog(&lines).is_none());
    }

    #[test]
    fn bypass以外の画面ではbypassと判定しない() {
        assert!(!is_bypass_dialog(&screen(TRUST_DIALOG)));
        assert!(!is_bypass_dialog(&screen(READY_PLACEHOLDER)));
        assert!(!is_bypass_dialog(&screen(CLAUDE_BASH_PERMISSION)));
    }

    #[test]
    fn ensure_bypass_acceptedは新規書き込みと冪等動作する() {
        let dir = std::env::temp_dir().join(format!("tako-bypass-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("claude.json");
        std::fs::write(
            &path,
            r#"{"installMethod":"brew","projects":{"/example":{"hasTrustDialogAccepted":true}}}"#,
        )
        .unwrap();

        // 新規書き込み
        assert_eq!(ensure_bypass_accepted_at(&path), Ok(true));
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["bypassPermissionsModeAccepted"], true);
        assert_eq!(root["installMethod"], "brew"); // 無関係キーを保持
        assert_eq!(root["projects"]["/example"]["hasTrustDialogAccepted"], true); // 他の事前信頼を保持

        // 冪等
        assert_eq!(ensure_bypass_accepted_at(&path), Ok(true));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_bypass_acceptedはファイル不在でも新規作成する() {
        let dir = std::env::temp_dir().join(format!("tako-bypass-new-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("claude.json");
        assert_eq!(ensure_bypass_accepted_at(&path), Ok(true));
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["bypassPermissionsModeAccepted"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- #3045: `.claude.json` の書き込みは共通の書き手（config_io::update_agent_config）を通る ---

    use crate::config_io::agent_config_testing::{
        assert_no_tmp, assert_sandboxed, Rendezvous, WriterLock,
    };
    use tako_core::test_residue::ScratchDir;

    /// 受け入れ条件 1（claude）: master が worker を並べて spawn すると、2 本の記録の段が同じ `.claude.json` へ
    /// 同時に事前信頼を書く。長い鍵と短い鍵（中身の大きさが違う）を窓で出会わせても、両方の信頼が残る。
    /// 腕は env（`TAKO_3045_LEGACY=1` で修正前 = 片方が ENOENT か片方の鍵が消えてここが落ちる）
    #[test]
    fn issue3045_並べたspawnの事前信頼が同じclaude_jsonを壊さない() {
        let dir = ScratchDir::new("issue3045-claude-concurrent");
        let path = dir.join(".claude.json");
        assert_sandboxed(&path);
        std::fs::write(&path, r#"{"installMethod":"brew","projects":{}}"#).unwrap();
        let long_key = format!("/work/{}", "long-".repeat(4000));
        let short_key = "/w".to_string();
        let env = AgentConfigWrite::from_env();
        let meet = Rendezvous::new(&path, WriterLock::AgentConfig, env.legacy);
        let hook = || meet.meet();
        let results: Vec<_> = std::thread::scope(|s| {
            let handles: Vec<_> = [&long_key, &short_key]
                .into_iter()
                .map(|key| {
                    let (path, hook, legacy) = (&path, &hook, env.legacy);
                    s.spawn(move || {
                        let w = AgentConfigWrite {
                            legacy,
                            delay: None,
                            hook: Some(hook),
                        };
                        ensure_keys_trusted_with(path, std::slice::from_ref(key), &w)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(
            results.iter().all(|r| r.is_ok()),
            "並べた事前信頼の片方が断られた: {results:?}"
        );
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap())
                .expect(".claude.json が JSON として読める");
        for key in [&long_key, &short_key] {
            assert_eq!(
                root["projects"][key.as_str()]["hasTrustDialogAccepted"],
                true,
                "並べた片方の信頼（鍵 {} 文字）が消えた",
                key.len()
            );
        }
        assert_eq!(root["installMethod"], "brew", "無関係のキーを保つ");
        assert_no_tmp(&dir);
    }

    /// 受け入れ条件 2（claude）: 事前信頼を読んだ後・置き換える前に claude 本体が足したプロジェクトを消さない
    #[test]
    fn issue3045_事前信頼の書き込みがclaude本体の書き込みを消さない() {
        let dir = ScratchDir::new("issue3045-claude-lost-update");
        let path = dir.join(".claude.json");
        assert_sandboxed(&path);
        std::fs::write(&path, r#"{"projects":{}}"#).unwrap();
        let fired = std::sync::atomic::AtomicBool::new(false);
        let claude_writes = || {
            if fired.swap(true, std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let mut root: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            root["projects"]["/claude/own"] = json!({"allowedTools": ["Bash"]});
            std::fs::write(&path, serde_json::to_string(&root).unwrap()).unwrap();
        };
        let env = AgentConfigWrite::from_env();
        let w = AgentConfigWrite {
            legacy: env.legacy,
            delay: env.delay,
            hook: Some(&claude_writes),
        };
        assert_eq!(
            ensure_keys_trusted_with(&path, &["/tako/worker".to_string()], &w),
            Ok(true)
        );
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            root["projects"]["/tako/worker"]["hasTrustDialogAccepted"],
            true
        );
        assert_eq!(
            root["projects"]["/claude/own"]["allowedTools"],
            json!(["Bash"]),
            "claude 本体が窓で書いたプロジェクトが消えた（lost update）: {root}"
        );
    }

    /// 受け入れ条件 4（claude）: 既に信頼済み・既に承認済みなら `.claude.json` を置き換えない
    #[test]
    fn issue3045_既に信頼済みならclaude_jsonを置き換えない() {
        let dir = ScratchDir::new("issue3045-claude-untouched");
        let path = dir.join(".claude.json");
        assert_sandboxed(&path);
        std::fs::write(
            &path,
            r#"{"bypassPermissionsModeAccepted":true,"projects":{"/done":{"hasTrustDialogAccepted":true}}}"#,
        )
        .unwrap();
        let past = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(past)
            .unwrap();
        let w = AgentConfigWrite::from_env();
        assert_eq!(
            ensure_keys_trusted_with(&path, &["/done".to_string()], &w),
            Ok(true)
        );
        assert_eq!(ensure_bypass_accepted_with(&path, &w), Ok(true));
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            past,
            "既に信頼済み・承認済みなのに .claude.json を置き換えた"
        );
        assert_no_tmp(&dir);
    }

    /// 受け入れ条件 3（claude・unix）: 0600 の `.claude.json` は事前信頼と Bypass の承認を書いても 0600 のまま
    #[cfg(unix)]
    #[test]
    fn issue3045_0600のclaude_jsonは書いても0600のまま() {
        use std::os::unix::fs::PermissionsExt;
        let dir = ScratchDir::new("issue3045-claude-mode");
        let path = dir.join(".claude.json");
        assert_sandboxed(&path);
        std::fs::write(&path, "{}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let w = AgentConfigWrite::from_env();
        assert_eq!(
            ensure_keys_trusted_with(&path, &["/work".to_string()], &w),
            Ok(true)
        );
        assert_eq!(ensure_bypass_accepted_with(&path, &w), Ok(true));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, ".claude.json が {mode:o} へ広がった");
    }

    // --- codex / agy の実採取画面（Issue #120。0.144.1 / 1.1.0 の tmux capture-pane より） ---

    const CODEX_TRUST_DIALOG: &str = r#"> You are in /private/tmp/example/workdir

  Do you trust the contents of this directory? Working with untrusted contents comes with higher
  risk of prompt injection. Trusting the directory allows project-local config, hooks, and exec
  policies to load.

› 1. Yes, continue
  2. No, quit

  Press enter to continue"#;

    const CODEX_READY: &str = r#"╭─────────────────────────────────────────────────╮
│ >_ OpenAI Codex (v0.144.1)                      │
│                                                 │
│ model:     gpt-5.6-sol high   /model to change  │
│ directory: /private/tmp/…/scratchpad/agentprobe │
╰─────────────────────────────────────────────────╯

  Tip: When the composer is empty, press Esc to step back and edit your last message; Enter
  confirms.


› Summarize recent commits

  gpt-5.6-sol high · /private/tmp/example/workdir"#;

    const CODEX_BUSY: &str = r#"› Run this shell command: sleep 8 && echo DONE_PROBE
• I’m running the requested command now.
• Working (3s • esc to interrupt) · 1 background terminal running · /ps to view · /stop to close
› Summarize recent commits
  gpt-5.6-sol high · /private/tmp/example/workdir"#;

    const CODEX_INPUT_PENDING: &str = r#"• DONE_PROBE
────────────────────────────────────────────────────
› Reply with exactly: PROBE_OK (nothing else)
  gpt-5.6-sol high · /private/tmp/example/workdir"#;

    const AGY_TRUST_DIALOG: &str = r#"Accessing workspace:
/private/tmp/example/workdir
Do you trust the contents of this project?
Antigravity CLI requires permission to read, edit, and execute files here.
> Yes, I trust this folder
  No, exit
  ↑/↓ Navigate · enter Confirm
                                                    Claude Opus 4.6 (Thinking)"#;

    const AGY_READY: &str = r#"  Antigravity CLI 1.1.0
  Claude Opus 4.6 (Thinking)
  /private/tmp/example/workdir
────────────────────────────────────────────────────
>
────────────────────────────────────────────────────
? for shortcuts                                     Claude Opus 4.6 (Thinking)"#;

    const AGY_BUSY: &str = r#"> Run this shell command: sleep 8 && echo AGY_DONE
▸ Thought Process
  The user wants me to run a simple shell command.
⣻  Generating...
────────────────────────────────────────────────────
>
────────────────────────────────────────────────────
esc to cancel                                       Claude Opus 4.6 (Thinking)"#;

    const AGY_PERMISSION_DIALOG: &str = r#"Requesting permission for:
   sleep 8
Full command:
   sleep 8 && echo AGY_DONE
Do you want to proceed?
> 1. Yes
  2. Yes, and always allow in this conversation for commands that start with 'sleep'
  3. Yes, and always allow for commands that start with 'sleep' (Persist to settings.json)
  4. No
  ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command
esc to cancel                                       Claude Opus 4.6 (Thinking)"#;

    #[test]
    fn codexの信頼ダイアログを検出する() {
        let lines = screen(CODEX_TRUST_DIALOG);
        assert!(is_trust_dialog(&lines));
        assert_eq!(detect(&lines), ClaudeScreen::TrustDialog);
    }

    #[test]
    fn codexの入力欄を検出する() {
        // プレースホルダ（動的サジェスト）付きの起動直後画面。
        // codex のプレースホルダは動的で空とは判定できないが、残留検証は
        // text_in_input（貼ったプロンプト断片との一致）なので干渉しない
        let lines = screen(CODEX_READY);
        assert_eq!(input_line(&lines), Some("Summarize recent commits"));
        // 枠線内の ">_ OpenAI Codex" を入力欄と誤認しない
        let pending = screen(CODEX_INPUT_PENDING);
        assert!(input_residual(
            &pending,
            "Reply with exactly: PROBE_OK (nothing else)"
        ));
        assert!(!input_residual(&pending, "全く別のテキスト"));
    }

    #[test]
    fn codexのbusyを検出する() {
        let lines = screen(CODEX_BUSY);
        assert!(is_busy(&lines), "Working (3s • esc to interrupt) を拾う");
        assert!(!is_busy(&screen(CODEX_READY)));
    }

    #[test]
    fn agyの信頼ダイアログを検出する() {
        let lines = screen(AGY_TRUST_DIALOG);
        assert!(is_trust_dialog(&lines));
        assert_eq!(detect(&lines), ClaudeScreen::TrustDialog);
    }

    #[test]
    fn agyの入力欄を検出する() {
        // 空入力欄（`>` 単独行）を Ready と判定する
        let lines = screen(AGY_READY);
        assert_eq!(input_line(&lines), Some(""));
        assert_eq!(detect(&lines), ClaudeScreen::Ready);
    }

    #[test]
    fn agyのbusyを検出する() {
        let lines = screen(AGY_BUSY);
        assert!(is_busy(&lines), "Generating... / esc to cancel を拾う");
        assert!(!is_busy(&screen(AGY_READY)));
    }

    #[test]
    fn agyの許可ダイアログは信頼ダイアログと誤認しない() {
        // コマンド実行の許可（Do you want to proceed?）は自動承諾の対象外。
        // trust 系マーカーに一致しないことを固定する（誤って Enter 自動承諾すると
        // 任意コマンドが承認されてしまう）
        let lines = screen(AGY_PERMISSION_DIALOG);
        assert!(!is_trust_dialog(&lines));
    }

    #[test]
    fn ascii山括弧の誤検知を防ぐ() {
        // シェルの PS2・リダイレクト・引用行を入力欄と誤認しない（`>` 直後に
        // 空白か行末が必要）。ただし PS2 の "> " は構造上区別できず許容
        assert_eq!(prompt_content(">foo"), None, "リダイレクト風は不一致");
        assert_eq!(prompt_content(">>file"), None);
        assert_eq!(prompt_content("> quoted text"), Some("quoted text"));
        assert_eq!(prompt_content(">"), Some(""));
        // 全角・枠線行は不一致
        assert_eq!(prompt_content("│ >_ OpenAI Codex │"), None);
    }

    // --- #319: permission ダイアログ検知 ---

    /// claude の Bash 承認ダイアログ（実採取相当。#312 の worker 停止時の画面）
    const CLAUDE_BASH_PERMISSION: &str = r#"  Claude wants to run:

  TAKO_ISOLATED=1 cargo run -p tako-app

  Allow this command?

❯ 1. Allow once
  2. Always allow for this session
  3. Deny

  Press enter to confirm · Esc to cancel"#;

    /// claude の Read/Write 承認ダイアログ（wait.rs の PERMISSION_DIALOG_SCREEN と同等）
    const CLAUDE_FILE_PERMISSION: &str = r#"? Claude requested permissions to write to .../main.aux
  (suspicious Windows path pattern)
❯ 1. Allow once
  2. Always allow
  3. Deny

  Press enter to confirm"#;

    #[test]
    fn claudeのbash承認ダイアログを検知する() {
        let lines = screen(CLAUDE_BASH_PERMISSION);
        let dialog = detect_permission_dialog(&lines).expect("検知される");
        assert!(
            dialog.command.contains("TAKO_ISOLATED"),
            "コマンド部分を抽出: {}",
            dialog.command
        );
        assert_eq!(dialog.options.len(), 3);
        assert_eq!(dialog.options[0], "Allow once");
        assert_eq!(dialog.options[1], "Always allow for this session");
        assert_eq!(dialog.options[2], "Deny");
        assert_eq!(dialog.highlighted, Some(0), "❯ が 1. を指している");
    }

    #[test]
    fn claudeのファイル承認ダイアログを検知する() {
        let lines = screen(CLAUDE_FILE_PERMISSION);
        let dialog = detect_permission_dialog(&lines).expect("検知される");
        assert!(dialog.command.contains("write to"));
        assert_eq!(dialog.options.len(), 3);
        assert_eq!(dialog.highlighted, Some(0));
    }

    #[test]
    fn agyの許可ダイアログを検知する() {
        let lines = screen(AGY_PERMISSION_DIALOG);
        let dialog = detect_permission_dialog(&lines).expect("検知される");
        assert!(dialog.command.contains("Do you want to proceed?"));
        assert_eq!(dialog.options.len(), 4);
        assert_eq!(dialog.options[0], "Yes");
        assert_eq!(dialog.options[3], "No");
        assert_eq!(dialog.highlighted, Some(0), "> 1. を指している");
    }

    #[test]
    fn 信頼ダイアログをpermission_dialogとして誤検知しない() {
        assert!(detect_permission_dialog(&screen(TRUST_DIALOG)).is_none());
        assert!(detect_permission_dialog(&screen(CODEX_TRUST_DIALOG)).is_none());
        assert!(detect_permission_dialog(&screen(AGY_TRUST_DIALOG)).is_none());
    }

    /// #425 実採取相当: 画面上端のバナー・cwd・ユーザー発話が capture に含まれ、
    /// ダイアログ本体は罫線ボックスで囲まれる（tako read で観測した pane 5 の形）
    const CLAUDE_DIALOG_WITH_BANNER: &str = r#"▝▜█████▛▘  Fable 5 with xhigh effort · Claude Max
/Users/testuser
⚠ 1 MCP server needs authentication · run /mcp
Bash ツールで「touch /tmp/te439/approval-test.txt」を実行して
⏺ Running 1 shell command…
⎿  $ touch /tmp/te439/approval-test.txt
────────────────────────────────────────────────
 Bash command
   touch /tmp/te439/approval-test.txt
   Create empty file /tmp/te439/approval-test.txt
 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and always allow access to te439/ from this project
   3. No
 Esc to cancel · Tab to amend · ctrl+e to explain"#;

    #[test]
    fn 罫線ボックスの外側のバナーをcommandに含めない() {
        let lines = screen(CLAUDE_DIALOG_WITH_BANNER);
        let dialog = detect_permission_dialog(&lines).expect("検知される");
        // options / highlighted は正確に取れる
        assert_eq!(dialog.options.len(), 3);
        assert_eq!(dialog.options[0], "Yes");
        assert_eq!(dialog.options[2], "No");
        assert_eq!(dialog.highlighted, Some(0));
        // command はボックス内だけ。バナー・cwd・MCP 警告・ユーザー発話は混入しない
        assert!(
            dialog
                .command
                .contains("touch /tmp/te439/approval-test.txt"),
            "ボックス内のコマンドは含む: {}",
            dialog.command
        );
        assert!(
            !dialog.command.contains("Fable 5")
                && !dialog.command.contains("MCP server")
                && !dialog.command.contains("を実行して")
                && !dialog.command.contains("testuser"),
            "罫線より上のバナー・発話は含まない: {}",
            dialog.command
        );
    }

    #[test]
    fn 罫線行の判定はcoreの実装を通る() {
        // #748: 罫線判定は `tako_core::dialog::is_rule_line` に 1 本化した
        // （`▔▔▔` 系を足したのは `/model` / `/mcp` の実採取に合わせたため）
        use tako_core::dialog::is_rule_line;
        assert!(is_rule_line("──────────"));
        assert!(is_rule_line("╭──────╮"));
        assert!(is_rule_line("  │───│  "));
        // 空行は境界にしない（本体に空行を挟む claude 版を壊さないため）
        assert!(!is_rule_line(""));
        assert!(!is_rule_line("Bash command"));
        assert!(!is_rule_line("Allow this command?"));
    }

    // --- #530: CLAUDE_CONFIG_DIR 切替時の初回ダイアログ（実採取。claude v2.1.220） ---

    /// 新しい CLAUDE_CONFIG_DIR で claude を起動した初回に出るテーマ選択。
    /// 選択カーソルが入力欄と同じ `❯` のため、旧実装は「入力欄あり」と誤認して
    /// プロンプトをここへ貼り、ダイアログに食わせて消していた（#530 の根因）
    const THEME_CHOICE: &str = r#"Welcome to Claude Code v2.1.220
 Let's get started.
 Choose the text style that looks best with your terminal
 To change this later, run /theme
   1. Auto (match terminal)
 ❯ 2. Dark mode ✔
   3. Light mode
   4. Dark mode (colorblind-friendly)
   5. Light mode (colorblind-friendly)
   6. Dark mode (ANSI colors only)
   7. Light mode (ANSI colors only)
 ╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
  1  function greet() {
  2 -  console.log("Hello, World!");
  2 +  console.log("Hello, Claude!");
  3  }
 ╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
  Syntax theme: Monokai Extended (ctrl+t to disable)"#;

    /// テーマ選択の次に出るログイン方法選択（未認証の config dir）
    const LOGIN_CHOICE: &str = r#"Welcome to Claude Code v2.1.220
 Claude Code can be used with your Claude subscription or billed based on API usage through your
 Console account.
 Select login method:
 ❯ 1. Claude account with subscription · Pro, Max, Team, or Enterprise
   2. Anthropic Console account · API usage billing
   3. 3rd-party platform · Amazon Bedrock, Microsoft Foundry, or Vertex AI"#;

    #[test]
    fn 初回テーマ選択を入力欄と誤認しない() {
        let lines = screen(THEME_CHOICE);
        assert!(is_choice_dialog(&lines), "選択ダイアログとして検出する");
        // 旧実装はここで Some("2. Dark mode ✔") を返し、プロンプトを貼って食わせていた
        assert_eq!(input_line(&lines), None, "入力欄としては返さない");
        assert_eq!(detect(&lines), ClaudeScreen::ChoiceDialog);
        // 文言ベースの既存判定では拾えない（構造判定が必要な理由の固定）
        assert!(!is_trust_dialog(&lines));
        assert!(!is_bypass_dialog(&lines));
    }

    #[test]
    fn ログイン方法選択を入力欄と誤認しない() {
        let lines = screen(LOGIN_CHOICE);
        assert!(is_choice_dialog(&lines));
        assert_eq!(input_line(&lines), None);
        assert_eq!(detect(&lines), ClaudeScreen::ChoiceDialog);
        assert!(!is_trust_dialog(&lines));
    }

    #[test]
    fn 選択ダイアログでは残留判定が常にfalseになる() {
        // 貼り付けたテキストはダイアログに食われて画面に出ない。旧実装は
        // 「入力欄に残っていない = 送信成功」と判定していた（偽陽性の構造）。
        // input_line が None になることで text_in_input / input_residual も false になり、
        // 呼び出し側は「反映を確認できていない」と扱える
        let lines = screen(THEME_CHOICE);
        assert!(!text_in_input(&lines, "PROBE530 と 1 行だけ返して"));
        assert!(!input_residual(&lines, "PROBE530 と 1 行だけ返して"));
    }

    #[test]
    fn 通常の入力欄は選択ダイアログと判定しない() {
        // 空 / プレースホルダ / 入力中のいずれも従来どおり入力欄として扱う
        assert!(!is_choice_dialog(&screen(READY_PLACEHOLDER)));
        assert!(!is_choice_dialog(&screen(READY_BARE)));
        assert!(!is_choice_dialog(&screen(INPUT_PENDING)));
        assert!(!is_choice_dialog(&screen(CODEX_READY)));
        assert!(!is_choice_dialog(&screen(AGY_READY)));
        assert_eq!(detect(&screen(READY_PLACEHOLDER)), ClaudeScreen::Ready);
        assert_eq!(input_line(&screen(AGY_READY)), Some(""));
    }

    #[test]
    fn 応答本文の箇条書きは選択ダイアログと判定しない() {
        // 会話ログに番号付きリストがあっても、最下部の入力欄が空なら通常画面
        let lines = screen(
            "⏺ 手順は次のとおり:\n  1. まず build する\n  2. 次に test する\n\n\
             ────────────\n❯\n────────────\n  ctx  20% ██░░░░░░░░",
        );
        assert!(!is_choice_dialog(&lines));
        assert_eq!(input_line(&lines), Some(""));
    }

    #[test]
    fn 既存の選択ダイアログも構造判定で拾える() {
        // trust / bypass / permission は専用判定が先に効くが、構造としても選択肢
        // （= 入力欄ではない）。input_line が None になり誤貼り付けを防ぐ
        for (name, s) in [
            ("trust", TRUST_DIALOG),
            ("bypass", BYPASS_DIALOG),
            ("permission", CLAUDE_BASH_PERMISSION),
            ("agy permission", AGY_PERMISSION_DIALOG),
            ("codex trust", CODEX_TRUST_DIALOG),
        ] {
            let lines = screen(s);
            assert!(is_choice_dialog(&lines), "{name} は選択ダイアログ");
            assert_eq!(input_line(&lines), None, "{name} は入力欄を返さない");
        }
    }

    #[test]
    fn 通常画面をpermission_dialogとして誤検知しない() {
        assert!(detect_permission_dialog(&screen(READY_BARE)).is_none());
        assert!(detect_permission_dialog(&screen(CODEX_READY)).is_none());
        assert!(detect_permission_dialog(&screen(AGY_READY)).is_none());
        assert!(detect_permission_dialog(&screen(AGY_BUSY)).is_none());
    }

    // --- #577: 「本文の問いかけ」と「実在するダイアログ」の切り分け ---

    /// worker が **本文で** 確認してきた画面（入力欄は空のまま最下部に見えている）。
    /// permission ダイアログの文言と番号付き選択肢を両方含むので、文言だけの判定では
    /// ダイアログと区別できない。これを permission 扱いすると master は
    /// `respond`（番号キー送信）を試み、実際には入力欄へ数字が打ち込まれる
    const QUESTION_WITH_CHOICES: &str = r#"⏺ 移行スクリプトの準備ができました。

  Do you want to proceed?
  1. Yes, run the migration now
  2. No, stop here

────────────────────────────────────────────────
❯
────────────────────────────────────────────────
  claude-opus-5 · ctx 23%"#;

    #[test]
    fn issue577_本文の問いかけをpermissionダイアログと誤検知しない() {
        let lines = screen(QUESTION_WITH_CHOICES);
        // 入力欄が最下部に生きている = ダイアログは入力を奪っていない
        assert_eq!(input_line(&lines), Some(""));
        assert!(!is_choice_dialog(&lines));
        assert!(
            detect_permission_dialog(&lines).is_none(),
            "文言が一致しても実在検査で落ちる"
        );
    }

    #[test]
    fn issue577_実在するダイアログは引き続き検知する() {
        // 実採取ベースの 4 画面（claude Bash / claude ファイル / claude 罫線ボックス /
        // agy）はいずれも選択カーソルが最下部 = 入力欄を奪っている
        for (name, s) in [
            ("claude bash", CLAUDE_BASH_PERMISSION),
            ("claude file", CLAUDE_FILE_PERMISSION),
            ("claude banner", CLAUDE_DIALOG_WITH_BANNER),
            ("agy", AGY_PERMISSION_DIALOG),
        ] {
            let lines = screen(s);
            assert!(is_choice_dialog(&lines), "{name} は入力欄を奪っている");
            assert!(
                detect_permission_dialog(&lines).is_some(),
                "{name} は permission ダイアログとして検知される"
            );
        }
    }

    // --- #748: 選択肢ダイアログの一般化（種別分類） ---

    /// claude の usage limit 対処ダイアログ。
    /// **文言は claude v2.1.220 バイナリ内の実文字列**（`What do you want to do?` /
    /// `Stop and wait for limit to reset` / `Upgrade to Max 20x for higher session limits
    /// every month`）、**レイアウトは実採取の `/model` 選択ダイアログ**から合成した
    /// （実機を limit まで使い切らずに再現できないため。#748 のコメントに経緯を記録）
    const CLAUDE_LIMIT_DIALOG: &str = r#"⏺ 続けて実装します
  ⎿  Claude usage limit reached. Your limit will reset at 3am.

▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   What do you want to do?

   ❯ 1. Stop and wait for limit to reset
     2. Upgrade to Max 20x for higher session limits every month
     3. Continue with usage credits

   Enter to confirm · Esc to cancel"#;

    /// `/model` のモデル選択（#748 実採取。permission でも limit でもない一般の選択）
    const MODEL_SELECT: &str = r#"▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Select model
   Switch between Claude models.

     1. Default (recommended)  Opus 5 with 1M context
   ❯ 2. Opus (1M context)      Opus 5 with 1M context
     3. Sonnet                 Sonnet 5 · Efficient for routine tasks

   Enter to set as default · Esc to cancel"#;

    /// plan モードの実行確認（#748 実採取）
    const PLAN_CONFIRM: &str = r#"  ────────────────────────────────────────────────────────────────────
   Claude has written up a plan and is ready to execute. Would you like to proceed?

   ❯ 1. Yes, and use auto mode
     2. Yes, manually approve edits
     3. Tell Claude what to change"#;

    /// `/mcp` の一覧（#748 実採取。**番号なし** = 番号キーが無反応なダイアログ）
    const MCP_LIST: &str = r#"▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Manage MCP servers
   3 servers

     User MCPs
   ❯ context7 · ✔ connected · 2 tools
     filesystem · ✔ connected · 14 tools
     tako · ✔ connected · 133 tools

   ↑/↓ to navigate · Enter to confirm · Esc to cancel"#;

    #[test]
    fn issue748_limitダイアログをusage_limitとして分類する() {
        let lines = screen(CLAUDE_LIMIT_DIALOG);
        let dialog = detect_choice_dialog(&lines).expect("検知される");
        assert_eq!(dialog.kind, DialogKind::UsageLimit);
        assert!(dialog.numbered, "番号キーで選べる");
        assert_eq!(dialog.options.len(), 3);
        assert_eq!(dialog.options[0].label, "Stop and wait for limit to reset");
        assert_eq!(dialog.highlighted, Some(0));
        assert_eq!(dialog.kind.recommended_action(), "respond_wait");
        // permission ではないので承認カード / permission_dialog には出さない（既存互換）
        assert!(detect_permission_dialog(&lines).is_none());
        // #748 観測 1: 選択肢テキストを入力欄と見なさない
        assert_eq!(input_line(&lines), None);
    }

    #[test]
    fn issue748_モデル選択とplan確認とmcp一覧を種別つきで検知する() {
        for (name, src, kind, numbered) in [
            ("model", MODEL_SELECT, DialogKind::Select, true),
            ("plan", PLAN_CONFIRM, DialogKind::PlanConfirm, true),
            ("mcp", MCP_LIST, DialogKind::Select, false),
        ] {
            let lines = screen(src);
            let dialog =
                detect_choice_dialog(&lines).unwrap_or_else(|| panic!("{name} が検知されない"));
            assert_eq!(dialog.kind, kind, "{name} の種別");
            assert_eq!(dialog.numbered, numbered, "{name} の番号キー可否");
            assert!(dialog.highlighted.is_some(), "{name} のハイライト");
            // permission ダイアログとしては出さない（master の対応が別）
            assert!(detect_permission_dialog(&lines).is_none(), "{name}");
            // 入力欄を奪っている = プロンプトを貼ってはいけない
            assert_eq!(input_line(&lines), None, "{name}");
            assert_eq!(detect(&lines), ClaudeScreen::ChoiceDialog, "{name}");
        }
    }

    /// #1143 実採取（2026-09-06。claude 2.1.258 / 25 桁 × 40 行）。
    /// ダイアログがペインより高いので選択カーソルもキー案内も画面に無く、
    /// ラベルは claude 自身が `…` で切り詰めている
    const MODEL_SELECT_NARROW: &str = r#"           k

▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Select model
   Switch between
   Claude models. Your
   pick becomes the
   default for new
   sessions. For
   other/previous
   model names,
   specify with
   --model.

     1. Defaul…  Opus
                 5
                 with
                 1M co
                 ntext
                 ·
                 Best
                 for
                 every
                 day,
                 compl
                 ex
                 tasks
     2. Opus (…  Opus
                 5
                 with
                 1M co
                 ntext
                 ·
                 Best
                 for
                 every
                 day,
                 compl
                 ex
                 tasks ↓"#;

    #[test]
    fn issue1143_狭いモデルセレクタを種別つきで検知して申告を載せる() {
        let lines = screen(MODEL_SELECT_NARROW);
        let dialog = detect_choice_dialog(&lines).expect("狭い /model が検知されない");
        assert_eq!(dialog.kind, DialogKind::Select);
        assert!(dialog.numbered, "番号キーで確定できる");
        assert!(!dialog.cursor_visible, "カーソルは画面外");
        assert_eq!(dialog.highlighted, None, "位置は分からない");
        assert!(dialog.labels_truncated(), "ラベルが切り詰められている");
        assert_eq!(dialog.labels(), vec!["Defaul…", "Opus (…"]);
        // 入力欄は奪われている = プロンプトを貼ってはいけない（#577 の契約）
        assert_eq!(input_line(&lines), None);
        assert_eq!(detect(&lines), ClaudeScreen::ChoiceDialog);
        // permission ではないので承認カードには出さない
        assert!(detect_permission_dialog(&lines).is_none());
    }

    #[test]
    fn issue1143_jsonは切り詰めとカーソル可視をmasterへ伝える() {
        // CLI（watch / respond）と MCP（read_pane / worker_status）が同じ形を読む
        let dialog = detect_choice_dialog(&screen(MODEL_SELECT_NARROW)).expect("検知される");
        let json = dialog.to_json();
        assert_eq!(json["cursor_visible"], serde_json::json!(false));
        assert_eq!(json["labels_truncated"], serde_json::json!(true));
        assert_eq!(json["highlighted"], serde_json::Value::Null);
        let options = json["options"].as_array().expect("options");
        assert_eq!(options.len(), 2);
        assert_eq!(options[0]["number"], serde_json::json!(1));
        assert_eq!(options[0]["label_truncated"], serde_json::json!(true));

        // 従来画面では今までどおり（カーソルが見えていて切り詰めも無い）
        let wide = detect_choice_dialog(&screen(MODEL_SELECT)).expect("検知される");
        let wide_json = wide.to_json();
        assert_eq!(wide_json["cursor_visible"], serde_json::json!(true));
        assert_eq!(wide_json["labels_truncated"], serde_json::json!(false));
        assert!(wide_json["options"]
            .as_array()
            .expect("options")
            .iter()
            .all(|o| o["label_truncated"] == serde_json::json!(false)));
    }

    #[test]
    fn issue748_permission系は種別permissionで既存apiと一致する() {
        for (name, src) in [
            ("claude bash", CLAUDE_BASH_PERMISSION),
            ("claude file", CLAUDE_FILE_PERMISSION),
            ("claude banner", CLAUDE_DIALOG_WITH_BANNER),
            ("agy", AGY_PERMISSION_DIALOG),
        ] {
            let lines = screen(src);
            let dialog = detect_choice_dialog(&lines).expect(name);
            assert_eq!(dialog.kind, DialogKind::Permission, "{name}");
            let legacy = detect_permission_dialog(&lines).expect(name);
            assert_eq!(legacy.options, dialog.labels(), "{name} の選択肢が一致");
            assert_eq!(legacy.highlighted, dialog.highlighted, "{name}");
            assert_eq!(legacy.command, dialog.title, "{name}");
        }
    }

    #[test]
    fn issue748_trustとbypassは自動承諾扱いで種別が分かれる() {
        let trust = detect_choice_dialog(&screen(TRUST_DIALOG)).expect("検知される");
        assert_eq!(trust.kind, DialogKind::Trust);
        assert!(
            trust.kind.auto_accepted(),
            "tako が承諾するので master は触らない"
        );
        let bypass = detect_choice_dialog(&screen(BYPASS_DIALOG)).expect("検知される");
        assert_eq!(bypass.kind, DialogKind::Bypass);
        assert!(bypass.kind.auto_accepted());
    }

    #[test]
    fn issue1263_auto_mode確認は種別selectで応答対象になる() {
        let lines = screen(TEACH_AUTO_MODE_DIALOG);
        let dialog = detect_choice_dialog(&lines).expect("検知される（#1263）");
        assert_eq!(
            dialog.kind,
            DialogKind::Select,
            "文言はどの特別扱いにも当たらない = 既定の select"
        );
        assert!(dialog.numbered, "番号キーで確定できる");
        assert!(dialog.cursor_visible, "選択カーソルは画面に在る");
        assert_eq!(dialog.highlighted, Some(0));
        assert_eq!(dialog.labels(), vec!["Yes", "Not now", "Don't show again"]);
        assert_eq!(
            dialog.kind.recommended_action(),
            "respond",
            "master が respond で選ぶ（tako は勝手に潰さない）"
        );
        assert!(
            !dialog.kind.auto_accepted(),
            "auto mode の学習可否はユーザーの選択なので自動承諾しない"
        );
        // 空の入力欄はダイアログに奪われている扱いになる（= 送達がここへ打ち込まない）
        assert!(
            input_line(&lines).is_none(),
            "空の入力欄を「入力できる状態」と誤認しない"
        );
        assert!(is_choice_dialog(&lines));
    }

    #[test]
    fn issue1223_番号なし二択の信頼ダイアログも種別と選択肢が取れる() {
        let lines = screen(TRUST_DIALOG_NO_NUMBER);
        // 入力欄はダイアログに奪われている（プロンプト送信不可）
        assert!(is_choice_dialog(&lines));
        assert!(is_trust_dialog(&lines));
        assert_eq!(detect(&lines), ClaudeScreen::TrustDialog);
        assert!(
            input_line(&lines).is_none(),
            "選択カーソルを入力欄と誤認しない"
        );

        let dialog = detect_choice_dialog(&lines).expect("検知される");
        assert_eq!(dialog.kind, DialogKind::Trust);
        assert!(!dialog.numbered, "番号キーでは確定できない");
        assert_eq!(
            dialog.labels(),
            vec!["No, exit", "Yes, I trust this folder"]
        );
        // 既定は `No, exit`。ここを取り違えると worker を落とす
        assert_eq!(dialog.highlighted, Some(0));
        assert!(dialog.cursor_visible);
        assert!(!dialog.labels_truncated(), "ラベル一致で確定できる");
    }

    // --- #1236: 自動承諾はハイライトを見てから確定する ---

    /// 番号なし信頼ダイアログでカーソルを 1 つ下げた画面（`Down` を送った後の姿）。
    /// #1223 の `TRUST_DIALOG_NO_NUMBER` と同じ並びで、選択カーソルだけが動いている
    const TRUST_DIALOG_NO_NUMBER_MOVED: &str = r#" Quick safety check: Is this a project you created or one you trust? (Like your own code, a well-known open source
 project, or work from your team). If not, take a moment to review what's in this folder first.

 Claude Code'll be able to read, edit, and execute files here.

 Security guide

   No, exit
 > Yes, I trust this folder

 Enter to confirm · Esc to cancel"#;

    #[test]
    fn issue1236_番号なしの信頼ダイアログは承諾側へ動かしてから確定する() {
        // ① 既定は `No, exit`（添字 0）なので、まず ↓ を 1 回
        let lines = screen(TRUST_DIALOG_NO_NUMBER);
        assert_eq!(
            accept_step_with(&lines, false),
            AcceptStep::Move {
                key: "Down",
                steps: 1
            },
            "素の Enter は `No, exit` を確定して claude を終了させる"
        );
        // ② 動いた画面を読み直すと承諾側に乗っている = ここで初めて Enter
        let moved = screen(TRUST_DIALOG_NO_NUMBER_MOVED);
        let dialog = detect_choice_dialog(&moved).expect("検知される");
        assert_eq!(dialog.highlighted, Some(1), "カーソルが承諾側へ動いている");
        assert_eq!(accept_step_with(&moved, false), AcceptStep::Confirm);
    }

    #[test]
    fn issue1236_既定が承諾側のダイアログは従来どおりenter一回() {
        // claude の番号つき旧形（`❯ 1. Yes, I trust this folder`）
        assert_eq!(
            accept_step_with(&screen(TRUST_DIALOG), false),
            AcceptStep::Confirm
        );
        // codex（`› 1. Yes, continue`）
        assert_eq!(
            accept_step_with(&screen(CODEX_TRUST_DIALOG), false),
            AcceptStep::Confirm
        );
        // agy（番号なしで承諾側が最上段 = 動かす必要が無い）
        assert_eq!(
            accept_step_with(&screen(AGY_TRUST_DIALOG), false),
            AcceptStep::Confirm
        );
    }

    #[test]
    fn issue1236_bypass確認も同じ規則で承諾側を確定する() {
        // #407 の実測は「↓ + Enter」。ハイライトを読む形でも同じ手になる
        let lines = screen(BYPASS_DIALOG);
        assert_eq!(
            accept_step_with(&lines, false),
            AcceptStep::Move {
                key: "Down",
                steps: 1
            }
        );
    }

    #[test]
    fn issue1236_承諾側が読めない画面ではenterを送らない() {
        // 文言だけは信頼ダイアログだが選択肢の構造が無い（描画途中・未知の形）
        let half_drawn = screen(" Do you trust the files in this folder?");
        assert!(is_trust_dialog(&half_drawn), "文言では信頼ダイアログ");
        assert_eq!(
            accept_step_with(&half_drawn, false),
            AcceptStep::Blocked("no_choice_list")
        );

        // 承諾側の選択肢が無い（拒否だけが並ぶ形）
        let no_accept = screen(
            " Do you trust the files in this folder?\n\n > No, exit\n   Not now\n\n Enter to confirm",
        );
        assert_eq!(
            accept_step_with(&no_accept, false),
            AcceptStep::Blocked("no_accept_option")
        );

        // 承諾側が複数（どれを確定すべきか決められない）
        let ambiguous = screen(
            " Do you trust the files in this folder?\n\n > No, exit\n   Yes, once\n   Yes, always\n\n Enter to confirm",
        );
        assert_eq!(
            accept_step_with(&ambiguous, false),
            AcceptStep::Blocked("no_accept_option")
        );

        // 許可ダイアログ（`Do you want to proceed?`）は自動承諾の対象外。
        // 万一ここへ来ても種別で弾く（任意コマンドの承認を代行しない）
        assert_eq!(
            accept_step_with(&screen(AGY_PERMISSION_DIALOG), false),
            AcceptStep::Blocked("not_auto_accepted")
        );
    }

    #[test]
    fn issue1236_三択以上でも歩数と向きが合う() {
        // 承諾側が最下段（↓ を 2 回）
        let bottom = screen(
            " Do you trust the files in this folder?\n\n > No, exit\n   Ask me later\n   Yes, I trust this folder\n\n Enter to confirm",
        );
        assert_eq!(
            accept_step_with(&bottom, false),
            AcceptStep::Move {
                key: "Down",
                steps: 2
            }
        );
        // 承諾側が最上段でカーソルが最下段（↑ を 2 回 = 戻る向きも出る）
        let top = screen(
            " Do you trust the files in this folder?\n\n   Yes, I trust this folder\n   Ask me later\n > No, exit\n\n Enter to confirm",
        );
        assert_eq!(
            accept_step_with(&top, false),
            AcceptStep::Move {
                key: "Up",
                steps: 2
            }
        );
    }

    #[test]
    fn issue1236_承諾側が最下段でハイライト済みなら動かさない() {
        // 「下へ動かす」を決め打ちにしていると、ここで範囲外へ出て取り違える
        let landed = screen(
            " Do you trust the files in this folder?\n\n   No, exit\n   Ask me later\n > Yes, I trust this folder\n\n Enter to confirm",
        );
        assert_eq!(accept_step_with(&landed, false), AcceptStep::Confirm);
    }

    #[test]
    fn issue1236_画面が書き換わっても毎回読み直して合わせる() {
        // ① 送った矢印が飲まれてハイライトが戻った画面 → もう一度動かす
        let swallowed = screen(TRUST_DIALOG_NO_NUMBER);
        assert_eq!(
            accept_step_with(&swallowed, false),
            AcceptStep::Move {
                key: "Down",
                steps: 1
            }
        );
        // ② 並び順が入れ替わった画面 → 添字を覚えず**ラベルで**承諾側を引き直す
        let swapped = screen(
            " Do you trust the files in this folder?\n\n   Yes, I trust this folder\n > No, exit\n\n Enter to confirm",
        );
        let dialog = detect_choice_dialog(&swapped).expect("検知される");
        assert_eq!(dialog.highlighted, Some(1));
        assert_eq!(
            accept_step_with(&swapped, false),
            AcceptStep::Move {
                key: "Up",
                steps: 1
            },
            "承諾側が上に来たら ↑ へ向きが変わる"
        );
    }

    #[test]
    fn issue1236_legacyフラグで素のenterへ戻る() {
        // A/B（`TAKO_1236_LEGACY=1`）: ハイライトを見ずに Enter = #1236 の事故そのもの
        assert_eq!(
            accept_step_with(&screen(TRUST_DIALOG_NO_NUMBER), true),
            AcceptStep::Confirm
        );
        assert_eq!(
            accept_step_with(&screen(TRUST_DIALOG), true),
            AcceptStep::Confirm
        );
    }

    #[test]
    fn issue748_通常画面ではダイアログを検知しない() {
        for (name, src) in [
            ("claude ready", READY_BARE),
            ("claude placeholder", READY_PLACEHOLDER),
            ("claude 入力中", INPUT_PENDING),
            ("codex ready", CODEX_READY),
            ("agy ready", AGY_READY),
            ("キュー滞留", QUEUED_STRANDED),
            ("本文の問いかけ", QUESTION_WITH_CHOICES),
        ] {
            assert!(
                detect_choice_dialog(&screen(src)).is_none(),
                "{name} はダイアログではない"
            );
        }
    }

    #[test]
    fn issue748_ダイアログのjsonは共通形を返す() {
        let dialog = detect_choice_dialog(&screen(CLAUDE_LIMIT_DIALOG)).expect("検知される");
        let v = dialog.to_json();
        assert_eq!(v["kind"], "usage_limit");
        assert_eq!(v["numbered"], true);
        assert_eq!(v["highlighted"], 0);
        assert_eq!(v["recommended_action"], "respond_wait");
        assert_eq!(v["auto_accepted"], false);
        assert_eq!(v["options"][0]["number"], 1);
        assert_eq!(v["options"][0]["label"], "Stop and wait for limit to reset");
        assert_eq!(v["options"][0]["highlighted"], true);
        assert!(v["title"]
            .as_str()
            .unwrap()
            .contains("What do you want to do?"));
    }

    // --- 生成中のライブ表示（#719） ---

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn スピナー行から作業内容と経過時間とトークン数が取れる() {
        // 実採取（claude v2.1 系）
        let screen = lines(&[
            "⏺ 直しました",
            "",
            "✻ Manifesting… (5m 16s · ↓ 16.4k tokens)",
            "  ⎿  Tip: Use /btw to ask a quick side question",
        ]);
        assert_eq!(
            activity_line(&screen).as_deref(),
            Some("Manifesting… (5m 16s · ↓ 16.4k tokens)")
        );
    }

    #[test]
    fn 生成していないときはスピナー行を返さない() {
        let screen = lines(&["⏺ 直しました", "", "  ⎿  Tip: use /btw"]);
        assert!(activity_line(&screen).is_none());
    }

    #[test]
    fn フッターの残り時間表示はスピナーと誤認しない() {
        // 呼び出し側は入力欄より上だけを渡す約束だが、混ざっても拾わないこと
        let screen = lines(&[
            "  [Opus 5 · MAX]  user@example.com",
            "  5h   12% █░░░░░░░░░ (→4h44m)",
            "  ⏵⏵ auto mode on (shift+tab to cycle)",
        ]);
        assert!(activity_line(&screen).is_none());
    }

    #[test]
    fn 長い本文行はスピナーとして拾わない() {
        let long = format!("これは本文です (3s) {}", "あ".repeat(140));
        assert!(activity_line(&lines(&[&long])).is_none());
    }

    #[test]
    fn 直近のスピナー行を採る() {
        let screen = lines(&[
            "✻ Thinking… (1s · ↓ 0.1k tokens)",
            "⏺ 中間報告",
            "✻ Baking… (12s · ↓ 2.0k tokens)",
        ]);
        assert_eq!(
            activity_line(&screen).as_deref(),
            Some("Baking… (12s · ↓ 2.0k tokens)")
        );
    }
}

/// #3085: 送信の Enter の後の残りの確認が、スラッシュコマンドの窓の上に残った打った行のエコー
/// `❯ /名前` を入力欄の残りと読まないこと（窓へ Enter を打ち込まない）。
///
/// 窓の画面は Claude Code 2.1.323 の実物の写し（120 桁 × 20 行前後・一時の設定で窓を開いただけ・
/// 罫線の幅だけ詰めた）。`/login` の「Paste code here」は本物のログインを進めないので写しが無く、
/// 推定の形
#[cfg(test)]
mod issue3085_tests {
    use super::*;

    fn screen(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    /// 送信の Enter の**前**: 入力欄に `/resume` を打った形（入力欄の枠は実採取と同じ・下の候補は合成）
    const TYPED_RESUME: &str = r#"❯ /plugin

────────────────────────────────────────────────────────────
❯ /resume
────────────────────────────────────────────────────────────
  /resume                Resume a previous conversation
  ⏵⏵ auto mode on (shift+tab to cycle)"#;

    /// `/resume` の窓（写し `20-resume`）。窓の中にプロンプト記号の行が無く、最も下のプロンプト記号の行は
    /// 打った行のエコー `❯ /resume`
    const RESUME_WINDOW: &str = r#"⏺ Unknown command: /privacy-settings

❯ /ide
  ⎿  IDE selection cancelled

❯ /plugin

❯ /resume

────────────────────────────────────────────────────────────
  Resume session
  ╭──────────────────────────────────────────────────────╮
  │ ⌕ Search…                                            │
  ╰──────────────────────────────────────────────────────╯
    proj

   No conversations found in this project.
   Ctrl+A to show all projects

    Ctrl+A to show all projects · Ctrl+B to only show current branch · Type to search · Esc to cancel"#;

    /// `/permissions` の窓（写し `20-permissions`）。本文の先頭 10 文字は `/permissio`
    const PERMISSIONS_WINDOW: &str = r#" ▝▝   ▝▝   /tmp/proj

▎ Auto mode is now Claude Code's default permission mode.
▎ Auto mode lets Claude handle permission prompts automatically. Claude checks each tool call for risky actions and
▎ prompt injection before executing, runs the ones it assesses as lower-risk, and blocks the rest.
▎ https://code.claude.com/docs/en/permission-modes

❯ /permissions

────────────────────────────────────────────────────────────
  Permissions  Recently blocked   Allow   Ask   Deny   Auto mode   Workspace

  Claude Code won't ask before using allowed tools.
  ╭───────────────────────────────────────────────╮
  │ ⌕ Search…                                     │
  ╰───────────────────────────────────────────────╯

    1. Add a new rule…

  ←/→ to switch · ↓ to select · Esc to cancel"#;

    /// `/effort` の窓（写し `20-effort`）。スライダーの線 `──▲──` は入力欄の枠ではない
    const EFFORT_WINDOW: &str = r#"
❯ /plugin

❯ /resume
  ⎿  Resume cancelled

❯ /theme
  ⎿  Theme picker dismissed

❯ /effort

────────────────────────────────────────────────────────────
  Effort

                             Faster                             Smarter
                             ──────────▲───────────────────────────────      Ultracode  off
                             low     medium     high     xhigh      max      Tab to toggle


  ←/→ to adjust · Enter to confirm · s for this session only · Esc to cancel"#;

    /// `/login` で方法を選んだ後（推定の形）。`Paste code here if prompted >` の `>` は行末なので
    /// プロンプト記号の行に当たらず、最も下のプロンプト記号の行はエコー `❯ /login`
    const LOGIN_PASTE_CODE: &str = r#"❯ /config
  ⎿  Config dialog dismissed

❯ /login

────────────────────────────────────────────────────────────
  Login

  Browser didn't open? Use the url below to sign in (c to copy)

  https://claude.ai/oauth/authorize?code=true&client_id=example

  Paste code here if prompted >"#;

    /// `/login` の方法の選択（写し `20-login`）= 選択肢ダイアログ
    const LOGIN_METHOD: &str = r#"❯ /config
  ⎿  Config dialog dismissed

❯ /login

────────────────────────────────────────────────────────────
  Login

  Claude Code can be used with your Claude subscription or billed based on API usage through your Console account.

  Select login method:

  ❯ 1. Claude account with subscription · Individual, Team, or Enterprise
    2. Anthropic Console account · API usage billing
    3. 3rd-party platform · Amazon Bedrock, Microsoft Foundry, Google Vertex AI

  Esc to cancel"#;

    /// `/hooks` の窓（写し `20-hooks`）。窓のカーソル行 `  ❯ All events` が最も下のプロンプト記号の行
    const HOOKS_WINDOW: &str = r#"❯ /usage
  ⎿  Settings dialog dismissed

❯ /hooks

────────────────────────────────────────────────────────────
  Hooks
  no hooks yet

  This menu is read-only. To add or change a hook, edit settings.json or ask Claude. Learn more

  ❯ All events

  Enter to view · Esc to close"#;

    /// Enter の直後でまだ窓が描かれていない（エコーだけで窓も入力欄も無い）画面
    const ECHO_ONLY: &str = r#"❯ /plugin

❯ /resume
"#;

    /// 本当に Enter を取りこぼした `/compact`（罫線に挟まれた入力欄に本文が残っている）
    const COMPACT_PENDING: &str = r#"⏺ 了解しました。

✻ Cooked for 3s

────────────────────────────────────────────────────────────
❯ /compact
────────────────────────────────────────────────────────────
  /compact     Clear conversation history but keep a summary in context
  ⏵⏵ auto mode on (shift+tab to cycle)"#;

    /// 複数行の本文が残った入力欄（続きの行と空行を挟んで下の罫線）
    const MULTILINE_PENDING: &str = r#"⏺ 前の返答

────────────────────────────────────────────────────────────
❯ first line of the request

  third line of the request
────────────────────────────────────────────────────────────
  ctx   3% ░░░░░░░░░░"#;

    /// 実採取の入力欄（`tests` の同名の画面の写し）
    const INPUT_PENDING: &str = r#"────────────────────────────────────────────────────
❯ say only: ok
────────────────────────────────────────────────────
  ctx   0% ░░░░░░░░░░"#;

    const INPUT_PENDING_PASTED: &str = r#"────────────────────────────────────────────────────
❯ [Pasted text #1 +3 lines]
────────────────────────────────────────────────────
  paste again to expand"#;

    /// 歓迎の箱の下端の直下にエコーが来た窓（箱の角は入力欄の枠と読まない）
    const ECHO_UNDER_WELCOME_BOX: &str = r#"╭─── Claude Code v2.1.198 ───────────────────────╮
│  Welcome back!                                 │
╰────────────────────────────────────────────────╯
❯ /resume

────────────────────────────────────────────────────────────
  Resume session

   No conversations found in this project."#;

    /// 送る前の形を控え、送った後の画面で残りを読む（修正前・修正後の両方）
    fn residual_ab(before: &str, after: &str, prompt: &str) -> (bool, bool) {
        let shape = input_box_shape(&screen(before));
        let after = screen(after);
        (
            residual_after_enter_with(&after, prompt, shape, true),
            residual_after_enter_with(&after, prompt, shape, false),
        )
    }

    #[test]
    fn 打った行の入力欄は罫線つきの形() {
        assert_eq!(
            input_box_shape(&screen(TYPED_RESUME)),
            Some(InputBoxShape::Framed)
        );
        assert_eq!(
            input_box_shape(&screen(COMPACT_PENDING)),
            Some(InputBoxShape::Framed)
        );
        assert_eq!(
            input_box_shape(&screen(MULTILINE_PENDING)),
            Some(InputBoxShape::Framed)
        );
    }

    #[test]
    fn resumeの窓のエコーを残りと読まない() {
        // 修正前: 窓の上のエコー `❯ /resume` を入力欄の残りと読む = 窓へ Enter を送り直す
        // （下の `legacy` の腕）。#3087 で入力欄の読み手（`input_line`）自体がエコーを入力欄と
        // 読まなくなったので、`input_residual` も残りと読まない
        assert!(!input_residual(&screen(RESUME_WINDOW), "/resume"));
        let (legacy, fixed) = residual_ab(TYPED_RESUME, RESUME_WINDOW, "/resume");
        assert!(legacy, "修正前の腕は残りと読む（#3085 の症状）");
        assert!(
            !fixed,
            "罫線に挟まれた入力欄が消えた = 届いた（Enter を送り直さない）"
        );
    }

    #[test]
    fn permissionsの窓のエコーを残りと読まない() {
        assert_eq!(prompt_head("/permissions"), "/permissio");
        let (legacy, fixed) = residual_ab(TYPED_RESUME, PERMISSIONS_WINDOW, "/permissions");
        assert!(legacy);
        assert!(!fixed);
    }

    #[test]
    fn effortの窓のエコーとスライダーの線を残りと読まない() {
        let (legacy, fixed) = residual_ab(TYPED_RESUME, EFFORT_WINDOW, "/effort");
        assert!(legacy);
        assert!(!fixed);
    }

    #[test]
    fn loginのpaste_codeの画面のエコーを残りと読まない() {
        let (legacy, fixed) = residual_ab(TYPED_RESUME, LOGIN_PASTE_CODE, "/login");
        assert!(legacy, "修正前は Paste code の欄へ Enter を 4 回入れていた");
        assert!(!fixed);
    }

    #[test]
    fn 窓がまだ描かれずエコーだけの画面も残りと読まない() {
        let (legacy, fixed) = residual_ab(TYPED_RESUME, ECHO_ONLY, "/resume");
        assert!(legacy);
        assert!(!fixed);
    }

    #[test]
    fn 歓迎の箱の角を入力欄の枠と読まない() {
        let (legacy, fixed) = residual_ab(TYPED_RESUME, ECHO_UNDER_WELCOME_BOX, "/resume");
        assert!(legacy);
        assert!(!fixed);
    }

    #[test]
    fn 選択肢ダイアログと窓のカーソル行は今どおり残りと読まない() {
        for (after, prompt) in [(LOGIN_METHOD, "/login"), (HOOKS_WINDOW, "/hooks")] {
            let (legacy, fixed) = residual_ab(TYPED_RESUME, after, prompt);
            assert!(!legacy, "{prompt}: 修正前も残りと読まない");
            assert!(!fixed, "{prompt}: 修正後も残りと読まない");
        }
    }

    #[test]
    fn ふつうの入力欄に本文が残れば今どおり送り直す() {
        // 対照: 罫線に挟まれた入力欄に字が残っている = Enter を取りこぼした
        let (legacy, fixed) = residual_ab(COMPACT_PENDING, COMPACT_PENDING, "/compact");
        assert!(legacy && fixed, "本当に取りこぼした /compact は送り直す");
        let (legacy, fixed) = residual_ab(
            MULTILINE_PENDING,
            MULTILINE_PENDING,
            "first line of the request\n\nthird line of the request",
        );
        assert!(legacy && fixed, "複数行の本文（空行を挟む）も残りと読む");
        // 実採取の入力欄（1 行・paste の畳み。`tests` の INPUT_PENDING / INPUT_PENDING_PASTED と同じ）
        for (fixture, prompt) in [
            (INPUT_PENDING, "say only: ok"),
            (INPUT_PENDING_PASTED, "line one\nline two\nline three"),
        ] {
            let (legacy, fixed) = residual_ab(fixture, fixture, prompt);
            assert!(legacy && fixed, "{prompt}");
        }
    }

    #[test]
    fn 送った後に空の入力欄へ戻れば届いた() {
        let after = r#"❯ /compact

⏺ Compacted.

────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────
  ctx   1% ░░░░░░░░░░"#;
        let (legacy, fixed) = residual_ab(COMPACT_PENDING, after, "/compact");
        assert!(!legacy && !fixed);
    }

    #[test]
    fn 罫線の無い入力欄は従来どおり最も下のプロンプト記号の行を見る() {
        // codex（`›`）は入力欄に枠が無い。写しが無いので判定は変えない（#3085 の範囲外）
        let codex = r#"• DONE_PROBE
────────────────────────────────────────────────────
› Reply with exactly: PROBE_OK (nothing else)
  gpt-5.6-sol high · /private/tmp/example/workdir"#;
        let lines = screen(codex);
        assert_eq!(input_box_shape(&lines), Some(InputBoxShape::Bare));
        for shape in [Some(InputBoxShape::Bare), None] {
            assert!(residual_after_enter_with(
                &lines,
                "Reply with exactly: PROBE_OK (nothing else)",
                shape,
                false
            ));
            assert_eq!(
                residual_after_enter_with(&screen(RESUME_WINDOW), "/resume", shape, false),
                input_residual(&screen(RESUME_WINDOW), "/resume"),
                "形が分からないときは修正前と同じ答え"
            );
        }
        // agy の入力欄は claude と同じく枠つき（実採取）
        let agy = r#"────────────────────────────────────────────────────
> Run this shell command
────────────────────────────────────────────────────
? for shortcuts                                     Claude Opus 4.6 (Thinking)"#;
        assert_eq!(input_box_shape(&screen(agy)), Some(InputBoxShape::Framed));
    }

    #[test]
    fn 選択肢ダイアログの間は形を控えない() {
        assert_eq!(input_box_shape(&screen(LOGIN_METHOD)), None);
    }

    #[test]
    fn 入力欄の枠の罫線は横線だけ() {
        assert!(is_input_frame_rule("────────"));
        assert!(is_input_frame_rule("  ━━━━━━  "));
        assert!(!is_input_frame_rule("╰────────╯"));
        assert!(!is_input_frame_rule("──────▲──────"));
        assert!(!is_input_frame_rule("──"));
        assert!(!is_input_frame_rule(""));
    }

    #[test]
    fn 門は検証プロセスの外ではenvを読まない() {
        assert!(!issue3085_legacy_in(false));
    }

    #[test]
    fn legacyの門はenvで修正前の判定へ戻る() {
        if tako_core::run_alone!(legacyの門はenvで修正前の判定へ戻る) {
            return;
        }
        let shape = input_box_shape(&screen(TYPED_RESUME));
        let window = screen(RESUME_WINDOW);
        assert!(!issue3085_legacy());
        assert!(!residual_after_enter(&window, "/resume", shape));
        std::env::set_var(ISSUE3085_LEGACY_ENV, "1");
        assert!(issue3085_legacy());
        assert!(residual_after_enter(&window, "/resume", shape));
        std::env::remove_var(ISSUE3085_LEGACY_ENV);
    }
}
