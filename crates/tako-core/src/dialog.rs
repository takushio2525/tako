//! 選択肢ダイアログの**構造検知**（Issue #748）。
//!
//! エージェント TUI（claude / codex / agy）は「選択カーソル + 選択肢の並び」で
//! 入力欄を奪うダイアログを出す。種類は permission（ツール承認）だけではなく、
//! usage limit の対処選択・`/model` のモデル選択・`/mcp` のサーバー一覧・
//! plan モードの実行確認・AskUserQuestion の質問など多岐にわたる。
//!
//! **文言リストでは網羅できない**（#530 の教訓）。ここでは画面テキストの
//! 構造だけを見て「選択肢の並びが入力欄を奪っているか」を判定する。
//! 種別の分類（permission / usage_limit …）は文言に依るので、
//! そちらは `tako-control::claude_tui::detect_choice_dialog` の責務に分ける。
//!
//! # 検知の 3 経路（いずれも実採取画面が根拠。証拠は #748 / #1143）
//!
//! 1. **番号つき**: カーソル行の中身が `N. …` で、画面に番号つき行が 2 つ以上
//!    ```text
//!     Do you want to proceed?
//!     ❯ 1. Yes
//!       2. Yes, and don’t ask again for: perl *
//!       3. No
//!    ```
//! 2. **番号なし**（`/mcp` の一覧・agy の信頼ダイアログ）: カーソル行の中身の
//!    開始列に**揃った兄弟行が隣接して 2 つ以上**ある。ただしカーソル行が
//!    上下とも罫線で挟まれていれば入力欄とみなして棄却する（複数行入力の誤検知防止）
//!    ```text
//!       ❯ context7 · ✔ connected · 2 tools
//!         coplay-mcp · ✔ connected · 98 tools
//!         filesystem · ✔ connected · 14 tools
//!    ```
//! 3. **カーソルなしの番号つき**（#1143。狭いペインの `/model` セレクタ）:
//!    ダイアログがペインより高いと claude は箱を上端から描いて下を切り捨てるので、
//!    **選択カーソルの行が画面の外へ出る**（入力欄も描かれない）。番号つきの連なり
//!    そのものを anchor にする。詳細と拒否条件は [`detect_choice_list_in`]
//!    ```text
//!    ▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔   ← 箱の上端は見えている
//!       Select model
//!         1. Defaul…  Opus       ← ラベルは claude 自身が `…` で切り詰める
//!                     5
//!                     1M co      ← 説明列はセル単位で割れる（語境界ではない）
//!         2. Opus (…  Opus
//!                     …          ← 画面はここで尽きる（カーソルは 4. の行）
//!    ```
//!
//! 4. **空の入力欄の上の番号つき**（#1263。claude の auto mode 環境学習の確認）:
//!    番号つき 3 択の**下に空の入力欄が描かれる**形。最下部のカーソル行は入力欄なので
//!    経路 1 の起点にならず、旧実装はそこで打ち切っていた（`choice_dialog` が null =
//!    watch も `WORKER_DIALOG` を出せない）。詳細と拒否条件は
//!    [`numbered_above_empty_input`]
//!    ```text
//!      Teach auto mode about your environment?
//!
//!      ❯ 1. Yes
//!        2. Not now
//!        3. Don't show again
//!
//!      Enter to confirm · Esc to cancel
//!    ────────────────────────────────
//!    ❯                                ← 空の入力欄（ダイアログの外）
//!    ────────────────────────────────
//!    ```
//!
//! # スクロールする並び（#3088。claude 2.1.323 の写し）
//!
//! 長い並びは数行の窓で描かれ、窓の外の続きは**選択カーソルの列の矢印**と並びの端の
//! **「残り N 件」の行**で示される。矢印の行は端の選択肢として並びに入れ（[`strip_indent`]）、
//! 残りの行は選択肢にせず隠れた数として返す（[`ChoiceList::hidden`]）
//! ```text
//!   ❯ 1. Default (recommended) ✔  Use the default model …
//!     2. Opus                     Opus 5.5 · …
//!   ↓ 3. Fable                    Fable 5.2 · …     ← 窓の最後の行（印の後ろが選択肢）
//!      … +2 models                                  ← 窓の下に 2 件
//! ```
//!
//! # 番号キーの実測（#748。claude v2.1.220）
//!
//! - 番号つきダイアログは**番号キーだけで確定する**（Enter 不要。permission /
//!   AskUserQuestion の実ダイアログで観測）。余分な Enter は入力欄へ抜けるので送らない
//! - 番号なしダイアログでは番号キーは**無反応**。`↑`/`↓` でカーソルを動かして Enter

/// 選択肢 1 個
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceOption {
    /// 画面に出ている番号（番号なしダイアログでは None）
    pub number: Option<u32>,
    /// 選択肢のテキスト（番号と選択カーソルを除いた 1 行ぶん）
    pub label: String,
    /// 選択カーソル（`❯` / `›` / `>`）が指しているか
    pub highlighted: bool,
    /// ラベルが画面から確定できないか。2 つの形がある:
    ///
    /// - TUI 自身に切り詰められている（`…` を含む。#1143）。元のラベルは画面の
    ///   どこにも残っていない（折り返しと違って結合では戻せない）
    /// - 狭いペインで**ラベルと説明の境目が読めない**（#2302）。ラベルの折り返しと
    ///   説明が同じ桁へ字下げされ、どちらとも取れる。`label` は確実にラベルの 1 行目だけ
    ///
    /// どちらもラベル一致でこの選択肢を確定してはいけない
    /// = `respond` は番号での指定を要求する
    pub label_truncated: bool,
}

/// 画面に実在する選択肢の並び
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceList {
    /// 表示順の選択肢
    pub options: Vec<ChoiceOption>,
    /// ハイライト位置（`options` の添字）
    pub highlighted: Option<usize>,
    /// 番号キーで選べるか（false = 矢印移動が必要）
    pub numbered: bool,
    /// カーソル行より上のダイアログ本文（罫線で区切った直近ブロック）
    pub header: Vec<String>,
    /// 選択カーソルがある画面行の添字。
    /// **None = カーソルが 1 つも描かれていない**（#1143。ダイアログがペインより
    /// 高くてカーソル行が画面外へ出た形。番号キーでは確定できる）
    pub cursor_row: Option<usize>,
    /// 見えている並びの外に隠れた選択肢（#3088。スクロールする並びの端の印から読む）
    pub hidden: HiddenOptions,
}

/// 並びの片側に隠れた選択肢の数（#3088）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HiddenCount {
    /// 隠れていない（端の印も「残り N 件」の行も無い）
    #[default]
    None,
    /// 隠れている数が画面から読める（`… +2 models` / `↓ 33 more` / 番号つきの並びの先頭の `↑ 4.`）
    Known(u32),
    /// 隠れているが数は画面から読めない（端の行の矢印だけ）
    Unknown,
}

/// 見えている並びの外に隠れた選択肢（#3088）。
///
/// claude はペインより長い並びを数行の窓でスクロールさせて描き、窓の外に続きがあることを
/// **選択カーソルの列の矢印**（`↓ 3. Fable` / `↑ 4. …`）か、並びの端の
/// **「残り N 件」の行**（`… +2 models` / `↓ 33 more`）で示す。隠れた選択肢は画面に無いので
/// ラベルでは選べない（respond は見えている選択肢だけを受ける）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HiddenOptions {
    /// 見えている並びより上
    pub above: HiddenCount,
    /// 見えている並びより下
    pub below: HiddenCount,
}

impl HiddenOptions {
    /// どちらかの側に隠れた選択肢があるか
    pub fn any(&self) -> bool {
        self.above != HiddenCount::None || self.below != HiddenCount::None
    }
}

impl ChoiceList {
    /// ハイライトされている選択肢のラベル
    pub fn highlighted_label(&self) -> Option<&str> {
        self.highlighted
            .and_then(|i| self.options.get(i))
            .map(|o| o.label.as_str())
    }
}

/// ハイライト付きダイアログを目標の選択肢で確定するための「次の 1 手」（#1236）。
///
/// **矢印移動で確定する画面の規則を 1 実装に保つための型**。respond
/// （`tako-control::dispatch::respond_via` の番号なし経路）と自動承諾
/// （信頼 / Bypass ダイアログ）が同じ判断を通る。片方だけが「素の Enter を送る」
/// 実装を持つと、既定ハイライトが拒否側の画面（claude 2.x の信頼ダイアログは
/// `No, exit` が既定）でエージェントを終了させる（#1236 の事故）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmStep {
    /// ハイライトを目標へ動かす（`key` を `steps` 回送る）。
    /// **送ったら画面を採り直してハイライトを読み直す**（キーを飲まれることがある）
    Move {
        /// `"Down"` / `"Up"`（[`crate::backend::key_name_bytes`] の語彙）
        key: &'static str,
        /// 送る回数（1 以上）
        steps: usize,
    },
    /// ハイライトが目標に乗っている = Enter で確定してよい
    Confirm,
    /// 判断材料が足りない = **Enter を送ってはいけない**
    Blocked(ConfirmBlock),
}

/// 確定を見送る理由（診断ログに残す機械可読コード）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmBlock {
    /// 選択カーソルが画面に描かれていない（どこがハイライトか読めない。#1143 の形）
    NoHighlight,
    /// 目標 / ハイライトの添字が選択肢の範囲外（画面が書き換わった直後）
    OutOfRange,
}

impl ConfirmBlock {
    /// 診断ログ・応答に載せる機械可読 slug
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoHighlight => "no_highlight",
            Self::OutOfRange => "out_of_range",
        }
    }

    /// 人向けの理由（CLI / MCP のエラー本文）
    pub fn note(self) -> &'static str {
        match self {
            Self::NoHighlight => {
                "選択カーソルが画面に無くハイライト位置を特定できない（Enter は送らない）"
            }
            Self::OutOfRange => {
                "選択肢の並びが採取のあいだに変わった（添字が範囲外。Enter は送らない）"
            }
        }
    }
}

/// 目標の選択肢を確定するための次の 1 手を決める（#1236）。
///
/// `count` = 画面に見えている選択肢の数、`highlighted` = 現在のハイライト位置
/// （`None` = カーソルが描かれていない）、`target` = 確定したい選択肢の添字。
///
/// **ハイライトが読めなければ [`ConfirmStep::Confirm`] を返さない**のがこの関数の契約。
/// 呼び出し側は `Move` を送ったあと画面を採り直して**もう一度この関数に聞く**ことで、
/// 「ラベル一致を確認してから Enter」を構造的に守れる
pub fn confirm_step(count: usize, highlighted: Option<usize>, target: usize) -> ConfirmStep {
    if target >= count {
        return ConfirmStep::Blocked(ConfirmBlock::OutOfRange);
    }
    let Some(current) = highlighted else {
        return ConfirmStep::Blocked(ConfirmBlock::NoHighlight);
    };
    if current >= count {
        return ConfirmStep::Blocked(ConfirmBlock::OutOfRange);
    }
    match target.cmp(&current) {
        std::cmp::Ordering::Equal => ConfirmStep::Confirm,
        std::cmp::Ordering::Greater => ConfirmStep::Move {
            key: "Down",
            steps: target - current,
        },
        std::cmp::Ordering::Less => ConfirmStep::Move {
            key: "Up",
            steps: current - target,
        },
    }
}

/// 選択肢ダイアログが画面に実在するか（= 入力欄が奪われているか）。
///
/// `tako-control::claude_tui::is_choice_dialog` はこれに委譲する（実装を 1 本にして、
/// 送達フロー・入力欄判定・worker 状態がすべて同じ判定を通るようにする）
pub fn is_choice_dialog(lines: &[&str]) -> bool {
    detect_choice_list(lines).is_some()
}

/// 画面テキストから選択肢の並びを検知する。
///
/// 判定は最下部の選択カーソル行を起点にする（会話ログに残っている過去の
/// `❯ 送信済みメッセージ` を拾わないため）。
///
/// 狭いペイン（実発生は 21〜25 桁）ではラベルが折り返されて切り詰まるので、
/// **物理行で組んだうえで、折り返しを結合した行でも組み直して比べる**（#1131）。
/// 採るのは「選択肢の数が減っていない」ほうだけなので、結合が選択肢を畳んで
/// しまう形（番号なしの並び）では物理行の結果がそのまま残る。
/// 折り返しが 1 つも無い画面では入力が**同一の文字列**なので 1 ビットも変わらない
pub fn detect_choice_list(lines: &[&str]) -> Option<ChoiceList> {
    // #1447: 選択肢の右へ並ぶ副画面（AskUserQuestion の `preview`）を先に剥がす。
    // 剥がさないと選択肢の行末に枠線が混ざり、ラベルにも枠が丸ごと入る
    match side_panel_cuts(lines) {
        Some(cuts) => {
            let stripped = strip_side_panel(lines, &cuts);
            let refs: Vec<&str> = stripped.iter().map(String::as_str).collect();
            let at_edge: Vec<bool> = cuts.iter().map(Option::is_some).collect();
            detect_choice_list_wrapped(&refs, &at_edge)
        }
        None => detect_choice_list_wrapped(lines, &[]),
    }
}

/// 物理行と「折り返しを結合した行」の**良いほう**を採る（#1131）。
///
/// `at_wrap_edge` は「その行が折り返しの縁で切られている」ことの印（#1447。
/// 空スライス = 印なし）。`detect_choice_list` が副画面を剥がしたときだけ立つ
fn detect_choice_list_wrapped(lines: &[&str], at_wrap_edge: &[bool]) -> Option<ChoiceList> {
    // 境目が読めない行（#2302）は結合の前後で行番号が同じなので、両方の組み立てに渡す
    let (unwrapped, undecided) = unwrap_dialog_lines_at(lines, at_wrap_edge);
    let raw = detect_choice_list_in(lines, &undecided);
    if unwrapped.iter().zip(lines).all(|(a, b)| a == b) {
        return raw; // 結合が起きていない = 判定材料が同一
    }
    let refs: Vec<&str> = unwrapped.iter().map(String::as_str).collect();
    match (detect_choice_list_in(&refs, &undecided), raw) {
        // 結合後のほうが選択肢を取りこぼしていなければそちらを採る
        // （ラベルが 1 本に戻っているのはこちらだけ）
        (Some(joined), Some(raw)) if joined.options.len() >= raw.options.len() => Some(joined),
        (Some(joined), None) => Some(joined),
        (_, raw) => raw,
    }
}

// --- 選択肢の右へ並ぶ副画面の剥がし（#1447） ---

/// 副画面の枠に使われる縦・角の罫線
const PANEL_EDGE: &[char] = &['┌', '╭', '├', '└', '╰', '│', '┃', '┐', '╮', '┤', '┘', '╯'];

/// 副画面の**左上角**（= 箱がそこから右へ始まる証拠）
const PANEL_TOP_LEFT: &[char] = &['┌', '╭'];

/// 副画面の左に要る余白（実採取の gutter は 4 桁以上。2 桁を下限にする）
const PANEL_GUTTER: usize = 2;

/// その行が「本文 → [`PANEL_GUTTER`] 桁以上の空白 → 枠線」と並んでいれば、
/// **空白が始まるバイト位置**を返す（#1447）。
///
/// AskUserQuestion の `preview` つき（side-by-side layout）は選択肢の**右**へ
/// 枠つきの副画面を描くので、`capture-pane` の 1 行に選択肢と枠が同居する。
/// 本文を囲む枠（行頭の `│`）は左に本文が無いので当たらない。
/// 桁は**表示幅ではなく空白の並びで**見つけるので、全角のラベルでもずれない
fn panel_cut(line: &str) -> Option<usize> {
    // **行まるごとが副画面**なら、掴むべきは箱の左端であって内側の余白ではない
    // （実測: `　…　│ src/a.rs      │` の右端の `│` の手前で切ってしまい、
    // 残った `│ src/a.rs` が直前の選択肢のラベルへ結合された）。
    // その行は [`extend_panel_cuts`] が地続きのときだけ切る = 存在判定には使わない
    if panel_only_cut(line).is_some() {
        return None;
    }
    let mut seen_content = false;
    let mut run: Option<(usize, usize)> = None; // (開始バイト, 空白の数)
    for (idx, c) in line.char_indices() {
        if c == ' ' {
            run = Some(match run {
                Some((start, n)) => (start, n + 1),
                None => (idx, 1),
            });
            continue;
        }
        if let Some((start, n)) = run {
            if seen_content && n >= PANEL_GUTTER && PANEL_EDGE.contains(&c) {
                return Some(start);
            }
        }
        run = None;
        seen_content = true;
    }
    None
}

/// その行が**副画面だけ**でできているか（行頭の余白 → 枠線）。
///
/// 箱が選択肢より高いと、下端の数行は左に本文を持たない（実測: 選択肢 2 個 +
/// パネル 6 行）。[`panel_cut`] は「本文の右」しか見ないのでこれを切り残し、
/// 残った枠線が**直前の選択肢の折り返しの続き**として結合されてラベルへ入る
/// （実測: `あとで反映する│ src/a.rs │ src/b.rs │ src/c.rs`）。
///
/// **副画面が在ると確定したあとの切り足しにだけ使う**（[`side_panel_cuts`]）。
/// 存在判定に使うと、字下げして罫線で囲んだ本文を副画面と誤認しうる
fn panel_only_cut(line: &str) -> Option<usize> {
    let leading = line.chars().take_while(|c| *c == ' ').count();
    if leading < PANEL_GUTTER {
        return None;
    }
    let rest = line.trim_start();
    rest.starts_with(PANEL_EDGE)
        .then_some(line.len() - rest.len())
}

/// 画面に「選択肢の右へ並ぶ副画面」が在れば、行ごとの切り出し位置を返す（#1447）。
///
/// 誤爆を避けるため次を**すべて**要求する:
///
/// - 枠の**左上角**（`┌` / `╭`）が本文の右に在る（= 箱がそこから右へ始まる）。
///   全幅の箱の**右端**（`┐` / `│`）だけが並ぶ画面（codex の入力ボックス・
///   罫線で囲んだ本文）はここで落ちる
/// - 同じ形の行が 2 行以上（箱は上端と下端で最低 2 行）
/// - **番号つき選択肢の行**が 1 つ以上その形で、左側に中身が残る
///   （= 選択肢と副画面が同居している。これが「2 カラム配置」の定義）
fn side_panel_cuts(lines: &[&str]) -> Option<Vec<Option<usize>>> {
    if legacy_side_panel() {
        return None;
    }
    let cuts: Vec<Option<usize>> = lines.iter().map(|l| panel_cut(l)).collect();
    let mut top_left = false;
    let mut rows = 0usize;
    let mut with_option = false;
    for (line, cut) in lines.iter().zip(&cuts) {
        let Some(cut) = *cut else { continue };
        rows += 1;
        if line[cut..].trim_start().starts_with(PANEL_TOP_LEFT) {
            top_left = true;
        }
        let left = &line[..cut];
        if numbered_choice(cursor_content(left).unwrap_or_else(|| strip_indent(left))).is_some() {
            with_option = true;
        }
    }
    if !(top_left && rows >= 2 && with_option) {
        return None;
    }
    Some(extend_panel_cuts(lines, cuts))
}

/// 本文を持たない「副画面だけの行」へ切り出し位置を広げる（#1447）。
///
/// 広げるのは**既に切れている行と地続き**のところだけ（上下へ 1 行ずつ伸ばす）。
/// 画面のどこにあるか分からない罫線まで巻き込まないための限定
fn extend_panel_cuts(lines: &[&str], mut cuts: Vec<Option<usize>>) -> Vec<Option<usize>> {
    let grow = |cuts: &mut Vec<Option<usize>>, order: Vec<usize>| {
        let mut inside = false;
        for i in order {
            if cuts[i].is_some() {
                inside = true;
                continue;
            }
            match inside.then(|| panel_only_cut(lines[i])).flatten() {
                Some(cut) => cuts[i] = Some(cut),
                None => inside = false,
            }
        }
    };
    grow(&mut cuts, (0..lines.len()).collect());
    grow(&mut cuts, (0..lines.len()).rev().collect());
    cuts
}

/// 副画面を落とした行を返す（`cuts` は [`side_panel_cuts`] の戻り。**行数は保つ**）
fn strip_side_panel(lines: &[&str], cuts: &[Option<usize>]) -> Vec<String> {
    lines
        .iter()
        .zip(cuts)
        .map(|(line, cut)| match cut {
            Some(c) => line[..*c].trim_end().to_string(),
            None => (*line).to_string(),
        })
        .collect()
}

/// `TAKO_1447_LEGACY=1` で #1447 前（副画面を剥がさない・折り返しの下限を
/// 中身の桁のままにする）へ戻す（A/B 用）
fn legacy_side_panel() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_1447_LEGACY").is_some())
}

/// [`detect_choice_list`] の本体（渡された行をそのまま材料にする）。
///
/// `undecided` は行ごとの「ラベルと説明の境目が読めない」印（#2302。[`label_ends`]。
/// 空スライス = 印なし）。番号つき選択肢の `label_truncated` へ載る
fn detect_choice_list_in(lines: &[&str], undecided: &[bool]) -> Option<ChoiceList> {
    let bottom = lines.iter().rposition(|l| !l.trim().is_empty())? + 1;
    let scan_from = bottom.saturating_sub(SCAN_ROWS);
    let Some(cursor_row) = (scan_from..bottom)
        .rev()
        .find(|&i| cursor_content(lines[i]).is_some())
    else {
        // 経路 5: 選択カーソルが走査の窓より上にある背の高いダイアログ（#1847）。
        // カーソルと全選択肢が採れるので、経路 3 より先に見る
        if let Some(list) = numbered_above_scan(lines, undecided, scan_from, bottom) {
            return Some(list);
        }
        // 経路 3: 選択カーソルが 1 つも描かれていない（#1143）
        return detect_cursorless_numbered(lines, undecided, bottom);
    };
    let content = cursor_content(lines[cursor_row])?;

    // 経路 1: 番号つき（カーソルが `N. …` を指している + 画面に 2 つ以上）
    if numbered_choice(content).is_some() {
        let numbered = numbered_block(lines, bottom, cursor_row);
        if numbered.len() >= 2 {
            return Some(numbered_list(lines, undecided, &numbered, cursor_row));
        }
    }

    // 経路 2: 番号なし（開始列の揃った兄弟行が隣接している）
    if content.trim().is_empty() {
        // 空のカーソル行 = 空の入力欄。**入力欄はダイアログの外**なので、その上に
        // 番号つきダイアログが在れば拾う（経路 4。#1263）
        return numbered_above_empty_input(lines, undecided, scan_from, cursor_row);
    }
    let indent = content_column(lines[cursor_row])?;
    if framed_as_input_box(lines, cursor_row, indent, scan_from, bottom) {
        return None; // 上下を罫線で挟まれている = 入力ボックス（複数行入力）
    }
    // 並びの端の「残り N 件」の行（#3088。`↓ 33 more`）は兄弟と同じ桁に描かれるが
    // 選択肢ではない。そこで並びが終わる（件数は `hidden_options` が読む）
    let sibling = |line: &str| more_row(line).is_none() && aligned_sibling(line, indent);
    let mut rows = vec![cursor_row];
    for i in (scan_from..cursor_row).rev() {
        if sibling(lines[i]) {
            rows.push(i);
        } else {
            break;
        }
    }
    rows.reverse();
    for (i, line) in lines.iter().enumerate().take(bottom).skip(cursor_row + 1) {
        if sibling(line) {
            rows.push(i);
        } else {
            break;
        }
    }
    // 兄弟が 2 つ未満なら選択肢の並びとみなさない。codex の起動 / 入力待ち画面は
    // 入力行の直下にモデル / cwd のステータス行が同じ桁で 1 行だけ並ぶため、
    // 「兄弟 1 つ」を無条件に許すとそれを選択肢と誤検知する（実採取 fixture で固定）。
    // **確定キーの案内が並びの直後にある**ときだけ兄弟 2 行を認める（#1223。
    // claude 2.x の信頼ダイアログは選択肢 2 つ・番号なしで案内が空行で切れる）。
    // #3088: 並びの直下の「残り N 件」の行（スクロールする並びにしか描かれない）も裏づけに
    // なる。修正前はその行を 3 つ目の兄弟に数えていたので、2 行 + 残りの行の並びを落とさない
    let more_below = lines
        .get(rows[rows.len() - 1] + 1)
        .is_some_and(|next| more_row(next).is_some());
    let corroborated =
        rows.len() == 2 && (more_below || confirm_hint_below(lines, rows[1], bottom));
    if rows.len() < 3 && !corroborated {
        return None;
    }
    let option_rows: Vec<usize> = rows
        .iter()
        .copied()
        .filter(|&i| !is_key_hint(lines[i]))
        .collect();
    let options: Vec<ChoiceOption> = option_rows
        .iter()
        .map(|&i| {
            // #3088: 選択カーソルの列のスクロールの印（`↓ X`）はラベルではない
            let label = cursor_content(lines[i])
                .or_else(|| gutter_sibling(lines[i], indent).map(|(_, inner)| inner))
                .unwrap_or_else(|| strip_indent(lines[i]))
                .trim()
                .to_string();
            ChoiceOption {
                number: None,
                label_truncated: label_is_truncated(&label),
                label,
                highlighted: i == cursor_row,
            }
        })
        .collect();
    if options.len() < 2 {
        return None;
    }
    let highlighted = options.iter().position(|o| o.highlighted);
    Some(ChoiceList {
        options,
        highlighted,
        numbered: false,
        header: header_block(lines, &rows),
        cursor_row: Some(cursor_row),
        hidden: hidden_options(lines, &option_rows, |l| {
            gutter_sibling(l, indent).map(|(mark, _)| mark)
        }),
    })
}

