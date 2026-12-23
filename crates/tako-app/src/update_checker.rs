//! アプリ内自動更新チェッカー
//!
//! GitHub Releases から安定版（stable）とテスト版（test = prerelease）の 2 チャンネルを
//! チェックし、タブバー直下の上部通知カードで知らせる（内容の表示と更新の操作は専用画面
//! `update_window`。#616 でステータスバーから移した = FR-2.21）。配布系統（Homebrew / zip）を
//! 自動判別し、系統内で更新を実行する。更新完了後は自動再起動する。
//!
//! チャンネル制（#403）: GitHub Releases の prerelease フラグで stable / test を判別。
//! タグ例: stable = `v0.6.0`、test = `v0.6.0-test.1`。
//!
//! broken-brew 検知（#50）: brew upgrade 失敗等で「.app 実体あり・cask 台帳なし」の
//! 詰み状態を検知し、修復（`brew install --cask --force`）または zip フォールバックを提供。
//!
//! レート制限対策（#416）: gh CLI 認証トークンがあれば 5000req/h で API を叩く。
//! 2 チャンネル判定を /releases 一覧の 1 リクエストに統合。レート制限時はキャッシュ表示。
//!
//! プラットフォームフィルタ（#595）: 更新候補は「最新リリース」ではなく
//! **自分の環境向けアセットを含む最新リリース**。該当アセットが無いリリースは読み飛ばす。
//! macOS 先行リリース + Windows アセット後付け（#594 の運用）をしても、
//! Windows 側に「更新はあるがダウンロードできない」通知が出ない。
//! アセット命名規則の正は `tako_core::platform::release_assets`。
//!
//! Windows の適用（#2434）: 配布物は Inno Setup のインストーラーなので、zip の展開・`.app` の
//! 差し替えは使わない。インストーラーを検査して無言で起こし、tako が抜けたあとの入れ替えと
//! 起動し直しはインストーラーに任せる（`crate::platform::installer_update`。経路の振り分けは
//! [`apply_route`] の 1 か所）

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use tako_control::download_limits::{DownloadLimits, IdleCap};
use tako_core::i18n::Lang;
use tako_core::platform::release_assets::{self, Arch};
use tako_core::platform::support::Platform;

use crate::platform::installer_update;

/// 更新チェック間隔（24 時間）
pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// チェック失敗時のリトライ間隔（1 時間）
pub const RETRY_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// ビルド時に埋め込んだバージョン。build.rs が `CARGO_PKG_VERSION` に、
/// リリースビルド時の `TAKO_WIN_NUM`（例: "3"）があれば `-win.3` を付与した文字列。
///
/// **これは「このバイナリをビルドしたときの版数」であって、更新判定や画面表示に使う
/// 版数とは限らない**。それらには `effective_current_version()` を使うこと（#723）。
/// ここを直接使ってよいのは HTTP の User-Agent だけ（「どのビルドが叩いたか」を知りたいため）
pub const CURRENT_VERSION: &str = env!("TAKO_FULL_VERSION");

/// macOS で `.app` が入る正本の置き場。**Dock のピンが指しているのはこのパス**なので、
/// 更新の途中でここが空になってはいけない（#1042。差し替えは
/// `tako_core::platform::bundle_install::replace_bundle_in_place` を通す）。
/// 使う側は [`app_install_path`] を通す（検証プロセスだけが差し替え先を一時 dir へ向けられる = #3023）
pub const APP_INSTALL_PATH: &str = "/Applications/tako.app";

/// 更新判定と画面表示に使う「いま入っている版数」。
///
/// インストーラーが記録した版数（`DisplayVersion`）を最優先する。理由は #723:
/// すでに配布済みの `v0.5.13-win.1`〜`win.3` は `TAKO_WIN_NUM` 無しでビルドされており、
/// ビルド埋め込みの版数が一律 `0.5.13` になる。それを基準にすると「最新は win.3」と
/// 比べて永遠に「更新あり」になり、更新しても同じ版が入るだけの無限ループに陥る。
/// インストーラーの記録は win.1 の時点から正確なので、遡ってこの穴を塞げる。
///
/// ポータブル zip・開発ビルド・macOS では記録が無いので `CURRENT_VERSION` に落ちる。
///
/// 結果はプロセス内で 1 度だけ解決してキャッシュする。ステータスバーや設定ウィンドウの
/// 描画から呼ばれるので毎フレーム レジストリを引かせない（#212 / #168 で潰した
/// 「UI スレッドでの同期 syscall」を再び持ち込まないため）。実体が入れ替わるときは
/// 必ずプロセスも終わるので陳腐化しない。
pub fn effective_current_version() -> &'static str {
    static RESOLVED: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RESOLVED.get_or_init(|| {
        resolve_current_version(
            tako_core::platform::install_info::installed_version().as_deref(),
            CURRENT_VERSION,
        )
    })
}

/// `effective_current_version` の判定本体（純粋関数。テストから直接叩ける）。
///
/// インストーラーの記録が**パースできる版数のときだけ**採用する。読めない値
/// （手で書き換えられた・別形式）に引きずられてビルド埋め込みの版数を捨てないため
fn resolve_current_version(installed: Option<&str>, built_in: &str) -> String {
    if let Some(raw) = installed {
        let normalized = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
        if ParsedVersion::parse(normalized).is_some() {
            return normalized.to_string();
        }
    }
    built_in.to_string()
}

const OWNER_REPO: &str = "takushio2525/tako";

/// GitHub API で直近リリースを取得する URL
const RELEASES_API_URL: &str =
    "https://api.github.com/repos/takushio2525/tako/releases?per_page=30";

/// 直前の成功結果キャッシュ（レート制限時に表示用）
static CACHED_UPDATES: Mutex<Option<ChannelUpdates>> = Mutex::new(None);

/// リリースチャンネル
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Test,
}

impl Channel {
    pub fn label(&self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Test => "test",
        }
    }

    pub fn display_label(&self) -> &'static str {
        match self {
            Channel::Stable => crate::ui_text::update::channel_stable(),
            Channel::Test => crate::ui_text::update::channel_test(),
        }
    }
}

impl std::fmt::Display for Channel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

impl Channel {
    /// `stable` / `test` を読む（読めなければ断りの型で返す。#2365）
    pub fn parse_typed(s: &str) -> Result<Self, UpdateRefusal> {
        match s {
            "stable" => Ok(Channel::Stable),
            "test" => Ok(Channel::Test),
            _ => Err(UpdateRefusal::UnknownChannel(s.to_string())),
        }
    }
}

impl std::str::FromStr for Channel {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Channel::parse_typed(s).map_err(String::from)
    }
}

/// 更新チェック結果
#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub channel: Channel,
    pub html_url: String,
    pub download_url: Option<String>,
    /// 実際に選ばれた配布物のファイル名（#595）。
    /// 「自分の環境向けのどれを掴んだか」を CLI / MCP から確認できるようにする
    pub asset_name: Option<String>,
    /// リリースノート本文（GitHub Releases の `body`。#616 のアップデート画面で表示）。
    /// 追加の API リクエストは要らない（/releases の応答に既に含まれている）
    pub notes: Option<String>,
    /// 配布物の大きさ（asset の `size`）。Windows の腕が受けたインストーラーと突き合わせる（#2434）
    pub asset_size: Option<u64>,
    /// 配布物の sha256（asset の `digest` = `sha256:<16 進>`。#2434）
    pub asset_digest: Option<String>,
}

/// 更新候補を選ぶ基準になる実行環境（#595）。
///
/// **`Platform::current()` を直に見ずに引数で受ける**のは、macOS 上から
/// 「Windows クライアントにはどう見えるか」をテストするため
/// （`platform::support` と同じ設計方針）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetEnv {
    pub platform: Platform,
    /// マトリクス外の CPU では `None` = 自分向けの配布物は存在しない
    pub arch: Option<Arch>,
}

impl TargetEnv {
    pub fn current() -> Self {
        Self {
            platform: Platform::current(),
            arch: Arch::current(),
        }
    }
}

/// 2 チャンネル同時チェック結果
#[derive(Debug, Clone, Default)]
pub struct ChannelUpdates {
    pub stable: Option<UpdateInfo>,
    pub test: Option<UpdateInfo>,
    /// レート制限でキャッシュから取得した場合の補助表示（例: 「制限中・約50分後にリセット」）
    pub rate_limit_note: Option<String>,
}

/// 更新チェックのエラー（#59: エラーと「更新なし」を区別する）。
///
/// 文は表示言語に従う（#2365）: 日英の対は [`CheckError::text_in`] と中身の
/// [`NetworkCause::text_in`] / [`ParseCause::text_in`] の網羅 match で、日本語は #2365 より前の
/// 固定文とバイト一致。tako が書く中身（404・想定外のステータス・読み取り / JSON の失敗）は文字列では
/// なくバリアントで持つ（文字列で持つと作った時点の言語に固まり、英語の枠に日本語の中身が混ざる）
#[derive(Debug, Clone)]
pub enum CheckError {
    /// GitHub API / Web のレート制限（X-RateLimit-Reset の UNIX timestamp を含む）
    RateLimit { retry_after: Option<u64> },
    /// ネットワークエラー（DNS 解決失敗、接続タイムアウト等）
    Network(NetworkCause),
    /// レスポンスのパースに失敗
    Parse(ParseCause),
}

/// [`CheckError::Network`] の中身
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkCause {
    /// HTTP の層の失敗（文は HTTP ライブラリのもの = 英語のまま）
    Transport(String),
    /// 404 = `リリースが見つからない（リポジトリ未公開または未リリース）`
    ReleasesNotFound,
    /// `予期しないステータスコード: <status>`
    UnexpectedStatus(u16),
    /// 上限（[`UPDATE_HTTP_TIMEOUT`]）までに GitHub が応答を返し終えなかった（#3018。修正前は上限が無く返らなかった）
    TimedOut { waited_secs: u64 },
}

/// [`CheckError::Parse`] の中身（`<e>` はライブラリの文）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseCause {
    /// `レスポンス読み取りエラー: <e>`
    ReadBody(String),
    /// `JSON パースエラー: <e>`
    Json(String),
}

impl NetworkCause {
    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match）
    pub fn text_in(&self, lang: Lang) -> String {
        match (self, lang) {
            (Self::Transport(e), _) => e.clone(),
            (Self::ReleasesNotFound, Lang::Ja) => {
                "リリースが見つからない（リポジトリ未公開または未リリース）".into()
            }
            (Self::ReleasesNotFound, Lang::En) => {
                "releases not found (the repository is private or has no release yet)".into()
            }
            (Self::UnexpectedStatus(status), Lang::Ja) => {
                format!("予期しないステータスコード: {status}")
            }
            (Self::UnexpectedStatus(status), Lang::En) => {
                format!("unexpected status code: {status}")
            }
            (Self::TimedOut { waited_secs }, Lang::Ja) => format!(
                "GitHub が {waited_secs} 秒以内に応答しなかったので打ち切りました。\
                 回線を確かめてからもう一度実行してください"
            ),
            (Self::TimedOut { waited_secs }, Lang::En) => format!(
                "GitHub did not respond within {waited_secs} s and the check was stopped. \
                 Check the network, then run it again"
            ),
        }
    }
}

impl ParseCause {
    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match）
    pub fn text_in(&self, lang: Lang) -> String {
        match (self, lang) {
            (Self::ReadBody(e), Lang::Ja) => format!("レスポンス読み取りエラー: {e}"),
            (Self::ReadBody(e), Lang::En) => format!("cannot read the response body: {e}"),
            (Self::Json(e), Lang::Ja) => format!("JSON パースエラー: {e}"),
            (Self::Json(e), Lang::En) => format!("JSON parse error: {e}"),
        }
    }
}

impl CheckError {
    /// 表示言語を明示しての文言（#2365。(バリアント, 言語) の網羅 match。中身も同じ言語で引く）
    pub fn text_in(&self, lang: Lang) -> String {
        match (self, lang) {
            (
                Self::RateLimit {
                    retry_after: Some(ts),
                },
                Lang::Ja,
            ) => {
                format!(
                    "GitHub レート制限中（リセット: {}）",
                    reset_eta_in(*ts, lang)
                )
            }
            (
                Self::RateLimit {
                    retry_after: Some(ts),
                },
                Lang::En,
            ) => {
                format!(
                    "GitHub rate limit reached (resets {})",
                    reset_eta_in(*ts, lang)
                )
            }
            (Self::RateLimit { retry_after: None }, Lang::Ja) => "GitHub レート制限中".into(),
            (Self::RateLimit { retry_after: None }, Lang::En) => "GitHub rate limit reached".into(),
            (Self::Network(cause), Lang::Ja) => {
                format!("ネットワークエラー: {}", cause.text_in(lang))
            }
            (Self::Network(cause), Lang::En) => format!("network error: {}", cause.text_in(lang)),
            (Self::Parse(cause), Lang::Ja) => {
                format!("レスポンス解析エラー: {}", cause.text_in(lang))
            }
            (Self::Parse(cause), Lang::En) => {
                format!("response parse error: {}", cause.text_in(lang))
            }
        }
    }

    /// 応答の `error`（`message` は組んだその場の表示言語 = [`Self::to_string`] と同じ言語）
    pub fn to_json(&self) -> serde_json::Value {
        self.to_json_in(tako_core::i18n::lang())
    }

    /// [`Self::to_json`] の表示言語を明示する版（`message` は中身だけ = #2365 より前と同じ形）
    pub fn to_json_in(&self, lang: Lang) -> serde_json::Value {
        match self {
            CheckError::RateLimit { retry_after } => serde_json::json!({
                "type": "rate_limit",
                "message": self.text_in(lang),
                "retry_after": retry_after,
            }),
            CheckError::Network(cause) => {
                let mut json = serde_json::json!({
                    "type": "network",
                    "message": cause.text_in(lang),
                });
                // #3018: 上限での打ち切りだけ、機械が読める印を足す（それ以外の形は修正前と同じ）
                if let NetworkCause::TimedOut { waited_secs } = cause {
                    json["timed_out"] = serde_json::Value::Bool(true);
                    json["waited_secs"] = serde_json::json!(waited_secs);
                }
                json
            }
            CheckError::Parse(cause) => serde_json::json!({
                "type": "parse",
                "message": cause.text_in(lang),
            }),
        }
    }

    /// 次に確かめる期限（壁時計・unix 秒。#3107）。レート制限なら解除時刻（最低でも `now` の 60 秒後）、
    /// それ以外は [`RETRY_INTERVAL`] 後。修正前の `retry_duration`（解除時刻までの長さ・最低 60 秒）と
    /// `期限 - now` が同じ値になる（`tests::issue3107_再試行の期限は修正前の待ちの長さと同じ`）
    pub fn retry_due_at(&self, now: u64) -> u64 {
        match self {
            CheckError::RateLimit {
                retry_after: Some(ts),
            } => (*ts).max(now.saturating_add(60)),
            _ => now.saturating_add(RETRY_INTERVAL.as_secs()),
        }
    }
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 表示言語は組んだその場の 1 回（中身も同じ言語 = #2365）
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

/// レート制限が解けるまでの相対表記（`約N分後` / `in ~N min`）。言語を引数で受ける（#2365。
/// 1 つの文の中で枠と同じ言語に引く。#608）
fn reset_eta_in(unix_ts: u64, lang: Lang) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let remaining = unix_ts.saturating_sub(now);
    let minutes = remaining / 60;
    match (remaining, minutes, lang) {
        (0, _, Lang::Ja) => "まもなく".into(),
        (0, _, Lang::En) => "soon".into(),
        (_, 0, Lang::Ja) => format!("約{remaining}秒後"),
        (_, 0, Lang::En) => format!("in ~{remaining}s"),
        (_, _, Lang::Ja) => format!("約{minutes}分後"),
        (_, _, Lang::En) => format!("in ~{minutes} min"),
    }
}

/// UI に公開する更新状態
#[derive(Debug, Clone)]
pub enum UpdateState {
    /// チェック中 or 更新なし
    Idle,
    /// 新しいバージョンが利用可能（1 チャンネル以上）
    Available(ChannelUpdates),
    /// テスト版の不安定警告確認中
    TestWarning(UpdateInfo),
    /// 更新確認ダイアログ表示中（チャンネル情報付き）
    ConfirmPending(UpdateInfo),
    /// ダウンロード/更新中
    Updating(String),
    /// 更新完了 — 自動再起動する
    Done(String),
    /// 更新失敗（brew 失敗時は zip フォールバックを提案）
    Failed(String),
    /// brew 更新失敗 → zip フォールバック提案中
    BrewFailedFallback {
        brew_error: String,
        info: UpdateInfo,
    },
    /// 更新チェック失敗（#59: エラーの可視化。静かにリトライする）
    CheckFailed(String),
}

impl UpdateState {
    /// 自動チェックの結果で上書きしてよい状態か（#616）。
    ///
    /// ユーザーが確認・更新の最中（TestWarning / ConfirmPending / Updating）や、
    /// まだ読まれていない結果（Failed / BrewFailedFallback）を裏で消さないための判定。
    /// 「一度閉じたら出さない」はここではなくカードのキー（`card_key`）が担う
    pub fn is_replaceable_by_check(&self) -> bool {
        matches!(
            self,
            UpdateState::Idle
                | UpdateState::Available(_)
                | UpdateState::Done(_)
                | UpdateState::CheckFailed(_)
        )
    }
}

/// 配布系統の判定結果
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum InstallMethod {
    /// Homebrew Cask で管理されている
    Homebrew,
    /// zip ダウンロード等の手動配置
    Zip,
    /// .app 実体はあるが brew の cask 台帳に登録されていない（#50）。
    /// brew upgrade 失敗等で台帳と実体が乖離した詰み状態
    BrokenBrew,
    /// Windows: Inno Setup のインストーラーで入れた先から動いている（#2434）。
    /// 更新はインストーラーを検査して無言で起こす
    WindowsInstaller,
    /// Windows: インストーラーで入れた先の外から動いている（ポータブル zip・開発ビルド）。
    /// インストーラーは前回の入れた先へ入れるので、アプリ内では更新しない（#2434）
    WindowsPortable,
}

impl InstallMethod {
    pub fn label(&self) -> &'static str {
        match self {
            InstallMethod::Homebrew => "homebrew",
            InstallMethod::Zip => "zip",
            InstallMethod::BrokenBrew => "broken-brew",
            InstallMethod::WindowsInstaller => "windows-installer",
            InstallMethod::WindowsPortable => "windows-portable",
        }
    }
}

/// 配布系統の判別（高速パス: ファイルパスのみ。brew サブプロセスを呼ばない）。
/// broken-brew の検知には `detect_install_method_full()` を使う
pub fn detect_install_method() -> InstallMethod {
    if Platform::current() == Platform::Windows {
        return windows_install_method();
    }
    detect_install_method_inner(is_app_in_caskroom(), is_exe_in_caskroom())
}

/// Windows の配布系統（#2434）。インストーラーの記録（レジストリ）を引くので
/// プロセス内で 1 度だけ解決する（更新画面の描画から呼ばれる。#212 / #168 と同じ理由）
fn windows_install_method() -> InstallMethod {
    static METHOD: std::sync::OnceLock<InstallMethod> = std::sync::OnceLock::new();
    *METHOD.get_or_init(|| {
        let location = tako_core::platform::install_info::install_location();
        let installed = std::env::current_exe().is_ok_and(|exe| {
            crate::platform::installer_update::runs_from_install_dir(location.as_deref(), &exe)
        });
        if installed {
            InstallMethod::WindowsInstaller
        } else {
            InstallMethod::WindowsPortable
        }
    })
}

/// broken-brew を含む完全な配布系統判別（低速: brew サブプロセスを呼ぶ可能性あり）。
/// background executor や CLI/MCP の status から呼ぶ。render パスでは呼ばない。
/// brew を上限で打ち切ったときは zip と答える（理由まで要る呼び手は [`detect_install_method_probed`]）
pub fn detect_install_method_full() -> InstallMethod {
    detect_install_method_probed().method
}

/// [`detect_install_method_full`] の判別と、brew を上限で打ち切ったときの理由（#3018）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallMethodProbe {
    pub method: InstallMethod,
    /// brew の問い合わせを上限で打ち切った（`method` は zip として答えた = broken-brew は確かめていない）
    pub timeout: Option<UpdateProbeTimeout>,
}

/// broken-brew を含む判別の本体（#3018: brew の待ちに上限を持ち、打ち切ったら理由を返す）
pub fn detect_install_method_probed() -> InstallMethodProbe {
    let plain = |method| InstallMethodProbe {
        method,
        timeout: None,
    };
    let unconfirmed = |timeout| InstallMethodProbe {
        method: InstallMethod::Zip,
        timeout: Some(timeout),
    };
    // Windows に brew は無い（台帳の確認もしない）
    if Platform::current() == Platform::Windows {
        return plain(windows_install_method());
    }
    let app_in_caskroom = is_app_in_caskroom();
    let exe_in_caskroom = is_exe_in_caskroom();
    let fast = detect_install_method_inner(app_in_caskroom, exe_in_caskroom);
    if fast != InstallMethod::Zip {
        return plain(fast);
    }
    // **テストプロセスからは外部コマンドを起こさない**（#1253。#944 の
    // `claude agents --json` と同型）。ここは `brew --version` / `brew list --cask` を
    // 起こすので、`cargo test` がユーザーの `~/Library/Caches/Homebrew` を
    // 書き換えていた（実測: 空の HOME で回すと 698 ファイル出来る）。
    // 判定材料はファイルパスだけの高速パスに落とす = Zip
    if tako_core::paths::is_test_process() && !tako_core::paths::issue944_legacy() {
        return plain(InstallMethod::Zip);
    }
    // Zip 判定だが、実は broken-brew かもしれない — brew の台帳を確認
    // （短絡の順は修正前と同じ: 実体が無い・brew が無いなら台帳は聞かない）
    if !applications_tako_app_exists() {
        return plain(InstallMethod::Zip);
    }
    match is_brew_available() {
        BrewAnswer::Yes => {}
        BrewAnswer::No => return plain(InstallMethod::Zip),
        BrewAnswer::TimedOut(timeout) => return unconfirmed(timeout),
    }
    match is_brew_cask_registered() {
        BrewAnswer::Yes => plain(InstallMethod::Zip),
        BrewAnswer::No => plain(InstallMethod::BrokenBrew),
        BrewAnswer::TimedOut(timeout) => unconfirmed(timeout),
    }
}

fn is_app_in_caskroom() -> bool {
    if let Some(bundle) = app_bundle_path() {
        let resolved = std::fs::canonicalize(&bundle).unwrap_or(bundle);
        return resolved.to_string_lossy().contains("/Caskroom/");
    }
    false
}

fn is_exe_in_caskroom() -> bool {
    if let Ok(exe) = std::env::current_exe() {
        let resolved = std::fs::canonicalize(&exe).unwrap_or(exe);
        let s = resolved.to_string_lossy();
        return s.contains("/Caskroom/") || s.contains("/Cellar/");
    }
    false
}

/// 高速パスの判定ロジック（テスト用に公開）
fn detect_install_method_inner(app_in_caskroom: bool, exe_in_caskroom: bool) -> InstallMethod {
    if app_in_caskroom || exe_in_caskroom {
        InstallMethod::Homebrew
    } else {
        InstallMethod::Zip
    }
}

/// `/Applications/tako.app`（[`app_install_path`]）が存在するか（シンボリックリンクでも実体でも OK）
fn applications_tako_app_exists() -> bool {
    app_install_path().exists()
}

/// brew コマンドが使えるか
fn is_brew_available() -> BrewAnswer {
    brew_answer(&["--version"])
}

/// brew の cask 台帳に tako が登録されているか
fn is_brew_cask_registered() -> BrewAnswer {
    brew_answer(&["list", "--cask", "takushio2525/tako/tako"])
}

/// 判別に使う brew の 1 回の問い合わせの答え（#3018）
#[derive(Debug, Clone, PartialEq, Eq)]
enum BrewAnswer {
    /// 終了コード 0 で終わった
    Yes,
    /// 0 以外で終わった・起こせなかった（PATH に無い）
    No,
    /// 上限（[`update_probe_timeout`]）までに終わらなかったので打ち切った（孫まで止めた）
    TimedOut(UpdateProbeTimeout),
}

/// brew を上限つきで問い合わせる（#3018）。実行ファイルはこのプロセスの PATH で引いた絶対パス
/// （[`update_cli`] = #2513）、待ちは門番 `agent_probe::output_within`（テストプロセスからは起こさない = #1261・
/// 打ち切ったらプロセスグループごと止める = #2942）。A/B（`TAKO_3018_LEGACY=1`）は修正前の形
fn brew_answer(args: &[&str]) -> BrewAnswer {
    if tako_control::dispatch::issue3018_legacy() {
        return brew_answer_legacy(args);
    }
    let Some(program) = update_cli("brew") else {
        return BrewAnswer::No;
    };
    match tako_control::agent_probe::output_within(&program, args, update_probe_timeout()) {
        tako_core::probe::Outcome::Done { status, .. } if status.success() => BrewAnswer::Yes,
        tako_core::probe::Outcome::Done { .. } | tako_core::probe::Outcome::Failed { .. } => {
            BrewAnswer::No
        }
        tako_core::probe::Outcome::TimedOut { label, waited, .. } => {
            BrewAnswer::TimedOut(UpdateProbeTimeout::Brew {
                command: label,
                waited_secs: waited.as_secs(),
            })
        }
    }
}

/// 修正前の brew の問い合わせ（#3018 の A/B の腕だけが呼ぶ）: 素の名前・上限なし
fn brew_answer_legacy(args: &[&str]) -> BrewAnswer {
    // #586: GUI プロセスからの起動なのでコンソールウィンドウを出させない
    let ok =
        tako_core::platform::process::no_console_window(&mut std::process::Command::new("brew"))
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    if ok {
        BrewAnswer::Yes
    } else {
        BrewAnswer::No
    }
}

/// broken-brew 状態の詳細診断（判別をもう 1 回やり直す。#3018 の A/B の status だけが呼ぶ = 修正前の形）
pub fn diagnose_broken_brew() -> Option<BrokenBrewDiagnosis> {
    broken_brew_diagnosis(detect_install_method_full())
}

/// 判別済みの配布系統から broken-brew の診断を組む（#3018: status は判別を 1 回だけ行い、その答えから組む）
fn broken_brew_diagnosis(method: InstallMethod) -> Option<BrokenBrewDiagnosis> {
    (method == InstallMethod::BrokenBrew).then(|| BrokenBrewDiagnosis {
        app_path: app_install_path().display().to_string(),
        brew_available: true,
        cask_registered: false,
        repair_command: "brew install --cask takushio2525/tako/tako --force".into(),
    })
}

// ---------------------------------------------------------------------------
// 更新確認の外部の待ち（#3018）
// ---------------------------------------------------------------------------

/// 更新確認が起こす外部 CLI（`brew --version` / `brew list --cask` / `gh auth token`）1 本の待ちの上限（#3018）。
/// 実測でいちばん遅い `brew list --cask` の 0.28〜0.47 秒の 20 倍余り。打ち切ったら孫まで止め、
/// 「確かめられなかった」を理由と次の一手つきで応答へ載せる（[`UpdateProbeTimeout`]）
const UPDATE_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// GitHub API の 1 回の GET の上限（#3018。名前の解決から本文の読み終わりまで = ureq の `timeout_global`）。
/// 修正前は上限を設定しておらず、回線が詰まると返らなかった
const UPDATE_HTTP_TIMEOUT: Duration = Duration::from_secs(20);

/// 検証専用: 2 つの上限を秒で上書きする（[`verification_env`] の門の内側でだけ読む = 本番の GUI では効かない。
/// 打ち切りの実経路を短い上限で確かめるため）
const TIMEOUT_OVERRIDE_ENV: &str = "TAKO_3018_TIMEOUT_SECS";

/// 検証専用: GitHub API の宛先を上書きする（門は [`TIMEOUT_OVERRIDE_ENV`] と同じ。待たせる偽のサーバーへ向けるため）
const RELEASES_URL_OVERRIDE_ENV: &str = "TAKO_3018_RELEASES_URL";

/// 検証専用の env を読む。検証プロセス（`TAKO_ISOLATED` / セルフテスト / テスト）でなければ読まない
fn verification_env(name: &str) -> Option<String> {
    verification_env_in(tako_core::paths::is_verification_process(), name)
}

