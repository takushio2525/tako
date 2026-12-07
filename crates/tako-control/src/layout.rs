//! layout — タブ / ペイン構成の永続化（Phase 5.5 / FR-5）
//!
//! `<data_dir>/layout.json` に Workspace の構造（タブ・分割ツリー・タイトル・role・
//! tmux バックエンドのセッション名・cwd）を保存し、再起動時に**同じ ID** で復元する。
//! ID を保つことで、tmux セッション内で生き続けるプロセスが持つ `TAKO_PANE_ID` /
//! `TAKO_TAB_ID` が再起動後もそのまま有効になる（AI からの操作が途切れない。FR-5）。
//!
//! 書き出しは tmp + rename（settings / discovery と同方式）。読み込みは
//! 壊れたファイル・不明バージョン・ID 重複を None で拒否し、呼び出し側が
//! 新規ワークスペースへ無害にフォールバックする。

use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tako_core::limit_resume::LimitSeen;
use tako_core::{
    BackgroundPane, Pane, PaneId, PaneNode, PaneOrigin, PaneTree, Tab, TabId, TitleSource,
    Workspace,
};

/// レイアウトファイルのフォーマットバージョン（互換のない変更で上げる）
pub const LAYOUT_VERSION: u32 = 1;

/// 読み込み・復元の失敗理由（Issue #30: 黙って空のワークスペースに
/// フォールバックせず、理由をログ・`tako persist` の診断に出すための型）
#[derive(Debug, PartialEq, thiserror::Error)]
pub enum LayoutError {
    #[error("レイアウトファイルが無い（初回起動または明示クローズ・OFF 切替後）")]
    NotFound,
    #[error("レイアウトファイルを読めない: {0}")]
    Io(String),
    /// 中身は種類と位置だけ（ファイルの値を引用しない = #1824 / #2230）。`Display` は日本語（persist.log）
    #[error("レイアウトファイルを解釈できない（破損）: {}", .0.text_in(tako_core::i18n::Lang::Ja))]
    Parse(tako_core::load_issue::JsonReason),
    #[error("フォーマットバージョン不一致（ファイル={0}, 対応={LAYOUT_VERSION}）")]
    Version(u32),
    #[error("タブが空")]
    Empty,
    #[error("ペイン / タブ ID が重複している（破損・継ぎ接ぎされたファイル）")]
    DuplicateId,
    #[error("分割軸が不正")]
    InvalidAxis,
    #[error("ワークスペースを再構成できない")]
    Workspace,
}

impl LayoutError {
    /// 表示言語を明示しての文言（#2365。`tako recover` の一覧・復元の行が枠と同じ言語で載せる）。
    ///
    /// (バリアント, 言語) の網羅 match。日本語は `Display`（persist.log・`tako persist` の診断が
    /// 使う #2365 より前の文）とバイト一致。中身（OS / serde のエラー文）は言語に依らずそのまま
    pub fn text_in(&self, lang: tako_core::i18n::Lang) -> String {
        use tako_core::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self::NotFound, Ja) => {
                "レイアウトファイルが無い（初回起動または明示クローズ・OFF 切替後）".into()
            }
            (Self::NotFound, En) => {
                "no layout file (first launch, or after an explicit close / turning it OFF)".into()
            }
            (Self::Io(e), Ja) => format!("レイアウトファイルを読めない: {e}"),
            (Self::Io(e), En) => format!("cannot read the layout file: {e}"),
            (Self::Parse(e), Ja) => {
                format!(
                    "レイアウトファイルを解釈できない（破損）: {}",
                    e.text_in(Ja)
                )
            }
            (Self::Parse(e), En) => {
                format!(
                    "cannot interpret the layout file (corrupted): {}",
                    e.text_in(En)
                )
            }
            (Self::Version(v), Ja) => {
                format!("フォーマットバージョン不一致（ファイル={v}, 対応={LAYOUT_VERSION}）")
            }
            (Self::Version(v), En) => {
                format!("format version mismatch (file={v}, supported={LAYOUT_VERSION})")
            }
            (Self::Empty, Ja) => "タブが空".into(),
            (Self::Empty, En) => "no tabs".into(),
            (Self::DuplicateId, Ja) => {
                "ペイン / タブ ID が重複している（破損・継ぎ接ぎされたファイル）".into()
            }
            (Self::DuplicateId, En) => {
                "duplicate pane / tab IDs (a corrupted or stitched-together file)".into()
            }
            (Self::InvalidAxis, Ja) => "分割軸が不正".into(),
            (Self::InvalidAxis, En) => "invalid split axis".into(),
            (Self::Workspace, Ja) => "ワークスペースを再構成できない".into(),
            (Self::Workspace, En) => "cannot rebuild the workspace".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutFile {
    pub version: u32,
    pub active_tab: u64,
    pub tabs: Vec<TabLayout>,
    /// OS ウィンドウのフレーム（サイズ・位置・フルスクリーン等。2026-06-12 追加。
    /// 旧ファイルには無いので serde default で後方互換）
    #[serde(default)]
    pub window: Option<WindowFrame>,
    /// バックグラウンドのペイン（FR-2.15.5）
    #[serde(default, alias = "shelved")]
    pub backgrounded: Vec<PaneLayout>,
    /// サイドバー tmux ビューで折りたたみ中のタブ ID（FR-2.16.14）。
    /// 旧ファイルには無いので serde default、空なら出力省略で後方互換
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed: Vec<u64>,
    /// Web ビュー dock で退避中のページ URL（FR-3.8 / #155。表示中のものは
    /// PaneLayout.webview に載る）。旧ファイル後方互換のため default + 空省略
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub webview_dock: Vec<String>,
    /// 複数ウィンドウの配置（Issue #339 ビューポート方式）。旧ファイルには無いので
    /// serde default（空 = 全タブを 1 ウィンドウで復元）、空なら出力省略で後方互換
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<WindowLayout>,
    /// タブ単位で退避したタブ（#1487）。分割ツリー・比率・ペイン属性ごと保つ。
    /// **旧ファイルには無いので serde default で後方互換**（移行 Step は不要）。
    /// 空なら出力を省略するので、退避タブが無い環境の JSON は 1 バイトも変わらない
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shelved_tabs: Vec<ShelvedTabLayout>,
}

/// 退避タブ 1 枚の保存形（#1487）。
///
/// タブ本体は `TabLayout` をそのまま入れ子にする（表示中のタブと**同じ形**なので、
/// 「復帰したら属性が落ちていた」が構造的に起きない）。由来ウィンドウと並び位置は
/// 復帰先を決める材料（`tako_core::unshelve_tab_placement`）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShelvedTabLayout {
    /// タブ本体（分割ツリー・タイトル・pinned_folders 等）
    pub tab: TabLayout,
    /// 退避元の論理ウィンドウ ID（Issue #339）。閉じていればアクティブへ戻す
    pub origin_window: u64,
    /// 退避時点の `tabs` 内の並び位置（超えていれば末尾へ戻す）
    pub origin_index: usize,
}

/// 論理ウィンドウ 1 枚の保存形（Issue #339）。タブの実体は `tabs` にあり、
/// ここは所属と表示タブ・OS フレームだけを持つ
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowLayout {
    pub id: u64,
    /// 所属タブ ID（表示順）
    pub tabs: Vec<u64>,
    /// このウィンドウが表示中のタブ
    pub active_tab: u64,
    /// OS ウィンドウのフレーム（未採取なら None = 既定サイズで開く）
    #[serde(default)]
    pub frame: Option<WindowFrame>,
}

impl LayoutFile {
    /// レイアウト内の全ペイン数（全タブの葉 + バックグラウンド）。
    /// 縮退保存ガード（#177）が「直前よりペインが大幅に減る保存」を検出するのに使う
    pub fn pane_count(&self) -> usize {
        fn count(node: &NodeLayout) -> usize {
            match node {
                NodeLayout::Pane(_) => 1,
                NodeLayout::Split { first, second, .. } => count(first) + count(second),
            }
        }
        self.tabs.iter().map(|t| count(&t.tree)).sum::<usize>()
            + self.backgrounded.len()
            // #1487: 退避タブ配下のペインも「生きている器」なので縮退保存ガードの対象
            + self
                .shelved_tabs
                .iter()
                .map(|t| count(&t.tab.tree))
                .sum::<usize>()
    }

    /// レイアウト内の全 tmux バックエンドセッション名（全タブの葉 + バックグラウンド）。
    /// 復元強奪ガード（#177）が「これから attach しようとするセッション」を知るのに使う
    pub fn sessions(&self) -> Vec<&str> {
        fn collect<'a>(node: &'a NodeLayout, out: &mut Vec<&'a str>) {
            match node {
                NodeLayout::Pane(p) => {
                    if let Some(s) = &p.session {
                        out.push(s);
                    }
                }
                NodeLayout::Split { first, second, .. } => {
                    collect(first, out);
                    collect(second, out);
                }
            }
        }
        let mut out = Vec::new();
        for t in &self.tabs {
            collect(&t.tree, &mut out);
        }
        for p in &self.backgrounded {
            if let Some(s) = &p.session {
                out.push(s);
            }
        }
        // #1487: 退避タブ配下も attach 対象（復元強奪ガードが見落とすと二重 attach になる）
        for t in &self.shelved_tabs {
            collect(&t.tab.tree, &mut out);
        }
        out
    }
}

/// OS ウィンドウのジオメトリ（復元時は起動時のウィンドウ生成オプションに使う）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowFrame {
    /// 復元サイズ（fullscreen / maximized 中はその解除後のサイズ）の左上座標と寸法（px）
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// "windowed" | "maximized" | "fullscreen"
    #[serde(default = "default_window_state")]
    pub state: String,
}

fn default_window_state() -> String {
    "windowed".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabLayout {
    pub id: u64,
    pub title: String,
    pub title_source: String,
    pub focused: u64,
    pub tree: NodeLayout,
    /// AI が明示追加したフォルダ（#134。旧ファイル後方互換のため default + 空なら省略）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned_folders: Vec<String>,
    /// 「リモートからフォルダを開く」で開いた SSH 先（#919）。`host:/path` の組。
    /// 旧ファイル後方互換のため default + 空なら省略
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_folders: Vec<RemoteFolderLayout>,
}

/// リモートフォルダ 1 本（#919）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteFolderLayout {
    /// `~/.ssh/config` の Host 名
    pub host: String,
    /// リモート側の絶対パス（POSIX。Windows の相手なら `/C:/...`）
    pub path: String,
    /// ツリーへ載った経路（#1041。`explicit` = 「リモートからフォルダを開く」/
    /// `auto` = ペインの `ssh` 検知）。
    ///
    /// **旧ファイルは `auto` として読める**（`RemoteOrigin` の `Default`）ので
    /// 移行 Step は要らない。旧ファイルの既定を `explicit` にしない理由は
    /// `RemoteOrigin` の doc（自動検知ぶんが更新後の初回起動で先頭へ跳ねる）
    #[serde(default, skip_serializing_if = "is_auto_origin")]
    pub origin: String,
}

/// 既定（`auto`）なら書かない = 旧ファイルとバイト一致を保つ（#1041）
fn is_auto_origin(origin: &str) -> bool {
    tako_core::remote_fs::RemoteOrigin::parse(origin) == tako_core::remote_fs::RemoteOrigin::Auto
}

/// 分割ツリーのノード（dispatch の list が返す tree 表現と同じ語彙: axis は "x" / "y"）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeLayout {
    Pane(Box<PaneLayout>),
    Split {
        axis: String,
        ratio: f32,
        first: Box<NodeLayout>,
        second: Box<NodeLayout>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaneLayout {
    pub id: u64,
    /// tmux バックエンドのセッション名（None = 直接 spawn だったペイン。
    /// 復元時は新しいシェルを cwd で開き直す）
    pub session: Option<String>,
    pub title: Option<String>,
    pub title_source: String,
    pub role: Option<String>,
    pub origin: String,
    /// 保存時点の cwd（OSC 7 由来）。セッションが消えていた場合の開き直しに使う
    pub cwd: Option<String>,
    /// 実行中だった Claude Code の session ID。PC 再起動等で tmux セッション自体が
    /// 消えていた場合だけ `claude --resume` へ渡す。旧ファイルは None で後方互換
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_session_id: Option<String>,
    /// claude 以外（codex / agy）で実行中だった会話への参照（#1238）。
    /// `claude_session_id` と対称で、tmux セッションごと消えたときに
    /// `codex resume <id>` / `agy --conversation <id>` を投入するために使う。
    /// **旧ファイルには無いので serde default で後方互換**（移行 Step は不要）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_resume: Option<AgentResumeLayout>,
    /// ペインログ（Issue #112 B）が取り込み済みの履歴行数。tako 停止中に tmux 側へ
    /// 積もった出力を再起動後の差分として取り込むための基準値。旧ファイル後方互換
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logged_history: Option<u64>,
    /// プレビューペイン（FR-3.2 / FR-3.3）の表示内容。None = ターミナルペイン。
    /// 旧ファイルには無いので serde default で後方互換
    #[serde(default)]
    pub preview: Option<PreviewLayout>,
    /// Web ビューペイン（FR-3.8 / #155）の表示 URL。None = ターミナル / プレビュー。
    /// 復元時は URL を開き直す（ページ内状態までは復元しない）。旧ファイル後方互換
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webview: Option<String>,
    /// バックグラウンドペインの由来タブ ID（FR-2.15.6。タブ別分離表示用）。tree 内のペインでは
    /// 常に None。旧ファイル後方互換のため default + 出力時は None を省略する
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_tab: Option<u64>,
    /// バックグラウンドペインの由来タブ名（同上。閉じたタブ由来でも親を明記できるよう保持）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_tab_title: Option<String>,
    /// 利用上限後の自動復帰のオプトイン（#813）。既定 OFF なので false は出力せず、
    /// 旧ファイルは serde default で false になる（後方互換）
    #[serde(default, skip_serializing_if = "is_false")]
    pub limit_autoresume: bool,
    /// SSH で繋がっているペインの再接続材料（#1446）。
    /// **旧ファイルには無いので serde default で後方互換**（移行 Step は不要）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshPaneLayout>,
    /// spawn 元のペイン ID（#1946）。たまり場と `tako background list` の
    /// 「親 master ごと」のまとまりが GUI を再起動しても崩れないように残す
    /// （ペイン ID は復元で保たれる）。**旧ファイルには無いので serde default で
    /// 後方互換**（移行 Step は不要）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawned_by: Option<u64>,
    /// 上限の告知を最初に観測した時刻（#1710）。自動復帰（#813）の追跡はメモリにしか無く、
    /// GUI を再起動すると画面に残った前日の告知を「いま」から解き直していた。
    /// **旧ファイルには無いので serde default で後方互換**（移行 Step は不要）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_seen: Option<LimitSeenLayout>,
    /// このペインから出る `tako queue` の処理の優先度の既定（#1996。`tako queue priority --pane N`）。
    /// 器のペインが GUI の再起動をまたいでも既定が残るように保存する。
    /// **旧ファイルには無いので serde default で後方互換**（`None` = 役割の既定。移行 Step は不要）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_priority: Option<tako_core::queue::Priority>,
}

/// 上限の告知の記憶（#1710。`tako_core::limit_resume::LimitSeen` の保存形）。
/// **告知の本文は保存しない**（画面の文字列を layout.json に書かない。要約だけ）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LimitSeenLayout {
    /// 告知の見出しの要約（`tako_core::limit_resume::notice_digest`）
    pub notice: String,
    /// その告知を最初に観測した時刻（unix 秒）
    pub detected_at: i64,
}

impl LimitSeenLayout {
    fn capture(seen: Option<&LimitSeen>) -> Option<Self> {
        seen.map(|s| Self {
            notice: s.notice.clone(),
            detected_at: s.detected_at,
        })
    }

    fn restore(&self) -> LimitSeen {
        LimitSeen {
            notice: self.notice.clone(),
            detected_at: self.detected_at,
        }
    }
}

/// SSH ペインの再接続材料（#1446）。
///
/// #1040 の自動再接続は「このペインは host へ繋がっている」の記憶を**メモリだけ**に
/// 持っていたため、GUI を再起動したペインは切断しても無言でローカルのシェルに残った
/// （#1446 の実測: 再起動後の切断で 32 秒 `ssh_connect=null`・診断に検知行 0）。
/// ここへ落として復元時に引き継ぐ。
///
/// **保存されるのは接続が成立した実績のあるペインだけ**（`ssh_reconnect::should_arm`
/// の前提）。到達できない相手で開いただけのペインを再起動後に叩き始めない
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SshPaneLayout {
    /// 接続先（`~/.ssh/config` の Host 名、または `user@host`）
    pub host: String,
    /// 切れたときに打ち直す 1 行。**そのペインを開いたときと同じ形**を保つ
    /// （手打ちのペインを引き取った場合は、そのとき走っていた argv から組んだ行）
    pub reconnect_line: String,
}