// --- 番号つき経路の共通部と「入力欄の上のダイアログ」（#1263） ---

/// 画面の `to` 行までにある番号つき選択肢の行（選択カーソル行も含む）。
/// **画面全体が対象**なので、これをそのまま選択肢一覧にしてはいけない（#1293）。
/// 生きたダイアログの並びを採るのは [`numbered_block`]
fn numbered_rows(lines: &[&str], to: usize) -> Vec<usize> {
    (0..to)
        .filter(|&i| {
            let inner = cursor_content(lines[i]).unwrap_or_else(|| strip_indent(lines[i]));
            numbered_choice(inner).is_some()
        })
        .collect()
}

/// その行の番号（番号つき選択肢でなければ `None`）
fn numbered_value(line: &str) -> Option<u32> {
    let inner = cursor_content(line).unwrap_or_else(|| strip_indent(line));
    numbered_choice(inner).map(|(n, _)| n)
}

/// 選択カーソル行 `anchor` と**連続している**番号つき行だけを採る（#1293）。
///
/// 会話ログの番号つき箇条書き（claude は日常的に書く）は字面が選択肢と同じなので、
/// 画面全体から番号つき行を集めると生きたダイアログの一覧へ混ざる。実測（#1293）では
/// 3 択のダイアログが 6 択・番号重複・タイトルが会話本文、という一覧になり、master は
/// その一覧で番号を決めるので誤選択・監査ログの嘘・存在しない番号キーの送信が起きる。
///
/// カーソルの探索は元から末尾 [`SCAN_ROWS`] 行に絞ってあった（= 起点は生きた画面に限る）
/// のに、**収集だけが画面全体**という非対称がそのまま穴だった。ここでは起点から上下へ
/// 次の 2 つを両方満たすあいだだけ伸ばす:
///
/// - あいだに挟まる行が**ダイアログの一部だけ**（[`numbered_gap_ok`]。空行 /
///   説明列の折り返し / 確定キーの案内 / 罫線。実採取の AskUserQuestion は
///   選択肢のあいだに罫線が入る = 跨げないと 5 択が 4 択になる）
/// - 番号が**1 ずつ増える**（会話ログの `1. 2.` がダイアログの `1. 2. 3.` の
///   直上に空行なしで続く形は、あいだが空でも番号の並びで切れる）
fn numbered_block(lines: &[&str], to: usize, anchor: usize) -> Vec<usize> {
    let all = numbered_rows(lines, to);
    if legacy_numbered_block() {
        return all;
    }
    let Some(pos) = all.iter().position(|&i| i == anchor) else {
        return Vec::new();
    };
    let follows = |upper: usize, lower: usize| numbered_follows(lines, upper, lower);
    let mut above: Vec<usize> = Vec::new();
    let mut cur = anchor;
    for &i in all[..pos].iter().rev() {
        if !follows(i, cur) {
            break;
        }
        above.push(i);
        cur = i;
    }
    above.reverse();
    let mut block = above;
    block.push(anchor);
    let mut cur = anchor;
    for &i in &all[pos + 1..] {
        if !follows(cur, i) {
            break;
        }
        block.push(i);
        cur = i;
    }
    block
}

/// 番号つき行 `upper` の次に `lower` が**同じ並び**として続くか（#1293）。
/// あいだがダイアログの一部だけで、番号が 1 ずつ増えること
fn numbered_follows(lines: &[&str], upper: usize, lower: usize) -> bool {
    numbered_gap_ok(lines, upper, lower)
        && matches!(
            (numbered_value(lines[upper]), numbered_value(lines[lower])),
            (Some(a), Some(b)) if a + 1 == b
        )
}

/// ダイアログの行のあいだに挟まってよい行の種類（#1263 / #1293 の共通判定）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GapLine {
    /// 空行
    Blank,
    /// 説明列 / ラベルの折り返し（中身の桁以上へ字下げされた行）
    Continuation,
    /// 確定キーの案内（`Enter to confirm · Esc to cancel` 等）
    KeyHint,
    /// 罫線（箱の境界。実採取の AskUserQuestion は選択肢のあいだにも引かれる）
    Rule,
    /// スクロールする並びの端の「残り N 件」の行（#3088。`… +2 models` / `↓ 33 more`）
    More,
    /// ダイアログの一部でない行（会話ログの本文・生成中インジケータ）
    Foreign,
}

/// ダイアログの行のあいだに挟まった 1 行を分類する（#1293 で 1 実装へ寄せた）。
///
/// `floor` は**折り返しの続きが字下げされる下限の桁**（[`wrap_indent_floor`]）。
/// それより浅い非空行は、案内でも罫線でもなければダイアログの外（= 会話ログ）とみなす。
///
/// **選択カーソル行と番号つき選択肢の行は続きにしない**（#1447）。下限を中身の桁より
/// 浅くしたぶんの歯止めで、別の一覧をまたいで「あいだはダイアログの一部だった」と
/// 言わせないための条件（#1263 / #1293 の安全側をそのまま保つ）
fn gap_line_kind(line: &str, floor: usize) -> GapLine {
    if line.trim().is_empty() {
        return GapLine::Blank;
    }
    // #3088: 「残り N 件」の行は選択肢の折り返しより深く描かれる（`… +2 models` は 5 桁 =
    // 番号の右）ので、続きの判定より先に見る（続きと読むとラベルへ結合されて `…` が混ざる）
    if more_row(line).is_some() {
        return GapLine::More;
    }
    let is_element = !legacy_side_panel()
        && (cursor_content(line).is_some() || numbered_choice(strip_indent(line)).is_some());
    if !is_element && line.chars().take_while(|c| *c == ' ').count() >= floor {
        return GapLine::Continuation;
    }
    if is_key_hint(line) {
        return GapLine::KeyHint;
    }
    if is_rule_line(line) {
        return GapLine::Rule;
    }
    GapLine::Foreign
}

/// `upper` 行と `lower` 行のあいだが、ダイアログの一部だけでできているか（#1293）
fn numbered_gap_ok(lines: &[&str], upper: usize, lower: usize) -> bool {
    let content_col = wrap_indent_floor(lines[upper]).unwrap_or(0);
    lines
        .get(upper + 1..lower)
        .unwrap_or_default()
        .iter()
        .all(|l| gap_line_kind(l, content_col) != GapLine::Foreign)
}

/// `TAKO_1293_LEGACY=1` で #1293 前（番号つき行を画面全体から拾う・本文の境界は
/// 罫線だけ）へ戻す（A/B 用）
fn legacy_numbered_block() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_1293_LEGACY").is_some())
}

/// 番号つきの行から `ChoiceList` を組む（経路 1 と経路 4 の共通部）
fn numbered_list(
    lines: &[&str],
    undecided: &[bool],
    numbered: &[usize],
    cursor_row: usize,
) -> ChoiceList {
    let options = numbered_options(lines, undecided, numbered, Some(cursor_row));
    let highlighted = options.iter().position(|o| o.highlighted);
    ChoiceList {
        options,
        highlighted,
        numbered: true,
        header: header_block(lines, numbered),
        cursor_row: Some(cursor_row),
        hidden: hidden_options(lines, numbered, numbered_mark),
    }
}

/// 経路 4: **空の入力欄より上**にある番号つきダイアログを拾う（#1263）。
///
/// claude の auto mode 環境学習の確認（`Teach auto mode about your environment?`）は
/// 番号つき 3 択の**下に空の入力欄を描く**。判定の起点は「最下部の選択カーソル行」
/// なので、旧実装はその入力欄を起点に選び、中身が空なので選択肢なしと結論していた
/// （実測: 同じ 6 行から入力欄を外すと検知できる = 入力欄が原因）。
///
/// 入力欄を跨いで上を見るのは**番号つきに限る**。番号なし経路（開始列の揃った兄弟行）
/// まで開放すると、**複数行の user 発話の継続行**が選択肢と同じ桁に並ぶので会話ログを
/// 選択肢の並びと誤検知する（claude の発話は行頭 `❯` で始まり、継続行が同じ桁へ
/// 字下げされる = 番号なし経路の条件をそのまま満たす）。
///
/// 番号つきでも会話ログは誤検知しうる（**解決済みのダイアログが上流に流れている**形 =
/// #577 の fixture、ユーザーが番号つきリストで指示を書いた形）。字面は生きたダイアログと
/// 同じなので、区別は「**並びと入力欄のあいだがダイアログの一部だけでできているか**」で
/// 付ける（[`dialog_reaches_input_box`]）。
///
/// **確定キーの案内が 1 行も無い / あいだに他の行が挟まるダイアログはこの経路では
/// 拾わない**（= 旧挙動どおり非検知）。誤検知の代償（アイドル画面をダイアログと誤認して
/// 番号キーを送る）のほうが重いので安全側に倒してある
fn numbered_above_empty_input(
    lines: &[&str],
    undecided: &[bool],
    scan_from: usize,
    input_row: usize,
) -> Option<ChoiceList> {
    if legacy_input_box_below() {
        return None;
    }
    // 入力欄より上で、番号つき選択肢を指している選択カーソル行
    let cursor_row = (scan_from..input_row)
        .rev()
        .find(|&i| cursor_content(lines[i]).is_some_and(|c| numbered_choice(c).is_some()))?;
    let numbered = numbered_block(lines, input_row, cursor_row);
    if numbered.len() < 2 {
        return None;
    }
    if !dialog_reaches_input_box(lines, *numbered.last()?, input_row) {
        return None;
    }
    Some(numbered_list(lines, undecided, &numbered, cursor_row))
}

/// 番号つきの並びと**空の入力欄のあいだ**が、ダイアログの一部だけでできているか（#1263）。
///
/// 通すのは 4 種だけ: 空行 / 選択肢の説明列の折り返し（ラベル列以降へ字下げされた行。
/// 実採取: `❯ 1. そのまま変更する（推奨）` の続きが同じ画面で 5 桁 = ラベル列）/
/// 確定キーの案内（狭いペインで折れた続きの行を含む = [`WrappedHint`]。#2343）/
/// 罫線（入力ボックスの上端）。**そのうえで案内が 1 行は要る**。
///
/// これが「そのダイアログが**生きている**」ことの根拠になる。会話ログへ流れた
/// **解決済みの**ダイアログは字面が同じなので、案内の有無だけでは区別できない。
/// 区別が付くのは**あいだに何が挟まるか**で、実採取では claude の生成中インジケータや
/// 応答本文が入る（`✽ Misting… (1m 4s · ↓ 2.1k tokens)` = #577 の fixture）。
/// 旧実装は「最下部の選択カーソル行」を起点にすることで偶然この区別をしていたので、
/// 入力欄を跨いで上を見るならこの条件を明示的に置く必要がある
fn dialog_reaches_input_box(lines: &[&str], last_row: usize, input_row: usize) -> bool {
    let content_col = wrap_indent_floor(lines[last_row]).unwrap_or(0);
    let mut hint = false;
    // 途中で折れた確定キーの案内（#2343）。続きを待っているあいだだけ Some
    let mut wrapped: Option<WrappedHint> = None;
    for line in lines.get(last_row + 1..input_row).unwrap_or_default() {
        let mut kind = gap_line_kind(line, content_col);
        let continued = match (kind, &wrapped) {
            (GapLine::Foreign, Some(open)) => open.continued_by(line),
            _ => None,
        };
        if continued.is_some() {
            kind = GapLine::KeyHint;
        }
        wrapped = match continued {
            Some(next) => next.open(),
            None if kind == GapLine::KeyHint => WrappedHint::start(line),
            None => None,
        };
        match kind {
            // ダイアログの一部でない行が挟まっている（= 会話ログの残骸）
            GapLine::Foreign => return false,
            GapLine::KeyHint => hint = true,
            GapLine::Blank | GapLine::Continuation | GapLine::Rule | GapLine::More => {}
        }
    }
    hint
}

/// 確定キーの案内が**途中で折れている**ときの、ここまでの文（#2343）。
///
/// 狭いペインでは案内そのものが折り返される。行ごとの [`is_key_hint`] は 1 行目
/// （`Enter to select · ↑/↓ to`）しか読めず、続きの行（`navigate · Esc to` / `cancel`）は
/// 「ダイアログの外の行」になって経路 4 / 5 が採らなかった（24 桁の背の高い AskUserQuestion。
/// 実採取 claude 2.1.301）。
///
/// 案内は `<キー> to <動詞>` を ` · ` で並べた 1 文（[`hint_shape`]）なので、**繋いだ文が
/// その形のままで、まだ文が終わっていない**（最後の区切りに動詞が無い）あいだだけ、直下の
/// 同じ桁の行を続きとして読む。行の字面ではなく文の形で読むので、`cancel` の 1 語だけの行も
/// 前の行が `Esc to` で切れていれば案内と分かり、文が終わった後の行・形の崩れる行
/// （会話の本文）は従来どおりダイアログの外になる
#[derive(Debug, Clone)]
struct WrappedHint {
    /// ここまでの案内を空白 1 つで繋いだ文
    text: String,
    /// 案内の 1 行目の字下げ（折り返しの続きは同じ桁から始まる）
    indent: usize,
}

impl WrappedHint {
    /// 案内の行 `line` から始める。文が終わっていれば `None`（続きを待たない）
    fn start(line: &str) -> Option<Self> {
        if legacy_2343() {
            return None;
        }
        WrappedHint {
            text: line.trim().to_string(),
            indent: line.chars().take_while(|c| *c == ' ').count(),
        }
        .open()
    }

    /// 文が途中なら続きを待つ状態として残す
    fn open(self) -> Option<Self> {
        (hint_shape(&self.text) == Some(HintShape::Open)).then_some(self)
    }

    /// `line` がこの案内の続きなら、繋いだ後の状態
    fn continued_by(&self, line: &str) -> Option<Self> {
        let t = line.trim();
        let element =
            cursor_content(line).is_some() || numbered_choice(strip_indent(line)).is_some();
        if t.is_empty() || element || line.chars().take_while(|c| *c == ' ').count() != self.indent
        {
            return None;
        }
        let text = format!("{} {t}", self.text);
        hint_shape(&text).map(|_| WrappedHint {
            text,
            indent: self.indent,
        })
    }
}

/// 確定キーの案内の文の形（[`hint_shape`] の戻り）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HintShape {
    /// すべての区切りが `<キー> to <動詞>` で閉じている
    Closed,
    /// 最後の区切りが途中（`Esc` / `Esc to` / 末尾の `·`）= 次の行へ続く
    Open,
}

/// 区切りのキーに置ける語の数（実採取: claude の `Enter` / `↑/↓` / `ctrl+e` / `n`・
/// codex の `Press enter`）
const HINT_KEY_WORDS: usize = 2;

/// 区切りの動詞に置ける語の数（実採取: `cancel` / `add notes`）
const HINT_VERB_WORDS: usize = 2;

/// `text` が確定キーの案内の文（`<キー> to <動詞>` を ` · ` で並べたもの）の形か（#2343）。
///
/// 実採取の案内はすべてこの形: claude 2.1.301 の AskUserQuestion の
/// `Enter to select · ↑/↓ to navigate · Esc to cancel`（preview つきは
/// `… · n to add notes · Esc to cancel`）、permission の `Esc to cancel · Tab to amend`、
/// claude v2.1.220 の permission の `Esc to cancel · Tab to amend · ctrl+e to explain`
/// （下の tests の `PERMISSION`）。動詞は小文字の英単語だけ（会話の本文が混ざれば形が崩れる）。
/// 形でなければ `None`
fn hint_shape(text: &str) -> Option<HintShape> {
    let segments: Vec<&str> = text.split('·').map(str::trim).collect();
    let (last, closed) = segments.split_last()?;
    for seg in closed {
        if hint_segment(seg)? != HintShape::Closed {
            return None; // 途中の区切りが閉じていない = 案内の文ではない
        }
    }
    // 末尾の `·`（次の区切りが次の行へ回った）
    if last.is_empty() {
        return (!closed.is_empty()).then_some(HintShape::Open);
    }
    hint_segment(last)
}

/// 区切り 1 つ（`<キー> to <動詞>`）の形。`to` か動詞がまだ無ければ [`HintShape::Open`]。
///
/// キーの語は ASCII と矢印だけ（実採取のキーはすべてそう）。キーだけの区切りも「途中」と
/// 読むので、ここを緩めると `·` で折れた案内の下の短い本文（`了解です`）を続きと読む
fn hint_segment(seg: &str) -> Option<HintShape> {
    let words: Vec<&str> = seg.split_whitespace().collect();
    let to = words.iter().position(|w| *w == "to");
    let key = to.unwrap_or(words.len());
    let key_word = |w: &&str| {
        w.chars()
            .all(|c| c.is_ascii_graphic() || "↑↓←→".contains(c))
    };
    if key == 0 || key > HINT_KEY_WORDS || !words[..key].iter().all(key_word) {
        return None;
    }
    let Some(to) = to else {
        return Some(HintShape::Open); // キーだけ（`Esc` で折れた）
    };
    let verb = &words[to + 1..];
    if verb.len() > HINT_VERB_WORDS
        || !verb
            .iter()
            .all(|w| w.chars().all(|c| c.is_ascii_lowercase()))
    {
        return None;
    }
    Some(match verb.is_empty() {
        true => HintShape::Open,
        false => HintShape::Closed,
    })
}

/// `TAKO_2343_LEGACY=1` で #2343 前（確定キーの案内を 1 行ずつしか読まない）へ戻す（A/B 用）
fn legacy_2343() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_2343_LEGACY").is_ok_and(|v| v == "1"))
}

/// `TAKO_1263_LEGACY=1` で #1263 前（空の入力欄で打ち切る）へ戻す（A/B 用）
fn legacy_input_box_below() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_1263_LEGACY").is_some())
}

/// 経路 5: 選択カーソルが**走査の窓（下端から [`SCAN_ROWS`] 行）より上**にある
/// 番号つきダイアログを拾う（#1847）。
///
/// 狭いペインの AskUserQuestion は説明の折り返しで選択肢 1 つが 6〜10 行になり、
/// 4 択で箱が 45 行を超える（実採取: claude 2.1.280 / 2.1.301・32 桁。60 桁なら 20 行台）。
/// ダイアログがペインより高いと claude は**選択カーソルを画面の最上段に**残して下を描くので、
/// カーソルは窓の外・箱の上端の罫線は画面の外になり、経路 1 も経路 3（罫線か 2 列が要る）も
/// 外れて検知なしだった（status は waiting なのに respond / read_pane が見つけない = #1847）。
///
/// 窓を広げるのではなく、窓より上で最も下の選択カーソル行を起点に**番号つきの並び**を組み、
/// 並びの最後から画面の下端までが**ダイアログの一部だけ**（空行・説明の折り返し・確定キーの
/// 案内・罫線）で、案内が 1 行はあるときだけ採る（判定は経路 4 と同じ
/// [`dialog_reaches_input_box`]。入力欄の代わりに画面の下端までを見る）。窓の中に
/// 選択カーソル（空の入力欄を含む）が 1 つでもある画面はここへ来ないので、会話ログへ流れた
/// 解決済みのダイアログ（下に入力欄がある）を拾うことはない。
///
/// 24 桁では案内そのものが 3 行に折れる（`Enter to select · ↑/↓ to` / `navigate · Esc to` /
/// `cancel`）。続きの行は [`WrappedHint`] が案内の文の形で読む（#2343。それまでは 2 行目以降が
/// ダイアログの外の行になり、背の高い並びを 24 桁でだけ拾えなかった）
fn numbered_above_scan(
    lines: &[&str],
    undecided: &[bool],
    scan_from: usize,
    bottom: usize,
) -> Option<ChoiceList> {
    if legacy_1847() {
        return None;
    }
    let cursor_row = (0..scan_from)
        .rev()
        .find(|&i| cursor_content(lines[i]).is_some())?;
    numbered_choice(cursor_content(lines[cursor_row])?)?;
    let numbered = numbered_block(lines, bottom, cursor_row);
    if numbered.len() < 2 || !dialog_reaches_input_box(lines, *numbered.last()?, bottom) {
        return None;
    }
    Some(numbered_list(lines, undecided, &numbered, cursor_row))
}

/// #1847 の A/B。`TAKO_1847_LEGACY=1` で #1847 **前**へ戻す（走査の窓より上の選択カーソルを
/// 拾わない・worker_status がダイアログを末尾 30 行で判定する・`detect_worker_error` が
/// 末尾 15 行の窓の外の接続エラーを見ない）。tako-control の 2 か所もこの 1 つを読む
pub fn legacy_1847() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_1847_LEGACY").is_ok_and(|v| v == "1"))
}

// --- 2 列レイアウトとカーソルなしの検知（#1143） ---

/// TUI がラベルを切り詰めるときに使う省略記号（実採取: `1. Defaul…` / `4. Sonn… ✔`）
const LABEL_ELLIPSIS: char = '…';

/// ラベルが TUI 自身に切り詰められているか。
///
/// claude は 2 列レイアウト（ラベル列 + 説明列）を狭幅へ潰すとき、ラベル列を
/// `…` で打ち切る（`1. Default (recommended)` → `1. Defaul…`）。`✔` のような
/// 印は打ち切りの**後ろ**に付く（`4. Sonn… ✔`）ので、末尾一致ではなく包含で見る。
///
/// 本物のラベルに `…` が入っている TUI があれば過検知になるが、そのときの代償は
/// 「ラベル一致での確定を断って番号を要求する」= 安全側だけ（#1143）
fn label_is_truncated(label: &str) -> bool {
    !legacy_cursorless_dialog() && label.contains(LABEL_ELLIPSIS)
}

/// 番号つき選択肢の行から `ChoiceOption` を組む（経路 1 / 経路 3 の共通部）。
///
/// 2 列レイアウトなら説明列を切り落とす（[`description_column`]）。
/// ラベルと説明の境目が読めない行（`undecided`。#2302）は `label_truncated` にする
fn numbered_options(
    lines: &[&str],
    undecided: &[bool],
    rows: &[usize],
    cursor_row: Option<usize>,
) -> Vec<ChoiceOption> {
    let desc_col = description_column(lines, rows);
    rows.iter()
        .map(|&i| {
            let inner = cursor_content(lines[i]).unwrap_or_else(|| strip_indent(lines[i]));
            let (number, label) = numbered_choice(inner).unwrap_or((0, inner));
            let label = match desc_col.and_then(|c| label_before_column(lines[i], label, c)) {
                Some(cut) => cut,
                None => label,
            };
            let label = label.trim().to_string();
            ChoiceOption {
                number: Some(number),
                label_truncated: label_is_truncated(&label)
                    || undecided.get(i).copied().unwrap_or(false),
                label,
                highlighted: Some(i) == cursor_row,
            }
        })
        .collect()
}

/// 2 列レイアウト（ラベル列 + 説明列）の**説明列の桁**（#1143）。
///
/// 根拠は「ある選択肢の行に 2 桁以上の空白の切れ目があり、その直後の桁へ**次の行が
/// 字下げされている**」こと = 説明列がそこで折り返した証拠。
///
/// ```text
/// 25 桁:      1. Defaul…  Opus     ← 切れ目の後ろは 17 桁目
///                         5        ← 次の行が 17 桁目 = 説明列の折り返し
/// 80 桁:      1. Default (recommended)  Opus 5 with 1M context · Best for everyday,
///                                       complex tasks
/// ```
///
/// **列は 1 ダイアログに 1 つ**。説明が 1 行に収まる選択肢（折り返さないので証拠を
/// 出せない）にも同じ列を当てないと、同じ一覧の中でラベルの切り方が食い違う。
/// 証拠が食い違うときは切らない（`None`）
fn description_column(lines: &[&str], rows: &[usize]) -> Option<usize> {
    if legacy_cursorless_dialog() {
        return None;
    }
    let mut found: Option<usize> = None;
    for &i in rows {
        let Some(col) = column_gap(lines[i]) else {
            continue;
        };
        // 直後の行がその桁へ字下げされた「続き」か（番号つき・カーソル・罫線・
        // キー案内は説明列の折り返しではない）
        let Some(next) = lines.get(i + 1) else {
            continue;
        };
        if next.trim().is_empty()
            || cursor_content(next).is_some()
            || is_key_hint(next)
            || is_rule_line(next.trim_start())
            || more_row(next).is_some()
            || numbered_choice(strip_indent(next)).is_some()
        {
            continue;
        }
        if next.chars().take_while(|c| *c == ' ').count() != col {
            continue;
        }
        match found {
            None => found = Some(col),
            Some(c) if c == col => {}
            // 証拠が食い違う = 2 列レイアウトと言い切れない
            Some(_) => return None,
        }
    }
    found
}

