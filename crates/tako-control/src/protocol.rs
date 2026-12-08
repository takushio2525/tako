//! protocol — Layer 1 IPC / Layer 2 MCP 共通の操作プロトコル定義（FR-2.2 / FR-2.5）
//!
//! ワイヤ形式は 1 行 1 JSON の JSON-RPC 2.0 サブセット + `token` フィールド拡張:
//!
//! ```json
//! {"jsonrpc":"2.0","id":1,"token":"...","method":"split","params":{"pane":3,"direction":"down"}}
//! {"jsonrpc":"2.0","id":1,"result":{"pane":7}}
//! {"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"..."}}
//! ```
//!
//! 操作セットは FR-2.5（AI レイアウト操作セット）と 1:1。Phase 3 の MCP ツールも
//! この [`Request`] を共有し、`dispatch` 経由で同じセマンティクスを呼ぶ。

use serde::{Deserialize, Serialize};
use tako_core::{SplitAxis, SplitDirection};

pub const JSONRPC_VERSION: &str = "2.0";

/// JSON-RPC エラーコード
pub mod error_code {
    /// JSON として解釈できない
    pub const PARSE: i64 = -32700;
    /// パラメータ不正
    pub const INVALID_PARAMS: i64 = -32602;
    /// サーバー内部エラー（受け口の消失等）
    pub const INTERNAL: i64 = -32603;
    /// ドメイン操作の失敗（ペインが無い等）
    pub const OPERATION: i64 = -32000;
    /// トークン認証失敗（FR-2.3.4）
    pub const AUTH: i64 = -32001;
}

/// 分割・フォーカス移動の方向（`tako_core::SplitDirection` のワイヤ表現）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Right,
    Down,
    Left,
    Up,
}

impl Direction {
    pub fn to_core(self) -> SplitDirection {
        match self {
            Direction::Right => SplitDirection::Right,
            Direction::Down => SplitDirection::Down,
            Direction::Left => SplitDirection::Left,
            Direction::Up => SplitDirection::Up,
        }
    }
}

/// リサイズの軸（`tako_core::SplitAxis` のワイヤ表現）。x = 横幅、y = 縦幅
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    Y,
}

impl Axis {
    pub fn to_core(self) -> SplitAxis {
        match self {
            Axis::X => SplitAxis::Horizontal,
            Axis::Y => SplitAxis::Vertical,
        }
    }
}

fn default_true() -> bool {
    true
}

/// OS ウィンドウの表示状態操作（Issue #584）。dispatch は GPUI の Context を
/// 持たないため、UI 層へ「何をするか」だけを渡して実適用は UI 層に委ねる
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowStateOp {
    Minimize,
    Maximize,
    Restore,
}

impl WindowStateOp {
    pub fn as_str(self) -> &'static str {
        match self {
            WindowStateOp::Minimize => "minimize",
            WindowStateOp::Maximize => "maximize",
            WindowStateOp::Restore => "restore",
        }
    }
}

/// OS ウィンドウの位置・寸法（Issue #1442）。`WindowStateOp` と同じく、dispatch は
/// 解決済みの矩形だけを UI 層へ渡し、実適用は UI 層に委ねる。
///
/// 値は **GPUI がウィンドウ矩形として読み書きする空間**（`layout.json` の `window`
/// と同じ）。「ディスプレイ内の座標」からの変換は `tako_core::platform::window_bounds`
/// の 1 実装が済ませてあるので、ここへ来る時点で置き先を含んだ絶対座標になっている
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowGeometry {
    /// 左端
    pub x: f32,
    /// 上端
    pub y: f32,
    /// 幅
    pub width: f32,
    /// 高さ
    pub height: f32,
}

/// in-window メニューバー（Issue #657）への操作。`WindowStateOp` と同じく、
/// dispatch は「何をするか」だけを UI 層へ渡し、実適用は UI 層が行う
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuOp {
    /// 指定メニューを開く（`MenuBarSnapshot::menus` の添字）
    Open(usize),
    /// 開いているメニューを閉じる
    Close,
    /// 項目のアクションを発火する（`tako::NewTab` のようなアクション名）
    Invoke(String),
}

/// メニューバーの構成と状態のスナップショット（Issue #657）。
///
/// UI 層がメニュー定義を持つので、`UiStateHost` 経由で受け取って JSON 化する
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuBarSnapshot {
    /// この環境で in-window メニューバーを描くか（macOS は OS のメニューバーへ
    /// 載るので false。`false` のとき open / close は行えない）
    pub in_window: bool,
    /// 開いているメニュー名（`in_window == false` なら常に None）
    pub open: Option<String>,
    pub menus: Vec<MenuSnapshot>,
}

/// メニュー 1 枚（Issue #657）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuSnapshot {
    pub name: String,
    pub items: Vec<MenuItemSnapshot>,
}

/// メニュー項目 1 つ（Issue #657）。サブメニューは 1 段だけ入れ子になる
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItemSnapshot {
    Separator,
    Action {
        label: String,
        /// アクション名（`tako::NewTab`）。`MenuOp::Invoke` に渡す値
        action: String,
        /// 表示用のショートカット（`Ctrl+Shift+T`）
        shortcut: Option<String>,
    },
    Submenu {
        label: String,
        items: Vec<MenuItemSnapshot>,
    },
}

/// 右サイドバー情報パネルの内部ビュー（固定タブ 0 個方針。FR-2.16.6 で agents は
/// fleet ビューへ統合済み）。
///
/// 値の語彙は **GUI のタブ表示名（fleet / orch / git）と一致させる**（#553）。
/// AI が画面に見えている名前をそのまま指定できることが設計原則 5 の前提。
/// 旧称 `tmux` は既存スクリプト互換のため受理し続ける（`serde(alias)` + [`parse`]）が、
/// 応答・案内には出さない。
///
/// [`parse`]: PanelViewWire::parse
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelViewWire {
    /// GUI の「fleet」タブ（旧称 tmux。#553 で改称）
    #[serde(alias = "tmux")]
    Fleet,
    /// オーケストレーター中心ビュー（#217。master + ワーカーツリーの俯瞰）
    Orch,
    Git,
    /// ユーザー向けタスク（#1450 の分割 B2。人がやることの一覧 + 詳細 + 返答）
    Tasks,
    /// 言語サーバの診断（#1679。エラー・警告の一覧。行を押すとその位置へ）
    Diagnostics,
    /// 参照検索・呼び出し階層・型階層の結果（#1685。一覧 / ツリー。行を押すとその位置へ）
    References,
    /// ワークスペース横断検索（#1694。検索欄・結果の一覧。行を押すとその位置へ）
    Search,
    /// 利用制限の使い道（#2203。ログイン → プロジェクト → Issue → 会話と掘る。数値は `tako usage` と同じ）
    Usage,
    /// PC の負荷（#1995。機の状態・順番待ちの実行中と待ち・常駐の内訳。数値は `tako queue` と同じ）
    Resources,
}

impl PanelViewWire {
    /// CLI / MCP が案内する正式値（GUI のタブ表示名と 1:1。#553）
    pub const VALUES: [&'static str; 9] = [
        "fleet",
        "orch",
        "git",
        "tasks",
        "diagnostics",
        "references",
        "search",
        "usage",
        "resources",
    ];
    /// 後方互換のみで受理する旧称と現行値の対応（#553）
    pub const LEGACY_VALUES: [(&'static str, &'static str); 1] = [("tmux", "fleet")];

    pub fn as_str(self) -> &'static str {
        match self {
            PanelViewWire::Fleet => "fleet",
            PanelViewWire::Orch => "orch",
            PanelViewWire::Git => "git",
            PanelViewWire::Tasks => "tasks",
            PanelViewWire::Diagnostics => "diagnostics",
            PanelViewWire::References => "references",
            PanelViewWire::Search => "search",
            PanelViewWire::Usage => "usage",
            PanelViewWire::Resources => "resources",
        }
    }

    /// 文字列から解決する。旧称（`tmux`）も後方互換で受理する（#553）
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "fleet" | "tmux" => Some(PanelViewWire::Fleet),
            "orch" => Some(PanelViewWire::Orch),
            "git" => Some(PanelViewWire::Git),
            "tasks" => Some(PanelViewWire::Tasks),
            "diagnostics" => Some(PanelViewWire::Diagnostics),
            "references" => Some(PanelViewWire::References),
            "search" => Some(PanelViewWire::Search),
            "usage" => Some(PanelViewWire::Usage),
            "resources" => Some(PanelViewWire::Resources),
            _ => None,
        }
    }

    /// 各ビューの説明（**MCP のツール説明の正本**。#1467）。
    ///
    /// `match` なので変種を足すと**コンパイルが通らない** = 説明の追従漏れが起きない。
    /// 手書きの写しを catalog 側に作らないための土台（写しは `tasks` の追加に
    /// 追従せず、MCP からだけ存在を知れないビューになっていた）
    pub fn summary(self) -> &'static str {
        match self {
            PanelViewWire::Fleet => {
                "タブごとの全ペイン一覧 + 管理外 / kill 漏れ tmux セッションの統合ビュー"
            }
            PanelViewWire::Orch => "オーケストレーター俯瞰（master + worker のツリー）",
            PanelViewWire::Git => "git（差分・ステージ・コミット・ブランチ）",
            PanelViewWire::Tasks => "人がやること（承認待ち・レビュー・投稿）の一覧と返答",
            PanelViewWire::Diagnostics => "言語サーバの診断（エラー・警告）の一覧",
            PanelViewWire::References => "参照・呼び出し階層・型階層の結果（一覧 / ツリー）",
            PanelViewWire::Search => "ワークスペース横断検索の検索欄と結果の一覧",
            PanelViewWire::Usage => "利用制限の使い道（プロジェクト → Issue → 会話）",
            PanelViewWire::Resources => "PC の負荷（機・順番待ちの実行中と待ち・常駐の内訳）",
        }
    }

    /// CLI の possible values / MCP の inputSchema の enum が共有する受理値の全件
    /// （正式値 + 後方互換の旧称。#1467）
    pub fn accepted_values() -> Vec<&'static str> {
        Self::VALUES
            .iter()
            .copied()
            .chain(Self::LEGACY_VALUES.iter().map(|(old, _)| *old))
            .collect()
    }

    /// 「値 = 説明」を [`VALUES`] の並びで連ねた 1 行（MCP のツール説明に埋める。#1467）
    ///
    /// [`VALUES`]: PanelViewWire::VALUES
    pub fn values_summary() -> String {
        Self::VALUES
            .iter()
            .map(|v| {
                // VALUES は必ず parse を通る（`valuesは全件parseを通る` が固定する）
                let view = Self::parse(v).expect("VALUES の値は parse を通る");
                let summary = view.summary();
                // 日本語の直後に英字が来るときだけ空白を入れる（「はgit」を避ける）
                let sep = if summary.starts_with(|c: char| c.is_ascii_alphanumeric()) {
                    " "
                } else {
                    ""
                };
                format!("view={v} は{sep}{summary}")
            })
            .collect::<Vec<_>>()
            .join("、")
    }

    /// 不正値を弾くときに添える案内（GUI 表示名を先に出し、旧称は括弧で補足。#553 案 2）。
    /// MCP カタログの説明に載るので日本語のまま。断りは [`Self::values_hint_in`]
    pub fn values_hint() -> String {
        Self::values_hint_in(tako_core::i18n::Lang::Ja)
    }

    /// [`Self::values_hint`] を表示言語を明示して引く（#2365。MCP の前段の断りに添える）
    pub fn values_hint_in(lang: tako_core::i18n::Lang) -> String {
        use tako_core::i18n::Lang::{En, Ja};
        let legacy = Self::LEGACY_VALUES
            .iter()
            .map(|(old, new)| match lang {
                Ja => format!("{old} は {new} の旧称"),
                En => format!("{old} is the old name of {new}"),
            })
            .collect::<Vec<_>>()
            .join(match lang {
                Ja => "、",
                En => ", ",
            });
        let end = match lang {
            Ja => "。",
            En => "; ",
        };
        format!("{}{end}{legacy}", Self::VALUES.join(" | "))
    }
}

/// プレビューペインの表示モード（FR-3.2 / FR-3.3 / FR-3.10 / FR-3.4）。
/// Markdown ファイルは目アイコンのトグル（UI）または CLI / MCP の mode 指定で
/// 「コードとして表示」⇔「md レンダリング表示」を切り替えられる
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewModeWire {
    Code,
    Markdown,
    Image,
    Pdf,
    Video,
}

impl PreviewModeWire {
    pub fn as_str(self) -> &'static str {
        match self {
            PreviewModeWire::Code => "code",
            PreviewModeWire::Markdown => "markdown",
            PreviewModeWire::Image => "image",
            PreviewModeWire::Pdf => "pdf",
            PreviewModeWire::Video => "video",
        }
    }
}

/// 行・桁で書いた範囲（#1683）。位置は `tako edit replace-range` と同じ（行 1 始まり・
/// 桁 0 始まりの行内 UTF-8 バイト）。`"3:0-9:0"` の綴りを解くのは CLI の入口だけで、
/// wire は数値のまま運ぶ（解釈が CLI と MCP で割れない）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineColRange {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
}