/// `skip_serializing_if` 用（既定値 false の項目を JSON に出さない）
fn is_false(v: &bool) -> bool {
    !*v
}

/// claude 以外のエージェントの会話への参照（#1238）。
///
/// `id` が `None` = **その系統が動いていたことは分かるが会話 ID を採れていない**
/// （agy は最初のターンまで会話が生まれない / Windows には `lsof` が無い）。
/// これを保存しておくと、復元の内訳ログが `ID なし` と `resume 非対応` を言い分けられる
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentResumeLayout {
    /// 系統名（`tako_core::agent_support::Agent::as_str` と同一表記）
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// プレビューペインの保存内容（復元時はファイルを開き直す。PTY は起動しない）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewLayout {
    pub path: String,
    /// "code" | "markdown" | "image" | "pdf" | "video"
    pub mode: String,
}

/// capture 時にアプリ側から渡すペイン付帯情報
#[derive(Debug, Clone, Default)]
pub struct PaneMeta {
    pub session: Option<String>,
    pub cwd: Option<String>,
    pub claude_session_id: Option<String>,
    /// claude 以外のエージェントの会話参照（#1238）
    pub agent_resume: Option<AgentResumeLayout>,
    /// ペインログの取り込み済み履歴行数（Issue #112 B）
    pub logged_history: Option<u64>,
    pub preview: Option<PreviewLayout>,
    /// Web ビューペインなら表示中の URL（FR-3.8 / #155）
    pub webview: Option<String>,
    /// SSH ペインの再接続材料（#1446）
    pub ssh: Option<SshPaneLayout>,
}

/// 復元されたペインの spawn 指示（Workspace へ挿入済み。セッション起動は呼び出し側）
#[derive(Debug, Clone, PartialEq)]
pub struct RestoredPane {
    pub pane: u64,
    pub session: Option<String>,
    pub cwd: Option<String>,
    /// tmux セッション消失時に復旧する Claude Code の session ID
    pub claude_session_id: Option<String>,
    /// 同上（codex / agy。#1238）
    pub agent_resume: Option<AgentResumeLayout>,
    /// ペインログの取り込み済み履歴行数（Issue #112 B。再起動後の差分取り込み基準）
    pub logged_history: Option<u64>,
    /// Some ならプレビューペインとして復元する（spawn しない）
    pub preview: Option<PreviewLayout>,
    /// Some なら Web ビューペインとして復元する（spawn しない。URL を開き直す）
    pub webview: Option<String>,
    /// SSH ペインの再接続材料（#1446）。**器が生きていた**ときだけ引き継ぐ
    /// （器ごと消えていたら新しいシェルが開くので、見張る相手が居ない）
    pub ssh: Option<SshPaneLayout>,
}

/// 現在の Workspace 構造をレイアウト表現へ写す。`meta` でペインごとの
/// バックエンドセッション名・cwd を、`window` で OS ウィンドウのフレームを受け取る
/// （いずれも UI 層が保持している情報）
pub fn capture(
    ws: &Workspace,
    meta: &dyn Fn(PaneId) -> PaneMeta,
    window: Option<WindowFrame>,
) -> LayoutFile {
    LayoutFile {
        version: LAYOUT_VERSION,
        active_tab: ws.active_tab_id().as_u64(),
        window,
        tabs: ws.tabs().iter().map(|tab| capture_tab(tab, meta)).collect(),
        backgrounded: ws
            .shelved_panes()
            .iter()
            .map(|shelved| {
                let pane = shelved.pane();
                let m = meta(pane.id());
                PaneLayout {
                    id: pane.id().as_u64(),
                    session: m.session,
                    title: pane.title().map(str::to_string),
                    title_source: title_source_str(pane.title_source()).to_string(),
                    role: pane.role().map(str::to_string),
                    origin: origin_str(pane.origin()).to_string(),
                    cwd: m.cwd,
                    claude_session_id: m.claude_session_id,
                    agent_resume: m.agent_resume,
                    logged_history: m.logged_history,
                    preview: m.preview,
                    webview: m.webview,
                    // 由来タブ（FR-2.15.6）。再起動後もタブ別分離表示を保つ
                    origin_tab: Some(shelved.origin_tab().as_u64()),
                    origin_tab_title: Some(shelved.origin_tab_title().to_string()),
                    limit_autoresume: pane.limit_autoresume(),
                    ssh: m.ssh,
                    spawned_by: pane.spawned_by().map(|p| p.as_u64()),
                    limit_seen: LimitSeenLayout::capture(pane.limit_seen()),
                    queue_priority: pane.queue_priority(),
                }
            })
            .collect(),
        // 折りたたみ状態（FR-2.16.14）と Web ビュー dock（#155）は Workspace に
        // 無い UI 状態なので capture では空にし、save 時に UI 層が埋める
        collapsed: Vec::new(),
        webview_dock: Vec::new(),
        // 複数ウィンドウの配置（Issue #339）。単一ウィンドウ時は空にして出力を
        // 省略し、旧バージョンでも読める JSON を保つ。OS フレームは save 時に
        // UI 層（window_frames）が埋める
        windows: if ws.windows().len() > 1 {
            ws.windows()
                .iter()
                .map(|w| WindowLayout {
                    id: w.id().as_u64(),
                    tabs: ws
                        .window_tab_ids(w.id())
                        .iter()
                        .map(|t| t.as_u64())
                        .collect(),
                    active_tab: w.active_tab().as_u64(),
                    frame: None,
                })
                .collect()
        } else {
            Vec::new()
        },
        // 退避タブ（#1487）。表示中のタブと同じ `capture_tab` を通すので、
        // タブに足した属性が退避中だけ落ちる、が起きない
        shelved_tabs: ws
            .shelved_tabs()
            .iter()
            .map(|entry| ShelvedTabLayout {
                tab: capture_tab(entry.tab(), meta),
                origin_window: entry.origin_window().as_u64(),
                origin_index: entry.origin_index(),
            })
            .collect(),
    }
}

/// タブ 1 枚を保存形へ写す（表示中のタブと退避タブ #1487 の共通経路）
fn capture_tab(tab: &tako_core::Tab, meta: &dyn Fn(PaneId) -> PaneMeta) -> TabLayout {
    TabLayout {
        id: tab.id().as_u64(),
        title: tab.title().to_string(),
        title_source: title_source_str(tab.title_source()).to_string(),
        focused: tab.tree().focused().as_u64(),
        tree: capture_node(tab.tree().root(), meta),
        pinned_folders: tab
            .pinned_folders()
            .iter()
            .map(|p| p.display().to_string())
            .collect(),
        remote_folders: tab
            .remote_folders()
            .iter()
            .map(|f| RemoteFolderLayout {
                host: f.remote.host.clone(),
                path: f.remote.path.clone(),
                origin: f.origin.as_str().to_string(),
            })
            .collect(),
    }
}

fn capture_node(node: &PaneNode, meta: &dyn Fn(PaneId) -> PaneMeta) -> NodeLayout {
    match node {
        PaneNode::Leaf(pane) => {
            let m = meta(pane.id());
            NodeLayout::Pane(Box::new(PaneLayout {
                id: pane.id().as_u64(),
                session: m.session,
                title: pane.title().map(str::to_string),
                title_source: title_source_str(pane.title_source()).to_string(),
                role: pane.role().map(str::to_string),
                origin: origin_str(pane.origin()).to_string(),
                cwd: m.cwd,
                claude_session_id: m.claude_session_id,
                agent_resume: m.agent_resume,
                logged_history: m.logged_history,
                preview: m.preview,
                webview: m.webview,
                // tree 内のペインは退避ではないので由来タブを持たない
                origin_tab: None,
                origin_tab_title: None,
                limit_autoresume: pane.limit_autoresume(),
                ssh: m.ssh,
                spawned_by: pane.spawned_by().map(|p| p.as_u64()),
                limit_seen: LimitSeenLayout::capture(pane.limit_seen()),
                queue_priority: pane.queue_priority(),
            }))
        }
        PaneNode::Split {
            axis,
            ratio,
            first,
            second,
        } => NodeLayout::Split {
            axis: match axis {
                tako_core::SplitAxis::Horizontal => "x".to_string(),
                tako_core::SplitAxis::Vertical => "y".to_string(),
            },
            ratio: *ratio,
            first: Box::new(capture_node(first, meta)),
            second: Box::new(capture_node(second, meta)),
        },
    }
}

// ---------------------------------------------------------------------------
// 変化検出キー（Issue #1425）
// ---------------------------------------------------------------------------

/// `save_layout` が「変わっていない」と判断してよい連続スキップ数の上限（#1425）。
///
/// キーに載せ忘れたフィールドがあっても**永久に保存されない**状態にはしないための
/// 保険。2 秒 tick でこの回数ぶんスキップしたら、次の 1 回は必ず capture +
/// 直列化まで通して実物と突き合わせる（= 最悪でも 60 秒で追いつく）。
/// 「消えた」系（#30 / #177 / #770）の根が保存漏れなので、速さより先に置く
pub const RECONCILE_AFTER_SKIPS: u32 = 30;

/// `capture` では埋まらない UI 層の付帯情報（#1425）。
///
/// **1 実装**にしてある: 変化検出キー（[`change_key`]）と capture 後の穴埋め
/// （[`LayoutExtras::apply`]）が**同じ値**を見るので、片方だけ更新して
/// 「キーは変わらないのに保存内容は変わる」= 保存漏れ、にならない
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutExtras {
    /// 旧スキーマ互換の単一フレーム（アクティブウィンドウのもの。Issue #339）
    pub window: Option<WindowFrame>,
    /// ウィンドウ ID → OS フレーム（`LayoutFile.windows[].frame` を埋める）
    pub window_frames: Vec<(u64, Option<WindowFrame>)>,
    /// 折りたたみ中のタブ ID（FR-2.16.14）。**呼び出し側で昇順に整えて渡す**
    /// （元は HashSet なので、並びが揺れると同じ内容でも JSON が変わる）
    pub collapsed: Vec<u64>,
    /// Web ビュー dock の退避分（#155）
    pub webview_dock: Vec<String>,
}

impl LayoutExtras {
    /// capture 済みの `LayoutFile` へ反映する
    pub fn apply(&self, layout: &mut LayoutFile) {
        let LayoutExtras {
            window: _,
            window_frames,
            collapsed,
            webview_dock,
        } = self;
        for w in &mut layout.windows {
            w.frame = window_frames
                .iter()
                .find(|(id, _)| *id == w.id)
                .and_then(|(_, f)| f.clone());
        }
        layout.collapsed = collapsed.clone();
        layout.webview_dock = webview_dock.clone();
    }

    fn feed(&self, h: &mut KeyHasher) {
        // 網羅的な分解: フィールドを足したらここがコンパイルできない
        let LayoutExtras {
            window,
            window_frames,
            collapsed,
            webview_dock,
        } = self;
        feed_frame(window.as_ref(), h);
        window_frames.len().hash(h);
        for (id, frame) in window_frames {
            id.hash(h);
            feed_frame(frame.as_ref(), h);
        }
        collapsed.hash(h);
        webview_dock.hash(h);
    }
}

/// `PaneMeta` の材料を**借用のまま**束ねた形（#1425）。
///
/// `PaneMeta` は `String` を 7 本まで作るので、変化検出のためだけに組むと
/// 「変わっていないことを確かめる」のに毎 tick 全ペインぶんの確保を払う。
/// 変化検出はこの形のままダイジェストへ流し、実際に変わったときだけ
/// [`PaneMetaRef::to_meta`] で `PaneMeta` へ落とす。
///
/// **`PaneMeta` と 1:1**: [`PaneMetaRef::to_meta`] も [`PaneMetaRef::feed`] も
/// 全フィールドを網羅的に分解するので、どちらかにフィールドを足すと
/// もう一方がコンパイルできない
#[derive(Debug, Clone, Default)]
pub struct PaneMetaRef<'a> {
    pub session: Option<&'a str>,
    pub cwd: Option<&'a Path>,
    pub claude_session_id: Option<&'a str>,
    /// (系統名, 会話 ID)。`AgentResumeLayout` の借用版（#1238）
    pub agent_resume: Option<(&'a str, Option<&'a str>)>,
    pub logged_history: Option<u64>,
    /// (パス, モード)。`PreviewLayout` の借用版
    pub preview: Option<(&'a Path, &'a str)>,
    /// Web ビューの URL。採取が `String` を返す経路（ロック越し）なので `Cow`
    pub webview: Option<Cow<'a, str>>,
    /// SSH ペインの再接続材料（#1446）。(接続先, 打ち直す 1 行) の借用版
    pub ssh: Option<(&'a str, &'a str)>,
}

impl PaneMetaRef<'_> {
    /// 保存形（`String` を持つ形）へ落とす。capture へ渡すのはこれだけ
    pub fn to_meta(&self) -> PaneMeta {
        let PaneMetaRef {
            session,
            cwd,
            claude_session_id,
            agent_resume,
            logged_history,
            preview,
            webview,
            ssh,
        } = self;
        PaneMeta {
            session: session.map(str::to_string),
            cwd: cwd.map(|p| p.display().to_string()),
            claude_session_id: claude_session_id.map(str::to_string),
            agent_resume: agent_resume.map(|(agent, id)| AgentResumeLayout {
                agent: agent.to_string(),
                id: id.map(str::to_string),
            }),
            logged_history: *logged_history,
            preview: preview.map(|(path, mode)| PreviewLayout {
                path: path.display().to_string(),
                mode: mode.to_string(),
            }),
            webview: webview.as_ref().map(|u| u.to_string()),
            ssh: ssh.map(|(host, line)| SshPaneLayout {
                host: host.to_string(),
                reconnect_line: line.to_string(),
            }),
        }
    }

    fn feed(&self, h: &mut KeyHasher) {
        // 網羅的な分解: フィールドを足したらここがコンパイルできない
        let PaneMetaRef {
            session,
            cwd,
            claude_session_id,
            agent_resume,
            logged_history,
            preview,
            webview,
            ssh,
        } = self;
        session.hash(h);
        cwd.map(Path::as_os_str).hash(h);
        claude_session_id.hash(h);
        agent_resume.hash(h);
        logged_history.hash(h);
        preview.map(|(p, m)| (p.as_os_str(), m)).hash(h);
        webview.as_deref().hash(h);
        ssh.hash(h);
    }
}

/// 変化検出キー（#1425）。`capture` + `serde_json::to_string` を払う**前**に
/// 「保存内容が変わったか」を判定するための 128bit ダイジェスト。
///
/// ## 不変条件
///
/// **`layout.json` に載る値が 1 つでも変われば、このキーも変わる**。破ると
/// 「保存されないフィールド」が生まれる（「消えた」系 #30 / #177 / #770 の根）。
/// 守り方は 3 段:
///
/// 1. ペイン付帯情報は [`PaneMetaRef`] の**網羅的な分解**（足すとコンパイルが通らない）
/// 2. layout 側の永続フィールドは [`CHANGE_KEY_FIELDS`] の宣言を番犬
///    `issue1425_save_layout_change_key_watchdog` が永続スキーマの指紋と突き合わせる
/// 3. それでも漏れたときの保険として、呼び出し側は連続スキップが
///    [`RECONCILE_AFTER_SKIPS`] に達したら必ず全経路を通す
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeKey(u64, u64);