/// 行の中身にある最初の「2 桁以上の空白」の**直後の桁**（= 列の切れ目）。
/// 番号つき選択肢の行だけを対象にする（`N. ` の後ろから探す）
fn column_gap(line: &str) -> Option<usize> {
    let inner = cursor_content(line).unwrap_or_else(|| strip_indent(line));
    let (_, label) = numbered_choice(inner)?;
    let gap = label.find("  ")?;
    let after = label[gap..].len() - label[gap..].trim_start_matches(' ').len();
    if label[gap + after..].trim().is_empty() {
        return None; // 切れ目の後ろが空白だけ = 説明列ではない（行末の余白）
    }
    let base = line[..subslice_offset(line, label)].chars().count();
    Some(base + label[..gap + after].chars().count())
}

/// `label`（`line` の部分スライス）のうち、桁 `col` より手前だけを返す。
/// `col` に切れ目が無ければ `None`（この行は説明列を持たない = 切らない）
fn label_before_column<'a>(line: &str, label: &'a str, col: usize) -> Option<&'a str> {
    let base = line[..subslice_offset(line, label)].chars().count();
    let gap = label.find("  ")?;
    let after = label[gap..].len() - label[gap..].trim_start_matches(' ').len();
    if base + label[..gap + after].chars().count() != col {
        return None;
    }
    Some(&label[..gap])
}

/// 経路 3: 選択カーソルが画面に 1 つも描かれていない番号つき一覧（#1143）。
///
/// 狭いペインの `/model` セレクタは、ダイアログがペインより高くなると claude が
/// 箱を**上端から描いて下を切り捨てる**ため、選択カーソルの行もキー案内も画面の
/// 外へ出る（実採取 = 25 桁 × 40 行）。カーソルを anchor にできないので、
/// 番号つき選択肢の連なりそのものを anchor にする。
///
/// 応答本文の箇条書き（`1. …` / `2. …`）や、シェルで開いた Markdown を
/// ダイアログと誤認しないよう、次を**すべて**満たすときだけ採る:
///
/// - 入力欄のプロンプト（`❯` / `›` / `>`）が画面に 1 つも無い
///   （= 入力欄が奪われている。呼び出し元で確認済み）
/// - 同じ桁に揃った番号つき行が 2 つ以上あり、**番号が 1 ずつ増える**
/// - **TUI が描いた一覧**である証拠がある: 連なりの上に**罫線**がある（= 箱の中。
///   Markdown の `---` は [`is_rule_line`] の文字集合に無いので当たらない）か、
///   選択肢が**2 列レイアウト**（[`description_column`]）で描かれている
/// - 連なりのあとに続くのは空行・キー案内・罫線・**より深い字下げ**（説明列の
///   折り返し）だけ = 画面が選択肢一覧の途中で尽きている
fn detect_cursorless_numbered(
    lines: &[&str],
    undecided: &[bool],
    bottom: usize,
) -> Option<ChoiceList> {
    if legacy_cursorless_dialog() {
        return None;
    }
    let numbered_at = |i: usize| numbered_choice(strip_indent(lines[i])).map(|(n, _)| n);
    let indent_of = |i: usize| lines[i].chars().take_while(|c| *c == ' ').count();
    // 番号の桁（#3088: スクロールの印 `↓ 3.` の行は印の後ろ = 兄弟の番号と同じ桁）
    let number_col = |i: usize| marker_start_column(lines[i]).unwrap_or_else(|| indent_of(i));

    // 下から連なりを拾う（同じ桁・番号が 1 ずつ減る）
    let last = (0..bottom).rev().find(|&i| numbered_at(i).is_some())?;
    let indent = number_col(last);
    let mut rows = vec![last];
    let mut want = numbered_at(last)?;
    let mut prev = last;
    for i in (0..last).rev() {
        let Some(n) = numbered_at(i) else {
            continue;
        };
        if number_col(i) != indent || n + 1 != want {
            break;
        }
        // 経路 1 / 4 と同じ限定（#1293）。あいだに会話ログの本文が挟まる並びは
        // 「同じ一覧」ではない
        if !legacy_numbered_block() && !numbered_gap_ok(lines, i, prev) {
            break;
        }
        rows.push(i);
        want = n;
        prev = i;
    }
    rows.reverse();
    if rows.len() < 2 {
        return None;
    }

    // 「TUI が描いた一覧」の証拠が要る。次のどちらかで足りる:
    //  a) 連なりの上に罫線がある（= ダイアログの箱の中）
    //  b) 選択肢が 2 列レイアウト（ラベル列 + 説明列）で描かれている
    // b を認めるのは、**画面の上が切られていても判定できる**ようにするため。
    // `worker_status` の `recent_output` は末尾 30 行に丸められる（`tail_join`）ので、
    // 25 桁の `/model` では箱の上端が窓の外に落ちる（実測: 罫線は画面の 3 行目 =
    // 窓に入らない）。2 列レイアウトは continuation 行が説明列の桁へぴたりと
    // 揃っていることが根拠なので、本文の箇条書き（折り返しても列は揃わない）や
    // Markdown の番号リストは満たさない
    let first = rows[0];
    let framed = (0..first).any(|i| is_rule_line(lines[i]));
    if !framed && description_column(lines, &rows).is_none() {
        return None;
    }

    // 連なりのあとが「説明列の折り返しだけ」で画面が尽きていること
    let content_col = content_start_column(lines[last]).unwrap_or(indent);
    // #3088: 並びの端の「残り N 件」の行（`… +2 models`）も一覧の途中で尽きた画面の一部
    let tail_is_continuation = ((last + 1)..bottom).all(|i| {
        let line = lines[i];
        line.trim().is_empty()
            || is_key_hint(line)
            || is_rule_line(line.trim_start())
            || more_row(line).is_some()
            || indent_of(i) > content_col
    });
    if !tail_is_continuation {
        return None;
    }

    let options = numbered_options(lines, undecided, &rows, None);
    Some(ChoiceList {
        options,
        highlighted: None,
        numbered: true,
        header: header_block(lines, &rows),
        cursor_row: None,
        hidden: hidden_options(lines, &rows, numbered_mark),
    })
}

/// `TAKO_1143_LEGACY=1` で #1143 前（カーソルなし検知・説明列の切り落とし・
/// 切り詰め申告のすべて無し）へ戻す（A/B 用）
fn legacy_cursorless_dialog() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_1143_LEGACY").is_some())
}

// --- 折り返しの結合（#1131） ---

/// 結合する継続行の上限（#1131）。選択肢のラベルは 21 桁でも 3 行までに収まる
const MAX_WRAP_JOIN_LINES: usize = 8;

/// 結合後のラベルの文字数上限（#1131）
const MAX_WRAP_JOIN_CHARS: usize = 600;

/// ダイアログの本文が折り返す位置と画面幅の差（実採取 = 3 桁。
/// 25 桁のペインで本文の列 3 / 選択肢の列 8 の両方がこの値で一致する）
const DIALOG_RIGHT_PAD: usize = 3;

/// 続きを受け付けている論理行（[`unwrap_dialog_lines_at`] の状態）
#[derive(Debug, Clone, Copy)]
struct OpenLine {
    /// 出力側の行番号（入力の行番号と 1:1）
    row: usize,
    /// 中身が始まる桁（番号なしの並びの下限）
    indent: usize,
    /// 続きとみなす字下げの下限（[`wrap_indent_floor`]）
    floor: usize,
    /// 番号つき選択肢の行か
    numbered: bool,
    /// この行が**折り返しの縁で切られている**か（#1447 の副画面の左端）。
    /// 縁に達しているのは構造から分かっているので、幅の見積もりは使わない
    at_wrap_edge: bool,
    /// ラベルの終わりを [`label_ends`] が表示幅の実測で決めた行か（#2302）。
    /// 決めた行数（`limit`）だけ結合し、char 数の見積もりは使わない
    decided: bool,
    /// 結合してよい行数の上限（[`label_ends`] の `join`。決めていない行は無制限）
    limit: usize,
}

/// その行が**新しい要素**を始めるか（= 直前の行の折り返しの続きではないか）。
///
/// 続きは直前の論理行の[`下限`](wrap_indent_floor)より深く字下げされる（実採取:
/// 25 桁の確認ダイアログで `   ❯ 1. Yes, switch to` の続きが `        Haiku 4.5`）。
/// 兄弟の選択肢はそれより左の**番号の列**に並ぶので結合されない。
///
/// 加えて、深く字下げされていても次のものは続きにしない:
/// 選択カーソル行 / 番号つき選択肢 / 操作キーの案内 / 罫線
fn starts_new_dialog_block(line: &str, prev: &str, open: &OpenLine, usable: usize) -> bool {
    let stripped = line.trim_start();
    if stripped.is_empty() {
        return true;
    }
    // #3088: 「残り N 件」の行は選択肢の続きではない（結合するとラベルに `… +2 models` が入り、
    // `…` で切り詰めの申告まで立つ）
    if more_row(line).is_some() {
        return true;
    }
    // **構造で「別の要素」と分かるものが先**（幅の見積もりより確実。#1447 で
    // 下限を緩めたので、順序を後ろに置いたままだと兄弟の選択肢を飲みうる）
    if !legacy_side_panel()
        && (cursor_content(line).is_some()
            || is_key_hint(line)
            || is_rule_line(stripped)
            || numbered_choice(strip_indent(line)).is_some())
    {
        return true;
    }
    let leading = line.chars().take_while(|c| *c == ' ').count();
    // 番号なしの並びは兄弟も続きも同じ桁に来て区別できないので、**深い行だけ**を
    // 続きとみなす（`/mcp` のサーバー一覧を 1 個へ畳まないための安全側）
    let deep_enough = if open.numbered {
        leading
            >= if legacy_side_panel() {
                open.indent
            } else {
                open.floor
            }
    } else {
        leading > open.indent
    };
    if !deep_enough {
        return true;
    }
    // **折り返しの続きは「前の行に載らなかったから次の行に来た」もの**。
    // 前の行に最初の語がまだ入る余地があるなら、それは折り返しではなく
    // 別の要素（実採取: 80 桁の AskUserQuestion は選択肢の下に説明行が
    // ラベルと同じ桁で並ぶ）。桁は表示幅ではなく char 数で数えるので、
    // 全角の行では**控えめ**に見積もる = 結合しない側へ倒れる（安全側）。
    // **副画面の縁で切られた行は見積もりを使わない**（#1447）: 折り返し位置は
    // 画面幅ではなく副画面の左端で決まっており、char 数では測れない。
    // **説明つきの並びの選択肢も使わない**（#2302）: どこまでがラベルかは
    // [`label_ends`] が表示幅で決めてあり、全角の char 数はその判定を崩す
    if !open.at_wrap_edge && !open.decided {
        let first_word = stripped
            .split(' ')
            .next()
            .unwrap_or(stripped)
            .chars()
            .count();
        // 前の行の長さは**行末の余白を落として**測る（実画面は幅ぶん空白で埋まることがあり、
        // 埋めたままだと「もう入らない」と誤判定して結合しすぎる側へ倒れる）
        if prev.trim_end().chars().count() + 1 + first_word <= usable {
            return true;
        }
    }
    if legacy_side_panel() {
        return cursor_content(line).is_some()
            || is_key_hint(line)
            || is_rule_line(stripped)
            || numbered_choice(strip_indent(line)).is_some();
    }
    false
}

/// 折り返しを繋ぐときに空白を挟むか（#1447）。
///
/// 英語のラベルは語の切れ目で折り返すので空白が要る（`Yes, switch to` +
/// `Haiku 4.5`）。**副画面の縁で切られた行**（`at_wrap_edge`）は画面幅ではなく
/// 副画面の左端で割れており、日本語では語の途中で割れる。そこへ空白を挟むと
/// `権限を許可して私が流す（ 推奨）` という壊れた語になる（#1447 の実採取）ので、
/// 境界の両側が非 ASCII なら挟まない。
///
/// **副画面が無い画面の番号つき選択肢の繋ぎ目は [`seam`] が表示幅の証拠で決める**（#2324）。
/// ここへ来るのはそれ以外（副画面の縁で切られた行・番号なしの並び・`TAKO_2324_LEGACY=1`）で、
/// 副画面が無ければ従来どおり空白を挟む
fn needs_join_space(head: &str, tail: &str, at_wrap_edge: bool) -> bool {
    if !at_wrap_edge || legacy_side_panel() {
        return true;
    }
    let last = head.chars().next_back();
    let first = tail.chars().next();
    !matches!((last, first), (Some(a), Some(b)) if !a.is_ascii() && !b.is_ascii())
}

/// 選択肢のラベルが折り返された画面を、1 論理行へ戻す（#1131）。
///
/// # なぜ必要か（実採取 2026-09-04。claude 2.1.258 の同じダイアログを 80 桁と 25 桁で）
///
/// ```text
/// 80 桁:  ❯ 1. Yes, switch to Haiku 4.5
///           2. No, go back
///
/// 25 桁:  ❯ 1. Yes, switch to      ← ラベルがここで折れる
///              Haiku 4.5           ← 続き（ラベルの列へ字下げ）
///           2. No, go back
/// ```
///
/// 構造検知（[`detect_choice_list`]）は 1 行 = 1 選択肢を前提にしているので、
/// 狭いペインではラベルが `Yes, switch to` に切り詰められる。**選択肢は見つかるのに
/// ラベルが違う**ので、`respond` のラベル一致検証と #813 の安全な選択肢の選別
/// （`safe_choice`）が静かに外れる。
///
/// 続きの判定は [`starts_new_dialog_block`]。**同じ桁の行は次の選択肢**なので、
/// 番号なしの並び（`/mcp` のサーバー一覧）を 1 個へ畳んでしまうことはない。
/// 番号つき選択肢の続きがラベルの折り返しか説明か（AskUserQuestion は同じ桁に並ぶ）は
/// [`label_ends`] が表示幅で決める（#2302）。
///
/// **2 列レイアウトの選択肢は結合しない**（#1143）。`/model` のように
/// 「ラベル列 + 説明列」で描かれる一覧では、選択肢の下に続くのは**説明列の
/// 折り返し**であってラベルの続きではない。しかも狭幅ではその折り返しが
/// 語境界ではなく**セル単位**で割れる（実採取 = `1M co` / `ntext`）ので、
/// 空白で継ぐと `1M co ntext` という壊れた語がラベルに入る。
/// 列の判定は [`description_column`]
pub fn unwrap_dialog_lines(lines: &[&str]) -> Vec<String> {
    unwrap_dialog_lines_at(lines, &[]).0
}

/// [`unwrap_dialog_lines`] の本体。`at_wrap_edge` は行ごとの
/// 「副画面の縁で切られている」印（#1447。空スライス = 印なし）。
///
/// 番号つき選択肢の続きをどこまでラベルへ結合するかは [`label_ends`] が決める（#2302）。
/// 戻りの 2 つ目はその「ラベルと説明の境目が読めない」行の印（行番号と 1:1）
fn unwrap_dialog_lines_at(lines: &[&str], at_wrap_edge: &[bool]) -> (Vec<String>, Vec<bool>) {
    if legacy_wrapped_dialog() {
        return (lines.iter().map(|l| (*l).to_string()).collect(), Vec::new());
    }
    // 画面の幅（罫線がペイン幅いっぱいに引かれるので最長行がそれに当たる）。
    // 右端の余白ぶんを引いた値が本文の折り返し位置になる（実採取で 3 桁）
    let usable = lines
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0)
        .saturating_sub(DIALOG_RIGHT_PAD);
    // 2 列レイアウトの説明列（#1143）。画面全体の番号つき行から 1 つだけ決める
    let numbered_rows = numbered_rows(lines, lines.len());
    let desc_col = description_column(lines, &numbered_rows);
    let ends = label_ends(lines, at_wrap_edge, &numbered_rows, desc_col, usable);
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    // 続きを受け付けている論理行。None = 受け付けない
    let mut open: Option<OpenLine> = None;
    let mut joined = 0usize;
    for (i, line) in lines.iter().enumerate() {
        if let Some(state) = open {
            if joined < MAX_WRAP_JOIN_LINES.min(state.limit)
                && !starts_new_dialog_block(line, &out[state.row], &state, usable)
            {
                let tail = line.trim();
                let last = &mut out[state.row];
                if last.chars().count() + tail.chars().count() < MAX_WRAP_JOIN_CHARS {
                    // 行末の余白は情報を持たないので落としてから継ぐ。実画面はペイン幅ぶん
                    // 空白で埋まることがあり、そのまま繋ぐとラベルの途中に空白の塊が残って
                    // `respond` のラベル一致検証が外れる（#1131 が直したかったものと同じ形）
                    last.truncate(last.trim_end().len());
                    // 番号つき選択肢の繋ぎ目は表示幅の証拠で決めてある（#2324）
                    let space = ends.space[i]
                        .unwrap_or_else(|| needs_join_space(last, tail, state.at_wrap_edge));
                    if space {
                        last.push(' ');
                    }
                    last.push_str(tail);
                    joined += 1;
                    // **行数は保つ**（画面の行番号と 1:1 のまま扱う）。結合した行は
                    // 空行にしておくと、罫線・兄弟行の走査が「そこで切れる」ので
                    // 元の並びと同じ意味になる
                    out.push(String::new());
                    continue;
                }
            }
        }
        joined = 0;
        let is_numbered =
            numbered_choice(cursor_content(line).unwrap_or_else(|| strip_indent(line))).is_some();
        // 2 列レイアウトの選択肢は続きを受け付けない（下に来るのは説明列の折り返し）
        let two_column = is_numbered && desc_col.is_some() && column_gap(line) == desc_col;
        let row = out.len();
        open = if two_column || ends.join[row] == 0 {
            None
        } else {
            open_line(line, row, at_wrap_edge).map(|o| OpenLine {
                decided: ends.decided[row],
                limit: ends.join[row],
                ..o
            })
        };
        out.push((*line).to_string());
    }
    (out, ends.undecided)
}

/// `line`（`row` 行目）が続きを受け付けるときの状態。結合（[`unwrap_dialog_lines_at`]）と
/// 境目の判定（[`label_ends`]）が同じ状態から [`starts_new_dialog_block`] を呼ぶための 1 実装
fn open_line(line: &str, row: usize, at_wrap_edge: &[bool]) -> Option<OpenLine> {
    let numbered =
        numbered_choice(cursor_content(line).unwrap_or_else(|| strip_indent(line))).is_some();
    content_start_column(line).map(|indent| OpenLine {
        row,
        indent,
        floor: wrap_indent_floor(line).unwrap_or(indent),
        numbered,
        at_wrap_edge: at_wrap_edge.get(row).copied().unwrap_or(false),
        decided: false,
        limit: usize::MAX,
    })
}

// --- ラベルと説明の境目（#2302） ---

/// 番号つき選択肢ごとの「どこまでがラベルか」（[`label_ends`] の戻り。行番号と 1:1）
struct LabelEnds {
    /// 続きを何行までラベルへ結合するか（`usize::MAX` = 従来どおり構造と上限まで・0 = 結合しない）
    join: Vec<usize>,
    /// 表示幅の実測で決めた行か（[`OpenLine::decided`]）
    decided: Vec<bool>,
    /// ラベルの終わりが画面から確定できない（`label_truncated` へ載せる）
    undecided: Vec<bool>,
    /// 続きの行を前の行へ繋ぐとき空白を挟むか（#2324。[`seam`] が決めた行だけ。
    /// None = 従来の規則 = [`needs_join_space`]）
    space: Vec<Option<bool>>,
}

/// 番号つき選択肢の下に続く行が**ラベルの折り返しか説明か**を決める（#2302）。
///
/// # 実測（claude 2.1.301。AskUserQuestion と permission を 25 / 32 / 40 / 80 桁で採取）
///
/// ```text
/// 32 桁:  ❯ 1. Fix the status detection    ← ラベル
///              first (Recommended)         ← ラベルの折り返し
///              Replace the tail window     ← 説明（同じ桁・同じ右端で語単位に折り返す）
///              with the input anchor so a
///           2. Fix dialogs
///              Join wrapped options and    ← `Join` は前の行に入る = 折り返しではない
/// ```
///
/// - ラベルの折り返しと説明は**同じ桁へ字下げされ、同じ右端で語単位に折り返す**ので、
///   字下げでは見分けられない。#1131 の結合は説明をラベルへ飲み、char 数の見積もりは
///   全角の続きを「まだ入る」と読んでラベルの続きを落としていた
/// - 説明の中の改行は改行として描かれない（U+FFFD で 1 行に流れる）。ラベルも説明も
///   1 段落なので、1 つの選択肢の下で**前の行に入る語が次の行へ回った境目**（以下
///   「段落の切れ目」）はラベルと説明の境目の 1 か所しかない
/// - AskUserQuestion の選択肢は説明を必ず持つ（tool の schema が `description` を required にしている）
/// - permission（説明なし）は右端に余白があり、並びの行は画面の端まで届かない
///
/// # 判定
///
/// 段落の切れ目は**表示幅**で測る。右端は並びの行が実際に届いた桁（= 本当の端の下限）なので、
/// 前の行に次の行の最初の語が入るなら、どの折り返し方でもその行は折り返しではない。
///
/// 1. 並びのどこにも段落の切れ目が無い = 説明の証拠が無い。従来（#1131）の結合のまま
///    （permission / 上限ダイアログ / 確認ダイアログはここ）。ただし結合が「右端まで埋まった
///    区切りの無い長い語」の行を飲むときは、説明を飲んだかもしれないので境目を読めない扱い。
///    **説明を必ず持つと分かる並び**（[`carries_descriptions`]。#2320）では、続きが 2 行以上なら
///    ラベルは 1 行目だけ + 境目を読めない扱い、続きが 1 行ならそれが説明
///    （どのラベルも右端近くまで届き説明の最初の語が入らないと、切れ目が並びのどこにも出ない。
///    実採取 32〜37 桁で説明が丸ごとラベルへ混ざっていた）。従来の結合（char 数の見積もり）が
///    続きを「別の要素」と読んでも同じ扱い（#2324: 全角の続きは表示幅では前の行に入らないのに
///    char 数では入ると読まれ、ラベルの続きが申告なしで落ちていた）。続きの 1 行目が長い語の
///    証拠（[`long_word_evidence`]）を持てば、そこから説明
/// 2. 説明つきの並び（切れ目が 1 つでもある）では選択肢ごとに:
///    - 段落の切れ目があれば、その手前までがラベル
///    - 続きの 1 行目が右端まで埋まった区切りの無い長い語で、**それがラベルの続きではありえない
///      証拠**（[`long_word_evidence`]。#2324）があれば、そこから説明（簡潔なラベルは
///      行幅を超える語を続けない。日本語の説明は語の区切りが少なく、広いペインでもここに当たる）
///    - 続きが 1 行だけならそれが説明（説明は必ずある）
///    - それ以外は境目が読めない: ラベルは 1 行目だけ・`label_truncated`
///
/// 最後に、ラベルへ繋ぐ行ごとに**繋ぎ目で空白を挟むか**を [`seam`] で決める（#2324）。
/// 決まらない繋ぎ目があればその手前で結合を止め、`label_truncated` にする
/// （`label` は確実に分かっている先頭部分だけ = 本当のラベルの接頭辞）
fn label_ends(
    lines: &[&str],
    at_wrap_edge: &[bool],
    rows: &[usize],
    desc_col: Option<usize>,
    usable: usize,
) -> LabelEnds {
    let n = lines.len();
    let mut ends = LabelEnds {
        join: vec![usize::MAX; n],
        decided: vec![false; n],
        undecided: vec![false; n],
        space: vec![None; n],
    };
    if legacy_2302() {
        return ends;
    }
    let legacy = legacy_2324();
    let cut = |i: usize| at_wrap_edge.get(i).copied().unwrap_or(false);
    let two_column = |r: usize| desc_col.is_some() && column_gap(lines[r]) == desc_col;
    let screen = lines.iter().map(|l| display_width(l)).max().unwrap_or(0);
    for chain in numbered_chains(lines, rows) {
        let carries = carries_descriptions(lines, &chain);
        // 2 列レイアウト（#1143）と副画面つき（#1447）の選択肢は従来どおり（説明列 /
        // 副画面の縁で折り返すので、並びの右端の考え方が当たらない）
        let members: Vec<(usize, Vec<usize>)> = chain
            .into_iter()
            .filter(|&r| !cut(r) && !two_column(r))
            .map(|r| (r, wrap_block(lines, r)))
            .collect();
        let edge = members
            .iter()
            .flat_map(|(r, block)| std::iter::once(*r).chain(block.iter().copied()))
            .map(|i| display_width(lines[i]))
            .max()
            .unwrap_or(0);
        let breaks: Vec<Option<usize>> = members
            .iter()
            .map(|(r, block)| paragraph_break(lines, at_wrap_edge, *r, block, edge))
            .collect();
        let described = breaks.iter().any(Option::is_some);
        for ((r, block), brk) in members.iter().zip(&breaks) {
            if block.is_empty() {
                continue;
            }
            let long_start = long_word_start(lines, block, edge, screen);
            // #2324: 長い語の形だけでは「ラベルの最後の語がちょうど行を埋めた」形と見分けられない
            // （実採取: 27 桁の `3. Issue` + `を閉じて調査だけにする`）。ラベルの続きではありえない
            // 証拠があるときだけ説明の始まりと読む
            let long_desc = long_start && (legacy || long_word_evidence(lines, block));
            // 従来の結合（char 数の見積もり）が続きの 1 行目を飲むか
            let joins = open_line(lines[*r], *r, at_wrap_edge)
                .is_some_and(|o| !starts_new_dialog_block(lines[block[0]], lines[*r], &o, usable));
            if !described {
                if carries && (joins || !legacy) {
                    // #2320: 説明は必ずある。続きは「入らなかったラベルの続き」とも「説明の 1 行目」
                    // とも取れる = 1 行目だけ + 申告。続きが 1 行だけならそれが説明。
                    // #2324: 見積もりが「別の要素」と読んでも表示幅では切れ目が無い = 同じ扱い。
                    // 続きの 1 行目が長い語の証拠を持てば、そこから説明
                    ends.join[*r] = 0;
                    ends.undecided[*r] = block.len() > 1 && (legacy || !long_desc);
                    continue;
                }
                // 1: 従来の結合のまま。長い語の行を飲むときだけ境目を読めない扱い
                ends.undecided[*r] = long_start && joins;
            } else {
                ends.decided[*r] = true;
                ends.join[*r] = match brk {
                    // 結合の上限を超えるラベルは途中までしか繋がらない = 申告する
                    Some(k) if *k > MAX_WRAP_JOIN_LINES => {
                        ends.undecided[*r] = true;
                        *k
                    }
                    Some(k) => *k,
                    None if long_desc || block.len() == 1 => 0,
                    None => {
                        ends.undecided[*r] = true;
                        0
                    }
                };
            }
            if legacy {
                continue;
            }
            // #2324: ラベルへ繋ぐ行ごとに繋ぎ目の空白を決める。決まらない繋ぎ目の手前で止めて申告する
            let joined = match ends.join[*r] {
                usize::MAX if joins => block.len(),
                usize::MAX => 0,
                k => k.min(block.len()),
            }
            .min(MAX_WRAP_JOIN_LINES);
            for k in 0..joined {
                let prev = if k == 0 { *r } else { block[k - 1] };
                let before = k
                    .checked_sub(1)
                    .map(|j| if j == 0 { *r } else { block[j - 1] });
                match seam(lines, before, prev, block[k], edge) {
                    Seam::Space => ends.space[block[k]] = Some(true),
                    Seam::Joined => ends.space[block[k]] = Some(false),
                    Seam::Unknown => {
                        ends.join[*r] = k;
                        ends.undecided[*r] = true;
                        break;
                    }
                }
            }
        }
    }
    ends
}