/// 操作リクエスト。`pane` 省略時は呼び出し元ペイン（クライアント側で `TAKO_PANE_ID` から
/// 解決して詰める。FR-2.2.7）。各操作のセマンティクスは tako-core の API と 1:1
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    /// ペイン分割（FR-2.2.1 / FR-2.5.3）。`command` 指定時はシェルの代わりに実行する。
    /// `tab` 指定時はそのタブのフォーカス中ペインの隣に分割する（`pane` より優先）
    Split {
        pane: Option<u64>,
        /// タブ ID 指定（そのタブのフォーカス中ペインの隣に分割する。pane と排他）
        tab: Option<u64>,
        direction: Option<Direction>,
        /// 新ペイン側の取り分（0.0–1.0、省略時は等分）
        ratio: Option<f32>,
        command: Option<Vec<String>>,
        cwd: Option<String>,
        /// 新ペインにフォーカスを移すか（省略時は false = 分割元を維持）
        #[serde(default)]
        focus: Option<bool>,
        /// 相対の `cwd` の基準のペイン（#3084。`pane` は分割元で基準ではない）。
        /// MCP は呼び出し元を載せる。CLI は呼び手の cwd で絶対にしてから送るので無し（無ければ相対を断る）。
        /// 省略時は wire に現れない（旧クライアントの JSON がそのまま通る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_pane: Option<u64>,
    },
    /// ペイン削除（FR-2.5.4。呼び出し元自身の削除 = 自己片付けを含む）
    Close {
        pane: Option<u64>,
        /// true にすると busy な worker でも強制 close（省略時 false）
        #[serde(default)]
        force: bool,
        /// 呼び出し元の role（Issue #566。MCP は接続時の `TAKO_ORCHESTRATOR_ROLE`、
        /// CLI は同名の環境変数から埋める）。ペインログのクローズマーカーへ
        /// 「どのエージェントが閉じたか」を残す監査情報。#2330 からは master のペインを閉じる
        /// close の守り（最後の master・受領済みの後任）の判断にも使う
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_role: Option<String>,
        /// 呼び出し元のペイン（Issue #2330。MCP は接続時の `TAKO_PANE_ID` / `X-Tako-Pane`、
        /// CLI は `TAKO_PANE_ID` から埋める）。master が自分を閉じる close と、別の master を
        /// 閉じる close を見分ける。分からなければ None（守りは別の master からの close として扱う）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_pane: Option<u64>,
    },
    /// フォーカス移動（FR-2.5.5）。`direction` 指定時はアクティブタブ内の方向移動
    Focus {
        pane: Option<u64>,
        direction: Option<Direction>,
    },
    /// サイズ調整（FR-2.5.6）。`delta` は相対増減、`share` は取り分の絶対指定
    Resize {
        pane: Option<u64>,
        axis: Axis,
        delta: Option<f32>,
        share: Option<f32>,
    },
    /// レイアウト均等化（FR-2.5.7）。`tab` 省略時は `pane` の属するタブ
    Equalize { pane: Option<u64>, tab: Option<u64> },
    /// タブ / ペインのツリー構造・ジオメトリ・状態の取得（FR-2.2.4 / FR-2.5.1〜2）
    List,
    /// 呼び出し元ペインの解決（Issue #567）。stale な `TAKO_PANE_ID`（アプリ再起動・
    /// セッション再利用をまたいだ旧世代 ID）を現世代のペインへ読み替えるための問い合わせ。
    /// 解決順は pid 祖先辿り → pane そのまま → stale pane map（#210）。
    /// **role 検索へはフォールバックしない**（無関係な master ペインを掴まないため）。
    /// 解決できなくてもエラーにせず `pane: null` を返す（呼び出し側がフォールバックを選ぶ）
    ResolvePane {
        /// 呼び出し元が自称するペイン ID（`TAKO_PANE_ID`。stale の可能性がある）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        /// 呼び出しプロセスの pid（pid 祖先辿りで実ペインを特定する。#288 と同じ経路）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_pid: Option<u32>,
    },
    /// ペインへのテキスト送信（FR-2.2.2）。`newline` で末尾に改行（CR）を付与。
    /// `tmux_session` 指定時はペインが見つからなくても tmux session 経由で送信する。
    /// `await_prompt` が true の場合、claude TUI の ❯ プロンプト表示を待ってから送信する。
    /// 全画面 TUI（claude 等）への newline つき送信は送達確認ループ（貼り付け →
    /// 分離 Enter → 入力欄の空検証 + 再送）で配送される（Issue #32。応答は queued）
    ///
    /// `paste_guard`（Issue #2050）は人の入力を中継する呼び手（スマホの PWA）だけが付ける:
    /// `"human"` = 貼り付けの確認の段に従う（確認の段なら送らずに `sent: false` と伏せ字を返す）、
    /// `"confirmed"` = 人が確かめた（送る）。無ければ AI・スクリプトの送信として扱い、
    /// 止めずに送って応答に `paste_guard`（規則名と伏せ字）を付けるだけ
    ///
    /// `attachments`（Issue #2743）は送る前にペインの作業ディレクトリの添付の置き場
    /// （`tako_core::uploads`。スマホの添付と同じ）へ写すファイル（相対は `base_pane` の cwd 基準 =
    /// #3084）。写した先のパスを `text` の後ろへ足して送り、応答の `attachments` に写した先を載せる
    Send {
        pane: Option<u64>,
        text: String,
        #[serde(default = "default_true")]
        newline: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tmux_session: Option<String>,
        #[serde(default)]
        await_prompt: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paste_guard: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<String>,
        /// 相対の `attachments` の基準のペイン（#3084。`pane` は送り先で基準ではない）。
        /// MCP は呼び出し元を載せる。CLI は呼び手の cwd で絶対にしてから送るので無し（無ければ相対を断る）。
        /// 省略時は wire に現れない（旧クライアントの JSON がそのまま通る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_pane: Option<u64>,
    },
    /// ペインへ生のキーを名前で送る（Issue #2743。MCP は `tako_send_input` の `keys`、
    /// CLI は `tako send --key`）。語彙は `tako_core::backend::key_name_bytes` の 1 か所
    /// （スマホのクイックキーと同じ）。1 つでも知らない名前があれば何も送らない。
    /// 選択肢ダイアログの表示中は `Send` と同じく断る（Escape も含む。応答は respond で）
    SendKeys {
        pane: Option<u64>,
        keys: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tmux_session: Option<String>,
    },
    /// ペインの画面内容取得（FR-2.2.5）。`lines` は末尾からの行数制限。
    /// `tmux_session` 指定時はペインが見つからなくても tmux session 経由で読む
    Read {
        pane: Option<u64>,
        lines: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tmux_session: Option<String>,
    },
    /// ターミナル画面のリンク検出結果（Issue #1283）。
    ///
    /// **cmd+クリックで開けるもの**（URL とパス）を、GUI と同じ判定
    /// （`tako_core::links`）で列挙する。人手のクリック無しに
    /// 「この画面のこのパスはリンクになるのか」を確かめるための口。
    /// `text` を渡すとペインの画面の代わりにその行を材料にする（改行区切り）
    Links {
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cols: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// 相対の `cwd` の基準のペイン（#3084。`pane` は読むペインで基準ではない）。
        /// MCP は呼び出し元を載せる。CLI は呼び手の cwd で絶対にしてから送るので無し（無ければ相対を断る）。
        /// 省略時は wire に現れない（旧クライアントの JSON がそのまま通る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_pane: Option<u64>,
    },
    /// スクロールバック表示の操作（FR-2.5.13）。`to` は絶対位置（0 = 最下部）、
    /// `delta` は相対行数（正 = 過去方向）。両方省略はエラー
    Scroll {
        pane: Option<u64>,
        to: Option<u64>,
        delta: Option<i32>,
    },
    /// タイトル・役割ラベルの設定（FR-2.2.6 / FR-2.1.3）。空文字でクリア
    Title {
        pane: Option<u64>,
        title: Option<String>,
        role: Option<String>,
    },
    /// tmux セッション一覧 + tako ペインとの対応付け（FR-2.13）。
    /// `socket` は `tmux -L` のサーバー名（通常は None = 既定サーバー）
    TmuxList { socket: Option<String> },
    /// tmux の kill（FR-2.13.3）。`window` 指定で kill-window、なければ kill-session。
    /// 誤爆防止の確認は呼び出し側（UI / AI）の責務
    TmuxKill {
        socket: Option<String>,
        session: String,
        window: Option<u32>,
    },
    /// tmux window のリサイズ（スマホリモートのビューポート連動用。Issue #23）。
    /// `cols` / `rows` 指定で `resize-window -x -y`（window-size が manual になる）、
    /// `reset` = true で manual を解除しサーバー既定へ戻す
    TmuxResize {
        socket: Option<String>,
        session: String,
        window: u32,
        cols: Option<u32>,
        rows: Option<u32>,
        #[serde(default)]
        reset: bool,
    },
    /// tmux セッションをタブ内へ取り込む（FR-2.16.10。統合 tmux ビューの D&D と同等操作）。
    /// `pane` を `direction`（省略時は右）へ分割した新ペインで attach クライアント
    /// （`TMUX= tmux [-L socket] attach-session -t <完全一致ターゲット>`）を起動する。
    /// ターゲットの形はターゲット構文の境界（`tako_core::tmux::exact_target`）が決める
    /// （本物の tmux は `=session`、`=` を解さない互換実装は素の `session`。#866）。
    /// 新ペインを閉じてもセッションは残る（kill しない）
    TmuxOpen {
        socket: Option<String>,
        session: String,
        /// 特定 window のみ attach（省略時はセッション全体）
        window: Option<u32>,
        pane: Option<u64>,
        direction: Option<Direction>,
    },
    /// バックエンドセッションのアクティブ window を切り替える。`pane` のバックエンド
    /// セッション内で `window` 番号の window に切り替える。`pane` 省略時は呼び出し元ペイン
    TmuxSelectWindow { pane: Option<u64>, window: u32 },
    /// orphan tmux セッションの一括クリーンアップ（FR-2.16.11）。`socket` 省略時は
    /// tako バックエンドサーバー。detached・グループに仲間がいない・未使用の `tako-`
    /// セッションのみ kill する（使用中・ユーザーセッションには触れない）。
    ///
    /// `servers` = true でセッションではなく**サーバー（ソケット）単位の回収**へ切り替える
    /// （#1192。隔離・テストが立てた tmux サーバーの残骸）。既定は dry-run で、
    /// `apply` = true のときだけ実際に kill / ソケット削除を行う
    TmuxCleanup {
        socket: Option<String>,
        #[serde(default)]
        servers: bool,
        #[serde(default)]
        apply: bool,
    },
    /// タブのリネーム（FR-2.12.1）。`tab` 省略時は `pane`（呼び出し元）の属するタブ。
    /// `source` = "auto" なら `set_title_auto`（手動リネーム済みタブは上書きしない）。
    /// "manual"（既定）なら `set_title_manual`（自動リネームをブロック）。
    /// 空文字タイトルで手動指定を解除する
    TabRename {
        pane: Option<u64>,
        tab: Option<u64>,
        title: String,
        source: Option<String>,
    },
    /// いまのタブ名を固定する / 固定を解除する（#552 案 4「この名前を固定」）。
    /// GUI の自動命名直後に出るピン印と 1:1。`pinned` = true で現在のタイトルを
    /// そのまま手動指定へ（以後 自動リネームが上書きしない）、false で固定解除
    /// （自動リネーム再開）、省略時は現在状態の取得のみ。
    /// `tab` 省略時は `pane`（呼び出し元）の属するタブ
    TabPinTitle {
        pane: Option<u64>,
        tab: Option<u64>,
        pinned: Option<bool>,
    },
    /// タブ作成（FR-2.5.10）
    TabNew {
        title: Option<String>,
        /// 新タブをアクティブにするか（省略時は false = 現在のタブを維持）
        #[serde(default)]
        focus: Option<bool>,
        /// 初期ペインのシェルを起動する作業ディレクトリ（省略時はプロセスから継承）。
        /// Finder からフォルダを渡されたときの受け皿でもある（FR-3.22 / #835）
        #[serde(default)]
        cwd: Option<String>,
        /// 相対の `cwd` の基準のペイン（#3076。MCP は呼び出し元を埋める。無ければ相対を断る）。
        /// 省略時は wire に現れない（旧クライアントの JSON がそのまま通る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// タブ切替（FR-2.5.10）
    TabSelect { tab: u64 },
    /// タブの並べ替え（#308）。`tab` を `index`（0 始まり）の位置へ移動する
    TabReorder { tab: u64, index: usize },
    /// ウィンドウ一覧（Issue #339。ビューポート方式の論理ウィンドウ）
    WindowList,
    /// 新しいウィンドウを開く（Issue #339）。`tab` 指定 = そのタブを新ウィンドウへ
    /// 分離、省略 = 新規タブ 1 つ付きで開く
    WindowNew {
        #[serde(default)]
        tab: Option<u64>,
    },
    /// ウィンドウを閉じる（Issue #339）。所属タブは残存ウィンドウへ合流し、
    /// タブ・プロセスは殺さない。最後の 1 ウィンドウは閉じられない
    WindowClose { window: u64 },
    /// タブを別ウィンドウへ移動する（Issue #339）。移動先の表示タブになる
    WindowMoveTab { tab: u64, window: u64 },
    /// ウィンドウをアクティブにして前面化する（Issue #339）
    WindowFocus { window: u64 },
    /// ウィンドウを最小化する（Issue #584）。`window` 省略でアクティブウィンドウ
    WindowMinimize {
        #[serde(default)]
        window: Option<u64>,
    },
    /// ウィンドウを最大化する（Issue #584）。既に最大化なら何もしない
    WindowMaximize {
        #[serde(default)]
        window: Option<u64>,
    },
    /// 最大化を解除して元のサイズへ戻す（Issue #584）。最大化していなければ何もしない
    WindowRestore {
        #[serde(default)]
        window: Option<u64>,
    },
    /// ウィンドウを動かす（Issue #1442）。`x` / `y` は**置き先のディスプレイ内の
    /// 座標**（左上が原点）。`window` 省略でアクティブウィンドウ
    WindowMove {
        #[serde(default)]
        window: Option<u64>,
        x: f32,
        y: f32,
    },
    /// ウィンドウの寸法を変える（Issue #1442）。位置は動かさない。
    /// `window` 省略でアクティブウィンドウ
    WindowResize {
        #[serde(default)]
        window: Option<u64>,
        width: f32,
        height: f32,
    },
    /// メニューバーの構成と開閉状態を返す（Issue #657）
    MenuList,
    /// メニューを開く（Issue #657）。`menu` はメニュー名（完全一致 → 前方一致 →
    /// 部分一致の順に解決）。in-window メニューバーを持たない環境ではエラー
    MenuOpen { menu: String },
    /// 開いているメニューを閉じる（Issue #657）
    MenuClose,
    /// メニュー項目のアクションを発火する（Issue #657）。`path` は
    /// 「メニュー名/項目名」または項目名のみ（全メニュー横断で解決）。
    /// サブメニュー内は「表示/パネル/git ビュー」のように 3 段で書ける
    MenuInvoke { path: String },
    /// ペインの移動（FR-2.5.10 / FR-1.10）。`tab` 指定 = 別タブの末尾へ移送（従来動作）、
    /// `target` 指定 = そのペインを `direction`（省略時は右）へ分割した位置に挿し直す
    /// （同タブ内の並べ替え = タイトルバー D&D と同等。タブまたぎも可）。
    /// `tab` と `target` は排他で、どちらか一方が必須
    MovePane {
        pane: Option<u64>,
        tab: Option<u64>,
        target: Option<u64>,
        direction: Option<Direction>,
        /// 移動先タブをアクティブにするか（省略時は false = 現在のタブを維持）
        #[serde(default)]
        focus: Option<bool>,
    },
    /// タブ・ペイン名の AI 自動リネーム（FR-2.12.4）の ON/OFF。
    /// `enabled` 省略時は現在状態の取得のみ。設定は永続化される
    AutoRename { enabled: Option<bool> },
    /// listen ポート検知 + 提案チップ（FR-2.4.4）の ON/OFF。
    /// `enabled` 省略時は現在状態の取得のみ。設定は永続化される
    PortDetect { enabled: Option<bool> },
    /// tako 内 zsh の入力予測（FR-2.4.5 / Issue #600）の ON/OFF。
    /// 3 つとも省略時は現在状態の取得のみ。設定は永続化され、
    /// **稼働中のペインにも次のプロンプトから反映される**（状態ファイルを毎プロンプト読むため）
    Autosuggest {
        /// 入力予測そのもの
        enabled: Option<bool>,
        /// 確定キーのヒント表示（Issue #614）。ON にすると残り回数が既定へ戻る
        #[serde(default)]
        hint: Option<bool>,
        /// ゴースト表示中の Tab を確定にするか（Issue #614）。
        /// OFF なら Tab は常に従来の補完
        #[serde(default)]
        tab: Option<bool>,
    },
    /// tmux バックエンドによるセッション永続化（Phase 5.5 / FR-5）の ON/OFF。
    /// `enabled` 省略時は現在状態の取得のみ。切替は**以後生成されるペイン**に効く
    /// （既存ペインのバックエンドは変わらない）。設定は永続化される
    Persist { enabled: Option<bool> },
    /// tmux バックエンドのペインを、器のセッションへ attach し直す（Issue #1857）。
    /// attach クライアントが外から終わり、自動の再 attach が上限で止まったペイン用。
    /// セッションが終わっているペイン・クライアントが生きているペインはエラーで返す
    BackendReattach { pane: u64 },
    /// タブ/ペインの × ボタン close 時の確認ダイアログ ON/OFF（Issue #172）。
    /// `enabled` 省略時は現在状態の取得のみ。設定は config.yaml に永続化される
    ConfirmClose { enabled: Option<bool> },
    /// 利用上限（5h / 週次）後の自動復帰（FR-2.27 / Issue #813）の**ペイン単位**の
    /// オプトイン。`enabled` 省略時は現在状態の取得のみ。
    /// `pane` は呼び出し側が埋める（CLI は `TAKO_PANE_ID`、MCP は呼び出し元ペイン。
    /// FR-2.2.7 と同じ規約なので、特定できなければエラーになる）。
    /// 設定は layout.json に永続化され、再起動・復元をまたいで維持される
    LimitResume {
        pane: Option<u64>,
        enabled: Option<bool>,
        /// true = 全ペインの状態を一覧する（`enabled` とは併用しない）
        #[serde(default)]
        all: Option<bool>,
        /// ネット復帰の即時再開（FR-2.27.17 / Issue #2112）の**全体の設定**を書き換える
        /// （settings.json の `network_resume`。既定 ON）。`pane` は解かず、`enabled` とは併用しない。
        /// 読むだけなら `all` の一覧の `network` を見る（1 ペインの応答にも `network_stop` が載る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<bool>,
    },
    /// 右サイドバー情報パネル（統合 tmux ビュー / git）の表示・幅・ビュー切替と、
    /// 左サイドバーのファイルツリー表示切替（FR-2.16.5。下部ステータスバーのトグルと
    /// 同じ経路）。すべて省略 = 現在状態の取得のみ（AI が成果や状況をユーザーへ見せる
    /// 導線。設計原則 5: UI でできる操作はすべてここから可能）
    Panel {
        visible: Option<bool>,
        /// パネル幅（px）
        width: Option<f32>,
        view: Option<PanelViewWire>,
        /// 左サイドバーのファイルツリー（FR-3.1）の表示・非表示
        filetree: Option<bool>,
        /// 左サイドバーの幅（px。Issue #307）
        sidebar_width: Option<f32>,
        /// ファイルツリーでドット始まりの項目を表示するか（Issue #550。既定 false）
        show_hidden: Option<bool>,
    },
    /// サイドバー tmux ビューのタブ枠の折りたたみ（FR-2.16.14）。折りたたむと、その
    /// タブ配下の**バックグラウンド項目（裏で実行中のペイン行 + バックグラウンド）を隠し、前面表示中の
    /// 行は残す**。`tab` 省略時は `pane`（呼び出し元）の属するタブ。`collapsed` 省略時は
    /// トグル（現在状態の反転）。設定は永続化される
    CollapseTab {
        pane: Option<u64>,
        tab: Option<u64>,
        collapsed: Option<bool>,
    },
    /// プレビューのピン留め / 解除（FR-2.16.15）。サイドバー tmux ビューのバックグラウンド
    /// ペイン（`pane`）または閉じたタブグループ（`group_tab` = 由来タブ ID）の実画面サムネイルを
    /// アプリ内フローティングウィンドウとして常駐させ、ライブ更新し続ける。`pane` / `group_tab` は
    /// 排他で、どちらも省略時は呼び出し元ペイン。`pinned` 省略時はトグル
    Pin {
        pane: Option<u64>,
        group_tab: Option<u64>,
        pinned: Option<bool>,
    },
    /// ファイルをプレビューペインで開く（FR-3.2 / FR-2.5.11。「探して開いて見せて」のコア操作）。
    /// `pane` がプレビューペインならそのまま差し替え、ターミナルペインなら同タブの既存
    /// プレビューペインを再利用し、無ければ `pane` を分割して生やす（ターミナルは起動しない）。
    /// 相対パスは `pane` の cwd（OSC 7）基準で解決する。
    /// `mode` 省略時は拡張子から自動判定（.md / .markdown → markdown、それ以外 code）。
    /// `direction` 指定時（FR-3.11 = ファイル D&D の同等操作）は既存プレビューを
    /// 再利用せず、必ず `pane` をその方向へ分割して新しいプレビューペインを生やす
    OpenFile {
        pane: Option<u64>,
        path: String,
        mode: Option<PreviewModeWire>,
        direction: Option<Direction>,
        /// プレビューペインにフォーカスを移すか（省略時は false = 元ペインを維持）
        #[serde(default)]
        focus: Option<bool>,
        /// 新しいタブを作り、そのタブ 1 枚をプレビューにして開く（FR-3.22 / #835。
        /// Finder の「このアプリケーションで開く」経路と 1:1）。ターミナルは起動しない
        /// ので、そのタブは「そのファイルだけが載った 1 枚」になる。
        /// `pane` は表示先の解決には使われなくなるが、相対パスの解決基準としては
        /// 引き続き有効。`direction`（分割方向）とは分割元が無いため排他
        #[serde(default)]
        new_tab: bool,
        /// 開いた直後に飛ぶ行（1 始まり。FR-3.27 / #1676。定義ジャンプの着地点）。
        /// 文書の行数を超える値は**末尾行へ丸める**。指定すると表示種別は
        /// 「原文の 1 行 = 1 item」の code へ倒れる（md のレンダリング表示は
        /// 1 item = 1 ブロックで原文の行が残らないため）。
        ///
        /// **省略時は wire に現れない**（`skip_serializing_if`）ので、行を渡さない
        /// 呼び出しの JSON はこの引数が生える前とバイト単位で同じ（#322 / #1676）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<usize>,
        /// 着地する桁（1 始まりの**文字**単位。FR-3.27 / #1676）。`line` と一緒に
        /// 指定する。行の文字数 + 1（行末の次）まで受け、超えたぶんは丸める。
        /// `line` と同じく**省略時は wire に現れない**
        #[serde(default, skip_serializing_if = "Option::is_none")]
        column: Option<usize>,
    },
    /// PC リソースの状況と重い処理の順番待ち（FR-2.43 / #1993・#1994。エピック #1992）。`action`:
    /// - "status"（既定）: 機全体（メモリの内訳・swap・メモリ圧・CPU%・load）と、
    ///   重い処理（ビルド・テスト・ブラウザ・隔離 GUI）・ペインごとの消費・tako の外の消費、
    ///   順番待ちの節（`queue`: 実行中・待ち・上限・直近に終わった件）
    /// - "cancel": 受付番号 `id` の処理を取り消す（待ち = 外れる / 実行中 = wrapper が子を止める）
    /// - "priority": 受付番号 `id` の処理か、ペイン `pane` から出る処理の既定の優先度を `priority`
    ///   （top / high / normal / low / default = 既定へ戻す）にする（#1996。ペインは layout.json に残す =
    ///   UI スレッドの dispatch が受ける。受付番号は受け口が答える）
    /// - "limits": 上限の読み書き（`limits` が空なら読むだけ。`settings.json` の `resources` 節）
    /// - "enqueue" / "poll" / "started" / "done": `tako queue <コマンド>`（wrapper）専用
    ///   （`job` に 1 件の全体を載せる upsert。MCP のカタログには出さない）
    ///
    /// **dispatch ではなく受け口（`ipc::submit`）が答える**（UI スレッドを通らない。
    /// `queue::answer`）
    Queue {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job: Option<tako_core::queue::JobWire>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limits: Option<tako_core::queue::LimitsPatch>,
        /// `priority` の対象のペイン（#1996。`id` とどちらか一方）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        /// `priority` の段（#1996）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<String>,
    },
    /// 変化の出来事の購読（FR-2.45 / #2731。長ポーリング）。`since` より後の出来事を返し、
    /// 該当が無ければ `wait_ms`（既定 0・上限 `tako_core::events::MAX_WAIT_MS`）まで待ってから
    /// 空で返す。`kinds` / `panes` は絞り込み（空 = すべて。知らない種類は断る）。
    ///
    /// **dispatch ではなく受け口（`ipc::submit`）が答える**（待つのは接続のスレッド。UI スレッドを
    /// 通らない = `events::answer`）。UI スレッドの dispatch へ来たら待たずに返す
    Events {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        kinds: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        panes: Vec<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_ms: Option<u64>,
    },
    /// ジャンプ履歴（戻る / 進む。FR-3.29 / #1677 / #1007 S0-d）。`action`:
    /// - "list"（既定）: 履歴の全項目と現在位置
    /// - "back": 1 つ戻る（行を指定した `OpenFile` が積んだ位置へ）
    /// - "forward": 1 つ進む
    ///
    /// 積むのは行を指定した `OpenFile` だけ（飛ぶ前にいた場所と着地点）。
    /// 閉じたペインの項目は開き直し、`pane` はそのときの基準ペイン（省略時は
    /// アクティブタブのフォーカス中ペイン）。`focus` で着地したペインへフォーカスを移す
    Jump {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focus: Option<bool>,
    },
    /// PDF・画像プレビューの表示倍率・ページ・パン操作（#234）。
    /// 全操作省略時は状態取得。zoom は百分率（150 = 150%）、page は 1 始まり、
    /// pan_x / pan_y は現在位置へ加える logical px。
    PreviewView {
        pane: Option<u64>,
        zoom: Option<f32>,
        #[serde(default)]
        zoom_in: bool,
        #[serde(default)]
        zoom_out: bool,
        #[serde(default)]
        reset: bool,
        page: Option<usize>,
        pan_x: Option<f32>,
        pan_y: Option<f32>,
    },
    /// Markdown / PDF プレビューのアウトライン取得・ジャンプ（Issue #232）。
    /// `item` は表示順の 1 始まり。省略時は完成済み目次を返すだけで移動しない。
    PreviewOutline {
        pane: Option<u64>,
        item: Option<usize>,
    },
    /// プレビュー内のリンク一覧取得（PDF は Issue #271、Markdown は Issue #680）。
    /// 応答の `kind` が `"markdown"` / `"pdf"` のどちらの一覧かを示す。
    PreviewLinkList { pane: Option<u64> },
    /// プレビュー内のリンクをフォローする（PDF は Issue #271、Markdown は Issue #680）。
    /// `index` は link-list で返る 0 始まりインデックス。
    PreviewFollowLink { pane: Option<u64>, index: usize },
    /// Markdown プレビューのコードブロック全文をクリップボードへ入れる（Issue #680）。
    /// `index` は出現順の 0 始まり（省略時は先頭）。UI のコピーボタンと同じ経路。
    PreviewCopyCode {
        pane: Option<u64>,
        index: Option<usize>,
    },
    /// GUI モードのチャットビュー本文をクリップボードへ入れる（Issue #725）。
    ///
    /// `list` = true なら発話の一覧を返すだけでコピーしない（添字の下見用）。
    /// `message` は表示順の 0 始まりで、省略時は**最後の assistant 発話**。
    /// `code` はその発話の中のコードブロック出現順 0 始まり（省略時は本文全体）。
    /// `markdown` = true のときだけ md ソースをそのまま渡す（既定は画面と同じ
    /// プレーンテキスト）。UI のコピーボタンと同じ経路。
    ChatCopy {
        pane: Option<u64>,
        #[serde(default)]
        list: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<usize>,
        #[serde(default)]
        markdown: bool,
    },
    /// 表示中プレビューファイルのライブリロード設定（Issue #233）。
    /// `enabled` 省略時は現在状態の取得のみ。設定は永続化される。
    PreviewReload { enabled: Option<bool> },
    /// デコード済みプレビュー画像キャッシュの上限と利用状況（Issue #258）。
    /// `max_mb` 省略時は現在状態の取得のみ。設定は永続化される。
    PreviewCache { max_mb: Option<u64> },
    /// ペインの重さの上限: 直接ペインのスクロールバック保持上限（Issue #818）と
    /// フォーカスの無いペインの出力による再描画の上限（`unfocused_fps`。Issue #1979）、
    /// マウス報告を要求する TUI への左クリックの転送（`mouse_forward`。Issue #1961）。
    /// どれも省略時は現在状態の取得のみ。設定は永続化され、
    /// **生存中のペインにもその場で効く**（下げれば履歴が切り詰められて RAM が戻る）。
    Scrollback {
        lines: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unfocused_fps: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mouse_forward: Option<bool>,
    },
    /// 貼り付けの確認（Issue #2046）: 貼り付けの本文に API キー・パスワードらしきものがあれば
    /// PTY へ流す前に確かめる。`enabled` で on / off（永続化・次の貼り付けから効く）、
    /// `check` で判定だけを試す（GUI の貼り付けと同じ `tako_core::paste_guard::scan`）、
    /// `respond`（"send" / "cancel"）で確認待ちの貼り付けへ答える。どれも省略時は現在状態だけ。
    /// **応答・ログに本文を載せない**（`check` の応答も伏せ字だけ）。
    ///
    /// Issue #2050: `mode`（"confirm" / "warn" = 警告だけ）、`allow`（その文字の当たりを
    /// 許可リストへ足す。持つのは指紋と伏せ字だけ）、`unallow`（ID か "all"）、`rules`
    /// （規則名 → 有効か）。`check` に `pane` を添えると mod の送信時の確認（2 段目）になり、
    /// そのペインへ tako が流した値・人が確かめた値を外した上の `verdict` を返す
    PasteGuard {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        check: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        respond: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        allow: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unallow: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rules: Option<std::collections::BTreeMap<String, bool>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// ペインの表示セル（0 始まり）を左クリックする = 押す + 離すを内側アプリへ渡す（Issue #1961）。
    /// GUI のクリックと同じ判断・同じバイト列（`tako_core::mouse_forward`）を通る。
    /// 内側アプリがマウス報告を要求していなければ渡さずエラー（シェルへ制御列を打たない）
    PaneClick {
        pane: Option<u64>,
        row: usize,
        col: usize,
    },
    /// コードプレビューの編集モードを切り替える（FR-3.5）。`enabled` 省略時は状態取得。
    PreviewEdit {
        pane: Option<u64>,
        enabled: Option<bool>,
    },
    /// 編集バッファの全文を置き換える（GUI の個々のキー入力ではなく、CLI / MCP から
    /// 編集内容を自然に適用するための操作）。保存は PreviewSave で明示する。
    PreviewApply { pane: Option<u64>, text: String },
    /// 編集バッファの**行・桁で指定した範囲**を置き換える（FR-3.5 / #1658）。
    ///
    /// 行は 1 始まり、桁は 0 始まりの行内 UTF-8 バイト。桁の上限はその行の
    /// 改行コードを除いた長さで、範囲外・文字の途中・逆順は**丸めずに**拒否する。
    /// `expected_version` を指定すると、文書の版が違うときは何もせず拒否する。
    PreviewEditRange {
        pane: Option<u64>,
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
        text: String,
        expected_version: Option<u64>,
    },
    /// 編集カーソルと選択を行・桁で置く（#1658）。本文は変えない。
    ///
    /// `select_to_line` を指定すると `line`:`col` からそこまでを選択し、
    /// カーソルは `select_to` 側に来る（`select_to_col` 省略時は 0）。
    PreviewCursor {
        pane: Option<u64>,
        line: usize,
        col: usize,
        select_to_line: Option<usize>,
        select_to_col: Option<usize>,
        expected_version: Option<u64>,
    },
    /// 編集カーソルを単語・行・ページ・文書端の単位で動かす（#1652）。本文は変えない。
    ///
    /// `movement` は `tako_core::text_edit::CursorMovement::name` の綴り
    /// （`word-left` / `smart-home` / `page-down` など）。GUI の打鍵
    /// （⌥← / Home / Page Down）と同じ口を通る。`select` で選択を伸ばす（⇧ 付きの打鍵）
    PreviewMove {
        pane: Option<u64>,
        movement: String,
        #[serde(default)]
        select: bool,
        expected_version: Option<u64>,
    },
    /// 単語・行単位で消す（#1652）。選択があれば選択を消す。
    ///
    /// `motion` は `tako_core::text_edit::DeleteMotion::name` の綴り
    /// （`word-backward` / `to-line-start` など）。GUI の ⌥⌫ / ⌘⌫ と同じ口を通る
    PreviewDelete {
        pane: Option<u64>,
        motion: String,
        expected_version: Option<u64>,
    },
    /// 本文を変える打鍵 1 つぶんの編集（#1654）。GUI の Tab / ⇧Tab / Enter と同じ口を通る。
    ///
    /// `command` は `EditorCommand::edit_names` の綴り（`indent` = 選択行を深く /
    /// 選択が無ければカーソル位置へ 1 段、`outdent` = 浅く、`newline` = インデントを
    /// 引き継ぐ改行）。インデントの単位は既存行から推定する。
    ///
    /// `line-<操作>`（#1692）は行単位の操作で、GUI の ⌥↑↓ / ⇧⌥↑↓ / ⌘/ / ⌘] ⌘[ と同じ口を通る
    /// （操作の綴りは `tako_core::text_edit::LineOperation::name`。CLI は `tako edit line <操作>`）
    ///
    /// `type`（#1759）は `text` を 1 文字ずつ GUI の文字の打鍵と同じ口へ通す（括弧の自動閉じと
    /// 飛び越しが効く。CLI は `tako edit type <文字>`）。`text` は `type` のときだけ渡し、
    /// 省略時は wire に現れない（引数が生える前の JSON とバイト一致）
    PreviewEditCommand {
        pane: Option<u64>,
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        expected_version: Option<u64>,
    },
    /// 編集バッファをファイルへ保存する。外部変更を検知した場合は上書きしない。
    ///
    /// `force`（#1659）で外部変更があっても**自分の変更で上書き**する（外で消されて
    /// いれば作り直す）。省略時は wire に現れない（引数が生える前の JSON とバイト一致）
    PreviewSave {
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        force: bool,
    },
    /// 編集バッファを**ディスクの中身で読み直す**（#1659）。編集中の変更は捨てるが、
    /// 読み直しは 1 回の編集として積むので undo 1 回で戻せる。外部変更の競合を
    /// 「ディスク側を採る」で解く口（`force` 付きの保存が「自分の側を採る」口）
    PreviewRevert { pane: Option<u64> },
    /// ディスク上のファイルと編集バッファの差分（#1659）。向きは「ディスク → 編集中」
    /// = 上書き保存すると何が変わるか。本文もファイルも変えない
    PreviewDiff { pane: Option<u64> },
    /// 言語サーバ（LSP）のライフサイクル（FR-3.28 / #1678）。`action`:
    /// - "status"（既定）: 状態・能力・文書数・診断件数（未導入なら理由 + 導入コマンド）
    /// - "list": 検出表と解決結果（導入済み / 未導入）。実行ファイルを探すので待ちうる
    /// - "restart": 止めて起こし直す（未導入・諦めた・止めたも対象）
    /// - "stop": 止める（restart まで自動では起こさない）
    /// - "logs": サーバの stderr の直近の行（診断用）
    /// - "install": 未導入のサーバを tako の data dir へ取る（#1944。グローバルには入れない・
    ///   グローバルに入っていれば取らない。待ちうる）
    /// - "options": 初期化オプションの既定・上書き・実効値（#2035。`set` で上書きを書く）
    ///
    /// `name` はサーバの ID（省略で全部。install は取れるもの全部）。言語機能（診断の描画・補完…）は各スライスが足す
    LspServer {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// action=options の上書き（#2035。ドット区切りのキー → JSON の値。`null` で消す = tako の
        /// 既定へ戻す。`name` が要る）。settings.json の `lsp_init_options` へ書き、次の起動から効く
        #[serde(default, skip_serializing_if = "Option::is_none")]
        set: Option<serde_json::Map<String, serde_json::Value>>,
    },
    /// 診断の一覧（FR-3.30 / #1679。`tako lsp diagnostics` / MCP `tako_lsp` の
    /// action=diagnostics）。波線と右パネルの diagnostics ビューが読むのと同じ表を返す。
    ///
    /// `pane` はプレビューペイン（省略で開いている文書すべて）。`severity` は
    /// `error` / `warning` / `info` / `hint` で、**その重大度以上**に絞る。
    /// 位置は `tako edit replace-range` と同じ（行 1 始まり・桁 0 始まりの UTF-8 バイト）
    LspDiagnostics {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        severity: Option<String>,
    },
    /// 定義ジャンプ（FR-3.31 / #1680。`tako lsp definition` 等 / MCP `tako_lsp` の
    /// action=definition|declaration|type-definition|implementation）。GUI の ⌘クリックと同じ 1 本。
    ///
    /// 位置は `tako edit replace-range` と同じ（`line` は 1 始まり・`column` は 0 始まりの
    /// 行内 UTF-8 バイト）で、範囲外・文字の途中は丸めずに拒否する。着地は
    /// 同じファイル = 同じペイン / 同じタブで開いている = そのペイン / それ以外 = 新しいペイン。
    /// `open` はその新しいペインの置き場所（`right` / `down` / `new-tab`。`none` は開かずに
    /// 場所だけ返す）。候補が複数なら `choose` で一覧を返し、`choice`（1 始まり）で選ぶ
    LspGoto {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        line: usize,
        column: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        open: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        choice: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focus: Option<bool>,
    },
    /// 整形（FR-3.33 / #1683。`tako lsp format` / MCP `tako_lsp` の action=format）。
    /// GUI の編集メニュー・⇧⌘I（Windows は Ctrl+Shift+I）と同じ 1 本。
    ///
    /// `range` を省けば文書全体、指定すれば範囲の整形（範囲の外は 1 バイトも変えない）。
    /// 編集モードでなければ入る（言語サーバはそこで起きる = FR-3.28）。答えは**頼んだときの
    /// 版**にだけ当て、undo 1 回で戻る。待つあいだに本文が変わったら当てない（`status: stale`）
    LspFormat {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<LineColRange>,
    },
    /// 名前の変更（FR-3.45 / #1686。`tako lsp rename` / MCP `tako_lsp` の action=rename）。
    /// GUI の右クリックメニューの「名前の変更…」と同じ 1 本（`prepareRename` → `rename`）。
    ///
    /// 位置は `tako edit replace-range` と同じ（`line` は 1 始まり・`column` は 0 始まりの
    /// 行内 UTF-8 バイト）で、範囲外・文字の途中は丸めずに拒否する。**既定は dry-run**
    /// （#496 の git 操作と同じ作法）: `confirm` が偽なら何も書き換えず、ファイル数・箇所数と
    /// 場所を返す。`confirm` が真なら頼んだペインの編集バッファへ当てる（undo 1 回で戻る・保存はしない）。
    /// 段階 1 は**頼んだペインのファイルだけ**: 別のファイルやファイルの操作に及ぶなら当てずに件数と理由を返す
    LspRename {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        line: usize,
        column: usize,
        new_name: String,
        #[serde(default)]
        confirm: bool,
    },
    /// 保存時整形の設定（FR-3.33 / #1683。`tako lsp format-on-save [on|off]` / MCP `tako_lsp` の
    /// action=format-on-save）。**既定 OFF**。ON でも整形するのは明示的な保存だけ（自動保存では
    /// しない）。`enabled` を省けば今の値を返す
    LspFormatOnSave {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
    },
    /// 補完（予測変換。FR-3.35 / #1682。`tako lsp completion` / MCP `tako_lsp` の
    /// action=completion）。GUI の打鍵の一覧と同じ問い合わせ・同じ絞り込み・同じ確定の 1 本。
    ///
    /// 位置は `tako edit replace-range` と同じ（`line` は 1 始まり・`column` は 0 始まりの
    /// 行内 UTF-8 バイト）で、範囲外・文字の途中は丸めずに拒否する。`limit`（既定 50）で返す
    /// 件数を切り、切った件数を `truncated` に載せる。`choice`（1 始まり。絞り込み後の全体の
    /// 番号）を渡すとその候補で確定する（GUI の Enter と同じ = undo 1 回で戻る）。
    /// `resolve` は返す候補の説明を `completionItem/resolve` で補う
    LspCompletion {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        line: usize,
        column: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        choice: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolve: Option<bool>,
    },
    /// 右クリックメニューの LSP 項目（FR-3.36 / #1684。`tako lsp menu` / MCP `tako_lsp` の
    /// action=menu）。GUI のコードプレビューの本文を右クリックしたときと同じ出し分け
    /// （`tako_core::lsp::menu::items` = サーバの申告・識別子の上か・選択の中か）で、項目ごとに
    /// 押したときと同じ `tako_lsp` の引数（`args`）を返す。
    ///
    /// 位置は `tako edit replace-range` と同じ（`line` は 1 始まり・`column` は 0 始まりの
    /// 行内 UTF-8 バイト）で、範囲外・文字の途中は丸めずに拒否する。サーバがまだ握手していなければ
    /// 起こして待つ（定義ジャンプと同じ）。識別子でない位置は `status: not-symbol` で 0 件
    LspMenu {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        line: usize,
        column: usize,
    },
    /// ホバー（型・doc。FR-3.37 / #1681。`tako lsp hover` / MCP `tako_lsp` の action=hover）。
    /// GUI のマウスのホバー・編集メニューの「ホバー情報を表示」と同じ問い合わせの 1 本。
    ///
    /// 位置は `tako edit replace-range` と同じ（`line` は 1 始まり・`column` は 0 始まりの
    /// 行内 UTF-8 バイト）で、範囲外・文字の途中は丸めずに拒否する。答えは本文（`contents`。
    /// Markdown / 平文のまま）と種類（`kind`）と範囲。`show` で GUI のその位置にカードも出す。
    ///
    /// `limit`（#1893）は本文の字数の上限: 省略 = 16,000 字（カードと同じ）・`0` = 全文・N = N 字
    /// （`tako_core::lsp::hover::char_limit`）。カードはいつも 16,000 字まで。省略時は wire に現れない
    LspHover {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        line: usize,
        column: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// 参照検索・呼び出し階層・型階層（FR-3.42 / #1685。`tako lsp references` / `incoming-calls` /
    /// `outgoing-calls` / `supertypes` / `subtypes` = MCP `tako_lsp` の同名の action）。
    /// GUI の右クリックメニューの「参照を検索」等と同じ問い合わせの 1 本。
    ///
    /// 位置は `tako edit replace-range` と同じ（`line` は 1 始まり・`column` は 0 始まりの
    /// 行内 UTF-8 バイト）で、範囲外・文字の途中は丸めずに拒否する。答えは問い合わせたペインの
    /// 結果として保持し（同じペインの次の問い合わせで置き換わる・ペインを閉じたら消える）、
    /// `show` で右パネルの references ビューに出す。`limit` は応答に載せる行の数（既定 100・0 = 全部）
    LspXref {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        line: usize,
        column: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// 保持している参照・階層の結果の読み書き（FR-3.42 / #1685。`tako lsp results` / `expand` /
    /// `collapse` / `open-result` / `clear-results` = MCP `tako_lsp` の同名の action）。
    /// 右パネルの references ビューの行のクリック・ツリーの開閉と同じ口。
    ///
    /// `pane` は結果を問い合わせたペイン（省略で右パネルの結果 = 最後に出した結果）。`item` は
    /// 一覧の行 / ツリーのノードの番号（応答の `id`。1 始まり）。`open` / `focus` は
    /// `open-result` の置き場所と移動（定義ジャンプと同じ）。`limit` は応答に載せる行の数
    LspResults {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        open: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focus: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// undo（#195）
    PreviewUndo { pane: Option<u64> },
    /// redo（#195）
    PreviewRedo { pane: Option<u64> },
    /// 検索（#195）。query を指定してヒット一覧を返す。direction で次/前を移動。
    ///
    /// 条件（#1653）: `case_sensitive`（既定 true = 大文字小文字を区別する）と
    /// `whole_word`（既定 false）。**query を渡したときは既定から組み直し、省略したときは
    /// 今の検索の条件を引き継ぐ**（`tako_core::text_edit::SearchOptions::resolve`）。
    /// 省略時は wire に現れない（引数が生える前の JSON とバイト一致）。
    ///
    /// `visible`（#1873）: 画面の検索欄を開く（true = GUI の ⌘F）/ 閉じる（false = Escape）。
    /// 開くのは探す前・閉じるのは探した後。開閉だけ（query も direction も無い）なら探さない。
    /// 閲覧中の Markdown は、開いた欄で探すとエディタの行（code）の上にヒットを描き、閉じると
    /// 描画へ戻る。応答の `search.visible` に開閉の状態、`mode` に表示モードが載る
    PreviewSearch {
        pane: Option<u64>,
        query: Option<String>,
        direction: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        case_sensitive: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        whole_word: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        visible: Option<bool>,
    },
    /// 置換（#195）。query に一致する箇所を replacement で置換。all=true で全置換。
    ///
    /// 条件（#1653）は検索と同じ 2 つで、**省略した項目は常に既定**（区別する・単語単位なし）。
    /// 置換は 1 回ごとに query を持つので、画面の検索欄の状態を引き継がない
    PreviewReplace {
        pane: Option<u64>,
        query: String,
        replacement: String,
        all: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        case_sensitive: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        whole_word: Option<bool>,
    },
    /// ワークスペース横断検索（FR-3.43 / #1694。`tako search` = MCP `tako_search`）。
    /// GUI の ⇧⌘F の検索欄・右パネルの search ビューの行のクリック・見出しの × と同じ口。
    ///
    /// `action`: `search`（探す。`query` 必須）/ `results`（右パネルの結果を読む）/
    /// `open`（右パネルの結果の `item` 番目を開く = 行のクリック）/ `clear`（結果を閉じる・
    /// 走っている検索を取り消す = 見出しの ×）。
    ///
    /// 探す範囲は `path`（CLI は自分の cwd 基準の絶対パスへ直して詰める）→ 省略なら `pane`
    /// （省略は呼び出し元 → フォーカス）のタブのファイルツリーのルート（サイドバーと同じ 1 実装）。
    /// 条件は `regex`（既定 false = 文字どおり）と `case_sensitive`（既定 false = 区別しない）。
    /// `show` で右パネルの search ビューにも出す（出した結果だけが `results` / `open` の対象。
    /// 出さない検索は応答を返すだけで画面の結果を上書きしない）。`limit` は応答に載せる行の数
    /// （既定 100・0 = 全部。保持の上限は `tako_core::workspace_search::MAX_RESULTS`）。
    /// `focus` は `open` で着地したペインへフォーカスを移すか。
    ///
    /// 置換（#2045）: `replace`（`replacement` で置き換える。`query` があれば探してから、無ければ
    /// 右パネルの結果に当てる。範囲は `item` 番目の 1 行 / `file` の行 / 省略で全部）と
    /// `undo`（最後に当てた 1 回を戻す）。どちらも `confirm` が無ければ書き換えずにプレビューだけ返す
    /// （`tako lsp rename` と同じ約束）。右パネルの結果へのプレビューは置き場にも置く（GUI の行に並ぶ）
    WorkspaceSearch {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        regex: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        case_sensitive: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focus: Option<bool>,
        /// replace: 置換後の文字列（#2045。空文字 = 一致を消す）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replacement: Option<String>,
        /// replace: そのファイルの行だけに当てる（結果の `path` か表示の相対パス）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
        /// replace / undo: 当てる・戻す（無ければプレビューだけ。CLI の `--yes`）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<bool>,
    },
    /// 自動保存設定の取得・変更（#195）。enabled 省略時は状態取得のみ
    PreviewAutosave {
        pane: Option<u64>,
        enabled: Option<bool>,
    },
    /// 括弧の自動閉じの設定の取得・変更（#1759。settings.json の `editor_auto_close`。既定 ON）。
    /// `enabled` 省略時は状態取得のみ。全ペインの編集に効く（形式ごとの既定は `file_type` の
    /// `auto_close` 列で、文書は ON でも閉じない）
    PreviewAutoClose { enabled: Option<bool> },
    /// プレビューのチェンジログビュー切替（Issue #338）。
    /// `enabled` 省略時は現在の状態取得のみ。`max_count` はコミット取得上限（省略時 50）。
    /// `expand` はコミットハッシュ指定でそのコミットの diff を展開/折りたたみ。
    PreviewChangelog {
        pane: Option<u64>,
        enabled: Option<bool>,
        max_count: Option<usize>,
        expand: Option<String>,
    },
    /// ファイルシステム操作（FR-3.12）
    FileOp {
        op: FileOpKind,
        /// 相対パスは `pane` の cwd 基準（#3076。`pane` が無い・cwd が分からなければ断る。
        /// GUI のプロセスの cwd では解かない）。`dest` も同じ
        path: String,
        name: Option<String>,
        /// open_terminal の cd 先・copy_relative_path の基準・open_in_tako の分割元・相対パスの基準
        /// （MCP は省略で呼び出し元を埋める）
        pane: Option<u64>,
        /// 移動先のフォルダ（`op = move` のときだけ使う。FR-3.32 / #1834）。
        /// 省略時は wire に現れない（旧クライアントの JSON がそのまま通る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dest: Option<String>,
    },
    /// 複数のファイル・フォルダへまとめて同じ操作をする（ファイルツリーの複数選択。
    /// FR-3.38 / #1867）。`op` は `clipboard_copy` / `clipboard_cut` / `trash` / `move`
    /// （`dest` 必須）/ `copy`（`dest` 必須。何件でも 1 つのジョブ = 進み具合も取り消しも 1 つ。
    /// FR-3.39 / #1895）だけ。フォルダとその配下を重ねて渡したら配下は親と一緒に扱う
    /// （`tako_core::tree_select::distinct_roots`）。MCP は `tako_file_op` の `paths`
    FileOpMany {
        op: FileOpKind,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dest: Option<String>,
        /// 相対パス（`paths` / `dest`）の基準のペイン（#3076。MCP は省略で呼び出し元を埋める。
        /// 無ければ相対パスを断る）。省略時は wire に現れない（旧クライアントの JSON がそのまま通る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// git ログ取得（FR-3.6 git graph）。`pane` の cwd のリポジトリのコミット一覧・
    /// ブランチ・status を返す。`max_count` は取得上限（省略時 200）
    GitLog {
        pane: Option<u64>,
        max_count: Option<usize>,
    },
    /// git diff 取得（FR-3.9 diff ビューア）。`target` で diff の種別を指定:
    /// `"unstaged"` / `"staged"` / コミットハッシュ（省略時は unstaged）
    GitDiff {
        pane: Option<u64>,
        target: Option<String>,
    },
    /// git show: コミットの詳細情報（メタ + 変更ファイル一覧 + ファイル単位 diff）を取得する（#495）。
    /// `hash` でコミットを指定し、`file` があればそのファイルの diff も返す
    GitShow {
        pane: Option<u64>,
        hash: String,
        /// 特定ファイルの diff を取得する場合にパスを指定
        file: Option<String>,
    },
    /// git commit（#472）。`pane` の cwd のリポジトリでコミットする。
    /// `all` = true で tracked ファイルを自動ステージ（`-a`）
    GitCommit {
        pane: Option<u64>,
        message: String,
        #[serde(default)]
        all: bool,
    },
    /// git pull（#472）。`pane` の cwd のリポジトリで pull する
    GitPull { pane: Option<u64> },
    /// git push（#472）。`pane` の cwd のリポジトリで push する
    GitPush { pane: Option<u64> },
    /// git stage（#472）。指定パスをステージングする。パスが空なら全変更
    GitStage {
        pane: Option<u64>,
        #[serde(default)]
        paths: Vec<String>,
    },
    /// git unstage（#472）。指定パスをアンステージする。パスが空なら全アンステージ
    GitUnstage {
        pane: Option<u64>,
        #[serde(default)]
        paths: Vec<String>,
    },
    /// git checkout: ブランチ切替（#496）。
    /// `confirm` = false（既定）では、未コミット変更があるなど**破壊的になり得る**場合は
    /// 実行せずに「何が起きるか」（持ち越し / 衝突ファイル）を返す。`confirm` = true で実行する
    GitCheckout {
        pane: Option<u64>,
        branch: String,
        #[serde(default)]
        confirm: bool,
    },
    /// git branch: 新規ブランチ作成（#496）。`start_point` 省略時は現在の HEAD が基点。
    /// `checkout` = true（既定）で作成後そのまま切り替える
    GitBranchCreate {
        pane: Option<u64>,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_point: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checkout: Option<bool>,
    },
    /// git merge: 指定ブランチを現在のブランチへマージする（#496）。
    /// `confirm` = false（既定）では実行せず、マージ種別・取り込みコミット数・
    /// 変更ファイル・**予測されるコンフリクト**を返す（作業ツリーには触れない）
    GitMerge {
        pane: Option<u64>,
        branch: String,
        #[serde(default)]
        confirm: bool,
        #[serde(default)]
        no_ff: bool,
    },
    /// 進行中の merge / rebase / cherry-pick / revert を中止する（#496）
    GitMergeAbort { pane: Option<u64> },
    /// コンフリクト状態の取得（#496）。進行中の操作・未解決ファイル・マージ元/先を返す
    GitConflicts { pane: Option<u64> },
    /// コンフリクト解消エージェントの起動（#496）。同じタブにペインを立て、
    /// エージェント CLI（claude / codex / agy）を起動して解消用プロンプトを自動投入する
    GitResolveAgent {
        pane: Option<u64>,
        /// エージェント種別（claude / codex / agy。省略時はプロファイル既定）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// 分割先のタブ（省略時は呼び出し元ペインのタブ）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u64>,
    },
    /// ペインまたはタブをバックグラウンドへ送る（FR-2.15.1）。プロセスは生きたまま画面から外す。
    /// pane と tab は排他。tab 指定時はタブ内全ペインを一括退避する
    Background { pane: Option<u64>, tab: Option<u64> },
    /// バックグラウンドからペインまたはタブを復帰させる（FR-2.15.3 / FR-2.15.4 / FR-2.15.7）。
    ///
    /// `pane` 指定: `target` を `direction`（省略時は右）へ分割した位置に挿し直す。
    /// `target` 省略時はアクティブタブのフォーカス中ペインの隣。
    /// `tab` 指定（#1487）: 退避タブを**分割ツリーごと**元の並び位置へ戻す
    /// （`target` / `direction` は使わない）。`pane` と `tab` は排他
    Foreground {
        /// 復帰させるペイン ID（`tab` と排他。旧クライアント互換のため serde default）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        /// 復帰させる退避タブ ID（#1487。`pane` と排他）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u64>,
        target: Option<u64>,
        direction: Option<Direction>,
    },
    /// バックグラウンドペインの一覧取得。ID / title / role / 状態を返す
    BackgroundList,
    /// バックグラウンドのペインを kill する（FR-2.15.2）。確認は呼び出し側の責務
    BackgroundKill { pane: u64 },
    /// 環境の健全性診断。CLI の PATH / バージョン一致 / 外部ツールの有無等をチェックする
    CheckHealth,
    /// エージェント CLI へ tako MCP サーバーの接続設定を追加する（FR-2.14 / #979）。
    /// `scope` = "global"（既定）/ "project"（ペインの cwd 配下 `.mcp.json`。claude のみ）。
    /// `agent` = "claude" / "codex" / "agy"。**省略時は導入済みの全エージェント**
    /// （未導入は skip。明示指定した CLI が未導入のときだけ分類済みエラー）
    SetupMcp {
        scope: Option<String>,
        pane: Option<u64>,
        agent: Option<String>,
    },
    /// 動画の再生/一時停止/ミュート/ループ（プレビューペインが Video モードの場合のみ有効）。
    /// `action` = "play" / "pause" / "toggle" / "mute" / "unmute" / "toggle_mute" /
    /// "loop_on" / "loop_off" / "toggle_loop"。`pane` 省略時は呼び出し元ペイン
    VideoPlayback { pane: Option<u64>, action: String },
    /// 動画のシーク。`seconds` は絶対位置（秒）。`pane` 省略時は呼び出し元ペイン
    VideoSeek { pane: Option<u64>, seconds: f64 },
    /// 動画の音量設定。`volume` は 0.0〜1.0。`pane` 省略時は呼び出し元ペイン
    VideoVolume { pane: Option<u64>, volume: f64 },
    /// オーケストレーター: プロジェクト管理（list / add / remove）と、worker へ持ち込む
    /// MCP の設定（mcp = 見る / mcp_add / mcp_remove。Issue #2412）
    OrchestratorProjects {
        action: String,
        key: Option<String>,
        cwd: Option<String>,
        description: Option<String>,
        /// mcp_add / mcp_remove の対象（user scope の MCP サーバー名。`*` = 全部持ち込む）
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        servers: Vec<String>,
        /// add の相対の `cwd` の基準のペイン（#3084。絶対にしてから projects.yaml へ保存する）。
        /// MCP は呼び出し元を載せる。CLI は呼び手の cwd で絶対にしてから送るので無し（無ければ相対を断る）。
        /// 省略時は wire に現れない（旧クライアントの JSON がそのまま通る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_pane: Option<u64>,
    },
    /// オーケストレーター: 走っている master を専用プロファイルへ**その場で**寄せる（Issue #1453）。
    ///
    /// セッションは立て直さない（pid・会話はそのまま）。書き換えるのは**ペインの role
    /// ラベル 1 つ**で、`self` / `handoff` / spawn 既定 / 自動ハンドオフはそこから追従する。
    /// `name` は master プロファイル名、またはまだプロファイルの無い
    /// projects.yaml のキー（その場で `profiles/<key>.yaml` を自動生成して採用する）
    OrchestratorAdopt {
        /// 採用するプロファイル名 / プロジェクトキー
        name: String,
        /// 対象ペイン ID（省略時は呼び出し元）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        /// 呼び出し元の `TAKO_ORCHESTRATOR_ROLE`（現在のプロファイル解決に使う）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_role: Option<String>,
        /// 呼び出し元 pid（ペイン解決の第 1 手段）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_pid: Option<u32>,
    },
    /// オーケストレーター: プロファイル管理（list / show / set / create / copy / delete）。
    /// model 未指定のプロファイルは claude CLI の既定モデルで起動する（Issue #27）。
    /// set は model / worker_model / effort / worker_effort の更新と、
    /// clear_model / clear_worker_model による解除（claude 既定へ戻す）に対応。
    /// worker_agent（既定エージェント種別）と agent_* 系（`worker_agents.<agent>` の
    /// エージェント別 worker 設定）は Issue #120、master_agent は Issue #127 で追加。
    /// kind（master / solo）と create / copy / delete、projects は Issue #721 で追加
    OrchestratorProfiles {
        action: String,
        name: Option<String>,
        /// プロファイル種別（"master" = tako master の profiles/ / "solo" = tako solo の
        /// solo-profiles/。省略時 master = 完全後方互換。Issue #721）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        /// copy の複製元プロファイル名（Issue #721）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        /// このプロファイルに割り当てるプロジェクトキー（丸ごと置き換え。Issue #721）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        projects: Option<Vec<String>>,
        /// projects の指定を解除する（Issue #721）
        #[serde(default)]
        clear_projects: bool,
        /// master / solo をこのフォルダで起動する（`~` 展開。Issue #500 Part 5 / #1056）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// cwd の指定を解除する（Issue #1056）
        #[serde(default)]
        clear_cwd: bool,
        /// master のエージェント種別（claude / codex。agy は master 非対応）を設定する
        #[serde(default, skip_serializing_if = "Option::is_none")]
        master_agent: Option<String>,
        /// master_agent の指定を解除して claude 既定へ戻す
        #[serde(default)]
        clear_master_agent: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_effort: Option<String>,
        #[serde(default)]
        clear_model: bool,
        #[serde(default)]
        clear_worker_model: bool,
        /// worker の既定エージェント種別（claude / codex / agy）を設定する
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_agent: Option<String>,
        /// worker_agent の指定を解除して claude 既定へ戻す
        #[serde(default)]
        clear_worker_agent: bool,
        /// `worker_agents.<agent>` を編集する対象エージェント名（agent_* 系の指定に必須）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// 対象エージェントの worker 既定モデル（CLI ネイティブ表記）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_model: Option<String>,
        #[serde(default)]
        clear_agent_model: bool,
        /// 対象エージェントの worker 既定 effort（claude / codex / agy 共通）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_effort: Option<String>,
        #[serde(default)]
        clear_agent_effort: bool,
        /// 対象エージェントの許可プロンプトスキップ（明示 opt-in）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_skip_permissions: Option<bool>,
        /// 対象エージェントの追加 CLI 引数（丸ごと置き換え。空配列でクリア）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_args: Option<Vec<String>>,
        /// worker_model_policy（inherit / delegate / fixed）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_model_policy: Option<String>,
        /// タブ名の命名規則（空文字でクリア）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab_naming_convention: Option<String>,
        /// 環境変数を設定する（KEY=VALUE 形式の配列。Issue #500）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env_set: Option<Vec<String>>,
        /// 環境変数を削除する（キー名の配列。Issue #500）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env_unset: Option<Vec<String>>,
        /// master の既定アカウント名（#504）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        master_account: Option<String>,
        #[serde(default)]
        clear_master_account: bool,
        /// worker の既定アカウント名（#504）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_account: Option<String>,
        #[serde(default)]
        clear_worker_account: bool,
        /// master が引き継ぎを始める ctx 閾値（%。50〜60。範囲外はエラー。#749）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ctx_threshold: Option<u32>,
        #[serde(default)]
        clear_ctx_threshold: bool,
        /// 閾値超過時に tako が master へ引き継ぎを促すか（既定 true。#749）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto_handoff: Option<bool>,
        #[serde(default)]
        clear_auto_handoff: bool,
        /// このプロファイルから spawn した worker で利用上限後の自動復帰を
        /// 既定 ON にするか（既定 false。#822 / FR-2.27）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit_resume: Option<bool>,
        #[serde(default)]
        clear_limit_resume: bool,
        /// codex の `--dangerously-bypass-approvals-and-sandbox` を許可するか（#981）
        #[serde(default)]
        bypass_sandbox: Option<bool>,
        /// claude の会話を Claude 公式の Remote Control へ繋ぐか（#1068）
        #[serde(default)]
        remote_control: Option<bool>,
    },
    /// オーケストレーター: アカウントレジストリの CRUD（Issue #504）。
    /// action: list / show / add / remove
    OrchestratorAccounts {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        config_dir: Option<String>,
        /// true = CLAUDE_CONFIG_DIR を設定しない（既定の資格情報を使う。Issue #512）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inherit: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_effort: Option<String>,
    },
    /// オーケストレーター: worker spawn のレイアウト設定の取得・変更（Issue #165）。
    /// 全パラメータ省略で現在値の取得、いずれか指定でその項目を更新して結果を返す。
    /// policy: "master-reserved"（master の取り分を維持し worker は右側の worker 領域内へ。既定）
    /// / "legacy"（従来の右等分割）。master_ratio: master 側へ残す取り分（0.1〜0.9。既定 0.5）。
    /// algorithm: worker 領域内の配置（"grid" = 十字四分割系 / "spiral" = 縦横交互の半分割）。
    /// min_worker_cols: worker ペイン 1 枚に保証する最小の桁数（#1132。既定 60 / 0 = 保証しない）。
    /// auto_shrink_font: 下限を割るとき worker ペインのフォントを自動で縮めるか（#1439。既定 true）。
    /// min_worker_font_scale: 自動縮小の床（既定サイズに対する比率。0.4〜1.0。既定 0.6）。
    /// **worker を別タブへ逃がす配置は #1439 で廃止**（常に spawn 元と同じタブへ置く）
    OrchestratorLayout {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        policy: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        master_ratio: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        algorithm: Option<String>,
        /// worker ペイン 1 枚に保証する最小の桁数（#1132。0 = 保証しない）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_worker_cols: Option<u16>,
        /// 下限を割るとき worker ペインのフォントを自動で縮めるか（#1439。既定 true）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto_shrink_font: Option<bool>,
        /// 自動縮小の床（既定フォントサイズに対する比率。#1439。0.4〜1.0。既定 0.6）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_worker_font_scale: Option<f32>,
    },
    /// オーケストレーター: worker の spawn（split + エージェント CLI 起動 + プロンプト送信）
    OrchestratorSpawn {
        project: String,
        prompt: String,
        label: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        pane: Option<u64>,
        tab: Option<u64>,
        /// 呼び出し元の TAKO_ORCHESTRATOR_ROLE。複数 master 並行時に pane が stale でも
        /// 正しい master を特定するフォールバック（#109）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_role: Option<String>,
        /// worker のエージェント種別（claude / codex / agy。省略時はプロファイル既定。#120）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// 呼び出しプロセスの pid（#288: pid 祖先辿りで caller を確実に特定）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_pid: Option<u32>,
        /// 委任台帳の task_type（Issue #292。統制語彙。省略時は investigation）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_type: Option<String>,
        /// アカウント名（accounts.yaml のキー。この worker だけ該当 config dir で起動。#504）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<String>,
        /// この worker だけ利用上限後の自動復帰（FR-2.27 / #813）を明示指定する（#822）。
        /// 省略時はプロファイルの `limit_resume` → false
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit_resume: Option<bool>,
    },
    /// オーケストレーター: master が自身の pane/tab/ctx% を取得する（#123 / #193 / #288）。
    /// 解決順序: caller_pid pid 祖先辿り → pane env → stale map → role 検索（複数時エラー）。
    ///
    /// **組み立ては [`Request::orchestrator_self`] の 1 本を通す**（#1516）。`pane` には
    /// 「呼び出し元の手掛かり（env の `TAKO_PANE_ID`）」と「名指しされた対象
    /// （`--pane` / MCP `pane`）」の両方が入りうるが、**名指しのときは
    /// `caller_role` / `caller_pid` を載せない**のが契約。混ぜると受け手が
    /// 上の解決順どおり pid を先に引いて呼び出し元のペインを答える
    OrchestratorSelf {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_role: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_pid: Option<u32>,
    },
    /// オーケストレーター: master の引き継ぎ（#193）
    OrchestratorHandoff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_role: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_pid: Option<u32>,
        /// 後任へ渡すプロジェクト（#915）。省略時はプロファイルの担当 + 稼働 worker から推定
        #[serde(default, skip_serializing_if = "Option::is_none")]
        projects: Option<Vec<String>>,
    },
    /// オーケストレーター: 引き継ぎファイルの管理（#915）。
    /// `handoff/projects/<key>.md` の一覧・読み・書きと、旧形式からの自動移行
    OrchestratorHandoffFiles {
        /// list / show / write / migrate
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
    },
    /// オーケストレーター: worker の状態確認。`tmux_session` 指定時は pane が gone でも
    /// tmux session 経由で recent_output を取得する。
    /// #390: `worker`（レジストリ ID）指定で pane_id を省略可能。pane_id 指定でも
    /// session_id / tmux_session の欠けはレジストリから自動補完される
    OrchestratorWorkerStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane_id: Option<u64>,
        session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tmux_session: Option<String>,
        /// worker レジストリの ID（#390。pane_id と排他。両方指定時は worker 優先）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker: Option<String>,
    },
    /// オーケストレーター: 非同期 run の開始（#121 / #1745）。spawn して即
    /// `{run_id, pane_id, spawned_by, tmux_session}` を返し、完了待ちは GUI プロセスの
    /// バックグラウンドで回す（`OrchestratorRunStatus` / `OrchestratorRunResult` で追う）。
    ///
    /// **dispatch ではなく受け口（`ipc::submit`）が処理する**: spawn と完了待ちの
    /// ポーリングは UI スレッドの dispatch を往復するので、UI スレッドの上では待てない。
    /// 受け口は GUI プロセスにしか無いので、HTTP MCP・stdio ブリッジ（IPC 経由）の
    /// どちらから頼んでもレジストリは GUI 側の 1 つになる。欄は `wait::RunOptions` と 1:1
    OrchestratorRunStart {
        project: String,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_role: Option<String>,
        timeout_seconds: u64,
        auto_close: bool,
        output_lines: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<String>,
        /// 起動直後の待ち（ミリ秒）。省略時は run の既定（`wait::RUN_INITIAL_DELAY`）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_delay_ms: Option<u64>,
        /// ポーリング間隔（ミリ秒）。省略時は run の既定（`wait::RUN_INTERVAL`）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        interval_ms: Option<u64>,
    },
    /// オーケストレーター: 非同期 run の進捗照会（#121）。
    /// run_id が不明なら Err。run_id 省略時は全 run の一覧を返す
    OrchestratorRunStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<String>,
    },
    /// オーケストレーター: 完了した非同期 run の結果回収（#121）。
    /// 未完了なら `phase: "running"` を返す。完了済みなら出力取得 + auto_close +
    /// レジストリから除去
    OrchestratorRunResult { run_id: String },
    /// オーケストレーター: worker の選択肢ダイアログへの応答（#319 → #748 で一般化）。
    /// ダイアログが画面上に存在することを検証してから選択キーを送る。
    /// 不在時はエラー（誤爆防止）
    OrchestratorRespond {
        pane_id: u64,
        /// 選択肢の番号（画面の番号 or 1-based の順番）／ラベルの部分一致／
        /// "yes"/"no" エイリアス。**省略すると送信せず構造だけ返す**（下見。#748）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        choice: Option<String>,
        /// 呼び出し元の TAKO_ORCHESTRATOR_ROLE（監査ログ用）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_role: Option<String>,
    },
    /// オーケストレーター: worker の報告内容を取得する（#364）。
    /// 第 1 層 scrollback（全 agent 共通）+ 第 2 層 transcript アダプタ（claude 等）。
    /// #390: `worker`（レジストリ ID）指定で pane_id を省略可能。pane 消失時は
    /// レジストリの tmux_session / session_id 経由で取得を継続する
    OrchestratorReport {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane_id: Option<u64>,
        /// スクロールバック取得行数（既定 2000）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<usize>,
        /// transcript から取得する直近 assistant メッセージ件数（#374。既定 1）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        messages: Option<usize>,
        /// worker レジストリの ID（#390。pane_id と排他。両方指定時は worker 優先）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker: Option<String>,
    },
    /// オーケストレーター: worker レジストリの一覧（#390）。
    /// spawn 済み worker をペインの生死と無関係に列挙する（tako 再起動後も追跡可能）。
    /// 既定は active のみ、`all` = true で closed も含める
    OrchestratorWorkers {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        all: Option<bool>,
    },
    /// オーケストレーター: supervisor の操作（Issue #401）。
    /// action: status / set_mode / history
    OrchestratorSupervisor {
        /// status: 現在の設定と状態。set_mode: モード変更。history: 復旧履歴
        action: String,
        /// set_mode 時のモード（auto / notify_only / off）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        /// set_mode 時の auto_resume_dead 設定
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto_resume_dead: Option<bool>,
        /// set_mode 時の max_retries 設定
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_retries: Option<u32>,
        /// history: 返す件数（既定 20）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<usize>,
    },
    /// オーケストレーター: 委任台帳の操作（Issue #292）。
    /// action: list / stats / record / amend
    OrchestratorLedger {
        action: String,
        /// record / amend 対象のエントリ ID
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// record: 検収結果（pass / rework / fail）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outcome: Option<String>,
        /// record: 差し戻し回数
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rounds: Option<u32>,
        /// record / amend: メモ
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        /// list: フィルタ用 project
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        /// list: フィルタ用 task_type
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_type: Option<String>,
        /// list: 返す件数の上限
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// リモートアクセス API サーバーの起動（ループバック TCP + Tailscale Serve。
    /// #287 P1-2 → #1038）。
    /// Tailscale が未セットアップ（未導入・未ログイン・HTTPS 未有効等）なら
    /// 不足項目を列挙して起動を拒否し、`tako remote setup` へ誘導する
    RemoteStart {},
    /// リモートアクセス API サーバーの停止。`force` = true で SIGKILL
    RemoteStop {
        #[serde(default)]
        force: bool,
    },
    /// リモートアクセス API サーバーの状態取得。
    /// 応答にトークンは含まれない（#283 で長寿命 bearer token を全廃。
    /// 接続時の認証は機器ペアリング二層認証が行う）
    RemoteStatus,
    /// エージェント一覧（`claude agents --json` プロキシ + tmux ペイン対応付け。Issue #23）
    RemoteAgents,
    /// Claude Code の会話ログ（transcript）の末尾 `tail` 件を正規化して取得（Issue #23）
    RemoteMessages {
        session_id: String,
        tail: Option<usize>,
    },
    /// ペインのスクロールバック履歴をプレーンテキストで取得（Issue #42 履歴レイヤー用）
    RemoteScrollback { pane_id: String, lines: Option<u32> },
    /// ペアリング済み端末の管理（#283 / #1452）。`action`:
    /// - "list": 登録済み端末と保留中の要求（ペアリング・権限の更新）を一覧
    /// - "revoke": `device_id` の登録を失効（接続中なら即時切断）
    /// - "role": `device_id` の role を `role` へ**弱める**（#1452）
    ///
    /// **role を上げる操作はここに存在しない**: ペアリングの承認も権限の昇格も
    /// Mac 画面（承認ダイアログ / 設定 → リモート）でのみ行う
    /// （AI フルコントロール不変条件の例外。`.agent/requirements.md` FR-6.5 / FR-6.21）。
    /// `action="role"` に現より強い role を渡すと 403 相当のエラーで断る —— 経路自体は
    /// 1:1 で在るので「上げられない」ことを CLI / MCP から**実測できる**
    RemoteDevices {
        action: String,
        device_id: Option<String>,
        /// `action="role"` の行き先（observe / interact / manage / admin）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// リモート閲覧のショートカット（お気に入り）の管理（#1451）。`action`:
    /// - "list": 既定（`~` / Desktop / Downloads）+ 登録分を一覧
    /// - "add": `path`（絶対パス）を足す。`name` で表示名を明示できる（**冪等**）
    /// - "remove": `path`（id でもパスでもよい）を消す
    ///
    /// 正本は `tako_core::remote_shortcuts`。PWA（`/api/files/shortcuts`）・CLI
    /// （`tako remote shortcuts`）・MCP がこの 1 実装を通る
    RemoteShortcuts {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// リモートアクセスの対話セットアップ（Issue #286 弾6）。
    /// Tailscale の導入状態を検証し、serve 設定と QR PNG 生成まで行う。
    /// `action`:
    /// - "run": ウィザードを実行（非対話。`answers` で制御）
    /// - "check": setup 状態のチェックのみ（変更なし）
    RemoteSetup {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answers: Option<serde_json::Value>,
    },
    /// Web ビューペインの操作（FR-3.8、Issue #155）。ネイティブ webview
    /// （macOS = WKWebView）をペインとして表示・管理する。`action`:
    /// - "open": `url` を新しい Web ビューペインで開く（`pane` を `direction` 方向に分割）
    /// - "list": 全 Web ビュー（表示中 + dock 退避中）の一覧
    /// - "show": dock 退避中の `id` をペインへ呼び出す（`pane` を `direction` 方向に分割）
    /// - "hide": 対象をペインから外して dock へ退避する（ページは生きたまま）
    /// - "close": 対象を完全に破棄する（表示中ならペインも閉じる）
    /// - "navigate": `to`（"back" / "forward" / "reload" / URL）でページ遷移
    /// - "eval": `js` を非同期評価し `token` を返す（結果は "eval_result" で回収）
    /// - "eval_result": `token` の評価結果を回収する（未完なら pending: true）
    /// - "read": URL・タイトル・読み込み状態を返す
    ///
    /// 対象解決（hide / close / navigate / eval / eval_result / read）: `id` 優先、
    /// 次に `pane`（そのペインに表示中の Web ビュー）、どちらも省略時は
    /// 表示中の Web ビューが 1 つだけならそれ
    Web {
        action: String,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        id: Option<u64>,
        #[serde(default)]
        pane: Option<u64>,
        #[serde(default)]
        direction: Option<Direction>,
        #[serde(default)]
        to: Option<String>,
        #[serde(default)]
        js: Option<String>,
        #[serde(default)]
        token: Option<u64>,
        /// open/show で新ペインにフォーカスを移すか（省略時は false = 元ペインを維持）
        #[serde(default)]
        focus: Option<bool>,
    },
    /// アプリ内更新の診断・実行（Issue #36 + #50 + #403 チャンネル制）。
    /// `action` 省略 or `"status"` → 配布系統・現在バージョン・チャンネル・重複 CLI の診断情報。
    /// `"check"` → GitHub Releases を問い合わせて最新版の有無を返す（更新しない）。
    ///   `channel` = "stable" / "test" で絞り込み、省略で全チャンネル同時チェック。
    /// `"apply"` → 配布系統に応じた更新を実行する（再起動は UI 側の責務）。
    ///   `channel` = "stable"（既定）/ "test" で対象チャンネルを指定。
    /// `"apply-zip"` → 配布系統を問わず zip 経由で強制更新する（brew 失敗時のフォールバック）。
    /// `"repair"` → broken-brew 状態を修復する（brew install --cask --force で台帳を再締結）。
    /// `"open"` → アップデート専用画面を開く（Issue #616）。
    /// `"card"` → 上部通知カードの状態（表示中か / 案内中バージョンのキー）。
    /// `"card-dismiss"` → カードを閉じ、そのバージョンは以後通知しない（settings.json へ永続化）。
    /// `"card-show"` → 抑止を解除してカードを出し直す
    Update {
        #[serde(default)]
        action: Option<String>,
        #[serde(default)]
        channel: Option<String>,
    },
    /// フルディスクアクセス (FDA) の状態確認と設定画面を開く操作（Issue #118）。
    /// `action` = "status"（既定）/ "open"（システム設定を開く）
    Fda {
        #[serde(default)]
        action: Option<String>,
    },
    /// setup のアップデート追従状況の照会（Issue #94）。
    /// 適用済みリビジョン・現在リビジョン・未適用の setup 関連変更の一覧を返す。
    /// 適用自体は `tako setup`（自動適用、個別見直しは --review）が行い、これは読み取り専用
    SetupChanges,
    /// ゼロスタート導入の状態照会と実行（Issue #868 / #1057 / #989）。
    /// `action` = "status"（既定・読み取り専用）/ "status-all"（3 系統ぶんを一度に。
    /// **読み取り専用**）/ "install"（エージェント CLI の導入）/
    /// "path"（ランチャーを PATH へ通す）/ "undo-path"（置いた PATH ブロックを取り除く）/
    /// "handoff"（自動導入が通らないときの引き継ぎ計画。**読み取り専用**）
    SetupBootstrap {
        #[serde(default)]
        action: Option<String>,
        /// 対象のエージェント CLI（claude / codex / agy）。省略で claude（#989）
        #[serde(default)]
        agent: Option<String>,
        /// install で実行せず計画だけ返す
        #[serde(default)]
        dry_run: Option<bool>,
        /// handoff で「なぜ代行できなかったか」を指示文へ載せる（#1057）
        #[serde(default)]
        reason: Option<String>,
    },
    /// 任意依存ツール（tmux / git / tailscale）の検出とその場導入（Issue #88 / #1057）。
    /// `action` = "status"（既定・読み取り専用）/ "install"（未導入のものを導入）
    SetupDeps {
        #[serde(default)]
        action: Option<String>,
        /// 対象の実行ファイル名。省略で未導入のものすべて
        #[serde(default)]
        dep: Option<String>,
        /// install で実行せず計画だけ返す
        #[serde(default)]
        dry_run: Option<bool>,
        /// 管理者の確認（Windows の UAC）が出うる導入への利用者の同意（#2433）。
        /// true のときだけ起こす（省略 = 同意なし = 起こさず `consent_required` に載せる）
        #[serde(default)]
        consent: Option<bool>,
    },
    /// 利用可能なモデル一覧の照会（Issue #1002。**読み取り専用**）。
    /// `agent` 省略で全系統。取得手段は各 CLI の一覧コマンド（codex = `codex debug models` /
    /// agy = `agy models`）で、持たない系統（claude）は同梱の既知リスト + 取得不可の明示。
    /// 選んだ値の反映は `OrchestratorProfiles`（`--model` / `--effort`）が担当する
    SetupModels {
        #[serde(default)]
        agent: Option<String>,
    },
    /// setup を非対話実行する（Issue #262）。answers は CLI `tako setup --answers` と同じ JSON。
    SetupRun {
        #[serde(default)]
        answers: Option<serde_json::Value>,
    },
    /// tako が外へ書いた連携（agent への MCP 登録・指示ファイルの同期ブロック・mod の skills・PATH ほか）を
    /// 外し、data dir は残す（Issue #2788。CLI `tako setup undo`・MCP `tako_setup` の `undo`）。
    /// 処理はプロセス内で完結する（GUI の状態に触らない）
    SetupUndo {
        /// 外さずに「何を外すか」だけを返す
        #[serde(default)]
        dry_run: Option<bool>,
    },
    /// エージェント共通ルールの同期（Issue #136）。
    /// `action` = "sync"（同期実行）/ "status"（状態確認）
    AgentsSyncRules {
        #[serde(default)]
        action: Option<String>,
        /// 正本パスの一時上書き（config.yaml の設定より優先。省略時は設定値）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        /// 対象エージェントの絞り込み（省略時は設定値、設定値も無ければ全対象）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        targets: Option<Vec<String>>,
    },
    /// スリープ防止機能の状態確認・設定変更（Issue #173 + #218 蓋閉じ対応）。
    /// `action` = "status"（既定）/ "set"（モード・電源条件の変更）
    ///          / "install-lid-sleep"（sudoers 登録）/ "remove-lid-sleep"（sudoers 削除）
    ///          / "open-battery-settings"（System Settings フォールバック）
    SleepGuard {
        #[serde(default)]
        action: Option<String>,
        /// スリープ防止モード: "off" / "on" / "while-agents-running"
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        /// 電源条件: "ac-only" / "always"
        #[serde(default, skip_serializing_if = "Option::is_none")]
        power_condition: Option<String>,
        /// 蓋閉じ防止モード: "off" / "while-agents-running"（#218）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lid_sleep_mode: Option<String>,
        /// 蓋閉じ継続の電源条件: "ac-only"（既定）/ "always"（#1473）。
        /// アイドルスリープ側の `power_condition` とは別の軸
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lid_power_condition: Option<String>,
        /// 蓋閉じ継続をバッテリーで続けるときの残量下限（%。#1473。既定 20）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lid_battery_floor: Option<i64>,
    },
    /// UI テーマの状態確認・切替（Issue #217。ライト/ダーク）。
    /// `action` = "status"（既定）/ "set"（`mode` へ変更）/ "toggle"（反転）。
    /// 変更は settings.json に永続化され、GUI に即時反映される
    Theme {
        #[serde(default)]
        action: Option<String>,
        /// テーマモード: "dark" / "light" / プリセット名（set 時に必須）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        /// 色操作の対象: "dark" / "light" / プリセット名（省略 = 現在の theme）。
        /// colors もこのテーマの色を返す（いまのテーマに依らない。#2321）。知らない名前は
        /// colors も書き込みも同じ文言のエラーで、書き込みは何も書かない（#2331）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        /// set-color / reset-color の色名（58 キー）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        /// set-color の "#RRGGBB"
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        /// save-preset / delete-preset のプリセット名
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// set-font のフォントファミリー
        #[serde(default, skip_serializing_if = "Option::is_none")]
        font_family: Option<String>,
        /// set-font のフォントサイズ
        #[serde(default, skip_serializing_if = "Option::is_none")]
        font_size: Option<f32>,
    },
    /// プラットフォーム対応マトリクスの参照（Issue #515 / #467）。
    /// どの機能がどのプラットフォームで使えるか・縮退しているかを返す。
    /// Windows 上の master が自環境の制約を自己認識するために使う
    /// agent 能力マトリクスの参照（Issue #982）
    AgentSupport {
        /// "claude" / "codex" / "agy" / "local"（省略時は全系統ぶんの表）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// "supported" / "degraded" / "pending" / "unsupported"（省略時は全件）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
    },
    Platform {
        /// "macos" / "windows"（省略時は実行中のプラットフォーム）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        platform: Option<String>,
        /// "supported" / "degraded" / "pending" / "unsupported"（省略時は全件）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        /// リリースノート用の Known limitations 節を併せて返す（Issue #594）
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        known_limitations: bool,
    },
    /// master の手順書を引く（Issue #1154）。system prompt から外に出した手順の全文を
    /// **引く条件が満たされたときだけ**取得する。`topic` 省略で一覧
    OrchestratorGuide {
        /// 引く topic（省略時は一覧）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        topic: Option<String>,
        /// プレースホルダを解決するプロファイル（省略時は呼び出し元の role → default）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// 呼び出し元の `TAKO_ORCHESTRATOR_ROLE`（プロファイル解決に使う）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_role: Option<String>,
        /// 対象ペイン ID（#1453。採用でペインの role ラベルが変わるので、
        /// env が既定のままでも採用後のプロファイルでプレースホルダを解ける）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        /// 呼び出し元 pid（#1453。ペイン解決の第 1 手段）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_pid: Option<u32>,
    },
    /// テスト・検証プロセスが一時ディレクトリへ残した使い捨て dir の掃除（Issue #1296 / #1312）。
    ///
    /// 対象は `<TMPDIR>` 直下の `tako-test-data-<pid>`（cargo test の data dir）/
    /// `tako-agent-config-<pid>`（検証プロセスのエージェント設定）/
    /// `tako-test-scratch-<pid>`（テスト本体の使い捨て作業ディレクトリ）/
    /// `tako-test-orchestrator-<pid>` / `tako-test-supervisor-<pid>`（オーケストレーターの
    /// テスト隔離先）で、**所有プロセスが生きていないものだけ**。
    /// 既定は dry-run（`apply` で実削除）
    TestResidue {
        /// 判定どおりに実際に削除する（既定 false = 1 つも消さない）
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        apply: bool,
    },

    /// 起動時ロードの予算（Issue #1139）。AI が起動した瞬間に強制ロードされるもの
    /// （グローバル指示・`AGENTS.md` と `@import` チェーン・system prompt・引き継ぎ）を
    /// 棚卸しし、種別ごとの上限と突き合わせる。
    ///
    /// `action` = "check"（既定・何も書き換えない）/ "fix"（自動で直せるものだけ直す）。
    /// 自動で直せるのは `## YYYY-MM-DD` が並ぶ作業ログの archive 移送だけで、
    /// 残りは `proposals` として直し方を返す
    ContextBudget {
        /// "check"（既定）/ "fix"
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<String>,
        /// 対象のフォルダ（省略時は呼び出し元ペインの cwd）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// system prompt / 引き継ぎを見るプロファイル（省略時は default）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// fix のとき、書き込まずに移送予定だけを返す
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// 呼び出し元ペイン（cwd 省略時の基準）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// tako mod（Claude Code の mod 連携。FR-2.42 / Issue #1879）。
    /// `action` = "status"（既定）/ "on" / "off" / "band-on" / "band-off" / "ui" / "install" /
    /// "uninstall" / "report"。
    ///
    /// `report` は mod が `tako mod report`（stdin の JSON）から送る状態報告で、`report` に
    /// 報告本体、`pane` に送り主（CLI が `TAKO_PANE_ID` から埋める）、`ancestry` に送り主の CLI
    /// 自身から上へ近い順の pid（#2559。GUI がペインの外で起こした claude の報告を見分ける。unix だけ）が入る。
    /// **MCP には載せない**（AI が叩くと自分の状態を偽れるだけ。理由は FR-2.42）。
    /// `ui` は定型の UI 設定 ui.json の操作（#1960。`action` = "ui" のときだけ読む）。
    /// `dry_run` は install / uninstall のとき判断だけ返して何も書かない（#1959）
    Mod {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ancestry: Option<Vec<u32>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ui: Option<tako_core::claude_mod_ui::UiRequest>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
    },
    /// シェル統合（OSC 7 / 133）の状態の確認（Issue #525 / #467 / #2432）。
    /// `action` = "status"（既定）/ "install"（スクリプトの書き出し）/
    /// "uninstall"（以前の版が `$PROFILE` に置いた管理ブロックを外す）。
    ///
    /// どの OS もユーザーのファイルを書かない: unix は環境変数の注入、Windows はペインの
    /// PowerShell の起動引数で読ませる（#2432）。
    /// **器（永続バックエンド）が OSC を通さないと届け方が整っていても効かない**ので、
    /// 応答の `effective` と `blocked_by_backend` でそこまで判る
    ShellIntegration {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<String>,
    },
    /// UI 表示言語の状態確認・切替（Issue #435。日英 i18n）。
    /// `action` = "status"（既定）/ "set"（`value` へ変更）。
    /// 変更は settings.json に永続化され、GUI に即時反映される
    Lang {
        #[serde(default)]
        action: Option<String>,
        /// 言語設定: "system"（OS ロケール追従）/ "ja" / "en"（set 時に必須）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    /// UI 表示モードの状態確認・切替（Issue #691 / #694。GUI ライク表示）。
    /// `action` = "status"（既定）/ "set"（`mode` へ変更）/ "toggle"（反転）/
    ///            "release"（`pane` をターミナル表示に。揮発）/ "restore"（解除を戻す）。
    /// set / toggle は settings.json に永続化され、全ウィンドウへ即時反映される。
    /// release / restore は永続化しない（再起動で GUI 表示に戻る）
    UiMode {
        #[serde(default)]
        action: Option<String>,
        /// 表示モード: "terminal" / "gui"（set 時に必須）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        /// release / restore の対象ペイン（省略時は呼び出し元ペイン）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// エラーレポートの自動送信（テレメトリ）の状態確認・切替（Issue #333）。
    /// `action` = "status"（既定）/ "on" / "off"。設定は settings.json に永続化される
    Telemetry {
        #[serde(default)]
        action: Option<String>,
    },
    /// ステータスバーの利用制限表示サービスの状態確認・切替（Issue #321）。
    /// `action` = "status"（既定）/ "set"（`service` へ変更）。
    /// 変更は settings.json に永続化され、GUI に即時反映される
    LimitService {
        #[serde(default)]
        action: Option<String>,
        /// サービス名: "claude" / "codex" / "agy"（set 時に必須）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        service: Option<String>,
    },
    /// ファイルツリーへのフォルダ追加・削除・一覧（#134）と git ステータスの取得（#1009）。
    /// AI が作業対象プロジェクトのフォルダをファイルツリーに明示追加する。タブ単位スコープ
    TreeFolder {
        /// "add" / "remove" / "list" / "roots" / "git-status"
        ///
        /// "roots" は**全タブ**のツリールート（各ペインの cwd + ピン留めフォルダ）を
        /// 返す（#1079。リモートのファイル API の認可の正）
        action: String,
        /// 追加・削除するフォルダの絶対パス（list 時は省略可。
        /// git-status では対象を 1 フォルダへ絞る指定として使える）
        path: Option<String>,
        /// 対象タブ ID（省略時は pane の属するタブ）
        tab: Option<u64>,
        /// 呼び出し元ペイン（タブ解決用）
        pane: Option<u64>,
        /// git-status: 返すエントリ数の上限（既定 500。超えたら `truncated` が true）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// ファイルツリーの選択を読む・選ぶ・キーと同じ操作をする（FR-3.40 / #1908）。
    ///
    /// どちらも省略 = いま効いている選択を返す（何も変えない）/ `path` = その行だけを選ぶ
    /// （行を押したのと同じ。開かない）/ `key` = 選んでいる行の上でそのキーを押したのと同じ
    /// （`tako_core::tree_select::Key` の名前。画面の ↑ / ↓ / ← / → / Enter / ⇧↑ / ⇧↓ /
    /// ⇧⌘↑ / ⇧⌘↓ もここを通る）。ツリーはアクティブタブのものだけ（`tab` は照合だけ）。
    /// CLI `tako tree selection [<path>] [--key K]` / MCP `tako_tree_folder` の `action=selection`
    TreeSelection {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u64>,
    },
    /// セッションカタログの参照と復元（Issue #112 A）。
    /// `action`:
    /// - "list": カタログ一覧（`role` / `project` で絞り込み、`limit` 件まで）
    /// - "show": `id`（session_id の前方一致可）のメタ + 会話冒頭の抜粋
    /// - "resume": `id` の会話を新しいペインで復元する（該当 cwd でシェルを起動し
    ///   `claude --resume <session_id>` を注入。claude セッションのみ対応）。
    ///   配置は `pane`（省略時は呼び出し元）を `direction`（省略時は右）へ分割、
    ///   `tab` 指定時はそのタブのフォーカスペインの隣
    /// - "usage": 利用制限（5h / 7d）の観測の要約（ログインごとの最新の % と観測の点数。
    ///   usage 分析 S1 #2200）と、期間の中の使用量の内訳（トークン 5 成分・API 換算・応答数・会話数を
    ///   `by` の段で束ねる。S2 #2201。`window` は期間、`account` / `project` は絞り込み、`limit` は段の上位）。
    ///   `tako_control::usage::usage_payload` の 1 実装 = CLI `tako usage` と同じ。
    ///   `issue` は主の Issue の絞り込み、`show: true` は同じ段・期間・絞り込みで右パネルの
    ///   usage ビューを開く（#2203。答えは同じ内訳 + `shown`）
    Sessions {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<Direction>,
        /// usage の段（#2201）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<String>,
        /// usage の期間（#2201）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<String>,
        /// usage の tako アカウントの絞り込み（#2201）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<String>,
        /// usage の主の Issue の絞り込み（`2203` / `#2203` / `none`。#2203）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<String>,
        /// usage を右パネルの usage ビューでも開く（#2203）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show: Option<bool>,
    },
    /// ペインの平文ターミナルログの参照・設定（Issue #112 B）。
    /// `action`:
    /// - "list": ログファイル一覧（ペイン ID・サイズ・更新時刻）
    /// - "read": ログの末尾 `lines` 行（既定 200）。対象は `pane`（クローズ済み可）
    ///   または `session_id`（カタログ経由でそのセッションの端末ログを引く）
    /// - "status": 有効/無効・上限・保存先の取得
    /// - "set": `enabled` / `max_mb` / `total_max_mb` の変更（設定は永続化）
    Logs {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_mb: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total_max_mb: Option<u64>,
    },
    /// ディレクトリを指定して新タブ・ペインを開く（#20）。
    /// ファイルツリーにも自動追加する
    OpenDir {
        /// 相対パスは `pane` の cwd 基準（#3076。無ければ断る）
        path: String,
        /// 新タブにフォーカスを移すか（省略時は true = ユーザー操作の既定）
        #[serde(default)]
        focus: Option<bool>,
        /// 相対の `path` の基準のペイン（#3076。MCP は呼び出し元を埋める）。
        /// 省略時は wire に現れない（旧クライアントの JSON がそのまま通る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// SSH ホストに接続するペインを開く（#20）。
    /// `host` は ~/.ssh/config の Host 名。
    ///
    /// #919: 接続の失敗を**画面に残す**（旧実装は ssh が即死するとペインごと消え、
    /// 理由がどこにも残らなかった）。`remote_dir` を渡すと接続後にそのフォルダへ
    /// `cd` する（「リモートからフォルダを開く」からの導線）
    ///
    /// #1006: **開き先を選べる**（既定 = `split` = いま開いているタブへ新ペイン）。
    /// 従来の既定は新タブ（`tab`）だったが、ユーザーの実利用で「原則いまのタブに
    /// 新ペインで出したい」と分かったので既定を変えた。`pane` は**すでにあるペインを
    /// そのまま SSH にする**（ペイン ID が変わらない = ペインの右クリックメニュー用）
    OpenRemote {
        host: String,
        #[serde(default)]
        focus: Option<bool>,
        /// 接続後に `cd` するリモートのパス（#919 要件 4）
        #[serde(default)]
        remote_dir: Option<String>,
        /// 開き先（#1006。省略時 = `split`）
        #[serde(default)]
        target: Option<tako_core::remote_open::RemoteOpenTarget>,
        /// 対象ペイン（#1006。`target=pane` は SSH 化するペイン / `target=split` は
        /// 分割元。省略時は呼び出し元ペイン、それも無ければフォーカス中のペイン）
        #[serde(default)]
        pane: Option<u64>,
        /// 対象タブ（#1006。`target=split` のとき、そのタブのフォーカス中ペインを
        /// 分割元にする。省略時はアクティブタブ）
        #[serde(default)]
        tab: Option<u64>,
        /// 分割方向（#1006。`target=split` のとき。省略時は右）
        #[serde(default)]
        direction: Option<Direction>,
    },
    /// SSH config の Host 一覧を返す（#20）
    SshHosts,
    /// リモート（SSH 先）のフォルダをワークスペースとして開く・閉じる・覗く
    /// （#919 / #65。Zed / VSCode の Remote SSH 相当）。
    ///
    /// `action`:
    /// - `"open"`: `host` に接続し、`path`（省略時はリモートのホーム）を
    ///   ファイルツリーのルートとして開く。**接続に失敗したら開かずに理由を返す**。
    ///   #1041: ツリーの**先頭**（ローカルより前）に出し、同じタブへ SSH 済み +
    ///   `cd` 済みのターミナルペインも用意する（`terminal: false` で抑止）
    /// - `"close"`: 開いているリモートフォルダを閉じる（既定は**全タブ横断**。
    ///   `path` 省略でそのホストの全部、`all` でホスト指定なしに全部、
    ///   `tab` で 1 タブへ絞る）
    /// - `"list"`: 開いているリモートフォルダの一覧（読み込み状態つき）
    /// - `"ls"`: リモートのディレクトリを一覧する（**ツリーを開かずに覗ける**。
    ///   AI がリモートの構造を把握するための経路 = #65 要件 5）
    /// - `"open-file"`: リモートのファイルをプレビューで開く（SFTP で取得 → 読み取り専用）
    /// - `"ssh-pane"`: そのフォルダを cwd にした SSH ペインを開く（#919 要件 4）
    /// - `"auto"`: ペインの `ssh` 検知による自動追加の状態（`enabled` で切替）。#976
    RemoteFolder {
        action: String,
        #[serde(default)]
        host: Option<String>,
        #[serde(default)]
        path: Option<String>,
        /// 対象タブ（省略時はアクティブタブ）
        #[serde(default)]
        tab: Option<u64>,
        /// 新しく作ったペイン・タブへフォーカスを移すか（省略時 true）。
        /// `open-file` / `ssh-pane` と、#1041 で `open` が用意するターミナルに効く
        #[serde(default)]
        focus: Option<bool>,
        /// `close` でホスト指定なしに全部閉じる
        #[serde(default)]
        all: bool,
        /// `push` で競合を承知のうえ上書きする（#966）
        #[serde(default)]
        force: bool,
        /// `auto` の切替（省略で現在値の照会だけ。#976）
        #[serde(default)]
        enabled: Option<bool>,
        /// `open` でターミナルも同じホストへ繋ぐか（#1041。**省略時 = true**）。
        ///
        /// フォルダを開いたら SSH 済み + そのフォルダへ `cd` 済みのペインが同じタブに
        /// 用意される（VSCode Remote 相当）。同じホストへ繋がった生きたペインが
        /// あれば作らない。`false` にすると開くだけ（あとから
        /// `remote-folder ssh-pane` で繋げる）
        #[serde(default)]
        terminal: Option<bool>,
    },
    /// 最近開いた項目の一覧・クリア（#20）。
    /// `action`: "list" / "clear"
    RecentItems { action: String },
    /// タスクチェックポイントの操作（Issue #242）。
    /// `action`:
    /// - "checkpoint": チェックポイントを記録・更新する。task_id 省略時は自動採番
    /// - "list": 一覧（phase で絞り込み可）
    /// - "resume": task_id のチェックポイントから新ペインで再開する
    /// - "update": 既存チェックポイントの phase を変更する（watch ループの自動遷移用）
    TaskCheckpoint {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phase: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_commit: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt_head: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        suspended_reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// resume の分割元ペイン（省略時は呼び出し元）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume_pane: Option<u64>,
        /// resume の分割先タブ
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<u64>,
        /// resume 時にモデルを変更する
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume_model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_role: Option<String>,
    },
    /// ユーザー向けタスクの操作（Issue #1450）。**人がやること**の正本。
    /// AI のタスク（[`Request::TaskCheckpoint`] / [`Request::TaskGate`]）とは別物で、
    /// `action` は CLI（`tako todo <action>`）・MCP（`tako_todo`）と 1:1。
    ///
    /// `action`:
    /// - "add": 起票（`title` 必須）
    /// - "list": 一覧（既定は未完了のみ。`open_count` がバッジの正本）
    /// - "show": 1 件
    /// - "update": 部分更新（指定した項目だけ置き換える）
    /// - "done" / "dismiss": 状態遷移
    /// - "respond": ユーザーの返答（`decision` + `comment`）を積み、起票 master へ配送する
    UserTask {
        action: String,
        /// 対象のタスク id（`u-N`）。add / list では使わない
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        /// review / confirm / permission / post / other
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        /// list の絞り込み（open / done / dismissed）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        /// list で status の絞り込みを外す
        #[serde(default, skip_serializing_if = "Option::is_none")]
        all: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        /// 添付。update では**置き換え**。相対パスは `pane`（起票元）の cwd で絶対にしてから保存する
        /// （#3076。`pane` が無い・cwd が分からなければ断る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        attachments: Option<Vec<String>>,
        /// コピー用テキスト（`ラベル=本文`）。update では**置き換え**
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copy_texts: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        links: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        due: Option<String>,
        /// respond の判断（approve / reject / needs_change / answered）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        decision: Option<String>,
        /// respond の自由記述
        #[serde(default, skip_serializing_if = "Option::is_none")]
        comment: Option<String>,
        /// respond がどこから来たか（pc / pwa / cli / mcp）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        via: Option<String>,
        /// 起票元の名乗り・ペイン解決（呼び出し元が埋める）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_role: Option<String>,
    },
    /// 受け入れゲートの操作（Issue #244）。
    /// `action`:
    /// - "set": ゲートの定義（criteria の一括設定）
    /// - "show": ゲートの参照（criteria + status + evidence）
    /// - "record_results": criterion の判定結果を記録する（check の結果永続化用）
    TaskGate {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<String>,
        /// criteria の JSON 配列（set 用）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        criteria_json: Option<String>,
        /// 判定結果の JSON 配列（record_results 用）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        results_json: Option<String>,
        /// Command 述語の実行 cwd（set 用）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// true のとき、全 Passed で checkpoint.phase を Done に遷移させる
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sync_checkpoint: Option<bool>,
        /// 相対の `cwd` の基準のペイン（#3084。絶対にしてから保存する）。
        /// MCP は呼び出し元を載せる。CLI は呼び手の cwd で絶対にしてから送るので無し（無ければ相対を断る）。
        /// 省略時は wire に現れない（旧クライアントの JSON がそのまま通る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_pane: Option<u64>,
    },
    /// 対話コマンドのペイン委譲（Issue #305）。split → タイトル設定 → コマンド投入を
    /// アトミックに実行し、pane_id を返す。コマンドは exit code 回収マーカーでラップされる
    RunInteractive {
        pane: Option<u64>,
        tab: Option<u64>,
        /// 実行するコマンド文字列（シェル経由で実行される）
        command: String,
        /// ユーザーへの入力案内（タイトルに「要入力: <hint>」として表示）
        input_hint: Option<String>,
        direction: Option<Direction>,
        /// 新ペイン側の取り分（0.0–1.0、省略時 0.3）
        ratio: Option<f32>,
        /// 完了後の自動 close 方針。
        /// "success"（既定）= exit 0 で自動 close / "always" = 常に close / "never" = 残す
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto_close: Option<String>,
    },
    /// run-interactive で起動したペインの完了状態を問い合わせる（Issue #305）。
    /// 終了コードは側路ファイルから読み、側路を持たないペインだけ画面のマーカーを探す
    /// （#1657 / #1778。`dispatch::run_pane_exit_code`）。見つかれば exit code を返す。
    /// `tako split --command` の失敗で止まったペインにも効く（#1778）。
    /// auto_close 方針に従い、完了済みペインを自動 close する
    RunInteractiveStatus {
        pane: u64,
        /// true のとき完了を待たず現在の状態だけ返す（既定 false = マーカー検出まで待つ。
        /// ただし即座に帰る実装で、AI がポーリングする想定）
        #[serde(default)]
        no_wait: bool,
    },

    /// Code Runner: ファイル内宣言/拡張子既定でコマンドを解決し新ペインで実行（FR-3.18, #453）
    Run {
        /// 実行対象ファイルパス（相対パスは pane の cwd 基準で解決）
        path: String,
        pane: Option<u64>,
        tab: Option<u64>,
        /// 実行プロファイル名（省略時は既定プロファイル）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// コマンド上書き（最優先）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<Direction>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ratio: Option<f32>,
        /// "success" / "always" / "never"（既定 "never"）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto_close: Option<String>,
        /// 新ペインにフォーカスを移すか（既定 false）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focus: Option<bool>,
        /// true = 同じファイルの実行ペインがあっても使い回さず、新しく分割する（#1657。
        /// 既定 false = 同じタブの「同じファイル + 同じプロファイル」の実行ペインを
        /// その位置で差し替える。実行中なら止めて走らせ直す）。
        /// 省略時は保存した実行先（`RunnerDefaults { target }`。#1734）に従い、指定すれば
        /// `false` でもその値が保存値より勝つ（一回限り）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_pane: Option<bool>,
    },
    /// Code Runner: ファイルの実行プロファイル一覧を解決して返す（実行しない。FR-3.18, #453）。
    /// 実行環境（`.venv` / uv / poetry 等）の候補と実効値も返す（FR-3.18.3, #1730）
    RunResolve {
        path: String,
        pane: Option<u64>,
        /// true = 実行環境の子プロセスの問い合わせ（道具の場所・版）を覚えた答えを捨てて聞き直す
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        refresh: bool,
        /// `.ino`: 入っているコアの基板を名前か FQBN で探す語（空 = 全部）。応答の `board.matches`（#1952）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        boards: Option<String>,
    },
    /// 実行の既定の読み書き。`ext` = 拡張子既定コマンドの一覧/設定/削除（FR-3.18, #453）、
    /// `path` = そのファイル / プロジェクトの実行設定（実行環境・プロファイル。FR-3.18.5, #1731。
    /// 保存先は `<data_dir>/run-configs.json`）。**`ext` と `path` は排他**
    RunnerDefaults {
        /// 拡張子（省略時は一覧を返す）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ext: Option<String>,
        /// 設定するコマンドテンプレート
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<String>,
        /// true で削除
        #[serde(default)]
        remove: bool,
        /// 実行設定の対象ファイル（相対は `pane` の cwd 基準）。項目を渡さなければ読むだけ
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        /// 保存先（"file" / "project"。省略時は実行環境 = project、それ以外 = file）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        /// 選ぶプロファイル（宣言名）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// 選ぶ実行環境（候補の ID / 短縮 / パス）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        runtime: Option<String>,
        /// 既定（自動）へ戻す項目名（"all" = 全項目）。`scope` 省略時は両方のスコープから消す
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset: Option<Vec<String>>,
        /// 引数（シェルへそのまま渡る 1 本の文字列。`${args}` が無ければ末尾へ足す。#1732）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        args: Option<String>,
        /// 環境変数（キー単位で重ねる。値 `null` = そのキーを消す = `scope` 省略時は両方から。#1732）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<std::collections::BTreeMap<String, Option<String>>>,
        /// 作業ディレクトリ（相対はファイルのディレクトリ基準。#1732）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// 実行前コマンド（失敗したら本体を走らせない。#1732）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        /// `.ino`: 基板（FQBN）。`arduino-cli board attach` で `sketch.yaml` の `default_fqbn` へ書く
        /// （tako の保存先には持たない。コアが入っていなければ書かずに導入のコマンドを返す。#1952）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<String>,
        /// `.ino`: 書き込み先のポート（`sketch.yaml` の `default_port`。#1952）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<String>,
        /// 実行先（`reuse` = 同じペインで再実行 / `new` = 毎回新しいペイン。#1734）。
        /// `Run` の一回限りの `new_pane` が保存値より勝つ
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    /// 設定画面の操作（Issue #459）。
    /// `action` = "open"（既定。GUI 設定画面を開く）/ "status"（開いているか + 現在タブ）
    Settings {
        #[serde(default)]
        action: Option<String>,
        /// タブ指定: general / appearance / runner / profiles / setup / sleep / remote / advanced
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
    },
    /// stale claude バイナリの検知と張り直し（Issue #498）。
    /// `action` = "status"（既定。指定ペインの stale 判定）/ "restart"（張り直し実行）/
    /// "dismiss"（バナーを閉じる）
    StaleBinary {
        #[serde(default)]
        action: Option<String>,
        /// 対象ペイン（省略時はデフォルト解決）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
    },
    /// エージェントペインを「会話を引き継いで」建て直す（Issue #1067）。
    ///
    /// `mode` 省略 = **下見**（何ができるか + できない理由を返すだけで、何も起こさない。
    /// #748 の respond と同じ「引数を省いたら状態だけ返す」形）。
    /// `mode` = "harness"（CLI プロセスだけ建て直して `--resume` で同じ会話を続ける。
    /// claude の自動更新に追いつく手段 = #498）/ "handoff"（引き継ぎを書かせてから
    /// 新しいセッションへ交代する = #749 の手動版。master ペインのみ）。
    ///
    /// 生成中・キュー滞留・入力欄の下書き・選択肢ダイアログ中は**実行せず理由を返す**
    SessionRestart {
        /// 対象ペイン（省略時はデフォルト解決）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        /// 種別（省略 = 下見）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
    },
    /// 設定・データファイルのスキーマ自動マイグレーション（Issue #916）。
    /// `action` = "status"（既定。見るだけ）/ "run"（当てる）。
    /// `schema` でファイル種別を絞る（`tako_core::migration::SchemaId` の識別子）
    Migrate {
        #[serde(default)]
        action: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schema: Option<String>,
    },
    /// 初回起動のウェルカムバナー（Issue #549）。
    /// `action` = "status"（既定。表示状態と案内コマンド）/ "show"（再表示）/
    /// "dismiss"（閉じて以後出さない）
    Welcome {
        #[serde(default)]
        action: Option<String>,
    },
    /// AI 系設定（tako の宣言的設定 + claude のグローバル指示）の git ベース共有（Issue #513）。
    /// `action` = "status"（既定）/ "init" / "link" / "unlink" / "push" / "pull" / "list"
    ConfigShare {
        #[serde(default)]
        action: Option<String>,
        /// link の対象（ローカルパスまたは git URL）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        /// リポジトリの配置先（init / URL からの clone 時。省略時は `~/tako-config-sync`）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// init 時に origin として登録するリモート URL
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote: Option<String>,
        /// push のコミットメッセージ
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        /// push でリモートへ送らない（コミットまでで止める）
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_push: bool,
        /// 相対の `path` / `target`（ローカルのパス）の基準のペイン（#3084）。
        /// MCP は呼び出し元を載せる。CLI は呼び手の cwd で絶対にしてから送るので無し（無ければ相対を断る）。
        /// 省略時は wire に現れない（旧クライアントの JSON がそのまま通る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_pane: Option<u64>,
    },
    /// AI コマンド提案カード（FR-2.22 / Issue #666）。AI が「ユーザーに実行してほしい
    /// コマンド」を渡すと、対象ペイン下部にコピー / 新規ペイン実行つきのカードを出す。
    /// `action` = "show"（既定。カードを出す）/ "list"（表示中カードと論理文字列）/
    /// "copy"（クリップボードへコピー）/ "run"（新しいペインで実行）/ "dismiss"（閉じる）
    ShowCommand {
        #[serde(default)]
        action: Option<String>,
        /// 提示するコマンド（action=show で必須。改行を含む複数行コマンドも 1 要素として渡す）
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        commands: Vec<String>,
        /// 何のためのコマンドかの説明（任意。カードの見出しに出る）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// 対象ペイン（省略時は呼び出し元ペイン）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        /// 対象カード ID（copy / run / dismiss。省略時は対象ペインの最新カード。
        /// dismiss は省略でそのペインの全カード）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        card: Option<u64>,
        /// 対象コマンド番号（copy / run。1 始まり。省略時は 1）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
        /// run で新ペインへフォーカスを移すか（既定 false = 手元のペインを触らない）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focus: Option<bool>,
    },
}

impl Request {
    /// 拡張子既定コマンドの一覧/設定/削除（`RunnerDefaults` の `ext` 側。実行設定の欄は空）
    pub fn runner_ext_defaults(ext: Option<String>, command: Option<String>, remove: bool) -> Self {
        Self::RunnerDefaults {
            ext,
            command,
            remove,
            path: None,
            pane: None,
            scope: None,
            profile: None,
            runtime: None,
            reset: None,
            args: None,
            env: None,
            cwd: None,
            before: None,
            board: None,
            port: None,
            target: None,
        }
    }

    /// ログ・計測用の種別名（Issue #113 の dispatch 遅延計測）。
    /// Debug 表記の先頭トークン = variant 名だけを返し、ペイロード（送信テキスト・
    /// パス等）は含めない（conventions: ペイン内容・送信テキストをログに出さない）
    pub fn kind_name(&self) -> String {
        let dbg = format!("{self:?}");
        dbg.split([' ', '{', '(']).next().unwrap_or("?").to_string()
    }

    /// `OrchestratorSelf` を組む**唯一の入口**（Issue #1516）。
    ///
    /// # なぜ組み立てを 1 本に閉じるか
    ///
    /// この要求には 2 種類の問いが載る。「**私は誰か**」（`tako orchestrator self`）と
    /// 「**そのペインは何か**」（`--pane N` / MCP `pane`）で、前者は呼び出し元を
    /// 自動解決するために呼び出し元の手掛かり（env の `TAKO_PANE_ID` /
    /// `TAKO_ORCHESTRATOR_ROLE` / 自プロセスの pid）を載せる。
    ///
    /// CLI と MCP はこの 2 つを**同じ `pane` 欄へ混ぜて**いたので、受け手は
    /// 「`pane` は stale になりうる env 由来」という契約どおり pid 祖先辿りを先に引き、
    /// 名指ししたペインではなく**呼び出し元のペイン**を答えていた（#1516 の症状。
    /// `caller_role` も呼び出し元のものが残るので profile まで呼び出し元のものになる）。
    ///
    /// 名指しは「私は誰か」を聞いていないので、**呼び出し元の手掛かりを 1 つも載せない**。
    /// 受け手（`dispatch` の `named_pane`）は「pane だけが載っている = 名指し」として扱い、
    /// 解けなければ既定へ落とさず失敗する（#1466）。判断をこの 1 本へ閉じるので、
    /// CLI と MCP で順序が割れない。
    ///
    /// # 自分を名指しした場合
    ///
    /// `named` が呼び出し元自身（env の `TAKO_PANE_ID`）と同じなら**私についての問い**
    /// として扱う（手掛かりをそのまま載せる）。`tako solo` の profile は env の
    /// `solo:<名前>` 接頭辞にしか無く、ペインの role ラベル（`orchestrator-solo:<名前>`）
    /// からは解けないので、ここで手掛かりを落とすと自分に聞いた solo の profile が
    /// 既定へ落ちる。
    ///
    /// A/B は `TAKO_1516_LEGACY=1`（同一バイナリのまま混ぜる旧挙動へ戻す）。
    pub fn orchestrator_self(
        named: Option<u64>,
        caller_pane: Option<u64>,
        caller_role: Option<String>,
        caller_pid: Option<u32>,
    ) -> Request {
        Self::orchestrator_self_with(named, caller_pane, caller_role, caller_pid, legacy_1516())
    }

    /// [`Request::orchestrator_self`] の判断本体（env を読まないので単体で検査できる。
    /// env グローバルを触るテストは並列で競合する = #608 / #807）
    pub fn orchestrator_self_with(
        named: Option<u64>,
        caller_pane: Option<u64>,
        caller_role: Option<String>,
        caller_pid: Option<u32>,
        legacy: bool,
    ) -> Request {
        // 名指しが呼び出し元自身なら「私についての問い」（上の注記）
        let names_other = named.is_some() && named != caller_pane;
        if names_other && !legacy {
            return Request::OrchestratorSelf {
                pane: named,
                caller_role: None,
                caller_pid: None,
            };
        }
        Request::OrchestratorSelf {
            pane: named.or(caller_pane),
            caller_role,
            caller_pid,
        }
    }
}

/// #1516 の A/B 用の env。`TAKO_1516_LEGACY=1` で**同一バイナリのまま**
/// 「明示指定を呼び出し元の手掛かりへ混ぜる」旧挙動へ戻す
fn legacy_1516() -> bool {
    std::env::var("TAKO_1516_LEGACY")
        .map(|v| v == "1")
        .unwrap_or(false)
}

/// **この Request の dispatch がペインの配置・寸法・表示対象を変えうるか**（#1370）。
///
/// 真にしたものは、IPC 受信ループ（`tako-app` の `main.rs`）が dispatch の直後に
/// **1 フレームを強制描画**する。ペインの cols / rows を PTY へ渡す唯一の書き手は
/// 描画の中（`render_pane` / `sync_offscreen_pane_sizes`）にあるのに、macOS の gpui では
/// `cx.notify()` は dirty を立てるだけで、フレームを作る `on_request_frame` は
/// CVDisplayLink / `displayLayer:` / `windowDidBecomeKey` からしか呼ばれず、
/// display link は窓が `NSWindowOcclusionStateVisible` でないと起動しない。
/// = **隠れた窓・最小化した窓・仮想ディスプレイ上の窓ではフレームが 1 枚も来ず**、
/// `tako resize` / `split` / `equalize` のあともペインの中のシェルは古い winsize の
/// まま残る（#1370 の実測は `stty size` = `21 21`・30 秒 × 5 回で不変）。
///
/// **読み取り・問い合わせ系では必ず偽にする**。`List` / `Read` /
/// `OrchestratorWorkerStatus` は master のポーリングが秒単位で撃つので、
/// ここを真にすると #786 の描画固定費（実測 5.1M instr/frame）が毎回乗る。
///
/// 迷ったときの倒し方は**真**（払うのは 1 フレームぶんの費用だけで、
/// 偽にすると #1370 がその操作で残る）。ただし上の読み取り・問い合わせ系と、
/// ペインの**中身**だけを触るもの（`Send` / `Scroll` / プレビューの編集系）は
/// 例外なく偽にする。中身の再描画は端末・プレビュー自身の経路が行う。
///
/// ワイルドカードを置かない（= バリアントを増やしたらビルドが落ちる）ので、
/// 新しい Request は必ずどちらかへ分類されて入る。
pub fn changes_layout(request: &Request) -> bool {
    match request {
        // ユーザー向けタスク（#1450）。`list` / `show` は画面（右パネル・PWA）が
        // 秒単位でポーリングするので偽、`respond` だけは **master が居ないときに
        // タブとペインを作る**ので真。ここを一律で偽にすると、起動した master の
        // ペインへ winsize が渡らない（#1370 がこの操作で再発する）
        Request::UserTask { action, .. } => action == "respond",
        // ファイルツリーの選択（#1908）。読むだけ・行を選ぶだけは偽、キーは Enter でファイルを
        // 開く（ペインが生える）ので真（← / → の開閉は払うのが 1 フレームだけ）
        Request::TreeSelection { key, .. } => key.is_some(),
        // ワークスペース横断検索（#1694）。`show` は右パネルを出し（ペインの面積が変わる）、
        // `open` は別のファイルなら新しいペインを生やす。出さない検索・読むだけは偽
        // #2045: 右パネルの結果への置換（プレビューを含む）も search ビューを開く
        Request::WorkspaceSearch {
            action,
            show,
            query,
            ..
        } => action == "open" || *show == Some(true) || (action == "replace" && query.is_none()),
        // --- ペインの木・寸法そのもの ---
        Request::Split { .. }
        | Request::Close { .. }
        | Request::Resize { .. }
        | Request::Equalize { .. }
        | Request::MovePane { .. }
        | Request::Background { .. }
        | Request::Foreground { .. }
        // --- タブの構成・表示対象 ---
        | Request::TabNew { .. }
        | Request::TabSelect { .. }
        | Request::TabReorder { .. }
        | Request::CollapseTab { .. }
        // --- ウィンドウの構成（#339 のビューポート） ---
        | Request::WindowNew { .. }
        | Request::WindowClose { .. }
        | Request::WindowMoveTab { .. }
        | Request::WindowFocus { .. }
        | Request::WindowMinimize { .. }
        | Request::WindowMaximize { .. }
        | Request::WindowRestore { .. }
        // 窓の寸法が変わればペインの cols / rows も変わる（#1442 は #1370 の対象）
        | Request::WindowMove { .. }
        | Request::WindowResize { .. }
        // --- ペインの面積を食うクローム ---
        | Request::Panel { .. }
        | Request::TreeFolder { .. }
        | Request::Welcome { .. }
        | Request::ShowCommand { .. }
        | Request::MenuOpen { .. }
        | Request::MenuClose
        | Request::MenuInvoke { .. }
        // --- セル寸法・描画モードが変わる（全ペインの grid が変わる） ---
        | Request::Theme { .. }
        | Request::UiMode { .. }
        | Request::Lang { .. }
        // --- ペインを新しく作る / 中身を差し替える ---
        | Request::OpenFile { .. }
        // 再 attach（#1857）は同じペインの PTY を立て直す = 新しい PTY へ winsize を渡す
        | Request::BackendReattach { .. }
        // 戻る / 進むは OpenFile を通って中身を差し替え、閉じたペインなら開き直す（#1677）
        | Request::Jump { .. }
        // 定義ジャンプ（#1680）は別のファイルなら新しいペインを生やす
        | Request::LspGoto { .. }
        // 参照・階層（#1685）は `show` で右パネルを出し（ペインの面積が変わる）、
        // `open-result` は別のファイルなら新しいペインを生やす
        | Request::LspXref { .. }
        | Request::LspResults { .. }
        | Request::OpenDir { .. }
        | Request::OpenRemote { .. }
        | Request::RemoteFolder { .. }
        | Request::Web { .. }
        | Request::Run { .. }
        | Request::RunInteractive { .. }
        | Request::PreviewView { .. }
        | Request::SessionRestart { .. }
        | Request::Sessions { .. }
        | Request::TmuxOpen { .. }
        | Request::TmuxSelectWindow { .. }
        | Request::OrchestratorSpawn { .. }
        // 受け口（`ipc::submit`）が spawn に分けて頼むので UI の loop へは来ないが、
        // 意味としてはペインを 1 枚増やす要求
        | Request::OrchestratorRunStart { .. }
        | Request::OrchestratorHandoff { .. }
        | Request::GitResolveAgent { .. }
        // --- 別ウィンドウを開く ---
        | Request::Settings { .. }
        | Request::Update { .. } => true,

        // --- 読み取り・問い合わせ（ポーリングで撃たれる。描いてはならない） ---
        Request::List
        | Request::Read { .. }
        | Request::Links { .. }
        | Request::ResolvePane { .. }
        | Request::CheckHealth
        // 受け口が答えるので UI の loop へは来ないが、意味としては読み取り（#1993）
        | Request::Queue { .. }
        // 受け口が答える（#2731。長ポーリングの待ちも接続のスレッド）
        | Request::Events { .. }
        | Request::WindowList
        | Request::MenuList
        | Request::BackgroundList
        | Request::TmuxList { .. }
        | Request::SshHosts
        | Request::Logs { .. }
        | Request::Platform { .. }
        | Request::AgentSupport { .. }
        | Request::ContextBudget { .. }
        | Request::TestResidue { .. }
        | Request::StaleBinary { .. }
        | Request::Telemetry { .. }
        | Request::LimitService { .. }
        | Request::TaskCheckpoint { .. }
        | Request::TaskGate { .. }
        | Request::RunResolve { .. }
        | Request::RunInteractiveStatus { .. }
        | Request::RecentItems { .. }
        | Request::Fda { .. }
        | Request::SetupChanges
        | Request::OrchestratorSelf { .. }
        | Request::OrchestratorWorkerStatus { .. }
        | Request::OrchestratorWorkers { .. }
        | Request::OrchestratorReport { .. }
        | Request::OrchestratorRunStatus { .. }
        | Request::OrchestratorRunResult { .. }
        | Request::OrchestratorLedger { .. }
        | Request::OrchestratorGuide { .. }
        | Request::RemoteStatus
        | Request::RemoteAgents
        | Request::RemoteMessages { .. }
        | Request::RemoteScrollback { .. }
        | Request::RemoteDevices { .. }
        | Request::RemoteShortcuts { .. }
        | Request::LspServer { .. }
        | Request::LspDiagnostics { .. }
        // 右クリックメニューの項目（#1684）は読むだけ（サーバを起こすことはあるがペインは触らない）
        | Request::LspMenu { .. }
        // --- ペインの中身だけを触る（再描画は端末・プレビュー自身の経路が行う） ---
        // 補完（#1682）は候補を返すか、`choice` で編集バッファへ入れるだけ（ペインを増やさない）
        | Request::LspCompletion { .. }
        // ホバー（#1681）は答えを返すか、`show` でカード（重ね物）を出すだけ（ペインの寸法は不変）
        | Request::LspHover { .. }
        | Request::Send { .. }
        // 生のキー（#2743）も内側アプリへバイト列を渡すだけ
        | Request::SendKeys { .. }
        // クリック（#1961）は内側アプリへ報告のバイト列を渡すだけ（ペインの寸法は不変）
        | Request::PaneClick { .. }
        | Request::Scroll { .. }
        | Request::Focus { .. }
        | Request::Title { .. }
        | Request::TabRename { .. }
        | Request::TabPinTitle { .. }
        | Request::Pin { .. }
        | Request::ChatCopy { .. }
        | Request::BackgroundKill { .. }
        | Request::PreviewOutline { .. }
        | Request::PreviewLinkList { .. }
        | Request::PreviewFollowLink { .. }
        | Request::PreviewCopyCode { .. }
        | Request::PreviewEdit { .. }
        | Request::PreviewApply { .. }
        | Request::PreviewEditRange { .. }
        // 整形（#1683）・名前の変更（#1686。段階 1）は編集バッファの本文だけを変える（開くペインは無い）
        | Request::LspFormat { .. }
        | Request::LspRename { .. }
        | Request::PreviewCursor { .. }
        | Request::PreviewMove { .. }
        | Request::PreviewDelete { .. }
        | Request::PreviewEditCommand { .. }
        | Request::PreviewSave { .. }
        | Request::PreviewRevert { .. }
        | Request::PreviewDiff { .. }
        | Request::PreviewUndo { .. }
        | Request::PreviewRedo { .. }
        | Request::PreviewSearch { .. }
        | Request::PreviewReplace { .. }
        | Request::PreviewChangelog { .. }
        | Request::VideoPlayback { .. }
        | Request::VideoSeek { .. }
        | Request::VideoVolume { .. }
        | Request::FileOp { .. }
        | Request::FileOpMany { .. }
        // --- 設定・外部プロセス・バックエンド操作（幾何に触らない） ---
        | Request::AutoRename { .. }
        | Request::PortDetect { .. }
        | Request::Autosuggest { .. }
        | Request::Persist { .. }
        | Request::ConfirmClose { .. }
        | Request::LimitResume { .. }
        | Request::PreviewReload { .. }
        | Request::LspFormatOnSave { .. }
        | Request::PreviewCache { .. }
        | Request::PreviewAutosave { .. }
        | Request::PreviewAutoClose { .. }
        | Request::Scrollback { .. }
        // 貼り付けの確認（#2046）: 答えはペインの中身（PTY）へ書くだけで幾何に触らない
        | Request::PasteGuard { .. }
        | Request::SleepGuard { .. }
        | Request::ShellIntegration { .. }
        | Request::Mod { .. }
        | Request::RunnerDefaults { .. }
        | Request::Migrate { .. }
        | Request::ConfigShare { .. }
        | Request::AgentsSyncRules { .. }
        | Request::SetupMcp { .. }
        | Request::SetupBootstrap { .. }
        | Request::SetupDeps { .. }
        | Request::SetupModels { .. }
        | Request::SetupRun { .. }
        | Request::SetupUndo { .. }
        | Request::RemoteStart {}
        | Request::RemoteStop { .. }
        | Request::RemoteSetup { .. }
        | Request::TmuxKill { .. }
        | Request::TmuxResize { .. }
        | Request::TmuxCleanup { .. }
        | Request::OrchestratorProjects { .. }
        | Request::OrchestratorAdopt { .. }
        | Request::OrchestratorProfiles { .. }
        | Request::OrchestratorAccounts { .. }
        | Request::OrchestratorLayout { .. }
        | Request::OrchestratorRespond { .. }
        | Request::OrchestratorSupervisor { .. }
        | Request::OrchestratorHandoffFiles { .. }
        | Request::GitLog { .. }
        | Request::GitDiff { .. }
        | Request::GitShow { .. }
        | Request::GitCommit { .. }
        | Request::GitPull { .. }
        | Request::GitPush { .. }
        | Request::GitStage { .. }
        | Request::GitUnstage { .. }
        | Request::GitCheckout { .. }
        | Request::GitBranchCreate { .. }
        | Request::GitMerge { .. }
        | Request::GitMergeAbort { .. }
        | Request::GitConflicts { .. } => false,
    }
}

// ===== IPC の 1 往復で応答を待つ上限（#2123） =====

/// 順番待ち（`Request::Queue`）の 1 往復の上限。受け口の接続スレッドが UI を通らずに答える
/// （`ipc::submit` の手前）ので普段は数 ms。`tako queue` の長い待ちは 1 秒ごとの短い往復の
/// 連続なので、この上限で待ちそのものは切れない。受付・待ちの poll の時間切れは「順番待ちを
/// 抜けて走る」に繋がる（メモリ圧の最中に誤って切ると負荷を足す）ので、短くしすぎない
pub const QUEUE_REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
/// 順番待ちのうち、届かなくても構わない往復（実行中の心拍 `started`・終わりの `done`）の上限。
/// 時間切れは「その回を飛ばす」だけで害が無いので短く切り、固まった GUI に当たっても
/// 子の終わり・シグナル・`tako queue` の終了を待たせない
pub const QUEUE_NOTIFY_REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// それ以外の要求の 1 往復の上限（安全網）。UI スレッド・background の準備は普段は秒未満〜
/// 数十秒で、ここは「GUI が固まったまま永久に待つ」を無くすための値（夜間リリースの
/// `tako todo` など、人の居ないところで撃つ CLI が止まり続けないように）
pub const DEFAULT_REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);
/// 上限の上書き（秒。正の整数ならすべての要求をその秒数で切る・`0` は上限なし）
pub const REPLY_TIMEOUT_ENV: &str = "TAKO_IPC_TIMEOUT_SECS";
/// A/B（`1`）: 修正前と同じく上限なしで待つ
pub const REPLY_TIMEOUT_LEGACY_ENV: &str = "TAKO_2123_LEGACY";

/// 要求ごとの既定の上限（`None` = 上限なし）。
///
/// **上限なしにするのは、応答が外の仕事の終わりを待つ要求だけ**: ダウンロード・導入
/// （言語サーバの取得・更新・setup の各段）、大きさに比例するコピー、git の書き込み
/// （フック・LFS・ネットワーク。同じリポジトリへの書き込みは 1 本ずつなので、stage も前の
/// push の終わりを待つ = `dispatch::git_write_reply`）・設定の共有。これらは中で各自の上限を
/// 持つか、利用者が終わりを待つと分かって撃つもので、ここで切ると GUI では処理が続いて
/// いるのに CLI だけが失敗を返す。それ以外は UI スレッドで答える（300 秒かかるなら GUI が
/// 固まっている）か、background で各自の上限（言語サーバ 120 秒・検索の時間上限）を持つ
pub fn default_reply_timeout(request: &Request) -> Option<std::time::Duration> {
    match request {
        Request::Queue { action, .. } if matches!(action.as_deref(), Some("started" | "done")) => {
            Some(QUEUE_NOTIFY_REPLY_TIMEOUT)
        }
        Request::Queue { .. } => Some(QUEUE_REPLY_TIMEOUT),
        Request::LspServer { action, .. } if action == "install" => None,
        Request::FileOp { .. }
        | Request::FileOpMany { .. }
        | Request::Update { .. }
        | Request::SetupBootstrap { .. }
        | Request::SetupDeps { .. }
        | Request::SetupModels { .. }
        | Request::SetupMcp { .. }
        | Request::SetupRun { .. }
        | Request::RemoteSetup { .. }
        | Request::ConfigShare { .. }
        | Request::GitCommit { .. }
        | Request::GitPull { .. }
        | Request::GitPush { .. }
        | Request::GitStage { .. }
        | Request::GitUnstage { .. }
        | Request::GitCheckout { .. }
        | Request::GitBranchCreate { .. }
        | Request::GitMerge { .. }
        | Request::GitMergeAbort { .. } => None,
        _ => Some(DEFAULT_REPLY_TIMEOUT),
    }
}

/// env を当てた上限（純関数）。`legacy` なら上限なし、`env` が整数なら全要求をその秒数
/// （`0` = 上限なし）、読めなければ既定
pub fn resolve_reply_timeout(
    default: Option<std::time::Duration>,
    env: Option<&str>,
    legacy: bool,
) -> Option<std::time::Duration> {
    if legacy {
        return None;
    }
    match env.map(str::trim).and_then(|v| v.parse::<u64>().ok()) {
        Some(0) => None,
        Some(secs) => Some(std::time::Duration::from_secs(secs)),
        None => default,
    }
}

/// この要求の 1 往復で応答を待つ上限（CLI・MCP の stdio ブリッジが通る 1 実装）
pub fn reply_timeout(request: &Request) -> Option<std::time::Duration> {
    resolve_reply_timeout(
        default_reply_timeout(request),
        std::env::var(REPLY_TIMEOUT_ENV).ok().as_deref(),
        matches!(
            std::env::var(REPLY_TIMEOUT_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        ),
    )
}

/// 時間切れの文言（CLI・MCP の stdio ブリッジ・`tako queue` の状況が同じ 1 行を出す）。
/// 日英の対は [`crate::Reason::ReplyTimeout`]、表示言語は GUI の外の解決
/// （[`crate::settings::client_lang`]。#2365）
pub fn reply_timeout_message(limit: std::time::Duration) -> String {
    crate::Reason::ReplyTimeout(limit.as_secs()).text_in(crate::settings::client_lang())
}

/// リクエストエンベロープ。`token` はセッション毎のランダム値（FR-2.3.4）。
/// `origin` は生成主体の自己申告（`"mcp"` = MCP 経由。省略時は CLI）。
/// トークンを持つプロセスは信頼済みのため、これは UI 表示・ポリシー用のラベルであって
/// セキュリティ境界ではない
#[derive(Debug, Serialize, Deserialize)]
pub struct RequestEnvelope {
    pub jsonrpc: String,
    pub id: u64,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(flatten)]
    pub request: Request,
}

impl RequestEnvelope {
    pub fn new(id: u64, token: impl Into<String>, request: Request) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.into(),
            id,
            token: token.into(),
            origin: None,
            request,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

/// レスポンスエンベロープ。`result` / `error` のどちらか一方を持つ
#[derive(Debug, Serialize, Deserialize)]
pub struct ResponseEnvelope {
    pub jsonrpc: String,
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl ResponseEnvelope {
    pub fn ok(id: u64, result: serde_json::Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.into(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: u64, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.into(),
            id,
            result: None,
            error: Some(RpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

/// ファイルシステム操作の種別（FR-3.12）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileOpKind {
    CopyAbsolutePath,
    CopyRelativePath,
    Reveal,
    OpenTerminal,
    Rename,
    CreateFile,
    CreateDir,
    Trash,
    /// デフォルトアプリで開く（macOS: `open <path>`）
    OpenDefault,
    /// 指定アプリで開く（macOS: `open -a <name> <path>`。name フィールド必須）
    OpenWith,
    /// **tako の中で開く**（#1182）。ファイル = プレビューペイン / ディレクトリ =
    /// そのディレクトリでシェルを起動するペイン、どちらも `pane` を右へ分割して生やす。
    ///
    /// ターミナル内のパスリンクの cmd+クリック（#147 / #153）とパスメニューの
    /// 「tako で開く」が**この 1 実装を通る**。実体は `OpenFile` / `Split` への
    /// 振り分けなので、開く側の作法（プレビュー再利用の有無・cwd の渡し方）は
    /// それぞれの Request が正のまま
    OpenInTako,
    /// **別のフォルダへ移す**（FR-3.32 / #1834）。`dest`（移動先のフォルダ）必須。
    /// 判定と実行は `tako_core::file_move` の 1 実装で、同名・自分の配下・別のボリュームは
    /// 理由を返して断る。移したファイル（フォルダならその配下）を開いているペインは
    /// 新しいパスへ付け替わる（ファイルツリーの D&D もここを通る）
    Move,
    /// **別のフォルダへ複製する**（FR-3.34 / #1860）。`dest`（貼り付け先のフォルダ）必須。
    /// 判定と実行は `tako_core::file_copy` の 1 実装で、同名は上書きせず別名（Finder の
    /// 「のコピー」/ エクスプローラーの「- コピー」）で置き、自分の配下へは断る。
    /// IPC からの要求は background で写す（大きなフォルダで UI を止めない）
    Copy,
    /// ファイルツリーのクリップボードへ置く（⌘C。#1860）。OS のクリップボードにも
    /// ファイルとして書く（Finder / エクスプローラーへ貼れる）
    ClipboardCopy,
    /// 切り取り（⌘X。#1860）。貼ると `Move` と同じ 1 実装で移す
    ClipboardCut,
    /// クリップボードの中身と、`path` の行で貼ったときの貼り付け先を返す（何も変えない。#1860）
    Clipboard,
    /// 貼り付け（⌘V。#1860）。`path` はツリーの行（フォルダ = その中 / ファイル = その
    /// フォルダ / 貼るもの自身 = その親 = 複製）。コピーは `Copy`・切り取りは `Move` を通る
    Paste,
    /// 移動として貼る（⌥⌘V = Finder の「項目をここに移動」。Windows は Ctrl+Alt+V。
    /// FR-3.38 / #1867）。コピーしたものも切り取りと同じく `Move` の 1 実装で移す
    PasteMove,
    /// 走っているコピーの進み具合（件数・バイト。何も変えない。#1867）
    CopyProgress,
    /// 走っているコピーを取り消す（`name` = 番号。省略で全部。作りかけは消す。#1867）
    CopyCancel,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1516 の材料を 1 行で読めるようにする（named / caller_pane / role / pid）
    fn selfreq(
        named: Option<u64>,
        caller_pane: Option<u64>,
        legacy: bool,
    ) -> (Option<u64>, Option<String>, Option<u32>) {
        match Request::orchestrator_self_with(
            named,
            caller_pane,
            Some("master:takodev".into()),
            Some(4242),
            legacy,
        ) {
            Request::OrchestratorSelf {
                pane,
                caller_role,
                caller_pid,
            } => (pane, caller_role, caller_pid),
            other => panic!("OrchestratorSelf でない: {other:?}"),
        }
    }

    #[test]
    fn 名指しは呼び出し元の手掛かりを載せない() {
        // `tako orchestrator self --pane 1964` を pane 1954 の master から撃った形
        let (pane, role, pid) = selfreq(Some(1964), Some(1954), false);
        assert_eq!(pane, Some(1964), "名指しした pane が載る");
        assert_eq!(
            role, None,
            "呼び出し元の名乗りが載ると profile が呼び出し元のものになる（#1516）"
        );
        assert_eq!(
            pid, None,
            "pid が載ると受け手が祖先辿りを先に引いて呼び出し元のペインを答える（#1516 の症状）"
        );
    }

    #[test]
    fn 名指しが無ければ従来どおり呼び出し元の手掛かりを載せる() {
        let (pane, role, pid) = selfreq(None, Some(1954), false);
        assert_eq!(pane, Some(1954));
        assert_eq!(role.as_deref(), Some("master:takodev"));
        assert_eq!(pid, Some(4242));
    }

    #[test]
    fn 自分を名指しした場合は私についての問いとして扱う() {
        // solo の profile は env の `solo:<名前>` にしか無い（ペインのラベルからは
        // 解けない）ので、自分を名指ししたときに手掛かりを落とすと既定へ落ちる
        let (pane, role, pid) = selfreq(Some(1954), Some(1954), false);
        assert_eq!(pane, Some(1954));
        assert_eq!(role.as_deref(), Some("master:takodev"));
        assert_eq!(pid, Some(4242));
    }

    #[test]
    fn 呼び出し元が分からない名指しも名指しとして扱う() {
        // tako の外（`TAKO_PANE_ID` が無い）から `--pane N` を撃った形
        let (pane, role, pid) = selfreq(Some(1964), None, false);
        assert_eq!(pane, Some(1964));
        assert_eq!(role, None);
        assert_eq!(pid, None);
    }

    #[test]
    fn legacyへ倒すと名指しが手掛かりへ混ざる() {
        // A/B（`TAKO_1516_LEGACY=1`）= #1516 の症状そのまま
        let (pane, role, pid) = selfreq(Some(1964), Some(1954), true);
        assert_eq!(pane, Some(1964));
        assert_eq!(
            role.as_deref(),
            Some("master:takodev"),
            "旧挙動は名乗りを載せる"
        );
        assert_eq!(
            pid,
            Some(4242),
            "旧挙動は pid を載せる = 名指しが無視される"
        );
    }

    #[test]
    fn リクエストエンベロープが往復できる() {
        let envelope = RequestEnvelope::new(
            7,
            "secret",
            Request::Split {
                pane: Some(3),
                tab: None,
                direction: Some(Direction::Down),
                ratio: None,
                command: Some(vec!["npm".into(), "run".into(), "dev".into()]),
                cwd: None,
                focus: None,
                base_pane: None,
            },
        );
        let json = serde_json::to_string(&envelope).unwrap();
        assert!(json.contains(r#""method":"split""#));
        assert!(json.contains(r#""token":"secret""#));
        let back: RequestEnvelope = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, 7);
        assert_eq!(back.request, envelope.request);
    }

    #[test]
    fn paramsなしのlistとデフォルト値が解釈できる() {
        let back: RequestEnvelope =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":1,"token":"t","method":"list"}"#)
                .unwrap();
        assert_eq!(back.request, Request::List);

        // newline はデフォルト true、pane は省略可
        let back: RequestEnvelope = serde_json::from_str(
            r#"{"jsonrpc":"2.0","id":2,"token":"t","method":"send","params":{"text":"ls"}}"#,
        )
        .unwrap();
        assert_eq!(
            back.request,
            Request::Send {
                pane: None,
                text: "ls".into(),
                newline: true,
                tmux_session: None,
                await_prompt: false,
                paste_guard: None,
                attachments: Vec::new(),
                base_pane: None,
            }
        );
    }

    #[test]
    fn レスポンスはresultとerrorを排他で持つ() {
        let ok = serde_json::to_string(&ResponseEnvelope::ok(1, serde_json::json!({"pane": 5})))
            .unwrap();
        assert!(ok.contains(r#""result""#) && !ok.contains(r#""error""#));
        let err =
            serde_json::to_string(&ResponseEnvelope::err(1, error_code::AUTH, "認証失敗")).unwrap();
        assert!(err.contains(r#""error""#) && !err.contains(r#""result""#));
    }

    /// Issue #113: dispatch 遅延計測のログには種別名のみが載り、ペイロード
    /// （送信テキスト・パス等）を含まない（conventions: 内容をログに出さない）
    #[test]
    fn kind_nameは種別名のみでペイロードを含まない() {
        let send = Request::Send {
            pane: Some(1),
            text: "secret-prompt-text".into(),
            newline: true,
            tmux_session: None,
            await_prompt: false,
            paste_guard: None,
            attachments: Vec::new(),
            base_pane: None,
        };
        assert_eq!(send.kind_name(), "Send");
        // #2046: 判定を試す本文（鍵らしき文字）も種別名の外へ出ない
        let check = Request::PasteGuard {
            enabled: None,
            check: Some("secret-paste-text".into()),
            respond: None,
            mode: None,
            allow: Some("secret-allow-text".into()),
            unallow: None,
            rules: None,
            pane: Some(3),
        };
        assert_eq!(check.kind_name(), "PasteGuard");
        // フィールド無し variant / struct variant の両形
        assert_eq!(Request::List.kind_name(), "List");
        assert_eq!(Request::SetupChanges.kind_name(), "SetupChanges");
        assert_eq!(Request::SetupRun { answers: None }.kind_name(), "SetupRun");
        assert_eq!(
            Request::SetupUndo { dry_run: None }.kind_name(),
            "SetupUndo"
        );
        assert_eq!(
            Request::SetupModels { agent: None }.kind_name(),
            "SetupModels"
        );
        assert_eq!(
            Request::SetupBootstrap {
                action: None,
                agent: None,
                dry_run: None,
                reason: None,
            }
            .kind_name(),
            "SetupBootstrap"
        );
        assert_eq!(
            Request::SetupDeps {
                action: None,
                dep: None,
                dry_run: None,
                consent: None,
            }
            .kind_name(),
            "SetupDeps"
        );
        assert_eq!(Request::TmuxList { socket: None }.kind_name(), "TmuxList");
    }

    /// Issue #553: パネルビューの語彙は GUI のタブ表示名と一致する。
    /// 旧称 `tmux` は受理し続けるが、応答・案内には出さない
    #[test]
    fn panel_viewの正式値はgui表示名と一致する() {
        assert_eq!(PanelViewWire::Fleet.as_str(), "fleet");
        assert_eq!(PanelViewWire::Orch.as_str(), "orch");
        assert_eq!(PanelViewWire::Git.as_str(), "git");
        assert_eq!(PanelViewWire::Tasks.as_str(), "tasks");
        assert_eq!(PanelViewWire::Diagnostics.as_str(), "diagnostics");
        assert_eq!(PanelViewWire::References.as_str(), "references");
        assert_eq!(PanelViewWire::Search.as_str(), "search");
        assert_eq!(PanelViewWire::Usage.as_str(), "usage");
        assert_eq!(PanelViewWire::Resources.as_str(), "resources");
        // 案内する正式値に旧称は混ざらない（GUI に出ない語を勧めない）
        assert_eq!(
            PanelViewWire::VALUES,
            [
                "fleet",
                "orch",
                "git",
                "tasks",
                "diagnostics",
                "references",
                "search",
                "usage",
                "resources"
            ]
        );
        assert!(!PanelViewWire::VALUES.contains(&"tmux"));
    }

    #[test]
    fn panel_viewは旧称tmuxを後方互換で受理する() {
        assert_eq!(PanelViewWire::parse("fleet"), Some(PanelViewWire::Fleet));
        assert_eq!(PanelViewWire::parse("tmux"), Some(PanelViewWire::Fleet));
        assert_eq!(PanelViewWire::parse("orch"), Some(PanelViewWire::Orch));
        assert_eq!(PanelViewWire::parse("git"), Some(PanelViewWire::Git));
        // #1450 B2: ユーザー向けタスクのビュー
        assert_eq!(PanelViewWire::parse("tasks"), Some(PanelViewWire::Tasks));
        // #1679: 言語サーバの診断のビュー
        assert_eq!(
            PanelViewWire::parse("diagnostics"),
            Some(PanelViewWire::Diagnostics)
        );
        // #1685: 参照・階層の結果のビュー
        assert_eq!(
            PanelViewWire::parse("references"),
            Some(PanelViewWire::References)
        );
        // #1694: ワークスペース横断検索のビュー
        assert_eq!(PanelViewWire::parse("search"), Some(PanelViewWire::Search));
        // #2203: 利用制限の使い道のビュー
        assert_eq!(PanelViewWire::parse("usage"), Some(PanelViewWire::Usage));
        // #1995: PC の負荷のビュー
        assert_eq!(
            PanelViewWire::parse("resources"),
            Some(PanelViewWire::Resources)
        );
        assert_eq!(PanelViewWire::parse("resource"), None);
        assert_eq!(PanelViewWire::parse("task"), None);
        assert_eq!(PanelViewWire::parse("fleets"), None);
        assert_eq!(PanelViewWire::parse(""), None);
        // 旧称で入れても応答の表記は正式値に正規化される
        assert_eq!(PanelViewWire::parse("tmux").unwrap().as_str(), "fleet");
    }

    /// IPC 上の JSON も同じ後方互換を持つ（旧 CLI からの Request を新 GUI が読める）
    #[test]
    fn panel_viewのjsonは旧称を受理し正式値で書き出す() {
        let from_new: PanelViewWire = serde_json::from_str("\"fleet\"").unwrap();
        let from_old: PanelViewWire = serde_json::from_str("\"tmux\"").unwrap();
        assert_eq!(from_new, PanelViewWire::Fleet);
        assert_eq!(from_old, PanelViewWire::Fleet);
        assert_eq!(
            serde_json::to_string(&PanelViewWire::Fleet).unwrap(),
            "\"fleet\""
        );
    }

    /// 不正値の案内は GUI 表示名を先に出し、旧称との対応も添える（#553 案 2）
    #[test]
    fn panel_viewの案内文は表示名と旧称の対応を含む() {
        let hint = PanelViewWire::values_hint();
        assert_eq!(
            hint,
            "fleet | orch | git | tasks | diagnostics | references | search | usage | resources。tmux は fleet の旧称"
        );
    }

    /// `values_summary` の `expect` が論理的に到達不能であることを固定する（#1467）
    #[test]
    fn valuesは全件parseを通る() {
        for v in PanelViewWire::VALUES {
            assert!(
                PanelViewWire::parse(v).is_some(),
                "VALUES の {v} が parse を通らない（values_summary が panic する）"
            );
        }
    }

    /// MCP の enum が読む受理値は「正式値 + 旧称」（CLI の possible values と同じ並び。#1467）
    #[test]
    fn accepted_valuesは正式値のあとに旧称を並べる() {
        assert_eq!(
            PanelViewWire::accepted_values(),
            vec![
                "fleet",
                "orch",
                "git",
                "tasks",
                "diagnostics",
                "references",
                "search",
                "usage",
                "resources",
                "tmux"
            ]
        );
    }

    /// ツール説明に埋める 1 行が VALUES の全件を説明つきで載せる（#1467）
    #[test]
    fn values_summaryはvaluesの全件を説明つきで載せる() {
        let summary = PanelViewWire::values_summary();
        for v in PanelViewWire::VALUES {
            assert!(
                summary.contains(&format!("view={v} は")),
                "values_summary に {v} の説明が無い: {summary}"
            );
        }
        // 旧称は勧めないので、値の説明としては出さない
        assert!(!summary.contains("view=tmux"));
    }

    // === #1370: changes_layout ===

    /// #1370 の実測で「dispatch 後に cols / rows が古いまま残った」操作は全部真。
    /// ここが偽に倒れると、隠れた窓・仮想ディスプレイ上でその操作だけ再発する
    #[test]
    fn changes_layoutはレイアウトを変える操作で真() {
        for req in [
            Request::Split {
                pane: None,
                tab: None,
                direction: None,
                ratio: None,
                command: None,
                cwd: None,
                focus: None,
                base_pane: None,
            },
            Request::Resize {
                pane: None,
                axis: Axis::X,
                delta: None,
                share: Some(0.3),
            },
            Request::Equalize {
                pane: None,
                tab: None,
            },
            Request::Close {
                pane: None,
                force: false,
                caller_role: None,
                caller_pane: None,
            },
            Request::TabSelect { tab: 1 },
            Request::WindowMaximize { window: None },
            Request::Theme {
                action: None,
                mode: Some("light".into()),
                target: None,
                key: None,
                value: None,
                name: None,
                font_family: None,
                font_size: None,
            },
            Request::UiMode {
                action: None,
                mode: Some("gui".into()),
                pane: None,
            },
        ] {
            assert!(
                changes_layout(&req),
                "{} は描画を通さないと cols / rows が古いまま残る",
                req.kind_name()
            );
        }
    }

    /// **ポーリングで撃たれるものは必ず偽**。ここが真に倒れると #786 の描画固定費
    /// （実測 5.1M instr/frame）が master の 2 秒ポーリングごとに乗る
    #[test]
    fn changes_layoutは読み取り系で偽() {
        for req in [
            Request::List,
            Request::Read {
                pane: None,
                lines: None,
                tmux_session: None,
            },
            Request::CheckHealth,
            Request::Queue {
                action: None,
                job: None,
                id: None,
                limits: None,
                pane: None,
                priority: None,
            },
            Request::WindowList,
            Request::BackgroundList,
            Request::ResolvePane {
                pane: None,
                caller_pid: None,
            },
        ] {
            assert!(
                !changes_layout(&req),
                "{} は読み取りなのに 1 フレーム描いてしまう",
                req.kind_name()
            );
        }
    }

    /// ペインの**中身**だけを触るものも偽（再描画は端末・プレビュー自身の経路が行う）。
    /// `Send` は master が worker へ指示を送るたびに通るので、ここは費用に直結する
    #[test]
    fn changes_layoutは中身だけの操作で偽() {
        for req in [
            Request::Send {
                pane: None,
                text: "x".into(),
                newline: true,
                tmux_session: None,
                await_prompt: false,
                paste_guard: None,
                attachments: Vec::new(),
                base_pane: None,
            },
            Request::Scroll {
                pane: None,
                to: None,
                delta: None,
            },
            Request::Focus {
                pane: None,
                direction: None,
            },
        ] {
            assert!(
                !changes_layout(&req),
                "{} はペインの中身だけなので描かない",
                req.kind_name()
            );
        }
    }

    // ---- #2123: IPC の 1 往復で応答を待つ上限 ----

    fn queue(action: &str) -> Request {
        Request::Queue {
            action: Some(action.into()),
            job: None,
            id: None,
            limits: None,
            pane: None,
            priority: None,
        }
    }

    #[test]
    fn 順番待ちは短い上限でそれ以外は安全網() {
        assert_eq!(
            default_reply_timeout(&queue("poll")),
            Some(QUEUE_REPLY_TIMEOUT),
            "接続スレッドが即答する順番待ちは 30 秒"
        );
        for action in ["enqueue", "status", "limits", "cancel"] {
            assert_eq!(
                default_reply_timeout(&queue(action)),
                Some(QUEUE_REPLY_TIMEOUT),
                "{action}"
            );
        }
        for action in ["started", "done"] {
            assert_eq!(
                default_reply_timeout(&queue(action)),
                Some(QUEUE_NOTIFY_REPLY_TIMEOUT),
                "届かなくても構わない往復（{action}）は短く切る"
            );
        }
        assert!(QUEUE_NOTIFY_REPLY_TIMEOUT < QUEUE_REPLY_TIMEOUT);
        assert_eq!(
            default_reply_timeout(&Request::List),
            Some(DEFAULT_REPLY_TIMEOUT)
        );
        assert_eq!(
            default_reply_timeout(&Request::OrchestratorReport {
                pane_id: Some(3),
                lines: None,
                messages: None,
                worker: None,
            }),
            Some(DEFAULT_REPLY_TIMEOUT),
            "worker の報告も永久には待たない"
        );
        assert!(QUEUE_REPLY_TIMEOUT < DEFAULT_REPLY_TIMEOUT);
    }

    #[test]
    fn 外の仕事の終わりを待つ要求は上限なし() {
        let install = Request::LspServer {
            action: "install".into(),
            name: None,
            set: None,
        };
        assert_eq!(default_reply_timeout(&install), None, "言語サーバの取得");
        let status = Request::LspServer {
            action: "status".into(),
            name: None,
            set: None,
        };
        assert_eq!(
            default_reply_timeout(&status),
            Some(DEFAULT_REPLY_TIMEOUT),
            "状態の読み取りは安全網のまま"
        );
        let update = Request::Update {
            action: Some("apply".into()),
            channel: None,
        };
        assert_eq!(default_reply_timeout(&update), None, "更新のダウンロード");
        let stage = Request::GitStage {
            pane: None,
            paths: vec!["a".into()],
        };
        assert_eq!(
            default_reply_timeout(&stage),
            None,
            "git の書き込みは同じリポジトリで 1 本ずつ（前の push の終わりを待つ）"
        );
        assert_eq!(
            default_reply_timeout(&Request::GitConflicts { pane: None }),
            Some(DEFAULT_REPLY_TIMEOUT),
            "読むだけの conflicts は順番を待たないので安全網のまま"
        );
    }

    #[test]
    fn env_の上書きと_a_b() {
        let d = Some(QUEUE_REPLY_TIMEOUT);
        assert_eq!(resolve_reply_timeout(d, None, false), d, "未設定は既定");
        assert_eq!(
            resolve_reply_timeout(d, Some("2"), false),
            Some(std::time::Duration::from_secs(2))
        );
        assert_eq!(
            resolve_reply_timeout(None, Some(" 7 "), false),
            Some(std::time::Duration::from_secs(7)),
            "上限なしの要求も env の秒数で切れる"
        );
        assert_eq!(
            resolve_reply_timeout(d, Some("0"), false),
            None,
            "0 は上限なし"
        );
        assert_eq!(
            resolve_reply_timeout(d, Some("x"), false),
            d,
            "読めなければ既定"
        );
        assert_eq!(
            resolve_reply_timeout(d, Some("-1"), false),
            d,
            "負は読めない = 既定"
        );
        assert_eq!(
            resolve_reply_timeout(d, Some("2"), true),
            None,
            "修正前（TAKO_2123_LEGACY=1）は上限なし"
        );
    }

    #[test]
    fn 時間切れの文言は秒数と上書きの口を出す() {
        use tako_core::i18n::Lang;
        // 表示言語は GUI の外の解決（実行環境で決まる）なので、日英の対を言語を明示して見る
        let m = crate::Reason::ReplyTimeout(30).text_in(Lang::Ja);
        assert!(m.starts_with("tako アプリが 30 秒応答しない"), "{m}");
        assert!(m.contains(REPLY_TIMEOUT_ENV), "{m}");
        let en = crate::Reason::ReplyTimeout(30).text_in(Lang::En);
        assert!(
            en.starts_with("the tako app has not replied for 30 s"),
            "{en}"
        );
        assert!(en.contains(REPLY_TIMEOUT_ENV), "{en}");
        let m = reply_timeout_message(std::time::Duration::from_secs(30));
        assert_eq!(
            m,
            crate::Reason::ReplyTimeout(30).text_in(crate::settings::client_lang())
        );
    }
}