/// 変化検出キーが見ている永続フィールドの宣言（#1425）。
///
/// `(構造体, フィールド)` の全件。番犬が
/// `crates/tako-control/testdata/persisted_schema_fingerprint.txt`（#916 が
/// ソースと一致させている指紋）の layout 側と**集合として一致する**ことを見るので、
/// 永続フィールドを足した PR はここを更新するまで落ちる。
/// 更新するときは [`change_key`] に実際に流す 1 行も同時に足すこと
/// （番犬は宣言ごとに「動かしたらキーが変わる」検査があることまで要求する）
pub const CHANGE_KEY_FIELDS: &[(&str, &str)] = &[
    // LayoutFile
    ("LayoutFile", "version"),
    ("LayoutFile", "active_tab"),
    ("LayoutFile", "tabs"),
    ("LayoutFile", "window"),
    ("LayoutFile", "backgrounded"),
    ("LayoutFile", "collapsed"),
    ("LayoutFile", "webview_dock"),
    ("LayoutFile", "windows"),
    ("LayoutFile", "shelved_tabs"),
    // ShelvedTabLayout（#1487）
    ("ShelvedTabLayout", "tab"),
    ("ShelvedTabLayout", "origin_window"),
    ("ShelvedTabLayout", "origin_index"),
    // WindowLayout
    ("WindowLayout", "id"),
    ("WindowLayout", "tabs"),
    ("WindowLayout", "active_tab"),
    ("WindowLayout", "frame"),
    // WindowFrame
    ("WindowFrame", "x"),
    ("WindowFrame", "y"),
    ("WindowFrame", "width"),
    ("WindowFrame", "height"),
    ("WindowFrame", "state"),
    // TabLayout
    ("TabLayout", "id"),
    ("TabLayout", "title"),
    ("TabLayout", "title_source"),
    ("TabLayout", "focused"),
    ("TabLayout", "tree"),
    ("TabLayout", "pinned_folders"),
    ("TabLayout", "remote_folders"),
    // NodeLayout（enum: バリアントも指紋に載る）
    ("NodeLayout", "Pane"),
    ("NodeLayout", "Split"),
    ("NodeLayout", "axis"),
    ("NodeLayout", "ratio"),
    ("NodeLayout", "first"),
    ("NodeLayout", "second"),
    // PaneLayout
    ("PaneLayout", "id"),
    ("PaneLayout", "session"),
    ("PaneLayout", "title"),
    ("PaneLayout", "title_source"),
    ("PaneLayout", "role"),
    ("PaneLayout", "origin"),
    ("PaneLayout", "cwd"),
    ("PaneLayout", "claude_session_id"),
    ("PaneLayout", "agent_resume"),
    ("PaneLayout", "logged_history"),
    ("PaneLayout", "preview"),
    ("PaneLayout", "webview"),
    ("PaneLayout", "origin_tab"),
    ("PaneLayout", "origin_tab_title"),
    ("PaneLayout", "limit_autoresume"),
    ("PaneLayout", "ssh"),
    ("PaneLayout", "spawned_by"),
    ("PaneLayout", "limit_seen"),
    ("PaneLayout", "queue_priority"),
    // LimitSeenLayout（#1710）
    ("LimitSeenLayout", "notice"),
    ("LimitSeenLayout", "detected_at"),
    // SshPaneLayout（#1446）
    ("SshPaneLayout", "host"),
    ("SshPaneLayout", "reconnect_line"),
    // AgentResumeLayout
    ("AgentResumeLayout", "agent"),
    ("AgentResumeLayout", "id"),
    // PreviewLayout
    ("PreviewLayout", "path"),
    ("PreviewLayout", "mode"),
    // RemoteFolderLayout
    ("RemoteFolderLayout", "host"),
    ("RemoteFolderLayout", "path"),
    ("RemoteFolderLayout", "origin"),
];

/// 独立した 2 本のハッシャで 128bit を作る（衝突 = 「違うのに保存されない」なので、
/// 64bit では足りないと見なす）
struct KeyHasher {
    a: DefaultHasher,
    b: DefaultHasher,
}

impl KeyHasher {
    fn new() -> Self {
        let mut b = DefaultHasher::new();
        // 2 本目だけ別の初期値を食わせて独立させる（同じ種だと 64bit のまま）
        b.write_u64(0x9E37_79B9_7F4A_7C15);
        Self {
            a: DefaultHasher::new(),
            b,
        }
    }

    fn key(&self) -> ChangeKey {
        ChangeKey(self.a.finish(), self.b.finish())
    }
}

impl Hasher for KeyHasher {
    fn write(&mut self, bytes: &[u8]) {
        self.a.write(bytes);
        self.b.write(bytes);
    }

    fn finish(&self) -> u64 {
        self.a.finish()
    }
}

/// `capture` が作る `LayoutFile` と**同じ材料**を、`String` も JSON も作らずに
/// 128bit へ畳む（#1425）。`capture` 側に項目を足したらここにも足すこと
/// （不変条件と番犬は [`ChangeKey`] の doc を参照）
pub fn change_key<'a>(
    ws: &Workspace,
    meta: &dyn Fn(PaneId) -> PaneMetaRef<'a>,
    extras: &LayoutExtras,
) -> ChangeKey {
    let mut h = KeyHasher::new();
    // LayoutFile.version（定数だが、上げたときに必ずキーが動くよう流しておく）
    LAYOUT_VERSION.hash(&mut h);
    // LayoutFile.active_tab
    ws.active_tab_id().as_u64().hash(&mut h);
    // LayoutFile.tabs
    ws.tabs().len().hash(&mut h);
    for tab in ws.tabs() {
        feed_tab(tab, meta, &mut h);
    }
    // LayoutFile.shelved_tabs（#1487）
    ws.shelved_tabs().len().hash(&mut h);
    for entry in ws.shelved_tabs() {
        // ShelvedTabLayout.tab
        feed_tab(entry.tab(), meta, &mut h);
        // ShelvedTabLayout.origin_window / origin_index
        entry.origin_window().as_u64().hash(&mut h);
        entry.origin_index().hash(&mut h);
    }
    // LayoutFile.backgrounded
    ws.shelved_panes().len().hash(&mut h);
    for shelved in ws.shelved_panes() {
        feed_pane(shelved.pane(), meta, &mut h);
        shelved.origin_tab().as_u64().hash(&mut h);
        shelved.origin_tab_title().hash(&mut h);
    }
    // LayoutFile.windows（capture と同じ条件: 1 枚なら出力しない）
    let multi = ws.windows().len() > 1;
    multi.hash(&mut h);
    if multi {
        for w in ws.windows() {
            w.id().as_u64().hash(&mut h);
            let tabs = ws.window_tab_ids(w.id());
            tabs.len().hash(&mut h);
            for t in tabs {
                t.as_u64().hash(&mut h);
            }
            w.active_tab().as_u64().hash(&mut h);
        }
    }
    // LayoutFile.window / windows[].frame / collapsed / webview_dock
    extras.feed(&mut h);
    h.key()
}

/// タブ 1 枚ぶんをダイジェストへ流す（`capture_tab` と 1:1。表示中のタブと退避タブ #1487 で共用）
fn feed_tab<'a>(tab: &tako_core::Tab, meta: &dyn Fn(PaneId) -> PaneMetaRef<'a>, h: &mut KeyHasher) {
    tab.id().as_u64().hash(h);
    tab.title().hash(h);
    title_source_str(tab.title_source()).hash(h);
    tab.tree().focused().as_u64().hash(h);
    // TabLayout.tree
    feed_node(tab.tree().root(), meta, h);
    // TabLayout.pinned_folders
    tab.pinned_folders().len().hash(h);
    for p in tab.pinned_folders() {
        p.as_os_str().hash(h);
    }
    // TabLayout.remote_folders
    tab.remote_folders().len().hash(h);
    for f in tab.remote_folders() {
        f.remote.host.hash(h);
        f.remote.path.hash(h);
        f.origin.as_str().hash(h);
    }
}

fn feed_node<'a>(node: &PaneNode, meta: &dyn Fn(PaneId) -> PaneMetaRef<'a>, h: &mut KeyHasher) {
    match node {
        PaneNode::Leaf(pane) => {
            // NodeLayout::Pane
            0u8.hash(h);
            feed_pane(pane, meta, h);
        }
        PaneNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            // NodeLayout::Split
            1u8.hash(h);
            match axis {
                tako_core::SplitAxis::Horizontal => "x",
                tako_core::SplitAxis::Vertical => "y",
            }
            .hash(h);
            // f32 はそのままでは Hash できないので**ビット列**で流す
            // （JSON の表記が変わる差分と 1:1 になる）
            ratio.to_bits().hash(h);
            feed_node(first, meta, h);
            feed_node(second, meta, h);
        }
    }
}

fn feed_pane<'a>(pane: &Pane, meta: &dyn Fn(PaneId) -> PaneMetaRef<'a>, h: &mut KeyHasher) {
    pane.id().as_u64().hash(h);
    pane.title().hash(h);
    title_source_str(pane.title_source()).hash(h);
    pane.role().hash(h);
    origin_str(pane.origin()).hash(h);
    pane.limit_autoresume().hash(h);
    // PaneLayout.spawned_by（#1946）
    pane.spawned_by().map(|p| p.as_u64()).hash(h);
    // PaneLayout.limit_seen（#1710）。網羅的な分解: 足したらここがコンパイルできない
    match pane.limit_seen() {
        None => 0u8.hash(h),
        Some(LimitSeen {
            notice,
            detected_at,
        }) => {
            1u8.hash(h);
            notice.hash(h);
            detected_at.hash(h);
        }
    }
    // PaneLayout.queue_priority（#1996）
    pane.queue_priority().hash(h);
    meta(pane.id()).feed(h);
}

fn feed_frame(frame: Option<&WindowFrame>, h: &mut KeyHasher) {
    match frame {
        None => 0u8.hash(h),
        // 網羅的な分解: フィールドを足したらここがコンパイルできない
        Some(WindowFrame {
            x,
            y,
            width,
            height,
            state,
        }) => {
            1u8.hash(h);
            x.to_bits().hash(h);
            y.to_bits().hash(h);
            width.to_bits().hash(h);
            height.to_bits().hash(h);
            state.hash(h);
        }
    }
}

/// `save_layout` の内訳（#1425）。`tako persist` / MCP `tako_persist` から読める
/// （設計原則 5「AI フルコントロール」: スキップが効いているかを AI が確かめられる）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveStats {
    /// `save_layout` が呼ばれた回数（早期 return するモードを除く）
    pub calls: u64,
    /// 変化検出キーが一致して capture / 直列化を省いた回数
    pub skipped: u64,
    /// capture + 直列化まで通した回数
    pub captured: u64,
    /// 実際にディスクへ書いた回数
    pub written: u64,
    /// 連続スキップの上限に達して**念のため**全経路を通した回数（保険の発動数）
    pub reconciled: u64,
    /// 背景の書き手（#2610）が書く前に新しい版が来たので書かずに捨てた回数（合流）
    pub coalesced: u64,
    /// 書けなかった回数（理由は persist.log の「保存失敗」。次の呼び出しで書き直す）
    pub failed: u64,
    /// 書き出し 1 件の最長（ms。背景の書き手で測る = メインスレッドは待っていない）
    pub max_write_ms: u64,
    /// 待っている版か書き出し中の版があるか
    pub pending: bool,
    /// ペインログの取り込み位置を読むときに Mutex が握られていて、前回読めた値を使った回数（#2610）
    pub pane_log_busy: u64,
}

/// レイアウトから Workspace を復元する。ID はそのまま再現される（採番カウンタは
/// tako-core 側で先へ進む）。バージョン不一致・空・ID 重複・不正値は理由付きで拒否し、
/// 呼び出し側が新規ワークスペースへフォールバック + 理由をログに残す
pub fn restore(file: &LayoutFile) -> Result<(Workspace, Vec<RestoredPane>), LayoutError> {
    if file.version != LAYOUT_VERSION {
        return Err(LayoutError::Version(file.version));
    }
    if file.tabs.is_empty() {
        return Err(LayoutError::Empty);
    }
    // ID 重複（壊れた・継ぎ接ぎされたファイル）の拒否
    let mut pane_ids = HashSet::new();
    let mut tab_ids = HashSet::new();
    for tab in &file.tabs {
        if !tab_ids.insert(tab.id) {
            return Err(LayoutError::DuplicateId);
        }
        let mut stack = vec![&tab.tree];
        while let Some(node) = stack.pop() {
            match node {
                NodeLayout::Pane(p) => {
                    if !pane_ids.insert(p.id) {
                        return Err(LayoutError::DuplicateId);
                    }
                }
                NodeLayout::Split { first, second, .. } => {
                    stack.push(first);
                    stack.push(second);
                }
            }
        }
    }

    let mut restored = Vec::new();
    let mut tabs = Vec::new();
    let mut active = None;
    for tab_layout in &file.tabs {
        let tab = restore_tab(tab_layout, &mut restored).ok_or(LayoutError::InvalidAxis)?;
        if tab_layout.id == file.active_tab {
            active = Some(tab.id());
        }
        tabs.push(tab);
    }
    // 退避タブ（#1487）。ID 重複はここでも拒否する（同じ器を二重に作らない）
    let mut shelved_tabs = Vec::new();
    for entry in &file.shelved_tabs {
        if !tab_ids.insert(entry.tab.id) {
            return Err(LayoutError::DuplicateId);
        }
        let mut stack = vec![&entry.tab.tree];
        while let Some(node) = stack.pop() {
            match node {
                NodeLayout::Pane(p) => {
                    if !pane_ids.insert(p.id) {
                        return Err(LayoutError::DuplicateId);
                    }
                }
                NodeLayout::Split { first, second, .. } => {
                    stack.push(first);
                    stack.push(second);
                }
            }
        }
        let tab = restore_tab(&entry.tab, &mut restored).ok_or(LayoutError::InvalidAxis)?;
        shelved_tabs.push(tako_core::BackgroundTab::new(
            tab,
            tako_core::WindowId::from_raw(entry.origin_window),
            entry.origin_index,
        ));
    }
    // たまり場ペインの復元（FR-2.15.5 / FR-2.15.6）。由来タブ無しの旧ファイルは
    // アクティブ（無ければ先頭）タブを由来とみなしてフォールバックする
    let fallback_tab = active.unwrap_or_else(|| tabs[0].id());
    let fallback_title = tabs
        .iter()
        .find(|t| t.id() == fallback_tab)
        .map(|t| t.title().to_string())
        .unwrap_or_default();
    let mut bg_panes = Vec::new();
    for p in &file.backgrounded {
        if !pane_ids.insert(p.id) {
            return Err(LayoutError::DuplicateId);
        }
        let mut pane = Pane::restore(
            p.id,
            parse_origin(&p.origin),
            p.title.clone(),
            parse_title_source(&p.title_source),
            p.role.clone(),
            p.limit_autoresume,
        );
        pane.set_spawned_by(p.spawned_by.map(PaneId::from_raw));
        // #1710: 告知の記憶を戻す（再起動後も前日の告知をその時刻から解く）
        pane.set_limit_seen(p.limit_seen.as_ref().map(LimitSeenLayout::restore));
        // #1996: 順番待ちの優先度の既定を戻す
        pane.set_queue_priority(p.queue_priority);
        restored.push(RestoredPane {
            pane: p.id,
            session: p.session.clone(),
            cwd: p.cwd.clone(),
            claude_session_id: p.claude_session_id.clone(),
            agent_resume: p.agent_resume.clone(),
            logged_history: p.logged_history,
            preview: p.preview.clone(),
            webview: p.webview.clone(),
            ssh: p.ssh.clone(),
        });
        let origin_tab = p.origin_tab.map(TabId::from_raw).unwrap_or(fallback_tab);
        let origin_title = p
            .origin_tab_title
            .clone()
            .unwrap_or_else(|| fallback_title.clone());
        bg_panes.push(BackgroundPane::from_pane(pane, origin_tab, origin_title));
    }

    let active = active.unwrap_or(tabs[0].id());
    // 複数ウィンドウの復元（Issue #339）。保存が無ければ全タブ 1 ウィンドウ。
    // 壊れた割当（存在しないタブ・二重割当）は tako-core 側が安全に読み飛ばす
    let ws = if file.windows.is_empty() {
        Workspace::restore_with_shelved(tabs, active, bg_panes, shelved_tabs)
    } else {
        Workspace::restore_with_windows(
            tabs,
            active,
            bg_panes,
            shelved_tabs,
            file.windows
                .iter()
                .map(|w| {
                    (
                        w.id,
                        w.tabs.iter().map(|t| TabId::from_raw(*t)).collect(),
                        TabId::from_raw(w.active_tab),
                    )
                })
                .collect(),
        )
    }
    .ok_or(LayoutError::Workspace)?;
    Ok((ws, restored))
}