/// 折り返しの繋ぎ目（[`seam`] の判定。#2324）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seam {
    /// 空白で折り返した（語の途中では割っていない）= 空白を戻す
    Space,
    /// 1 つの語の途中で割った = 空白を挟まない
    Joined,
    /// 画面からは決まらない
    Unknown,
}

/// ラベルの続きの行 `next` を前の行 `prev` へ繋ぐとき、繋ぎ目に空白があったか（#2324）。
///
/// # 実測（claude 2.1.301。AskUserQuestion を 24〜44・50・60・80 桁で採取）
///
/// claude は空白で折り返すと空白を消し、空白の無い語は**行幅を超えるときだけ**字の間で割る
/// （行幅に収まる語は次の行へ丸ごと送る。日本語は空白が無いので 1 つの長い語として割られる）。
///
/// ```text
/// 28 桁:  ❯ 1. ダイアログの検知を先に   ← 語の途中で割った（空白なし）
///              直す
/// 28 桁:  ❯ 1. はい、ぜんぶ進めますよ   ← 空白で折り返した（本当のラベルは `…よ つづきも見る`）
///              つづきも見る
/// ```
///
/// 上の 2 つは字面が同じ形（前の行が右端まで埋まり、全角どうしで繋がる）なので、前の行の
/// 埋まり方だけでは決まらない（全採取の全角どうしの繋ぎ目で、埋まった 40 か所のうち 2 か所が
/// 空白あり）。そこで次の証拠があるときだけ決め、無ければ [`Seam::Unknown`]（推測で繋がない）:
///
/// 1. 前の行に次の行の 1 文字目がまだ入る = 字で割るなら入れていた → 空白
///    （前々行が右端に届いた行は 1 桁狭い = [`paragraph_break`] と同じ見積もり）
/// 2. 次の行が行頭に来ない字（閉じ括弧・句読点。[`cannot_begin_element`]）で始まる → 語の途中
/// 3. 繋ぎ目をまたぐ語（前の行の最後の空白より後ろ + 次の行の最初の空白まで）が行幅に収まる
///    = 1 語なら次の行へ丸ごと送られていた → 空白（英語の折り返しはほぼここで決まる）
fn seam(lines: &[&str], before: Option<usize>, prev: usize, next: usize, edge: usize) -> Seam {
    let head = lines[next].trim();
    let Some(first) = head.chars().next() else {
        return Seam::Space;
    };
    let hidden_space = usize::from(before.is_some_and(|b| display_width(lines[b]) >= edge));
    if display_width(lines[prev]) + hidden_space + char_width(first) <= edge {
        return Seam::Space;
    }
    if cannot_begin_element(first) {
        return Seam::Joined;
    }
    let tail = lines[prev]
        .trim_end()
        .rsplit(' ')
        .next()
        .unwrap_or_default();
    let lead = head.split(' ').next().unwrap_or_default();
    let indent = lines[next].chars().take_while(|c| *c == ' ').count();
    if display_width(tail) + display_width(lead) <= edge.saturating_sub(indent) {
        return Seam::Space;
    }
    Seam::Unknown
}

/// 行頭に来ない字（#2324）。閉じ括弧・句読点・小書きの仮名・長音は語の先頭にならないので、
/// 行頭に出ていれば 1 つの語を字の間で割った続き（ラベルや説明の始まりではない）。
/// 語の先頭になりうる字（`.env` の `.`・箇条書きの `・` など）は入れない
const NO_LINE_START: &[char] = &[
    '）', '」', '』', '】', '〕', '〉', '》', '］', '｝', ')', ']', '}', '、', '。', '，', '．',
    '：', '；', '！', '？', ',', 'ー', 'ぁ', 'ぃ', 'ぅ', 'ぇ', 'ぉ', 'っ', 'ゃ', 'ゅ', 'ょ', 'ゎ',
    'ァ', 'ィ', 'ゥ', 'ェ', 'ォ', 'ッ', 'ャ', 'ュ', 'ョ', 'ヮ', 'ヵ', 'ヶ', '々',
];

/// `c` が行頭に来ない字か（[`NO_LINE_START`]）
fn cannot_begin_element(c: char) -> bool {
    NO_LINE_START.contains(&c)
}

/// 1 文字の表示幅（全角は 2 桁）
fn char_width(c: char) -> usize {
    unicode_width::UnicodeWidthChar::width(c).unwrap_or(0)
}

/// ラベルに入る空白の無い語の幅の上限（表示幅。#2324）。AskUserQuestion の schema は label を
/// 「concise (1-5 words)」と指示しており（claude 2.1.301 の実文字列）、全角 20 字を超える
/// 空白の無い語はラベルに来ない前提で、[`long_word_evidence`] の 2 つ目の証拠に使う
const LABEL_WORD_MAX: usize = 40;

/// 長い語の形（[`long_word_start`]）の続きの 1 行目が、**ラベルの続きではありえない**証拠を
/// 持つか（#2324）。
///
/// 形だけでは「行幅を超える長い語の途中」と「ラベルの最後の語がちょうど行を埋めた」が
/// 見分けられない（実採取: 27 桁の `3. Issue` + `を閉じて調査だけにする`（22 桁 = 行幅
/// ちょうど）+ 説明。修正前は説明の始まりと読んでラベルの続きを申告なしで落とした）。証拠は:
///
/// 1. 2 行目が行頭に来ない字で始まる（[`cannot_begin_element`]）= 1 行目は字の間で割られた
///    長い語の途中（実採取 32 桁: `判定の材料（画面の末尾の窓` + `）が共通なので…`）
/// 2. 1 行目の語がラベルに入る語の幅（[`LABEL_WORD_MAX`]）を超える = 広いペインで説明が
///    区切りの無い長い語で始まる形（実採取 60 桁: `判定の材料（画面の末尾の窓）が共通なので、
///    窓の取り方を`（54 桁））
fn long_word_evidence(lines: &[&str], block: &[usize]) -> bool {
    let (Some(&first), Some(&second)) = (block.first(), block.get(1)) else {
        return false;
    };
    lines[second]
        .trim_start()
        .chars()
        .next()
        .is_some_and(cannot_begin_element)
        || display_width(lines[first].trim()) > LABEL_WORD_MAX
}

/// `TAKO_2324_LEGACY=1` で #2324 前（長い語の形だけで説明の始まりと読み、続きの繋ぎ目に
/// 必ず空白を挟み、説明を持つ並びで見積もりが「別の要素」と読んだ続きを申告しない）へ戻す（A/B 用）
fn legacy_2324() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_2324_LEGACY").is_ok_and(|v| v == "1"))
}

/// AskUserQuestion の自由入力の選択肢（#2320）。claude は質問の選択肢の後ろへ必ず足す
/// （実採取: 2.1.301 の 24〜80 桁の全採取と、それより前の既存 fixture `ASK_USER_QUESTION`）
const FREE_TEXT_LABEL: &str = "Type something.";

/// 並び `chain` が**選択肢ごとに説明を持つ**と分かるか（#2320）。
///
/// 自由入力の選択肢（[`FREE_TEXT_LABEL`]）がある並びは AskUserQuestion で、その選択肢は
/// 説明を必ず持つ（tool の schema が `description` を required にしている）。説明は色
/// （256 色の 246）で描き分けられているが、検知器が受け取る画面テキスト（GUI のグリッド・
/// `capture-pane -p`）には残らないので、並びの側のこの手がかりを使う。
/// 無ければ説明を持つと分からない = 従来の結合のまま（permission 等を変えない）
fn carries_descriptions(lines: &[&str], chain: &[usize]) -> bool {
    !legacy_2320()
        && chain.iter().any(|&r| {
            numbered_choice(cursor_content(lines[r]).unwrap_or_else(|| strip_indent(lines[r])))
                .is_some_and(|(_, label)| label.trim() == FREE_TEXT_LABEL)
        })
}

/// `TAKO_2320_LEGACY=1` で #2320 前（段落の切れ目が並びのどこにも無ければ、説明を持つ並びでも
/// 従来の結合のまま）へ戻す（A/B 用）
fn legacy_2320() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_2320_LEGACY").is_ok_and(|v| v == "1"))
}

/// 番号つき行を「同じ並び」（[`numbered_follows`]）ごとに分ける。`rows` は昇順
fn numbered_chains(lines: &[&str], rows: &[usize]) -> Vec<Vec<usize>> {
    let mut chains: Vec<Vec<usize>> = Vec::new();
    for &r in rows {
        match chains.last_mut() {
            Some(chain) if chain.last().is_some_and(|&p| numbered_follows(lines, p, r)) => {
                chain.push(r)
            }
            _ => chains.push(vec![r]),
        }
    }
    chains
}

/// 選択肢 `r` の下に続く「折り返しの続きでありうる行」の連なり（字下げが下限以上で、
/// 選択カーソル / 番号つき選択肢 / 案内 / 罫線ではない行）。[`starts_new_dialog_block`] の
/// 構造の条件と同じ
fn wrap_block(lines: &[&str], r: usize) -> Vec<usize> {
    let Some(floor) = wrap_indent_floor(lines[r]) else {
        return Vec::new();
    };
    lines
        .iter()
        .enumerate()
        .skip(r + 1)
        .take_while(|(_, line)| {
            let stripped = line.trim_start();
            !stripped.is_empty()
                && cursor_content(line).is_none()
                && !is_key_hint(line)
                && !is_rule_line(stripped)
                && more_row(line).is_none()
                && numbered_choice(strip_indent(line)).is_none()
                && line.chars().take_while(|c| *c == ' ').count() >= floor
        })
        .map(|(i, _)| i)
        .collect()
}

/// 選択肢 `r` の続き `block` の中の**段落の切れ目**（前の行に入る語が次の行へ回った位置）。
/// 返すのは切れ目の後ろの行の `block` 内の添字（0 = 選択肢の行の直後から説明）。
/// 副画面の縁で切られた行（#1447）からの境目は幅で測れないので見ない。
///
/// **右端ちょうどまで埋まった行の次の行は 1 桁狭い**（実採取 25 桁: `long footer does not`
/// （25 桁）の次の `hide the error`（19 桁）に `line.` が入らず、`Join wrapped options`（25 桁）
/// の次の `and key hints` に `before` が入らない）。折り返し器がその行の頭に空白を 1 つ置いて
/// 幅を数え、表示では落としている形なので、前々行が右端に届いていれば前の行を 1 桁広く見積もる
/// （= 切れ目と言い切らない側。外すと説明の途中を切れ目と読む）
fn paragraph_break(
    lines: &[&str],
    at_wrap_edge: &[bool],
    r: usize,
    block: &[usize],
    edge: usize,
) -> Option<usize> {
    let mut before: Option<usize> = None;
    let mut prev = r;
    for (k, &i) in block.iter().enumerate() {
        let first_word = lines[i].trim_start().split(' ').next().unwrap_or_default();
        let measurable = !at_wrap_edge.get(prev).copied().unwrap_or(false);
        let hidden_space = usize::from(before.is_some_and(|b| display_width(lines[b]) >= edge));
        if measurable
            && display_width(lines[prev]) + hidden_space + 1 + display_width(first_word) <= edge
        {
            return Some(k);
        }
        before = Some(prev);
        prev = i;
    }
    None
}

/// 続きの 1 行目が**右端まで埋まった区切りの無い長い語**か（#2302）。
///
/// 行が端まで埋まり（全角 1 文字ぶんの余りを許す）、語の区切りが無く、次の行へ続いている =
/// 行幅を超える 1 語を割った途中。並びの行が画面の端まで届いていない画面（右端に余白のある
/// ダイアログ = permission）では「埋まった」を測れないので当てない
fn long_word_start(lines: &[&str], block: &[usize], edge: usize, screen: usize) -> bool {
    let Some(&first) = block.first() else {
        return false;
    };
    block.len() >= 2
        && edge + 1 >= screen
        && !lines[first].trim().contains(' ')
        && display_width(lines[first]) + 1 >= edge
}

/// 行の表示幅（行末の余白を落とす。全角は 2 桁）
fn display_width(line: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(line.trim_end())
}

/// `TAKO_2302_LEGACY=1` で #2302 前（番号つき選択肢の続きを char 数の見積もりだけで結合し、
/// 境目が読めない印を立てない）へ戻す（A/B 用）
fn legacy_2302() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_2302_LEGACY").is_ok_and(|v| v == "1"))
}

/// その行の「マーカーが始まる桁」（行頭空白 + 縦罫線 + 選択カーソルを除いた位置）。
/// 番号つき選択肢ならここに `N.` が来る。本文を持たない行（罫線・キー案内・空行）は `None`
fn marker_start_column(line: &str) -> Option<usize> {
    let stripped = line.trim_start();
    if stripped.is_empty() {
        return None;
    }
    // 罫線と操作キーの案内は**続きを受け付けない**（本文ではないので折り返されない）。
    // 受け付けると、箱の境界である罫線が直後の見出しを吸って `header_block` の
    // 「罫線でそれまでを捨てる」が効かなくなる（実採取 fixture で踏んだ）
    // #3088: 「残り N 件」の行も本文ではない（続きを受け付けない）
    if is_rule_line(stripped) || is_key_hint(line) || more_row(line).is_some() {
        return None;
    }
    Some(match cursor_content(line) {
        Some(inner) => line[..subslice_offset(line, inner)].chars().count(),
        // #3088: 選択カーソルの列にスクロールの印がある番号つきの行（`↓ 3.`）は印の後ろ =
        // 兄弟の番号と同じ桁。印の手前の空白だけを数えると、続きの下限が 2 桁浅くなる
        None => match numbered_mark_split(line) {
            Some((_, inner)) => line[..subslice_offset(line, inner)].chars().count(),
            None => line.chars().take_while(|c| *c == ' ').count(),
        },
    })
}

/// その行の「中身が始まる桁」（行頭空白 + 縦罫線 + 選択カーソル + 番号を除いた位置）
fn content_start_column(line: &str) -> Option<usize> {
    let base = marker_start_column(line)?;
    // 番号つきなら番号とドットの後ろがラベルの列
    let inner = cursor_content(line).unwrap_or_else(|| strip_indent(line));
    match numbered_choice(inner) {
        Some((_, label)) => {
            let consumed = inner.chars().count() - label.chars().count();
            Some(base + consumed)
        }
        None => Some(base),
    }
}

/// 折り返しの続きが字下げされる**下限**の桁（#1447）。
///
/// 番号つき選択肢の続きが**どの桁へ揃うかは描画側の都合で変わる**。実採取:
///
/// ```text
/// 通常のダイアログ（ラベル列へ揃う。中身の桁 = 5）
///   ❯ 1. Yes, switch to
///        Haiku 4.5
///
/// 副画面つき（side-by-side。中身の桁 = 5 なのに続きは 4）
///   ❯ 1. 権限を許可して私が流す（
///       推奨）
/// ```
///
/// 中身の桁を下限にすると後者が「ダイアログの外」に落ちて、選択肢の並びが
/// 1 行で切れる（#1447 の不検知の真因）。そこで**マーカー（`N.`）より右**という
/// 下限だけを条件にする。番号なしの行は従来どおり中身の桁が下限
fn wrap_indent_floor(line: &str) -> Option<usize> {
    let content = content_start_column(line)?;
    if legacy_side_panel() {
        return Some(content);
    }
    let numbered =
        numbered_choice(cursor_content(line).unwrap_or_else(|| strip_indent(line))).is_some();
    match numbered {
        true => Some(marker_start_column(line)? + 1),
        false => Some(content),
    }
}

/// `TAKO_1131_LEGACY=1` で #1131 前（折り返しを結合しない）へ戻す（A/B 用）
fn legacy_wrapped_dialog() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_1131_LEGACY").is_some())
}

/// 走査する下端からの行数。ダイアログは選択肢 + 説明で 20 行を超えることがある
/// （実採取: `/mcp` の 12 サーバー一覧で 20 行）ので入力欄判定より広く取る
const SCAN_ROWS: usize = 40;

/// 選択カーソル（`❯` / `›` / `>`）で始まる行なら、カーソルを除いた中身を返す。
///
/// 枠線つきで描かれる TUI（`│ ❯ hello │`）でも拾えるよう行頭の縦罫線は 1 つ剥がす。
/// ASCII の `>` はシェルの PS2・リダイレクトと衝突するため
/// 「`>` 単独 or `> `＋内容」だけをカーソルとみなす（`screen::starts_with_prompt` と同じ規則）
pub fn cursor_content(line: &str) -> Option<&str> {
    let t = strip_indent(line);
    t.strip_prefix('❯')
        .or_else(|| t.strip_prefix('›'))
        .or_else(|| match t.strip_prefix('>') {
            Some(rest) if rest.is_empty() || rest.starts_with(' ') => Some(rest),
            _ => None,
        })
        .map(str::trim)
}

/// 行頭の空白（と縦罫線 1 つ）を落とす。番号つき選択肢の前のスクロールの印
/// （`↓ 3.` / `↑ 4.`。選択カーソルと同じ列に描かれる）も落とす（#3088）。
/// **番号つきの判定はすべてここを通る**ので、印の付いた端の行も並びに入る
fn strip_indent(line: &str) -> &str {
    match numbered_mark_split(line) {
        Some((_, inner)) => inner,
        None => strip_frame(line),
    }
}

/// 行頭の空白と縦罫線 1 つを落とす（スクロールの印は残す）
fn strip_frame(line: &str) -> &str {
    let t = line.trim_start();
    t.strip_prefix('│')
        .or_else(|| t.strip_prefix('┃'))
        .unwrap_or(t)
        .trim_start()
}

// --- スクロールする並びの端の印（#3088） ---

/// 選択カーソルの列に描かれるスクロールの印の向き（#3088）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScrollMark {
    /// `↑`（窓より上に続きがある。窓の先頭の行に付く）
    Up,
    /// `↓`（窓より下に続きがある。窓の最後の行に付く）
    Down,
}

/// `t`（行頭の空白と縦罫線を落とした行）がスクロールの印で始まるなら、印と印の後ろの中身
/// （`t` の部分スライス）。
///
/// claude 2.1.323 の選択肢の行は先頭の 2 桁を「フォーカス中は `❯`・窓の下に続きがあれば `↓`・
/// 上に続きがあれば `↑`・それ以外は空白」で描き分ける（本体の実装で確認。番号の有無に依らない
/// 同じ部品）。実採取は `/model` の `↓ 3. Fable …`。「残り N 件」の行（[`more_row`]）は印ではない
fn scroll_mark(t: &str) -> Option<(ScrollMark, &str)> {
    if legacy_3088() {
        return None;
    }
    let (mark, rest) = match t.chars().next()? {
        '↑' => (ScrollMark::Up, &t['↑'.len_utf8()..]),
        '↓' => (ScrollMark::Down, &t['↓'.len_utf8()..]),
        _ => return None,
    };
    let inner = rest.strip_prefix(' ')?.trim_start();
    if inner.is_empty() || more_row(t).is_some() {
        return None;
    }
    Some((mark, inner))
}

/// 行がスクロールの印つきの**番号つき選択肢**（`↓ 3. Fable`）なら、印と印の後ろの中身（#3088）
fn numbered_mark_split(line: &str) -> Option<(ScrollMark, &str)> {
    scroll_mark(strip_frame(line)).filter(|(_, inner)| numbered_choice(inner).is_some())
}

/// 番号つきの並びの行の印（[`hidden_options`] に渡す形）
fn numbered_mark(line: &str) -> Option<ScrollMark> {
    numbered_mark_split(line).map(|(mark, _)| mark)
}

/// 番号なしの並びで、選択カーソルの列（中身の桁 `indent` の 2 桁手前）にスクロールの印が
/// 描かれた兄弟の行なら、印と中身（#3088）。
///
/// 印は選択カーソル `❯ ` と同じ 2 桁を占めるので、中身は兄弟と同じ `indent` から始まる。
/// **ラベルの列にある矢印は剥がさない**（そこにある `↓` はラベルの一部か「残り N 件」の行）。
/// 矢印のキーの案内（`↑ to tabs`）も兄弟ではない
fn gutter_sibling(line: &str, indent: usize) -> Option<(ScrollMark, &str)> {
    let t = strip_frame(line);
    let (mark, inner) = scroll_mark(t)?;
    if inner.split_whitespace().next() == Some("to") {
        return None;
    }
    let col = |s: &str| line[..subslice_offset(line, s)].chars().count();
    (col(t) + 2 == indent && col(inner) == indent).then_some((mark, inner))
}

/// 「残り N 件」の行の先頭の印（`↓ 33 more` / `↑ 3 more above` / `… +2 models`）
const MORE_ROW_LEADS: &[char] = &['↓', '↑', '…'];

/// 「残り N 件」の行の名詞の語の数の上限（実採取 `more` / `models`・本体の `more above`）
const MORE_ROW_WORDS: usize = 3;

/// スクロールする並びの端の「残り N 件」の行なら、隠れた数（#3088）。
///
/// 実採取（claude 2.1.323）: `/model` の `… +2 models`（並びの直下・番号の右）と `/config` の
/// `↓ 33 more`（並びの直下・兄弟と同じ桁）。本体には上端の `↑ N more above` もある。
/// 形は「先頭の `↓` / `↑` / `…` + 空白 + 件数（`+` 付きも可）+ 英小文字の語 1〜3 個」で、
/// 件数の無い `↑ more above` は数の読めない残りの行。語に記号や大文字が混ざる行
/// （`… +12 lines (ctrl+o to expand)` = ツールの出力の省略）は当たらない
fn more_row(line: &str) -> Option<HiddenCount> {
    if legacy_3088() {
        return None;
    }
    let rest = line.trim().strip_prefix(MORE_ROW_LEADS)?;
    if !rest.starts_with(' ') {
        return None;
    }
    let words: Vec<&str> = rest.split_whitespace().collect();
    let (first, tail) = words.split_first()?;
    let digits = first.strip_prefix('+').unwrap_or(first);
    let (count, noun) = if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        (
            HiddenCount::Known(digits.parse().ok().filter(|n| *n > 0)?),
            tail,
        )
    } else {
        // 件数の無い形は `more …` だけ（`↓ Download` のような語を残りの行と読まない）
        if *first != "more" {
            return None;
        }
        (HiddenCount::Unknown, &words[..])
    };
    let noun_ok = (1..=MORE_ROW_WORDS).contains(&noun.len())
        && noun
            .iter()
            .all(|w| w.bytes().all(|b| b.is_ascii_lowercase()));
    noun_ok.then_some(count)
}