/// [`verification_env`] の本体（門の答えを受ける。本番の GUI = 偽で上書きを読まないことをテストが直に確かめる）
fn verification_env_in(verification: bool, name: &str) -> Option<String> {
    if !verification {
        return None;
    }
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// 検証専用: zip の差し替え先（[`APP_INSTALL_PATH`]）を上書きする（#3023。[`verification_env`] の門の内側でだけ
/// 読む = 本番の GUI では効かない。隔離 GUI の実経路で一時 dir の偽の tako.app を差し替えるため）
const APP_INSTALL_PATH_OVERRIDE_ENV: &str = "TAKO_3023_APP_INSTALL_PATH";

/// zip の差し替え先・broken-brew の判別と診断が見る `.app` の置き場（#3023: 正本はここ 1 か所）。
/// 本番は [`APP_INSTALL_PATH`]。検証プロセスだけ [`APP_INSTALL_PATH_OVERRIDE_ENV`] で上書きできる
fn app_install_path() -> PathBuf {
    verification_env(APP_INSTALL_PATH_OVERRIDE_ENV)
        .map_or_else(|| PathBuf::from(APP_INSTALL_PATH), PathBuf::from)
}

/// 外部 CLI 1 本の待ちの上限（#3018）
fn update_probe_timeout() -> Duration {
    tako_core::probe::parse_timeout_secs(
        verification_env(TIMEOUT_OVERRIDE_ENV).as_deref(),
        UPDATE_PROBE_TIMEOUT,
    )
}

/// GitHub API の GET の上限（#3018）
fn update_http_timeout() -> Duration {
    tako_core::probe::parse_timeout_secs(
        verification_env(TIMEOUT_OVERRIDE_ENV).as_deref(),
        UPDATE_HTTP_TIMEOUT,
    )
}

/// GitHub API の宛先（検証プロセスだけ [`RELEASES_URL_OVERRIDE_ENV`] で差し替えられる）
fn releases_api_url() -> String {
    verification_env(RELEASES_URL_OVERRIDE_ENV).unwrap_or_else(|| RELEASES_API_URL.to_string())
}

// ---------------------------------------------------------------------------
// 自動確認の予定（#3107）
// ---------------------------------------------------------------------------
//
// 自動確認（起動時 + 24 時間ごと・失敗は 1 時間後・レート制限は解除時刻。#403 / #59 / #416）の期限は
// **壁時計（unix 秒）で持つ**。修正前は待ちの全長を GPUI の timer 1 本で待っていたが、GPUI の macOS の
// timer は `dispatch_after(DISPATCH_TIME_NOW + 期間)` で、その時計（`mach_absolute_time`）はスリープ中に
// 進まない。毎晩眠るノートでは「24 時間ごと」が実時間で 2〜3 日おきになっていた。
//
// ループ（main.rs の自動更新チェック）は [`schedule_poll`]（既定 [`SCHEDULE_POLL`] = 5 分）ごとに起き、
// 壁時計が期限を過ぎたか・直前の確認より戻ったかを [`schedule_step`] で比べるだけ（時計の読みと整数の
// 比較 = ネットワークにもディスクにも触らない）。期限が周期より近ければその長さだけ眠る。
// 次の確認の予定は `tako update`（status）の `auto_check` に出る（[`auto_check_json`]）。
//
// 検証の口（本物のスリープ・時刻の変更をしない確かめ）はすべて [`verification_env`] の門の内側で読む
// = 本番の GUI では効かない: ループの opt-in（[`AUTO_CHECK_OPT_IN_ENV`]）・周期（[`POLL_OVERRIDE_ENV`]）・
// 壁時計のずらし（[`CLOCK_JUMP_ENV`]）・A/B（[`ISSUE3107_LEGACY_ENV`]）。実経路は
// `scripts/test-update-schedule-3107.sh`、番犬は `crates/tako-control/tests/issue3107_update_schedule_watchdog.rs`

/// 自動確認のループが起きる周期の上限（#3107）。スリープ明け・時刻の変更から確認が走るまでの遅れの
/// 上限（起きていた時間で）でもある。1 日 288 回起きるが、1 回の処理は時計の読みと比較だけ
pub const SCHEDULE_POLL: Duration = Duration::from_secs(5 * 60);

/// 期限で確かめるとき、壁時計の経過が起きていた時間よりこれ以上長ければ persist.log へ残す（#3107。
/// スリープを挟んだ = 修正前なら遅れていた回だけを書く。ふだんの 24 時間ごとの確認では書かない）
const SLEEP_GAP_LOG: Duration = Duration::from_secs(10 * 60);

/// #3107 の A/B（`1` = 修正前と同じく、待ちの全長を単調時計の timer 1 本で待つ）。検証プロセスだけが読む
pub const ISSUE3107_LEGACY_ENV: &str = "TAKO_3107_LEGACY";

/// 検証専用: 検証プロセス（隔離 GUI ほか）でも自動確認のループを走らせる。宛先の上書き
/// （[`RELEASES_URL_OVERRIDE_ENV`]）が立っているときだけ効く = 検証から本物の GitHub へは出ない
const AUTO_CHECK_OPT_IN_ENV: &str = "TAKO_3107_AUTO_CHECK";

/// 検証専用: 周期（[`SCHEDULE_POLL`]）を秒で上書きする
const POLL_OVERRIDE_ENV: &str = "TAKO_3107_POLL_SECS";

/// 検証専用: ループの開始から N 秒（単調時計）経ったら壁時計を ±M 秒ずらす（`N:M`。例 `8:90000` =
/// 8 秒後に 25 時間進める = 眠っていた / `8:-3600` = 1 時間戻す = 時刻の変更）
const CLOCK_JUMP_ENV: &str = "TAKO_3107_CLOCK_JUMP";

/// 「1 / true / on」を真と読む（この節の検証の口の共通の読み）
fn env_flag_on(value: Option<String>) -> bool {
    matches!(value.as_deref(), Some("1" | "true" | "on"))
}

/// #3107 の A/B が立っているか（検証プロセスの門の内側でだけ読む = 本番の GUI では常に偽）
pub fn issue3107_legacy() -> bool {
    issue3107_legacy_in(tako_core::paths::is_verification_process())
}

/// [`issue3107_legacy`] の本体（門の答えを受ける）
fn issue3107_legacy_in(verification: bool) -> bool {
    env_flag_on(verification_env_in(verification, ISSUE3107_LEGACY_ENV))
}

/// 自動確認のループを走らせるか（#403 / #3107）。
///
/// セルフテストと隔離モード（`TAKO_ISOLATED`）では外部 GitHub へ出ず、更新通知バッジも出さない（修正前と
/// 同じ判定）。検証プロセスだけ [`AUTO_CHECK_OPT_IN_ENV`] + 宛先の上書きで走らせられる
pub fn auto_check_enabled() -> bool {
    let verification = tako_core::paths::is_verification_process();
    auto_check_enabled_in(
        std::env::var_os("TAKO_SELF_TEST").is_some(),
        matches!(
            std::env::var("TAKO_ISOLATED").ok().as_deref(),
            Some("1" | "true" | "on")
        ),
        env_flag_on(verification_env_in(verification, AUTO_CHECK_OPT_IN_ENV)),
        verification_env_in(verification, RELEASES_URL_OVERRIDE_ENV).is_some(),
    )
}

/// [`auto_check_enabled`] の判定本体（env を読まない）
fn auto_check_enabled_in(
    self_test: bool,
    isolated: bool,
    opt_in: bool,
    url_overridden: bool,
) -> bool {
    if !self_test && !isolated {
        return true;
    }
    opt_in && url_overridden
}

/// 自動確認のループの周期（#3107。検証プロセスだけ [`POLL_OVERRIDE_ENV`] で縮められる）
pub fn schedule_poll() -> Duration {
    tako_core::probe::parse_timeout_secs(
        verification_env(POLL_OVERRIDE_ENV).as_deref(),
        SCHEDULE_POLL,
    )
}

/// いまの壁時計（unix 秒）
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 自動確認の予定（#3107）。期限は壁時計（unix 秒）で持つ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckSchedule {
    /// 直前の確認を終えた壁時計（unix 秒）
    pub checked_at: u64,
    /// 次に確かめる期限（壁時計・unix 秒）
    pub due_at: u64,
}

impl CheckSchedule {
    /// 確認の結果から次の予定を組む。成功（`None`）は [`CHECK_INTERVAL`] 後、失敗は
    /// [`CheckError::retry_due_at`]（レート制限は解除時刻・それ以外は [`RETRY_INTERVAL`] 後）
    pub fn after(checked_at: u64, error: Option<&CheckError>) -> Self {
        let due_at = match error {
            None => checked_at.saturating_add(CHECK_INTERVAL.as_secs()),
            Some(e) => e.retry_due_at(checked_at),
        };
        Self { checked_at, due_at }
    }
}

/// ループの 1 周の判定（#3107）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleStep {
    /// いま確かめる
    CheckNow(DueReason),
    /// この長さだけ眠ってから判定し直す
    Sleep(Duration),
}

/// 確かめる理由（#3107）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DueReason {
    /// 壁時計が期限を過ぎた
    Due,
    /// 壁時計が直前の確認より戻った（時刻の変更）。戻った分だけ期限が遠のいたまま止まらないよう、待たずに確かめる
    ClockBack,
}

/// ループの 1 周の判定（#3107。純関数）。
///
/// `now` = 壁時計（unix 秒）、`awake` = 直前の確認からの単調時計の経過（スリープ中は進まない）、
/// `poll` = 周期の上限。修正後は壁時計だけを見る: 直前の確認より戻っていれば・期限を過ぎていれば確かめ、
/// そうでなければ期限までと周期の短い方だけ眠る。`legacy`（A/B）は修正前の 1 本の timer と同じく、単調時計で
/// 待ちの全長（`due_at - checked_at`）を待つ（`awake` だけを見て壁時計を見ない）
pub fn schedule_step(
    schedule: &CheckSchedule,
    now: u64,
    awake: Duration,
    poll: Duration,
    legacy: bool,
) -> ScheduleStep {
    if legacy {
        let wait = Duration::from_secs(schedule.due_at.saturating_sub(schedule.checked_at));
        return match wait.checked_sub(awake) {
            Some(rest) if !rest.is_zero() => ScheduleStep::Sleep(rest),
            _ => ScheduleStep::CheckNow(DueReason::Due),
        };
    }
    if now < schedule.checked_at {
        return ScheduleStep::CheckNow(DueReason::ClockBack);
    }
    if now >= schedule.due_at {
        return ScheduleStep::CheckNow(DueReason::Due);
    }
    let poll = poll.max(Duration::from_secs(1));
    ScheduleStep::Sleep(Duration::from_secs(schedule.due_at - now).min(poll))
}

/// 確かめる直前に persist.log へ残す 1 行（#3107）。時計が戻ったときと、期限で確かめる回のうち壁時計の
/// 経過が起きていた時間より [`SLEEP_GAP_LOG`] 以上長い（= スリープを挟んだ）ときだけ。それ以外は `None`
pub fn due_log_line(
    schedule: &CheckSchedule,
    now: u64,
    awake: Duration,
    reason: DueReason,
) -> Option<String> {
    match reason {
        DueReason::ClockBack => Some(format!(
            "更新確認: 壁時計が直前の確認（unix {}）より戻っていた（いま unix {now}）ので、期限（unix {}）を待たずに確かめる（#3107）",
            schedule.checked_at, schedule.due_at
        )),
        DueReason::Due => {
            let wall = now.saturating_sub(schedule.checked_at);
            let awake = awake.as_secs();
            (wall >= awake.saturating_add(SLEEP_GAP_LOG.as_secs())).then(|| {
                format!(
                    "更新確認: 期限（unix {}）を過ぎたので確かめる。直前の確認から壁時計で {wall} 秒・\
                     起きていた時間で {awake} 秒（スリープを挟んだ。修正前の待ち方ならまだ待っていた。#3107）",
                    schedule.due_at
                )
            })
        }
    }
}

/// 自動確認が読む壁時計（#3107）。本番は `SystemTime::now()` そのもの。検証プロセスだけ [`CLOCK_JUMP_ENV`] で
/// 「ループの開始から N 秒後に ±M 秒ずらす」を差し込める（本物のスリープ・時刻の変更をしない確かめ）
pub struct ScheduleClock {
    started: std::time::Instant,
    jump: Option<ClockJump>,
}

/// 壁時計のずらし（[`CLOCK_JUMP_ENV`]）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClockJump {
    /// ループの開始からの単調時計の経過がこれ以上になったらずらす
    after: Duration,
    /// ずらす秒数（負 = 戻す）
    shift_secs: i64,
}

impl ScheduleClock {
    /// 検証の口を 1 度だけ読んで作る（ループの開始で 1 回。周期ごとに env を読まない）
    pub fn from_env() -> Self {
        Self {
            started: std::time::Instant::now(),
            jump: verification_env(CLOCK_JUMP_ENV)
                .as_deref()
                .and_then(parse_clock_jump),
        }
    }

    /// いまの壁時計（unix 秒。ずらしの注入があれば当てた後）
    pub fn now_unix(&self) -> u64 {
        shifted_now(unix_now(), self.started.elapsed(), self.jump)
    }
}

/// [`CLOCK_JUMP_ENV`] の値（`N:M`）を読む。読めなければ `None` = ずらさない
fn parse_clock_jump(raw: &str) -> Option<ClockJump> {
    let (after, shift) = raw.trim().split_once(':')?;
    Some(ClockJump {
        after: Duration::from_secs(after.trim().parse().ok()?),
        shift_secs: shift.trim().parse().ok()?,
    })
}

/// 壁時計にずらしを当てる（純関数）
fn shifted_now(real: u64, since_start: Duration, jump: Option<ClockJump>) -> u64 {
    match jump {
        Some(j) if since_start >= j.after => real.saturating_add_signed(j.shift_secs),
        _ => real,
    }
}

/// 自動確認の最新の予定（ループが確認のたびに書き、status が読む）
static AUTO_CHECK_SCHEDULE: Mutex<Option<CheckSchedule>> = Mutex::new(None);

/// 確認を終えたループが次の予定を載せる（#3107）
pub fn publish_schedule(schedule: CheckSchedule) {
    if let Ok(mut guard) = AUTO_CHECK_SCHEDULE.lock() {
        *guard = Some(schedule);
    }
}

/// `tako update`（status）の `auto_check`（#3107）。`enabled` = このプロセスで自動確認のループが走るか、
/// `last_check_at` / `next_check_at` = 直前の確認と次の期限（壁時計・unix 秒。まだ 1 度も終えていなければ null）
fn auto_check_json(enabled: bool, schedule: Option<CheckSchedule>) -> serde_json::Value {
    serde_json::json!({
        "enabled": enabled,
        "last_check_at": schedule.map(|s| s.checked_at),
        "next_check_at": schedule.map(|s| s.due_at),
    })
}

/// 更新確認が問い合わせる外部 CLI の実行ファイル（#3018 / #2513）。
///
/// GUI は長生きするので、素の名前のまま起こすと PATH の手前の空振りのたびに親の実行ファイルのままの子が
/// 一瞬でき、install の差し替えの後は AppleSystemPolicy に 1 本ずつ拒否される。このプロセスの PATH で
/// 絶対パスへ引いて起こす（`exe::find_in_process_path` = 子を起こさず、起こすたびに引き直す）。
/// unix で PATH に無ければ `None` = 起こさない（素の名前で起こしても ENOENT で終わるだけ = 答えは同じ
/// 「使えない」。Dock から起こした GUI の PATH は `/usr/bin:/bin:/usr/sbin:/sbin` で brew / gh は無い）。
/// Windows は素の名前（`CreateProcessW` の探索は空振りで子を作らない）
fn update_cli(name: &str) -> Option<String> {
    if cfg!(unix) {
        tako_core::platform::exe::find_in_process_path(name)
    } else {
        Some(name.to_string())
    }
}

/// 適用・修復が起こす `brew`（#3018 / #2513）。起こすたびにこのプロセスの PATH で引いた絶対パス
/// （PATH に無ければ素の名前 = 起こせずに `BrewNotRun` の断り = 修正前と同じ答え）。待ちは上限なしのまま
/// （ダウンロードを含み、利用者が終わりを待つ操作。適用系を UI スレッドの外へ出すのは #3023）
fn brew_for_apply() -> String {
    if tako_control::dispatch::issue3018_legacy() {
        return "brew".to_string();
    }
    tako_core::platform::exe::resolve_for_spawn("brew")
}

// ---------------------------------------------------------------------------
// 検証プロセスの適用・修復の門（#3036）
// ---------------------------------------------------------------------------
//
// 適用・修復は機械全体の配布物に触る（zip で `/Applications/tako.app` を差し替える・本物の Homebrew へ
// `brew upgrade` / `brew install --force` を打つ・Windows のインストーラーで入っている tako を入れ替える）。
// 隔離した検証は利用者の本番の環境に触らない、が既定の方針（#2619 / #2624 / #2959 / #2531）なのに、
// 適用だけが「差し替え先の上書きを付け忘れると本物を書く」opt-out だった。
//
// 門は [`machine_gate`] の 1 実装。**検証プロセスでなければ常に通す**（本番の GUI の挙動は変えない）。
// 検証プロセスで通す理由は操作ごと:
//
// - zip の差し替え（apply の zip 経路・apply-zip）: 差し替え先（`app_install_path()` = 検証プロセスだけが
//   読む上書きの口 #3023）が一時ディレクトリの**中**（一時ディレクトリそのものは不可）
// - `brew upgrade` / `brew install --force`（apply の Homebrew 経路・repair）: 起こす brew の実体が一時
//   ディレクトリの中（偽の brew を PATH の先頭に置いて起こした GUI = #3018 の実行ファイルの口）
// - Windows のインストーラー（apply の Windows 経路）: 偽物を差し込む口が無いので通さない
//
// 「一時ディレクトリの中」は検証プロセスが書いてよい置き場の判定の 1 実装（`claude_mod_install::write_guard`。
// 実体のパスへ直して `temp_dir()` / `/tmp` の配下か・`..` を含まないか）を引く。
// A/B は `TAKO_3036_LEGACY=1`（[`ISSUE3036_LEGACY_ENV`]）。番犬は
// `crates/tako-control/tests/issue3036_verification_update_gate_watchdog.rs`

/// #3036 の A/B の env（`1` = 修正前と同じく、検証プロセスでも差し替え先・brew・インストーラーを確かめずに適用する）
pub const ISSUE3036_LEGACY_ENV: &str = "TAKO_3036_LEGACY";

/// #3036 の A/B が立っているか（要求のたびに読む = テストが `run_alone!` の子で切り替えられる）
fn issue3036_legacy() -> bool {
    matches!(
        std::env::var(ISSUE3036_LEGACY_ENV).ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

/// 門が閉じているか（検証プロセス = `is_verification_process()` で、A/B でない）。本番の GUI では常に開いている
fn machine_gate_closed() -> bool {
    tako_core::paths::is_verification_process() && !issue3036_legacy()
}

/// 適用・修復で brew に打つ操作（argv の正本はここ 1 か所 = 起こす子と断りの文が同じ字面を引く）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrewApply {
    /// `brew upgrade --cask takushio2525/tako/tako`（apply の Homebrew の経路）
    Upgrade,
    /// `brew install --cask takushio2525/tako/tako --force`（repair）
    Repair,
}

impl BrewApply {
    /// brew に渡す引数（#3036 より前の字面とバイト一致 = `tests::issue3036_本番のguiの答えは修正前と同じ`）
    fn args(self) -> &'static [&'static str] {
        match self {
            Self::Upgrade => &["upgrade", "--cask", "takushio2525/tako/tako"],
            Self::Repair => &["install", "--cask", "takushio2525/tako/tako", "--force"],
        }
    }

    /// 断りの文に載せるコマンド行
    fn command_line(self) -> String {
        format!("brew {}", self.args().join(" "))
    }
}

/// 門に通す、機械全体の配布物に触る操作（#3036。通す理由は操作ごと = 節の頭）
#[derive(Debug, Clone, Copy)]
enum MachineOp<'a> {
    /// zip を展開して `dest` の `.app` を差し替える
    ReplaceBundle { dest: &'a Path },
    /// `program` の brew で `op` を打つ（`program` は起こす実体。素の名前は PATH で引いてから渡す）
    Brew { op: BrewApply, program: &'a str },
    /// Windows のインストーラーを取得して起こす
    RunInstaller,
}

/// 門が断った理由（#3036。文は [`UpdateRefusal::text_in`] の網羅 match）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MachineGateBlock {
    /// zip の差し替え先が一時ディレクトリの中に無い（上書きが無い = 本物の `.app` を含む。`dest` は表示用）
    BundleOutsideTemp { dest: String },
    /// 起こす brew の実体が一時ディレクトリの中に無い（本物の Homebrew）。`None` は PATH に無い
    BrewOutsideTemp { op: BrewApply, brew: Option<String> },
    /// Windows のインストーラーの経路（偽物を差し込む口が無い = 本物の tako を入れ替える）
    Installer,
}

/// 一時ディレクトリの中か（検証プロセスが書いてよい置き場の判定の 1 実装を引く）
fn in_temp_dir(path: &Path) -> bool {
    tako_core::claude_mod_install::write_guard(path, true).is_ok()
}

/// 断りの文に載せるパス（ホームは `~` に縮める）
fn shown_path(path: &Path) -> String {
    tako_core::paths::shorten_home(&path.display().to_string())
}

/// 門（#3036。**判定はこの 1 実装**）。`closed` は [`machine_gate_closed`] の答え（テストは両アームを直に渡す）。
/// 開いていれば常に通す = 本番の GUI の経路は変えない
fn machine_gate(closed: bool, op: MachineOp<'_>) -> Result<(), UpdateRefusal> {
    if !closed {
        return Ok(());
    }
    let block = match op {
        MachineOp::ReplaceBundle { dest } => {
            // 差し替えは置き場ごと入れ替えるので、一時ディレクトリそのもの（`/tmp` など）は不可 = 親も中にあること
            if in_temp_dir(dest) && dest.parent().is_some_and(in_temp_dir) {
                return Ok(());
            }
            MachineGateBlock::BundleOutsideTemp {
                dest: shown_path(dest),
            }
        }
        MachineOp::Brew { op, program } => {
            let path = Path::new(program);
            if path.is_absolute() && in_temp_dir(path) {
                return Ok(());
            }
            MachineGateBlock::BrewOutsideTemp {
                op,
                brew: path.is_absolute().then(|| shown_path(path)),
            }
        }
        MachineOp::RunInstaller => MachineGateBlock::Installer,
    };
    Err(UpdateRefusal::VerificationGate(block))
}

/// zip の差し替え先（[`app_install_path`]）を門に通す（#3036）。通ったら差し替えてよい置き場を返す
/// （判定した置き場と差し替える置き場を 1 つにする）
fn gated_bundle_dest() -> Result<PathBuf, UpdateRefusal> {
    let dest = app_install_path();
    machine_gate(
        machine_gate_closed(),
        MachineOp::ReplaceBundle { dest: &dest },
    )?;
    Ok(dest)
}

/// 適用・修復で brew を起こすコマンド（#3036: 門を通った brew だけ。argv は [`BrewApply::args`]）。
/// 門が閉じているときは素の名前をこのプロセスの PATH で引き、判定した実体をそのまま起こす。
/// 開いているときは [`brew_for_apply`] をそのまま起こす（#3036 より前と同じ）
fn gated_brew_command(op: BrewApply) -> Result<std::process::Command, UpdateRefusal> {
    let closed = machine_gate_closed();
    let mut program = brew_for_apply();
    if closed && !Path::new(&program).is_absolute() {
        if let Some(found) = tako_core::platform::exe::find_in_process_path(&program) {
            program = found;
        }
    }
    machine_gate(
        closed,
        MachineOp::Brew {
            op,
            program: &program,
        },
    )?;
    let mut command = std::process::Command::new(program);
    // #586: GUI プロセスからの起動なのでコンソールウィンドウを出させない
    tako_core::platform::process::no_console_window(&mut command).args(op.args());
    Ok(command)
}

/// 更新確認の外部の待ちを上限で打ち切った（#3018）。
///
/// 打ち切っても応答は返す（brew = 配布系統は zip として答え、broken-brew の判定は確かめていない・gh = 認証なしで
/// GitHub API を引いた）。応答には `probe_timeout`（[`Self::to_json_in`]）として理由と次の一手を載せる。
/// 文は表示言語の (バリアント, 言語) の網羅 match（#2365）。`command` は実行ファイル名と引数だけ
/// （`probe::label` = パスを含めない = #927）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateProbeTimeout {
    /// `brew --version` / `brew list --cask …`
    Brew { command: String, waited_secs: u64 },
    /// `gh auth token`
    Gh { command: String, waited_secs: u64 },
}

impl UpdateProbeTimeout {
    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match）
    pub fn text_in(&self, lang: Lang) -> String {
        match (self, lang) {
            (
                Self::Brew {
                    command,
                    waited_secs,
                },
                Lang::Ja,
            ) => format!(
                "`{command}` が {waited_secs} 秒以内に応答しなかったので打ち切りました。配布系統は zip として答え、\
                 brew の台帳との食い違い（broken-brew）は確かめていません。`brew doctor` で brew を確かめてから \
                 `tako update` をもう一度実行してください"
            ),
            (
                Self::Brew {
                    command,
                    waited_secs,
                },
                Lang::En,
            ) => format!(
                "`{command}` did not answer within {waited_secs} s and was stopped. The install method is reported \
                 as zip and the brew cask record (broken-brew) was not checked. Check brew with `brew doctor`, \
                 then run `tako update` again"
            ),
            (
                Self::Gh {
                    command,
                    waited_secs,
                },
                Lang::Ja,
            ) => format!(
                "`{command}` が {waited_secs} 秒以内に応答しなかったので打ち切り、認証なし（1 時間に 60 回まで）で \
                 GitHub を確かめました。`gh auth status` で gh を確かめてください"
            ),
            (
                Self::Gh {
                    command,
                    waited_secs,
                },
                Lang::En,
            ) => format!(
                "`{command}` did not answer within {waited_secs} s and was stopped; GitHub was checked without \
                 authentication (60 requests per hour). Check gh with `gh auth status`"
            ),
        }
    }

    /// 打ち切った問い合わせ（実行ファイル名と引数）と待った秒数（#3023: repair の断りが引く）
    pub fn command_and_secs(&self) -> (&str, u64) {
        match self {
            Self::Brew {
                command,
                waited_secs,
            }
            | Self::Gh {
                command,
                waited_secs,
            } => (command, *waited_secs),
        }
    }

    /// 応答の `probe_timeout`（`message` は [`Self::text_in`] と同じ言語）
    pub fn to_json_in(&self, lang: Lang) -> serde_json::Value {
        let (probe, command, waited_secs) = match self {
            Self::Brew {
                command,
                waited_secs,
            } => ("brew", command, waited_secs),
            Self::Gh {
                command,
                waited_secs,
            } => ("gh", command, waited_secs),
        };
        serde_json::json!({
            "probe": probe,
            "command": command,
            "waited_secs": waited_secs,
            "message": self.text_in(lang),
        })
    }
}

/// broken-brew 診断結果
#[derive(Debug, Clone, serde::Serialize)]
pub struct BrokenBrewDiagnosis {
    pub app_path: String,
    pub brew_available: bool,
    pub cask_registered: bool,
    pub repair_command: String,
}

/// broken-brew の修復: `brew install --cask --force` で台帳を再締結する（GUI の更新画面の口）。
/// 文は組んだその場の表示言語（#2365。型で受けるなら [`repair_brew_typed`]）
pub fn repair_brew() -> Result<String, String> {
    repair_brew_typed()
        .map(|note| note.to_string())
        .map_err(String::from)
}

/// [`repair_brew`] の型の口（#3023: 適用・修復は 1 本ずつ = 札を取ってから本体へ）
pub fn repair_brew_typed() -> Result<UpdateNote, UpdateRefusal> {
    let _slot = ApplySlot::claim()?;
    repair_brew_unlocked()
}

/// 修復の本体（札 = [`ApplySlot`] は呼び手が持つ）。
///
/// #3023: 判別の brew を上限で打ち切ったら、配布系統は確かめられていない。修正前はそれを zip と読んで
/// 「修復は不要」と断っていた（broken-brew かもしれないのに）。いまは理由と次の一手つきで
/// [`UpdateRefusal::RepairUnconfirmed`] で断る。A/B（`TAKO_3023_LEGACY=1`）は修正前の形
fn repair_brew_unlocked() -> Result<UpdateNote, UpdateRefusal> {
    let method = if tako_control::dispatch::issue3023_legacy() {
        detect_install_method_full()
    } else {
        let probed = detect_install_method_probed();
        if let Some(timeout) = probed.timeout {
            return Err(UpdateRefusal::RepairUnconfirmed(timeout));
        }
        probed.method
    };
    if method != InstallMethod::BrokenBrew {
        return Err(UpdateRefusal::RepairNotNeeded(method));
    }
    // #3018 / #2513: PATH で引いた絶対パスで起こす（待ちは上限なしのまま = [`brew_for_apply`]）。
    // #3036: 検証プロセスは一時ディレクトリの中の偽の brew でなければ打たない（[`gated_brew_command`]）
    let output = gated_brew_command(BrewApply::Repair)?
        .output()
        .map_err(|e| UpdateRefusal::BrewNotRun(e.to_string()))?;
    if output.status.success() {
        Ok(UpdateNote::Repaired)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(UpdateRefusal::BrewInstallFailed(stderr.into_owned()))
    }
}

/// 実行中の .app バンドルのパス（macOS 固有）
fn app_bundle_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    // /Applications/tako.app/Contents/MacOS/tako-app -> /Applications/tako.app
    let mut p = exe.as_path();
    loop {
        if p.extension().is_some_and(|e| e == "app") {
            return Some(p.to_path_buf());
        }
        p = p.parent()?;
    }
}

/// PATH 上の `tako` CLI 重複を検出する。
/// 自分のバンドル内 CLI と異なるパスに tako があれば警告対象。
pub fn detect_duplicate_cli() -> Vec<PathBuf> {
    let own_bundle = app_bundle_path();
    let mut seen = Vec::new();
    let Ok(path_var) = std::env::var("PATH") else {
        return seen;
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("tako");
        if !candidate.is_file() && !candidate.is_symlink() {
            continue;
        }
        let resolved = std::fs::canonicalize(&candidate).unwrap_or(candidate.clone());
        // 同じバンドル内なら OK
        if let Some(ref bundle) = own_bundle {
            let bundle_resolved = std::fs::canonicalize(bundle).unwrap_or_else(|_| bundle.clone());
            if resolved.starts_with(&bundle_resolved) {
                continue;
            }
        }
        if !seen
            .iter()
            .any(|p: &PathBuf| std::fs::canonicalize(p).unwrap_or(p.clone()) == resolved)
        {
            seen.push(candidate);
        }
    }
    seen
}

/// 指定チャンネルの最新版をチェック（#416: check_all_channels 1 本に統合）
pub fn check_channel(channel: Channel) -> Result<Option<UpdateInfo>, CheckError> {
    let updates = check_all_channels()?;
    Ok(match channel {
        Channel::Stable => updates.stable,
        Channel::Test => updates.test,
    })
}

/// `tako update apply` / `apply-zip` が当てる版（チャンネルの省略は stable）。チャンネルが読めない・
/// 確認に失敗した・新しい版が無いときは断る（#2365: 枠と中身を同じ言語で組む 1 か所）
pub fn update_target(channel: Option<&str>) -> Result<UpdateInfo, UpdateRefusal> {
    let channel = Channel::parse_typed(channel.unwrap_or("stable"))?;
    check_channel(channel)
        .map_err(UpdateRefusal::CheckFailed)?
        .ok_or(UpdateRefusal::NoNewVersion(channel))
}

/// パース済みバージョン（`X.Y.Z` または `X.Y.Z-test.N`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    /// None = 安定版、Some(n) = テスト版 `-test.N`
    pub test_num: Option<u32>,
    /// None = Windows 固有の反復ではない、Some(n) = `-win.N`（#723）。
    ///
    /// 同じ Cargo バージョンのまま Windows 向けプレビューを反復するための連番。
    /// これを解析できないと `-win.N` タグのリリースが更新候補から丸ごと落ちるうえ、
    /// インストーラーの記録（`DisplayVersion`）も「読めない値」として捨てられる
    pub win_num: Option<u32>,
}

impl ParsedVersion {
    pub fn parse(s: &str) -> Option<Self> {
        let (base, test_num, win_num) = if let Some((base, suffix)) = s.split_once("-test.") {
            (base, Some(suffix.parse::<u32>().ok()?), None)
        } else if let Some((base, suffix)) = s.split_once("-win.") {
            (base, None, Some(suffix.parse::<u32>().ok()?))
        } else if s.contains('-') {
            // `-test.N` / `-win.N` 以外のプレリリースサフィックス（例: `-rc.1`）は解析しない
            return None;
        } else {
            (s, None, None)
        };
        let parts: Vec<&str> = base.split('.').collect();
        if parts.len() != 3 {
            return None;
        }
        Some(Self {
            major: parts[0].parse().ok()?,
            minor: parts[1].parse().ok()?,
            patch: parts[2].parse().ok()?,
            test_num,
            win_num,
        })
    }

    #[cfg(test)]
    pub fn channel(&self) -> Channel {
        if self.test_num.is_some() {
            Channel::Test
        } else {
            Channel::Stable
        }
    }

    /// 安定版ベースバージョン同士の比較用タプル
    fn base_tuple(&self) -> (u32, u32, u32) {
        (self.major, self.minor, self.patch)
    }

    /// サフィックスの種別と番号を正規化した比較用タプル。
    /// ランク: 安定版(2) > `-test.N`(1) > `-win.N`(0)。同ランク内は番号順。
    ///
    /// `-win.N` を最下位に置くのは semver の「プレリリースは正式版より古い」に沿わせるため。
    /// Windows 上での新旧判定はこの順序では足りないので `is_newer_release` が補正する
    fn suffix_rank(&self) -> (u8, u32) {
        match (self.test_num, self.win_num) {
            (None, None) => (2, 0),
            (Some(n), _) => (1, n),
            (_, Some(n)) => (0, n),
        }
    }
}