/// タブ 1 枚を保存形から戻す（表示中のタブと退避タブ #1487 の共通経路。
/// `capture_tab` と 1:1 なので、片方だけ属性が落ちることがない）
fn restore_tab(tab_layout: &TabLayout, restored: &mut Vec<RestoredPane>) -> Option<Tab> {
    let (root, focused) = restore_node(&tab_layout.tree, tab_layout.focused, restored)?;
    let tree = PaneTree::from_root(root, focused);
    let pinned: Vec<PathBuf> = {
        let mut seen = std::collections::HashSet::new();
        tab_layout
            .pinned_folders
            .iter()
            .map(PathBuf::from)
            .filter_map(|p| {
                // 解決は境界（B26）を通す（復元後もタブへ保存される値。#970）
                let canon = tako_core::platform::path::canonicalize_or_self(&p);
                if !canon.is_dir() || !seen.insert(canon.clone()) {
                    return None;
                }
                Some(canon)
            })
            .collect()
    };
    // リモートは**ローカル FS の存在検査を通さない**（`is_dir()` に掛けると必ず
    // 消える）。到達できるかは開いたあとにツリーが取りに行き、失敗は行として出る
    let remote_folders: Vec<tako_core::remote_fs::RemoteFolder> = {
        let mut seen = std::collections::HashSet::new();
        tab_layout
            .remote_folders
            .iter()
            .filter(|r| !r.host.trim().is_empty() && !r.path.trim().is_empty())
            .map(|r| {
                tako_core::remote_fs::RemoteFolder::new(
                    tako_core::remote_fs::RemoteRef::new(r.host.clone(), r.path.clone()),
                    // #1041: 経路を持たない旧ファイルは `auto`（従来の並び）
                    tako_core::remote_fs::RemoteOrigin::parse(&r.origin),
                )
            })
            .filter(|f| seen.insert(f.remote.clone()))
            .collect()
    };
    let mut tab = Tab::restore(
        tab_layout.id,
        tab_layout.title.clone(),
        parse_title_source(&tab_layout.title_source),
        tree,
        pinned,
        remote_folders,
    );
    if !tako_core::master_tab::legacy() {
        if let Some(released) = release_legacy_master_title(&mut tab, &profile_initial_title) {
            crate::diag::persist_log(&format!(
                "[tab-title] tab={} 旧版が付けた役割名の手動名を解除 profile={} project_name={}（#2120）",
                tab.id().as_u64(),
                released.profile,
                if released.renamed { "applied" } else { "none" },
            ));
        }
        // solo のペインの cwd は layout が持っている（復元したペインの記録から引く）
        let solo_initial_title = |pane: PaneId| {
            restored
                .iter()
                .find(|r| r.pane == pane.as_u64())
                .and_then(|r| r.cwd.as_deref())
                .and_then(|cwd| tako_core::master_tab::solo_initial_title(Path::new(cwd)))
        };
        if let Some(renamed) = release_legacy_solo_title(&mut tab, &solo_initial_title) {
            crate::diag::persist_log(&format!(
                "[tab-title] tab={} 旧版が付けた solo の手動名を解除 project_name={}（#2127）",
                tab.id().as_u64(),
                if renamed { "applied" } else { "none" },
            ));
        }
    }
    Some(tab)
}

/// 旧版の tako が `tako solo` の起動で付けた**役割名の手動名**を外す（#2127）。
///
/// #2127 以前の `tako solo` は、タブ名を `solo` / `solo-<名前>` の手動名で付けていたので、
/// solo の `tako_rename_tab(source: "auto")` が全部弾かれた。判定は master の
/// [`release_legacy_master_title`] と同じ形で、解除の対象は 3 つが揃うタブだけ:
///
/// 1. 手動名である
/// 2. 名前が、タブにいる solo のペインの role から組み立てた旧い名前と一致する
///    （[`tako_core::master_tab::is_legacy_solo_title`]。`solo:fast` のペインなら `solo-fast`）
/// 3. 2 の solo のペインがいる（solo のいないタブの `solo` は対象外）
///
/// 外したあとは solo の作業フォルダ（`initial_title_of` が solo のペインから引く）の
/// リポジトリ名を自動名で付ける。引けなければ名前は残して手動だけを外す（solo が次に
/// 付け直せる）。戻りは「付け直したか」（解除しなかったら `None`）
pub(crate) fn release_legacy_solo_title(
    tab: &mut Tab,
    initial_title_of: &dyn Fn(PaneId) -> Option<String>,
) -> Option<bool> {
    if tab.title_source() != TitleSource::Manual {
        return None;
    }
    let title = tab.title().to_string();
    let solo = tab
        .tree()
        .panes()
        .iter()
        .find(|p| {
            p.role()
                .is_some_and(|r| tako_core::master_tab::is_legacy_solo_title(&title, r))
        })?
        .id();
    tab.clear_manual_title();
    Some(match initial_title_of(solo) {
        Some(name) => tab.set_title_auto(name),
        None => false,
    })
}

/// [`release_legacy_master_title`] が解除した内訳（persist.log へ残す）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReleasedMasterTitle {
    /// そのタブにいる master のプロファイル名
    profile: String,
    /// 管轄プロジェクトの名前へ付け直したか（汎用 master なら false = 名前は残して手動だけ外す）
    renamed: bool,
}

/// 旧版の tako が master の起動で付けた**役割名の手動名**を外す（#2120）。
///
/// #2120 以前の起動経路は、タブ名を `master` / `master-<名前>` の手動名で付けていた。
/// 手動名は自動命名より強いので、master 自身が主題でタブ名を付けようとしても
/// 全部弾かれる。解除の対象は 3 つが揃うタブだけ:
///
/// 1. 手動名である
/// 2. 名前が役割名の形（[`tako_core::master_tab::is_legacy_role_title`]）
/// 3. master のペインがいる（ただの `master` という名前 = git のブランチ名などは対象外）
///
/// **ユーザーが付けた別の名前（`tako` / `アジャイル` など）は 2 に当たらないので残る**。
/// 外したあとは管轄プロジェクトの名前を自動名で付ける（汎用 master なら名前は残して
/// 手動だけを外す = master が次に付け直せる）。
///
/// **ファイルの移行（#916 の `Step`）ではなく復元の側で直す理由**: layout.json は
/// 動いている GUI が持っていて終了まで書き戻す。CLI 側の移行（`tako master` も発火点）で
/// ファイルだけ直しても GUI の次の保存で消える。読み込みの側で直せば、GUI の
/// 再起動・`tako recover`・退避タブ（#1487）のどれもこの 1 か所を通る
pub(crate) fn release_legacy_master_title(
    tab: &mut Tab,
    initial_title_of: &dyn Fn(&str) -> Option<String>,
) -> Option<ReleasedMasterTitle> {
    if tab.title_source() != TitleSource::Manual
        || !tako_core::master_tab::is_legacy_role_title(tab.title())
    {
        return None;
    }
    let profile = tab
        .tree()
        .panes()
        .iter()
        .find_map(|p| {
            p.role()
                .and_then(tako_core::handoff::master_profile_of_role)
        })?
        .to_string();
    tab.clear_manual_title();
    let renamed = match initial_title_of(&profile) {
        Some(title) => tab.set_title_auto(title),
        None => false,
    };
    Some(ReleasedMasterTitle { profile, renamed })
}

/// プロファイルの管轄プロジェクトから master のタブの初期名を引く（#2120。読めなければ `None`）
fn profile_initial_title(profile: &str) -> Option<String> {
    let profile = crate::orchestrator::Profile::load(profile).ok()?;
    tako_core::master_tab::initial_title(profile.projects.as_deref().unwrap_or_default())
}

/// ノードを PaneNode へ写す。戻りの PaneId は「focused 指定に一致した葉」（無ければ先頭葉）
fn restore_node(
    node: &NodeLayout,
    focused: u64,
    restored: &mut Vec<RestoredPane>,
) -> Option<(PaneNode, PaneId)> {
    match node {
        NodeLayout::Pane(p) => {
            let mut pane = Pane::restore(
                p.id,
                parse_origin(&p.origin),
                p.title.clone(),
                parse_title_source(&p.title_source),
                p.role.clone(),
                p.limit_autoresume,
            );
            // #1946: spawn 元を戻す（親 master ごとのまとまりを再起動で崩さない）
            pane.set_spawned_by(p.spawned_by.map(PaneId::from_raw));
            // #1710: 告知の記憶を戻す（再起動後も前日の告知をその時刻から解く）
            pane.set_limit_seen(p.limit_seen.as_ref().map(LimitSeenLayout::restore));
            // #1996: 順番待ちの優先度の既定を戻す
            pane.set_queue_priority(p.queue_priority);
            let id = pane.id();
            restored.push(RestoredPane {
                pane: p.id,
                session: p.session.clone(),
                cwd: p.cwd.clone(),
                claude_session_id: p.claude_session_id.clone(),
                agent_resume: p.agent_resume.clone(),
                logged_history: p.logged_history,
                preview: p.preview.clone(),
                webview: p.webview.clone(),
                ssh: p.ssh.clone(),
            });
            Some((PaneNode::Leaf(pane), id))
        }
        NodeLayout::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let axis = match axis.as_str() {
                "x" => tako_core::SplitAxis::Horizontal,
                "y" => tako_core::SplitAxis::Vertical,
                _ => return None,
            };
            let (first_node, first_focus) = restore_node(first, focused, restored)?;
            let (second_node, second_focus) = restore_node(second, focused, restored)?;
            // focused の葉を含む側を返す（どちらにも無ければ first 側の先頭）
            let focus = if second_focus.as_u64() == focused {
                second_focus
            } else {
                first_focus
            };
            Some((
                PaneNode::Split {
                    axis,
                    ratio: *ratio,
                    first: Box::new(first_node),
                    second: Box::new(second_node),
                },
                focus,
            ))
        }
    }
}

fn title_source_str(source: TitleSource) -> &'static str {
    match source {
        TitleSource::Default => "default",
        TitleSource::Auto => "auto",
        TitleSource::Manual => "manual",
    }
}

fn parse_title_source(s: &str) -> TitleSource {
    match s {
        "auto" => TitleSource::Auto,
        "manual" => TitleSource::Manual,
        _ => TitleSource::Default,
    }
}

fn origin_str(origin: PaneOrigin) -> &'static str {
    match origin {
        PaneOrigin::User => "user",
        PaneOrigin::Cli => "cli",
        PaneOrigin::Mcp => "mcp",
        PaneOrigin::Suggestion => "suggestion",
    }
}

fn parse_origin(s: &str) -> PaneOrigin {
    match s {
        "cli" => PaneOrigin::Cli,
        "mcp" => PaneOrigin::Mcp,
        "suggestion" => PaneOrigin::Suggestion,
        _ => PaneOrigin::User,
    }
}

/// レイアウトファイルのパス（`<data_dir>/layout.json`）
pub fn layout_path() -> Option<PathBuf> {
    tako_core::paths::data_dir().map(|d| d.join("layout.json"))
}

/// 読み込み。不在・破損は None（理由が要らない呼び出し向け。窓ジオメトリ復元等）
pub fn load() -> Option<LayoutFile> {
    try_load().ok()
}

/// 読み込み（理由付き）。不在と破損を区別できるので、起動時の復元は
/// こちらを使って失敗理由をログに残す（Issue #30）
pub fn try_load() -> Result<LayoutFile, LayoutError> {
    // 文は置き場の口の共通の印（#2365）。この理由は persist.log と `tako persist` の診断
    // （日本語の枠）にだけ出るので日本語のまま
    let path = layout_path().ok_or_else(|| {
        LayoutError::Io(format!(
            "{}（HOME 未設定等）",
            crate::config_io::DataDirUnresolved
        ))
    })?;
    load_file(&path)
}

/// 任意パスのレイアウトファイルを読む（`tako recover` のバックアップ世代表示・
/// 復元前検証に使う。#177）。通常の起動復元は [`try_load`] を使うこと
pub fn load_file(path: &Path) -> Result<LayoutFile, LayoutError> {
    let json = std::fs::read_to_string(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            LayoutError::NotFound
        } else {
            LayoutError::Io(e.to_string())
        }
    })?;
    // 理由は種類と位置だけ（serde の素の文言は読んだ値 = タブ名やパスを含み、復元失敗の行は
    // persist.log とテレメトリへ出る。#1824）。型で持つのは `tako recover` の行が表示言語で組むため
    // （#2365。persist.log の `Display` は #2365 より前の `json_reason` と同じ日本語）
    serde_json::from_str(&json)
        .map_err(|e| LayoutError::Parse(tako_core::load_issue::JsonReason::located(&e)))
}

/// 書き出し（tmp + rename。settings と同方式）。
/// **何かを失う保存**は、上書き前に直前の layout.json を世代バックアップ
/// （`.bak.1`〜`.bak.3`）へ退避する（#177: tmux クライアント強奪で PTY が一斉死亡した
/// 直後の自動保存が「正常だった構成」を上書き破壊し、復元不能になった。
/// #770: タブ close で失った構成も戻せるようにする）。
/// 空のレイアウト（タブ 0 個 / ペイン 0 個）は復元不能な上書きにしかならないため
/// 保存自体を拒否する（#381: どのような異常経路でも既存の良品を空で潰さない防御線。
/// restore 側の `LayoutError::Empty` 拒否と対の二重防御）
pub fn save(layout: &LayoutFile) -> io::Result<PathBuf> {
    if is_empty_layout(layout) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "空のレイアウト（タブ / ペイン 0 個）は保存しない（既存の layout.json を保護）",
        ));
    }
    let path = layout_path().ok_or_else(|| crate::config_io::DataDirUnresolved.io_error())?;
    backup_if_lossy(&path, layout, BACKUP_MIN_INTERVAL);
    save_to(&path, layout)?;
    Ok(path)
}

/// 復元に成功した直後のレイアウトを「良品スナップショット」（`layout.json.good`）として
/// 保全する（#381: 縮退保存の連鎖やゾンビ保存で `.bak.1`〜`.bak.3` が汚染されても、
/// 「最後に実際へ復元できた構成」が必ず 1 世代残ることを保証する）。
/// 失敗しても起動は止めない（best-effort）
pub fn snapshot_good() {
    let Some(path) = layout_path() else {
        return;
    };
    if !path.exists() {
        return;
    }
    let good = path.with_extension("json.good");
    if let Err(e) = std::fs::copy(&path, &good) {
        eprintln!("warning: 良品スナップショット（layout.json.good）の作成に失敗: {e}");
    }
}

/// 起動時の復元が不在以外の理由で失敗したときの後始末（GUI の main の 1 か所が呼ぶ）。
/// layout.json を [`stash_unrestorable`] で退避し、persist.log / テレメトリへ出す 1 行を返す
pub fn stash_after_failed_restore(e: &LayoutError) -> String {
    let stashed = layout_path().and_then(|p| stash_unrestorable(&p));
    restore_failed_message(e, stashed.as_ref())
}

/// [`stash_unrestorable`] が今回の中身を残した場所
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stashed {
    pub path: PathBuf,
    /// 退避が上限に達していたので最も古い中身（2 本目）を押し出したか
    pub evicted: bool,
}

/// 復元に使えなかった layout.json を退避して表から外す（#1824）。
///
/// 以前は `layout.json.corrupt` へ rename していたので、壊れた layout を開くたびに前回の
/// `.corrupt` を上書きして消していた。起動時の移行（`migrations::ensure_migrated`）が先に
/// 番号付きの退避へ写していたので中身は残っていたが、それは呼び出し順に頼った保全だった。
/// ここは自分で退避の口（`migration::quarantine_unreadable`）を通すので、移行を先に
/// 通らない呼び順でも残る:
///
/// 1. 中身を番号付きの退避（`layout.json.unreadable[.<n>].bak`）へ写す。同じ中身の退避が
///    既にあれば写さない（壊れたまま何度起動しても本数が増えない）
/// 2. 1 が写せない（UTF-8 でない・権限で読めない・空きはあるのに書けない）中身は、**バイトのまま**
///    退避へ移す（`migration::quarantine_raw`。recent.json / remote/shortcuts.json の読み手と同じ
///    1 実装 = #2231。満杯なら 1 本目を残して 2 本目を押し出す）。捨てると次の保存
///    （tmp → rename）がその中身を消す
/// 3. 残せたら layout.json を表から外す（従来の rename と同じく、次の起動で同じ破損を読み直さない）
///
/// どれも残せなければ何もしない（layout.json はそのまま = 消える経路を作らない）
pub fn stash_unrestorable(path: &Path) -> Option<Stashed> {
    if crate::data_files::legacy() {
        let dest = path.with_extension("json.corrupt");
        return std::fs::rename(path, &dest).ok().map(|()| Stashed {
            path: dest,
            evicted: false,
        });
    }
    if let Some(q) = tako_core::migration::quarantine_unreadable(path, &tako_core::migration::FsIo)
    {
        if let Err(e) = std::fs::remove_file(path) {
            eprintln!(
                "warning: 退避した layout.json を外せない（次の起動でも同じ中身を読む）: {e}"
            );
        }
        return Some(Stashed {
            path: q.path,
            evicted: q.evicted,
        });
    }
    tako_core::migration::quarantine_raw(path).map(|q| Stashed {
        path: q.path,
        evicted: q.evicted,
    })
}

/// 復元失敗の 1 行（persist.log と、有効ならテレメトリへも出る）。
/// **退避先はファイル名だけ**を載せる（テレメトリへホームのパスを送らない）
pub fn restore_failed_message(e: &LayoutError, stashed: Option<&Stashed>) -> String {
    let Some(stashed) = stashed else {
        return format!("復元失敗: {e}");
    };
    let name = stashed
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let evicted = if stashed.evicted {
        format!("・{}", tako_core::migration::eviction_note())
    } else {
        String::new()
    };
    format!("復元失敗: {e}（{name} へ退避{evicted}）")
}