/// 並び `rows`（選択肢の行・昇順）の外に隠れた選択肢（#3088）。`mark` は行の印を読む関数
/// （番号つき = [`numbered_mark`]・番号なし = [`gutter_sibling`]）。
///
/// - 上: 並びの直上の「残り N 件」の行の数。無ければ先頭の行の `↑`（番号つきなら先頭の番号 − 1 が
///   隠れた数 = 番号は 1 から振られる。番号なしは数が読めない）
/// - 下: 最後の選択肢（とその説明の折り返し）の直下の「残り N 件」の行の数。無ければ最後の行の
///   `↓`（数は読めない）
///
/// 「残り N 件」の行は並びの最も浅い行の桁より浅くないものだけを採る（0 桁の会話ログを拾わない）
fn hidden_options(
    lines: &[&str],
    rows: &[usize],
    mark: impl Fn(&str) -> Option<ScrollMark>,
) -> HiddenOptions {
    let (Some(&first), Some(&last)) = (rows.first(), rows.last()) else {
        return HiddenOptions::default();
    };
    if legacy_3088() {
        return HiddenOptions::default();
    }
    let leading = |line: &str| line.chars().take_while(|c| *c == ' ').count();
    let floor = rows.iter().map(|&i| leading(lines[i])).min().unwrap_or(0);
    let more_at = |i: usize| {
        lines
            .get(i)
            .filter(|l| leading(l) >= floor)
            .and_then(|l| more_row(l))
    };
    let above = match first.checked_sub(1).and_then(more_at) {
        Some(count) => count,
        None => match mark(lines[first]) {
            Some(ScrollMark::Up) => match numbered_value(lines[first]) {
                Some(n) if n > 1 => HiddenCount::Known(n - 1),
                _ => HiddenCount::Unknown,
            },
            _ => HiddenCount::None,
        },
    };
    // 最後の選択肢の説明が折り返していれば、その続きの下（狭いペインの 2 列レイアウト）
    let after = wrap_block(lines, last).last().copied().unwrap_or(last) + 1;
    let below = match more_at(after) {
        Some(count) => count,
        None => match mark(lines[last]) {
            Some(ScrollMark::Down) => HiddenCount::Unknown,
            _ => HiddenCount::None,
        },
    };
    HiddenOptions { above, below }
}

/// #3088 の A/B の env（`1` = 修正前の形 = 行頭のスクロールの印も「残り N 件」の行も読まない）
pub const ISSUE3088_LEGACY_ENV: &str = "TAKO_3088_LEGACY";

/// #3088 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では env を読まず常に
/// false = 本番の GUI では効かない）
fn legacy_3088() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| {
        crate::paths::is_verification_process()
            && matches!(
                std::env::var(ISSUE3088_LEGACY_ENV).ok().as_deref(),
                Some("1" | "true" | "on")
            )
    })
}

/// 番号つき選択肢なら `(番号, ラベル)` を返す。
/// 番号は 1 桁に限らない（10 個超の選択肢を持つ TUI のため。#748 のエッジ検証）
pub fn numbered_choice(inner: &str) -> Option<(u32, &str)> {
    let digits = inner.len() - inner.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    // 切り出し安全: digits は先頭の ASCII 数字のバイト数
    let (number, rest) = (&inner[..digits], &inner[digits..]);
    let label = rest.strip_prefix(". ")?;
    number.parse().ok().map(|n| (n, label))
}

/// `inner`（`line` の部分スライス）が `line` の何バイト目から始まるかを返す。
///
/// **`line.len() - inner.len()` で求めてはいけない**: [`cursor_content`] は `trim` で
/// **末尾も**削るので、行の右側が空白で埋まっている実画面ではその分だけ後ろへずれる。
/// 全角を含む行ではずれた位置が文字の途中を指し、`line[..offset]` が panic する
/// （#1131 の実装で実際に踏んだ。`origin/main` は同じ入力で落ちない = 回帰だった）
fn subslice_offset(line: &str, inner: &str) -> usize {
    // 部分スライスなのでアドレスの差が開始バイト位置になる（unsafe は要らない）
    inner.as_ptr() as usize - line.as_ptr() as usize
}

/// その行の「中身が始まる桁」（行頭空白 + 縦罫線 + 選択カーソルを除いた位置）。
/// 桁は**表示幅ではなく char 数**で数える（全角の選択肢でも兄弟行の空白は半角なので一致する）
fn content_column(line: &str) -> Option<usize> {
    let inner = cursor_content(line)?;
    Some(line[..subslice_offset(line, inner)].chars().count())
}

/// 選択カーソルのない兄弟行か（中身の開始桁がカーソル行と一致する非空行）。
/// 選択カーソルの列にスクロールの印が描かれた端の行（#3088。[`gutter_sibling`]）も兄弟
fn aligned_sibling(line: &str, indent: usize) -> bool {
    if line.trim().is_empty() || cursor_content(line).is_some() {
        return false;
    }
    let stripped = line.trim_start();
    let leading = line.len() - stripped.len();
    // 切り出し安全: leading は trim_start が残した後ろ側の始まり = 文字境界
    line[..leading].chars().count() == indent || gutter_sibling(line, indent).is_some()
}

/// 操作キーの案内行か（選択肢一覧から除くため。ラベル付けにのみ使う文言判定で、
/// **ダイアログの存在判定には使わない**）
pub fn is_key_hint(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("↑/↓")
        || t.starts_with("Press enter")
        || t.starts_with("Enter to")
        || t.starts_with("Esc ")
        || t.contains("to navigate")
        || t.contains("Navigate ·")
        || t.contains("enter Confirm")
        || t.contains("to cancel")
}

/// キーの案内で答えるダイアログの選択肢 1 つ（#2841）。
///
/// 選択カーソルも番号も無く、**確定キーの案内の行そのものが選択肢**になっているダイアログがある。
/// 実採取（claude 2.1.319 / 2.1.322）の auto mode の確認「Auto mode can't check actions in this
/// session」は下端に `Enter to stay in auto mode · shift+Tab to leave for accept edits mode and stop ·
/// Esc to cancel` だけを描き、押したキーで答えが決まる。`<キー> to <動詞>` の 1 区切りがこれ 1 つ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyHintChoice {
    /// 画面の綴りのキー（`Enter` / `shift+Tab` / `Esc`）
    pub key_text: String,
    /// 送るキー名（[`crate::backend::key_name_bytes`] の語彙）。綴りを語彙へ落とせなければ None
    /// （**推測しない**。違うキーを送るとダイアログを誤操作する）
    pub key: Option<String>,
    /// `to` の後ろの動詞（`stay in auto mode`）。選択肢のラベルになる
    pub action: String,
}

/// 案内のキーの語の数の上限（`shift+Tab` / `ctrl+e` は 1 語・codex の `Press enter` は 2 語）
const KEY_HINT_CHOICE_KEY_WORDS: usize = 2;

/// `<キー> to <動詞>` を ` · ` で並べた案内の文を区切りごとに読む（#2841）。
///
/// [`hint_shape`]（選択肢の並びの下の案内を見分ける）と違い、**動詞の長さを縛らない**
/// （auto mode の確認の動詞は `leave for accept edits mode and stop` = 7 語）。代わりに区切りが
/// 1 つでも形でなければ `None` を返す（会話の本文を案内と読まない）。形:
///
/// - キーは 1〜2 語の ASCII と矢印だけ（[`hint_segment`] と同じ字種）
/// - 動詞は 1 語以上の英単語（ASCII の英字・数字と `'` `-` `,` `.` `(` `)` `/`）
///
/// 狭いペインで案内が折り返されていたら、呼び手が行を空白でつないでから渡す
/// （`·` の前後の空白は区切りに含めて読む）
pub fn parse_key_hint_choices(text: &str) -> Option<Vec<KeyHintChoice>> {
    let mut out = Vec::new();
    for seg in text.split('\u{b7}').map(str::trim) {
        let words: Vec<&str> = seg.split_whitespace().collect();
        let to = words.iter().position(|w| *w == "to")?;
        let (key_words, verb) = (&words[..to], &words[to + 1..]);
        let key_char = |c: char| c.is_ascii_graphic() || "↑↓←→".contains(c);
        if key_words.is_empty()
            || key_words.len() > KEY_HINT_CHOICE_KEY_WORDS
            || !key_words.iter().all(|w| w.chars().all(key_char))
        {
            return None;
        }
        let verb_char = |c: char| c.is_ascii_alphanumeric() || "'-,.()/".contains(c);
        if verb.is_empty() || !verb.iter().all(|w| w.chars().all(verb_char)) {
            return None;
        }
        let key_text = key_words.join(" ");
        out.push(KeyHintChoice {
            key: hint_key_name(&key_text),
            key_text,
            action: verb.join(" "),
        });
    }
    (!out.is_empty()).then_some(out)
}

/// 案内の綴りのキーを [`crate::backend::key_name_bytes`] の語彙へ直す（#2841）。
///
/// claude の案内の綴り（実採取: `Enter` / `Esc` / `Tab` / `shift+Tab` / `ctrl+e` / `n`）を受ける。
/// 1 文字のキー以外は大小を問わない。語彙に無い綴り（`↑/↓`・`Press enter` ほか）は `None`（推測しない）
pub fn hint_key_name(key_text: &str) -> Option<String> {
    let trimmed = key_text.trim();
    // 1 文字の印字可能 ASCII（`n to add notes`）はそのまま（大小を変えない）
    let mut chars = trimmed.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return c.is_ascii_graphic().then(|| c.to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    let name = match lower.as_str() {
        "enter" | "return" => "Enter",
        "esc" | "escape" => "Escape",
        "tab" => "Tab",
        "shift+tab" | "shift-tab" | "s-tab" | "btab" => "BTab",
        "space" => "Space",
        other => {
            // ctrl+<英字>（`ctrl+e to explain`）は制御文字 1 バイトの `C-<英字>`
            let letter = other
                .strip_prefix("ctrl+")
                .or_else(|| other.strip_prefix("ctrl-"))
                .filter(|l| l.len() == 1 && l.as_bytes()[0].is_ascii_alphabetic())?;
            return Some(format!("C-{letter}"));
        }
    };
    Some(name.to_string())
}

/// 兄弟 2 行だけの並びを「選択肢」と言い切れる追加の根拠（#1223）。
///
/// claude 2.x の信頼ダイアログは**選択肢 2 つ・番号なし**で、確定キーの案内が
/// **空行で切れて**描かれるので兄弟が 2 行しか繋がらない:
/// ```text
///  > No, exit
///    Yes, I trust this folder
///
///  Enter to confirm · Esc to cancel
/// ```
/// 一方 codex の入力待ち画面は入力行の直下にステータス行が同じ桁で 1 行だけ並ぶ
/// （= これも兄弟 2 行）ので、閾値 3 を単純に緩めるとステータス行を選択肢と誤検知する:
/// ```text
/// › Reply with exactly: PROBE_OK (nothing else)
///   gpt-5.6-sol high · /private/tmp/example/workdir
/// ```
/// 区別は**並びの直後に確定キーの案内があるか**で付く。ダイアログの下には必ず在り
/// （claude `Enter to confirm · Esc to cancel` / codex `Press enter to continue` /
/// agy `↑/↓ Navigate · enter Confirm` の実採取 3 種）、ステータス行の下には無い。
///
/// 案内との間には空行が挟まるので跨いで探し、**案内でない非空行に当たったら偽**
/// （そこで並びが終わっている = 選択肢の下ではない）。存在判定に文言を持ち込むのは
/// **兄弟 2 行のときだけ**で、3 行以上の経路は従来どおり構造だけで決める
fn confirm_hint_below(lines: &[&str], last_row: usize, to: usize) -> bool {
    if legacy_two_row_dialog() {
        return false;
    }
    lines
        .get(last_row + 1..to)
        .unwrap_or_default()
        .iter()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| is_key_hint(l))
}

/// `TAKO_1223_LEGACY=1` で **#1223 前の挙動**（兄弟 2 行を一切認めない）へ戻す。
/// 同一バイナリで A/B を取る入口
fn legacy_two_row_dialog() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_1223_LEGACY").is_some())
}

/// 罫線だけでできた行か（`screen::is_frame_line` と同じ役割。ダイアログの箱の境界）。
/// claude は `────` / `╭─╮` のほか `▔▔▔`（`/model` / `/mcp`）も使う（実採取）
pub fn is_rule_line(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() {
        return false;
    }
    let mut horizontal = 0usize;
    for c in t.chars() {
        match c {
            '─' | '━' | '═' | '╌' | '╍' | '┄' | '┈' | '⎯' | '▔' | '▁' | '▀' | '▄' => {
                horizontal += 1
            }
            '╭' | '╮' | '╰' | '╯' | '┌' | '┐' | '└' | '┘' | '├' | '┤' | '│' | '┃' | ' ' =>
                {}
            _ => return false,
        }
    }
    horizontal >= 3
}

/// カーソル行（と同じ桁に揃った行の塊）が上下とも罫線で挟まれているか
/// （= claude / codex / agy の入力ボックス）。
///
/// 番号なし経路の誤検知を防ぐ拒否条件。**複数行入力の継続行は選択肢と同じ桁**に
/// 描かれるので、塊の内側を飛ばして外側の境界を見る必要がある（実測: 3 行入力）
fn framed_as_input_box(
    lines: &[&str],
    cursor_row: usize,
    indent: usize,
    from: usize,
    to: usize,
) -> bool {
    let outside = |i: usize| !lines[i].trim().is_empty() && !aligned_sibling(lines[i], indent);
    let above = (from..cursor_row).rev().find(|&i| outside(i));
    let below = (cursor_row + 1..to).find(|&i| outside(i));
    match (above, below) {
        (Some(a), Some(b)) => is_rule_line(lines[a]) && is_rule_line(lines[b]),
        _ => false,
    }
}

/// 選択肢の直前にあるダイアログ本文を集める（= `ChoiceDialog.title` の材料）。
///
/// 画面全体を採ると上端のバナー・cwd・ユーザー発話まで入るため、**罫線に当たったら
/// それまでのブロックを捨てる**（ダイアログの箱の内側だけを残す。#425 の実採取由来）。
/// 空行は境界にしない（claude の実ダイアログは本体に空行を挟む）。
///
/// #1293 で境界を 2 つ足した。罫線を 1 本も引かない画面（auto mode の環境学習の確認）
/// では会話ログがそのまま本文へ入り、master が「（会話本文）を選んだ」という嘘の
/// 監査行を書くところまで繋がっていた:
///
/// - **並びが字下げして描かれているなら、0 桁から始まる非空行は箱の中ではありえない**。
///   実採取の会話ログ（claude の応答・発話・生成中インジケータ）は必ず 0 桁で、
///   ダイアログの箱は 1 桁以上（実採取 1〜5 桁）へ字下げされる。箱ごと 0 桁で描く TUI
///   （agy の信頼ダイアログ）ではこの規則は自動的に無効 = 従来どおり罫線だけが境界
/// - **選択肢に採らなかった番号つき行**（[`numbered_block`] が切った側）も境界にする。
///   別の一覧がそこで終わっている証拠なので、それより上は本文ではない
///
/// #633 で**起点**を足した。上の 3 つはどれも「境界に当たったら捨てる」形なので、
/// 罫線を引かず・箱ごと 0 桁で描く許可ダイアログ（agy の `Requesting permission for:` /
/// claude の `Claude wants to run:`）では捨てる材料が 1 つも無く、直前の発話が
/// そのまま `command` の先頭に残っていた。そこで
/// [`BODY_START_MARKERS`] に一致する行が在れば**そこから**集める
/// （[`body_start_row`]）。起点は選択肢に最も近い一致で、無ければ従来どおり画面の上端。
/// **起点を下げるだけなので結果は必ず従来の本文の接尾辞**（行が増えることはない）
fn header_block(lines: &[&str], option_rows: &[usize]) -> Vec<String> {
    let first_option_row = option_rows.first().copied().unwrap_or(0);
    // 箱の左端（並びの最も浅い行）。0 = 箱ごと 0 桁で描く TUI なので会話ログと区別できない
    let box_indent = if legacy_numbered_block() {
        0
    } else {
        option_rows
            .iter()
            .filter_map(|&i| lines.get(i))
            .map(|l| l.chars().take_while(|c| *c == ' ').count())
            .min()
            .unwrap_or(0)
    };
    let mut block: Vec<String> = Vec::new();
    let start = body_start_row(lines, first_option_row);
    for line in lines.iter().take(first_option_row).skip(start) {
        let t = line.trim();
        // #3088: 並びの上端の「残り N 件」の行（`↑ 3 more above`）は本文ではない
        if t.is_empty() || is_key_hint(line) || more_row(line).is_some() {
            continue;
        }
        if !legacy_numbered_block()
            && ((box_indent > 0 && line.chars().take_while(|c| *c == ' ').count() == 0)
                || numbered_value(line).is_some())
        {
            block.clear(); // 会話ログの境界（#1293）
            continue;
        }
        let desc = t
            .trim_start_matches("? ")
            .trim_start_matches("❯ ")
            .trim_start_matches("> ");
        if is_rule_line(desc) {
            block.clear();
        } else if !desc.contains("ctrl+g") {
            block.push(desc.to_string());
        }
    }
    block
}

/// ダイアログ本体の開始マーカー（#633）。**実採取の画面にだけ**由来する。
///
/// - `Claude wants to run:` — claude の Bash 承認（罫線なし・箱は 2 桁 / 選択肢は 0 桁）
/// - `Claude requested permissions to` — claude のファイル承認（先頭に `? ` が付く）
/// - `Requesting permission for:` — agy の許可（箱ごと 0 桁）
/// - `Bash command` — claude 2.x の罫線ボックスの見出し
///
/// 罫線で囲まれた形（claude 2.x）は罫線が起点になるのでマーカーは要らないが、
/// #633 の実測値（`⏺ … Bash command rm -rf build/ Do you want to proceed?`）は
/// **罫線がその画面に無かった**ことを示すので見出しも入れてある。
/// **採取していない見出し（`Edit file` 等）を当て推量で足さない**
/// — 一致しなければ従来のブロック抽出へ落ちるだけで、増やす利得より
/// 「会話文が偶然一致して起点が上へずれる」害のほうが大きい
pub const BODY_START_MARKERS: &[&str] = &[
    "Claude wants to run:",
    "Claude requested permissions to",
    "Requesting permission for:",
    "Bash command",
];

/// 本文を集め始める行（#633）。[`BODY_START_MARKERS`] の**最後の一致**
/// （= 選択肢に最も近い = 会話文の言及より下）。無ければ 0 = 従来どおり画面の上端
fn body_start_row(lines: &[&str], first_option_row: usize) -> usize {
    if legacy_body_anchor() {
        return 0;
    }
    lines
        .iter()
        .take(first_option_row)
        .rposition(|l| is_body_start_marker(l))
        .unwrap_or(0)
}

/// ダイアログ本体の開始行か（#633）。行頭の飾り（`? ` / `❯ ` / `> `）は
/// [`header_block`] と同じ規則で剥がしてから見る
fn is_body_start_marker(line: &str) -> bool {
    let t = line
        .trim()
        .trim_start_matches("? ")
        .trim_start_matches("❯ ")
        .trim_start_matches("> ");
    BODY_START_MARKERS.iter().any(|m| t.starts_with(m))
}

/// `TAKO_633_LEGACY=1` で #633 前（本文は常に画面の上端から集める）へ戻す（A/B 用）
fn legacy_body_anchor() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_633_LEGACY").is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<&str> {
        text.lines().collect()
    }

    // --- 実採取画面（claude v2.1.220 / 2026-08-04。個人情報はサニタイズ済み） ---

    /// Bash ツールの承認ダイアログ（`perl` は許可リスト外）
    const PERMISSION: &str = r#"❯ Bash ツールで「perl -e "print 42"」をそのまま実行して。他のツールは使わないで

  Running 1 shell command…
  ⎿  $ perl -e "print 42"

────────────────────────────────────────────────────────────────────────
 Bash command

   perl -e "print 42"
   perl で 42 を出力

 This command requires approval

 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and don’t ask again for: perl *
   3. No

 Esc to cancel · Tab to amend · ctrl+e to explain"#;

    /// `/model` のモデル選択（`▔▔▔` 罫線 + 深いインデント + `✔` つき既定）
    const MODEL_SELECT: &str = r#"✻ Churned for 9s

❯ Bash ツールで du -sh /tmp/work を実行して

▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Select model
   Switch between Claude models. Your pick becomes the default for new sessions.

     1. Default (recommended)  Opus 5 with 1M context
     2. Opus (1M context)      Opus 5 with 1M context
   ❯ 3. Fable ✔                Fable 5 · Most capable for your hardest tasks
     4. Sonnet                 Sonnet 5 · Efficient for routine tasks
     5. Haiku                  Haiku 4.5 · Fastest for quick answers
     6. Opus 4.6 (1M)          Opus 4.6 with 1M context

   ● High effort (default) ←/→ to adjust

   Enter to set as default · s to use this session only · Esc to cancel"#;

    /// plan モードの実行確認（`Would you like to proceed?` = permission と別文言）
    const PLAN_CONFIRM: &str = r#"  ────────────────────────────────────────────────────────────────────
   Claude has written up a plan and is ready to execute. Would you like to proceed?

   ❯ 1. Yes, and use auto mode
     2. Yes, manually approve edits
     3. Tell Claude what to change
        shift+tab to approve with this feedback

   ctrl+g to edit in VS Code · ~/.claude/plans/example.md"#;

    /// `/mcp` のサーバー一覧（**番号なし** + セクション見出し混在 + 12 項目）
    const MCP_LIST: &str = r#"▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Manage MCP servers
   12 servers

     User MCPs (<home>/.claude.json)
   ❯ context7 · ✔ connected · 2 tools
     coplay-mcp · ✔ connected · 98 tools
     filesystem · ✔ connected · 14 tools
     github · ✔ connected · 26 tools

     claude.ai
     claude.ai Canva · ✔ connected · 32 tools

   https://code.claude.com/docs/en/mcp for help
   ↑/↓ to navigate · Enter to confirm · Esc to cancel"#;

    /// AskUserQuestion の質問（全角ラベル + 説明の継続行 + 罫線をまたぐ選択肢）
    const ASK_USER_QUESTION: &str = r#"✻ Churned for 53s

❯ AskUserQuestion ツールで質問して
  ⎿  Invalid tool parameters
────────────────────────────────────────────────────────────────────────
 ☐ 進め方

この作業をどう進めますか?

❯ 1. そのまま変更する（推奨）
     println!("hi") を println!("hello") に 1 行編集し、コンパイル確認まで行う
  2. 変更してコミットまで
     編集後に /commit スキルでコミットを作成する
  3. 今回は見送る
     変更せず現状のままにする
  4. Type something.
────────────────────────────────────────────────────────────────────────
  5. Chat about this

Enter to select · ↑/↓ to navigate · Esc to cancel"#;

    /// 通常の入力欄（空 + dim プレースホルダ）
    const INPUT_READY: &str = r#"⏺ 直しました

────────────────────────────────────────────────────────────────────────
❯ Try "refactor <filepath>"
────────────────────────────────────────────────────────────────────────
  ctx   5% ░░░░░░░░░░"#;

    /// 複数行入力（継続行のインデントが選択肢と同じ 2 桁 = 番号なし経路の誤検知源）
    const INPUT_MULTILINE: &str = r#"────────────────────────────────────────────────────────────────────────
❯ 1 行目のテキスト
  2 行目のテキスト
  3 行目のテキスト
────────────────────────────────────────────────────────────────────────
  ctx  12% █░░░░░░░░░"#;

    /// codex の起動画面（入力行の直下にモデル / cwd のステータス行が同じ桁で並ぶ。
    /// 「兄弟 1 つ」を選択肢とみなすとこれが誤検知される = 閾値 3 行の根拠）
    const CODEX_READY: &str = r#"╭─────────────────────────────────────────────────╮
│ >_ OpenAI Codex (v0.144.1)                      │
│                                                 │
│ model:     gpt-5.6-sol high   /model to change  │
╰─────────────────────────────────────────────────╯

  Tip: When the composer is empty, press Esc to step back and edit your last message; Enter
  confirms.


› Summarize recent commits

  gpt-5.6-sol high · /private/tmp/example/workdir"#;

    /// claude 2.x の信頼ダイアログ（**番号なし・選択肢 2 つ**の実採取。#1223）。
    /// 確定キーの案内が**空行で切れる**ので兄弟が 2 行しか繋がらない = 閾値 3 で落ちていた形
    const CLAUDE_TRUST_NO_NUMBER: &str = r#" Quick safety check: Is this a project you created or one you trust? (Like your own code, a well-known open source
 project, or work from your team). If not, take a moment to review what's in this folder first.

 Claude Code'll be able to read, edit, and execute files here.

 Security guide

 > No, exit
   Yes, I trust this folder

 Enter to confirm · Esc to cancel"#;

    /// agy の信頼ダイアログ（**番号なし**の実採取。番号なし経路が拾うべき下限）
    const AGY_TRUST: &str = r#"Accessing workspace:
/private/tmp/example/workdir
Do you trust the contents of this project?
Antigravity CLI requires permission to read, edit, and execute files here.
> Yes, I trust this folder
  No, exit
  ↑/↓ Navigate · enter Confirm
                                                    Claude Opus 4.6 (Thinking)"#;

    /// agy の空入力欄（罫線で挟まれた `>` 単独行）
    const AGY_READY: &str = r#"  Antigravity CLI 1.1.0
  Claude Opus 4.6 (Thinking)
  /private/tmp/example/workdir
────────────────────────────────────────────────────
>
────────────────────────────────────────────────────
? for shortcuts                                     Claude Opus 4.6 (Thinking)"#;

    /// 応答本文の箇条書き（入力欄は空 = ダイアログではない。#577）
    const QUESTION_IN_BODY: &str = r#"⏺ 移行スクリプトの準備ができました。

  Do you want to proceed?
  1. Yes, run the migration now
  2. No, stop here

────────────────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────────────────
  claude-opus-5 · ctx 23%"#;

    // --- #1263: auto mode の環境学習の確認（**番号つき 3 択の下に空の入力欄がある**形） ---
    //
    // ダイアログの 6 行は 2026-09-09 11:50 の worker ペインの実採取（Issue #1263 本文）。
    // 下の入力欄はその画面に在ったもので、枠の形は同じファイルの実採取 `INPUT_READY` に
    // 合わせてある（枠の有無で結果が変わらないことは `TEACH_AUTO_MODE_BARE` で固定する）
    const TEACH_AUTO_MODE: &str = r#"  Teach auto mode about your environment?

  Auto mode works better when it knows your environment. Takes about a minute.

  ❯ 1. Yes
    2. Not now
    3. Don't show again

  Enter to confirm · Esc to cancel
────────────────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────────────────
  claude-opus-5 · ctx 12%"#;

    /// 同じダイアログで**入力欄に枠が無い**形（枠の描き方に判定を依存させないための対）
    const TEACH_AUTO_MODE_BARE: &str = r#"  Teach auto mode about your environment?

  Auto mode works better when it knows your environment. Takes about a minute.

  ❯ 1. Yes
    2. Not now
    3. Don't show again

  Enter to confirm · Esc to cancel

❯"#;

    /// 会話ログに残った**番号つきの user 発話** + 空の入力欄（#1263 の拒否条件）。
    /// 番号つきの並びとカーソルは揃っているが、並びと入力欄のあいだに claude の応答本文が
    /// 挟まる（確定キーの案内も無い）
    const NUMBERED_USER_MESSAGE: &str = r#"❯ 1. まず A をやって
  2. 次に B をやって

⏺ 了解しました。順に進めます。

────────────────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────────────────
  claude-opus-5 · ctx 8%"#;

    /// **複数行の user 発話**（継続行が選択肢と同じ桁）+ 空の入力欄。
    /// 経路 4 を番号なしへ広げると誤検知する形なので、案内行まで足した最悪ケースで固定する
    /// （案内行は合成。実画面の発話の下に案内は出ない）
    const MULTILINE_USER_MESSAGE: &str = r#"❯ 1 行目のお願い
  2 行目のお願い
  3 行目のお願い

  Enter to confirm · Esc to cancel

────────────────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────────────────"#;

    // --- #1143: 狭いペインの `/model` セレクタ（実採取 2026-09-06。claude 2.1.258 を
    // 隔離した tmux セッションで幅・高さだけ変えて採った 3 枚。cwd 行はサニタイズ済み） ---
    //
    // 25 桁 × 40 行: ダイアログがペインより高いので claude は箱を上端から描いて
    // 下を切り捨てる。**選択カーソル `❯` も操作キーの案内も画面に無い**（Issue #1143 の再現形）。
    // ラベルは claude 自身が `…` で切り詰め、説明列はセル単位で割れる（`1M co` / `ntext`）
    const MODEL_25_NO_CURSOR: &str = r#"           k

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

    // 25 桁 × 70 行: **同じ幅・同じダイアログ**で高さだけ足したもの。
    // カーソル（`❯ 4.`）が画面に入るので経路 1 で読める = 幅由来の切り詰めだけを切り分けられる
    const MODEL_25_CURSOR: &str = r#"           k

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
                 tasks
     3. Fable    Fable
                 5.1
                 ·
                 Most
                 capab
                 le
                 for
                 your
                 harde
                 st
                 and
                 longe
                 st-ru
                 nning

                 tasks
   ❯ 4. Sonn… ✔  Sonne
                 t 5 ·
                 Effi
                 cient
                 for
                 routi
                 ne
                 tasks
     5. Haiku    Haiku
                 4.5
                 · Fas
                 test
                 for
                 quick ↓"#;

    // 80 桁 × 40 行: ラベルは切り詰められないが、説明列は 2 行へ折り返す。
    // 「説明列をラベルへ混ぜない」ことを 25 桁と同じ規則で確かめるための対
    const MODEL_80_WRAPPED: &str = r#"
 ▐▛███▛█   Claude Code v2.1.258
▝▜██████▀  Sonnet 5 with xhigh effort · Claude Max
  ▝▝ ▝▝    /…/example/workdir


❯ /model
  ⎿  Kept model as Sonnet 5

❯ /model
  ⎿  Kept model as Sonnet 5











▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Select model
   Switch between Claude models. Your pick becomes the default for new
   sessions. For other/previous model names, specify with --model.

     1. Default (recommended)  Opus 5 with 1M context · Best for everyday,
                               complex tasks
     2. Opus (1M context)      Opus 5 with 1M context · Best for everyday,
                               complex tasks
     3. Fable                  Fable 5.1 · Most capable for your hardest and
                               longest-running tasks
   ❯ 4. Sonnet ✔               Sonnet 5 · Efficient for routine tasks
     5. Haiku                  Haiku 4.5 · Fastest for quick answers
     6. Opus 4.6 (1M)          Opus 4.6 with 1M context

   ◉ xHigh effort ←/→ to adjust

   Enter to set as default · s to use this session only · Esc to cancel"#;

    #[test]
    fn 実採取のpermissionダイアログを番号つきで検知する() {
        let list = detect_choice_list(&rows(PERMISSION)).expect("検知される");
        assert!(list.numbered);
        assert_eq!(list.options.len(), 3);
        assert_eq!(list.options[0].label, "Yes");
        assert_eq!(list.options[0].number, Some(1));
        assert_eq!(list.options[2].label, "No");
        assert_eq!(list.highlighted, Some(0));
        // 罫線より上のユーザー発話・ツールログは本文に混ぜない
        let header = list.header.join(" ");
        assert!(header.contains("perl -e \"print 42\""), "{header}");
        assert!(!header.contains("Bash ツールで"), "{header}");
    }

    #[test]
    fn 実採取のモデル選択を検知する() {
        let list = detect_choice_list(&rows(MODEL_SELECT)).expect("検知される");
        assert!(list.numbered);
        assert_eq!(list.options.len(), 6);
        assert_eq!(list.highlighted, Some(2), "❯ が 3. を指している");
        assert!(list.options[2].label.starts_with("Fable ✔"));
        assert!(list.header.join(" ").contains("Select model"));
    }

    #[test]
    fn 実採取のplan確認を検知する() {
        let list = detect_choice_list(&rows(PLAN_CONFIRM)).expect("検知される");
        assert_eq!(list.options.len(), 3);
        assert_eq!(list.highlighted, Some(0));
        // 選択肢の説明の継続行（shift+tab …）は選択肢に混ぜない
        assert!(list.options.iter().all(|o| !o.label.contains("shift+tab")));
    }

    #[test]
    fn 実採取のmcp一覧を番号なしで検知する() {
        let list = detect_choice_list(&rows(MCP_LIST)).expect("検知される");
        assert!(!list.numbered, "番号キーでは選べない");
        // ハイライトは context7。セクション見出しは構造上区別できないので混ざるが、
        // ハイライト位置とラベルが取れることが respond の前提
        assert_eq!(
            list.highlighted_label(),
            Some("context7 · ✔ connected · 2 tools")
        );
        assert!(list.options.len() >= 4, "{:?}", list.options);
        // キー案内行は選択肢に含めない
        assert!(list
            .options
            .iter()
            .all(|o| !o.label.contains("to navigate")));
    }

    #[test]
    fn 実採取のaskuserquestionを検知する() {
        let list = detect_choice_list(&rows(ASK_USER_QUESTION)).expect("検知される");
        assert!(list.numbered);
        // 罫線をまたぐ「5. Chat about this」まで拾う
        assert_eq!(list.options.len(), 5);
        assert_eq!(list.options[0].label, "そのまま変更する（推奨）");
        assert_eq!(list.options[4].label, "Chat about this");
        assert_eq!(list.highlighted, Some(0));
    }

    #[test]
    fn 通常の入力欄はダイアログと判定しない() {
        for (name, s) in [
            ("空 + プレースホルダ", INPUT_READY),
            ("複数行入力", INPUT_MULTILINE),
            ("本文の箇条書き", QUESTION_IN_BODY),
            ("codex 起動画面", CODEX_READY),
            ("agy 空入力欄", AGY_READY),
            // #1263: 入力欄の上を見る経路を足しても会話ログは拾わないこと
            ("番号つきの user 発話", NUMBERED_USER_MESSAGE),
            ("複数行の user 発話", MULTILINE_USER_MESSAGE),
        ] {
            assert!(
                detect_choice_list(&rows(s)).is_none(),
                "{name} は入力欄（ダイアログではない）"
            );
        }
    }

    #[test]
    fn 番号なしのagy信頼ダイアログを検知する() {
        let list = detect_choice_list(&rows(AGY_TRUST)).expect("検知される");
        assert!(!list.numbered);
        // キー案内行を落として選択肢 2 つ
        assert_eq!(list.options.len(), 2, "{:?}", list.options);
        assert_eq!(list.options[0].label, "Yes, I trust this folder");
        assert_eq!(list.options[1].label, "No, exit");
        assert_eq!(list.highlighted, Some(0));
    }

    #[test]
    fn 番号なし二択のclaude信頼ダイアログを検知する() {
        let list = detect_choice_list(&rows(CLAUDE_TRUST_NO_NUMBER)).expect("検知される");
        assert!(!list.numbered, "番号なし経路で拾う");
        assert_eq!(list.options.len(), 2, "{:?}", list.options);
        assert_eq!(list.options[0].label, "No, exit");
        assert_eq!(list.options[1].label, "Yes, I trust this folder");
        assert_eq!(list.highlighted, Some(0), "既定は No, exit");
        assert!(
            list.header.iter().any(|h| h.contains("Quick safety check")),
            "本文が header に入る: {:?}",
            list.header
        );
    }

    #[test]
    fn 番号なし二択はカーソルが二つ目でも位置が取れる() {
        let screen =
            "   No, exit\n > Yes, I trust this folder\n\n Enter to confirm · Esc to cancel";
        let list = detect_choice_list(&rows(screen)).expect("検知される");
        assert_eq!(list.options.len(), 2, "{:?}", list.options);
        assert_eq!(list.highlighted, Some(1));
        assert_eq!(list.highlighted_label(), Some("Yes, I trust this folder"));
    }

    #[test]
    fn 兄弟二行でも確定キーの案内が無ければ選択肢とみなさない() {
        // codex の入力待ち画面（入力行の直下にステータス行が同じ桁で 1 行だけ並ぶ）
        let codex_pending = "• DONE_PROBE\n────────────────────────────────────────────────────\n› Reply with exactly: PROBE_OK (nothing else)\n  gpt-5.6-sol high · /private/tmp/example/workdir";
        assert!(
            detect_choice_list(&rows(codex_pending)).is_none(),
            "ステータス行を選択肢と誤検知してはいけない"
        );
        // 案内でない非空行が並びの直後に来る形も選択肢ではない
        let with_status = " > No, exit\n   Yes, I trust this folder\n\n gpt-5.6-sol high · /private/tmp/example/workdir";
        assert!(
            detect_choice_list(&rows(with_status)).is_none(),
            "直後の非空行が案内でなければ根拠にならない"
        );
    }

    #[test]
    fn 番号なし二択の規則は三択以上と狭幅の並びを壊さない() {
        // 案内が空行の先にある 3 択（従来どおり構造だけで通る経路）
        let three = " Pick one?\n\n > A\n   B\n   C\n\n Enter to confirm · Esc to cancel";
        let list = detect_choice_list(&rows(three)).expect("検知される");
        assert_eq!(list.options.len(), 3, "{:?}", list.options);
        assert_eq!(list.highlighted, Some(0));

        // 狭幅で選択肢が折り返した信頼ダイアログ（合成 30 桁）。番号なしの並びは
        // 兄弟と続きが同じ桁に来るので**ラベルは行ごとに割れる**（`/mcp` の一覧を
        // 1 個へ畳まないための既存の安全側。#1131 のコメント参照）。それでも
        // ハイライト位置と「trust を含む選択肢が 1 つ」は保たれるので、
        // `respond` のラベル一致検証は成立する
        let narrow = " Quick safety check: Is this\n a project you created or\n one you trust?\n\n > No, exit\n   Yes, I trust this\n   folder\n\n Enter to confirm · Esc to\n cancel";
        let list = detect_choice_list(&rows(narrow)).expect("狭幅でも検知される");
        assert_eq!(list.highlighted, Some(0));
        assert_eq!(list.highlighted_label(), Some("No, exit"));
        assert_eq!(
            list.options
                .iter()
                .filter(|o| o.label.contains("trust"))
                .count(),
            1,
            "trust を含む選択肢は 1 つ = ラベル指定が曖昧にならない: {:?}",
            list.options
        );
    }

    #[test]
    fn takoが自分で描く合成入力欄をダイアログと誤判定しない() {
        // セルフテスト / visual-test は入力ボックスを自分で描いて入力欄の検査に使う。
        // これをダイアログと誤判定すると、ダイアログ中の送信ガード（#748）や再起動の
        // 関門（#1067）で **tako の検査自体が止まる**ので、描いている形をそのまま固定する。
        // 形は描く側（tako-app）と同じ `synthetic_input` の組み立てから作る（#1913。
        // 手で写すと描く側の罫線の桁数・NBSP・フッターの変更に追従しない）。
        // 本文は描く側が描き分ける状態を並べる。実 claude の入力欄は実採取の fixture で
        // 別に固定してある（`通常の入力欄はダイアログと判定しない` /
        // claude_tui の `issue748_通常画面ではダイアログを検知しない`）
        use crate::synthetic_input as synth;
        let mut cases: Vec<(String, Vec<String>)> = Vec::new();
        // #719（visual-test のチャット G3）: `clear` 直後の空行 + 2 行入力
        cases.push(("#719 の 2 行入力".into(), synth::chat_g3_lines()));
        // #718（visual-test の高さ検査）: 1 → 2 → 4 行。4 行は兄弟 3 つ = 閾値超えで、
        // 上下の罫線で入力ボックスと判定して棄却される経路を通る
        for rows in synth::AUTOGROW_ROWS {
            cases.push((
                format!("#718 の {rows} 行入力"),
                synth::autogrow_lines(rows),
            ));
        }
        // #737（セルフテストの GUI 入力欄）: `❯` と NBSP + 本文の 1 行。
        // 本文は描き分ける 4 状態（案内文 / 空 / 入力中 / busy 中の追加指示）
        for body in [
            "Try \"how does <filepath> work?\"",
            "",
            "G4 mo",
            "busy中の追加指示",
        ] {
            cases.push((
                format!("#737 の 1 行入力（{body:?}）"),
                synth::gui_input_lines(body),
            ));
        }
        // #1067（セルフテストのセッション再起動）: 直前の応答 + 1 行入力 + フッター 2 行。
        // 本文とフッターは描き分ける 5 状態（待機 / 生成中 / キュー滞留 / 下書き /
        // 空の待機）。キュー滞留の本文は描く側では tako-control の
        // `claude_tui::QUEUED_MESSAGES_HINT`（依存の向き上ここからは引けない）
        let idle_footer = "⏵⏵ auto mode on (shift+tab to cycle) · ← for agents";
        for (body, footer) in [
            ("TAKO1067IDLE", idle_footer.to_string()),
            ("TAKO1067BUSY", "esc to interrupt".to_string()),
            (
                "Press up to edit queued messages",
                "⏵⏵ auto mode on".to_string(),
            ),
            ("TAKO1067DRAFT", "⏵⏵ auto mode on".to_string()),
            ("", format!("{idle_footer} TAKO1067IDLE2")),
        ] {
            cases.push((
                format!("#1067 の 1 行入力（{body:?}）"),
                synth::restart_tui_lines(body, &footer),
            ));
        }
        // 1 件目で止めずに、ダイアログと誤判定した形をすべて名指しする
        let misjudged: Vec<&str> = cases
            .iter()
            .filter(|(_, lines)| {
                let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
                detect_choice_list(&refs).is_some()
            })
            .map(|(name, _)| name.as_str())
            .collect();
        assert!(
            misjudged.is_empty(),
            "入力欄（ダイアログではない）をダイアログと誤判定した: {misjudged:?}"
        );
    }

    #[test]
    fn 番号は多桁も解釈する() {
        assert_eq!(numbered_choice("1. Yes"), Some((1, "Yes")));
        assert_eq!(numbered_choice("12. 十二番目"), Some((12, "十二番目")));
        assert_eq!(numbered_choice("1.Yes"), None, "ドット直後の空白が必要");
        assert_eq!(numbered_choice("Yes"), None);
        assert_eq!(numbered_choice("1"), None);
    }

    #[test]
    fn 選択肢が十個を超えても全件と位置が取れる() {
        // 実 claude は 9 個までしか番号を振らない画面が多いので合成（多桁の回帰固定）
        let mut screen = vec![" どれにしますか?".to_string()];
        for n in 1..=12 {
            screen.push(if n == 11 {
                format!(" ❯ {n}. 選択肢 {n}")
            } else {
                format!("   {n}. 選択肢 {n}")
            });
        }
        screen.push(" Press enter to confirm".to_string());
        let refs: Vec<&str> = screen.iter().map(String::as_str).collect();
        let list = detect_choice_list(&refs).expect("検知される");
        assert_eq!(list.options.len(), 12);
        assert_eq!(list.options[11].number, Some(12));
        assert_eq!(list.highlighted, Some(10));
        assert_eq!(list.highlighted_label(), Some("選択肢 11"));
    }

    #[test]
    fn 全角混じりの選択肢もラベルが崩れない() {
        let refs = [
            " 全角の質問です？",
            " ❯ 1. 変更する（推奨）",
            "   2. 変更しない",
        ];
        let list = detect_choice_list(&refs).expect("検知される");
        assert_eq!(list.options[0].label, "変更する（推奨）");
        assert_eq!(list.options[1].label, "変更しない");
    }

    #[test]
    fn 番号なし経路は罫線に挟まれた入力欄を棄却する() {
        // INPUT_MULTILINE は「兄弟行が 2 つ」あるので、罫線の拒否条件が無いと誤検知する
        let lines = rows(INPUT_MULTILINE);
        let bottom = lines.iter().rposition(|l| !l.trim().is_empty()).unwrap() + 1;
        let cursor = (0..bottom)
            .rev()
            .find(|&i| cursor_content(lines[i]).is_some())
            .unwrap();
        let indent = content_column(lines[cursor]).unwrap();
        assert!(framed_as_input_box(&lines, cursor, indent, 0, bottom));
        assert!(detect_choice_list(&lines).is_none());
    }

    #[test]
    fn 罫線判定は実採取の罫線文字を網羅する() {
        assert!(is_rule_line("────────"));
        assert!(is_rule_line("▔▔▔▔▔▔▔▔"), "/model / /mcp の上罫線");
        assert!(is_rule_line("╭──────╮"));
        assert!(is_rule_line("╌╌╌╌╌╌╌╌"));
        assert!(!is_rule_line(""));
        assert!(!is_rule_line("Select model"));
        assert!(!is_rule_line("❯ 1. Yes"));
    }

    // --- #1131: ペイン幅で折り返された選択肢 ---

    /// 実採取（2026-09-04。claude 2.1.258 の**同じ確認ダイアログ**を 80 桁と 25 桁で
    /// 採った対。`tmux resize-window` で幅だけ変えているので中身は完全に同じ）。
    ///
    /// 25 桁ではラベルが折り返され、続きが**ラベルの列**（`❯ 1. ` の後ろ = 8 桁）へ
    /// 字下げされる。#1131 前の構造検知は 1 行 = 1 選択肢を前提にしていたので、
    /// 選択肢は見つかるのにラベルが `Yes, switch to` に切り詰められていた
    const CONFIRM_80: &str = r#"▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Switch model?
   Your next response will be slower and use more tokens

   This conversation is cached for the current model. Switching to Haiku 4.5
   means the full history gets re-read on your next message.

   ❯ 1. Yes, switch to Haiku 4.5
     2. No, go back"#;

    const CONFIRM_25: &str = r#"▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Switch model?
   Your next response
   will be slower and
   use more tokens

   This conversation
   is cached for the
   current model.
   Switching to Haiku
   4.5 means the full
   history gets
   re-read on your
   next message.

   ❯ 1. Yes, switch to
        Haiku 4.5
     2. No, go back"#;

    #[test]
    fn issue1131_実採取の確認ダイアログは幅が違っても同じ選択肢になる() {
        let wide = detect_choice_list(&rows(CONFIRM_80)).expect("80 桁で検知される");
        let narrow = detect_choice_list(&rows(CONFIRM_25)).expect("25 桁で検知されない");
        assert!(wide.numbered && narrow.numbered);
        assert_eq!(
            narrow.options.len(),
            wide.options.len(),
            "選択肢の数が幅で変わる: {:?}",
            narrow.options
        );
        for (n, w) in narrow.options.iter().zip(&wide.options) {
            assert_eq!(n.number, w.number, "番号が違う");
            assert_eq!(
                n.label, w.label,
                "ラベルが幅で変わる（折り返しが結合できていない）"
            );
            assert_eq!(n.highlighted, w.highlighted, "ハイライトが違う");
        }
        assert_eq!(narrow.highlighted, wide.highlighted);
        // 本文（title に使う）も同じ 1 本になる
        assert_eq!(
            narrow.header.join(" "),
            wide.header.join(" "),
            "本文が幅で変わる"
        );
    }

    /// claude TUI の折り返しを再現する（#1131）。
    /// 続きは**中身の列**へ字下げされ、右端に 3 桁の余白が残る
    /// （実採取の [`CONFIRM_25`] が本文の列 3 と選択肢の列 8 の両方でこの形に一致する）
    fn wrap_dialog_line(prefix: &str, text: &str, cols: usize) -> Vec<String> {
        let col = prefix.chars().count();
        let avail = cols.saturating_sub(col + 3).max(1);
        let cont = " ".repeat(col);
        let mut out: Vec<String> = Vec::new();
        let mut cur = String::new();
        for w in text.split(' ') {
            let next = if cur.is_empty() {
                w.to_string()
            } else {
                format!("{cur} {w}")
            };
            if next.chars().count() > avail && !cur.is_empty() {
                out.push(format!(
                    "{}{cur}",
                    if out.is_empty() { prefix } else { &cont }
                ));
                cur = w.to_string();
            } else {
                cur = next;
            }
        }
        out.push(format!(
            "{}{cur}",
            if out.is_empty() { prefix } else { &cont }
        ));
        out
    }

    #[test]
    fn issue1131_折り返しの生成器が実採取と一致する() {
        // 生成器を実採取へ固定する。ここがずれたら他の fixture も信用できない
        assert_eq!(
            wrap_dialog_line("   ❯ 1. ", "Yes, switch to Haiku 4.5", 25),
            vec![
                "   ❯ 1. Yes, switch to".to_string(),
                "        Haiku 4.5".into()
            ],
            "選択肢の列（8 桁）"
        );
        assert_eq!(
            wrap_dialog_line(
                "   ",
                "Your next response will be slower and use more tokens",
                25
            ),
            vec![
                "   Your next response".to_string(),
                "   will be slower and".into(),
                "   use more tokens".into(),
            ],
            "本文の列（3 桁）"
        );
    }

    #[test]
    fn issue1131_permissionダイアログを25桁でも同じ選択肢で読む() {
        // #748 の実採取（80 桁）の選択肢だけを 25 桁へ折り返す。
        // ラベルが 2 行に割れても番号・ラベル・ハイライトが変わらないこと
        let mut lines: Vec<String> = vec![
            "▔".repeat(25),
            "   Bash command".into(),
            "".into(),
            "   perl -e \"print 42\"".into(),
            "".into(),
            "   Do you want to".into(),
            "   proceed?".into(),
            "".into(),
        ];
        for (i, (prefix, label)) in [
            ("   ❯ 1. ", "Yes"),
            ("     2. ", "Yes, and don't ask again"),
            ("     3. ", "No, and tell Claude what to do differently"),
        ]
        .into_iter()
        .enumerate()
        {
            let _ = i;
            lines.extend(wrap_dialog_line(prefix, label, 25));
        }
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let list = detect_choice_list(&refs).expect("25 桁の permission が検知されない");
        assert!(list.numbered);
        assert_eq!(list.options.len(), 3, "{:?}", list.options);
        assert_eq!(list.options[0].label, "Yes");
        assert_eq!(list.options[1].label, "Yes, and don't ask again");
        assert_eq!(
            list.options[2].label, "No, and tell Claude what to do differently",
            "折り返したラベルが 1 本へ戻っていない"
        );
        assert_eq!(list.highlighted, Some(0));
        assert!(list.header.join(" ").contains("Do you want to proceed?"));
    }

    #[test]
    fn issue1131_上限ダイアログを25桁でも同じ選択肢で読む() {
        // #748 / #813 の実文言。ここが読めないと「解除まで待つ」の自動確定が効かない
        let mut lines: Vec<String> = vec!["▔".repeat(25)];
        lines.extend(wrap_dialog_line("   ", "What do you want to do?", 25));
        lines.push("".into());
        for (prefix, label) in [
            ("   ❯ 1. ", "Stop and wait for limit to reset"),
            (
                "     2. ",
                "Upgrade to Max 20x for higher session limits every month",
            ),
            ("     3. ", "Continue with usage credits"),
        ] {
            lines.extend(wrap_dialog_line(prefix, label, 25));
        }
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let list = detect_choice_list(&refs).expect("25 桁の上限ダイアログが検知されない");
        assert_eq!(list.options.len(), 3, "{:?}", list.options);
        assert_eq!(list.options[0].label, "Stop and wait for limit to reset");
        assert_eq!(
            list.options[1].label,
            "Upgrade to Max 20x for higher session limits every month"
        );
        assert!(list.header.join(" ").contains("What do you want to do?"));
    }

    #[test]
    fn issue1131_番号なしの並びは畳まない() {
        // 兄弟の選択肢は**同じ桁**に並ぶので、続きと取り違えて 1 個へ畳んではいけない
        let lines = rows(
            "▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔\n   Select a server\n\n   ❯ tako\n     linear\n     playwright",
        );
        let list = detect_choice_list(&lines).expect("検知される");
        assert!(!list.numbered);
        assert_eq!(list.options.len(), 3, "{:?}", list.options);
        assert_eq!(list.options[0].label, "tako");
        assert_eq!(list.options[2].label, "playwright");
    }

    #[test]
    fn issue1131_行末が空白で埋まった全角のダイアログでも落ちない() {
        // 実画面の行はペイン幅ぶん空白で埋まりうる。`cursor_content` は末尾も trim するので
        // `line.len() - inner.len()` で開始位置を求めると全角文字の途中を指して panic し、
        // 余白を落とさずに継ぐとラベルの途中へ空白の塊が残る（どちらも実装中に踏んだ。
        // `origin/main` は同じ入力で落ちない = #1131 が持ち込みかけた回帰）
        let pad = |s: &str| {
            let mut t = s.to_string();
            while t.chars().count() < 25 {
                t.push(' ');
            }
            t
        };
        let owned = [
            "▔".repeat(25),
            pad("   このダイアログは？"),
            String::new(),
            pad("   ❯ 1. はい、ぜんぶ進めますよ"),
            pad("        つづき"),
            pad("     2. いいえ"),
        ];
        let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
        let list = detect_choice_list(&lines).expect("末尾空白つきでも検知される");
        assert!(list.numbered);
        assert_eq!(list.options.len(), 2, "{:?}", list.options);
        // #2324: 1 行目は右端まで埋まり（表示幅 30 = 画面で最も広い行）、全角どうしで繋がる。
        // この字面は「語の途中で割った（空白なし）」とも「空白で折り返した」とも取れる
        // （実採取 claude 2.1.301 の 28 桁で両方が同じ形に出る = `issue2324_narrow_cjk_label`）。
        // 旧期待の `はい、ぜんぶ進めますよ つづき` は空白ありと推測していたので、確実な先頭だけ +
        // 申告へ直した（respond のラベル指定は拒否・番号は効く）
        assert_eq!(
            (
                list.options[0].label.as_str(),
                list.options[0].label_truncated
            ),
            ("はい、ぜんぶ進めますよ", true)
        );
        assert_eq!(list.options[1].label, "いいえ");
        for o in &list.options {
            assert!(
                !o.label.contains("  "),
                "ラベルに余白の塊が残っている: {:?}",
                o.label
            );
        }
        // 繋ぎ目が決まる形（繋ぎ目をまたぐ語 `進めますよ` + `つづき` が行幅に収まる = 1 語なら
        // 次の行へ丸ごと送られていた = 空白で折り返した）は、行末の余白を落としてから繋ぎ、
        // 余白の塊を残さない（この test の本来の観点を保つ）
        let owned = [
            "▔".repeat(25),
            pad("   このダイアログは？"),
            String::new(),
            pad("   ❯ 1. はい、ぜんぶ 進めますよ"),
            pad("        つづき"),
            pad("     2. いいえ"),
        ];
        let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
        let list = detect_choice_list(&lines).expect("末尾空白つきでも検知される");
        assert_eq!(
            (
                list.options[0].label.as_str(),
                list.options[0].label_truncated
            ),
            ("はい、ぜんぶ 進めますよ つづき", false)
        );
    }

    #[test]
    fn issue2324_閉じ括弧で始まる続きは語の途中として空白なしで繋ぐ() {
        // 合成: `確認だけ先に済ませておく（推奨）`（32 桁）が `（推奨` と `）` の間で割れた形。
        // 1 行目は右端まで埋まり（`）` が入らない）、行頭の `）` は語の先頭にならない = 1 つの語を
        // 字の間で割った（`seam` の規則 2）。次の `説明の文。` は `）` の後ろに入る = 説明の始まり
        let lines = rows(
            "❯ 1. 確認だけ先に済ませておく（推奨\n     ）\n     説明の文。\n  2. やめる\n     説明。\n  3. Type something.\n\nEnter to select · ↑/↓ to navigate · Esc to cancel",
        );
        let list = detect_choice_list(&lines).expect("検知できる");
        assert_eq!(
            (
                list.options[0].label.as_str(),
                list.options[0].label_truncated
            ),
            ("確認だけ先に済ませておく（推奨）", false)
        );
        assert_eq!(
            (
                list.options[1].label.as_str(),
                list.options[1].label_truncated
            ),
            ("やめる", false)
        );
    }

    // --- #1143: カーソルが画面外の番号つき一覧 / 切り詰められたラベル / 説明列 ---

    /// 選択肢を `番号 -> (ラベル, 切り詰めか)` にして比べやすくする
    fn options_of(list: &ChoiceList) -> Vec<(Option<u32>, String, bool)> {
        list.options
            .iter()
            .map(|o| (o.number, o.label.clone(), o.label_truncated))
            .collect()
    }

    #[test]
    fn issue1143_カーソルが画面外の狭いモデルセレクタを検知する() {
        let lines = rows(MODEL_25_NO_CURSOR);
        assert!(
            lines.iter().all(|l| cursor_content(l).is_none()),
            "この fixture の前提は「選択カーソルが 1 つも無い」こと"
        );
        let list = detect_choice_list(&lines).expect("25 桁の /model セレクタが検知されない");
        assert!(list.numbered, "番号キーで確定できる一覧として組む");
        assert_eq!(list.cursor_row, None, "カーソルは画面に無い");
        assert_eq!(list.highlighted, None, "位置を知らないなら知らないと言う");
        assert_eq!(
            options_of(&list),
            vec![
                (Some(1), "Defaul…".to_string(), true),
                (Some(2), "Opus (…".to_string(), true),
            ],
            "画面に出ている 2 件がそのまま番号つきで取れる"
        );
        assert!(
            list.header.iter().any(|h| h == "Select model"),
            "本文が取れない: {:?}",
            list.header
        );
    }

    #[test]
    fn issue1143_切り詰められたラベルは復元せずに申告する() {
        let list = detect_choice_list(&rows(MODEL_25_NO_CURSOR)).expect("検知される");
        for o in &list.options {
            assert!(
                o.label_truncated,
                "{:?} が切り詰め申告されていない",
                o.label
            );
            // 画面に残っていない文字を補完しない（`Default (recommended)` を作らない）
            assert!(
                o.label.contains('…') && o.label.chars().count() <= 8,
                "ラベルを推測で伸ばしている: {:?}",
                o.label
            );
        }
    }

    #[test]
    fn issue1143_同じ一覧はカーソルの見え方が変わってもラベルが変わらない() {
        // 25 桁 × 40 行（カーソル画面外）と 25 桁 × 70 行（カーソルあり）は
        // **同じダイアログ**。高さだけが違うので、見えている選択肢のラベルは一致する
        let short = detect_choice_list(&rows(MODEL_25_NO_CURSOR)).expect("40 行で検知される");
        let tall = detect_choice_list(&rows(MODEL_25_CURSOR)).expect("70 行で検知される");
        assert_eq!(tall.highlighted, Some(3), "70 行では ❯ が 4. を指す");
        assert_eq!(
            options_of(&short),
            options_of(&tall)[..short.options.len()].to_vec(),
            "高さでラベルが変わる"
        );
        assert_eq!(
            options_of(&tall)[3],
            (Some(4), "Sonn… ✔".to_string(), true),
            "切り詰めの後ろに付く印（✔）まで残す"
        );
    }

    #[test]
    fn issue1143_説明列はラベルへ混ぜない() {
        // 80 桁でも説明が 2 行へ折り返す。折り返しをラベルへ継ぐと、狭幅では
        // セル単位で割れた語（`1M co` + `ntext`）が入って壊れる
        let wide = detect_choice_list(&rows(MODEL_80_WRAPPED)).expect("80 桁で検知される");
        let labels: Vec<&str> = wide.options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "Default (recommended)",
                "Opus (1M context)",
                "Fable",
                "Sonnet ✔",
                "Haiku",
                "Opus 4.6 (1M)",
            ],
            "説明列がラベルに混ざっている"
        );
        assert!(
            wide.options.iter().all(|o| !o.label_truncated),
            "80 桁では切り詰められない"
        );
        // 狭いほうも「壊れた語」を持たない
        let narrow = detect_choice_list(&rows(MODEL_25_CURSOR)).expect("検知される");
        for o in &narrow.options {
            assert!(
                !o.label.contains("1M co") && !o.label.contains("capab"),
                "説明列の破片がラベルに残っている: {:?}",
                o.label
            );
        }
        // 説明が 1 行に収まる選択肢（折り返しの証拠を出せない）にも同じ列を当てる
        assert_eq!(
            detect_choice_list(&rows(MODEL_SELECT))
                .expect("検知される")
                .options[2]
                .label,
            "Fable ✔                Fable 5 · Most capable for your hardest tasks",
            "折り返しが 1 つも無い画面では列を決められないので #748 のまま"
        );
    }

    #[test]
    fn issue1143_画面の上が切られていても2列レイアウトなら読める() {
        // `worker_status` の `recent_output` は末尾 30 行に丸められる（`tail_join`）。
        // 25 桁の `/model` では箱の上端（罫線）が画面の 3 行目にあるので窓に入らない。
        // 実採取（25 桁 × 44 行）の末尾 30 行をそのまま材料にする
        let full = rows(MODEL_25_NO_CURSOR);
        let tail: Vec<&str> = full[full.len() - 30..].to_vec();
        assert!(
            !tail.iter().any(|l| is_rule_line(l)),
            "この検証の前提は「窓に罫線が無い」こと"
        );
        let list = detect_choice_list(&tail).expect("末尾 30 行だけでも検知される");
        assert!(list.numbered);
        assert_eq!(list.cursor_row, None);
        assert_eq!(
            list.options
                .iter()
                .map(|o| (o.number, o.label.clone()))
                .collect::<Vec<_>>(),
            vec![
                (Some(1), "Defaul…".to_string()),
                (Some(2), "Opus (…".to_string()),
            ],
            "窓に入っている選択肢だけを組む"
        );
        assert!(list.options.iter().all(|o| o.label_truncated));
    }

    #[test]
    fn issue1143_カーソルなし経路は本文の箇条書きを拾わない() {
        // 罫線の無い番号つき並び（応答本文・シェルで開いた Markdown）は
        // 入力欄が見えていなくてもダイアログではない
        let plain = [
            "  手順は次のとおりです。",
            "",
            "  1. 依存を入れる",
            "  2. ビルドする",
            "  3. テストを走らせる",
        ];
        assert!(
            detect_choice_list(&plain).is_none(),
            "罫線の無い箇条書きをダイアログと誤認した"
        );
        // 番号が連番でない（本文の引用など）
        let gaps = [
            "▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔",
            "  1. 最初の項目",
            "  7. 飛んだ項目",
        ];
        assert!(
            detect_choice_list(&gaps).is_none(),
            "番号が 1 ずつ増えない並びを一覧と誤認した"
        );
        // 折り返しつきの箇条書き（罫線が窓の外に落ちた形を模す）。
        // 続きの行は在るが、選択肢の行に「2 桁以上の空白の切れ目」が無いので
        // 2 列レイアウトの証拠にならない = 採らない
        let wrapped_prose = [
            "  1. 依存を入れる。これは長くて",
            "     次の行へ折り返す説明",
            "  2. ビルドする。こちらも長くて",
            "     折り返す",
        ];
        assert!(
            detect_choice_list(&wrapped_prose).is_none(),
            "折り返しただけの本文の箇条書きを一覧と誤認した"
        );
        // 一覧の後ろに本文が続く = 画面が一覧の途中で尽きていない
        let trailing = [
            "▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔",
            "  1. 最初の項目",
            "  2. 次の項目",
            "以上が手順です。",
        ];
        assert!(
            detect_choice_list(&trailing).is_none(),
            "一覧の後ろに本文がある画面をダイアログと誤認した"
        );
    }

    #[test]
    fn issue1143_入力欄が見えているなら従来どおりカーソルを起点にする() {
        // 経路 3 は「カーソルが 1 つも無い」ときだけ。空の入力欄が見えている
        // 画面（#577 の本文の箇条書き）は今までどおり棄却する
        assert!(detect_choice_list(&rows(QUESTION_IN_BODY)).is_none());
    }

    #[test]
    fn issue1143_列の切れ目は行末の余白と区別する() {
        // 行末がペイン幅ぶん空白で埋まっているだけの行を「2 列」と読むと
        // ラベルが空になる
        assert_eq!(column_gap("   ❯ 1. Yes           "), None);
        assert_eq!(column_gap("     1. Defaul…  Opus"), Some(17));
        assert_eq!(column_gap("     2. 番号なしの行"), None);
        assert_eq!(column_gap("   説明列を持たない本文  つづき"), None);
    }

    #[test]
    fn 部分スライスの開始位置は末尾のtrimに影響されない() {
        // `subslice_offset` の不変条件。ここが `line.len() - inner.len()` に戻ると
        // 上のダイアログが panic する
        let line = "   ❯ 1. はい、進める          ";
        let inner = cursor_content(line).expect("カーソル行");
        assert_eq!(inner, "1. はい、進める", "末尾は trim される");
        let offset = subslice_offset(line, inner);
        assert_eq!(&line[..offset], "   ❯ ");
        assert!(
            offset < line.len() - inner.len(),
            "末尾に空白があるぶん素朴な引き算より小さい: offset={offset} naive={}",
            line.len() - inner.len()
        );
    }

    // --- #1236: 矢印移動で確定する画面の「次の 1 手」 ---

    #[test]
    fn issue1236_ハイライトが目標に乗っていれば確定する() {
        assert_eq!(confirm_step(2, Some(1), 1), ConfirmStep::Confirm);
        // 選択肢が 1 つでも同じ（旧 claude の番号つき信頼ダイアログは既定が承諾側）
        assert_eq!(confirm_step(1, Some(0), 0), ConfirmStep::Confirm);
    }

    #[test]
    fn issue1236_目標までの向きと歩数を返す() {
        // 既定が `No, exit`（添字 0）で承諾側が下（添字 1）= claude 2.x の信頼ダイアログ
        assert_eq!(
            confirm_step(2, Some(0), 1),
            ConfirmStep::Move {
                key: "Down",
                steps: 1
            }
        );
        // 承諾側が上にある形（agy）でも同じ規則で戻れる
        assert_eq!(
            confirm_step(4, Some(3), 0),
            ConfirmStep::Move {
                key: "Up",
                steps: 3
            }
        );
    }

    #[test]
    fn issue1236_ハイライトが読めなければ確定しない() {
        // カーソルが画面外（#1143 の形）= どこが選ばれているか分からない
        assert_eq!(
            confirm_step(2, None, 1),
            ConfirmStep::Blocked(ConfirmBlock::NoHighlight)
        );
        // 目標が範囲外 / ハイライトが範囲外（採取のあいだに画面が書き換わった）
        assert_eq!(
            confirm_step(2, Some(0), 2),
            ConfirmStep::Blocked(ConfirmBlock::OutOfRange)
        );
        assert_eq!(
            confirm_step(2, Some(5), 1),
            ConfirmStep::Blocked(ConfirmBlock::OutOfRange)
        );
        assert_eq!(
            confirm_step(0, None, 0),
            ConfirmStep::Blocked(ConfirmBlock::OutOfRange)
        );
    }

    #[test]
    fn issue1236_実採取の番号なし信頼ダイアログから承諾側へ動ける() {
        // 画面 → 構造 → 次の 1 手 が繋がっていることの確認（fixture は #1223 由来）
        let lines = [
            " Quick safety check: Is this a project you created or one you trust?",
            "",
            " > No, exit",
            "   Yes, I trust this folder",
            "",
            " Enter to confirm · Esc to cancel",
        ];
        let list = detect_choice_list(&lines).expect("番号なし 2 択を検知する");
        assert_eq!(list.highlighted, Some(0), "既定は拒否側");
        let target = list
            .options
            .iter()
            .position(|o| o.label.starts_with("Yes,"))
            .expect("承諾側がある");
        assert_eq!(
            confirm_step(list.options.len(), list.highlighted, target),
            ConfirmStep::Move {
                key: "Down",
                steps: 1
            }
        );
    }

    // --- #1263: 空の入力欄より上のダイアログ ---

    /// **解決済みの** permission ダイアログが会話ログへ流れた画面（#577 の実採取型）。
    /// 字面は生きたダイアログと同じで確定キーの案内まで在るが、claude は生成中で
    /// 入力欄は健在 = ダイアログではない。区別は「あいだに生成中インジケータが挟まる」こと
    const RESOLVED_DIALOG_IN_LOG: &str = r#"⏺ Running 1 shell command…