impl PartialOrd for ParsedVersion {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ParsedVersion {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // 同じベースなら stable > test > win。`-win.N` を持たない版同士の結果は
        // suffix_rank 導入前（stable > test、test 同士は番号順）と完全に一致する
        self.base_tuple()
            .cmp(&other.base_tuple())
            .then_with(|| self.suffix_rank().cmp(&other.suffix_rank()))
    }
}

/// プラットフォームを考慮した「available は current より新しいか」判定（#723）。
///
/// semver の `Ord`（stable > prerelease）とは異なり、**Windows では `-win.N` を
/// 同ベースの stable 以上として扱う**。理由: Windows バイナリの版数が
/// `TAKO_WIN_NUM` 未指定でビルドされていると素の `X.Y.Z`（`win_num: None`）になり、
/// semver 順では `-win.N` が「古い」と判定されて配布済みプレビューへ更新できない。
///
/// 逆に macOS は semver 準拠のままにする。`-win.N` は Windows 向けの配布物しか
/// 持たないので macOS の更新候補には出てはいけない（アセット選択でも落ちるが、
/// 版数比較の段でも落として二重に守る）
fn is_newer_release(
    available: &ParsedVersion,
    current: &ParsedVersion,
    platform: Platform,
) -> bool {
    match available.base_tuple().cmp(&current.base_tuple()) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => match platform {
            Platform::Windows => match (available.win_num, current.win_num) {
                // win.N 同士は番号順
                (Some(a), Some(c)) => a > c,
                // 現在が素の X.Y.Z（TAKO_WIN_NUM 未指定ビルド）なら win.N は「新しい」
                (Some(_), None) => true,
                _ => available.suffix_rank() > current.suffix_rank(),
            },
            Platform::MacOs => available.suffix_rank() > current.suffix_rank(),
        },
    }
}