/// 縮退保存とみなすしきい値: 直前 4 ペイン以上から半分未満へ減る保存。
/// 1〜3 ペインの増減は日常操作（ペインを閉じる）なので対象外
fn is_degraded_shrink(prev: usize, next: usize) -> bool {
    prev >= 4 && next < prev.div_ceil(2)
}

/// バックエンドセッション（実行中プロセスの器）を持つペインが消える保存か（#770）。
///
/// ペイン数の減り方だけを見る [`is_degraded_shrink`] では、タブ 1 枚（3 ペイン）の
/// close が素通りしていた。close は 1 ペインずつ届くため、12→11→10 のどの段階も
/// 「半減」にならず、実機では **16 日間 1 度も世代が残らなかった**（#770 の実測）。
/// 失うのがセッション = 再現できない実行中プロセスなので、ここを回転の基準にする。
///
/// バックグラウンドへの退避（たまり場）は `sessions()` が退避分も数えるため喪失にならない。
/// プレビューペインだけを閉じる操作も（セッションを持たないので）対象外。
fn loses_backend_session(prev: &LayoutFile, next: &LayoutFile) -> bool {
    let kept: HashSet<&str> = next.sessions().into_iter().collect();
    prev.sessions().iter().any(|s| !kept.contains(s))
}

/// 保存を拒否すべき空レイアウトか（#381: 空での上書きは復元不能に直結する）
fn is_empty_layout(layout: &LayoutFile) -> bool {
    layout.tabs.is_empty() || layout.pane_count() == 0
}

/// 縮退の連鎖（Exited が 1 ペインずつ届き 16→15→…→3 と段階保存される）で
/// 健全世代が bak から押し出されないよう、bak.1 がこの秒数より新しい間は回転させない
const BACKUP_MIN_INTERVAL: Duration = Duration::from_secs(600);

/// 何かを失う保存の前に、直前の layout.json を `.bak.1`〜`.bak.3` へ退避する。
/// バックアップ失敗で保存自体は止めない（保存できない方が復元不能に直結する）
fn backup_if_lossy(path: &Path, next: &LayoutFile, min_interval: Duration) {
    let Ok(prev) = load_file(path) else {
        // 不在 = 初回保存、破損 = 退避しても復旧に使えない。どちらも対象外
        return;
    };
    // 一気に半減する縮退（#177）と、セッションを 1 つでも失う保存（#770）の両方を拾う
    if !is_degraded_shrink(prev.pane_count(), next.pane_count())
        && !loses_backend_session(&prev, next)
    {
        return;
    }
    let bak1 = crate::config_io::backup_path(path, 1);
    let bak1_fresh = std::fs::metadata(&bak1)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < min_interval);
    if bak1_fresh {
        return;
    }
    if let Err(e) = crate::config_io::rotate_backups(path) {
        eprintln!("warning: layout.json の喪失前バックアップに失敗: {e}");
    }
}

/// 世代バックアップを回さずに `path` へ書く（固有の tmp + `sync_all` + rename。#3046）。`tako recover --apply` が
/// 合流した layout を書く口（#1858）。復旧は「世代を layout.json へ戻す」操作なので、
/// [`save`] の喪失前バックアップを回すと戻した先の世代を自分で押し出してしまう
pub fn write_file(path: &Path, layout: &LayoutFile) -> io::Result<()> {
    save_to(path, layout)
}

/// layout.json を丸ごと書き出す（[`save`] と [`write_file`] の本体）。書き方は共通の書き手
/// [`crate::config_io::write_data_file`] の 1 実装（#3046）: 書き込みごとに固有の tmp 名へ書いて `sync_all` し、
/// rename で置き換える。#3046 より前は固定の `layout.json.tmp` へ書いて fsync せずに rename していたので、
/// 電源断の直後に 0 バイトの layout.json が残りえた（タブとペインが復元されない）。`tako recover --apply` と
/// GUI の書き手（`layout_writer`）が重なっても tmp を共有しない。錠は取らない（GUI の中の書き手は
/// `layout_writer` の 1 本で、読んで変えて書く形ではない = 最後に書いた完全な版が残れば足りる）
fn save_to(path: &Path, layout: &LayoutFile) -> io::Result<()> {
    if path.parent().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "親ディレクトリが無い",
        ));
    }
    let json = serde_json::to_string_pretty(layout)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    crate::config_io::write_data_file(
        path,
        &json,
        crate::config_io::LegacyShape::FixedTmp,
        &crate::config_io::DataFileWrite::from_env(),
    )
    .map_err(crate::config_io::WriteError::into_os_io_error)
}