────────────────────────────────────────────────
 Bash command
   for i in {1..12}; do echo $i; sleep 1; done; echo done
 Contains brace_expression
 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and don't ask again for echo commands
   3. No, and tell Claude what to do differently (esc)
 Esc to cancel · Tab to amend · ctrl+e to explain
✽ Misting… (1m 4s · ↓ 2.1k tokens)
────────────────────────────────────────────────
❯
────────────────────────────────────────────────
  ctx 23%"#;

    #[test]
    fn issue1263_会話ログへ流れた解決済みダイアログは拾わない() {
        assert!(
            detect_choice_list(&rows(RESOLVED_DIALOG_IN_LOG)).is_none(),
            "生成中インジケータを挟んだ残骸をダイアログと誤検知してはいけない（#577）"
        );
        // インジケータを取り除くと「入力欄まで途切れず届く」形になる = 判定材料はそこだけ
        let live = RESOLVED_DIALOG_IN_LOG.replace("✽ Misting… (1m 4s · ↓ 2.1k tokens)\n", "");
        let list = detect_choice_list(&rows(&live)).expect("生きたダイアログなら検知される");
        assert_eq!(list.options.len(), 3);
    }

    #[test]
    fn issue1263_実採取のauto_mode確認を検知する() {
        let list = detect_choice_list(&rows(TEACH_AUTO_MODE)).expect("検知される");
        assert!(list.numbered, "番号つき = 番号キーで確定できる");
        assert_eq!(list.highlighted, Some(0), "既定のハイライトは 1. Yes");
        assert_eq!(
            list.options
                .iter()
                .map(|o| (o.number, o.label.clone()))
                .collect::<Vec<_>>(),
            vec![
                (Some(1), "Yes".to_string()),
                (Some(2), "Not now".to_string()),
                (Some(3), "Don't show again".to_string()),
            ]
        );
        assert!(
            list.cursor_row.is_some(),
            "選択カーソルは画面に在る（#1143 の画面外とは別の形）"
        );
        assert!(
            list.header.iter().any(|h| h.contains("Teach auto mode")),
            "ダイアログ本文が header に入る: {:?}",
            list.header
        );
    }

    #[test]
    fn issue1263_入力欄の枠の有無で結果は変わらない() {
        let framed = detect_choice_list(&rows(TEACH_AUTO_MODE)).expect("枠つきで検知される");
        let bare = detect_choice_list(&rows(TEACH_AUTO_MODE_BARE)).expect("枠なしでも検知される");
        assert_eq!(options_of(&framed), options_of(&bare));
        assert_eq!(framed.highlighted, bare.highlighted);
    }

    #[test]
    fn issue1263_入力欄が無い形でも同じ選択肢になる() {
        // 入力欄を外した 6 行は元から検知できていた（= 入力欄が原因だった証拠）
        let without = TEACH_AUTO_MODE
            .lines()
            .take_while(|l| !l.starts_with('\u{2500}'))
            .collect::<Vec<_>>()
            .join("\n");
        let a = detect_choice_list(&rows(&without)).expect("入力欄なしで検知される");
        let b = detect_choice_list(&rows(TEACH_AUTO_MODE)).expect("入力欄ありでも検知される");
        assert_eq!(options_of(&a), options_of(&b));
        assert_eq!(a.highlighted, b.highlighted);
    }

    #[test]
    fn issue1263_ハイライトが二番目でも位置が取れる() {
        let moved = TEACH_AUTO_MODE
            .replace("  \u{276f} 1. Yes", "    1. Yes")
            .replace("    2. Not now", "  \u{276f} 2. Not now");
        let list = detect_choice_list(&rows(&moved)).expect("検知される");
        assert_eq!(list.highlighted, Some(1));
        assert_eq!(list.options.len(), 3);
    }

    #[test]
    fn issue1263_確定キーの案内が無い並びは拾わない() {
        // 案内行だけを落とす（他は実採取のまま）= 安全側の非検知を固定する
        let without_hint = TEACH_AUTO_MODE.replace("  Enter to confirm \u{b7} Esc to cancel\n", "");
        assert!(
            detect_choice_list(&rows(&without_hint)).is_none(),
            "案内が無ければ入力欄の上は見ない（誤検知より非検知を採る）"
        );
    }

    // --- #1293: 会話ログの番号つき箇条書きがダイアログの選択肢へ混ざる ---

    /// Issue #1293 の再現画面。claude は番号つきリストを日常的に書くので、
    /// **会話の途中で出るダイアログ**の上には番号つき箇条書きが残っている。
    /// 経路 4（#1263。空の入力欄の上を見る）はまさにこの形の画面を対象にしたので
    /// 露出が大きい。origin/main = 9ab6c26 の実測は options=6・番号重複・
    /// header が会話本文（`⏺ 直し方の候補は 3 つあります。`）
    const LOG_LIST_ABOVE_DIALOG: &str = r#"⏺ 直し方の候補は 3 つあります。

  1. 待ちを状態待ちへ寄せる
  2. 番犬テストを足す
  3. 何もしない

⏺ 1 を採ります。

  Teach auto mode about your environment?

  Auto mode works better when it knows your environment. Takes about a minute.

  ❯ 1. Yes
    2. Not now
    3. Don't show again

  Enter to confirm · Esc to cancel
────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────
  [model placeholder] · ctx 12%"#;

    /// 同じ形の**経路 1**（入力欄が描かれない全画面ダイアログ）。
    /// 起点が変わっても同じ限定が効くことを固定する
    const LOG_LIST_ABOVE_DIALOG_NO_INPUT: &str = r#"⏺ 直し方の候補は 3 つあります。

  1. 待ちを状態待ちへ寄せる
  2. 番犬テストを足す
  3. 何もしない