/// semver 比較（a > b なら true）。`-test.N` サフィックス対応
#[cfg(test)]
fn is_newer(a: &str, b: &str) -> bool {
    match (ParsedVersion::parse(a), ParsedVersion::parse(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// `gh auth token` の答え（#3018）。トークンはメモリ内のみで保持しログ・設定に書かない
#[derive(Default)]
struct GhToken {
    token: Option<String>,
    /// 上限で打ち切った（トークンなし = 認証なしで GitHub API を引く）
    timeout: Option<UpdateProbeTimeout>,
}

/// gh CLI の認証トークンを取得（#416）。#3018: 実行ファイルは PATH で引いた絶対パス（[`update_cli`]）、
/// 待ちは門番 `agent_probe::output_within` の上限つき（打ち切ったらプロセスグループごと止める）。
/// A/B（`TAKO_3018_LEGACY=1`）は修正前の形
fn gh_auth_token() -> GhToken {
    if tako_control::dispatch::issue3018_legacy() {
        return GhToken {
            token: gh_auth_token_legacy(),
            timeout: None,
        };
    }
    let Some(program) = update_cli("gh") else {
        return GhToken::default();
    };
    match tako_control::agent_probe::output_within(
        &program,
        &["auth", "token"],
        update_probe_timeout(),
    ) {
        tako_core::probe::Outcome::Done { status, stdout, .. } if status.success() => GhToken {
            token: token_of(stdout),
            timeout: None,
        },
        tako_core::probe::Outcome::Done { .. } | tako_core::probe::Outcome::Failed { .. } => {
            GhToken::default()
        }
        tako_core::probe::Outcome::TimedOut { label, waited, .. } => GhToken {
            token: None,
            timeout: Some(UpdateProbeTimeout::Gh {
                command: label,
                waited_secs: waited.as_secs(),
            }),
        },
    }
}

/// `gh auth token` の標準出力からトークンを取り出す（空・UTF-8 でなければ None）
fn token_of(stdout: Vec<u8>) -> Option<String> {
    let token = String::from_utf8(stdout).ok()?.trim().to_string();
    (!token.is_empty()).then_some(token)
}

/// 修正前の `gh auth token`（#3018 の A/B の腕だけが呼ぶ）: 素の名前・上限なし
fn gh_auth_token_legacy() -> Option<String> {
    // #586: 更新確認は GUI プロセスから走るのでコンソールウィンドウを出させない
    let output =
        tako_core::platform::process::no_console_window(&mut std::process::Command::new("gh"))
            .args(["auth", "token"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
    if !output.status.success() {
        return None;
    }
    token_of(output.stdout)
}

/// レート制限中にキャッシュを見せるときの補助表示（`rate_limit_note`。#416 / 日英は #2365）
fn rate_limit_note_in(retry_after: Option<u64>, lang: Lang) -> String {
    match (retry_after, lang) {
        (Some(ts), Lang::Ja) => format!(
            "GitHub API 制限中（キャッシュ表示・リセット: {}）",
            reset_eta_in(ts, lang)
        ),
        (Some(ts), Lang::En) => format!(
            "GitHub API rate limited (showing the cache; resets {})",
            reset_eta_in(ts, lang)
        ),
        (None, Lang::Ja) => "GitHub API 制限中（キャッシュ表示）".into(),
        (None, Lang::En) => "GitHub API rate limited (showing the cache)".into(),
    }
}

/// 2 チャンネル同時チェック（GitHub API 1 リクエスト。#416）。
/// gh CLI トークンがあれば認証付き（5000req/h）、なければ未認証（60req/h）。
/// レート制限時はキャッシュがあれば rate_limit_note 付きで返す
pub fn check_all_channels() -> Result<ChannelUpdates, CheckError> {
    check_all_channels_probed().0
}

/// [`check_all_channels`] と、`gh auth token` を上限で打ち切ったときの理由（#3018。CLI / MCP の応答に載せる）
pub fn check_all_channels_probed() -> (
    Result<ChannelUpdates, CheckError>,
    Option<UpdateProbeTimeout>,
) {
    let gh = gh_auth_token();
    (fetch_channels(gh.token.as_deref()), gh.timeout)
}

/// GitHub API の 1 回の GET（#3018: 上限 [`update_http_timeout`] つき。A/B は修正前と同じく上限なし）
fn fetch_channels(token: Option<&str>) -> Result<ChannelUpdates, CheckError> {
    let legacy = tako_control::dispatch::issue3018_legacy();
    let budget = update_http_timeout();
    let mut config = ureq::Agent::config_builder().http_status_as_error(false);
    if !legacy {
        config = config.timeout_global(Some(budget));
    }
    let agent = config.build().new_agent();

    let url = releases_api_url();
    let mut req = agent
        .get(&url)
        .header("User-Agent", &format!("tako/{CURRENT_VERSION}"))
        .header("Accept", "application/vnd.github+json");
    if let Some(t) = token {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }

    let resp = req.call().map_err(|e| match e {
        ureq::Error::Timeout(_) => CheckError::Network(NetworkCause::TimedOut {
            waited_secs: budget.as_secs(),
        }),
        other => CheckError::Network(NetworkCause::Transport(other.to_string())),
    })?;

    let status = resp.status().as_u16();
    if status == 403 || status == 429 {
        let retry_after = resp
            .headers()
            .get("x-ratelimit-reset")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        // キャッシュがあれば補助表示付きで返す
        if let Some(cached) = CACHED_UPDATES.lock().ok().and_then(|g| g.clone()) {
            let note = rate_limit_note_in(retry_after, tako_core::i18n::lang());
            return Ok(ChannelUpdates {
                rate_limit_note: Some(note),
                ..cached
            });
        }
        return Err(CheckError::RateLimit { retry_after });
    }
    if status == 404 {
        return Err(CheckError::Network(NetworkCause::ReleasesNotFound));
    }
    if status != 200 {
        return Err(CheckError::Network(NetworkCause::UnexpectedStatus(status)));
    }

    let body: String = resp.into_body().read_to_string().map_err(|e| match e {
        // 本文の読み取りの途中で上限に達した（#3018）
        ureq::Error::Timeout(_) => CheckError::Network(NetworkCause::TimedOut {
            waited_secs: budget.as_secs(),
        }),
        other => CheckError::Parse(ParseCause::ReadBody(other.to_string())),
    })?;
    let releases: Vec<serde_json::Value> = serde_json::from_str(&body)
        .map_err(|e| CheckError::Parse(ParseCause::Json(e.to_string())))?;

    let result = parse_releases(&releases);

    if let Ok(mut guard) = CACHED_UPDATES.lock() {
        *guard = Some(result.clone());
    }

    Ok(result)
}

/// [`select_asset`] が選んだ配布物
struct SelectedAsset {
    name: String,
    url: String,
    /// asset の `size`（#2434）
    size: Option<u64>,
    /// asset の `digest`（#2434）
    digest: Option<String>,
}

/// 1 リリースの `assets` から自分の環境向けの配布物を選ぶ（#595）。
///
/// **該当が無ければ `None`** = このリリースは自分にとって「更新候補ではない」。
fn select_asset(
    release: &serde_json::Value,
    platform: Platform,
    arch: Arch,
) -> Option<SelectedAsset> {
    let assets = release["assets"].as_array()?;
    let names: Vec<&str> = assets.iter().filter_map(|a| a["name"].as_str()).collect();
    let chosen = release_assets::select(names.iter().copied(), platform, arch)?;
    let asset = assets.iter().find(|a| a["name"].as_str() == Some(chosen));

    // 通常は GitHub が browser_download_url を返す。欠けていても命名規則から
    // 復元できる（URL の組み立て規則はここ 1 箇所）
    let url = asset
        .and_then(|a| a["browser_download_url"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let tag = release["tag_name"].as_str().unwrap_or_default();
            format!("https://github.com/{OWNER_REPO}/releases/download/{tag}/{chosen}")
        });

    Some(SelectedAsset {
        name: chosen.to_string(),
        url,
        size: asset.and_then(|a| a["size"].as_u64()),
        digest: asset.and_then(|a| a["digest"].as_str()).map(str::to_string),
    })
}

/// /releases JSON 配列から ChannelUpdates をパースする（実行環境で判定）
fn parse_releases(releases: &[serde_json::Value]) -> ChannelUpdates {
    parse_releases_for(releases, TargetEnv::current(), effective_current_version())
}

/// 実行環境と現在バージョンを明示して判定する純関数（#595 のテスト用の入口）。
///
/// **リリースは新しい順に並んでいる前提**で、チャンネルごとに
/// 「現在より新しく、かつ自分の環境向けアセットを持つ」最初のリリースを採る。
/// アセットが後から追加された（`gh release upload`）場合、その時点で初めて更新として見える。
fn parse_releases_for(
    releases: &[serde_json::Value],
    env: TargetEnv,
    current_version: &str,
) -> ChannelUpdates {
    let current = ParsedVersion::parse(current_version);
    let mut result = ChannelUpdates::default();

    // 配布物が存在しないアーキテクチャでは更新候補を出さない
    // （出しても掴めるアセットが無く「更新できない更新通知」になる）
    let Some(arch) = env.arch else {
        return result;
    };

    for release in releases {
        if result.stable.is_some() && result.test.is_some() {
            break;
        }

        let tag = release["tag_name"].as_str().unwrap_or_default();
        let version_str = tag.strip_prefix('v').unwrap_or(tag);
        let Some(ver) = ParsedVersion::parse(version_str) else {
            continue;
        };
        let is_prerelease = release["prerelease"].as_bool().unwrap_or(false);
        let channel = if is_prerelease {
            Channel::Test
        } else {
            Channel::Stable
        };

        // 既に埋まっているチャンネルは以降のリリースを見る必要がない
        let slot_filled = match channel {
            Channel::Stable => result.stable.is_some(),
            Channel::Test => result.test.is_some(),
        };
        if slot_filled {
            continue;
        }

        if let Some(ref cur) = current {
            if !is_newer_release(&ver, cur, env.platform) {
                continue;
            }
        }

        // 自分の環境向けアセットが無いリリースは読み飛ばして次を探す（#595 要件 1）
        let Some(asset) = select_asset(release, env.platform, arch) else {
            continue;
        };

        let html_url = release["html_url"].as_str().unwrap_or_default().to_string();
        let notes = release["body"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let slot = match channel {
            Channel::Stable => &mut result.stable,
            Channel::Test => &mut result.test,
        };
        *slot = Some(UpdateInfo {
            version: version_str.to_string(),
            channel,
            html_url,
            download_url: Some(asset.url),
            asset_name: Some(asset.name),
            notes,
            asset_size: asset.size,
            asset_digest: asset.digest,
        });
    }

    result
}

/// 更新通知カード（#616）が案内している内容の一意キー。
///
/// **バージョン単位で「一度閉じたらもう出さない」を成立させるための鍵**。
/// 両チャンネルを含むので、片方だけ新しくなってもキーが変わり、カードが出直す。
/// 更新が 1 件も無ければ `None`（= 出すものが無い）
pub fn card_key(updates: &ChannelUpdates) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(ref s) = updates.stable {
        parts.push(format!("stable:{}", s.version));
    }
    if let Some(ref t) = updates.test {
        parts.push(format!("test:{}", t.version));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// カードを出すか（#616）。`dismissed` は前回 × で閉じたときのキー。
/// 案内内容が変わればキーが変わるので、また出る
pub fn card_should_show(updates: &ChannelUpdates, dismissed: Option<&str>) -> bool {
    match card_key(updates) {
        Some(key) => dismissed != Some(key.as_str()),
        None => false,
    }
}

/// 更新の適用の結果（#2434）。`message` は CLI / MCP の応答と画面にそのまま出る
#[derive(Debug)]
pub struct Applied {
    pub message: String,
    /// 適用の後に何で起動し直すか
    pub restart: Restart,
}

/// 適用の後の起動し直し方（#2434）
#[derive(Debug)]
pub enum Restart {
    /// macOS: 差し替えた `.app` を新しいプロセスとして開く（ファイルはもう新しい版）
    OpenBundle,
    /// Windows: 検査済みのインストーラーを無言で起こし、自分は抜ける。
    /// **この時点ではまだ何も上書きしていない**（上書きと起動し直しはインストーラーが行う）
    RunInstaller(installer_update::PreparedInstaller),
}

impl Restart {
    /// 起動し直しに失敗したときの文言（macOS は更新済み・Windows は未適用で、意味が違う）
    pub fn failed_text(&self, err: &str) -> String {
        match self {
            Restart::OpenBundle => crate::ui_text::update::restart_failed(err),
            Restart::RunInstaller(_) => crate::ui_text::update::installer_launch_failed(err),
        }
    }
}

/// 更新の口（CLI / MCP `tako update apply` / `apply-zip` / `repair` と GUI の更新画面）の断り（#2365）。
///
/// dispatch は GUI の口の `Err(String)` をそのまま載せるので、文の言語はここで決まる。日英の対は
/// [`UpdateRefusal::text_in`] の (バリアント, 言語) の網羅 match の 1 か所で、日本語は #2365 より前の
/// 固定文とバイト一致（`tests::更新の口の断りは全バリアントが日英を持ち日本語は2365より前と一致`）。
/// 枠と中身（[`CheckError`]・[`installer_update::InstallerError`]）は同じ言語で引く。
/// 「見つからない」系は英語にも ` not found` を含め、「見つかりません」系は含めない
/// （`DispatchError::says_not_found` の当たり方を日英でそろえる）
#[derive(Debug, Clone)]
pub enum UpdateRefusal {
    /// `不明なチャンネル: "<s>"（stable / test のいずれか）`
    UnknownChannel(String),
    /// `更新チェックに失敗: <CheckError>`
    CheckFailed(CheckError),
    /// `<安定版|テスト版>の新しいバージョンが見つからない（既に最新版です）`
    NoNewVersion(Channel),
    /// `<InstallerError::NotInstalled>（リリースページ: <url>）`（Windows のポータブル版）
    PortableNotUpdatable { release_page: String },
    /// `Windows には zip で差し替える経路が無い（…）。…（リリースページ: <url>）`
    NoZipRouteOnWindows { release_page: String },
    /// `配布系統 <label> では更新できない`
    MethodCannotUpdate(InstallMethod),
    /// `<InstallerError>。今の版のまま使えます（手動で入れるならリリースページ: <url>）`
    InstallerRefused {
        error: installer_update::InstallerError,
        release_page: String,
    },
    /// `このリリースに Windows のインストーラーが見つからない（リリースページ: <url>）`
    NoWindowsInstaller { release_page: String },
    /// `brew の実行に失敗: <e>`
    BrewNotRun(String),
    /// `brew upgrade が失敗: <stderr>`（zip へ切り替えられるなら `[zip-fallback-available]` の行を添える）
    BrewUpgradeFailed { stderr: String, zip_fallback: bool },
    /// `ダウンロード用 ZIP アセットが見つかりません`
    NoZipAsset,
    /// `一時ディレクトリの作成に失敗: <e>`
    TempDirFailed(String),
    /// `ダウンロードに失敗: <e>`
    DownloadFailed(String),
    /// `ZIP ファイルの作成に失敗: <e>`
    ZipCreateFailed(String),
    /// `ダウンロードの書き込みに失敗: <e>`
    DownloadWriteFailed(String),
    /// `ditto による展開に失敗: <e>`
    DittoNotRun(String),
    /// `ZIP の展開に失敗: <stderr>`
    UnzipFailed(String),
    /// `展開した ZIP に tako.app が見つかりません`
    NoAppInZip,
    /// `bundle_install::replace_bundle_in_place` の断り（tako-core の `BundleError`。枠を持たずに
    /// 中身を同じ言語で引く）
    BundleReplace(tako_core::platform::bundle_install::BundleError),
    /// `現在の配布系統は <label> のため修復は不要です`
    RepairNotNeeded(InstallMethod),
    /// `brew install --force が失敗: <stderr>`
    BrewInstallFailed(String),
    /// `.app バンドルのパスが特定できない（CLI 単体実行？）`
    NoAppBundle,
    /// `再起動に失敗: <e>`（中身は `os_integration::open_new_instance_typed` の断り）
    RestartFailed(tako_control::platform::os_integration::OsIntegrationError),
    /// `<InstallerError>`（起動し直す対象の exe が引けない）
    Installer(installer_update::InstallerError),
    /// `<InstallerError>。今の版のまま使えます`（インストーラーを起こせない）
    InstallerNotLaunched(installer_update::InstallerError),
    /// `別の更新（apply / apply-zip / repair）が進行中です。…`（#3023: 適用・修復は 1 本ずつ = [`ApplySlot`]）
    ApplyInProgress,
    /// `ダウンロードを打ち切りました: 配布元へ <n> 秒以内に接続できなかった。…`（#3023: 接続の上限）
    DownloadConnectTimedOut { waited_secs: u64 },
    /// `ダウンロードを打ち切りました: <n> 秒のあいだ 1 バイトも届かなかった…`（#3023: 無通信の上限）
    DownloadStalled { waited_secs: u64 },
    /// `配布系統を確かめられなかったので修復していません（…）。…`（#3023: 判別の brew の打ち切り。
    /// 修正前は「修復は不要」と断っていた）
    RepairUnconfirmed(UpdateProbeTimeout),
    /// `インストーラーへの引き渡しの中身を読めない（内部の食い違い）。…`（#3023。適用の仕事と着地は同じ GUI が
    /// 組むので起きない想定 = 起きても何も上書きしていない）
    HandOverLost,
    /// `検証用の起動（…）なので、…しません。…`（#3036: 検証プロセスが機械全体の配布物に触る前の門 =
    /// [`machine_gate`]。理由と次の一手は [`MachineGateBlock`] ごと）
    VerificationGate(MachineGateBlock),
}

/// `brew upgrade` が失敗して zip へ切り替えられるときに添える行の印（#50。GUI と AI が読む目印 =
/// 日英で同じ）
pub const ZIP_FALLBACK_MARK: &str = "[zip-fallback-available]";

impl UpdateRefusal {
    /// 表示言語を明示しての文言（#2365）
    pub fn text_in(&self, lang: Lang) -> String {
        use Lang::{En, Ja};
        match (self, lang) {
            (Self::UnknownChannel(s), Ja) => {
                format!("不明なチャンネル: {s:?}（stable / test のいずれか）")
            }
            (Self::UnknownChannel(s), En) => {
                format!("unknown channel: {s:?} (one of stable / test)")
            }
            (Self::CheckFailed(e), Ja) => format!("更新チェックに失敗: {}", e.text_in(lang)),
            (Self::CheckFailed(e), En) => {
                format!("the update check failed: {}", e.text_in(lang))
            }
            (Self::NoNewVersion(Channel::Stable), Ja) => {
                "安定版の新しいバージョンが見つからない（既に最新版です）".into()
            }
            (Self::NoNewVersion(Channel::Test), Ja) => {
                "テスト版の新しいバージョンが見つからない（既に最新版です）".into()
            }
            (Self::NoNewVersion(Channel::Stable), En) => {
                "newer stable version not found (already up to date)".into()
            }
            (Self::NoNewVersion(Channel::Test), En) => {
                "newer test version not found (already up to date)".into()
            }
            (Self::PortableNotUpdatable { release_page }, Ja) => format!(
                "{}（リリースページ: {release_page}）",
                installer_update::InstallerError::NotInstalled.text_in(lang)
            ),
            (Self::PortableNotUpdatable { release_page }, En) => format!(
                "{} (release page: {release_page})",
                installer_update::InstallerError::NotInstalled.text_in(lang)
            ),
            (Self::NoZipRouteOnWindows { release_page }, Ja) => format!(
                "Windows には zip で差し替える経路が無い（zip は macOS の .app 用）。\
                 `tako update apply` でインストーラーから更新してください（リリースページ: {release_page}）"
            ),
            (Self::NoZipRouteOnWindows { release_page }, En) => format!(
                "Windows has no way to replace tako with a zip (the zip is for the macOS .app). \
                 Update from the installer with `tako update apply` (release page: {release_page})"
            ),
            (Self::MethodCannotUpdate(method), Ja) => {
                format!("配布系統 {} では更新できない", method.label())
            }
            (Self::MethodCannotUpdate(method), En) => {
                format!("cannot update with the install method {}", method.label())
            }
            (
                Self::InstallerRefused {
                    error,
                    release_page,
                },
                Ja,
            ) => format!(
                "{}。今の版のまま使えます（手動で入れるならリリースページ: {release_page}）",
                error.text_in(lang)
            ),
            (
                Self::InstallerRefused {
                    error,
                    release_page,
                },
                En,
            ) => format!(
                "{}. The current version keeps working (to install by hand, see the release page: {release_page})",
                error.text_in(lang)
            ),
            (Self::NoWindowsInstaller { release_page }, Ja) => format!(
                "このリリースに Windows のインストーラーが見つからない（リリースページ: {release_page}）"
            ),
            (Self::NoWindowsInstaller { release_page }, En) => format!(
                "Windows installer not found in this release (release page: {release_page})"
            ),
            (Self::BrewNotRun(e), Ja) => format!("brew の実行に失敗: {e}"),
            (Self::BrewNotRun(e), En) => format!("cannot run brew: {e}"),
            (
                Self::BrewUpgradeFailed {
                    stderr,
                    zip_fallback: false,
                },
                Ja,
            ) => format!("brew upgrade が失敗: {stderr}"),
            (
                Self::BrewUpgradeFailed {
                    stderr,
                    zip_fallback: true,
                },
                Ja,
            ) => format!(
                "brew upgrade が失敗: {stderr}\n{ZIP_FALLBACK_MARK} brew 更新に失敗しました。\
                 `tako update apply-zip` で zip 経由の更新が可能です"
            ),
            (
                Self::BrewUpgradeFailed {
                    stderr,
                    zip_fallback: false,
                },
                En,
            ) => format!("brew upgrade failed: {stderr}"),
            (
                Self::BrewUpgradeFailed {
                    stderr,
                    zip_fallback: true,
                },
                En,
            ) => format!(
                "brew upgrade failed: {stderr}\n{ZIP_FALLBACK_MARK} the brew update failed. \
                 `tako update apply-zip` can update through the zip instead"
            ),
            (Self::NoZipAsset, Ja) => "ダウンロード用 ZIP アセットが見つかりません".into(),
            (Self::NoZipAsset, En) => "the release has no ZIP asset to download".into(),
            (Self::TempDirFailed(e), Ja) => format!("一時ディレクトリの作成に失敗: {e}"),
            (Self::TempDirFailed(e), En) => format!("cannot create the temporary directory: {e}"),
            (Self::DownloadFailed(e), Ja) => format!("ダウンロードに失敗: {e}"),
            (Self::DownloadFailed(e), En) => format!("the download failed: {e}"),
            (Self::ZipCreateFailed(e), Ja) => format!("ZIP ファイルの作成に失敗: {e}"),
            (Self::ZipCreateFailed(e), En) => format!("cannot create the ZIP file: {e}"),
            (Self::DownloadWriteFailed(e), Ja) => format!("ダウンロードの書き込みに失敗: {e}"),
            (Self::DownloadWriteFailed(e), En) => format!("cannot write the download: {e}"),
            (Self::DittoNotRun(e), Ja) => format!("ditto による展開に失敗: {e}"),
            (Self::DittoNotRun(e), En) => format!("cannot extract with ditto: {e}"),
            (Self::UnzipFailed(stderr), Ja) => format!("ZIP の展開に失敗: {stderr}"),
            (Self::UnzipFailed(stderr), En) => format!("cannot extract the ZIP: {stderr}"),
            (Self::NoAppInZip, Ja) => "展開した ZIP に tako.app が見つかりません".into(),
            (Self::NoAppInZip, En) => "the extracted ZIP has no tako.app".into(),
            (Self::BundleReplace(e), Ja | En) => e.text_in(lang),
            (Self::RepairNotNeeded(method), Ja) => {
                format!("現在の配布系統は {} のため修復は不要です", method.label())
            }
            (Self::RepairNotNeeded(method), En) => format!(
                "no repair is needed because the install method is {}",
                method.label()
            ),
            (Self::BrewInstallFailed(stderr), Ja) => {
                format!("brew install --force が失敗: {stderr}")
            }
            (Self::BrewInstallFailed(stderr), En) => {
                format!("brew install --force failed: {stderr}")
            }
            (Self::NoAppBundle, Ja) => {
                ".app バンドルのパスが特定できない（CLI 単体実行？）".into()
            }
            (Self::NoAppBundle, En) => {
                "cannot find the path of the .app bundle (running the CLI alone?)".into()
            }
            (Self::RestartFailed(e), Ja) => format!("再起動に失敗: {}", e.text_in(lang)),
            (Self::RestartFailed(e), En) => format!("the restart failed: {}", e.text_in(lang)),
            (Self::Installer(error), Ja | En) => error.text_in(lang),
            (Self::InstallerNotLaunched(error), Ja) => {
                format!("{}。今の版のまま使えます", error.text_in(lang))
            }
            (Self::InstallerNotLaunched(error), En) => {
                format!("{}. The current version keeps working", error.text_in(lang))
            }
            (Self::ApplyInProgress, Ja) => {
                "別の更新（apply / apply-zip / repair）が進行中です。終わってからもう一度実行してください".into()
            }
            (Self::ApplyInProgress, En) => {
                "another update (apply / apply-zip / repair) is in progress; run it again after it finishes"
                    .into()
            }
            (Self::DownloadConnectTimedOut { waited_secs }, Ja) => format!(
                "ダウンロードを打ち切りました: 配布元へ {waited_secs} 秒以内に接続できなかった。\
                 回線を確かめてから、もう一度実行してください"
            ),
            (Self::DownloadConnectTimedOut { waited_secs }, En) => format!(
                "the download was stopped: could not connect to the release server within {waited_secs} s. \
                 Check the network, then run it again"
            ),
            (Self::DownloadStalled { waited_secs }, Ja) => format!(
                "ダウンロードを打ち切りました: {waited_secs} 秒のあいだ 1 バイトも届かなかった\
                 （途中のファイルは消しました）。回線を確かめてから、もう一度実行してください"
            ),
            (Self::DownloadStalled { waited_secs }, En) => format!(
                "the download was stopped: no data arrived for {waited_secs} s (the partial file was removed). \
                 Check the network, then run it again"
            ),
            (Self::RepairUnconfirmed(timeout), Ja) => {
                let (command, waited_secs) = timeout.command_and_secs();
                format!(
                    "配布系統を確かめられなかったので修復していません（`{command}` が {waited_secs} 秒以内に\
                     応答しなかった）。`brew doctor` で brew を確かめてから `tako update repair` をもう一度実行してください"
                )
            }
            (Self::RepairUnconfirmed(timeout), En) => {
                let (command, waited_secs) = timeout.command_and_secs();
                format!(
                    "did not repair because the install method could not be confirmed (`{command}` did not answer \
                     within {waited_secs} s). Check brew with `brew doctor`, then run `tako update repair` again"
                )
            }
            (Self::HandOverLost, Ja) => {
                "インストーラーへの引き渡しの中身を読めない（内部の食い違い）。何も上書きしていないので今の版のまま使えます"
                    .into()
            }
            (Self::HandOverLost, En) => {
                "cannot read what was handed over to the installer (an internal mismatch). Nothing was \
                 overwritten, so the current version keeps working"
                    .into()
            }
            (Self::VerificationGate(MachineGateBlock::BundleOutsideTemp { dest }), Ja) => format!(
                "検証用の起動（TAKO_ISOLATED / セルフテスト / テスト）なので、一時ディレクトリの外の差し替え先\
                 （{dest}）は差し替えません（何も取得・上書きしていません）。差し替えを確かめるなら、\
                 {APP_INSTALL_PATH_OVERRIDE_ENV} で一時ディレクトリの中の偽の tako.app を指して起こした tako で、\
                 もう一度実行してください"
            ),
            (Self::VerificationGate(MachineGateBlock::BundleOutsideTemp { dest }), En) => format!(
                "this is a verification launch (TAKO_ISOLATED / self-test / test), so the replacement target \
                 outside a temporary directory ({dest}) is not replaced (nothing was downloaded or overwritten). \
                 To check the replacement, start tako with {APP_INSTALL_PATH_OVERRIDE_ENV} pointing at a fake \
                 tako.app inside a temporary directory, then run it again"
            ),
            (Self::VerificationGate(MachineGateBlock::BrewOutsideTemp { op, brew }), Ja) => {
                let which = match brew {
                    Some(path) => format!("起こす brew の {path} が一時ディレクトリの外"),
                    None => "PATH に brew が無い".to_string(),
                };
                format!(
                    "検証用の起動（TAKO_ISOLATED / セルフテスト / テスト）なので、本物の Homebrew へ \
                     `{}` を打ちません（{which}）。確かめるなら、一時ディレクトリの中の偽の brew を PATH の先頭に\
                     置いて起こした tako で、もう一度実行してください",
                    op.command_line()
                )
            }
            (Self::VerificationGate(MachineGateBlock::BrewOutsideTemp { op, brew }), En) => {
                let which = match brew {
                    Some(path) => format!("the brew to run, {path}, is outside a temporary directory"),
                    None => "there is no brew on PATH".to_string(),
                };
                format!(
                    "this is a verification launch (TAKO_ISOLATED / self-test / test), so `{}` is not run \
                     against the real Homebrew ({which}). To check it, start tako with a fake brew inside a \
                     temporary directory at the front of PATH, then run it again",
                    op.command_line()
                )
            }
            (Self::VerificationGate(MachineGateBlock::Installer), Ja) => {
                "検証用の起動（TAKO_ISOLATED / セルフテスト / テスト）なので、Windows のインストーラーは\
                 取得も起動もしません（入っている tako を入れ替えるため。今の版のまま使えます）。インストーラーでの\
                 更新は、検証用でない起動の tako で確かめてください"
                    .into()
            }
            (Self::VerificationGate(MachineGateBlock::Installer), En) => {
                "this is a verification launch (TAKO_ISOLATED / self-test / test), so the Windows installer \
                 is neither downloaded nor started (it would replace the installed tako; the current version \
                 keeps working). Check updating with the installer from a tako that is not a verification launch"
                    .into()
            }
        }
    }
}

impl std::fmt::Display for UpdateRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 表示言語は組んだその場の 1 回（枠と中身を同じ言語で引く）
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

/// ControlHost の口は `Result<_, String>` なので、GUI は `?` でそのまま返せる（文はその場の表示言語）
impl From<UpdateRefusal> for String {
    fn from(r: UpdateRefusal) -> Self {
        r.to_string()
    }
}

/// 更新の適用・修復が済んだときの文（応答の `message` と更新画面。#2365）。日英の対は
/// [`UpdateNote::text_in`] の網羅 match の 1 か所で、日本語は #2365 より前の固定文とバイト一致
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateNote {
    /// `Homebrew で更新完了`
    HomebrewDone,
    /// `既に最新版です`（brew が「入っている」と答えた）
    AlreadyLatest,
    /// `ZIP で更新完了（差し替え: <手段>）`。`pin_may_drop` なら Dock のピンの注意を添える（#1042）
    ZipDone {
        strategy: &'static str,
        pin_may_drop: bool,
    },
    /// `インストーラーで更新（v<版> の sha256 が配布元と一致。…）`（#2434）
    InstallerReady { version: String },
    /// `brew の cask 台帳を再締結しました。以後 brew upgrade で更新できます`
    Repaired,
}

impl UpdateNote {
    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match）
    pub fn text_in(&self, lang: Lang) -> String {
        use Lang::{En, Ja};
        match (self, lang) {
            (Self::HomebrewDone, Ja) => "Homebrew で更新完了".into(),
            (Self::HomebrewDone, En) => "updated with Homebrew".into(),
            (Self::AlreadyLatest, Ja) => "既に最新版です".into(),
            (Self::AlreadyLatest, En) => "already up to date".into(),
            (
                Self::ZipDone {
                    strategy,
                    pin_may_drop: false,
                },
                Ja,
            ) => format!("ZIP で更新完了（差し替え: {strategy}）"),
            (
                Self::ZipDone {
                    strategy,
                    pin_may_drop: true,
                },
                Ja,
            ) => format!(
                "ZIP で更新完了（差し替え: {strategy}。この環境ではアトミックな入れ替えが使えないため、\
                 Dock のピン留めが外れることがあります）"
            ),
            (
                Self::ZipDone {
                    strategy,
                    pin_may_drop: false,
                },
                En,
            ) => format!("updated with the ZIP (replacement: {strategy})"),
            (
                Self::ZipDone {
                    strategy,
                    pin_may_drop: true,
                },
                En,
            ) => format!(
                "updated with the ZIP (replacement: {strategy}; this environment cannot swap atomically, \
                 so the Dock pin may come off)"
            ),
            (Self::InstallerReady { version }, Ja) => format!(
                "インストーラーで更新（v{version} の sha256 が配布元と一致。tako を終了して入れ替え、終わったら起動し直します）"
            ),
            (Self::InstallerReady { version }, En) => format!(
                "updating with the installer (the sha256 of v{version} matches the release; tako quits, \
                 the installer replaces it and starts it again)"
            ),
            (Self::Repaired, Ja) => {
                "brew の cask 台帳を再締結しました。以後 brew upgrade で更新できます".into()
            }
            (Self::Repaired, En) => {
                "re-registered tako in the brew cask list; brew upgrade works from now on".into()
            }
        }
    }
}

impl std::fmt::Display for UpdateNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

/// 配布系統ごとの適用経路（#2434）。**Windows の配布系統が macOS の経路
/// （brew / zip の展開 / `.app` の差し替え）へ入らない**ことをここ 1 か所で決める
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApplyRoute {
    Homebrew,
    /// zip を展開して `.app` を差し替える（macOS 専用）
    MacZip,
    /// インストーラーを検査して無言で起こす（Windows 専用）
    WindowsInstaller,
    /// 適用できない（理由は配布系統の側にある）
    Refuse(InstallMethod),
}

/// `apply`（配布系統に任せる）の経路
fn apply_route(method: InstallMethod) -> ApplyRoute {
    match method {
        InstallMethod::Homebrew => ApplyRoute::Homebrew,
        // broken-brew では brew 経由の更新は不可能 → zip で直接更新
        InstallMethod::Zip | InstallMethod::BrokenBrew => ApplyRoute::MacZip,
        InstallMethod::WindowsInstaller => ApplyRoute::WindowsInstaller,
        InstallMethod::WindowsPortable => ApplyRoute::Refuse(method),
    }
}

/// `apply-zip`（brew 失敗時の zip への強制）の経路。Windows では zip で `.app` を
/// 差し替える手段が原理的に無いので断る
fn zip_route(method: InstallMethod) -> ApplyRoute {
    match method {
        InstallMethod::Homebrew | InstallMethod::Zip | InstallMethod::BrokenBrew => {
            ApplyRoute::MacZip
        }
        InstallMethod::WindowsInstaller | InstallMethod::WindowsPortable => {
            ApplyRoute::Refuse(method)
        }
    }
}

/// 更新を実行する（ブロッキング。GUI の更新画面が background executor で呼ぶ）。
/// broken-brew 状態では zip フォールバックを使う。文は組んだその場の表示言語（#2365）。
/// #3023: 適用・修復は 1 本ずつ（CLI / MCP の適用と重ねない = [`ApplySlot`]）
pub fn perform_update(info: &UpdateInfo) -> Result<Applied, String> {
    let _slot = ApplySlot::claim()?;
    perform_update_unlocked(info).map_err(String::from)
}

/// zip 強制更新（brew 失敗時のフォールバック用。macOS では配布系統を問わず zip で更新する）
pub fn perform_update_zip(info: &UpdateInfo) -> Result<Applied, String> {
    let _slot = ApplySlot::claim()?;
    perform_update_zip_unlocked(info).map_err(String::from)
}

/// [`perform_update`] の本体（札は呼び手が持つ）
fn perform_update_unlocked(info: &UpdateInfo) -> Result<Applied, UpdateRefusal> {
    run_route(apply_route(detect_install_method_full()), info)
}

/// [`perform_update_zip`] の本体（札は呼び手が持つ）
fn perform_update_zip_unlocked(info: &UpdateInfo) -> Result<Applied, UpdateRefusal> {
    run_route(zip_route(detect_install_method_full()), info)
}

// ---------------------------------------------------------------------------
// CLI / MCP の適用系（#3023）
// ---------------------------------------------------------------------------

/// 適用・修復を 1 本ずつにする札（#3023）。
///
/// 修正前は CLI / MCP の適用が UI スレッドで 1 本ずつ走っていたので重ならなかった（GUI の更新画面とは重なりえた）。
/// background へ出すと 2 本目が同時に走り、同じ一時 dir（`tako-update`）を消し合い、同じ `.app` を差し替え合う。
/// 2 本目は待たせずに [`UpdateRefusal::ApplyInProgress`] で断る（終わった後に同じ更新をもう一度当てない）。
/// 札は落とした（drop）ときに返る。Windows の `apply` は着地（インストーラーの起動）が済むまで持ち越す
#[derive(Debug)]
pub struct ApplySlot(());

/// 札が出ているか（プロセスで 1 つ）
static APPLY_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl ApplySlot {
    /// 札を取る。出ていれば断る
    pub fn claim() -> Result<Self, UpdateRefusal> {
        use std::sync::atomic::Ordering;
        APPLY_BUSY
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ApplySlot(()))
            .map_err(|_| UpdateRefusal::ApplyInProgress)
    }
}

impl Drop for ApplySlot {
    fn drop(&mut self) {
        APPLY_BUSY.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Windows の `apply` の着地へ運ぶもの（#3023。[`tako_control::UpdateHandOver::payload`] の中身）。
/// 着地（GUI の `hand_over_to_installer`）がインストーラーを起こすまで札を持つ
pub struct PendingHandOver {
    pub restart: Restart,
    /// 適用を 1 本ずつにする札（着地が済んだら落とす）
    pub slot: ApplySlot,
}

/// CLI / MCP の `tako update apply` / `apply-zip` / `repair` の本体（#3023）。
///
/// **同期の腕（GUI の `update_apply` ほか = A/B の `TAKO_3023_LEGACY=1`・`TAKO_OFFLOAD=0`）と background の仕事
/// （`ControlHost::update_apply_job` → `OffloadJob::UpdateApply`）の 1 実装**。確認（`gh auth token` + GitHub API）・
/// 判別（brew の子 2 本）・適用の本体（ダウンロードと展開・`brew upgrade` / `brew install --force`）をここで待つ。
/// 応答の欄と値は修正前（GUI の host が組んでいた形）と同じ。Windows の `apply` だけ、インストーラーへの引き渡し
/// （layout の保存・起動・終了の予約）を UI スレッドの着地へ回す（[`tako_control::UpdateApplied::HandOver`]）
pub fn apply_job(
    kind: tako_control::UpdateApplyKind,
    channel: Option<&str>,
) -> tako_control::UpdateApplied {
    use tako_control::UpdateApplied;
    let slot = match ApplySlot::claim() {
        Ok(slot) => slot,
        Err(refusal) => return UpdateApplied::Done(Err(refusal.into())),
    };
    match kind {
        tako_control::UpdateApplyKind::Apply => apply_reply(channel, slot),
        tako_control::UpdateApplyKind::ApplyZip => UpdateApplied::Done(apply_zip_reply(channel)),
        tako_control::UpdateApplyKind::Repair => UpdateApplied::Done(repair_reply()),
    }
}

/// `apply` の応答（修正前の GUI の host の `update_apply` と同じ欄・同じ値）
fn apply_reply(channel: Option<&str>, slot: ApplySlot) -> tako_control::UpdateApplied {
    use tako_control::UpdateApplied;
    // 断り（チャンネル・確認の失敗・新しい版が無い）は枠と中身を同じ表示言語で組む（#2365）
    let info = match update_target(channel) {
        Ok(info) => info,
        Err(refusal) => return UpdateApplied::Done(Err(refusal.into())),
    };
    // 差し替えの手段（#1042）や brew の結果は message に載る。dispatch が捨てると
    // CLI / MCP からは「何が起きたか」が一切見えないので通す
    let applied = match perform_update_unlocked(&info) {
        Ok(applied) => applied,
        Err(refusal) => return UpdateApplied::Done(Err(refusal.into())),
    };
    let reply = serde_json::json!({
        "updated": true,
        "version": info.version,
        "channel": info.channel.label(),
        "install_method": detect_install_method().label(),
        "message": applied.message,
    });
    match applied.restart {
        // macOS（`.app` は差し替え済み）: CLI / MCP からは起動し直さない（修正前と同じ）
        Restart::OpenBundle => UpdateApplied::Done(Ok(reply)),
        // Windows（#2434）: 検査済みのインストーラーへの引き渡しは UI スレッドの着地で
        restart @ Restart::RunInstaller(_) => {
            UpdateApplied::HandOver(tako_control::UpdateHandOver {
                reply,
                payload: Box::new(PendingHandOver { restart, slot }),
            })
        }
    }
}

/// `apply-zip` の応答（修正前の GUI の host の `update_apply_zip` と同じ欄・同じ値）
fn apply_zip_reply(channel: Option<&str>) -> Result<serde_json::Value, String> {
    let info = update_target(channel)?;
    let applied = perform_update_zip_unlocked(&info)?;
    Ok(serde_json::json!({
        "updated": true,
        "version": info.version,
        "channel": info.channel.label(),
        "install_method": "zip (fallback)",
        "message": applied.message,
    }))
}

/// `repair` の応答（修正前の GUI の host の `update_repair` と同じ欄・同じ値）
fn repair_reply() -> Result<serde_json::Value, String> {
    let note = repair_brew_unlocked()?;
    Ok(serde_json::json!({
        "repaired": true,
        "message": note.to_string(),
        "install_method": detect_install_method_full().label(),
    }))
}

fn run_route(route: ApplyRoute, info: &UpdateInfo) -> Result<Applied, UpdateRefusal> {
    let open_bundle = |note: UpdateNote| Applied {
        message: note.to_string(),
        restart: Restart::OpenBundle,
    };
    match route {
        ApplyRoute::Homebrew => update_via_homebrew(info).map(open_bundle),
        ApplyRoute::MacZip => update_via_zip(info).map(open_bundle),
        ApplyRoute::WindowsInstaller => update_via_installer(info),
        ApplyRoute::Refuse(method) => Err(refusal(method, info)),
    }
}

/// 適用できない配布系統の断り
fn refusal(method: InstallMethod, info: &UpdateInfo) -> UpdateRefusal {
    let release_page = info.html_url.clone();
    match method {
        InstallMethod::WindowsPortable => UpdateRefusal::PortableNotUpdatable { release_page },
        InstallMethod::WindowsInstaller => UpdateRefusal::NoZipRouteOnWindows { release_page },
        other => UpdateRefusal::MethodCannotUpdate(other),
    }
}

/// Windows の腕（#2434）: インストーラーを取得元・サイズ・sha256・PE ヘッダで検査する。
/// **ここではまだ起動しない**（起動は layout を保存してから `restart_app` が行う）。
/// 失敗したら何も上書きしていない今の版のまま、理由とリリースページを返す
fn update_via_installer(info: &UpdateInfo) -> Result<Applied, UpdateRefusal> {
    let fail = |error: installer_update::InstallerError| UpdateRefusal::InstallerRefused {
        error,
        release_page: info.html_url.clone(),
    };
    let (Some(url), Some(asset_name)) = (info.download_url.as_deref(), info.asset_name.as_deref())
    else {
        return Err(UpdateRefusal::NoWindowsInstaller {
            release_page: info.html_url.clone(),
        });
    };
    installer_update::check_origin(url, OWNER_REPO, asset_name).map_err(fail)?;
    let expected = installer_update::Expected {
        asset_name,
        url,
        size: info.asset_size,
        digest: info.asset_digest.as_deref(),
    };
    // 検査できないものは置き場を作る前に断る（一時 dir に何も残さない）
    installer_update::checkable(&expected).map_err(fail)?;
    // #3036: 検証プロセスはインストーラーを取得も起動もしない（入っている tako を入れ替える = 偽物の口が無い）。
    // ここまでの検査は機械に触らない判定だけ。置き場を作る・取得する前に門へ通す
    machine_gate(machine_gate_closed(), MachineOp::RunInstaller)?;
    let dir =
        installer_update::fresh_attempt_dir(&installer_update::staging_root()).map_err(fail)?;
    let prepared = installer_update::download(&expected, &dir, &format!("tako/{CURRENT_VERSION}"))
        .map_err(fail)?;
    Ok(Applied {
        message: UpdateNote::InstallerReady {
            version: info.version.clone(),
        }
        .to_string(),
        restart: Restart::RunInstaller(prepared),
    })
}

fn update_via_homebrew(info: &UpdateInfo) -> Result<UpdateNote, UpdateRefusal> {
    // #3018 / #2513: PATH で引いた絶対パスで起こす（待ちは上限なしのまま = [`brew_for_apply`]）。
    // #3036: 検証プロセスは一時ディレクトリの中の偽の brew でなければ打たない（[`gated_brew_command`]）
    let output = gated_brew_command(BrewApply::Upgrade)?
        .output()
        .map_err(|e| UpdateRefusal::BrewNotRun(e.to_string()))?;
    if output.status.success() {
        Ok(UpdateNote::HomebrewDone)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("already installed") {
            Ok(UpdateNote::AlreadyLatest)
        } else {
            // brew 失敗時は zip フォールバック可能であることを含めてエラーを返す（#50）
            Err(UpdateRefusal::BrewUpgradeFailed {
                stderr: stderr.into_owned(),
                zip_fallback: info.download_url.is_some(),
            })
        }
    }
}

fn update_via_zip(info: &UpdateInfo) -> Result<UpdateNote, UpdateRefusal> {
    let url = info
        .download_url
        .as_deref()
        .ok_or(UpdateRefusal::NoZipAsset)?;
    // 差し替え先は `app_install_path()` の 1 か所（#3023: 検証プロセスだけが一時 dir へ向けられる）。
    // #3036: 検証プロセスは一時ディレクトリの外を差し替えない。取得の前に門へ通す（断るなら何も落とさない）
    let dest = gated_bundle_dest()?;

    let tmp_dir = std::env::temp_dir().join("tako-update");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).map_err(|e| UpdateRefusal::TempDirFailed(e.to_string()))?;
    // #3023: 断った・打ち切ったときも、取得した zip と展開したものを残さない（修正前は成功のときだけ消していた）
    let _staging = StagingDir::new(&tmp_dir);
    let zip_path = tmp_dir.join("tako.zip");

    // #3023: 接続と無通信の上限つき（全体の時間では切らない）
    download_zip(url, &zip_path)?;

    let output = std::process::Command::new("ditto")
        .args([
            "-xk",
            &zip_path.to_string_lossy(),
            &tmp_dir.to_string_lossy(),
        ])
        .output()
        .map_err(|e| UpdateRefusal::DittoNotRun(e.to_string()))?;
    if !output.status.success() {
        return Err(UpdateRefusal::UnzipFailed(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }

    let extracted_app = find_app_bundle(&tmp_dir).ok_or(UpdateRefusal::NoAppInZip)?;

    // 置き場のパスを一度も空けずに差し替える（#1042）。
    // 「退避 → 新規コピー → 退避先を削除」にすると、Dock のピン（.app への file URL
    // ブックマーク）が退避先へ追従したところでその実体を消してしまい、ピンが外れる
    let strategy =
        tako_core::platform::bundle_install::replace_bundle_in_place(&dest, &extracted_app)
            .map_err(UpdateRefusal::BundleReplace)?;

    let _ = std::fs::remove_dir_all(&tmp_dir);
    // 旧実装が残した退避（更新の途中で落ちた世代 = `/Applications/tako.app.bak`）が在れば片付ける
    let mut backup = dest.into_os_string();
    backup.push(".bak");
    let _ = std::fs::remove_dir_all(PathBuf::from(backup));

    // 手段の語（contents-swap / swap / fresh / move-aside）を必ず載せる。
    // dispatch の `message` からそのまま読めるので、CLI / MCP でも何が起きたか分かる（#1042）。
    // swap が使えない環境は、更新自体は済んでいるので成功だが、Dock のピンが外れうることは伏せない
    Ok(UpdateNote::ZipDone {
        strategy: strategy.label(),
        pin_may_drop: !strategy.keeps_path_occupied(),
    })
}

/// zip の取得と展開の作業 dir（#3023）。落としたとき（断り・打ち切りの途中を含む）に消す。
/// A/B（`TAKO_3023_LEGACY=1`）は修正前と同じく、途中で断ったら残す
struct StagingDir<'a> {
    path: &'a Path,
    keep: bool,
}

impl<'a> StagingDir<'a> {
    fn new(path: &'a Path) -> Self {
        Self {
            path,
            keep: tako_control::dispatch::issue3023_legacy(),
        }
    }
}

impl Drop for StagingDir<'_> {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(self.path);
        }
    }
}

// ---------------------------------------------------------------------------
// 配布物（macOS の zip）のダウンロードの上限（#3023）
// ---------------------------------------------------------------------------

/// 配布元への接続の上限（#3023）: 名前の解決・TCP の接続（と TLS の握手）のそれぞれ。Windows のインストーラーの
/// 取得（`installer_update::CONNECT_TIMEOUT`）と同じ 30 秒
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// 無通信の上限（#3023）。正本は `tako_control::download_limits::IDLE_TIMEOUT`（インストーラーと言語サーバの取得と
/// 同じ値。#3033）
const DOWNLOAD_IDLE_TIMEOUT: Duration = tako_control::download_limits::IDLE_TIMEOUT;

/// 検証専用: ダウンロードの 2 つの上限（接続・無通信）を秒で上書きする（[`verification_env`] の門の内側でだけ読む =
/// 本番の GUI では効かない。止まった取得の打ち切りを実経路で短い上限で確かめるため）
const DOWNLOAD_TIMEOUT_OVERRIDE_ENV: &str = "TAKO_3023_DOWNLOAD_TIMEOUT_SECS";

/// ダウンロードの上限（#3023。型と無通信の上限の transport [`IdleCap`] は tako-control と 1 実装 = #3033）
fn download_limits() -> DownloadLimits {
    let raw = verification_env(DOWNLOAD_TIMEOUT_OVERRIDE_ENV);
    DownloadLimits {
        connect: tako_core::probe::parse_timeout_secs(raw.as_deref(), DOWNLOAD_CONNECT_TIMEOUT),
        idle: tako_core::probe::parse_timeout_secs(raw.as_deref(), DOWNLOAD_IDLE_TIMEOUT),
    }
}

/// 配布物を `dest` へ取る（#3023: 接続の上限と無通信の上限つき。全体の時間では切らない）。
/// 打ち切りは理由と次の一手つきの断り（[`UpdateRefusal::DownloadConnectTimedOut`] /
/// [`UpdateRefusal::DownloadStalled`]）。A/B（`TAKO_3023_LEGACY=1`）は修正前と同じく上限なし
fn download_zip(url: &str, dest: &Path) -> Result<(), UpdateRefusal> {
    if tako_control::dispatch::issue3023_legacy() {
        return download_zip_legacy(url, dest);
    }
    let limits = download_limits();
    let config = ureq::Agent::config_builder()
        .timeout_resolve(Some(limits.connect))
        .timeout_connect(Some(limits.connect))
        .build();
    // 既定の繋ぎ（CONNECT プロキシ → TCP → TLS）の TCP の上に無通信の上限を被せる
    let agent = IdleCap { idle: limits.idle }.agent(config);
    let mut body = agent
        .get(url)
        .header("User-Agent", &format!("tako/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| download_refusal(e, limits))?
        .into_body();
    let mut file =
        std::fs::File::create(dest).map_err(|e| UpdateRefusal::ZipCreateFailed(e.to_string()))?;
    std::io::copy(&mut body.as_reader(), &mut file).map_err(|e| {
        // 本文の読みの失敗は ureq の Error を io::Error に包んで返る（打ち切りは中身で見分ける）
        match e
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<ureq::Error>())
        {
            Some(ureq::Error::Timeout(timeout)) => timeout_refusal(*timeout, limits),
            _ => UpdateRefusal::DownloadWriteFailed(e.to_string()),
        }
    })?;
    Ok(())
}

/// 取得の開始（接続・要求・応答の頭）の失敗の断り（#3023）
fn download_refusal(error: ureq::Error, limits: DownloadLimits) -> UpdateRefusal {
    match error {
        ureq::Error::Timeout(timeout) => timeout_refusal(timeout, limits),
        other => UpdateRefusal::DownloadFailed(other.to_string()),
    }
}

/// ureq の打ち切りの理由から断りを組む（#3023）。無通信（[`IdleCap`] が縮めた待ち = `RecvBody`）と、それ以外
/// （名前の解決・接続の期限）を分ける（分け方はインストーラーと言語サーバの取得と 1 実装 = #3033）
fn timeout_refusal(timeout: ureq::Timeout, limits: DownloadLimits) -> UpdateRefusal {
    use tako_control::download_limits::Stop;
    match limits.stop(timeout) {
        Stop::Stalled { waited_secs } => UpdateRefusal::DownloadStalled { waited_secs },
        Stop::ConnectTimedOut { waited_secs } => {
            UpdateRefusal::DownloadConnectTimedOut { waited_secs }
        }
    }
}

/// 修正前の取得（#3023 の A/B の腕だけが呼ぶ）: 既定の agent・上限なし
fn download_zip_legacy(url: &str, dest: &Path) -> Result<(), UpdateRefusal> {
    let mut body = ureq::get(url)
        .header("User-Agent", &format!("tako/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| UpdateRefusal::DownloadFailed(e.to_string()))?
        .into_body();
    let mut file =
        std::fs::File::create(dest).map_err(|e| UpdateRefusal::ZipCreateFailed(e.to_string()))?;
    std::io::copy(&mut body.as_reader(), &mut file)
        .map_err(|e| UpdateRefusal::DownloadWriteFailed(e.to_string()))?;
    Ok(())
}

/// ディレクトリ内の *.app バンドルを再帰的に探す
fn find_app_bundle(dir: &Path) -> Option<PathBuf> {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "app") && path.is_dir() {
                return Some(path);
            }
            if path.is_dir() {
                if let Some(found) = find_app_bundle(&path) {
                    return Some(found);
                }
            }
        }
    }
    None
}

/// 適用の後に起動し直す。呼び出し元は成功したらすぐ `cx.quit()` で抜ける想定。
///
/// - macOS: `open -n` でバンドルを新プロセスとして起動し、自分は終了する
/// - Windows（#2434）: 検査済みのインストーラーを無言で起こす。インストーラーは
///   この tako の pid が消えるのを待ってから上書きし、終わったら tako を起こし直す。
///   起動できなければ `Err` = 何も上書きしていないので今の版のまま動き続ける
pub fn restart_app(restart: &Restart) -> Result<(), String> {
    match restart {
        Restart::OpenBundle => {
            let bundle = app_bundle_path().ok_or(UpdateRefusal::NoAppBundle)?;
            tako_control::platform::os_integration::open_new_instance_typed(&bundle)
                .map_err(UpdateRefusal::RestartFailed)?;
            Ok(())
        }
        Restart::RunInstaller(prepared) => {
            let relaunch = installer_update::relaunch_target().map_err(UpdateRefusal::Installer)?;
            // 子は待たない（tako はこの後すぐ抜け、インストーラーが残って仕事をする）
            let child = installer_update::launch(prepared, std::process::id(), &relaunch)
                .map_err(UpdateRefusal::InstallerNotLaunched)?;
            tako_control::diag::persist_log(&format!(
                "更新: インストーラーを起動した（pid {}・sha256 {}・ログ {}）。\
                 tako を終了し、インストール後にインストーラーが起動し直す（#2434）",
                child.id(),
                prepared.sha256,
                prepared.log_path.display()
            ));
            Ok(())
        }
    }
}

/// dispatch 層に公開する更新情報の JSON 表現（broken-brew 診断を含む）。
/// CLI / MCP の `tako update`（status）は background から呼ぶ（#3018 = `ControlHost::update_status_job`）
pub fn update_status_json() -> serde_json::Value {
    // #3018: 判別（brew の子 2 本）は 1 回だけ行い、broken-brew の診断もその答えから組む
    let probed = detect_install_method_probed();
    let method = probed.method;
    let duplicates = detect_duplicate_cli();
    let current = effective_current_version();
    // `-win.N` は Windows の正規配布なので stable 扱い（#723）
    let current_channel = if current.contains("-test.") {
        Channel::Test
    } else {
        Channel::Stable
    };
    let env = TargetEnv::current();
    let mut json = serde_json::json!({
        "current_version": current,
        "current_channel": current_channel.label(),
        "install_method": method.label(),
        "duplicate_cli": duplicates.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        // 更新候補のフィルタ条件（#595）。「なぜ更新が出ないのか」を診断できるようにする
        "platform": env.platform.as_str(),
        "arch": env.arch.map(Arch::as_str),
        "asset_pattern": env.arch.map(|a| release_assets::asset_name(env.platform, a, "<tag>")),
    });
    let diagnosis = if tako_control::dispatch::issue3018_legacy() {
        // A/B: 修正前と同じく判別をもう 1 回やり直す
        diagnose_broken_brew()
    } else {
        broken_brew_diagnosis(method)
    };
    if let Some(diag) = diagnosis {
        json["broken_brew"] = serde_json::json!({
            "app_path": diag.app_path,
            "brew_available": diag.brew_available,
            "cask_registered": diag.cask_registered,
            "repair_command": diag.repair_command,
            "hint": "brew の cask 台帳と .app 実体が乖離しています。\
                     `tako update repair` で台帳を再締結するか、\
                     `tako update apply-zip` で zip 経由の更新に切り替えてください",
        });
    }
    // #3018: brew を上限で打ち切ったときだけ、理由と次の一手を載せる
    if let Some(timeout) = probed.timeout {
        json["probe_timeout"] = timeout.to_json_in(tako_core::i18n::lang());
    }
    // #3107: 自動確認の直前の確認と次の期限（壁時計）
    let schedule = AUTO_CHECK_SCHEDULE.lock().ok().and_then(|g| *g);
    json["auto_check"] = auto_check_json(auto_check_enabled(), schedule);
    json
}

/// `tako update check` の応答（CLI / MCP。#3018: 同期の腕と background の腕 = `ControlHost::update_check_job` の
/// 1 実装。GUI の host から移した）。`channel` が読めなければ全チャンネル（修正前と同じ）
pub fn update_check_json(channel: Option<&str>) -> serde_json::Value {
    let ch = channel.and_then(|s| s.parse::<Channel>().ok());
    let format_info = |info: &UpdateInfo| {
        serde_json::json!({
            "version": info.version,
            "channel": info.channel.label(),
            "download_url": info.download_url,
            // 自分の環境向けにどの配布物を掴んだか（#595）
            "asset_name": info.asset_name,
        })
    };
    let (checked, gh_timeout) = check_all_channels_probed();
    // `error` と `error_message` は同じ表示言語で組む（読むのは 1 回。#608 / #2365）
    let lang = tako_core::i18n::lang();
    let mut json = match ch {
        Some(specific) => match checked.map(|updates| match specific {
            Channel::Stable => updates.stable,
            Channel::Test => updates.test,
        }) {
            Ok(Some(info)) => {
                let mut j = format_info(&info);
                j["available"] = serde_json::json!(true);
                j
            }
            Ok(None) => serde_json::json!({ "available": false, "channel": specific.label() }),
            Err(e) => {
                let mut json = serde_json::json!({
                    "available": false,
                    "channel": specific.label(),
                    "error": e.to_json_in(lang),
                });
                json["error_message"] = serde_json::Value::String(e.text_in(lang));
                json
            }
        },
        None => match checked {
            Ok(updates) => {
                let mut json = serde_json::json!({ "available": updates.stable.is_some() || updates.test.is_some() });
                if let Some(ref s) = updates.stable {
                    json["stable"] = format_info(s);
                }
                if let Some(ref t) = updates.test {
                    json["test"] = format_info(t);
                }
                if let Some(ref note) = updates.rate_limit_note {
                    json["rate_limit_note"] = serde_json::Value::String(note.clone());
                }
                json
            }
            Err(e) => {
                let mut json = serde_json::json!({
                    "available": false,
                    "error": e.to_json_in(lang),
                });
                json["error_message"] = serde_json::Value::String(e.text_in(lang));
                json
            }
        },
    };
    // #3018: `gh auth token` を上限で打ち切ったときだけ、理由と次の一手を載せる
    if let Some(timeout) = gh_timeout {
        json["probe_timeout"] = timeout.to_json_in(lang);
    }
    json
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_newer() {
        assert!(is_newer("0.3.0", "0.2.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.2.1", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("invalid", "0.2.0"));
    }

    #[test]
    fn test_is_newer_with_test_suffix() {
        // テスト版 < 同ベースの安定版
        assert!(is_newer("0.6.0", "0.6.0-test.1"));
        assert!(is_newer("0.6.0", "0.6.0-test.99"));
        // テスト版同士
        assert!(is_newer("0.6.0-test.2", "0.6.0-test.1"));
        assert!(!is_newer("0.6.0-test.1", "0.6.0-test.2"));
        assert!(!is_newer("0.6.0-test.1", "0.6.0-test.1"));
        // 異なるベース
        assert!(is_newer("0.7.0-test.1", "0.6.0"));
        assert!(!is_newer("0.5.0-test.1", "0.6.0"));
        // テスト版 vs 旧安定版
        assert!(is_newer("0.6.0-test.1", "0.5.8"));
    }

    #[test]
    fn test_parsed_version() {
        let v = ParsedVersion::parse("0.6.0").unwrap();
        assert_eq!(v.major, 0);
        assert_eq!(v.minor, 6);
        assert_eq!(v.patch, 0);
        assert_eq!(v.test_num, None);
        assert_eq!(v.channel(), Channel::Stable);

        let v = ParsedVersion::parse("0.6.0-test.3").unwrap();
        assert_eq!(v.test_num, Some(3));
        assert_eq!(v.channel(), Channel::Test);

        assert!(ParsedVersion::parse("invalid").is_none());
        assert!(ParsedVersion::parse("0.6.0-rc.1").is_none());
    }

    #[test]
    fn test_channel_label() {
        assert_eq!(Channel::Stable.label(), "stable");
        assert_eq!(Channel::Test.label(), "test");
        // 表示ラベルは言語カタログ依存（#435）。**相対比較でも言語を固定しないと
        // 落ちる**ので、比較は言語が固定された 1 区間の中で行う（#1274）
        crate::ui_text::tests_support::for_each_lang(|| {
            assert_eq!(
                Channel::Stable.display_label(),
                crate::ui_text::update::channel_stable()
            );
            assert_eq!(
                Channel::Test.display_label(),
                crate::ui_text::update::channel_test()
            );
        });
    }

    #[test]
    fn test_channel_from_str() {
        assert_eq!("stable".parse::<Channel>().unwrap(), Channel::Stable);
        assert_eq!("test".parse::<Channel>().unwrap(), Channel::Test);
        assert!("unknown".parse::<Channel>().is_err());
    }

    #[test]
    fn test_detect_install_method_returns_value() {
        let method = detect_install_method();
        // Windows はインストーラー / ポータブルの 2 系統、それ以外は macOS の 3 系統（#2434）
        let expected: &[InstallMethod] = if Platform::current() == Platform::Windows {
            &[
                InstallMethod::WindowsInstaller,
                InstallMethod::WindowsPortable,
            ]
        } else {
            &[
                InstallMethod::Homebrew,
                InstallMethod::Zip,
                InstallMethod::BrokenBrew,
            ]
        };
        assert!(
            expected.contains(&method),
            "{method:?} はこのプラットフォームの配布系統 {expected:?} に無い"
        );
    }

    #[test]
    fn test_install_method_label() {
        assert_eq!(InstallMethod::Homebrew.label(), "homebrew");
        assert_eq!(InstallMethod::Zip.label(), "zip");
        assert_eq!(InstallMethod::BrokenBrew.label(), "broken-brew");
    }

    #[test]
    fn test_detect_duplicate_cli_runs() {
        let _ = detect_duplicate_cli();
    }

    #[test]
    fn test_update_status_json() {
        let json = update_status_json();
        assert!(json.get("current_version").is_some());
        assert!(json.get("current_channel").is_some());
        assert!(json.get("install_method").is_some());
        assert!(json.get("duplicate_cli").is_some());
        // CLI / MCP が読む版数は「いま入っている版数」でなければならない（#723 / 開発不変条件 5）。
        // ビルド埋め込みを出すと、インストーラー経由の `-win.N` で AI と画面が食い違う
        assert_eq!(
            json["current_version"].as_str(),
            Some(effective_current_version()),
            "status JSON の current_version が effective_current_version と一致しない"
        );
    }

    // --- CheckError ---

    #[test]
    fn test_check_error_display() {
        for lang in [Lang::Ja, Lang::En] {
            let e = CheckError::Network(NetworkCause::Transport("connection refused".into()));
            assert!(e.text_in(lang).contains("connection refused"));

            let e = CheckError::Parse(ParseCause::Json("bad json".into()));
            assert!(e.text_in(lang).contains("bad json"));
        }
        let e = CheckError::RateLimit { retry_after: None };
        assert!(e.text_in(Lang::Ja).contains("レート制限"));
        assert!(e.text_in(Lang::En).contains("rate limit"));
    }

    #[test]
    fn test_check_error_to_json() {
        let e = CheckError::RateLimit {
            retry_after: Some(1234567890),
        };
        let json = e.to_json();
        assert_eq!(json["type"], "rate_limit");
        assert_eq!(json["retry_after"], 1234567890);

        let e = CheckError::Network(NetworkCause::Transport("timeout".into()));
        let json = e.to_json();
        assert_eq!(json["type"], "network");
        assert_eq!(json["message"], "timeout");
        // tako が書く中身は表示言語に従う（#2365。`message` は中身だけ = 従来の形）
        let e = CheckError::Network(NetworkCause::UnexpectedStatus(500));
        assert_eq!(
            e.to_json_in(Lang::Ja)["message"],
            "予期しないステータスコード: 500"
        );
        assert_eq!(
            e.to_json_in(Lang::En)["message"],
            "unexpected status code: 500"
        );
    }

    #[test]
    fn test_check_error_retry_due_at() {
        let now = 1_765_000_000;
        let e = CheckError::Network(NetworkCause::Transport("timeout".into()));
        assert_eq!(e.retry_due_at(now), now + RETRY_INTERVAL.as_secs());

        let e = CheckError::RateLimit { retry_after: None };
        assert_eq!(e.retry_due_at(now), now + RETRY_INTERVAL.as_secs());
    }

    #[test]
    fn test_format_reset_time() {
        // 遠い未来の timestamp → 「約N分後」形式（言語は引数で渡す = グローバルに触らない。#2365）
        let future = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 300;
        let ja = reset_eta_in(future, Lang::Ja);
        assert!(ja == "約4分後" || ja == "約5分後", "{ja:?}");
        let en = reset_eta_in(future, Lang::En);
        assert!(en == "in ~4 min" || en == "in ~5 min", "{en:?}");
        // 1 分未満は秒
        let near = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 30;
        assert!(reset_eta_in(near, Lang::Ja).ends_with("秒後"));
        assert!(reset_eta_in(near, Lang::En).ends_with('s'));
        // 過去の timestamp → 「まもなく」
        assert_eq!(reset_eta_in(0, Lang::Ja), "まもなく");
        assert_eq!(reset_eta_in(0, Lang::En), "soon");
    }

    // --- broken-brew 判定ロジックの単体テスト（サブプロセス不要） ---

    #[test]
    fn test_inner_caskroom_detected_as_homebrew() {
        assert_eq!(
            detect_install_method_inner(true, false),
            InstallMethod::Homebrew
        );
        assert_eq!(
            detect_install_method_inner(false, true),
            InstallMethod::Homebrew
        );
        assert_eq!(
            detect_install_method_inner(true, true),
            InstallMethod::Homebrew
        );
    }

    #[test]
    fn test_inner_no_caskroom_detected_as_zip() {
        assert_eq!(
            detect_install_method_inner(false, false),
            InstallMethod::Zip
        );
    }

    #[test]
    fn test_broken_brew_detection_logic() {
        struct Case {
            app_in_caskroom: bool,
            app_exists: bool,
            brew_available: bool,
            cask_registered: bool,
            expected: InstallMethod,
        }
        let cases = [
            Case {
                app_in_caskroom: true,
                app_exists: true,
                brew_available: true,
                cask_registered: true,
                expected: InstallMethod::Homebrew,
            },
            Case {
                app_in_caskroom: false,
                app_exists: true,
                brew_available: false,
                cask_registered: false,
                expected: InstallMethod::Zip,
            },
            Case {
                app_in_caskroom: false,
                app_exists: false,
                brew_available: true,
                cask_registered: false,
                expected: InstallMethod::Zip,
            },
            Case {
                app_in_caskroom: false,
                app_exists: true,
                brew_available: true,
                cask_registered: false,
                expected: InstallMethod::BrokenBrew,
            },
            Case {
                app_in_caskroom: false,
                app_exists: true,
                brew_available: true,
                cask_registered: true,
                expected: InstallMethod::Zip,
            },
        ];
        for (i, c) in cases.iter().enumerate() {
            let fast = detect_install_method_inner(c.app_in_caskroom, false);
            let result = if fast != InstallMethod::Zip {
                fast
            } else if c.app_exists && c.brew_available && !c.cask_registered {
                InstallMethod::BrokenBrew
            } else {
                InstallMethod::Zip
            };
            assert_eq!(
                result, c.expected,
                "case {i}: expected {:?}, got {:?}",
                c.expected, result
            );
        }
    }

    #[test]
    fn test_repair_brew_rejects_non_broken() {
        // 本体を直に呼ぶ（#3023: 札 = `ApplySlot` を取る口は並走する他のテストと札を取り合う）
        let result = repair_brew_unlocked();
        let method = detect_install_method_full();
        if method != InstallMethod::BrokenBrew {
            let err = result.expect_err("壊れていない配布系統は修復しない");
            assert!(
                matches!(err, UpdateRefusal::RepairNotNeeded(m) if m == method),
                "{err:?}"
            );
            assert!(err.text_in(Lang::Ja).contains("修復は不要"));
            assert!(err.text_in(Lang::En).contains("no repair is needed"));
        }
    }

    // --- #1253: テストプロセスから brew を起こさない ---

    /// 子を名指しするときの目印（無ければ子の本体は走らない）
    const BREW_PROBE_ENV: &str = "TAKO_1253_BREW_PROBE";

    /// 子のテスト名（`--exact` で名指しするので、改名したらここも直す）。
    /// 使い手は macOS のテスト（`テストプロセスはbrewを起こさない`）だけ（#1537）
    #[cfg(target_os = "macos")]
    const BREW_PROBE_CHILD: &str = "update_checker::tests::子プロセス_配布系統を判別する";

    /// 親から起こされたときだけ配布系統の判別を通す（本番なら brew を起こす経路）
    #[test]
    fn 子プロセス_配布系統を判別する() {
        if std::env::var_os(BREW_PROBE_ENV).is_none() {
            return;
        }
        let _ = detect_install_method_full();
    }

    /// **テストプロセスが `brew` を起こさない**ことを実測する（#1253）。
    ///
    /// 起きているかどうかは PATH の先頭へ置いた**偽 brew**が目印ファイルを
    /// 作るかで見る。`~/Library/Caches/Homebrew` の増減で見ると、キャッシュが
    /// 温まっている間は起きても増えない（実測で 1 度そう誤った）
    #[test]
    #[cfg(target_os = "macos")]
    fn テストプロセスはbrewを起こさない() {
        let dir = std::env::temp_dir().join(format!(
            "tako-1253-brew-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).expect("一時ディレクトリを作れる");
        let marker = dir.join("called");
        let fake = dir.join("brew");
        std::fs::write(
            &fake,
            format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 1\n", marker.display()),
        )
        .expect("偽 brew を書ける");
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755))
                .expect("偽 brew に実行権を付けられる");
        }

        let run = |legacy: bool| -> (bool, String) {
            let _ = std::fs::remove_file(&marker);
            let exe = std::env::current_exe().expect("テストバイナリのパス");
            let path = format!(
                "{}:{}",
                dir.display(),
                std::env::var("PATH").unwrap_or_default()
            );
            let mut cmd = std::process::Command::new(&exe);
            cmd.args(["--exact", BREW_PROBE_CHILD, "--test-threads=1"])
                .env(BREW_PROBE_ENV, "1")
                .env("PATH", path);
            if legacy {
                cmd.env("TAKO_944_LEGACY", "1");
            } else {
                cmd.env_remove("TAKO_944_LEGACY");
            }
            let out = cmd.output().expect("子テストプロセスを起こせる");
            let mut log = String::from_utf8_lossy(&out.stdout).to_string();
            log.push_str(&String::from_utf8_lossy(&out.stderr));
            assert!(
                log.contains("1 passed"),
                "子テストが実行されていない\n{log}"
            );
            (
                marker.is_file(),
                std::fs::read_to_string(&marker).unwrap_or_default(),
            )
        };

        let (called, calls) = run(false);
        assert!(
            !called,
            "テストプロセスが brew を起こした（#1253）: {calls}"
        );

        // A/B: 門番を切る（`TAKO_944_LEGACY=1`）と同じ子が brew を起こす。
        // **`/Applications/tako.app` が無い機械では経路自体に入らない**ので、
        // 検出力の実証はそのときだけ黙って落とす（測れていないことを明示する）
        if applications_tako_app_exists() {
            let (called, calls) = run(true);
            assert!(
                called,
                "旧挙動でも brew が起きない（検査に検出力が無い）: {calls}"
            );
        } else {
            eprintln!(
                "skip(A/B のみ): /Applications/tako.app が無い機械では \
                 detect_install_method_full が brew の経路へ入らない"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- #416: parse_releases / gh トークン / キャッシュ ---

    /// リリース 1 件分の fixture。`assets` はアセット名の一覧から組み立てる
    fn release(tag: &str, prerelease: bool, assets: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "tag_name": tag,
            "prerelease": prerelease,
            "html_url": format!("https://github.com/{OWNER_REPO}/releases/tag/{tag}"),
            "assets": assets.iter().map(|name| serde_json::json!({
                "name": name,
                "browser_download_url":
                    format!("https://github.com/{OWNER_REPO}/releases/download/{tag}/{name}"),
            })).collect::<Vec<_>>(),
        })
    }

    const MAC: TargetEnv = TargetEnv {
        platform: Platform::MacOs,
        arch: Some(Arch::Arm64),
    };
    const WIN: TargetEnv = TargetEnv {
        platform: Platform::Windows,
        arch: Some(Arch::X86_64),
    };

    #[test]
    fn test_parse_releases_both_channels() {
        let arr = vec![
            release(
                "v99.0.1-test.1",
                true,
                &["tako-v99.0.1-test.1-macos-arm64.zip"],
            ),
            release("v99.0.0", false, &["tako-v99.0.0-macos-arm64.zip"]),
        ];
        let result = parse_releases_for(&arr, MAC, "0.5.13");
        assert_eq!(result.stable.as_ref().unwrap().version, "99.0.0");
        assert_eq!(result.test.as_ref().unwrap().version, "99.0.1-test.1");
        assert!(result.rate_limit_note.is_none());
        // 実アセットの URL をそのまま使う（合成 URL ではない）
        assert_eq!(
            result.stable.as_ref().unwrap().download_url.as_deref(),
            Some("https://github.com/takushio2525/tako/releases/download/v99.0.0/tako-v99.0.0-macos-arm64.zip")
        );
        assert_eq!(
            result.stable.as_ref().unwrap().asset_name.as_deref(),
            Some("tako-v99.0.0-macos-arm64.zip")
        );
    }

    #[test]
    fn test_parse_releases_skips_older() {
        let arr = vec![release("v0.0.1", false, &["tako-v0.0.1-macos-arm64.zip"])];
        let result = parse_releases_for(&arr, MAC, "0.5.13");
        assert!(result.stable.is_none());
        assert!(result.test.is_none());
    }

    #[test]
    fn test_parse_releases_invalid_tag() {
        let arr = vec![release("nightly", false, &["tako-nightly-macos-arm64.zip"])];
        let result = parse_releases_for(&arr, MAC, "0.5.13");
        assert!(result.stable.is_none());
    }

    // --- #723: `-win.N`（Windows のプレビュー反復）の版数解決 ---
    //
    // Windows は Cargo バージョンを据え置いたまま `-win.1` `-win.2` … と配布を回す。
    // 版数の出所が「ビルド埋め込み」だけだと配布済みの win.1〜3 が一律 X.Y.Z を名乗り、
    // 「最新は win.3」と比べて永遠に更新ありになる（= 更新しても同じ版が入る無限ループ）。

    #[test]
    fn build_script_emits_full_version() {
        // build.rs が TAKO_FULL_VERSION を emit していること。TAKO_WIN_NUM 無しのビルドでは
        // CARGO_PKG_VERSION と一致し、付きのビルドでは `-win.N` が後ろに付く
        assert!(
            CURRENT_VERSION == env!("CARGO_PKG_VERSION")
                || CURRENT_VERSION.starts_with(concat!(env!("CARGO_PKG_VERSION"), "-win.")),
            "TAKO_FULL_VERSION が CARGO_PKG_VERSION から乖離している: {CURRENT_VERSION}"
        );
        // 更新判定に使う版数は必ず解析できること（できないと比較が全部スキップされる）
        assert!(
            ParsedVersion::parse(effective_current_version()).is_some(),
            "effective_current_version が解析できない: {}",
            effective_current_version()
        );
    }

    #[test]
    fn parsed_version_reads_win_suffix() {
        let v = ParsedVersion::parse("0.5.13-win.3").expect("-win.N を解析できること");
        assert_eq!((v.major, v.minor, v.patch), (0, 5, 13));
        assert_eq!(v.win_num, Some(3));
        assert_eq!(v.test_num, None);
        // 数字でない / 空の連番は不正
        assert!(ParsedVersion::parse("0.5.13-win.").is_none());
        assert!(ParsedVersion::parse("0.5.13-win.x").is_none());
        // `-win.N` 以外のプレリリースは従来どおり解析しない
        assert!(ParsedVersion::parse("0.5.13-rc.1").is_none());
    }

    #[test]
    fn win_suffix_does_not_change_ordering_of_existing_versions() {
        // suffix_rank 導入で `-win.N` を持たない版同士の順序が変わっていないこと
        assert!(is_newer("0.6.0", "0.5.13"));
        assert!(is_newer("0.6.0", "0.6.0-test.1"));
        assert!(is_newer("0.6.0-test.2", "0.6.0-test.1"));
        assert!(!is_newer("0.6.0-test.1", "0.6.0"));
        assert!(!is_newer("0.5.13", "0.6.0"));
        // semver 準拠では `-win.N` は同ベースの stable より古い
        assert!(is_newer("0.5.13", "0.5.13-win.3"));
        assert!(!is_newer("0.5.13-win.3", "0.5.13"));
    }

    #[test]
    fn resolve_current_version_prefers_installer_record() {
        // インストーラーの記録が正（v 接頭辞は落とす）
        assert_eq!(
            resolve_current_version(Some("v0.5.13-win.3"), "0.5.13"),
            "0.5.13-win.3"
        );
        assert_eq!(
            resolve_current_version(Some("0.5.13-win.2"), "0.5.13"),
            "0.5.13-win.2"
        );
        // 前後の空白は落とす（レジストリ値は空白詰めのことがある）
        assert_eq!(
            resolve_current_version(Some("  v0.6.0  "), "0.5.13"),
            "0.6.0"
        );
    }

    #[test]
    fn resolve_current_version_falls_back() {
        // 記録が無い（ポータブル zip / 開発ビルド / macOS）
        assert_eq!(
            resolve_current_version(None, "0.5.13-win.4"),
            "0.5.13-win.4"
        );
        // 記録が読めない値ならビルド埋め込みを使う（手で書き換えられた等）
        assert_eq!(resolve_current_version(Some("garbage"), "0.5.13"), "0.5.13");
        assert_eq!(resolve_current_version(Some(""), "0.5.13"), "0.5.13");
        assert_eq!(
            resolve_current_version(Some("v0.6.0-rc.1"), "0.5.13"),
            "0.5.13"
        );
    }

    #[test]
    fn installed_win3_sees_no_update_for_win3() {
        // #723 の無限ループ回帰テスト: インストーラーが win.3 を記録していれば
        // 最新が win.3 でも「更新あり」にしない
        let arr = vec![release(
            "v0.5.13-win.3",
            false,
            &["tako-v0.5.13-win.3-windows-x86_64.exe"],
        )];
        let current = resolve_current_version(Some("v0.5.13-win.3"), "0.5.13");
        assert!(
            parse_releases_for(&arr, WIN, &current).stable.is_none(),
            "win.3 を入れているのに win.3 が更新として出た（無限ループ）"
        );

        // 記録が無いビルド埋め込みだけの場合は「更新あり」になる（既存 win.1〜3 の救済経路）。
        // semver 順では win.3 < 0.5.13 だが、Windows ではここを新しい扱いにする
        let fallback = resolve_current_version(None, "0.5.13");
        assert_eq!(
            parse_releases_for(&arr, WIN, &fallback)
                .stable
                .map(|i| i.version),
            Some("0.5.13-win.3".into())
        );

        // win.2 を入れていれば win.3 は更新（連番順）
        assert_eq!(
            parse_releases_for(&arr, WIN, "0.5.13-win.2")
                .stable
                .map(|i| i.version),
            Some("0.5.13-win.3".into())
        );
        // win.4 を入れていれば win.3 は更新ではない
        assert!(parse_releases_for(&arr, WIN, "0.5.13-win.4")
            .stable
            .is_none());
    }

    #[test]
    fn win_release_is_never_offered_on_macos() {
        // `-win.N` は Windows 向けのアセットしか持たない。仮に macOS の zip が
        // 付いていたとしても、版数比較の段で macOS には出さない（二重の防御）
        let arr = vec![release(
            "v0.5.13-win.3",
            false,
            &[
                "tako-v0.5.13-win.3-windows-x86_64.exe",
                "tako-v0.5.13-win.3-macos-arm64.zip",
            ],
        )];
        let updates = parse_releases_for(&arr, MAC, "0.5.13");
        assert!(updates.stable.is_none(), "macOS で -win.N は表示しない");
        assert!(updates.test.is_none(), "macOS で -win.N は表示しない");
    }

    // --- #595: プラットフォームフィルタ ---

    /// 受け入れ条件 1: mac のみのリリースを Windows クライアントがスキップする
    #[test]
    fn test_windows_skips_mac_only_release() {
        let arr = vec![release("v0.6.0", false, &["tako-v0.6.0-macos-arm64.zip"])];

        // macOS からは更新として見える
        assert_eq!(
            parse_releases_for(&arr, MAC, "0.5.13")
                .stable
                .map(|i| i.version),
            Some("0.6.0".into())
        );
        // Windows からは「自分向けの配布物が無い」ので更新候補にならない
        assert!(parse_releases_for(&arr, WIN, "0.5.13").stable.is_none());
    }

    /// 受け入れ条件 1: 両 OS 対応リリースは双方が更新候補にする
    #[test]
    fn test_both_platforms_release_visible_to_both() {
        let arr = vec![release(
            "v0.6.0",
            false,
            &[
                "tako-v0.6.0-macos-arm64.zip",
                "tako-v0.6.0-windows-x86_64.exe",
            ],
        )];
        let mac = parse_releases_for(&arr, MAC, "0.5.13").stable.unwrap();
        let win = parse_releases_for(&arr, WIN, "0.5.13").stable.unwrap();
        assert_eq!(mac.version, "0.6.0");
        assert_eq!(win.version, "0.6.0");
        // 掴むアセットが OS ごとに正しく分かれている（相互に取り違えない）
        assert_eq!(
            mac.asset_name.as_deref(),
            Some("tako-v0.6.0-macos-arm64.zip")
        );
        assert_eq!(
            win.asset_name.as_deref(),
            Some("tako-v0.6.0-windows-x86_64.exe")
        );
    }

    /// 受け入れ条件 1: アセット後付け（`gh release upload`）で初めて更新として見える
    #[test]
    fn test_windows_asset_added_later_becomes_visible() {
        let before = vec![release("v0.6.0", false, &["tako-v0.6.0-macos-arm64.zip"])];
        assert!(parse_releases_for(&before, WIN, "0.5.13").stable.is_none());

        // 同じタグに Windows アセットを追加した後
        let after = vec![release(
            "v0.6.0",
            false,
            &[
                "tako-v0.6.0-macos-arm64.zip",
                "tako-v0.6.0-windows-x86_64.exe",
            ],
        )];
        assert_eq!(
            parse_releases_for(&after, WIN, "0.5.13")
                .stable
                .map(|i| i.version),
            Some("0.6.0".into())
        );
        // macOS 側の見え方は前後で変わらない（後付けが既存ユーザーに影響しない）
        assert_eq!(
            parse_releases_for(&before, MAC, "0.5.13")
                .stable
                .map(|i| i.version),
            parse_releases_for(&after, MAC, "0.5.13")
                .stable
                .map(|i| i.version),
        );
    }

    /// エッジケース: 最新リリースに自 OS アセットが無く、一つ前にはある
    #[test]
    fn test_falls_back_to_older_release_with_matching_asset() {
        let arr = vec![
            release("v0.6.2", false, &["tako-v0.6.2-macos-arm64.zip"]),
            release("v0.6.1", false, &["tako-v0.6.1-macos-arm64.zip"]),
            release(
                "v0.6.0",
                false,
                &[
                    "tako-v0.6.0-macos-arm64.zip",
                    "tako-v0.6.0-windows-x86_64.exe",
                ],
            ),
        ];
        // macOS は最新の 0.6.2
        assert_eq!(
            parse_releases_for(&arr, MAC, "0.5.13")
                .stable
                .map(|i| i.version),
            Some("0.6.2".into())
        );
        // Windows は 2 つ読み飛ばして 0.6.0 に落ちる（更新できないバージョンを掴まない）
        let win = parse_releases_for(&arr, WIN, "0.5.13").stable.unwrap();
        assert_eq!(win.version, "0.6.0");
        assert_eq!(
            win.asset_name.as_deref(),
            Some("tako-v0.6.0-windows-x86_64.exe")
        );
    }

    /// エッジケース: 命名規則外のアセットが混ざっていても掴まない
    #[test]
    fn test_irregular_asset_names_are_not_matched() {
        let arr = vec![release(
            "v0.6.0",
            false,
            &[
                "checksums.txt",
                "tako.zip",
                "tako-v0.6.0-macos.zip",        // arch 欠落
                "tako-v0.6.0-linux-x86_64.zip", // 対象外 OS
                "SOURCE.tar.gz",
            ],
        )];
        assert!(parse_releases_for(&arr, MAC, "0.5.13").stable.is_none());
        assert!(parse_releases_for(&arr, WIN, "0.5.13").stable.is_none());

        // 規則に沿ったものが 1 つでもあれば掴む
        let arr = vec![release(
            "v0.6.0",
            false,
            &["checksums.txt", "tako-v0.6.0-macos-arm64.zip"],
        )];
        assert_eq!(
            parse_releases_for(&arr, MAC, "0.5.13")
                .stable
                .map(|i| i.version),
            Some("0.6.0".into())
        );
    }

    /// 受け入れ条件 3: チャンネル制（#403）との組み合わせ。
    /// Windows アセットが test 版だけに付いている状況で、stable / test が独立に解決される
    #[test]
    fn test_platform_filter_combines_with_channels() {
        let arr = vec![
            release(
                "v0.7.0-test.1",
                true,
                &[
                    "tako-v0.7.0-test.1-macos-arm64.zip",
                    "tako-v0.7.0-test.1-windows-x86_64.exe",
                ],
            ),
            release("v0.6.0", false, &["tako-v0.6.0-macos-arm64.zip"]),
            release(
                "v0.5.14",
                false,
                &[
                    "tako-v0.5.14-macos-arm64.zip",
                    "tako-v0.5.14-windows-x86_64.exe",
                ],
            ),
        ];
        // macOS: 素直に最新同士
        let mac = parse_releases_for(&arr, MAC, "0.5.13");
        assert_eq!(mac.stable.map(|i| i.version), Some("0.6.0".into()));
        assert_eq!(mac.test.map(|i| i.version), Some("0.7.0-test.1".into()));

        // Windows: test は 0.7.0-test.1、stable は 0.6.0 を飛ばして 0.5.14
        let win = parse_releases_for(&arr, WIN, "0.5.13");
        assert_eq!(win.stable.map(|i| i.version), Some("0.5.14".into()));
        assert_eq!(win.test.map(|i| i.version), Some("0.7.0-test.1".into()));
    }

    /// 受け入れ条件 2: 現行リリース群（macOS zip のみ）に対する macOS の判定が不変。
    /// 実際に配布済みのアセット名・prerelease フラグをそのまま fixture にしている
    #[test]
    fn test_macos_judgement_unchanged_on_current_releases() {
        let shipped: Vec<serde_json::Value> = [
            ("v0.5.13", true),
            ("v0.5.12", true),
            ("v0.5.11", true),
            ("v0.5.10", true),
            ("v0.5.9", false),
            ("v0.5.8", false),
            ("v0.5.7", false),
        ]
        .iter()
        .map(|(tag, pre)| release(tag, *pre, &[&format!("tako-{tag}-macos-arm64.zip")]))
        .collect();

        // v0.5.7 利用者から見た判定（修正前と同じ: stable=0.5.9 / test=0.5.13）
        let r = parse_releases_for(&shipped, MAC, "0.5.7");
        assert_eq!(
            r.stable.as_ref().map(|i| i.version.clone()),
            Some("0.5.9".into())
        );
        assert_eq!(
            r.test.as_ref().map(|i| i.version.clone()),
            Some("0.5.13".into())
        );
        assert_eq!(
            r.stable.as_ref().unwrap().download_url.as_deref(),
            Some("https://github.com/takushio2525/tako/releases/download/v0.5.9/tako-v0.5.9-macos-arm64.zip")
        );

        // 最新利用者には更新なし
        let r = parse_releases_for(&shipped, MAC, "0.5.13");
        assert!(r.stable.is_none() && r.test.is_none());

        // 現行リリース群には Windows 版が無い = Windows には何も出さない（#595 の主眼）
        let r = parse_releases_for(&shipped, WIN, "0.5.7");
        assert!(r.stable.is_none() && r.test.is_none());
    }

    /// 新旧比較用の判定結果（バージョン, ダウンロード URL）
    type Judgement = Option<(String, String)>;

    /// #595 修正前のアルゴリズム（assets を見ず URL を合成していた版）。
    /// 実リリース群に対して**新旧の判定が一致する**ことを示すためだけに残す
    fn parse_releases_before_595(
        releases: &[serde_json::Value],
        current_version: &str,
        arch: &str,
    ) -> (Judgement, Judgement) {
        let current = ParsedVersion::parse(current_version);
        let (mut stable, mut test) = (None, None);
        for release in releases {
            let tag = release["tag_name"].as_str().unwrap_or_default();
            let version_str = tag.strip_prefix('v').unwrap_or(tag);
            let Some(ver) = ParsedVersion::parse(version_str) else {
                continue;
            };
            let slot = if release["prerelease"].as_bool().unwrap_or(false) {
                &mut test
            } else {
                &mut stable
            };
            if let Some(ref cur) = current {
                if ver <= *cur {
                    continue;
                }
            }
            if slot.is_none() {
                *slot = Some((
                    version_str.to_string(),
                    format!("https://github.com/{OWNER_REPO}/releases/download/{tag}/tako-{tag}-macos-{arch}.zip"),
                ));
            }
            if stable.is_some() && test.is_some() {
                break;
            }
        }
        (stable, test)
    }

    /// 受け入れ条件 2（実データ版）: **本番の実リリース一覧**に対して、
    /// macOS / arm64 の判定が #595 修正の前後で完全に一致する。
    ///
    /// fixture は `gh api repos/takushio2525/tako/releases` の実応答
    /// （testdata/releases_snapshot.json）。バージョンだけでなく URL まで一致を見る
    #[test]
    fn test_real_releases_macos_judgement_identical_to_before_595() {
        let raw = include_str!("../testdata/releases_snapshot.json");
        let releases: Vec<serde_json::Value> =
            serde_json::from_str(raw).expect("releases_snapshot.json");
        assert!(releases.len() > 20, "fixture が小さすぎる");

        // 実在する全バージョン + 現在バージョンを起点に総当たりで突き合わせる
        let mut versions: Vec<String> = releases
            .iter()
            .filter_map(|r| r["tag_name"].as_str())
            .map(|t| t.trim_start_matches('v').to_string())
            .collect();
        versions.push(CURRENT_VERSION.to_string());

        for v in &versions {
            if ParsedVersion::parse(v).is_none() {
                continue;
            }
            let (old_stable, old_test) = parse_releases_before_595(&releases, v, "arm64");
            let new = parse_releases_for(&releases, MAC, v);

            let as_pair = |i: &Option<UpdateInfo>| {
                i.as_ref().map(|i| {
                    (
                        i.version.clone(),
                        i.download_url.clone().unwrap_or_default(),
                    )
                })
            };
            assert_eq!(
                as_pair(&new.stable),
                old_stable,
                "stable が変わった（現在 {v}）"
            );
            assert_eq!(as_pair(&new.test), old_test, "test が変わった（現在 {v}）");
        }
    }

    /// #595 の主眼: 実リリース群には Windows 版が無いので Windows には何も出さない
    /// （修正前は mac の zip URL を掴んで「更新あり」と出ていた）
    #[test]
    fn test_real_releases_offer_nothing_to_windows() {
        let raw = include_str!("../testdata/releases_snapshot.json");
        let releases: Vec<serde_json::Value> =
            serde_json::from_str(raw).expect("releases_snapshot.json");

        let r = parse_releases_for(&releases, WIN, "0.0.1");
        assert!(
            r.stable.is_none() && r.test.is_none(),
            "Windows に更新候補が出ている: {:?} / {:?}",
            r.stable,
            r.test
        );
        // 修正前は同じ状況で「更新あり」と判定していた（対比）
        let (old_stable, _) = parse_releases_before_595(&releases, "0.0.1", "x86_64");
        assert!(old_stable.is_some(), "修正前の挙動の再現に失敗");
    }

    /// 対応する配布物が存在しないアーキテクチャでは更新候補を出さない
    #[test]
    fn test_unknown_arch_yields_no_update() {
        let arr = vec![release("v0.6.0", false, &["tako-v0.6.0-macos-arm64.zip"])];
        let env = TargetEnv {
            platform: Platform::MacOs,
            arch: None,
        };
        let r = parse_releases_for(&arr, env, "0.5.13");
        assert!(r.stable.is_none() && r.test.is_none());
    }

    /// browser_download_url が欠けていても命名規則から URL を復元する
    #[test]
    fn test_download_url_recovered_when_missing() {
        let arr = vec![serde_json::json!({
            "tag_name": "v0.6.0",
            "prerelease": false,
            "html_url": "",
            "assets": [{ "name": "tako-v0.6.0-macos-arm64.zip" }],
        })];
        let r = parse_releases_for(&arr, MAC, "0.5.13");
        assert_eq!(
            r.stable.unwrap().download_url.as_deref(),
            Some("https://github.com/takushio2525/tako/releases/download/v0.6.0/tako-v0.6.0-macos-arm64.zip")
        );
    }

    /// assets キーが無い（旧形式・取得漏れ）リリースは更新候補にしない
    #[test]
    fn test_release_without_assets_is_skipped() {
        let arr = vec![serde_json::json!({
            "tag_name": "v0.6.0", "prerelease": false, "html_url": "",
        })];
        assert!(parse_releases_for(&arr, MAC, "0.5.13").stable.is_none());
    }

    // --- #616: 更新通知カードのキー（バージョン単位の再表示抑止） ---

    fn updates_of(stable: Option<&str>, test: Option<&str>) -> ChannelUpdates {
        let info = |v: &str, ch: Channel| UpdateInfo {
            version: v.into(),
            channel: ch,
            html_url: String::new(),
            download_url: None,
            asset_name: None,
            notes: None,
            asset_size: None,
            asset_digest: None,
        };
        ChannelUpdates {
            stable: stable.map(|v| info(v, Channel::Stable)),
            test: test.map(|v| info(v, Channel::Test)),
            rate_limit_note: None,
        }
    }

    #[test]
    fn test_card_key_covers_both_channels() {
        assert_eq!(card_key(&updates_of(None, None)), None);
        assert_eq!(
            card_key(&updates_of(Some("0.6.1"), None)).as_deref(),
            Some("stable:0.6.1")
        );
        assert_eq!(
            card_key(&updates_of(None, Some("0.7.0-test.1"))).as_deref(),
            Some("test:0.7.0-test.1")
        );
        assert_eq!(
            card_key(&updates_of(Some("0.6.1"), Some("0.7.0-test.1"))).as_deref(),
            Some("stable:0.6.1 test:0.7.0-test.1")
        );
    }

    #[test]
    fn test_card_hidden_only_for_the_dismissed_version() {
        let u = updates_of(Some("0.6.1"), None);
        let key = card_key(&u).unwrap();
        // 未操作なら出る / 閉じた本人のキーでだけ抑止される
        assert!(card_should_show(&u, None));
        assert!(!card_should_show(&u, Some(&key)));
        // 新しいバージョンを検知したら出直す（しつこくはしないが、黙りもしない）
        let newer = updates_of(Some("0.6.2"), None);
        assert!(card_should_show(&newer, Some(&key)));
        // 片方だけ増えた場合も出直す
        let plus_test = updates_of(Some("0.6.1"), Some("0.7.0-test.1"));
        assert!(card_should_show(&plus_test, Some(&key)));
        // 更新が無ければ何があっても出さない
        assert!(!card_should_show(&updates_of(None, None), None));
    }

    /// リリースノートは /releases の応答から拾う（追加リクエスト無し。#616）
    #[test]
    fn test_release_notes_captured_and_trimmed() {
        let mut r = release("v99.0.0", false, &["tako-v99.0.0-macos-arm64.zip"]);
        r["body"] = serde_json::json!("\n## 変更点\n- 何か\n");
        let info = parse_releases_for(&[r], MAC, "0.5.13").stable.unwrap();
        assert_eq!(info.notes.as_deref(), Some("## 変更点\n- 何か"));

        // body が無い / 空白のみなら None（空欄を「ノートあり」と見せない）
        let mut empty = release("v99.0.0", false, &["tako-v99.0.0-macos-arm64.zip"]);
        empty["body"] = serde_json::json!("   \n ");
        assert!(parse_releases_for(&[empty], MAC, "0.5.13")
            .stable
            .unwrap()
            .notes
            .is_none());
        assert!(parse_releases_for(
            &[release("v99.0.0", false, &["tako-v99.0.0-macos-arm64.zip"])],
            MAC,
            "0.5.13"
        )
        .stable
        .unwrap()
        .notes
        .is_none());
    }

    #[test]
    fn test_gh_auth_token_does_not_panic() {
        // gh がなくても None を返すだけで panic しない
        let _ = gh_auth_token();
    }

    #[test]
    fn test_channel_updates_default_has_no_rate_note() {
        let u = ChannelUpdates::default();
        assert!(u.rate_limit_note.is_none());
    }

    #[test]
    fn test_check_channel_uses_all_channels() {
        // check_channel が check_all_channels 経由であることの型レベル確認
        // 実際の API 呼び出しはここではしないが、関数が存在し呼べることを確認
        let _ = std::panic::catch_unwind(|| {
            // ネットワーク不達なら Network エラーが返る（panic しない）
            let _ = check_channel(Channel::Stable);
        });
    }

    // --- #2434: Windows の適用経路 ---

    /// asset に `size` / `digest` まで載ったリリース（GitHub API の実際の形）
    fn release_with_digest(tag: &str, name: &str, size: u64, digest: &str) -> serde_json::Value {
        serde_json::json!({
            "tag_name": tag,
            "prerelease": false,
            "html_url": format!("https://github.com/{OWNER_REPO}/releases/tag/{tag}"),
            "assets": [{
                "name": name,
                "size": size,
                "digest": digest,
                "browser_download_url":
                    format!("https://github.com/{OWNER_REPO}/releases/download/{tag}/{name}"),
            }],
        })
    }

    #[test]
    fn windowsの更新候補は配布元の大きさとsha256を持つ() {
        let digest = format!("sha256:{}", "ab".repeat(32));
        let releases = vec![release_with_digest(
            "v99.0.0",
            "tako-v99.0.0-windows-x86_64.exe",
            24_950_562,
            &digest,
        )];
        let stable = parse_releases_for(&releases, WIN, "0.8.39").stable.unwrap();
        assert_eq!(
            stable.asset_name.as_deref(),
            Some("tako-v99.0.0-windows-x86_64.exe")
        );
        assert_eq!(stable.asset_size, Some(24_950_562));
        assert_eq!(stable.asset_digest.as_deref(), Some(digest.as_str()));
        // 古い fixture（size / digest 無し）でも候補にはなる（検査は適用の時点で断る）
        let bare = vec![release(
            "v99.0.0",
            false,
            &["tako-v99.0.0-windows-x86_64.exe"],
        )];
        let stable = parse_releases_for(&bare, WIN, "0.8.39").stable.unwrap();
        assert_eq!((stable.asset_size, stable.asset_digest), (None, None));
    }

    #[test]
    fn 同じ版のwindowsインストーラーは更新候補にしない() {
        let digest = format!("sha256:{}", "ab".repeat(32));
        let releases = vec![release_with_digest(
            "v0.8.39",
            "tako-v0.8.39-windows-x86_64.exe",
            1,
            &digest,
        )];
        let updates = parse_releases_for(&releases, WIN, "0.8.39");
        assert!(updates.stable.is_none() && updates.test.is_none());
    }

    #[test]
    fn windowsの配布系統はmacosの経路へ入らない() {
        // apply: インストーラーで入れた tako はインストーラー、ポータブル版は断る
        assert_eq!(
            apply_route(InstallMethod::WindowsInstaller),
            ApplyRoute::WindowsInstaller
        );
        assert_eq!(
            apply_route(InstallMethod::WindowsPortable),
            ApplyRoute::Refuse(InstallMethod::WindowsPortable)
        );
        // apply-zip: Windows には zip で .app を差し替える経路が無い
        for method in [
            InstallMethod::WindowsInstaller,
            InstallMethod::WindowsPortable,
        ] {
            assert_eq!(zip_route(method), ApplyRoute::Refuse(method));
            assert!(!matches!(
                apply_route(method),
                ApplyRoute::MacZip | ApplyRoute::Homebrew
            ));
        }
        // macOS の経路は従来どおり
        assert_eq!(apply_route(InstallMethod::Homebrew), ApplyRoute::Homebrew);
        assert_eq!(apply_route(InstallMethod::Zip), ApplyRoute::MacZip);
        assert_eq!(apply_route(InstallMethod::BrokenBrew), ApplyRoute::MacZip);
        for method in [
            InstallMethod::Homebrew,
            InstallMethod::Zip,
            InstallMethod::BrokenBrew,
        ] {
            assert_eq!(zip_route(method), ApplyRoute::MacZip);
        }
        assert_eq!(InstallMethod::WindowsInstaller.label(), "windows-installer");
        assert_eq!(InstallMethod::WindowsPortable.label(), "windows-portable");
    }

    fn windows_info(url: &str, size: Option<u64>, digest: Option<&str>) -> UpdateInfo {
        UpdateInfo {
            version: "99.0.0".into(),
            channel: Channel::Stable,
            html_url: format!("https://github.com/{OWNER_REPO}/releases/tag/v99.0.0"),
            download_url: Some(url.into()),
            asset_name: Some("tako-v99.0.0-windows-x86_64.exe".into()),
            notes: None,
            asset_size: size,
            asset_digest: digest.map(str::to_string),
        }
    }

    #[test]
    fn windowsの適用は取得元と検査の材料が揃わなければ取りに行かずに断る() {
        let good =
            format!("https://github.com/{OWNER_REPO}/releases/download/v99.0.0/tako-v99.0.0-windows-x86_64.exe");
        let digest = format!("sha256:{}", "ab".repeat(32));
        // 取得元が違う
        let err = run_route(
            ApplyRoute::WindowsInstaller,
            &windows_info(
                "https://example.com/tako-v99.0.0-windows-x86_64.exe",
                Some(1),
                Some(&digest),
            ),
        )
        .unwrap_err()
        .text_in(Lang::Ja);
        assert!(err.contains("取得元"), "{err}");
        assert!(err.contains("今の版のまま使えます"), "{err}");
        assert!(
            err.contains("/releases/tag/v99.0.0"),
            "リリースページへ案内する: {err}"
        );
        // 配布元が sha256 を示していない
        let err = run_route(
            ApplyRoute::WindowsInstaller,
            &windows_info(&good, Some(1), None),
        )
        .unwrap_err()
        .text_in(Lang::Ja);
        assert!(err.contains("sha256"), "{err}");
        assert!(err.contains("今の版のまま使えます"), "{err}");
        // ポータブル版
        let err = run_route(
            ApplyRoute::Refuse(InstallMethod::WindowsPortable),
            &windows_info(&good, Some(1), Some(&digest)),
        )
        .unwrap_err()
        .text_in(Lang::Ja);
        assert!(err.contains("ポータブル版"), "{err}");
        // Windows での apply-zip
        let err = run_route(
            ApplyRoute::Refuse(InstallMethod::WindowsInstaller),
            &windows_info(&good, Some(1), Some(&digest)),
        )
        .unwrap_err()
        .text_in(Lang::Ja);
        assert!(err.contains("tako update apply"), "{err}");
    }

    #[test]
    fn 起動し直しに失敗したときの文面はwindowsでは未適用を言う() {
        let installer = Restart::RunInstaller(installer_update::PreparedInstaller {
            path: PathBuf::from("setup.exe"),
            log_path: PathBuf::from("setup.log"),
            size: 1,
            sha256: String::new(),
        });
        let mac = Restart::OpenBundle.failed_text("x");
        let win = installer.failed_text("x");
        assert_ne!(mac, win);
        assert!(
            win.contains("更新していません") || win.contains("nothing was updated"),
            "{win}"
        );
    }

    // --- #2365: 更新の口の断り・結果の文は表示言語に従う ---

    fn has_japanese(s: &str) -> Option<char> {
        s.chars()
            .find(|c| matches!(*c as u32, 0x3000..=0x30FF | 0x4E00..=0x9FFF | 0xFF00..=0xFFEF))
    }

    /// 通し番号（網羅 match = バリアントを足すと見本の表を足すまでここが E0004 で落ちる）
    fn refusal_index(r: &UpdateRefusal) -> usize {
        match r {
            UpdateRefusal::UnknownChannel(_) => 0,
            UpdateRefusal::CheckFailed(_) => 1,
            UpdateRefusal::NoNewVersion(_) => 2,
            UpdateRefusal::PortableNotUpdatable { .. } => 3,
            UpdateRefusal::NoZipRouteOnWindows { .. } => 4,
            UpdateRefusal::MethodCannotUpdate(_) => 5,
            UpdateRefusal::InstallerRefused { .. } => 6,
            UpdateRefusal::NoWindowsInstaller { .. } => 7,
            UpdateRefusal::BrewNotRun(_) => 8,
            UpdateRefusal::BrewUpgradeFailed { .. } => 9,
            UpdateRefusal::NoZipAsset => 10,
            UpdateRefusal::TempDirFailed(_) => 11,
            UpdateRefusal::DownloadFailed(_) => 12,
            UpdateRefusal::ZipCreateFailed(_) => 13,
            UpdateRefusal::DownloadWriteFailed(_) => 14,
            UpdateRefusal::DittoNotRun(_) => 15,
            UpdateRefusal::UnzipFailed(_) => 16,
            UpdateRefusal::NoAppInZip => 17,
            UpdateRefusal::BundleReplace(_) => 18,
            UpdateRefusal::RepairNotNeeded(_) => 19,
            UpdateRefusal::BrewInstallFailed(_) => 20,
            UpdateRefusal::NoAppBundle => 21,
            UpdateRefusal::RestartFailed(_) => 22,
            UpdateRefusal::Installer(_) => 23,
            UpdateRefusal::InstallerNotLaunched(_) => 24,
            UpdateRefusal::ApplyInProgress => 25,
            UpdateRefusal::DownloadConnectTimedOut { .. } => 26,
            UpdateRefusal::DownloadStalled { .. } => 27,
            UpdateRefusal::RepairUnconfirmed(_) => 28,
            UpdateRefusal::HandOverLost => 29,
            UpdateRefusal::VerificationGate(MachineGateBlock::BundleOutsideTemp { .. }) => 30,
            UpdateRefusal::VerificationGate(MachineGateBlock::BrewOutsideTemp {
                brew: Some(_),
                ..
            }) => 31,
            UpdateRefusal::VerificationGate(MachineGateBlock::BrewOutsideTemp {
                brew: None,
                ..
            }) => 32,
            UpdateRefusal::VerificationGate(MachineGateBlock::Installer) => 33,
        }
    }
    const REFUSAL_VARIANTS: usize = 34;

    fn note_index(n: &UpdateNote) -> usize {
        match n {
            UpdateNote::HomebrewDone => 0,
            UpdateNote::AlreadyLatest => 1,
            UpdateNote::ZipDone { .. } => 2,
            UpdateNote::InstallerReady { .. } => 3,
            UpdateNote::Repaired => 4,
        }
    }
    const NOTE_VARIANTS: usize = 5;

    fn installer_error_index(e: &installer_update::InstallerError) -> usize {
        use installer_update::InstallerError as I;
        match e {
            I::Origin(_) => 0,
            I::Unverifiable => 1,
            I::Network(_) => 2,
            I::Http(_) => 3,
            I::Size { .. } => 4,
            I::Digest => 5,
            I::NotExecutable => 6,
            I::Io(_) => 7,
            I::Launch(_) => 8,
            I::NotInstalled => 9,
            I::ConnectTimedOut { .. } => 10,
            I::Stalled { .. } => 11,
        }
    }
    const INSTALLER_ERROR_VARIANTS: usize = 12;

    const PAGE: &str = "https://github.com/takushio2525/tako/releases/tag/v99.0.0";

    /// 見本と #2365 より前の日本語（旧実装の `format!` を同じ値で組んだ文）
    fn installer_error_table() -> Vec<(installer_update::InstallerError, &'static str)> {
        use installer_update::InstallerError as I;
        vec![
            (
                I::Origin("https://example.com/x.exe".into()),
                "インストーラーの取得元が tako の GitHub Releases ではないため取りに行かない: https://example.com/x.exe",
            ),
            (
                I::Unverifiable,
                "配布元がインストーラーのサイズか sha256 を示していないため、検査できないので起動しない",
            ),
            (
                I::Network("connection reset".into()),
                "インストーラーのダウンロードに失敗: connection reset",
            ),
            (I::Http(503), "インストーラーのダウンロードに失敗（HTTP 503）"),
            (
                I::Size { got: 10, want: 20 },
                "インストーラーの大きさが配布元の値と合わない（受信 10 バイト / 配布元 20 バイト。途中で切れた可能性がある）",
            ),
            (
                I::Digest,
                "インストーラーの sha256 が配布元の値と合わないので起動しない",
            ),
            (
                I::NotExecutable,
                "受けたファイルが Windows の実行ファイルではないので起動しない",
            ),
            (I::Io("disk full".into()), "インストーラーの保存に失敗: disk full"),
            (
                I::Launch("access denied".into()),
                "インストーラーを起動できない: access denied",
            ),
            (
                I::NotInstalled,
                "この tako はインストーラーで入れた場所から動いていない（ポータブル版・開発ビルド）ため、アプリ内では更新できない。リリースページから同じ形式の配布物を取り直してください",
            ),
            // #3033 で足した断り（#2365 より前の文は無い = いまの日本語を固定する）
            (
                I::ConnectTimedOut { waited_secs: 30 },
                "インストーラーのダウンロードを打ち切った: 配布元へ 30 秒以内に接続できなかった。回線を確かめてから、もう一度更新してください",
            ),
            (
                I::Stalled { waited_secs: 60 },
                "インストーラーのダウンロードを打ち切った: 60 秒のあいだ 1 バイトも届かなかった（途中のファイルは消した）。回線を確かめてから、もう一度更新してください",
            ),
        ]
    }

    fn refusal_table() -> Vec<(UpdateRefusal, String)> {
        use installer_update::InstallerError as I;
        use tako_control::platform::os_integration::{Launch, OsIntegrationError};
        use tako_core::platform::bundle_install::{BundleError, SwapCause};
        let net = |c: NetworkCause| UpdateRefusal::CheckFailed(CheckError::Network(c));
        vec![
            (
                UpdateRefusal::UnknownChannel("beta".into()),
                "不明なチャンネル: \"beta\"（stable / test のいずれか）".into(),
            ),
            (
                net(NetworkCause::Transport("io: Connection refused".into())),
                "更新チェックに失敗: ネットワークエラー: io: Connection refused".into(),
            ),
            (
                net(NetworkCause::ReleasesNotFound),
                "更新チェックに失敗: ネットワークエラー: リリースが見つからない（リポジトリ未公開または未リリース）".into(),
            ),
            (
                net(NetworkCause::UnexpectedStatus(502)),
                "更新チェックに失敗: ネットワークエラー: 予期しないステータスコード: 502".into(),
            ),
            (
                UpdateRefusal::CheckFailed(CheckError::Parse(ParseCause::ReadBody("eof".into()))),
                "更新チェックに失敗: レスポンス解析エラー: レスポンス読み取りエラー: eof".into(),
            ),
            (
                UpdateRefusal::CheckFailed(CheckError::Parse(ParseCause::Json("expected value".into()))),
                "更新チェックに失敗: レスポンス解析エラー: JSON パースエラー: expected value".into(),
            ),
            (
                UpdateRefusal::CheckFailed(CheckError::RateLimit { retry_after: None }),
                "更新チェックに失敗: GitHub レート制限中".into(),
            ),
            (
                UpdateRefusal::CheckFailed(CheckError::RateLimit {
                    retry_after: Some(0),
                }),
                "更新チェックに失敗: GitHub レート制限中（リセット: まもなく）".into(),
            ),
            (
                UpdateRefusal::NoNewVersion(Channel::Stable),
                "安定版の新しいバージョンが見つからない（既に最新版です）".into(),
            ),
            (
                UpdateRefusal::NoNewVersion(Channel::Test),
                "テスト版の新しいバージョンが見つからない（既に最新版です）".into(),
            ),
            (
                UpdateRefusal::PortableNotUpdatable {
                    release_page: PAGE.into(),
                },
                format!(
                    "{}（リリースページ: {PAGE}）",
                    installer_error_table()[9].1
                ),
            ),
            (
                UpdateRefusal::NoZipRouteOnWindows {
                    release_page: PAGE.into(),
                },
                format!(
                    "Windows には zip で差し替える経路が無い（zip は macOS の .app 用）。`tako update apply` でインストーラーから更新してください（リリースページ: {PAGE}）"
                ),
            ),
            (
                UpdateRefusal::MethodCannotUpdate(InstallMethod::Zip),
                "配布系統 zip では更新できない".into(),
            ),
            (
                UpdateRefusal::InstallerRefused {
                    error: I::Digest,
                    release_page: PAGE.into(),
                },
                format!(
                    "インストーラーの sha256 が配布元の値と合わないので起動しない。今の版のまま使えます（手動で入れるならリリースページ: {PAGE}）"
                ),
            ),
            (
                UpdateRefusal::NoWindowsInstaller {
                    release_page: PAGE.into(),
                },
                format!("このリリースに Windows のインストーラーが見つからない（リリースページ: {PAGE}）"),
            ),
            (
                UpdateRefusal::BrewNotRun("No such file or directory (os error 2)".into()),
                "brew の実行に失敗: No such file or directory (os error 2)".into(),
            ),
            (
                UpdateRefusal::BrewUpgradeFailed {
                    stderr: "Error: boom".into(),
                    zip_fallback: true,
                },
                "brew upgrade が失敗: Error: boom\n[zip-fallback-available] brew 更新に失敗しました。`tako update apply-zip` で zip 経由の更新が可能です".into(),
            ),
            (
                UpdateRefusal::BrewUpgradeFailed {
                    stderr: "Error: boom".into(),
                    zip_fallback: false,
                },
                "brew upgrade が失敗: Error: boom".into(),
            ),
            (
                UpdateRefusal::NoZipAsset,
                "ダウンロード用 ZIP アセットが見つかりません".into(),
            ),
            (
                UpdateRefusal::TempDirFailed("Permission denied (os error 13)".into()),
                "一時ディレクトリの作成に失敗: Permission denied (os error 13)".into(),
            ),
            (
                UpdateRefusal::DownloadFailed("http status: 404".into()),
                "ダウンロードに失敗: http status: 404".into(),
            ),
            (
                UpdateRefusal::ZipCreateFailed("Permission denied (os error 13)".into()),
                "ZIP ファイルの作成に失敗: Permission denied (os error 13)".into(),
            ),
            (
                UpdateRefusal::DownloadWriteFailed("No space left on device (os error 28)".into()),
                "ダウンロードの書き込みに失敗: No space left on device (os error 28)".into(),
            ),
            (
                UpdateRefusal::DittoNotRun("No such file or directory (os error 2)".into()),
                "ditto による展開に失敗: No such file or directory (os error 2)".into(),
            ),
            (
                UpdateRefusal::UnzipFailed("ditto: Couldn't read PKZip signature".into()),
                "ZIP の展開に失敗: ditto: Couldn't read PKZip signature".into(),
            ),
            (
                UpdateRefusal::NoAppInZip,
                "展開した ZIP に tako.app が見つかりません".into(),
            ),
            (
                UpdateRefusal::BundleReplace(BundleError::SwapFailed {
                    dest: "/Applications/tako.app".into(),
                    cause: SwapCause::Os("Operation not permitted (os error 1)".into()),
                }),
                "/Applications/tako.app の入れ替えに失敗: Operation not permitted (os error 1)\
                 （/Applications/tako.app は変更していません）"
                    .into(),
            ),
            (
                UpdateRefusal::RepairNotNeeded(InstallMethod::Homebrew),
                "現在の配布系統は homebrew のため修復は不要です".into(),
            ),
            (
                UpdateRefusal::BrewInstallFailed("Error: boom".into()),
                "brew install --force が失敗: Error: boom".into(),
            ),
            (
                UpdateRefusal::NoAppBundle,
                ".app バンドルのパスが特定できない（CLI 単体実行？）".into(),
            ),
            (
                UpdateRefusal::RestartFailed(OsIntegrationError::Spawn {
                    what: Launch::NewInstance,
                    error: "No such file or directory (os error 2)".into(),
                }),
                "再起動に失敗: アプリを起動できない: No such file or directory (os error 2)".into(),
            ),
            (
                UpdateRefusal::Installer(I::Launch("not found".into())),
                "インストーラーを起動できない: not found".into(),
            ),
            (
                UpdateRefusal::InstallerNotLaunched(I::Launch("access denied".into())),
                "インストーラーを起動できない: access denied。今の版のまま使えます".into(),
            ),
            // #3023 で足した断り（#2365 より前の文は無い = いまの日本語を固定する）
            (
                UpdateRefusal::ApplyInProgress,
                "別の更新（apply / apply-zip / repair）が進行中です。終わってからもう一度実行してください"
                    .into(),
            ),
            (
                UpdateRefusal::DownloadConnectTimedOut { waited_secs: 30 },
                "ダウンロードを打ち切りました: 配布元へ 30 秒以内に接続できなかった。\
                 回線を確かめてから、もう一度実行してください"
                    .into(),
            ),
            (
                UpdateRefusal::DownloadStalled { waited_secs: 60 },
                "ダウンロードを打ち切りました: 60 秒のあいだ 1 バイトも届かなかった\
                 （途中のファイルは消しました）。回線を確かめてから、もう一度実行してください"
                    .into(),
            ),
            (
                UpdateRefusal::RepairUnconfirmed(UpdateProbeTimeout::Brew {
                    command: "brew --version".into(),
                    waited_secs: 10,
                }),
                "配布系統を確かめられなかったので修復していません（`brew --version` が 10 秒以内に\
                 応答しなかった）。`brew doctor` で brew を確かめてから `tako update repair` をもう一度実行してください"
                    .into(),
            ),
            (
                UpdateRefusal::HandOverLost,
                "インストーラーへの引き渡しの中身を読めない（内部の食い違い）。何も上書きしていないので今の版のまま使えます"
                    .into(),
            ),
            // #3036 で足した断り（#2365 より前の文は無い = いまの日本語を固定する）
            (
                UpdateRefusal::VerificationGate(MachineGateBlock::BundleOutsideTemp {
                    dest: "/Applications/tako.app".into(),
                }),
                "検証用の起動（TAKO_ISOLATED / セルフテスト / テスト）なので、一時ディレクトリの外の差し替え先\
                 （/Applications/tako.app）は差し替えません（何も取得・上書きしていません）。差し替えを確かめるなら、\
                 TAKO_3023_APP_INSTALL_PATH で一時ディレクトリの中の偽の tako.app を指して起こした tako で、\
                 もう一度実行してください"
                    .into(),
            ),
            (
                UpdateRefusal::VerificationGate(MachineGateBlock::BrewOutsideTemp {
                    op: BrewApply::Repair,
                    brew: Some("/opt/homebrew/bin/brew".into()),
                }),
                "検証用の起動（TAKO_ISOLATED / セルフテスト / テスト）なので、本物の Homebrew へ \
                 `brew install --cask takushio2525/tako/tako --force` を打ちません（起こす brew の \
                 /opt/homebrew/bin/brew が一時ディレクトリの外）。確かめるなら、一時ディレクトリの中の偽の brew を \
                 PATH の先頭に置いて起こした tako で、もう一度実行してください"
                    .into(),
            ),
            (
                UpdateRefusal::VerificationGate(MachineGateBlock::BrewOutsideTemp {
                    op: BrewApply::Upgrade,
                    brew: None,
                }),
                "検証用の起動（TAKO_ISOLATED / セルフテスト / テスト）なので、本物の Homebrew へ \
                 `brew upgrade --cask takushio2525/tako/tako` を打ちません（PATH に brew が無い）。確かめるなら、\
                 一時ディレクトリの中の偽の brew を PATH の先頭に置いて起こした tako で、もう一度実行してください"
                    .into(),
            ),
            (
                UpdateRefusal::VerificationGate(MachineGateBlock::Installer),
                "検証用の起動（TAKO_ISOLATED / セルフテスト / テスト）なので、Windows のインストーラーは\
                 取得も起動もしません（入っている tako を入れ替えるため。今の版のまま使えます）。インストーラーでの\
                 更新は、検証用でない起動の tako で確かめてください"
                    .into(),
            ),
        ]
    }

    fn note_table() -> Vec<(UpdateNote, String)> {
        vec![
            (UpdateNote::HomebrewDone, "Homebrew で更新完了".into()),
            (UpdateNote::AlreadyLatest, "既に最新版です".into()),
            (
                UpdateNote::ZipDone {
                    strategy: "contents-swap",
                    pin_may_drop: false,
                },
                "ZIP で更新完了（差し替え: contents-swap）".into(),
            ),
            (
                UpdateNote::ZipDone {
                    strategy: "fresh",
                    pin_may_drop: true,
                },
                "ZIP で更新完了（差し替え: fresh。この環境ではアトミックな入れ替えが使えないため、Dock のピン留めが外れることがあります）".into(),
            ),
            (
                UpdateNote::InstallerReady {
                    version: "99.0.0".into(),
                },
                "インストーラーで更新（v99.0.0 の sha256 が配布元と一致。tako を終了して入れ替え、終わったら起動し直します）".into(),
            ),
            (
                UpdateNote::Repaired,
                "brew の cask 台帳を再締結しました。以後 brew upgrade で更新できます".into(),
            ),
        ]
    }

    /// 1 行の検査: 日本語が旧文とバイト一致・英語に日本語が無い・英語が空でも日本語と同じでもない
    /// （中身をそのまま出すもの = 文字列を持つだけのバリアントは日英が同じでよい）
    fn check_row(what: &str, ja: &str, en: &str, old: &str, failures: &mut Vec<String>) {
        if ja != old {
            failures.push(format!(
                "{what} の日本語が #2365 より前と違う\n  want: {old}\n  got:  {ja}"
            ));
        }
        if let Some(c) = has_japanese(en) {
            failures.push(format!("{what} の英語に日本語（{c}）が混ざる: {en}"));
        }
        if en.trim().is_empty() || ja == en {
            failures.push(format!(
                "{what} の英語が空か日本語と同じ（英語の書き忘れ）: {en}"
            ));
        }
    }

    #[test]
    fn 更新の口の断りは全バリアントが日英を持ち日本語は2365より前と一致() {
        let mut failures = Vec::new();
        let refusals = refusal_table();
        let mut seen = [false; REFUSAL_VARIANTS];
        for (r, old) in &refusals {
            seen[refusal_index(r)] = true;
            check_row(
                &format!("{r:?}"),
                &r.text_in(Lang::Ja),
                &r.text_in(Lang::En),
                old,
                &mut failures,
            );
            // 「見つからない」の読み（リモートの 404 寄せ）は日英でそろう
            let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
            if tako_control::DispatchError::says_not_found(&ja)
                != tako_control::DispatchError::says_not_found(&en)
            {
                failures.push(format!(
                    "{r:?}: 見つからないの読みが日英で違う\n  ja: {ja}\n  en: {en}"
                ));
            }
            // zip へ切り替える印は日英で同じ（GUI と AI が読む）
            if ja.contains(ZIP_FALLBACK_MARK) != en.contains(ZIP_FALLBACK_MARK) {
                failures.push(format!("{r:?}: {ZIP_FALLBACK_MARK} の有無が日英で違う"));
            }
        }
        for (i, hit) in seen.iter().enumerate() {
            if !hit {
                failures.push(format!(
                    "UpdateRefusal の見本に無いバリアント（通し番号）: {i}"
                ));
            }
        }
        let mut seen = [false; NOTE_VARIANTS];
        for (n, old) in note_table() {
            seen[note_index(&n)] = true;
            check_row(
                &format!("{n:?}"),
                &n.text_in(Lang::Ja),
                &n.text_in(Lang::En),
                &old,
                &mut failures,
            );
        }
        for (i, hit) in seen.iter().enumerate() {
            if !hit {
                failures.push(format!(
                    "UpdateNote の見本に無いバリアント（通し番号）: {i}"
                ));
            }
        }
        let mut seen = [false; INSTALLER_ERROR_VARIANTS];
        for (e, old) in installer_error_table() {
            seen[installer_error_index(&e)] = true;
            check_row(
                &format!("{e:?}"),
                &e.text_in(Lang::Ja),
                &e.text_in(Lang::En),
                old,
                &mut failures,
            );
        }
        for (i, hit) in seen.iter().enumerate() {
            if !hit {
                failures.push(format!(
                    "InstallerError の見本に無いバリアント（通し番号）: {i}"
                ));
            }
        }
        // 制限中の注記（update check の応答と通知カード）
        for (retry, old) in [
            (None, "GitHub API 制限中（キャッシュ表示）"),
            (
                Some(0),
                "GitHub API 制限中（キャッシュ表示・リセット: まもなく）",
            ),
        ] {
            check_row(
                &format!("rate_limit_note({retry:?})"),
                &rate_limit_note_in(retry, Lang::Ja),
                &rate_limit_note_in(retry, Lang::En),
                old,
                &mut failures,
            );
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// 応答の `error.message`（update check）も中身と同じ言語
    #[test]
    fn 更新の確認の失敗の応答は中身も表示言語() {
        let e = CheckError::Network(NetworkCause::ReleasesNotFound);
        let en = e.to_json_in(Lang::En);
        assert_eq!(en["type"], "network");
        assert!(
            has_japanese(en["message"].as_str().unwrap()).is_none(),
            "{en}"
        );
        assert_eq!(
            e.to_json_in(Lang::Ja)["message"],
            "リリースが見つからない（リポジトリ未公開または未リリース）"
        );
        let limited = CheckError::RateLimit {
            retry_after: Some(0),
        };
        assert_eq!(
            limited.to_json_in(Lang::En)["message"],
            "GitHub rate limit reached (resets soon)"
        );
    }

    // ===== #3018: 更新確認の外部の待ちの上限 =====

    /// #3018: 打ち切りの文は全バリアントが日英を持ち、待った秒数と次の一手を言う。パスは含めない（#927）
    #[test]
    fn issue3018_打ち切りの文は日英で理由と次の一手を言う() {
        let brew = UpdateProbeTimeout::Brew {
            command: "brew list --cask takushio2525/tako/tako".into(),
            waited_secs: 10,
        };
        let gh = UpdateProbeTimeout::Gh {
            command: "gh auth token".into(),
            waited_secs: 7,
        };
        for (t, secs, next) in [(&brew, "10", "brew doctor"), (&gh, "7", "gh auth status")] {
            let (ja, en) = (t.text_in(Lang::Ja), t.text_in(Lang::En));
            assert_ne!(ja, en, "{t:?}");
            assert!(has_japanese(&ja).is_some(), "{t:?}: {ja}");
            assert!(has_japanese(&en).is_none(), "{t:?}: {en}");
            for text in [&ja, &en] {
                assert!(text.contains(secs), "{t:?}: 秒数が無い: {text}");
                assert!(text.contains(next), "{t:?}: 次の一手が無い: {text}");
                assert!(
                    !text.contains('/') || text.contains("takushio2525/tako/tako"),
                    "{text}"
                );
            }
            let json = t.to_json_in(Lang::En);
            assert_eq!(json["message"], en);
            assert_eq!(json["waited_secs"].as_u64(), secs.parse::<u64>().ok());
        }
        assert_eq!(brew.to_json_in(Lang::Ja)["probe"], "brew");
        assert_eq!(gh.to_json_in(Lang::Ja)["probe"], "gh");
        assert_eq!(gh.to_json_in(Lang::Ja)["command"], "gh auth token");

        let e = CheckError::Network(NetworkCause::TimedOut { waited_secs: 20 });
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        assert!(
            ja.starts_with("ネットワークエラー: GitHub が 20 秒以内に"),
            "{ja}"
        );
        assert!(
            en.starts_with("network error: GitHub did not respond within 20 s"),
            "{en}"
        );
        assert!(has_japanese(&en).is_none(), "{en}");
        let json = e.to_json_in(Lang::Ja);
        assert_eq!(json["type"], "network");
        assert_eq!(json["timed_out"], true);
        assert_eq!(json["waited_secs"], 20);
        // 打ち切り以外の形は修正前と同じ（印を足さない）
        let other = CheckError::Network(NetworkCause::ReleasesNotFound).to_json_in(Lang::Ja);
        assert!(other.get("timed_out").is_none(), "{other}");
        assert!(other.get("waited_secs").is_none(), "{other}");
    }

    /// 答えない（受けるだけで何も返さない）・答える偽の GitHub API を立てる（#3018）。
    /// `body` が `None` なら返さずに持ち続ける（長くても [`HOLD_LIMIT`]。過ぎたら接続を畳む）
    fn issue3018_fake_api(body: Option<&'static str>) -> (String, std::sync::mpsc::Sender<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/releases", listener.local_addr().unwrap());
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                match body {
                    Some(body) => {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                             content-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        );
                    }
                    // 答えずに持ち続ける（テストが終わるまで。長くても HOLD_LIMIT で畳んで次の接続へ）
                    None => match stopped.recv_timeout(HOLD_LIMIT) {
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        _ => return,
                    },
                }
            }
        });
        (url, stop)
    }

    /// #3018: GitHub API が答えないとき、更新の確認は上限（検証の上書き 1 秒）で打ち切って理由つきで返る。
    /// 修正前は上限を設定しておらず、返らなかった。上限で返ったことは理由で見る（所要は測らない。#3167）:
    /// 上限が効かない形なら API が先に畳み（[`HOLD_LIMIT`]）、打ち切りではなく切断で返る
    #[test]
    fn issue3018_github_apiが答えなければ上限で打ち切る() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue3018_github_apiが答えなければ上限で打ち切る) {
            return;
        }
        let (url, _hold) = issue3018_fake_api(None);
        std::env::set_var(RELEASES_URL_OVERRIDE_ENV, &url);
        std::env::set_var(TIMEOUT_OVERRIDE_ENV, "1");
        std::env::remove_var(tako_control::dispatch::ISSUE3018_LEGACY_ENV);
        assert_eq!(update_http_timeout(), Duration::from_secs(1));
        let json = update_check_json(None);
        assert_eq!(json["available"], false, "{json}");
        assert_eq!(json["error"]["type"], "network", "{json}");
        assert_eq!(json["error"]["timed_out"], true, "{json}");
        assert_eq!(json["error"]["waited_secs"], 1, "{json}");
        assert!(
            json["error_message"].as_str().unwrap().contains('1'),
            "{json}"
        );
        // チャンネル指定も同じ打ち切り（応答の `channel` は修正前と同じ）
        let json = update_check_json(Some("test"));
        assert_eq!(json["channel"], "test", "{json}");
        assert_eq!(json["error"]["timed_out"], true, "{json}");
        // テストプロセスは gh を起こさない（#1261 の門番）= 打ち切りの印は gh の分を持たない
        assert!(json.get("probe_timeout").is_none(), "{json}");
    }

    /// #3018: 答える偽の GitHub API に対して、応答の形は修正前と同じ（リリースが無ければ更新なし）
    #[test]
    fn issue3018_github_apiが答えれば応答の形は修正前と同じ() {
        if tako_core::run_alone!(issue3018_github_apiが答えれば応答の形は修正前と同じ)
        {
            return;
        }
        let (url, _hold) = issue3018_fake_api(Some("[]"));
        std::env::set_var(RELEASES_URL_OVERRIDE_ENV, &url);
        std::env::remove_var(TIMEOUT_OVERRIDE_ENV);
        std::env::remove_var(tako_control::dispatch::ISSUE3018_LEGACY_ENV);
        assert_eq!(
            update_check_json(None),
            serde_json::json!({ "available": false })
        );
        assert_eq!(
            update_check_json(Some("stable")),
            serde_json::json!({ "available": false, "channel": "stable" })
        );
        // 読めないチャンネルは全チャンネル（修正前と同じ）
        assert_eq!(
            update_check_json(Some("beta")),
            serde_json::json!({ "available": false })
        );
    }

    /// #3018: 検証用の上書き（宛先・上限）の既定と、上限は外せないこと（`0` は既定へ）
    #[test]
    fn issue3018_上限の既定と上書き() {
        if tako_core::run_alone!(issue3018_上限の既定と上書き) {
            return;
        }
        std::env::remove_var(TIMEOUT_OVERRIDE_ENV);
        std::env::remove_var(RELEASES_URL_OVERRIDE_ENV);
        assert_eq!(update_probe_timeout(), UPDATE_PROBE_TIMEOUT);
        assert_eq!(update_http_timeout(), UPDATE_HTTP_TIMEOUT);
        assert_eq!(releases_api_url(), RELEASES_API_URL);
        std::env::set_var(TIMEOUT_OVERRIDE_ENV, "0");
        assert_eq!(
            update_probe_timeout(),
            UPDATE_PROBE_TIMEOUT,
            "0 で上限を外せる"
        );
        std::env::set_var(TIMEOUT_OVERRIDE_ENV, "3");
        assert_eq!(update_probe_timeout(), Duration::from_secs(3));
        assert_eq!(update_http_timeout(), Duration::from_secs(3));
    }

    // ===== #3023: 適用系の札・差し替え先の口・ダウンロードの上限・repair の打ち切り =====

    /// #3023: 新しい断りは日英で理由（秒数）と次の一手を言う。repair の打ち切りは「修復は不要」と言わない
    #[test]
    fn issue3023_新しい断りは日英で理由と次の一手を言う() {
        let unconfirmed = UpdateRefusal::RepairUnconfirmed(UpdateProbeTimeout::Brew {
            command: "brew --version".into(),
            waited_secs: 3,
        });
        let (ja, en) = (unconfirmed.text_in(Lang::Ja), unconfirmed.text_in(Lang::En));
        for want in [
            "確かめられなかった",
            "`brew --version`",
            "3 秒",
            "brew doctor",
            "tako update repair",
        ] {
            assert!(ja.contains(want), "{want}: {ja}");
        }
        for want in [
            "could not be confirmed",
            "`brew --version`",
            "3 s",
            "brew doctor",
            "tako update repair",
        ] {
            assert!(en.contains(want), "{want}: {en}");
        }
        assert!(!ja.contains("修復は不要"), "{ja}");
        assert!(!en.contains("no repair is needed"), "{en}");
        // gh の打ち切りでも同じ形（repair が gh を問い合わせることは無いが、網羅で文を持つ）
        let gh = UpdateRefusal::RepairUnconfirmed(UpdateProbeTimeout::Gh {
            command: "gh auth token".into(),
            waited_secs: 4,
        });
        assert!(gh.text_in(Lang::Ja).contains("`gh auth token` が 4 秒"));
        for (r, ja_want, en_want) in [
            (
                UpdateRefusal::DownloadStalled { waited_secs: 7 },
                ["7 秒", "届かなかった"],
                ["7 s", "no data"],
            ),
            (
                UpdateRefusal::DownloadConnectTimedOut { waited_secs: 9 },
                ["9 秒", "接続できなかった"],
                ["9 s", "could not connect"],
            ),
            (
                UpdateRefusal::ApplyInProgress,
                ["進行中", "apply-zip"],
                ["in progress", "apply-zip"],
            ),
            (
                UpdateRefusal::HandOverLost,
                ["何も上書きしていない", "今の版"],
                ["Nothing was", "current version"],
            ),
        ] {
            let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
            for want in ja_want {
                assert!(ja.contains(want), "{r:?}: {want}: {ja}");
            }
            for want in en_want {
                assert!(en.contains(want), "{r:?}: {want}: {en}");
            }
            assert!(has_japanese(&en).is_none(), "{r:?}: {en}");
        }
    }

    /// #3023: 適用・修復は 1 本ずつ。CLI / MCP の適用系（`apply_job`）も GUI の更新画面の口も同じ札で 2 本目を断り、
    /// 断った後・済んだ後は札が返る
    #[test]
    fn issue3023_適用と修復は1本ずつ() {
        // 札はプロセスで 1 つなので、並走する他のテストと取り合わないよう子で走らせる
        if tako_core::run_alone!(issue3023_適用と修復は1本ずつ) {
            return;
        }
        let in_progress = |e: &str| e.contains("進行中") || e.contains("in progress");
        let first = ApplySlot::claim().expect("1 本目は札を取れる");
        assert!(matches!(
            ApplySlot::claim(),
            Err(UpdateRefusal::ApplyInProgress)
        ));
        for kind in [
            tako_control::UpdateApplyKind::Apply,
            tako_control::UpdateApplyKind::ApplyZip,
            tako_control::UpdateApplyKind::Repair,
        ] {
            match apply_job(kind, None) {
                tako_control::UpdateApplied::Done(Err(e)) => {
                    assert!(in_progress(&e), "{kind:?}: {e}")
                }
                _ => panic!("{kind:?}: 札が出ているのに走った"),
            }
        }
        assert!(matches!(
            repair_brew_typed(),
            Err(UpdateRefusal::ApplyInProgress)
        ));
        drop(first);
        // 札を取った repair は断っても札を返す（テストプロセスは brew を起こさない = 判別は zip = 修復は不要で断る）
        match apply_job(tako_control::UpdateApplyKind::Repair, None) {
            tako_control::UpdateApplied::Done(Err(e)) => {
                assert!(e.contains("修復は不要") || e.contains("no repair"), "{e}")
            }
            _ => panic!("テストプロセスの repair が断られない"),
        }
        let again = ApplySlot::claim().expect("断った後も札が返っている");
        drop(again);
        assert!(ApplySlot::claim().is_ok());
    }

    /// #3023: Windows の着地へ運ぶ札は、着地が済むまで持ち越す（その間の 2 本目は断る）
    #[test]
    fn issue3023_着地へ運ぶ札は着地まで持ち越す() {
        if tako_core::run_alone!(issue3023_着地へ運ぶ札は着地まで持ち越す) {
            return;
        }
        let pending = PendingHandOver {
            restart: Restart::OpenBundle,
            slot: ApplySlot::claim().unwrap(),
        };
        let payload: Box<dyn std::any::Any + Send> = Box::new(pending);
        assert!(matches!(
            ApplySlot::claim(),
            Err(UpdateRefusal::ApplyInProgress)
        ));
        let back = payload
            .downcast::<PendingHandOver>()
            .expect("着地は中身を読める");
        assert!(matches!(
            ApplySlot::claim(),
            Err(UpdateRefusal::ApplyInProgress)
        ));
        drop(back);
        assert!(ApplySlot::claim().is_ok(), "着地の後は札が返る");
    }

    /// #3023: 差し替え先の上書きは検証プロセスでだけ効く。判別・診断・差し替えが同じ口を見る
    #[test]
    fn issue3023_差し替え先の口は検証プロセスでだけ効く() {
        if tako_core::run_alone!(issue3023_差し替え先の口は検証プロセスでだけ効く)
        {
            return;
        }
        std::env::remove_var(APP_INSTALL_PATH_OVERRIDE_ENV);
        assert_eq!(app_install_path(), PathBuf::from("/Applications/tako.app"));
        std::env::set_var(APP_INSTALL_PATH_OVERRIDE_ENV, "/tmp/t3023/tako.app");
        // 門が偽（本番の GUI）なら上書きを読まない
        assert_eq!(
            verification_env_in(false, APP_INSTALL_PATH_OVERRIDE_ENV),
            None
        );
        assert_eq!(
            verification_env_in(true, APP_INSTALL_PATH_OVERRIDE_ENV).as_deref(),
            Some("/tmp/t3023/tako.app")
        );
        // テストプロセスは検証プロセス = 上書きが効く
        assert_eq!(app_install_path(), PathBuf::from("/tmp/t3023/tako.app"));
        assert_eq!(
            broken_brew_diagnosis(InstallMethod::BrokenBrew)
                .unwrap()
                .app_path,
            "/tmp/t3023/tako.app"
        );
        // 空白だけの値は上書きしない
        std::env::set_var(APP_INSTALL_PATH_OVERRIDE_ENV, "  ");
        assert_eq!(app_install_path(), PathBuf::from(APP_INSTALL_PATH));
    }

    /// #3023: 本番の GUI と同じ「検証プロセスでない」答え（`TAKO_1253_LEGACY=1` = 門が偽）の子では、上書きの env が
    /// 立っていても本物の置き場と既定の上限を返す（門は `is_verification_process()` の 1 実装を引く）
    #[test]
    fn issue3023_検証プロセスでなければ差し替え先と上限の上書きは効かない() {
        if tako_core::run_alone!(issue3023_検証プロセスでなければ差し替え先と上限の上書きは効かない)
        {
            return;
        }
        std::env::set_var("TAKO_1253_LEGACY", "1");
        std::env::set_var(APP_INSTALL_PATH_OVERRIDE_ENV, "/tmp/t3023/tako.app");
        std::env::set_var(DOWNLOAD_TIMEOUT_OVERRIDE_ENV, "1");
        assert!(
            !tako_core::paths::is_verification_process(),
            "門が偽になっていない（判定が env を書く前に覚えられた）"
        );
        assert_eq!(app_install_path(), PathBuf::from(APP_INSTALL_PATH));
        assert_eq!(
            download_limits(),
            DownloadLimits {
                connect: DOWNLOAD_CONNECT_TIMEOUT,
                idle: DOWNLOAD_IDLE_TIMEOUT,
            }
        );
    }

    /// #3023: 無通信（`RecvBody`）と、それ以外（名前の解決・接続）の打ち切りを分けて言う（待ちを縮める
    /// transport の単体テストは共有の `tako_control::download_limits` 側 = #3033）
    #[test]
    fn issue3023_打ち切りの理由は無通信と接続を分ける() {
        let limits = DownloadLimits {
            connect: Duration::from_secs(30),
            idle: Duration::from_secs(60),
        };
        assert!(matches!(
            timeout_refusal(ureq::Timeout::RecvBody, limits),
            UpdateRefusal::DownloadStalled { waited_secs: 60 }
        ));
        for t in [
            ureq::Timeout::Connect,
            ureq::Timeout::Resolve,
            ureq::Timeout::Global,
        ] {
            assert!(matches!(
                timeout_refusal(t, limits),
                UpdateRefusal::DownloadConnectTimedOut { waited_secs: 30 }
            ));
        }
    }

    /// #3023 の偽の配布元。頭を返して `body` を `chunks` 個に分け `gap` おきに送る。`stall_after` 個を送ったら黙る
    /// （無通信）。`head_stall` なら要求を読んだだけで頭も返さずに黙る。黙ったまま持つのは戻り値の送り手を落とすまで
    /// （長くても [`HOLD_LIMIT`]。過ぎたら接続を畳む）
    fn issue3023_fake_download(
        body: Vec<u8>,
        chunks: usize,
        gap: Duration,
        stall_after: Option<usize>,
        head_stall: bool,
    ) -> (String, std::sync::mpsc::Sender<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/d/tako.zip", listener.local_addr().unwrap());
        let (hold, held) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            if head_stall {
                let _ = held.recv_timeout(HOLD_LIMIT);
                return;
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/zip\r\ncontent-length: {}\r\n\
                 connection: close\r\n\r\n",
                body.len()
            );
            let step = body.len().div_ceil(chunks.max(1)).max(1);
            for (i, part) in body.chunks(step).enumerate() {
                if stall_after == Some(i) {
                    let _ = held.recv_timeout(HOLD_LIMIT);
                    return;
                }
                if stream
                    .write_all(part)
                    .and_then(|()| stream.flush())
                    .is_err()
                {
                    return;
                }
                std::thread::sleep(gap);
            }
        });
        (url, hold)
    }

    /// #3023 の注入の量: 無通信の上限は 4 秒（`TAKO_3023_DOWNLOAD_TIMEOUT_SECS`）、届く本文は 4 個を 1.5 秒おき
    /// = 最後の 1 個は頭から 4.5 秒。どの待ちも上限より 2.5 秒短く、配る側が 2 秒遅れても切れない
    /// （#3158: 0.4 秒おき・上限 1 秒では 0.6 秒の遅れで切れた。#3149 の取得のテストと同じ量）
    const TRICKLE_LIMIT_SECS: &str = "4";
    const TRICKLE_CHUNKS: usize = 4;
    const TRICKLE_GAP: Duration = Duration::from_millis(1500);
    /// 黙った取得の上限の注入（無通信で切るのを待つだけなので短くてよい）
    const STALL_LIMIT_SECS: &str = "1";
    /// 配る側が黙ったまま接続を持つ上限（#3158）。受け手が自分の上限で切らなければここで畳むので、
    /// 上限が効かない形でもテストは返り、理由は打ち切りではなく切断になる
    const HOLD_LIMIT: Duration = Duration::from_secs(10);

    /// #3023: 届き続けている取得は、無通信の上限（注入で 4 秒）より長くかかっても全体の時間では切らない
    #[test]
    fn issue3023_届き続ける取得は全体の時間では切らない() {
        if tako_core::run_alone!(issue3023_届き続ける取得は全体の時間では切らない)
        {
            return;
        }
        std::env::remove_var(tako_control::dispatch::ISSUE3023_LEGACY_ENV);
        std::env::set_var(DOWNLOAD_TIMEOUT_OVERRIDE_ENV, TRICKLE_LIMIT_SECS);
        let body: Vec<u8> = (0..4000u32).map(|i| (i % 251) as u8).collect();
        let (url, _hold) =
            issue3023_fake_download(body.clone(), TRICKLE_CHUNKS, TRICKLE_GAP, None, false);
        let dir = tako_core::test_residue::ScratchDir::new("update-3023-trickle");
        let dest = dir.path().join("tako.zip");
        let started = std::time::Instant::now();
        download_zip(&url, &dest).expect("届き続ける取得が切られた");
        let took = started.elapsed();
        let limit = Duration::from_secs(TRICKLE_LIMIT_SECS.parse().unwrap());
        assert!(took > limit, "配る側が上限より長く配っていない: {took:?}");
        assert_eq!(std::fs::read(&dest).unwrap(), body, "取った中身が違う");
    }

    /// #3023: 本文の途中・応答の頭の前で黙った取得は、無通信の上限（注入で 1 秒）で理由つきで打ち切る。
    /// A/B: `TAKO_3023_LEGACY=1` を付けて走らせると修正前の形（上限なし）で落ちる（配る側が [`HOLD_LIMIT`] で
    /// 畳むまで待ち、打ち切りではなく切断で返る）
    #[test]
    fn issue3023_黙った取得は無通信の上限で打ち切る() {
        if tako_core::run_alone!(issue3023_黙った取得は無通信の上限で打ち切る) {
            return;
        }
        std::env::set_var(DOWNLOAD_TIMEOUT_OVERRIDE_ENV, STALL_LIMIT_SECS);
        let dir = tako_core::test_residue::ScratchDir::new("update-3023-stall");
        // 自分の上限で返ったことは理由で見る（所要は測らない。#3158）: 上限が HOLD_LIMIT より長い・効かない形なら
        // 配る側が先に畳み、DownloadStalled ではなく切断で返る
        for (label, stall_after, head_stall) in
            [("本文の途中", Some(2), false), ("応答の頭の前", None, true)]
        {
            let (url, hold) = issue3023_fake_download(
                vec![7u8; 4000],
                8,
                Duration::from_millis(50),
                stall_after,
                head_stall,
            );
            let dest = dir
                .path()
                .join(format!("tako-{}.zip", u8::from(head_stall)));
            let refusal = download_zip(&url, &dest).expect_err(label);
            assert!(
                matches!(refusal, UpdateRefusal::DownloadStalled { waited_secs: 1 }),
                "{label}: {refusal:?}"
            );
            drop(hold);
        }
    }

    /// #3023: 取得と展開の作業 dir は断り・打ち切りの途中でも消える。A/B（`TAKO_3023_LEGACY=1`）は修正前と同じく残す
    #[test]
    fn issue3023_作業dirは途中で断っても残らない() {
        if tako_core::run_alone!(issue3023_作業dirは途中で断っても残らない) {
            return;
        }
        let dir = tako_core::test_residue::ScratchDir::new("update-3023-staging");
        let staging = dir.path().join("tako-update");
        let make = || {
            std::fs::create_dir_all(&staging).unwrap();
            std::fs::write(staging.join("tako.zip"), b"partial").unwrap();
        };
        std::env::remove_var(tako_control::dispatch::ISSUE3023_LEGACY_ENV);
        make();
        drop(StagingDir::new(&staging));
        assert!(!staging.exists(), "途中のファイルが残った");
        std::env::set_var(tako_control::dispatch::ISSUE3023_LEGACY_ENV, "1");
        make();
        drop(StagingDir::new(&staging));
        assert!(
            staging.join("tako.zip").exists(),
            "A/B は修正前と同じく残す"
        );
    }

    // ===== #3036: 検証プロセスの適用・修復の門 =====

    /// 本物の置き場の見本（テストは本物を作らない・触らない。判定に字面を渡すだけ）
    const REAL_APP: &str = "/Applications/tako.app";
    const REAL_BREW: &str = "/opt/homebrew/bin/brew";
    /// #3036 より前の brew の argv（`update_via_homebrew` / `repair_brew_unlocked` に直書きしていた字面）
    const OLD_UPGRADE_ARGS: [&str; 3] = ["upgrade", "--cask", "takushio2525/tako/tako"];
    const OLD_REPAIR_ARGS: [&str; 4] = ["install", "--cask", "takushio2525/tako/tako", "--force"];

    fn gate_block(r: Result<(), UpdateRefusal>) -> Option<MachineGateBlock> {
        match r {
            Ok(()) => None,
            Err(UpdateRefusal::VerificationGate(block)) => Some(block),
            Err(other) => panic!("門の断りでない: {other:?}"),
        }
    }

    /// 起こすコマンドの実行ファイルと引数（起こさずに読む）
    fn program_and_args(cmd: &std::process::Command) -> (String, Vec<String>) {
        (
            cmd.get_program().to_string_lossy().into_owned(),
            cmd.get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect(),
        )
    }

    /// #3036: 門が開いている（本番の GUI・A/B）ときは、操作と置き場がどうであれ常に通す
    #[test]
    fn issue3036_門は開いていれば常に通す() {
        let dir = tako_core::test_residue::ScratchDir::new("update-3036-open");
        let inside = dir.path().join("tako.app");
        let ops = [
            MachineOp::ReplaceBundle {
                dest: Path::new(REAL_APP),
            },
            MachineOp::ReplaceBundle { dest: &inside },
            MachineOp::ReplaceBundle {
                dest: Path::new("tako.app"),
            },
            MachineOp::Brew {
                op: BrewApply::Upgrade,
                program: REAL_BREW,
            },
            MachineOp::Brew {
                op: BrewApply::Repair,
                program: "brew",
            },
            MachineOp::RunInstaller,
        ];
        for op in ops {
            assert!(machine_gate(false, op).is_ok(), "{op:?}");
        }
    }

    /// #3036: 門が閉じている（検証プロセス）ときに通す理由は操作ごと。差し替え先は一時ディレクトリの中
    /// （一時ディレクトリそのもの・`..` で外へ出る形・相対パスは不可）、brew は一時ディレクトリの中の実体、
    /// インストーラーは通さない
    #[test]
    fn issue3036_検証プロセスは操作ごとの理由が無ければ断る() {
        let dir = tako_core::test_residue::ScratchDir::new("update-3036-closed");
        let bundle =
            |dest: &Path| gate_block(machine_gate(true, MachineOp::ReplaceBundle { dest }));
        // 通る: 一時ディレクトリの中（まだ無い置き場も・在る置き場も）
        assert_eq!(bundle(&dir.path().join("apps/tako.app")), None);
        std::fs::create_dir_all(dir.path().join("made/tako.app")).unwrap();
        assert_eq!(bundle(&dir.path().join("made/tako.app")), None);
        // 断る: 本物の置き場・一時ディレクトリそのもの・`..` で外へ出る・相対パス
        assert_eq!(
            bundle(Path::new(REAL_APP)),
            Some(MachineGateBlock::BundleOutsideTemp {
                dest: REAL_APP.into()
            })
        );
        // 一時ディレクトリの根そのもの（unix は `/private/tmp`。`temp_dir()` は TMPDIR 次第で `/private/tmp` の
        // 下にあり、親も一時ディレクトリの中になるので根の見本にしない）
        let temp_root = if cfg!(unix) {
            PathBuf::from("/private/tmp")
        } else {
            std::env::temp_dir()
        };
        for dest in [
            temp_root,
            dir.path()
                .join("../../../../../../../../Applications/tako.app"),
            PathBuf::from("tako.app"),
        ] {
            assert!(
                matches!(
                    bundle(&dest),
                    Some(MachineGateBlock::BundleOutsideTemp { .. })
                ),
                "{dest:?}"
            );
        }
        #[cfg(unix)]
        {
            // `/tmp` の配下（隔離のスクリプトが mktemp で作る形）は通し、`/tmp` そのものは断る
            assert_eq!(
                bundle(Path::new(&format!(
                    "/tmp/tako-3036-{}/apps/tako.app",
                    std::process::id()
                ))),
                None
            );
            assert!(bundle(Path::new("/tmp")).is_some());
            assert!(bundle(Path::new("/tmp/")).is_some());
        }
        // brew: 一時ディレクトリの中の実体だけ。本物・PATH に無い（素の名前）は断る
        let brew = |program: &str| {
            gate_block(machine_gate(
                true,
                MachineOp::Brew {
                    op: BrewApply::Repair,
                    program,
                },
            ))
        };
        let fake = dir.path().join("stubs/brew");
        assert_eq!(brew(&fake.display().to_string()), None);
        // 一時ディレクトリの外の絶対パス（Windows はドライブ名が無いと絶対パスでないので、その OS の形で渡す）
        let real_brew = if cfg!(windows) {
            r"C:\Windows\System32\cmd.exe"
        } else {
            REAL_BREW
        };
        assert_eq!(
            brew(real_brew),
            Some(MachineGateBlock::BrewOutsideTemp {
                op: BrewApply::Repair,
                brew: Some(shown_path(Path::new(real_brew))),
            })
        );
        assert_eq!(
            brew("brew"),
            Some(MachineGateBlock::BrewOutsideTemp {
                op: BrewApply::Repair,
                brew: None,
            })
        );
        #[cfg(unix)]
        {
            // 一時ディレクトリの中に置いた「本物へのリンク」は実体（一時ディレクトリの外）で断る
            std::fs::create_dir_all(dir.path().join("link")).unwrap();
            let link = dir.path().join("link/brew");
            std::os::unix::fs::symlink("/bin/sh", &link).unwrap();
            assert!(matches!(
                brew(&link.display().to_string()),
                Some(MachineGateBlock::BrewOutsideTemp { brew: Some(_), .. })
            ));
        }
        // インストーラーは通さない
        assert_eq!(
            gate_block(machine_gate(true, MachineOp::RunInstaller)),
            Some(MachineGateBlock::Installer)
        );
    }

    /// #3036: 差し替え先の上書きを付け忘れた検証プロセスの差し替え先。修正前（A/B = `TAKO_3036_LEGACY=1`）は
    /// 本物の `/Applications/tako.app` を返していた（= 差し替える）。修正後は断る。空・本物を指す上書きも断り、
    /// 一時ディレクトリの中を指す上書きだけ通す
    #[test]
    fn issue3036_上書きを付け忘れた検証プロセスは本物を差し替えない() {
        if tako_core::run_alone!(issue3036_上書きを付け忘れた検証プロセスは本物を差し替えない)
        {
            return;
        }
        assert!(tako_core::paths::is_verification_process());
        std::env::remove_var(APP_INSTALL_PATH_OVERRIDE_ENV);
        // 修正前の形: 差し替え先は本物
        std::env::set_var(ISSUE3036_LEGACY_ENV, "1");
        assert_eq!(gated_bundle_dest().unwrap(), PathBuf::from(REAL_APP));
        // 修正後: 断る（理由は本物の置き場を名指す）
        std::env::remove_var(ISSUE3036_LEGACY_ENV);
        match gated_bundle_dest() {
            Err(UpdateRefusal::VerificationGate(MachineGateBlock::BundleOutsideTemp { dest })) => {
                assert_eq!(dest, REAL_APP)
            }
            other => panic!("上書きの無い検証プロセスが断られない: {other:?}"),
        }
        // 境界: 空の上書き（= 上書きなし）・本物を指す上書き
        for value in ["", "  ", REAL_APP] {
            std::env::set_var(APP_INSTALL_PATH_OVERRIDE_ENV, value);
            assert!(
                matches!(
                    gated_bundle_dest(),
                    Err(UpdateRefusal::VerificationGate(
                        MachineGateBlock::BundleOutsideTemp { .. }
                    ))
                ),
                "{value:?}"
            );
        }
        // 一時ディレクトリの中を指す上書きは通す（判定した置き場をそのまま返す）
        let dir = tako_core::test_residue::ScratchDir::new("update-3036-dest");
        let fake = dir.path().join("apps/tako.app");
        std::env::set_var(APP_INSTALL_PATH_OVERRIDE_ENV, &fake);
        assert_eq!(gated_bundle_dest().unwrap(), fake);
    }

    /// #3036: 適用の経路は取得の前に門で断る（zip の経路は配布元へ繋がない = 届かない宛先でも
    /// 取得の失敗ではなく門の断り。brew の経路は brew を起こさない。インストーラーは取得元と sha256 の検査
    /// = 機械に触らない判定を通った後、置き場を作る・取得する前に断る）
    #[test]
    fn issue3036_適用の経路は取得の前に門で断る() {
        if tako_core::run_alone!(issue3036_適用の経路は取得の前に門で断る) {
            return;
        }
        std::env::remove_var(APP_INSTALL_PATH_OVERRIDE_ENV);
        std::env::remove_var(ISSUE3036_LEGACY_ENV);
        let empty = tako_core::test_residue::ScratchDir::new("update-3036-nobrew");
        std::env::set_var("PATH", empty.path());
        let info = UpdateInfo {
            version: "99.0.0".into(),
            channel: Channel::Stable,
            html_url: "https://github.com/takushio2525/tako/releases".into(),
            // 繋がらない宛先（門が取得の後ろにあれば、ここで取得の失敗になる）
            download_url: Some("http://127.0.0.1:9/tako.zip".into()),
            asset_name: Some("tako.zip".into()),
            notes: None,
            asset_size: None,
            asset_digest: None,
        };
        // インストーラーの経路は取得元と sha256 の検査を通る見本（検査で先に断らせない）
        let installer = windows_info(
            &format!("https://github.com/{OWNER_REPO}/releases/download/v99.0.0/tako-v99.0.0-windows-x86_64.exe"),
            Some(1),
            Some(&format!("sha256:{}", "ab".repeat(32))),
        );
        for (route, info, want) in [
            (
                ApplyRoute::MacZip,
                &info,
                MachineGateBlock::BundleOutsideTemp {
                    dest: REAL_APP.into(),
                },
            ),
            (
                ApplyRoute::Homebrew,
                &info,
                MachineGateBlock::BrewOutsideTemp {
                    op: BrewApply::Upgrade,
                    brew: None,
                },
            ),
            (
                ApplyRoute::WindowsInstaller,
                &installer,
                MachineGateBlock::Installer,
            ),
        ] {
            match run_route(route, info) {
                Err(UpdateRefusal::VerificationGate(block)) => assert_eq!(block, want, "{route:?}"),
                Err(other) => panic!("{route:?}: 門より先へ進んだ: {other:?}"),
                Ok(_) => panic!("{route:?}: 検証プロセスで適用が通った"),
            }
        }
    }

    /// #3036: brew は門を通った実体だけを起こす。偽の brew（一時ディレクトリの中）が PATH の先頭なら通して
    /// その絶対パスを起こし、引数は修正前と同じ。PATH に無い・本物へのリンクは断る。A/B は修正前と同じ実行ファイル
    #[cfg(unix)]
    #[test]
    fn issue3036_brewは門を通った実体だけを起こす() {
        use std::os::unix::fs::PermissionsExt;
        if tako_core::run_alone!(issue3036_brewは門を通った実体だけを起こす) {
            return;
        }
        std::env::remove_var(ISSUE3036_LEGACY_ENV);
        let dir = tako_core::test_residue::ScratchDir::new("update-3036-brew");
        let stubs = dir.path().join("stubs");
        std::fs::create_dir_all(&stubs).unwrap();
        // 偽の brew（起こさない。PATH で引けるよう実行権だけ付ける）
        let fake = stubs.join("brew");
        std::fs::write(&fake, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PATH", format!("{}:/usr/bin:/bin", stubs.display()));
        for (op, old) in [
            (BrewApply::Upgrade, OLD_UPGRADE_ARGS.to_vec()),
            (BrewApply::Repair, OLD_REPAIR_ARGS.to_vec()),
        ] {
            let cmd = gated_brew_command(op).expect("偽の brew は通す");
            let (program, args) = program_and_args(&cmd);
            assert_eq!(program, fake.display().to_string(), "{op:?}");
            assert_eq!(args, old, "{op:?}");
        }
        // PATH に無い
        let empty = dir.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        std::env::set_var("PATH", &empty);
        assert!(matches!(
            gated_brew_command(BrewApply::Repair),
            Err(UpdateRefusal::VerificationGate(
                MachineGateBlock::BrewOutsideTemp { brew: None, .. }
            ))
        ));
        // 一時ディレクトリの中の「本物（外）へのリンク」
        let link_dir = dir.path().join("link");
        std::fs::create_dir_all(&link_dir).unwrap();
        std::os::unix::fs::symlink("/bin/sh", link_dir.join("brew")).unwrap();
        std::env::set_var("PATH", &link_dir);
        assert!(matches!(
            gated_brew_command(BrewApply::Upgrade),
            Err(UpdateRefusal::VerificationGate(
                MachineGateBlock::BrewOutsideTemp { brew: Some(_), .. }
            ))
        ));
        // A/B: 修正前と同じ実行ファイル（PATH で引いた実体 = 本物へのリンクのまま・門で止めない）
        std::env::set_var(ISSUE3036_LEGACY_ENV, "1");
        let cmd = gated_brew_command(BrewApply::Upgrade).expect("A/B は門で止めない");
        assert_eq!(program_and_args(&cmd).0, brew_for_apply());
    }

    /// #3036: 本番の GUI（検証プロセスでない = `TAKO_1253_LEGACY=1` の子）の答えは修正前と同じ: 差し替え先は
    /// 本物（上書きの env が立っていても読まない）、brew は [`brew_for_apply`] をそのまま修正前の argv で起こし、
    /// インストーラーの経路も止めない
    #[test]
    fn issue3036_本番のguiの答えは修正前と同じ() {
        if tako_core::run_alone!(issue3036_本番のguiの答えは修正前と同じ) {
            return;
        }
        std::env::set_var("TAKO_1253_LEGACY", "1");
        std::env::set_var(APP_INSTALL_PATH_OVERRIDE_ENV, "/tmp/t3036/tako.app");
        std::env::remove_var(ISSUE3036_LEGACY_ENV);
        assert!(
            !tako_core::paths::is_verification_process(),
            "門が偽になっていない（判定が env を書く前に覚えられた）"
        );
        assert!(!machine_gate_closed());
        // 差し替え先: 修正前の `app_install_path()` と同じ本物
        assert_eq!(gated_bundle_dest().unwrap(), PathBuf::from(REAL_APP));
        assert_eq!(gated_bundle_dest().unwrap(), app_install_path());
        // brew: 修正前と同じ実行ファイル・同じ argv（PATH に無い素の名前のままでも）
        let empty = tako_core::test_residue::ScratchDir::new("update-3036-prod");
        for path in [
            std::env::var("PATH").unwrap_or_default(),
            empty.path().display().to_string(),
        ] {
            std::env::set_var("PATH", &path);
            for (op, old) in [
                (BrewApply::Upgrade, OLD_UPGRADE_ARGS.to_vec()),
                (BrewApply::Repair, OLD_REPAIR_ARGS.to_vec()),
            ] {
                let cmd = gated_brew_command(op).expect("本番の GUI は門で止めない");
                let (program, args) = program_and_args(&cmd);
                assert_eq!(program, brew_for_apply(), "{op:?}");
                assert_eq!(args, old, "{op:?}");
            }
        }
        assert!(machine_gate(machine_gate_closed(), MachineOp::RunInstaller).is_ok());
    }

    /// #3036: 門の断りは日英で理由と次の一手を言い、「見つからない」に読まれない（404 へ寄せない）
    #[test]
    fn issue3036_門の断りは日英で理由と次の一手を言う() {
        let rows: [(UpdateRefusal, &[&str], &[&str]); 4] = [
            (
                UpdateRefusal::VerificationGate(MachineGateBlock::BundleOutsideTemp {
                    dest: REAL_APP.into(),
                }),
                &[
                    "検証用の起動",
                    REAL_APP,
                    "一時ディレクトリ",
                    "TAKO_3023_APP_INSTALL_PATH",
                    "もう一度",
                ],
                &[
                    "verification launch",
                    REAL_APP,
                    "temporary directory",
                    "TAKO_3023_APP_INSTALL_PATH",
                    "run it again",
                ],
            ),
            (
                UpdateRefusal::VerificationGate(MachineGateBlock::BrewOutsideTemp {
                    op: BrewApply::Upgrade,
                    brew: Some(REAL_BREW.into()),
                }),
                &[
                    "検証用の起動",
                    "`brew upgrade --cask takushio2525/tako/tako`",
                    REAL_BREW,
                    "偽の brew",
                    "PATH の先頭",
                ],
                &[
                    "verification launch",
                    "`brew upgrade --cask takushio2525/tako/tako`",
                    REAL_BREW,
                    "fake brew",
                    "front of PATH",
                ],
            ),
            (
                UpdateRefusal::VerificationGate(MachineGateBlock::BrewOutsideTemp {
                    op: BrewApply::Repair,
                    brew: None,
                }),
                &[
                    "`brew install --cask takushio2525/tako/tako --force`",
                    "PATH に brew が無い",
                    "偽の brew",
                ],
                &[
                    "`brew install --cask takushio2525/tako/tako --force`",
                    "no brew on PATH",
                    "fake brew",
                ],
            ),
            (
                UpdateRefusal::VerificationGate(MachineGateBlock::Installer),
                &[
                    "検証用の起動",
                    "インストーラー",
                    "今の版のまま",
                    "検証用でない起動",
                ],
                &[
                    "verification launch",
                    "installer",
                    "current version keeps working",
                    "not a verification launch",
                ],
            ),
        ];
        for (r, ja_want, en_want) in rows {
            let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
            for want in ja_want {
                assert!(ja.contains(want), "{r:?}: {want}: {ja}");
            }
            for want in en_want {
                assert!(en.contains(want), "{r:?}: {want}: {en}");
            }
            assert!(has_japanese(&en).is_none(), "{r:?}: {en}");
            assert!(
                !tako_control::DispatchError::says_not_found(&ja)
                    && !tako_control::DispatchError::says_not_found(&en),
                "{r:?}: 門の断りが「見つからない」に読まれる"
            );
        }
    }

    // --- #3107: 自動確認の期限は壁時計で持つ ---

    /// テストの壁時計の起点（unix 秒）
    const T0: u64 = 1_765_000_000;
    const HOUR: u64 = 60 * 60;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// #3107: 起きていた時間（単調時計）は 1 時間でも、壁時計で 25 時間経っていれば確かめる。
    /// A/B（修正前の待ち方）は単調時計で全長を待つので、あと 23 時間眠る
    #[test]
    fn issue3107_起きていた時間が短くても壁時計で期限を過ぎたら確かめる() {
        let s = CheckSchedule::after(T0, None);
        assert_eq!(s.due_at, T0 + 24 * HOUR);
        let (now, awake) = (T0 + 25 * HOUR, secs(HOUR));
        assert_eq!(
            schedule_step(&s, now, awake, SCHEDULE_POLL, false),
            ScheduleStep::CheckNow(DueReason::Due)
        );
        assert_eq!(
            schedule_step(&s, now, awake, SCHEDULE_POLL, true),
            ScheduleStep::Sleep(secs(23 * HOUR)),
            "A/B は修正前と同じく単調時計で待つ"
        );
        // 期限ちょうどでも確かめる
        assert_eq!(
            schedule_step(&s, s.due_at, awake, SCHEDULE_POLL, false),
            ScheduleStep::CheckNow(DueReason::Due)
        );
    }

    /// #3107: 壁時計が直前の確認より戻ったら、期限を待たずに確かめる（戻った分だけ期限が遠のかない）
    #[test]
    fn issue3107_時計が戻ったら期限を待たずに確かめる() {
        let s = CheckSchedule::after(T0, None);
        for back in [1, HOUR, 30 * 24 * HOUR] {
            assert_eq!(
                schedule_step(&s, T0 - back, secs(300), SCHEDULE_POLL, false),
                ScheduleStep::CheckNow(DueReason::ClockBack),
                "{back} 秒戻った"
            );
        }
        // 戻っていない（同じ秒）は待つ
        assert_eq!(
            schedule_step(&s, T0, secs(0), SCHEDULE_POLL, false),
            ScheduleStep::Sleep(SCHEDULE_POLL)
        );
        // A/B は壁時計を見ない
        assert_eq!(
            schedule_step(&s, T0 - HOUR, secs(300), SCHEDULE_POLL, true),
            ScheduleStep::Sleep(secs(24 * HOUR - 300))
        );
    }

    /// #3107: レート制限の解除時刻を期限にし、壁時計で過ぎたら確かめる（眠っていて過ぎた場合も）
    #[test]
    fn issue3107_レート制限の解除時刻を過ぎたら確かめる() {
        let reset = T0 + 1800;
        let e = CheckError::RateLimit {
            retry_after: Some(reset),
        };
        let s = CheckSchedule::after(T0, Some(&e));
        assert_eq!(s.due_at, reset);
        assert_eq!(
            schedule_step(&s, reset - 1, secs(1799), SCHEDULE_POLL, false),
            ScheduleStep::Sleep(secs(1)),
            "解除の 1 秒前は 1 秒だけ眠る"
        );
        assert_eq!(
            schedule_step(&s, reset, secs(1800), SCHEDULE_POLL, false),
            ScheduleStep::CheckNow(DueReason::Due)
        );
        // 起きていたのは 10 分・壁時計では解除の 1 時間後
        assert_eq!(
            schedule_step(&s, reset + HOUR, secs(600), SCHEDULE_POLL, false),
            ScheduleStep::CheckNow(DueReason::Due)
        );
        assert_eq!(
            schedule_step(&s, reset + HOUR, secs(600), SCHEDULE_POLL, true),
            ScheduleStep::Sleep(secs(1200)),
            "A/B は起きていた時間で 30 分待つ"
        );
    }

    /// #3107: 解除時刻が過去・不明のレート制限と、ほかの失敗の直後の期限（修正前の待ちと同じ長さ）
    #[test]
    fn issue3107_解除時刻が過去と失敗の直後の期限() {
        let past = CheckError::RateLimit {
            retry_after: Some(T0 - 100),
        };
        assert_eq!(CheckSchedule::after(T0, Some(&past)).due_at, T0 + 60);
        let unknown = CheckError::RateLimit { retry_after: None };
        assert_eq!(CheckSchedule::after(T0, Some(&unknown)).due_at, T0 + HOUR);
        let failed = CheckError::Network(NetworkCause::UnexpectedStatus(500));
        let s = CheckSchedule::after(T0, Some(&failed));
        assert_eq!(s.due_at, T0 + HOUR);
        assert_eq!(
            schedule_step(&s, T0 + HOUR - 1, secs(HOUR - 1), SCHEDULE_POLL, false),
            ScheduleStep::Sleep(secs(1))
        );
        assert_eq!(
            schedule_step(&s, T0 + 2 * HOUR, secs(0), SCHEDULE_POLL, false),
            ScheduleStep::CheckNow(DueReason::Due),
            "失敗の直後に眠って 2 時間経った"
        );
    }

    /// #3107: 期限の前は確かめず、周期（期限が近ければ期限まで）だけ眠る。周期 0 でも空回りしない
    #[test]
    fn issue3107_期限の前は確かめず周期で起きる() {
        let s = CheckSchedule::after(T0, None);
        // 確認を終えた直後
        assert_eq!(
            schedule_step(&s, T0, secs(0), SCHEDULE_POLL, false),
            ScheduleStep::Sleep(SCHEDULE_POLL)
        );
        assert_eq!(
            schedule_step(&s, T0 + 12 * HOUR, secs(12 * HOUR), SCHEDULE_POLL, false),
            ScheduleStep::Sleep(SCHEDULE_POLL)
        );
        assert_eq!(
            schedule_step(&s, s.due_at - 30, secs(0), SCHEDULE_POLL, false),
            ScheduleStep::Sleep(secs(30)),
            "期限が周期より近ければ期限まで"
        );
        assert_eq!(
            schedule_step(&s, T0, secs(0), Duration::ZERO, false),
            ScheduleStep::Sleep(secs(1)),
            "周期 0 でも最低 1 秒"
        );
    }

    /// #3107: 再試行の期限は、修正前の `retry_duration`（解除時刻までの長さ・最低 60 秒 / それ以外 1 時間）と
    /// `期限 - いま` が同じ値になる
    #[test]
    fn issue3107_再試行の期限は修正前の待ちの長さと同じ() {
        let before_fix = |e: &CheckError, now: u64| -> u64 {
            match e {
                CheckError::RateLimit {
                    retry_after: Some(ts),
                } => ts.saturating_sub(now).max(60),
                _ => RETRY_INTERVAL.as_secs(),
            }
        };
        let errors = [
            CheckError::RateLimit { retry_after: None },
            CheckError::RateLimit {
                retry_after: Some(T0 - 1),
            },
            CheckError::RateLimit {
                retry_after: Some(T0),
            },
            CheckError::RateLimit {
                retry_after: Some(T0 + 59),
            },
            CheckError::RateLimit {
                retry_after: Some(T0 + 61),
            },
            CheckError::RateLimit {
                retry_after: Some(T0 + 5 * HOUR),
            },
            CheckError::Network(NetworkCause::ReleasesNotFound),
            CheckError::Parse(ParseCause::Json("x".into())),
        ];
        for e in &errors {
            for now in [T0 - HOUR, T0, T0 + 30, T0 + HOUR] {
                assert_eq!(
                    e.retry_due_at(now) - now,
                    before_fix(e, now),
                    "{e:?} / now={now}"
                );
            }
        }
    }

    /// 1 日のうち `awake_h` 時間だけ起きて残りは眠るノートで、`days` 日のあいだに確認が何回走るかを数える。
    /// 起きている間は単調時計と壁時計の両方が進み、眠っている間は壁時計だけが進む（timer は単調時計で数える）
    fn checks_on_sleeping_laptop(days: u64, awake_h: u64, legacy: bool) -> usize {
        let day = 24 * HOUR;
        let end = days * day;
        // 壁時計 t（起点 0）までに起きていた秒数
        let mono = |t: u64| (t / day) * awake_h * HOUR + (t % day).min(awake_h * HOUR);
        // 起きていた時間で `nap` だけ進めた壁時計
        let advance = |mut t: u64, mut nap: u64| {
            while nap > 0 {
                let window_end = (t / day) * day + awake_h * HOUR;
                if t < window_end {
                    let take = nap.min(window_end - t);
                    t += take;
                    nap -= take;
                } else {
                    t = (t / day + 1) * day;
                }
            }
            t
        };
        let mut t = 0;
        let mut checks = 0;
        while t < end {
            checks += 1;
            let s = CheckSchedule::after(t, None);
            let checked_mono = mono(t);
            while let ScheduleStep::Sleep(nap) =
                schedule_step(&s, t, secs(mono(t) - checked_mono), SCHEDULE_POLL, legacy)
            {
                t = advance(t, nap.as_secs());
            }
        }
        checks
    }

    /// #3107: 1 日 10 時間だけ起きているノートで 7 日。修正後は毎日 1 回（7 回）、修正前の待ち方は
    /// 起きていた時間で 24 時間 = 実時間で 2.4 日おき（3 回）
    #[test]
    fn issue3107_毎晩眠るノートでも毎日確かめる() {
        assert_eq!(checks_on_sleeping_laptop(7, 10, false), 7);
        assert_eq!(checks_on_sleeping_laptop(7, 10, true), 3);
        // ずっと起きているマシンは修正前後で同じ回数
        assert_eq!(
            checks_on_sleeping_laptop(7, 24, false),
            checks_on_sleeping_laptop(7, 24, true)
        );
    }

    /// #3107: persist.log へ書くのはスリープを挟んだ回と時計が戻った回だけ（ふだんの 24 時間ごとは書かない）
    #[test]
    fn issue3107_ログはスリープを挟んだ回と時計の戻りだけ() {
        let s = CheckSchedule::after(T0, None);
        assert_eq!(
            due_log_line(&s, s.due_at, secs(24 * HOUR), DueReason::Due),
            None
        );
        assert_eq!(
            due_log_line(&s, s.due_at + 60, secs(24 * HOUR - 300), DueReason::Due),
            None,
            "差が 10 分未満は書かない"
        );
        let line = due_log_line(&s, T0 + 25 * HOUR, secs(HOUR), DueReason::Due).unwrap();
        for want in ["#3107", "90000 秒", "3600 秒", "スリープを挟んだ"] {
            assert!(line.contains(want), "{want}: {line}");
        }
        let back = due_log_line(&s, T0 - 5, secs(10), DueReason::ClockBack).unwrap();
        assert!(
            back.contains("戻っていた") && back.contains("#3107"),
            "{back}"
        );
    }

    /// #3107: 壁時計のずらしの注入（`N:M`）の読みと当て方
    #[test]
    fn issue3107_壁時計のずらしの注入() {
        let forward = parse_clock_jump("8:90000");
        assert_eq!(
            forward,
            Some(ClockJump {
                after: secs(8),
                shift_secs: 90_000
            })
        );
        let back = parse_clock_jump(" 8 : -3600 ");
        assert_eq!(back.map(|j| j.shift_secs), Some(-3600));
        for bad in ["", "8", ":5", "x:5", "8:x", "-1:5"] {
            assert_eq!(parse_clock_jump(bad), None, "{bad:?}");
        }
        assert_eq!(shifted_now(T0, secs(7), forward), T0);
        assert_eq!(shifted_now(T0, secs(8), forward), T0 + 90_000);
        assert_eq!(shifted_now(T0, secs(9), back), T0 - 3600);
        assert_eq!(shifted_now(T0, secs(100), None), T0);
    }

    /// #3107: 自動確認のループを走らせる判定。本番（セルフテストでも隔離でもない）は修正前と同じく常に走り、
    /// 検証プロセスの opt-in は宛先の上書きがあるときだけ効く（検証から本物の GitHub へ出ない）
    #[test]
    fn issue3107_自動確認のループの判定() {
        assert!(auto_check_enabled_in(false, false, false, false));
        assert!(!auto_check_enabled_in(true, false, false, false));
        assert!(!auto_check_enabled_in(false, true, false, false));
        assert!(!auto_check_enabled_in(false, true, true, false));
        assert!(!auto_check_enabled_in(false, true, false, true));
        assert!(auto_check_enabled_in(false, true, true, true));
        assert!(auto_check_enabled_in(true, false, true, true));
    }

    /// #3107: 検証の口（A/B・opt-in・周期・壁時計のずらし）は検証プロセスでだけ読む
    #[test]
    fn issue3107_検証の口は検証プロセスでだけ効く() {
        if tako_core::run_alone!(issue3107_検証の口は検証プロセスでだけ効く) {
            return;
        }
        std::env::set_var(ISSUE3107_LEGACY_ENV, "1");
        std::env::set_var(AUTO_CHECK_OPT_IN_ENV, "1");
        std::env::set_var(POLL_OVERRIDE_ENV, "2");
        std::env::set_var(CLOCK_JUMP_ENV, "0:90000");
        // 門が偽（本番の GUI）なら読まない
        assert!(!issue3107_legacy_in(false));
        assert_eq!(verification_env_in(false, AUTO_CHECK_OPT_IN_ENV), None);
        assert_eq!(verification_env_in(false, POLL_OVERRIDE_ENV), None);
        assert_eq!(verification_env_in(false, CLOCK_JUMP_ENV), None);
        // テストプロセスは検証プロセス = 効く
        assert!(issue3107_legacy());
        assert_eq!(schedule_poll(), secs(2));
        let clock = ScheduleClock::from_env();
        assert!(clock.now_unix() >= unix_now() + 90_000 - 5);
        // 宛先の上書きが無ければ隔離では走らない
        std::env::set_var("TAKO_ISOLATED", "1");
        std::env::remove_var(RELEASES_URL_OVERRIDE_ENV);
        assert!(!auto_check_enabled());
        std::env::set_var(RELEASES_URL_OVERRIDE_ENV, "http://127.0.0.1:9/releases");
        assert!(auto_check_enabled());
        std::env::set_var(ISSUE3107_LEGACY_ENV, "0");
        assert!(!issue3107_legacy());
    }

    /// #3107: 本番の GUI と同じ「検証プロセスでない」答え（`TAKO_1253_LEGACY=1` = 門が偽）の子では、検証の口の env が
    /// 立っていても A/B・周期・ずらしは効かず、隔離でもループは走らない
    #[test]
    fn issue3107_検証プロセスでなければ検証の口は効かない() {
        if tako_core::run_alone!(issue3107_検証プロセスでなければ検証の口は効かない)
        {
            return;
        }
        std::env::set_var("TAKO_1253_LEGACY", "1");
        std::env::set_var(ISSUE3107_LEGACY_ENV, "1");
        std::env::set_var(AUTO_CHECK_OPT_IN_ENV, "1");
        std::env::set_var(POLL_OVERRIDE_ENV, "2");
        std::env::set_var(CLOCK_JUMP_ENV, "0:90000");
        std::env::set_var(RELEASES_URL_OVERRIDE_ENV, "http://127.0.0.1:9/releases");
        assert!(
            !tako_core::paths::is_verification_process(),
            "門が偽になっていない（判定が env を書く前に覚えられた）"
        );
        assert!(!issue3107_legacy());
        assert_eq!(schedule_poll(), SCHEDULE_POLL);
        let clock = ScheduleClock::from_env();
        assert!(clock.now_unix() <= unix_now() + 5);
        std::env::set_var("TAKO_ISOLATED", "1");
        assert!(!auto_check_enabled());
    }

    /// #3107: `tako update`（status）の `auto_check`
    #[test]
    fn issue3107_statusの自動確認の予定() {
        let none = auto_check_json(true, None);
        assert_eq!(
            none,
            serde_json::json!({ "enabled": true, "last_check_at": null, "next_check_at": null })
        );
        let s = CheckSchedule::after(T0, None);
        assert_eq!(
            auto_check_json(true, Some(s)),
            serde_json::json!({
                "enabled": true,
                "last_check_at": T0,
                "next_check_at": T0 + 24 * HOUR,
            })
        );
        assert_eq!(auto_check_json(false, None)["enabled"], false);
    }
}