/// レイアウトファイルを消す（永続化 OFF への切替時などに使える。不在は無害）
pub fn remove() {
    if let Some(path) = layout_path() {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tako_core::SplitDirection;

    fn sample_workspace() -> Workspace {
        let root = Pane::new(PaneOrigin::User);
        let root_id = root.id();
        let mut ws = Workspace::new("1", root);
        let second = Pane::new(PaneOrigin::Cli);
        ws.active_tab_mut()
            .tree_mut()
            .split(root_id, SplitDirection::Right, second)
            .unwrap();
        ws.active_tab_mut().set_title_manual("作業");
        let tab2_pane = Pane::new(PaneOrigin::Mcp);
        ws.create_tab("2", tab2_pane);
        ws
    }

    /// #1425: 付帯情報が 1 つも無い最小構成でもキーは安定し、
    /// ペインが増えれば動く（`terminals` が空の起動直後・器なしの経路）
    #[test]
    fn issue1425_最小構成でもキーは安定しペインが増えれば動く() {
        let root = Pane::new(PaneOrigin::User);
        let root_id = root.id();
        let mut ws = Workspace::new("1", root);
        let empty = LayoutExtras::default();
        let meta = |_: PaneId| PaneMetaRef::default();
        let before = change_key(&ws, &meta, &empty);
        assert_eq!(
            before,
            change_key(&ws, &meta, &empty),
            "同じ状態でキーが揺れる"
        );

        let second = Pane::new(PaneOrigin::Cli);
        ws.active_tab_mut()
            .tree_mut()
            .split(root_id, SplitDirection::Right, second)
            .unwrap();
        assert_ne!(
            before,
            change_key(&ws, &meta, &empty),
            "ペインが増えてもキーが動かない = 新しいペインが保存されない"
        );
    }

    /// #1425: ワークスペースが同じでも UI 側の付帯情報（dock / 折りたたみ /
    /// ウィンドウのフレーム）だけが動けばキーは動く
    #[test]
    fn issue1425_付帯情報だけの変化でもキーは動く() {
        let ws = sample_workspace();
        let meta = |_: PaneId| PaneMetaRef::default();
        let base = LayoutExtras::default();
        let key = change_key(&ws, &meta, &base);

        let mut dock = base.clone();
        dock.webview_dock.push("https://example.invalid/a".into());
        assert_ne!(key, change_key(&ws, &meta, &dock), "dock の URL が載らない");

        let mut collapsed = base.clone();
        collapsed.collapsed.push(1);
        assert_ne!(
            key,
            change_key(&ws, &meta, &collapsed),
            "折りたたみが載らない"
        );

        let mut frame = base.clone();
        frame.window = Some(WindowFrame {
            x: 1.0,
            y: 2.0,
            width: 3.0,
            height: 4.0,
            state: "windowed".into(),
        });
        assert_ne!(
            key,
            change_key(&ws, &meta, &frame),
            "ウィンドウのフレームが載らない"
        );
    }

    /// #1425: プレビューだけのペイン（PTY を持たない）でも、開いた / 閉じた /
    /// モードを変えたが全部キーに出る
    #[test]
    fn issue1425_プレビューだけのペインも追える() {
        let ws = sample_workspace();
        let extras = LayoutExtras::default();
        let md = std::path::Path::new("/srv/doc.md");
        let none = change_key(&ws, &|_| PaneMetaRef::default(), &extras);
        let markdown = change_key(
            &ws,
            &|_| PaneMetaRef {
                preview: Some((md, "markdown")),
                ..PaneMetaRef::default()
            },
            &extras,
        );
        let code = change_key(
            &ws,
            &|_| PaneMetaRef {
                preview: Some((md, "code")),
                ..PaneMetaRef::default()
            },
            &extras,
        );
        assert_ne!(none, markdown, "プレビューを開いたことが載らない");
        assert_ne!(markdown, code, "プレビューのモード変更が載らない");
    }

    /// #1446: SSH ペインの再接続材料が再起動をまたいで残る。
    /// 持たないペインは JSON に出さず、旧ファイル（フィールド無し）もそのまま読める
    #[test]
    fn issue1446_ssh追跡が保存復元され旧ファイルと後方互換() {
        let root = Pane::new(PaneOrigin::User);
        let root_id = root.id();
        let mut ws = Workspace::new("1", root);
        let ssh_pane = Pane::new(PaneOrigin::Cli);
        let ssh_id = ssh_pane.id();
        ws.active_tab_mut()
            .tree_mut()
            .split(root_id, SplitDirection::Right, ssh_pane)
            .unwrap();

        // SSH のペインだけが材料を持つ（普通のシェルのペインには付かない）
        let meta = |pane: PaneId| {
            if pane == ssh_id {
                PaneMeta {
                    ssh: Some(SshPaneLayout {
                        host: "work-host".into(),
                        reconnect_line: "ssh -o ConnectTimeout=10 work-host".into(),
                    }),
                    ..PaneMeta::default()
                }
            } else {
                PaneMeta::default()
            }
        };
        let layout = capture(&ws, &meta, None);
        let json = serde_json::to_string(&layout).unwrap();
        assert_eq!(
            json.matches("reconnect_line").count(),
            1,
            "SSH のペインぶんだけ出力される: {json}"
        );

        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        let (_, restored) = restore(&back).expect("復元できる");
        let tracked: Vec<&SshPaneLayout> = restored.iter().filter_map(|r| r.ssh.as_ref()).collect();
        assert_eq!(tracked.len(), 1, "復元で引き継がれるのは 1 枚だけ");
        assert_eq!(tracked[0].host, "work-host");
        assert_eq!(
            tracked[0].reconnect_line, "ssh -o ConnectTimeout=10 work-host",
            "打ち直す 1 行が欠けると、復元したペインは繋ぎ直せない"
        );

        // 旧ファイル（`ssh` を知らない世代）は**移行なしで**そのまま読める
        let old = json.replace("\"ssh\":", "\"_ssh_unknown\":");
        assert_ne!(old, json, "置換の対象が無い（テストが何も見ていない）");
        let back: LayoutFile = serde_json::from_str(&old).expect("旧ファイルが読める");
        let (_, restored) = restore(&back).expect("復元できる");
        assert!(
            restored.iter().all(|r| r.ssh.is_none()),
            "旧ファイルは追跡なしとして読む（serde default）"
        );
    }

    /// #1710: 上限の告知の記憶（検知時刻）が再起動をまたいで残る。表のペインも退避中の
    /// ペインも同じ経路で戻り、記憶の無いペインには出さず、旧ファイル（欄無し）も読める
    #[test]
    fn issue1710_告知の記憶が保存復元され旧ファイルと後方互換() {
        use tako_core::limit_resume::{notice_digest, LimitSeen};
        let root = Pane::new(PaneOrigin::User);
        let root_id = root.id();
        let mut ws = Workspace::new("1", root);
        let worker = Pane::new(PaneOrigin::Cli);
        let worker_id = worker.id();
        ws.active_tab_mut()
            .tree_mut()
            .split(root_id, SplitDirection::Right, worker)
            .unwrap();
        let bg = Pane::new(PaneOrigin::Cli);
        let bg_id = bg.id();
        ws.active_tab_mut()
            .tree_mut()
            .split(root_id, SplitDirection::Down, bg)
            .unwrap();
        let headline = "You've hit your weekly limit · resets 7am (Asia/Tokyo)";
        let memo = LimitSeen {
            notice: notice_digest(headline),
            detected_at: 1_790_220_660,
        };
        for id in [worker_id, bg_id] {
            ws.active_tab_mut()
                .tree_mut()
                .get_mut(id)
                .unwrap()
                .set_limit_seen(Some(memo.clone()));
        }
        ws.shelve_pane(bg_id).expect("退避できる");

        let layout = capture(&ws, &|_| PaneMeta::default(), None);
        let json = serde_json::to_string(&layout).unwrap();
        assert_eq!(
            json.matches("\"limit_seen\"").count(),
            2,
            "記憶のあるペインぶんだけ出力される: {json}"
        );
        assert!(
            !json.contains("weekly limit") && !json.contains("resets 7am"),
            "告知の本文を layout.json に書いている: {json}"
        );

        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        let (restored_ws, _) = restore(&back).expect("復元できる");
        let tree = restored_ws.tabs()[0].tree();
        assert_eq!(
            tree.get(PaneId::from_raw(worker_id.as_u64()))
                .unwrap()
                .limit_seen(),
            Some(&memo),
            "表のペインの記憶が戻らない"
        );
        assert_eq!(
            tree.get(PaneId::from_raw(root_id.as_u64()))
                .unwrap()
                .limit_seen(),
            None,
            "記憶の無いペインに記憶が生えた"
        );
        assert_eq!(
            restored_ws.shelved_panes()[0].pane().limit_seen(),
            Some(&memo),
            "退避中のペインの記憶が戻らない"
        );

        // 旧ファイル（`limit_seen` を知らない世代）は**移行なしで**そのまま読める
        let old = json.replace("\"limit_seen\":", "\"_limit_seen_unknown\":");
        assert_ne!(old, json, "置換の対象が無い（テストが何も見ていない）");
        let back: LayoutFile = serde_json::from_str(&old).expect("旧ファイルが読める");
        let (restored_ws, _) = restore(&back).expect("復元できる");
        assert!(
            restored_ws
                .all_panes()
                .iter()
                .all(|p| p.limit_seen().is_none()),
            "旧ファイルは記憶なしとして読む（serde default）"
        );
    }

    /// #813: 自動復帰のオプトインが再起動をまたいで残る。
    /// 既定 OFF は JSON に出さず、旧ファイル（フィールド無し）も OFF として読める
    #[test]
    fn issue813_自動復帰フラグが保存復元され旧ファイルと後方互換() {
        let root = Pane::new(PaneOrigin::User);
        let root_id = root.id();
        let mut ws = Workspace::new("1", root);
        let second = Pane::new(PaneOrigin::Cli);
        let second_id = second.id();
        ws.active_tab_mut()
            .tree_mut()
            .split(root_id, SplitDirection::Right, second)
            .unwrap();
        // 片方だけ有効にする（全ペインに波及しないことも同時に見る）
        ws.active_tab_mut()
            .tree_mut()
            .get_mut(second_id)
            .unwrap()
            .set_limit_autoresume(true);
        // バックグラウンドのペインでも保たれる
        let bg = Pane::new(PaneOrigin::User);
        let bg_id = bg.id();
        ws.active_tab_mut()
            .tree_mut()
            .split(root_id, SplitDirection::Down, bg)
            .unwrap();
        ws.active_tab_mut()
            .tree_mut()
            .get_mut(bg_id)
            .unwrap()
            .set_limit_autoresume(true);
        ws.shelve_pane(bg_id).expect("退避できる");

        let layout = capture(&ws, &|_| PaneMeta::default(), None);
        let json = serde_json::to_string(&layout).unwrap();
        // 既定 OFF のペインはフィールドごと出さない（旧 tako でも読める JSON を保つ）
        assert_eq!(
            json.matches("limit_autoresume").count(),
            2,
            "ON のペインぶんだけ出力される: {json}"
        );

        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        let (restored_ws, _) = restore(&back).expect("復元できる");
        let tree = restored_ws.tabs()[0].tree();
        assert!(
            !tree
                .get(PaneId::from_raw(root_id.as_u64()))
                .unwrap()
                .limit_autoresume(),
            "有効にしていないペインは OFF のまま"
        );
        assert!(
            tree.get(PaneId::from_raw(second_id.as_u64()))
                .unwrap()
                .limit_autoresume(),
            "有効にしたペインは ON で戻る"
        );
        assert!(
            restored_ws.shelved_panes()[0].pane().limit_autoresume(),
            "バックグラウンドのペインでも ON で戻る"
        );

        // フィールドを持たない旧ファイルは OFF として読める
        let legacy: LayoutFile =
            serde_json::from_str(&json.replace("\"limit_autoresume\":true", "\"_x\":true"))
                .unwrap();
        let (legacy_ws, _) = restore(&legacy).expect("旧ファイルも復元できる");
        assert!(!legacy_ws.tabs()[0]
            .tree()
            .get(PaneId::from_raw(second_id.as_u64()))
            .unwrap()
            .limit_autoresume());
    }

    /// #919: リモートフォルダが再起動をまたいで残る。
    ///
    /// **ローカル FS の存在検査を通さない**のが要点: `pinned_folders` は
    /// `is_dir()` で生き残りを確かめるが、同じことをリモートのパスへやると
    /// （ローカルには存在しないので）**必ず全部消える**
    #[test]
    fn issue919_リモートフォルダが保存復元され旧ファイルと後方互換() {
        use tako_core::remote_fs::{RemoteFolder, RemoteOrigin, RemoteRef};
        let mut ws = sample_workspace();
        // `sample_workspace` は最後に create_tab するのでアクティブは 2 枚目。
        // 「開いたタブにだけ載る」ことを見たいので**先頭のタブ**を明示して使う
        let tab = ws.tabs()[0].id();
        // POSIX の相手と Windows の相手（`/C:/…`）と空白入りを混ぜる
        let win = RemoteRef::new("win", "/C:/Users/u/My Documents");
        let linux = RemoteRef::new("srv", "/srv/app");
        {
            let t = ws.get_tab_mut(tab).unwrap();
            // #1041: 経路も保存・復元される（自動検知 / 明示 open を混ぜる）
            assert!(t.add_remote_folder(RemoteFolder::auto(linux.clone())));
            assert!(t.add_remote_folder(RemoteFolder::explicit(win.clone())));
            // 同じものは重ねない
            assert!(!t.add_remote_folder(RemoteFolder::explicit(win.clone())));
        }

        let layout = capture(&ws, &|_| PaneMeta::default(), None);
        let json = serde_json::to_string(&layout).unwrap();
        // 開いていないタブでは項目ごと出さない（旧 tako でも読める JSON を保つ）
        assert_eq!(
            json.matches("remote_folders").count(),
            1,
            "リモートを持つタブのぶんだけ出力される: {json}"
        );
        // #1041: `auto` は既定なので書かない = 旧ファイルとバイト一致を保つ
        assert!(
            !json.contains(r#""origin":"auto""#),
            "既定の経路は書き出さない: {json}"
        );
        assert!(
            json.contains(r#""origin":"explicit""#),
            "明示 open は書き出す: {json}"
        );

        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        let (restored, _) = restore(&back).expect("復元できる");
        let folders = restored.tabs()[0].remote_folders();
        assert_eq!(folders.len(), 2, "{folders:?}");
        // 並び（最後に開いたものが先頭）も保たれる
        assert_eq!(folders[0].remote, win);
        assert_eq!(folders[1].remote, linux);
        // #1041: 経路も戻る（再起動してもツリーの先頭に居続ける）
        assert_eq!(folders[0].origin, RemoteOrigin::Explicit);
        assert_eq!(folders[1].origin, RemoteOrigin::Auto);
        // 空白入りの Windows パスがそのまま戻る
        assert_eq!(folders[0].remote.path, "/C:/Users/u/My Documents");
        // 他のタブへ混ざらない
        assert!(restored.tabs()[1].remote_folders().is_empty());

        // フィールドを持たない旧ファイルは「リモートなし」として読める
        let legacy: LayoutFile =
            serde_json::from_str(&json.replace("\"remote_folders\"", "\"_x\"")).unwrap();
        let (legacy_ws, _) = restore(&legacy).expect("旧ファイルも復元できる");
        assert!(legacy_ws.tabs()[0].remote_folders().is_empty());

        // #1041: `origin` を持たない旧世代のエントリは `auto`（従来の並び）として読める。
        // ここを `explicit` へ倒すと、更新後の初回起動で自動検知ぶんまで先頭へ跳ねる
        let old_gen: LayoutFile =
            serde_json::from_str(&json.replace(r#","origin":"explicit""#, ""))
                .expect("origin なしでもパースできる");
        let (old_ws, _) = restore(&old_gen).expect("復元できる");
        assert!(
            old_ws.tabs()[0]
                .remote_folders()
                .iter()
                .all(|f| f.origin == RemoteOrigin::Auto),
            "経路不明は自動扱い: {:?}",
            old_ws.tabs()[0].remote_folders()
        );

        // 壊れたエントリ（host / path が空）は落とす
        let broken: LayoutFile = serde_json::from_str(&json.replace(
            r#"{"host":"srv","path":"/srv/app"}"#,
            r#"{"host":"","path":""}"#,
        ))
        .expect("壊れたエントリでもパースできる");
        let (broken_ws, _) = restore(&broken).expect("復元できる");
        assert_eq!(
            broken_ws.tabs()[0].remote_refs(),
            std::slice::from_ref(&win),
            "空のエントリだけ落ちる"
        );
    }

    /// #2120: タブ 1 枚（ペイン 1 枚・role とタブ名の出どころを指定）を作る
    fn master_tab_fixture(
        ws: &mut Workspace,
        title: &str,
        manual: bool,
        role: Option<&str>,
    ) -> TabId {
        let mut pane = Pane::new(PaneOrigin::User);
        pane.set_role(role.map(str::to_string));
        let id = ws.create_tab(title, pane);
        let tab = ws.get_tab_mut(id).unwrap();
        if manual {
            tab.set_title_manual(title);
        } else {
            tab.set_title_auto(title);
        }
        id
    }

    /// #2120 受け入れ条件 4: 旧版が付けた「master」の手動名だけが外れ、別の手動名は残る
    #[test]
    fn issue2120_旧い役割名の手動名だけを解除する() {
        let resolver = |profile: &str| (profile == "takodev").then(|| "tako".to_string());
        let mut ws = Workspace::new("1", Pane::new(PaneOrigin::User));
        let generic = master_tab_fixture(&mut ws, "master", true, Some("orchestrator-master"));
        let dedicated = master_tab_fixture(
            &mut ws,
            "master-takodev",
            true,
            Some("orchestrator-master:takodev"),
        );
        // ユーザー（または応急で master）が手で付けた名前
        let users = master_tab_fixture(
            &mut ws,
            "アジャイル",
            true,
            Some("orchestrator-master:campus"),
        );
        // master のいないタブの「master」（git のブランチ名など）は触らない
        let branch = master_tab_fixture(&mut ws, "master", true, None);
        // worker / solo のタブも触らない
        let solo = master_tab_fixture(&mut ws, "master", true, Some("solo"));
        // 既に自動名なら解除するものが無い
        let auto = master_tab_fixture(&mut ws, "master", false, Some("orchestrator-master"));

        let mut released = Vec::new();
        for id in [generic, dedicated, users, branch, solo, auto] {
            let tab = ws.get_tab_mut(id).unwrap();
            released.push(release_legacy_master_title(tab, &resolver));
        }
        assert_eq!(
            released,
            vec![
                Some(ReleasedMasterTitle {
                    profile: "default".into(),
                    renamed: false
                }),
                Some(ReleasedMasterTitle {
                    profile: "takodev".into(),
                    renamed: true
                }),
                None,
                None,
                None,
                None,
            ]
        );
        let state = |id: TabId| {
            let t = ws.get_tab(id).unwrap();
            (t.title().to_string(), t.title_source())
        };
        // 汎用 master: 名前は残して手動だけ外す（master が次に付け直せる）
        assert_eq!(state(generic), ("master".into(), TitleSource::Default));
        // 専用 master: 管轄プロジェクトの自動名
        assert_eq!(state(dedicated), ("tako".into(), TitleSource::Auto));
        assert_eq!(state(users), ("アジャイル".into(), TitleSource::Manual));
        assert_eq!(state(branch), ("master".into(), TitleSource::Manual));
        assert_eq!(state(solo), ("master".into(), TitleSource::Manual));
        assert_eq!(state(auto), ("master".into(), TitleSource::Auto));

        // 解除したあとは master の自動名が通る（以前は手動名に弾かれて `master` のまま）
        let t = ws.get_tab_mut(generic).unwrap();
        assert!(t.set_title_auto("数理モデリング"));
        // 手で付けた名前は自動名で上書きされない（受け入れ条件 3）
        let t = ws.get_tab_mut(users).unwrap();
        assert!(!t.set_title_auto("campus"));
        assert_eq!(t.title(), "アジャイル");
    }

    /// #2120 受け入れ条件 4（ファイル経由）: 旧形式の layout.json を読ませると、
    /// 復元の時点で「master」の手動名が外れ、別の手動名は残る
    #[test]
    fn issue2120_旧形式のlayoutを復元すると役割名の手動名が外れる() {
        if tako_core::master_tab::legacy() {
            return; // A/B の旧挙動で回しているときは対象外
        }
        let mut ws = Workspace::new("1", Pane::new(PaneOrigin::User));
        let generic = master_tab_fixture(&mut ws, "master", true, Some("orchestrator-master"));
        let users = master_tab_fixture(&mut ws, "my-site", true, Some("orchestrator-master:x2120"));
        let branch = master_tab_fixture(&mut ws, "master", true, None);
        let json = serde_json::to_string(&capture(&ws, &|_| PaneMeta::default(), None)).unwrap();
        // 旧版が書いた形そのもの（手動名の「master」が入っている）
        assert!(
            json.contains(r#""title":"master","title_source":"manual""#),
            "{json}"
        );

        let file: LayoutFile = serde_json::from_str(&json).unwrap();
        let (restored, _) = restore(&file).expect("復元できる");
        let by_id = |id: TabId| {
            let t = restored.get_tab(id).expect("同じ ID で戻る");
            (t.title().to_string(), t.title_source())
        };
        assert_eq!(by_id(generic), ("master".into(), TitleSource::Default));
        assert_eq!(by_id(users), ("my-site".into(), TitleSource::Manual));
        assert_eq!(by_id(branch), ("master".into(), TitleSource::Manual));
    }

    /// #2127: 旧版の `tako solo` が付けた「solo」の手動名だけが外れ、別の手動名は残る
    #[test]
    fn issue2127_旧いsoloの手動名だけを解除する() {
        let mut ws = Workspace::new("1", Pane::new(PaneOrigin::User));
        let plain = master_tab_fixture(&mut ws, "solo", true, Some("solo"));
        // 再起動で tmux の env から戻した語彙 + 名前付きのプロファイル
        let named = master_tab_fixture(&mut ws, "solo-fast", true, Some("orchestrator-solo:fast"));
        // role と名前が合わない（`tako solo` のペインに `solo-fast`）= 旧版の起動ではない
        let mismatch = master_tab_fixture(&mut ws, "solo-fast", true, Some("solo"));
        // ユーザーが solo のタブへ手で付けた名前
        let users = master_tab_fixture(&mut ws, "レポート", true, Some("solo"));
        // solo のいないタブの「solo」/ master のタブの「solo」は触らない
        let no_role = master_tab_fixture(&mut ws, "solo", true, None);
        let master = master_tab_fixture(&mut ws, "solo", true, Some("orchestrator-master"));
        // 既に自動名なら解除するものが無い
        let auto = master_tab_fixture(&mut ws, "solo", false, Some("solo"));
        // solo のペイン → 作業フォルダのリポジトリ名（`tako solo` のペインだけ引ける想定）
        let plain_pane = ws.get_tab(plain).unwrap().tree().panes()[0].id();
        let resolver = move |pane: PaneId| (pane == plain_pane).then(|| "my-app".to_string());

        let mut released = Vec::new();
        for id in [plain, named, mismatch, users, no_role, master, auto] {
            let tab = ws.get_tab_mut(id).unwrap();
            released.push(release_legacy_solo_title(tab, &resolver));
        }
        assert_eq!(
            released,
            vec![Some(true), Some(false), None, None, None, None, None]
        );
        let state = |id: TabId| {
            let t = ws.get_tab(id).unwrap();
            (t.title().to_string(), t.title_source())
        };
        // 作業フォルダが引ければそのリポジトリ名の自動名
        assert_eq!(state(plain), ("my-app".into(), TitleSource::Auto));
        // 引けなければ名前は残して手動だけ外す（solo が次に付け直せる）
        assert_eq!(state(named), ("solo-fast".into(), TitleSource::Default));
        assert_eq!(state(mismatch), ("solo-fast".into(), TitleSource::Manual));
        assert_eq!(state(users), ("レポート".into(), TitleSource::Manual));
        assert_eq!(state(no_role), ("solo".into(), TitleSource::Manual));
        assert_eq!(state(master), ("solo".into(), TitleSource::Manual));
        assert_eq!(state(auto), ("solo".into(), TitleSource::Auto));

        // 解除したあとは solo の自動名が通る（以前は手動名に弾かれて `solo` のまま）
        let t = ws.get_tab_mut(named).unwrap();
        assert!(t.set_title_auto("CI修正"));
        // 手で付けた名前は自動名で上書きされない
        let t = ws.get_tab_mut(users).unwrap();
        assert!(!t.set_title_auto("my-app"));
        assert_eq!(t.title(), "レポート");
    }

    /// #2127（ファイル経由）: 旧形式の layout.json を読ませると、復元の時点で「solo」の
    /// 手動名が外れて solo の作業フォルダのリポジトリ名になり、ユーザーの手動名と
    /// master の側（#2120）はそれぞれの規則のまま
    #[test]
    fn issue2127_旧形式のlayoutを復元するとsoloの手動名が外れる() {
        if tako_core::master_tab::legacy() {
            return; // A/B の旧挙動で回しているときは対象外
        }
        let base = std::env::temp_dir().join(format!("tako-layout-2127-{}", std::process::id()));
        let repo = base.join("s2127-app");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("docs")).unwrap();
        let mut ws = Workspace::new("1", Pane::new(PaneOrigin::User));
        let solo = master_tab_fixture(&mut ws, "solo", true, Some("solo"));
        let users = master_tab_fixture(&mut ws, "自分の名前", true, Some("solo:fast"));
        let master = master_tab_fixture(&mut ws, "master", true, Some("orchestrator-master"));
        let solo_pane = ws.get_tab(solo).unwrap().tree().panes()[0].id();
        let cwd = repo.join("docs").display().to_string();
        let meta = |pane: PaneId| PaneMeta {
            cwd: (pane == solo_pane).then(|| cwd.clone()),
            ..PaneMeta::default()
        };
        let json = serde_json::to_string(&capture(&ws, &meta, None)).unwrap();
        // 旧版が書いた形そのもの（手動名の「solo」が入っている）
        assert!(
            json.contains(r#""title":"solo","title_source":"manual""#),
            "{json}"
        );

        let file: LayoutFile = serde_json::from_str(&json).unwrap();
        let (restored, _) = restore(&file).expect("復元できる");
        let _ = std::fs::remove_dir_all(&base);
        let by_id = |id: TabId| {
            let t = restored.get_tab(id).expect("同じ ID で戻る");
            (t.title().to_string(), t.title_source())
        };
        assert_eq!(by_id(solo), ("s2127-app".into(), TitleSource::Auto));
        assert_eq!(by_id(users), ("自分の名前".into(), TitleSource::Manual));
        assert_eq!(by_id(master), ("master".into(), TitleSource::Default));
    }

    #[test]
    fn キャプチャと復元が往復しidが保たれる() {
        let ws = sample_workspace();
        let active = ws.active_tab_id().as_u64();
        let pane_ids: Vec<u64> = ws
            .tabs()
            .iter()
            .flat_map(|t| t.tree().panes().into_iter().map(|p| p.id().as_u64()))
            .collect();
        let frame = WindowFrame {
            x: 10.0,
            y: 20.0,
            width: 1280.0,
            height: 800.0,
            state: "fullscreen".into(),
        };
        let layout = capture(
            &ws,
            &|pane| PaneMeta {
                session: Some(format!("tako-s{}", pane.as_u64())),
                cwd: Some("/tmp".into()),
                claude_session_id: Some(format!("claude-session-{}", pane.as_u64())),
                agent_resume: None,
                logged_history: None,
                preview: Some(PreviewLayout {
                    path: format!("/tmp/p{}.md", pane.as_u64()),
                    mode: "markdown".into(),
                }),
                webview: Some(format!("http://localhost:300{}", pane.as_u64())),
                ssh: None,
            },
            Some(frame.clone()),
        );

        // serde 往復（ウィンドウフレーム込み）
        let json = serde_json::to_string(&layout).unwrap();
        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, layout);
        assert_eq!(back.window, Some(frame));
        // ウィンドウフレームの無い旧ファイルも読める（後方互換）
        let legacy: LayoutFile =
            serde_json::from_str(&json.replace(",\"window\":{", ",\"_window\":{")).unwrap();
        assert_eq!(legacy.window, None);

        let (restored_ws, restored) = restore(&back).expect("復元できる");
        assert_eq!(restored_ws.active_tab_id().as_u64(), active);
        assert_eq!(restored_ws.tabs().len(), 2);
        assert_eq!(restored_ws.tabs()[0].title(), "作業");
        assert_eq!(restored_ws.tabs()[0].title_source(), TitleSource::Manual);
        let restored_ids: Vec<u64> = restored_ws
            .tabs()
            .iter()
            .flat_map(|t| t.tree().panes().into_iter().map(|p| p.id().as_u64()))
            .collect();
        assert_eq!(restored_ids, pane_ids);
        // spawn 指示はペイン数ぶん、セッション名と cwd を運ぶ
        assert_eq!(restored.len(), 3);
        assert!(restored
            .iter()
            .all(|r| r.session.as_deref() == Some(format!("tako-s{}", r.pane).as_str())));
        assert!(restored.iter().all(|r| r.claude_session_id.as_deref()
            == Some(format!("claude-session-{}", r.pane).as_str())));
        // プレビュー情報（FR-3.2）も往復する
        assert!(restored.iter().all(|r| r
            .preview
            .as_ref()
            .is_some_and(|p| p.mode == "markdown" && p.path == format!("/tmp/p{}.md", r.pane))));
        // Web ビュー URL（FR-3.8 / #155）も往復する
        assert!(restored
            .iter()
            .all(|r| r.webview.as_deref()
                == Some(format!("http://localhost:300{}", r.pane).as_str())));
        // フォーカスも保たれる（タブ 1 は split 後の新ペイン）
        assert_eq!(
            restored_ws.tabs()[0].tree().focused().as_u64(),
            ws.tabs()[0].tree().focused().as_u64()
        );
        // 復元後の新規採番は既存 ID と衝突しない
        let new_pane = Pane::new(PaneOrigin::User);
        assert!(new_pane.id().as_u64() > *pane_ids.iter().max().unwrap());
    }

    #[test]
    fn 退避ペインの由来タブが永続化で往復する() {
        let mut ws = sample_workspace();
        // tab1（"作業"）の root を退避（2 ペインあるのでタブは残る）
        let shelve_target = ws.tabs()[0].tree().panes()[0].id();
        let origin_tab = ws.tabs()[0].id();
        ws.shelve_pane(shelve_target).unwrap();
        let layout = capture(&ws, &|_| PaneMeta::default(), None);
        // serde 往復後も origin_tab フィールドが保たれる
        let json = serde_json::to_string(&layout).unwrap();
        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, layout);
        assert_eq!(back.backgrounded.len(), 1);
        assert_eq!(back.backgrounded[0].origin_tab, Some(origin_tab.as_u64()));
        assert_eq!(
            back.backgrounded[0].origin_tab_title.as_deref(),
            Some("作業")
        );
        // 復元後も由来タブが一致する
        let (restored_ws, _) = restore(&back).unwrap();
        assert_eq!(restored_ws.shelved_panes().len(), 1);
        let restored = &restored_ws.shelved_panes()[0];
        assert_eq!(restored.origin_tab().as_u64(), origin_tab.as_u64());
        assert_eq!(restored.origin_tab_title(), "作業");
    }

    #[test]
    fn 由来タブ無しの旧ファイルはフォールバックする() {
        // 旧フォーマット（shelved に origin_tab 無し）でも読めて、由来は
        // アクティブタブへフォールバックする（後方互換）
        let mut ws = sample_workspace();
        let shelve_target = ws.tabs()[0].tree().panes()[0].id();
        ws.shelve_pane(shelve_target).unwrap();
        let layout = capture(&ws, &|_| PaneMeta::default(), None);
        // origin_tab 系を取り除いた JSON を作る（skip_serializing_if で None は出ないので
        // 文字列から該当キーを抜くだけで旧ファイルを再現できる）
        let json = serde_json::to_string(&layout).unwrap();
        let legacy_json = json
            .replace(
                &format!(
                    "\"origin_tab\":{}",
                    layout.backgrounded[0].origin_tab.unwrap()
                ),
                "\"_ot\":0",
            )
            .replace("\"origin_tab_title\":\"作業\"", "\"_ott\":\"x\"");
        let legacy: LayoutFile = serde_json::from_str(&legacy_json).unwrap();
        assert_eq!(legacy.backgrounded[0].origin_tab, None);
        let (restored_ws, _) = restore(&legacy).unwrap();
        let active = restored_ws.active_tab_id();
        assert_eq!(restored_ws.shelved_panes()[0].origin_tab(), active);
    }

    #[test]
    fn 複数ウィンドウ配置が永続化で往復する() {
        let mut ws = sample_workspace();
        let t2 = ws.tabs()[1].id();
        let (w2, _) = ws.move_tab_to_new_window(t2).unwrap();
        let w1 = ws.window_of_tab(ws.tabs()[0].id()).unwrap();
        let mut layout = capture(&ws, &|_| PaneMeta::default(), None);
        assert_eq!(layout.windows.len(), 2);
        // save 時に UI 層が埋めるフレームも往復する
        layout.windows[1].frame = Some(WindowFrame {
            x: 30.0,
            y: 40.0,
            width: 800.0,
            height: 500.0,
            state: "windowed".into(),
        });
        let json = serde_json::to_string(&layout).unwrap();
        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        let (restored_ws, _) = restore(&back).unwrap();
        assert_eq!(restored_ws.windows().len(), 2);
        let rt1 = restored_ws.tabs()[0].id();
        let rt2 = restored_ws.tabs()[1].id();
        assert_eq!(
            restored_ws.window_of_tab(rt1).map(|w| w.as_u64()),
            Some(w1.as_u64())
        );
        assert_eq!(
            restored_ws.window_of_tab(rt2).map(|w| w.as_u64()),
            Some(w2.as_u64())
        );
        // アクティブウィンドウ（タブ 2 を分離した w2 がアクティブ）も復元される
        assert_eq!(restored_ws.active_window_id().as_u64(), w2.as_u64());
        assert_eq!(back.windows[1].frame.as_ref().map(|f| f.width), Some(800.0));
        // 単一ウィンドウの保存は windows を省略し旧バージョンでも読める JSON になる
        let single = capture(&sample_workspace(), &|_| PaneMeta::default(), None);
        assert!(single.windows.is_empty());
        assert!(!serde_json::to_string(&single)
            .unwrap()
            .contains("\"windows\""));
    }

    #[test]
    fn 複数ウィンドウの壊れた保存値は単一ウィンドウへ縮退する() {
        let ws = sample_workspace();
        let mut layout = capture(&ws, &|_| PaneMeta::default(), None);
        // 実在しないタブだけを指すウィンドウ割当（継ぎ接ぎ・部分破損を想定)。
        // 決め打ちの 88888 は採番器しだいで実在しうるので採番器から取る（#1868 / #2239）
        let ghost_tab = tako_core::unused_id::tab().as_u64();
        layout.windows = vec![WindowLayout {
            id: 900,
            tabs: vec![ghost_tab],
            active_tab: ghost_tab,
            frame: None,
        }];
        let (restored_ws, _) = restore(&layout).unwrap();
        // 全タブがフォールバックの単一ウィンドウに属し不変条件が保たれる
        assert_eq!(restored_ws.windows().len(), 1);
        let w = restored_ws.active_window_id();
        assert!(restored_ws
            .tabs()
            .iter()
            .all(|t| restored_ws.window_of_tab(t.id()) == Some(w)));
    }

    #[test]
    fn webビューdockが永続化で往復する() {
        let ws = sample_workspace();
        let mut layout = capture(&ws, &|_| PaneMeta::default(), None);
        layout.webview_dock = vec!["http://localhost:5173".into(), "https://docs.rs".into()];
        let json = serde_json::to_string(&layout).unwrap();
        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.webview_dock, layout.webview_dock);
        // dock の無い旧ファイルも読める（後方互換）
        let legacy: LayoutFile =
            serde_json::from_str(&json.replace("\"webview_dock\":", "\"_wd\":")).unwrap();
        assert!(legacy.webview_dock.is_empty());
    }

    #[test]
    fn 壊れたレイアウトは理由付きで拒否して新規作成へ倒す() {
        // 空タブ
        assert_eq!(
            restore(&LayoutFile {
                version: LAYOUT_VERSION,
                active_tab: 1,
                tabs: vec![],
                window: None,
                backgrounded: vec![],
                collapsed: vec![],
                webview_dock: vec![],
                windows: vec![],
                shelved_tabs: Vec::new(),
            })
            .err(),
            Some(LayoutError::Empty)
        );
        // バージョン不一致
        let ws = sample_workspace();
        let mut layout = capture(&ws, &|_| PaneMeta::default(), None);
        layout.version = 99;
        assert_eq!(restore(&layout).err(), Some(LayoutError::Version(99)));
        // ペイン ID 重複
        let mut layout = capture(&ws, &|_| PaneMeta::default(), None);
        layout.version = LAYOUT_VERSION;
        let dup = layout.tabs[0].clone();
        layout.tabs.push(TabLayout {
            id: dup.id + 1000,
            ..dup
        });
        assert_eq!(restore(&layout).err(), Some(LayoutError::DuplicateId));
    }

    #[test]
    fn 保存と読み戻しが往復する() {
        let dir = std::env::temp_dir().join(format!("tako-layout-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("layout.json");
        let ws = sample_workspace();
        let layout = capture(&ws, &|_| PaneMeta::default(), None);
        save_to(&path, &layout).unwrap();
        assert_eq!(load_file(&path), Ok(layout));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 読み込み失敗は不在と破損を区別する() {
        // Issue #30: 復元が黙って空になる原因を診断できるよう、理由を型で返す
        let dir = std::env::temp_dir().join(format!("tako-layout-err-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("layout.json");
        // 不在 = NotFound（初回起動。異常ではない）
        assert_eq!(load_file(&path).err(), Some(LayoutError::NotFound));
        // 破損 = Parse（理由文字列付き）
        std::fs::write(&path, "{ こわれた json").unwrap();
        assert!(matches!(
            load_file(&path).err(),
            Some(LayoutError::Parse(_))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 折りたたみ状態が永続化で往復し旧ファイルは空になる() {
        // FR-2.16.14: capture は空、save 側が埋めた collapsed が往復する
        let ws = sample_workspace();
        let mut layout = capture(&ws, &|_| PaneMeta::default(), None);
        assert!(layout.collapsed.is_empty());
        layout.collapsed = vec![ws.active_tab_id().as_u64()];
        let json = serde_json::to_string(&layout).unwrap();
        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.collapsed, vec![ws.active_tab_id().as_u64()]);
        // collapsed フィールドの無い旧ファイルは空で読める（後方互換）
        let legacy = json.replace(
            &format!(",\"collapsed\":[{}]", ws.active_tab_id().as_u64()),
            "",
        );
        let legacy: LayoutFile = serde_json::from_str(&legacy).unwrap();
        assert!(legacy.collapsed.is_empty());
    }

    /// n 個のターミナルペイン（全て session 持ち）を 1 タブに持つ layout を組む（#177 テスト用）
    fn layout_with_panes(n: usize) -> LayoutFile {
        fn pane(id: u64) -> NodeLayout {
            NodeLayout::Pane(Box::new(PaneLayout {
                id,
                session: Some(format!("tako-s{id}")),
                title: None,
                title_source: "auto".into(),
                role: None,
                origin: "user".into(),
                cwd: None,
                claude_session_id: None,
                agent_resume: None,
                logged_history: None,
                preview: None,
                webview: None,
                origin_tab: None,
                origin_tab_title: None,
                limit_autoresume: false,
                ssh: None,
                spawned_by: None,
                limit_seen: None,
                queue_priority: None,
            }))
        }
        let mut tree = pane(1);
        for id in 2..=n as u64 {
            tree = NodeLayout::Split {
                axis: "x".into(),
                ratio: 0.5,
                first: Box::new(tree),
                second: Box::new(pane(id)),
            };
        }
        LayoutFile {
            version: LAYOUT_VERSION,
            active_tab: 1,
            tabs: vec![TabLayout {
                id: 1,
                title: "t".into(),
                title_source: "auto".into(),
                focused: 1,
                tree,
                pinned_folders: Vec::new(),
                remote_folders: Vec::new(),
            }],
            window: None,
            backgrounded: Vec::new(),
            collapsed: Vec::new(),
            webview_dock: Vec::new(),
            windows: Vec::new(),
            shelved_tabs: Vec::new(),
        }
    }

    #[test]
    fn ペイン数とセッション名を数える() {
        let mut layout = layout_with_panes(3);
        assert_eq!(layout.pane_count(), 3);
        assert_eq!(layout.sessions(), vec!["tako-s1", "tako-s2", "tako-s3"]);

        // session の無いペイン（直接 spawn・プレビュー）は sessions に載らないが数には入る
        if let NodeLayout::Split { second, .. } = &mut layout.tabs[0].tree {
            if let NodeLayout::Pane(p) = second.as_mut() {
                p.session = None;
            }
        }
        // バックグラウンドのペインは数・セッションの両方に入る
        layout.backgrounded.push(PaneLayout {
            id: 99,
            session: Some("tako-bg".into()),
            title: None,
            title_source: "auto".into(),
            role: None,
            origin: "user".into(),
            cwd: None,
            claude_session_id: None,
            agent_resume: None,
            logged_history: None,
            preview: None,
            webview: None,
            origin_tab: Some(1),
            origin_tab_title: None,
            limit_autoresume: false,
            ssh: None,
            spawned_by: None,
            limit_seen: None,
            queue_priority: None,
        });
        assert_eq!(layout.pane_count(), 4);
        assert_eq!(layout.sessions(), vec!["tako-s1", "tako-s2", "tako-bg"]);
    }

    #[test]
    fn 縮退保存の判定しきい値() {
        // 4 ペイン以上から半分未満へ減る保存だけを縮退とみなす
        assert!(is_degraded_shrink(16, 3));
        assert!(is_degraded_shrink(4, 1));
        assert!(is_degraded_shrink(5, 2)); // 2 < ceil(5/2)=3
        assert!(!is_degraded_shrink(8, 4)); // ちょうど半分は対象外
        assert!(!is_degraded_shrink(4, 2));
        assert!(!is_degraded_shrink(3, 1)); // 少ペインからの減少は日常操作
        assert!(!is_degraded_shrink(16, 20)); // 増加
        assert!(!is_degraded_shrink(16, 16)); // 不変
    }

    #[test]
    fn 空レイアウトは保存拒否の対象になる() {
        // #381: どのような異常経路でも既存の layout.json を空で潰さない防御線
        let empty = LayoutFile {
            version: LAYOUT_VERSION,
            active_tab: 1,
            tabs: vec![],
            window: None,
            backgrounded: vec![],
            collapsed: vec![],
            webview_dock: vec![],
            windows: vec![],
            shelved_tabs: Vec::new(),
        };
        assert!(is_empty_layout(&empty));
        // 正常構成（タブ + ペインあり）は保存対象
        let ws = sample_workspace();
        let layout = capture(&ws, &|_| PaneMeta::default(), None);
        assert!(!is_empty_layout(&layout));
        assert!(layout.pane_count() > 0);
    }

    #[test]
    fn 縮退保存で直前レイアウトが世代バックアップへ退避される() {
        let dir = std::env::temp_dir().join(format!("tako-layout-degrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("layout.json");
        let bak1 = crate::config_io::backup_path(&path, 1);

        // 不在（初回保存）では何もしない
        backup_if_lossy(&path, &layout_with_panes(3), Duration::ZERO);
        assert!(!bak1.exists());

        // 16 ペイン → 3 ペインの縮退保存: 直前の 16 ペイン版が .bak.1 へ退避される
        save_to(&path, &layout_with_panes(16)).unwrap();
        backup_if_lossy(&path, &layout_with_panes(3), Duration::ZERO);
        save_to(&path, &layout_with_panes(3)).unwrap();
        assert_eq!(load_file(&bak1).unwrap().pane_count(), 16);
        assert_eq!(load_file(&path).unwrap().pane_count(), 3);

        // 増加では回転しない（bak.1 は 16 ペイン版のまま）
        save_to(&path, &layout_with_panes(8)).unwrap();
        backup_if_lossy(&path, &layout_with_panes(9), Duration::ZERO);
        save_to(&path, &layout_with_panes(9)).unwrap();
        assert_eq!(load_file(&bak1).unwrap().pane_count(), 16);

        // 破損した直前ファイルは退避対象にしない（パニックもしない）
        let broken = dir.join("broken.json");
        std::fs::write(&broken, "{not json").unwrap();
        backup_if_lossy(&broken, &layout_with_panes(1), Duration::ZERO);
        assert!(!crate::config_io::backup_path(&broken, 1).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 指定したセッション名だけを持つ 1 タブのレイアウト（#770 の回転条件テスト用）。
    /// `preview_panes` はセッションを持たないプレビューペインの枚数
    fn layout_with_sessions(sessions: &[&str], preview_panes: usize) -> LayoutFile {
        fn leaf(id: u64, session: Option<&str>) -> NodeLayout {
            NodeLayout::Pane(Box::new(PaneLayout {
                id,
                session: session.map(str::to_string),
                title: None,
                title_source: "auto".into(),
                role: None,
                origin: "user".into(),
                cwd: None,
                claude_session_id: None,
                agent_resume: None,
                logged_history: None,
                preview: session.is_none().then(|| PreviewLayout {
                    path: format!("/tmp/p{id}.pdf"),
                    mode: "pdf".into(),
                }),
                webview: None,
                origin_tab: None,
                origin_tab_title: None,
                limit_autoresume: false,
                ssh: None,
                spawned_by: None,
                limit_seen: None,
                queue_priority: None,
            }))
        }
        let mut id = 1u64;
        let mut leaves: Vec<NodeLayout> = Vec::new();
        for s in sessions {
            leaves.push(leaf(id, Some(s)));
            id += 1;
        }
        for _ in 0..preview_panes {
            leaves.push(leaf(id, None));
            id += 1;
        }
        let mut tree = leaves.remove(0);
        for next in leaves {
            tree = NodeLayout::Split {
                axis: "x".into(),
                ratio: 0.5,
                first: Box::new(tree),
                second: Box::new(next),
            };
        }
        LayoutFile {
            version: LAYOUT_VERSION,
            active_tab: 1,
            tabs: vec![TabLayout {
                id: 1,
                title: "t".into(),
                title_source: "default".into(),
                focused: 1,
                tree,
                pinned_folders: vec![],
                remote_folders: vec![],
            }],
            window: None,
            backgrounded: vec![],
            collapsed: vec![],
            webview_dock: vec![],
            windows: vec![],
            shelved_tabs: Vec::new(),
        }
    }

    #[test]
    fn セッションを失う保存は半減でなくても世代バックアップされる() {
        // #770: 実機は 7 タブ 12 ペイン → 6 タブ 10 ペインで 1 度も回転せず、
        // .bak が 16 日前のまま = tako recover に使える世代が無かった
        let prev = layout_with_sessions(&["a", "b", "c", "d", "e", "f"], 6); // 12 ペイン
        let next = layout_with_sessions(&["a", "b", "c", "d"], 6); // 10 ペイン
        assert!(
            !is_degraded_shrink(prev.pane_count(), next.pane_count()),
            "12 → 10 は旧条件（半減）では検出できない"
        );
        assert!(
            loses_backend_session(&prev, &next),
            "セッション e / f を失う保存は世代を残す対象"
        );

        // タブ close は 1 ペインずつ届く。どの段階も半減にならないが、
        // セッションを失う段階は必ず回転対象になる（#770 の実測どおり）
        let p4 = layout_with_sessions(&["a", "b", "c"], 1); // 4 ペイン
        let p3 = layout_with_sessions(&["a", "b", "c"], 0); // プレビューだけ閉じた
        let p2 = layout_with_sessions(&["a", "b"], 0);
        assert!(
            !loses_backend_session(&p4, &p3),
            "プレビューペインだけを閉じる操作は喪失ではない（再現できる）"
        );
        assert!(loses_backend_session(&p3, &p2));
    }

    #[test]
    fn 増加とバックグラウンド退避は喪失とみなさない() {
        let base = layout_with_sessions(&["a", "b"], 0);
        // 増加
        assert!(!loses_backend_session(
            &base,
            &layout_with_sessions(&["a", "b", "c"], 0)
        ));
        // 不変
        assert!(!loses_backend_session(&base, &base));
        // たまり場へ退避（tree から消えても backgrounded に残る = 生きている）
        let mut shelved = layout_with_sessions(&["a"], 0);
        shelved.backgrounded.push(PaneLayout {
            id: 99,
            session: Some("b".into()),
            title: None,
            title_source: "auto".into(),
            role: None,
            origin: "user".into(),
            cwd: None,
            claude_session_id: None,
            agent_resume: None,
            logged_history: None,
            preview: None,
            webview: None,
            origin_tab: Some(1),
            origin_tab_title: None,
            limit_autoresume: false,
            ssh: None,
            spawned_by: None,
            limit_seen: None,
            queue_priority: None,
        });
        assert!(
            !loses_backend_session(&base, &shelved),
            "バックグラウンド退避はセッションを殺さないので世代を消費しない"
        );
    }

    #[test]
    fn タブcloseの1ペインずつの保存でも直前構成が世代に残る() {
        // #770 の実測を回帰として固定する。close は 1 ペインずつ届くので保存も
        // 段階的になり、どの段階も「半減」に届かない。旧条件では 4 ペイン →
        // 1 ペインまで閉じても .bak が 1 度も作られなかった
        let dir = std::env::temp_dir().join(format!("tako-layout-770-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("layout.json");
        let bak1 = crate::config_io::backup_path(&path, 1);
        let interval = Duration::from_secs(600);

        // ターミナル 3 + プレビュー 1 のタブ + 別タブのターミナル 1 相当（計 5 ペイン）
        let steps = [
            layout_with_sessions(&["a", "b", "c", "keep"], 1), // 5 ペイン（初期状態）
            layout_with_sessions(&["a", "b", "keep"], 1),      // c を close
            layout_with_sessions(&["a", "keep"], 1),           // b を close
            layout_with_sessions(&["keep"], 1),                // a を close
            layout_with_sessions(&["keep"], 0),                // プレビューも close = タブ消滅
        ];
        save_to(&path, &steps[0]).unwrap();
        for next in &steps[1..] {
            // どの段階も「4 ペイン以上から半減」にはならない
            let prev = load_file(&path).unwrap();
            assert!(
                !is_degraded_shrink(prev.pane_count(), next.pane_count()),
                "{} → {} が半減判定に掛かってしまうとこのテストの意味が無くなる",
                prev.pane_count(),
                next.pane_count()
            );
            backup_if_lossy(&path, next, interval);
            save_to(&path, next).unwrap();
        }

        let restored = load_file(&bak1).expect("喪失前の構成が .bak.1 に残っている");
        assert_eq!(
            restored.pane_count(),
            5,
            "最初にセッションを失った時点の構成（5 ペイン）が世代に残るべき"
        );
        assert_eq!(restored.sessions(), vec!["a", "b", "c", "keep"]);
        // 回転ガード（600 秒）が効いて、後続の段階で健全世代が押し出されていないこと
        assert!(
            !crate::config_io::backup_path(&path, 2).exists(),
            "連鎖する喪失で世代を食い潰してはいけない（#177 のガードを維持）"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 実機770の形12ペインから10ペインでも世代が残る() {
        // 実機は 7 タブ 12 ペイン → 6 タブ 10 ペイン。旧条件では素通りし、
        // .bak が 16 日前のままで tako recover が使えなかった
        let dir = std::env::temp_dir().join(format!("tako-layout-770b-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("layout.json");
        let bak1 = crate::config_io::backup_path(&path, 1);

        let prev = layout_with_sessions(&["s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9"], 3);
        let next = layout_with_sessions(&["s1", "s2", "s3", "s4", "s5", "s6", "s7"], 3);
        assert_eq!(prev.pane_count(), 12);
        assert_eq!(next.pane_count(), 10);
        save_to(&path, &prev).unwrap();
        backup_if_lossy(&path, &next, Duration::from_secs(600));
        save_to(&path, &next).unwrap();

        assert_eq!(
            load_file(&bak1)
                .expect("12 ペイン版が .bak.1 に残っている")
                .pane_count(),
            12
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 連鎖縮退では健全世代が押し出されない() {
        let dir = std::env::temp_dir().join(format!("tako-layout-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("layout.json");
        let bak1 = crate::config_io::backup_path(&path, 1);
        let interval = Duration::from_secs(600);

        // PTY 大量死は 16→7→3 のような段階保存になる。最初の縮退で bak.1 = 16 が
        // でき、直後（interval 内）の縮退では回転せず健全世代が保持される
        save_to(&path, &layout_with_panes(16)).unwrap();
        backup_if_lossy(&path, &layout_with_panes(7), interval);
        save_to(&path, &layout_with_panes(7)).unwrap();
        assert_eq!(load_file(&bak1).unwrap().pane_count(), 16);
        backup_if_lossy(&path, &layout_with_panes(3), interval);
        save_to(&path, &layout_with_panes(3)).unwrap();
        assert_eq!(
            load_file(&bak1).unwrap().pane_count(),
            16,
            "連鎖縮退の 2 回目で健全世代（16 ペイン）が 7 ペイン版に置き換わってはいけない"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bgプレビューペインの保存と復元() {
        // #230: プレビューペインを BG 退避した状態が layout.json 経由で round-trip する
        let root_pane = Pane::new(PaneOrigin::User);
        let root_id = root_pane.id();
        let preview_pane = Pane::new(PaneOrigin::User);
        let preview_id = preview_pane.id();
        let ws = {
            let mut w = Workspace::new("t1", root_pane);
            w.active_tab_mut()
                .tree_mut()
                .split(root_id, SplitDirection::Right, preview_pane)
                .unwrap();
            w.shelve_pane(preview_id).unwrap();
            assert!(w.is_shelved(preview_id));
            w
        };
        let layout = capture(
            &ws,
            &|pane| {
                if pane == preview_id {
                    PaneMeta {
                        preview: Some(PreviewLayout {
                            path: "/tmp/test.md".into(),
                            mode: "markdown".into(),
                        }),
                        ..Default::default()
                    }
                } else {
                    PaneMeta::default()
                }
            },
            None,
        );
        assert_eq!(layout.backgrounded.len(), 1);
        assert_eq!(
            layout.backgrounded[0].preview.as_ref().unwrap().path,
            "/tmp/test.md"
        );
        assert_eq!(
            layout.backgrounded[0].preview.as_ref().unwrap().mode,
            "markdown"
        );
        // round-trip: JSON → 復元
        let json = serde_json::to_string(&layout).unwrap();
        let file: LayoutFile = serde_json::from_str(&json).unwrap();
        let (restored_ws, restored_panes) = restore(&file).unwrap();
        assert_eq!(restored_ws.shelved_panes().len(), 1);
        let bg_restored = restored_panes.iter().find(|p| p.preview.is_some()).unwrap();
        assert_eq!(bg_restored.preview.as_ref().unwrap().path, "/tmp/test.md");
        assert_eq!(bg_restored.preview.as_ref().unwrap().mode, "markdown");
    }

    /// #1824 のテスト用の一時 dir（**本番の data dir に触れない**）
    fn stash_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tako-layout-1824-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(dir.starts_with(std::env::temp_dir()), "一時 dir の中だけ");
        dir
    }

    /// #1824: 壊れた layout.json を 2 回続けて開いても 1 回目の中身が残る。
    /// **起動時の移行（ensure_migrated）を先に通さない**呼び順で確かめる
    #[test]
    fn 壊れたlayoutを二回開いても一回目の中身が残る() {
        let dir = stash_dir("twice");
        let path = dir.join("layout.json");
        for (k, body) in ["{ \"version\": 1, \"tabs\": [ \"A\"\n", ""]
            .iter()
            .enumerate()
        {
            std::fs::write(&path, body).unwrap();
            assert!(load_file(&path).is_err());
            let stashed = stash_unrestorable(&path).expect("退避できる");
            assert_eq!(
                stashed.path,
                tako_core::migration::quarantine_slot_path(&path, k + 1)
            );
            assert!(!path.exists(), "退避したら表から外す");
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("layout.json.unreadable.bak")).unwrap(),
            "{ \"version\": 1, \"tabs\": [ \"A\"\n",
            "1 回目の中身が残る"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("layout.json.unreadable.2.bak")).unwrap(),
            ""
        );
        assert!(!dir.join("layout.json.corrupt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 同じ中身で壊れたまま何度起動しても退避の本数は増えない（表からは外す）
    #[test]
    fn 同じ中身の破損は退避を増やさない() {
        let dir = stash_dir("same");
        let path = dir.join("layout.json");
        for _ in 0..3 {
            std::fs::write(&path, "{ \"tabs\": [] }").unwrap();
            let stashed = stash_unrestorable(&path).expect("退避できる");
            assert_eq!(stashed.path, dir.join("layout.json.unreadable.bak"));
            assert!(!path.exists());
        }
        assert!(!dir.join("layout.json.unreadable.2.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 文字として読めない中身（UTF-8 でない）は写せないので、バイトのまま空きの番号へ移す
    /// （以前の `.corrupt` の rename が残していた中身を、ここで落とさない）
    #[test]
    fn utf8でない中身はバイトのまま退避する() {
        let dir = stash_dir("bytes");
        let path = dir.join("layout.json");
        std::fs::write(&path, "{}").unwrap();
        stash_unrestorable(&path).expect("1 本目");
        let bytes = [0xff_u8, 0xfe, b'{', 0x00];
        std::fs::write(&path, bytes).unwrap();
        assert!(matches!(load_file(&path), Err(LayoutError::Io(_))));
        let stashed = stash_unrestorable(&path).expect("退避できる");
        assert_eq!(stashed.path, dir.join("layout.json.unreadable.2.bak"));
        assert_eq!(std::fs::read(&stashed.path).unwrap(), bytes);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 権限で読めない layout.json も消さずに退避へ移す（次の保存の rename で上書きされない）
    #[cfg(unix)]
    #[test]
    fn 権限で読めない中身も残す() {
        use std::os::unix::fs::PermissionsExt;
        let dir = stash_dir("perm");
        let path = dir.join("layout.json");
        std::fs::write(&path, "{\"version\": 1}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&path).is_ok() {
            // root で走ると権限を落としても読める（確かめる対象が無い）
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let stashed = stash_unrestorable(&path).expect("退避できる");
        assert_eq!(stashed.path, dir.join("layout.json.unreadable.bak"));
        assert!(!path.exists());
        std::fs::set_permissions(&stashed.path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            std::fs::read_to_string(&stashed.path).unwrap(),
            "{\"version\": 1}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 退避が読めない中身で満杯でも、1 本目を残して 2 本目を押し出し、今回の中身を末尾へ移す
    /// （#2231。以前は layout.json を置いたままにしていたので、次の保存の rename が消していた）
    #[test]
    fn 満杯なら2本目を押し出して移す() {
        let dir = stash_dir("full");
        let path = dir.join("layout.json");
        let limit = tako_core::migration::QUARANTINE_LIMIT;
        for n in 1..=limit {
            std::fs::write(
                tako_core::migration::quarantine_slot_path(&path, n),
                [0xff_u8, n as u8],
            )
            .unwrap();
        }
        let bytes = [0xff_u8, 0xee];
        std::fs::write(&path, bytes).unwrap();
        let stashed = stash_unrestorable(&path).expect("押し出して移す");
        assert!(stashed.evicted);
        assert_eq!(
            stashed.path,
            tako_core::migration::quarantine_slot_path(&path, limit)
        );
        assert_eq!(std::fs::read(&stashed.path).unwrap(), bytes);
        assert_eq!(
            std::fs::read(tako_core::migration::quarantine_slot_path(&path, 1)).unwrap(),
            [0xff_u8, 1],
            "1 本目は動かさない"
        );
        assert!(!path.exists());
        assert_eq!(stash_unrestorable(&dir.join("absent.json")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// どこにも残せない（置き場へ書けない）ときは layout.json に触らない（消える経路を作らない）
    #[cfg(unix)]
    #[test]
    fn 残せないときは触らない() {
        use std::os::unix::fs::PermissionsExt;
        let dir = stash_dir("readonly");
        let path = dir.join("layout.json");
        let bytes = [0xff_u8, 0xee];
        std::fs::write(&path, bytes).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        // root で走ると権限を落としても書ける（確かめる対象が無い）
        let writable = std::fs::write(dir.join("probe"), "").is_ok();
        let stashed = (!writable).then(|| stash_unrestorable(&path));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        if let Some(stashed) = stashed {
            assert_eq!(stashed, None);
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "元のまま");
            assert!(!tako_core::migration::quarantine_path(&path).exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 復元失敗の 1 行は退避先のファイル名だけを載せる（テレメトリへホームのパスを出さない）
    #[test]
    fn 復元失敗の行はファイル名だけを載せる() {
        let e = LayoutError::Parse(tako_core::load_issue::JsonReason::Raw("EOF".into()));
        let stashed = Stashed {
            path: PathBuf::from("/private/tmp/x/layout.json.unreadable.2.bak"),
            evicted: false,
        };
        assert_eq!(
            restore_failed_message(&e, Some(&stashed)),
            "復元失敗: レイアウトファイルを解釈できない（破損）: EOF（layout.json.unreadable.2.bak へ退避）"
        );
        assert_eq!(
            restore_failed_message(&e, None),
            "復元失敗: レイアウトファイルを解釈できない（破損）: EOF"
        );
        let evicted = Stashed {
            evicted: true,
            ..stashed
        };
        assert!(
            restore_failed_message(&e, Some(&evicted)).ends_with(&format!(
                "へ退避・{}）",
                tako_core::migration::eviction_note()
            ))
        );
    }
}