⏺ 1 を採ります。

  Teach auto mode about your environment?

  Auto mode works better when it knows your environment. Takes about a minute.

  ❯ 1. Yes
    2. Not now
    3. Don't show again

  Enter to confirm · Esc to cancel"#;

    /// 期待する 3 択（両経路で同じ）
    fn expect_teach_three(list: &ChoiceList, name: &str) {
        assert!(list.numbered, "{name}: 番号キーで確定できる一覧として組む");
        assert_eq!(
            list.options
                .iter()
                .map(|o| (o.number, o.label.clone()))
                .collect::<Vec<_>>(),
            vec![
                (Some(1), "Yes".to_string()),
                (Some(2), "Not now".to_string()),
                (Some(3), "Don't show again".to_string()),
            ],
            "{name}: 会話ログの箇条書きが混ざっている"
        );
        assert_eq!(list.highlighted, Some(0), "{name}: 既定は 1. Yes");
        let header = list.header.join(" ");
        assert!(
            header.contains("Teach auto mode about your environment?"),
            "{name}: ダイアログの説明文が本文に入っていない: {header:?}"
        );
        for log in ["直し方の候補", "待ちを状態待ちへ寄せる", "1 を採ります"]
        {
            assert!(
                !header.contains(log),
                "{name}: 会話本文が title に混ざっている（{log}）: {header:?}"
            );
        }
    }

    #[test]
    fn issue1293_会話ログの箇条書きは選択肢にもtitleにも混ざらない() {
        let list = detect_choice_list(&rows(LOG_LIST_ABOVE_DIALOG)).expect("経路 4 で検知される");
        expect_teach_three(&list, "経路 4");
        assert!(list.cursor_row.is_some(), "選択カーソルは画面に在る");
    }

    #[test]
    fn issue1293_入力欄が無い経路1でも同じ三択になる() {
        let list =
            detect_choice_list(&rows(LOG_LIST_ABOVE_DIALOG_NO_INPUT)).expect("経路 1 で検知される");
        expect_teach_three(&list, "経路 1");
        // 入力欄の有無で結果が変わらない
        let with_input = detect_choice_list(&rows(LOG_LIST_ABOVE_DIALOG)).expect("検知される");
        assert_eq!(options_of(&list), options_of(&with_input));
        assert_eq!(list.header, with_input.header);
    }

    #[test]
    fn issue1293_箇条書きがダイアログの直上に空行なしで続いても切れる() {
        // あいだに何も挟まらない = 「連続していない」根拠が番号の並びだけになる形
        let text = concat!(
            "⏺ 手順です。\n",
            "  1. まず A をやって\n",
            "  2. 次に B をやって\n",
            "  ❯ 1. Yes\n",
            "    2. Not now\n",
            "    3. Don't show again\n",
            "\n",
            "  Enter to confirm · Esc to cancel"
        );
        let list = detect_choice_list(&rows(text)).expect("検知される");
        assert_eq!(
            list.options.len(),
            3,
            "番号が 1 へ戻るところで切れていない: {:?}",
            list.options
        );
        assert_eq!(list.options[0].label, "Yes");
        assert_eq!(list.highlighted, Some(0));
    }

    #[test]
    fn issue1293_丸括弧の箇条書きは番号つき行として拾わない() {
        // `1)` 形式（`numbered_choice` は `N. ` だけを番号とみなす）は選択肢に
        // ならないのはもちろん、**並びをそこで切る側**（`GapLine::Foreign`）にも効く。
        // 実採取どおり claude の応答ブロックは 0 桁の marker で始まる形にする
        let text = concat!(
            "⏺ 直し方の候補は 2 つあります。\n",
            "  1) 待ちを状態待ちへ寄せる\n",
            "  2) 番犬テストを足す\n",
            "\n",
            "⏺ 1 を採ります。\n",
            "\n",
            "  Teach auto mode about your environment?\n",
            "\n",
            "  ❯ 1. Yes\n",
            "    2. Not now\n",
            "\n",
            "  Enter to confirm · Esc to cancel"
        );
        let list = detect_choice_list(&rows(text)).expect("検知される");
        assert_eq!(list.options.len(), 2, "{:?}", list.options);
        assert_eq!(list.options[0].label, "Yes");
        assert_eq!(list.options[1].label, "Not now");
        let header = list.header.join(" ");
        assert!(header.contains("Teach auto mode"), "{header:?}");
        assert!(!header.contains("待ちを状態待ちへ寄せる"), "{header:?}");
    }

    #[test]
    fn issue1293_箱と同じ桁の会話ログは本文に残る_限界の固定() {
        // **境界は 0 桁の marker と番号つき行だけ**。claude の応答ブロックは必ず
        // 0 桁の marker で始まるので実画面では効くが、その marker が画面の上へ
        // 流れ切った形では箱と同じ桁の残骸が本文に残る。選択肢は汚れない
        // （= master が選ぶ番号は正しい）ことだけを保証する範囲だと明示しておく
        let text = concat!(
            "  1) 会話ログの残骸\n",
            "\n",
            "  Teach auto mode about your environment?\n",
            "\n",
            "  ❯ 1. Yes\n",
            "    2. Not now\n",
            "\n",
            "  Enter to confirm · Esc to cancel"
        );
        let list = detect_choice_list(&rows(text)).expect("検知される");
        assert_eq!(
            list.options.len(),
            2,
            "選択肢は汚れない: {:?}",
            list.options
        );
        assert!(
            list.header.join(" ").contains("会話ログの残骸"),
            "この限界が消えたら（別の境界を足したら）ここを更新する: {:?}",
            list.header
        );
    }

    #[test]
    fn issue1293_二桁番号の一覧は会話ログの上でも全件取れる() {
        // 10 個以上の選択肢（2 桁）+ その上に会話ログの箇条書き。
        // 「連続の打ち切り」が多桁の一覧を途中で切らないこと
        let mut screen = vec![
            "⏺ 候補を挙げます。".to_string(),
            String::new(),
            "  1. 会話ログの一項目".into(),
            "  2. 会話ログの二項目".into(),
            String::new(),
            "⏺ ではモデルを選んでください。".into(),
            String::new(),
            "  どれにしますか?".into(),
        ];
        for n in 1..=12 {
            screen.push(if n == 11 {
                format!("  ❯ {n}. 選択肢 {n}")
            } else {
                format!("    {n}. 選択肢 {n}")
            });
        }
        screen.push("  Press enter to confirm".into());
        let refs: Vec<&str> = screen.iter().map(String::as_str).collect();
        let list = detect_choice_list(&refs).expect("検知される");
        assert_eq!(list.options.len(), 12, "{:?}", list.options);
        assert_eq!(list.options[0].number, Some(1));
        assert_eq!(list.options[11].number, Some(12));
        assert_eq!(list.highlighted, Some(10));
        assert_eq!(list.highlighted_label(), Some("選択肢 11"));
        let header = list.header.join(" ");
        assert!(header.contains("どれにしますか?"), "{header:?}");
        assert!(!header.contains("会話ログの一項目"), "{header:?}");
        assert!(!header.contains("候補を挙げます"), "{header:?}");
    }

    #[test]
    fn issue1293_番号ブロックの限定は既存の実採取ダイアログを変えない() {
        // 選択肢のあいだに罫線が入る AskUserQuestion（5 択）・説明列つきの /model（6 択）・
        // 説明行つきの plan 確認（3 択）は「連続」の側に残る
        for (name, text, want) in [
            ("permission", PERMISSION, 3),
            ("model select", MODEL_SELECT, 6),
            ("plan confirm", PLAN_CONFIRM, 3),
            ("AskUserQuestion", ASK_USER_QUESTION, 5),
            ("auto mode", TEACH_AUTO_MODE, 3),
        ] {
            let list = detect_choice_list(&rows(text)).unwrap_or_else(|| panic!("{name} 未検知"));
            assert_eq!(list.options.len(), want, "{name}: {:?}", list.options);
        }
    }

    #[test]
    fn issue1263_選択肢ごとに説明行が付いても案内へ辿り着ける() {
        // AskUserQuestion 型（各選択肢の下に説明行）+ 空の入力欄
        let text = concat!(
            "  質問です\n",
            "\n",
            "  ❯ 1. はい\n",
            "       そのまま進める\n",
            "    2. いいえ\n",
            "       やめる\n",
            "\n",
            "  Enter to confirm · Esc to cancel\n",
            "\n",
            "❯"
        );
        let list = detect_choice_list(&rows(text)).expect("説明行を跨いで案内を見つける");
        assert_eq!(list.options.len(), 2);
        assert_eq!(list.highlighted, Some(0));
    }

    // --- #633: 本文の起点（承認カードの command に直前の発話が混ざる） ---

    #[test]
    fn issue633_起点は選択肢に最も近いマーカー() {
        // 会話文が同じ語に触れていても、起点は**下**の本物の見出しになる
        let lines = rows(concat!(
            "⏺ Bash command の承認を求めます。\n",
            "  少し時間がかかります。\n",
            "\n",
            " Bash command\n",
            "   rm -rf build/\n",
            " Do you want to proceed?\n"
        ));
        assert_eq!(body_start_row(&lines, lines.len()), 3);
        // マーカーが 1 つも無ければ従来どおり画面の上端から
        assert_eq!(body_start_row(&rows("⏺ ふつうの応答\n  つづき\n"), 2), 0);
    }

    #[test]
    fn issue633_行頭の飾りを剥がしてから見る() {
        // claude のファイル承認は `? ` 付き・agy の選択カーソルは `> ` 付き
        assert!(is_body_start_marker(
            "? Claude requested permissions to write to .../main.aux"
        ));
        assert!(is_body_start_marker("  Claude wants to run:"));
        assert!(is_body_start_marker("Requesting permission for:"));
        assert!(is_body_start_marker(" Bash command"));
        // 語の途中や別の文言には当たらない
        assert!(!is_body_start_marker("  the Bash command failed"));
        assert!(!is_body_start_marker(" Select model"));
    }

    #[test]
    fn issue633_起点は既存の実採取ダイアログの本文を変えない() {
        // 罫線ボックス（PERMISSION）は見出しが起点、罫線を引かない画面
        // （TEACH_AUTO_MODE / MODEL_SELECT / MCP_LIST）はマーカー不一致で従来どおり
        for (name, text, want) in [
            ("permission", PERMISSION, "Bash command"),
            (
                "auto mode",
                TEACH_AUTO_MODE,
                "Teach auto mode about your environment?",
            ),
            ("model select", MODEL_SELECT, "Select model"),
            ("mcp list", MCP_LIST, "Manage MCP servers"),
        ] {
            let list = detect_choice_list(&rows(text)).unwrap_or_else(|| panic!("{name} 未検知"));
            assert_eq!(
                list.header.first().map(String::as_str),
                Some(want),
                "{name}: 本文の先頭が変わった: {:?}",
                list.header
            );
        }
    }

    // --- #2343: 狭いペインで折れた確定キーの案内 ---

    #[test]
    fn issue2343_案内の文の形() {
        use HintShape::{Closed, Open};
        for (text, want) in [
            // 実採取の 1 行の案内（閉じている）
            (
                "Enter to select · ↑/↓ to navigate · Esc to cancel",
                Some(Closed),
            ),
            (
                "Enter to select · ↑/↓ to navigate · n to add notes · Esc to cancel",
                Some(Closed),
            ),
            (
                "Esc to cancel · Tab to amend · ctrl+e to explain",
                Some(Closed),
            ),
            ("Press enter to continue", Some(Closed)),
            // 実採取の折れ目（途中 = 次の行へ続く）
            ("Enter to select · ↑/↓ to", Some(Open)),
            ("Enter to select · ↑/↓ to navigate · Esc to", Some(Open)),
            ("Enter to select · ↑/↓ to navigate · Esc", Some(Open)),
            ("Enter to select · ↑/↓ to navigate ·", Some(Open)),
            // 形が崩れる = 案内ではない（会話の本文が混ざった）
            ("Enter to select · ↑/↓ to ⏺ 了解です", None),
            ("Enter to select · 了解です", None),
            ("Esc to cancel the operation now", None),
            ("Esc to Cancel", None),
            ("Enter to · Esc to cancel", None),
            ("· Esc to cancel", None),
            // agy の案内は `to` の無い形 = 続きを待たない（1 行の判定は従来どおり is_key_hint）
            ("↑/↓ Navigate · enter Confirm", None),
        ] {
            assert_eq!(hint_shape(text), want, "{text:?}");
        }
    }

    #[test]
    fn issue2343_auto_modeの確認で折れた案内も入力欄の上で読む() {
        // #1263 の実採取画面の案内を、狭い幅の折れ方（`Esc to` / `cancel`）へ置き換えた合成。
        // 修正前は 2 行目の `cancel` がダイアログの外の行になり、経路 4 が採らなかった
        let wrapped = TEACH_AUTO_MODE.replace(
            "  Enter to confirm · Esc to cancel\n",
            "  Enter to confirm · Esc to\n  cancel\n",
        );
        let list = detect_choice_list(&rows(&wrapped)).expect("折れた案内でも検知される");
        let full = detect_choice_list(&rows(TEACH_AUTO_MODE)).expect("実採取");
        assert_eq!(options_of(&list), options_of(&full));
        // 続きの行が案内の桁から外れる / 文が終わった後に本文が続くなら従来どおり拾わない
        for (name, tail) in [
            // 0 桁 = 案内（2 桁）とも説明の折り返し（5 桁以上）とも違う桁
            ("桁違い", "  Enter to confirm · Esc to\ncancel\n"),
            (
                "本文",
                "  Enter to confirm · Esc to\n  cancel\n  了解です\n",
            ),
            ("本文だけ", "  Enter to confirm · Esc to\n  了解です\n"),
        ] {
            let screen = TEACH_AUTO_MODE.replace("  Enter to confirm · Esc to cancel\n", tail);
            assert!(
                detect_choice_list(&rows(&screen)).is_none(),
                "{name}: 案内の続きでない行を案内と読んだ"
            );
        }
    }

    // --- #2841: キーの案内で答えるダイアログ（auto mode の確認）の案内を選択肢へ読む ---

    #[test]
    fn issue2841_キーの案内を区切りごとに選択肢へ読む() {
        // claude 2.1.322 の実採取（110 桁の 1 行。60 桁で折れた 2 行は呼び手が空白でつなぐ）
        let auto = "Enter to stay in auto mode \u{b7} shift+Tab to leave for accept edits mode and stop \u{b7} Esc to cancel";
        let got = parse_key_hint_choices(auto).expect("案内の形");
        let read: Vec<(&str, Option<&str>, &str)> = got
            .iter()
            .map(|c| (c.key_text.as_str(), c.key.as_deref(), c.action.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                ("Enter", Some("Enter"), "stay in auto mode"),
                (
                    "shift+Tab",
                    Some("BTab"),
                    "leave for accept edits mode and stop"
                ),
                ("Esc", Some("Escape"), "cancel"),
            ]
        );
        let wrapped = "Enter to stay in auto mode \u{b7} shift+Tab to leave for accept edits mode and stop \u{b7} Esc to cancel"
            .replace("leave for ", "leave for  ");
        assert_eq!(parse_key_hint_choices(&wrapped), Some(got));
        // permission の案内（実採取 v2.1.220）: ctrl+e は C-e
        let perm =
            parse_key_hint_choices("Esc to cancel \u{b7} Tab to amend \u{b7} ctrl+e to explain")
                .expect("案内の形");
        assert_eq!(
            perm.iter().map(|c| c.key.as_deref()).collect::<Vec<_>>(),
            [Some("Escape"), Some("Tab"), Some("C-e")]
        );
    }

    #[test]
    fn issue2841_案内でない文と読めないキーの境界() {
        // 区切りが 1 つでも形でなければ案内と読まない（本文の文・日本語・キーの語が長すぎる）
        for text in [
            "",
            "Auto mode can't check actions in this session",
            "Or you can leave for accept edits mode, which has no safety check",
            "Enter to stay in auto mode \u{b7} 了解です",
            "Press the big red button to stay in auto mode",
            "Enter to",
            "Enter to stay \u{b7} ",
        ] {
            assert_eq!(parse_key_hint_choices(text), None, "{text:?}");
        }
        // 形は保っているがキーを語彙へ落とせない区切りは key=None（推測しない）
        let odd = parse_key_hint_choices(
            "F9 to leave \u{b7} \u{2191}/\u{2193} to navigate \u{b7} n to add notes",
        )
        .expect("形は案内");
        assert_eq!(
            odd.iter().map(|c| c.key.as_deref()).collect::<Vec<_>>(),
            [None, None, Some("n")]
        );
        assert_eq!(hint_key_name("ESC").as_deref(), Some("Escape"));
        assert_eq!(hint_key_name("Shift+Tab").as_deref(), Some("BTab"));
        assert_eq!(hint_key_name("N").as_deref(), Some("N"));
        assert_eq!(hint_key_name("ctrl+1"), None);
        assert_eq!(hint_key_name("ctrl+ee"), None);
        // 落とした名前はどれも送り口の語彙にある（shift+Tab は器で形が変わるので器を知る口で引く）
        for key in ["Enter", "Esc", "Tab", "shift+Tab", "Space", "ctrl+e", "n"] {
            let name = hint_key_name(key).expect(key);
            assert!(
                crate::backend::key_name_bytes_in(&name, true).is_some(),
                "{key} -> {name} が key_name_bytes の語彙に無い"
            );
        }
    }

    // --- スクロールする並びの端の印（#3088）。実採取の写しは tests/issue3088_scroll_markers.rs ---

    /// `(番号, ラベル, ハイライト)` の並び
    fn picks(list: &ChoiceList) -> Vec<(Option<u32>, &str, bool)> {
        list.options
            .iter()
            .map(|o| (o.number, o.label.as_str(), o.highlighted))
            .collect()
    }

    #[test]
    fn issue3088_残りの行の形() {
        let known = |n| Some(HiddenCount::Known(n));
        for (line, want) in [
            ("    ↓ 33 more", known(33)),
            ("     … +2 models", known(2)),
            ("     … +1 model", known(1)),
            ("  ↑ 3 more above", known(3)),
            ("  ↑ more above", Some(HiddenCount::Unknown)),
            // ツールの出力の省略（記号の混ざる語）・ラベル・0 件・大文字・語が多すぎる行は当たらない
            ("     … +12 lines (ctrl+o to expand)", None),
            ("  ↓ Download", None),
            ("  ↓ 0 more", None),
            ("  ↓ 3 MORE", None),
            ("     … +2 models in total today", None),
            ("…+2 models", None),
            ("  ↑/↓ to navigate", None),
            ("  ↓ 3. Fable", None),
        ] {
            assert_eq!(more_row(line), want, "{line:?}");
        }
    }

    /// 番号なしの並びでも、選択カーソルの列の矢印（claude の同じ部品が描く）は端の行の印
    #[test]
    fn issue3088_番号なしの並びの選択カーソルの列の印を兄弟に読む() {
        let screen = "  Pick a theme

  ↑ Solarized
  ❯ Dark mode
    Light mode
  ↓ Monokai

  Enter to select · Esc to cancel";
        let list = detect_choice_list(&rows(screen)).expect("番号なしの並び");
        assert!(!list.numbered);
        assert_eq!(
            picks(&list),
            [
                (None, "Solarized", false),
                (None, "Dark mode", true),
                (None, "Light mode", false),
                (None, "Monokai", false),
            ]
        );
        // 番号なしの並びは矢印だけでは数が読めない
        assert_eq!(
            list.hidden,
            HiddenOptions {
                above: HiddenCount::Unknown,
                below: HiddenCount::Unknown,
            }
        );
    }

    /// ラベルの中の矢印・ラベルの列の矢印・矢印のキーの案内は剥がさない / 兄弟にしない
    #[test]
    fn issue3088_ラベルの中や列の違う矢印は剥がさない() {
        let in_label = "  Choose

  ❯ 1. Scroll ↓ down
    2. Keep ↑ up
    3. Stop

  Esc to cancel";
        let list = detect_choice_list(&rows(in_label)).expect("番号つき");
        assert_eq!(
            picks(&list),
            [
                (Some(1), "Scroll ↓ down", true),
                (Some(2), "Keep ↑ up", false),
                (Some(3), "Stop", false),
            ]
        );
        assert!(!list.hidden.any());

        // 矢印がラベルの列（選択カーソルの列ではない）にある = ラベルの一部
        let label_column = "  ❯ Upload
    ↓ Download
    Cancel

  Enter to select · Esc to cancel";
        let list = detect_choice_list(&rows(label_column)).expect("番号なし");
        assert_eq!(
            picks(&list),
            [
                (None, "Upload", true),
                (None, "↓ Download", false),
                (None, "Cancel", false),
            ]
        );
        assert!(!list.hidden.any());

        // 選択カーソルの列から始まる矢印のキーの案内（`↑ to tabs`）は兄弟ではない
        let hint = "  ❯ Alpha
    Beta
    Gamma
  ↑ to tabs · Esc to close";
        let list = detect_choice_list(&rows(hint)).expect("番号なし");
        assert_eq!(
            picks(&list),
            [
                (None, "Alpha", true),
                (None, "Beta", false),
                (None, "Gamma", false),
            ]
        );
        assert!(!list.hidden.any());
    }

    /// 狭いペインの 2 列レイアウト: 説明が折り返した窓の最後の行の下に「残り N 件」の行
    #[test]
    fn issue3088_狭いペインで説明が折り返した窓の端の印と残りの行() {
        let screen = "▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Select model

   ❯ 1. Default     Opus 5.5 with 1M
                    context
     2. Opus        Opus 5.5 · Best
                    for everyday
   ↓ 3. Fable       Fable 5.2 · Most
                    capable
      … +2 models

   Enter to select · Esc to cancel";
        let list = detect_choice_list(&rows(screen)).expect("番号つき");
        assert_eq!(
            picks(&list),
            [
                (Some(1), "Default", true),
                (Some(2), "Opus", false),
                (Some(3), "Fable", false),
            ]
        );
        assert!(list.options.iter().all(|o| !o.label_truncated));
        assert_eq!(
            list.hidden,
            HiddenOptions {
                above: HiddenCount::None,
                below: HiddenCount::Known(2),
            }
        );
    }

    /// 窓の端の矢印だけで「残り N 件」の行が無い形・カーソルが窓の下端にある形
    #[test]
    fn issue3088_残りの行が無い窓と下端のカーソル() {
        let unknown_below = "  Select model

  ↑ 4. Sonnet
  ❯ 5. Haiku
  ↓ 6. Opus 4.6

  Enter to set as default · Esc to cancel";
        let list = detect_choice_list(&rows(unknown_below)).expect("番号つき");
        assert_eq!(
            list.options.iter().map(|o| o.number).collect::<Vec<_>>(),
            [Some(4), Some(5), Some(6)]
        );
        assert_eq!(
            list.hidden,
            HiddenOptions {
                above: HiddenCount::Known(3),
                below: HiddenCount::Unknown,
            }
        );

        // 末尾まで下ろした窓（フォーカス中の行には矢印が付かない）
        let at_end = "  Select model

  ↑ 3. Fable
    4. Sonnet
  ❯ 5. Haiku

  Enter to set as default · Esc to cancel";
        let list = detect_choice_list(&rows(at_end)).expect("番号つき");
        assert_eq!(
            picks(&list),
            [
                (Some(3), "Fable", false),
                (Some(4), "Sonnet", false),
                (Some(5), "Haiku", true),
            ]
        );
        assert_eq!(
            list.hidden,
            HiddenOptions {
                above: HiddenCount::Known(2),
                below: HiddenCount::None,
            }
        );
    }

    /// 番号なしの 2 行 + 「残り N 件」の行（修正前は残りの行を 3 つ目の兄弟に数えて検知していた）を
    /// 落とさない。並びの上端の残りの行は本文（title）に入れない
    #[test]
    fn issue3088_番号なしの短い並びと上端の残りの行() {
        let two = "  Theme

  ❯ Dark mode
    Light mode
    ↓ 5 more

  ╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
   preview
  ╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌";
        let list = detect_choice_list(&rows(two)).expect("2 行 + 残りの行");
        assert_eq!(
            picks(&list),
            [(None, "Dark mode", true), (None, "Light mode", false)]
        );
        assert_eq!(list.hidden.below, HiddenCount::Known(5));

        let scrolled = "  Settings  Status   Config

    ↑ 3 more above
    Theme                    Dark mode
  ❯ Language                 English
    Editor mode              normal
    ↓ 30 more

  Type to filter · Esc to clear";
        let list = detect_choice_list(&rows(scrolled)).expect("番号なし");
        assert_eq!(list.options.len(), 3);
        assert!(list.options.iter().all(|o| !o.label.contains("more")));
        assert_eq!(
            list.hidden,
            HiddenOptions {
                above: HiddenCount::Known(3),
                below: HiddenCount::Known(30),
            }
        );
        assert!(
            list.header.iter().all(|h| !h.contains("more")),
            "{:?}",
            list.header
        );
    }

    /// 経路 3（選択カーソルが画面に無い）でも、印の付いた行の番号の桁は兄弟と同じ
    #[test]
    fn issue3088_カーソルの無い並びの端の印() {
        let screen = "▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Select model
     1. Default  Opus 5.5
     2. Opus     Opus 5.5
   ↓ 3. Fable    Fable 5.2";
        let list = detect_choice_list(&rows(screen)).expect("カーソルなしの番号つき");
        assert_eq!(list.cursor_row, None);
        assert_eq!(
            list.options.iter().map(|o| o.number).collect::<Vec<_>>(),
            [Some(1), Some(2), Some(3)]
        );
        assert_eq!(list.hidden.below, HiddenCount::Unknown);
    }
}
