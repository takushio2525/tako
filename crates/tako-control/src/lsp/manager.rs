//! 言語サーバの束ねと、開いている文書の登録簿（#1678）
//!
//! 実体は GUI プロセス（tako-app）が 1 つ持ち、CLI / MCP は IPC → `dispatch` →
//! `ControlHost::lsp` 経由で**同じ 1 つ**を触る（`.agent/conventions.md`「CLI と MCP は
//! 『同じ 1 本』を通す」）。
//!
//! ## UI スレッドから呼ぶもの / 呼ばないもの
//!
//! [`LspManager::sync`]（打鍵のたびに通る）と [`LspManager::status`] は**待たない**
//! （ロックを短く取って送信キューへ積むだけ）。実行ファイルの解決（unix はログインシェルを
//! 起こす = 遅い）・spawn・initialize・shutdown はすべて専用スレッドで行う。
//! [`LspManager::servers`] / [`LspManager::restart`] / [`LspManager::stop`] は
//! 待ちうるので、dispatch は `prepare_offload` で background へ出す。
//!
//! ## 実行ファイルの解決のキャッシュ（#1769）
//!
//! 解決（unix はサーバ 1 つにつきログインシェル 1 つ）の結果（見つかった + パス / 見つからない /
//! 打ち切った）をサーバの ID ごとに持ち、`servers` と起動の両方が使う。**引き直すのは**
//! `restart`（明示）と、PATH が変わりうる出来事（シェル統合が知らせた cwd の変化・コマンドの終わり =
//! `tako_core::shell_activity`）があったときと、見つかったパスが実行できなくなったとき（stat 1 回）
//! だけ。キャッシュに無いサーバの解決は並行して行う（1 つずつ待つと合計になる）。
//! ログインシェルは `platform::exe::find_with_timeout`（Code Runner の #1730 と同じ 1 実装）=
//! `probe::output_with_timeout` の上限を通る（profile が入力を待つ形でも固まらず、打ち切ったことを
//! [`Launch::TimedOut`] で知らせる）。
//! 解決はロックの外で待つので、`restart` / 入ったこと（`on_installed`）で覚えを捨てるたびに ID ごとの
//! **世代**を進め、捨てる前に始まって後から着地した解決の答えは覚えへ書かない（#2746。書かないと
//! 捨てたはずの「見つからない」が戻り、入れて restart したサーバが未導入のまま起きない）。
//! 書く口は `remember_resolved`、捨てる口は `forget_resolved` の 1 つずつ（番犬
//! `tests/issue2746_lsp_resolve_generation.rs`。A/B は `TAKO_2746_LEGACY=1`）。
//!
//! ## 未導入のサーバを取る（#1944）
//!
//! 起こすときの解決は **差し替えの env → 利用者の PATH（動くことを確かめる）→ tako の置き場
//! （`<data_dir>/lsp-servers`）→ 取る** の順。グローバルに入っている版があればそちらを使う。
//! 取るのは開いた時点（[`FetchConfig::auto`]）か `tako lsp install` / 画面の「入れる」で、
//! 取っているあいだの状態は「取得中」（[`ServerState::Fetching`]）。取れなければ理由を記録して
//! 「未導入」へ落ち（#1678 の導入コマンドの案内は残す）、自動では取り直さない（`restart` /
//! `install` で取り直す）。未導入のサーバは、シェル統合の合図（[`tako_core::shell_activity`]）で
//! 引き直して見つかれば restart を待たずに起こす（#1823 の 2。間隔は [`RECHECK_INTERVAL`] 以上あける）。
//! UI へは診断の知らせとは**別の口**（[`LspManager::state_events`]。中身を運ばず起こすだけ）で知らせる:
//! 状態が変わったら「つながりを作り直して描き直す」（[`LspManager::take_refresh_wanted`] が真）、取得の
//! 進捗は描き直すだけ。診断の口は従来どおり URI だけを運ぶ（#1679 の約束を崩さない）。
//!
//! ## 隔離起動では自動で起こさない（#2048）
//!
//! 隔離起動（`TAKO_ISOLATED`）の manager は文書を開いても未起動の器を起こさず、「止めた」
//! （[`ServerState::Stopped`]）に置く（[`autostart_from_env`]。利用者の stop と同じ遷移で、理由の文だけ
//! `Slot::autostart_held` で替える）。起こすのは `restart`（明示）だけで、シェル統合の合図・基板の選択
//! （`restart_requiring`）・`install` では起こさない。取るほう（[`FetchConfig::auto`]）も隔離では止まる。
//! `TAKO_LSP_AUTOSTART=1` で従来どおり起こす（LSP の検証）。
//!
//! ## 文書の同期
//!
//! 文書ごとに**サーバへ送った本文の写し**を持ち、今の本文との差分を `didChange` で送る
//! （`tako_core::lsp::sync`）。写しは再起動後の `didOpen` と、起動中に編集された分の
//! まとめ送りにも使う。版は `TextBuffer::version`（#1658）をそのまま使い、別に作らない。
//!
//! **サーバが無くても編集経路は何も変わらない**（ゼロコンフィグ原則）。対象外の拡張子・
//! 未導入のサーバは [`DocLink::Declined`] で覚え、打鍵のたびに探し直さない。
//!
//! ## tako の外で変わったファイル（#2034）
//!
//! `initialize` で `workspace.didChangeWatchedFiles`（動的登録・相対パターン）を申告し、サーバが
//! `client/registerCapability` で登録したグロブをサーバ（[`Slot`]）ごとに覚える。監視の実体は
//! manager に 1 つ（[`super::watch::WatchHub`]。全サーバの根の和を見る）で、まとめた変化を
//! 登録が当たるサーバへだけ `workspace/didChangeWatchedFiles` で送る。登録はプロセスのもの
//! なので、落ちた・止めた・起こし直したら捨てる（新しいプロセスが登録し直す）。
//!
//! ## 同じファイルを複数のペインで開く（#1769）
//!
//! **1 URI = 1 文書**を持ち手（[`DocLease`]。編集セッション 1 つにつき 1 つ）で共有する
//! （エディタで広く使われる形。LSP は 1 URI に 1 open しか許さない）。`didOpen` は最初の 1 つが
//! 開いたとき、`didClose` は最後の 1 つが閉じたときだけ送る。どのペインの編集も**同じ文書の版**を
//! 進める（版はペインの `TextBuffer::version` より小さくならないよう文書ごとに単調に進める =
//! 2 つ目のペインのバッファの版は 1 つ目より若いことがある）。持ち手ごとに「最後に送った自分の
//! バッファの版」を覚え、**自分の本文が変わったペインだけが送る**（変わっていないペインの同期で
//! 相手の編集を巻き戻さない）。ペインごとのバッファは別々なので、サーバが見るのは最後に編集した
//! ペインの本文で、診断はその本文の座標で両方のペインへ出る。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use tako_core::lsp::servers::{self, ServerSpec};
use tako_core::lsp::state::{Action, Event, Lifecycle, RestartPolicy, ServerState};
use tako_core::lsp::{init_options, launch, position, root, sync};
use tako_core::platform::child_cmd::{self, ChildCmd};

use super::completion::{CompletionAnswer, CompletionError, CompletionRequest};
use super::diagnostics::{DiagnosticsStore, DocDiagnostics};
use super::fetch::{self, FetchConfig, FetchError};
use super::format::{FormatAnswer, FormatError, FormatRequest};
use super::goto::{GotoAnswer, GotoError, GotoRequest};
use super::hover::{HoverAnswer, HoverError, HoverRequest};
use super::menu::{MenuCapabilities, MenuRequest};
use super::rename::{RenameAnswer, RenameError, RenameFile, RenameRequest};
use super::rpc::RequestId;
use super::server::{Handlers, RpcError, ServerProcess};
use super::text;
use super::watch::{self as file_watch, WatchHub};
use super::xref::{ExpandAnswer, ExpandRequest, XrefAnswer, XrefRequest};
use tako_core::lsp::completion as comp;
use tako_core::lsp::watch::{ChangeType, Registrations};

/// 要求のタイムアウトの既定（Zed の実測値）
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// shutdown の応答を待つ上限（Zed の実測値）。超えたら kill
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
/// 最後の文書を閉じてからサーバを止めるまでの猶予
pub const DEFAULT_IDLE_GRACE: Duration = Duration::from_secs(60);
/// exit を送ってから自分で終わるのを待つ上限
const EXIT_WAIT: Duration = Duration::from_secs(1);
/// UI へ「この文書の診断が変わった」を知らせるキューの上限（Zed の
/// `INCOMING_MESSAGE_QUEUE_CAPACITY` の実測値。設計書 §2 / §18）。
/// 溢れたら捨てて「全部読み直して」の印を立てる（UI が詰まってもメモリを食わない）
pub const DIAGNOSTICS_EVENT_CAPACITY: usize = 128;

/// 未導入のサーバの引き直し（シェル統合の合図）の最小間隔（#1944 / #1823 の 2）。
/// 引き直しはサーバ 1 つにつきログインシェル 1 つを起こすので、コマンドを打つたびには起こさない
/// （間隔の中に来た合図は、間隔が明けたときに 1 回だけ引き直す）
pub const RECHECK_INTERVAL: Duration = Duration::from_secs(15);

/// 引き直しの間隔を直前の 1 巡にかかった時間の何倍にするか（#1977）。コマンドを打ち続けても
/// 引き直しが使う時間を 1 / 50（2%）に抑える。実測（この PR の macOS・zsh）: 普通の rc の
/// ログインシェル 1 本は実時間 0.28〜0.52 秒・CPU 約 0.2 秒 = 間隔は下限の 15 秒のまま。
/// conda の hook を読む重い rc は実時間 1.8〜2.5 秒・CPU 約 1.5 秒 = 間隔は約 100 秒
/// （15 秒のままだと、打ち続けているあいだ未導入のサーバ 1 つにつき CPU 1 コアの約 10%）
pub const RECHECK_COST_FACTOR: u32 = 50;

/// 引き直しの間隔の上限（#1977。どれほど重い rc でも 5 分に 1 回は導入に気付く）
pub const RECHECK_INTERVAL_MAX: Duration = Duration::from_secs(300);

/// 次の引き直しまでの最小間隔（#1977）: 直前の 1 巡にかかった時間 × [`RECHECK_COST_FACTOR`] を
/// [`RECHECK_INTERVAL`]〜[`RECHECK_INTERVAL_MAX`] に収める。まだ引き直していなければ下限。
/// `TAKO_1977_LEGACY=1` は #1944 の固定の 15 秒
pub fn recheck_interval(last_cost: Option<Duration>) -> Duration {
    if super::goto::legacy_1977() {
        return RECHECK_INTERVAL;
    }
    last_cost
        .map(|cost| cost.saturating_mul(RECHECK_COST_FACTOR))
        .unwrap_or(RECHECK_INTERVAL)
        .clamp(RECHECK_INTERVAL, RECHECK_INTERVAL_MAX)
}

/// `TAKO_1007_LEGACY=1` で LSP を丸ごと止める（同一バイナリで旧挙動へ戻す A/B の入口）
pub fn legacy() -> bool {
    matches!(
        std::env::var("TAKO_1007_LEGACY").ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

/// `TAKO_2048_LEGACY=1` で隔離起動でも自動で起こし・取る（#2048 の前へ戻す A/B の入口）
pub fn legacy_2048() -> bool {
    matches!(
        std::env::var("TAKO_2048_LEGACY").ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

/// `TAKO_2035_LEGACY=1` で初期化オプション（`initializationOptions`）を送らない（#2035 の前へ戻す
/// A/B の入口。rust-analyzer が利用者の `cargo build` と同じ target のロックを取り合う）
pub fn legacy_2035() -> bool {
    matches!(
        std::env::var("TAKO_2035_LEGACY").ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

/// `TAKO_2746_LEGACY=1` で解決の答えを世代を見ずに覚えへ書く（#2746 の前へ戻す A/B の入口。
/// restart の前に始まった解決が restart の後に着地すると、捨てたはずの古い答えが覚えに戻る）
pub fn legacy_2746() -> bool {
    matches!(
        std::env::var("TAKO_2746_LEGACY").ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

/// 文書を開いた時点でサーバを自動で起こすか（#2048）。既定は起こす。**隔離起動（`TAKO_ISOLATED`）は
/// `TAKO_LSP_AUTOSTART=1` が無ければ起こさない**（検証の GUI で rust-analyzer がワークスペース全体の
/// `cargo check` を走らせて CPU / メモリを汚さない）。起こさなかった器は「止めた」に置き、
/// `tako lsp restart` で起きる。`TAKO_LSP_AUTOSTART=0` は隔離でなくても止める
pub fn autostart_from_env() -> bool {
    autostart_from(
        std::env::var("TAKO_LSP_AUTOSTART").ok().as_deref(),
        !legacy_2048()
            && tako_core::tmux_cleanup::is_isolated_value(
                std::env::var("TAKO_ISOLATED").ok().as_deref(),
            ),
    )
}

/// [`autostart_from_env`] の判定（純粋関数）。`explicit` = `TAKO_LSP_AUTOSTART` の値、
/// `isolated` = 隔離起動か。解釈できない値は既定へ落とす（`fetch::auto_from` と同じ読み）
pub fn autostart_from(explicit: Option<&str>, isolated: bool) -> bool {
    match explicit.map(str::trim) {
        Some("0" | "false" | "off") => false,
        Some("1" | "true" | "on") => true,
        _ => !isolated,
    }
}

/// 実行ファイルの解決結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// 起動計画と、解決した実行ファイルのパス（表示用）
    Found {
        plan: ChildCmd,
        program_path: String,
    },
    /// 見つからない。`override_env` は差し替えの環境変数が指定されていたときその名前
    NotFound {
        program: String,
        override_env: Option<String>,
    },
    /// 探すのに起こしたログインシェルが上限までに返らなかった（#1769。打ち切った）
    TimedOut { program: String, waited_secs: u64 },
    /// PATH で見つかったが動かない（#1944。検出表の `probe_args` で確かめて落ちた。
    /// rustup の代理だけが居て component が無い等）。見つからないのと同じに扱う
    Broken {
        program_path: String,
        detail: String,
    },
    /// サーバは見つかったが、起動に要る伴走の実行ファイル（検出表の `Arg::Companion`）が無い
    /// （#1951）。見つからないのと同じに扱う（行の導入コマンドで両方が揃う）
    CompanionMissing {
        program_path: String,
        companion: String,
    },
}

/// 起動の方法を決める関数（本番は [`default_launch`]。テストは偽サーバを返す）
pub type Launcher = Arc<dyn Fn(&ServerSpec) -> Launch + Send + Sync>;

/// 本番の解決: `TAKO_LSP_BIN_<ID>` → `platform::exe::find_with_timeout`（境界 B16）→ 行の `bundled`
/// （アプリの同梱。#1951）→ `child_cmd`（B21）
///
/// unix は `$SHELL -l -c 'exec <path> <args>'` で起こす（`.app` を Dock から起動すると
/// PATH が最小構成で、rust-analyzer が `cargo` を見つけられない）。`exec` なので
/// 子の pid はサーバそのもの（間にシェルが残らない）。Windows はシェルを経由しない。
/// 伴走の実行ファイルと空の設定ファイルを引数に持つ行（#1951）は [`launch_args`] が組む
pub fn default_launch(spec: &ServerSpec) -> Launch {
    let override_env = servers::override_env_name(spec.id);
    let resolved = match std::env::var(&override_env) {
        Ok(path) if !path.trim().is_empty() => {
            if !tako_core::platform::exe::is_executable_file(Path::new(&path)) {
                return Launch::NotFound {
                    program: path,
                    override_env: Some(override_env),
                };
            }
            Some(path)
        }
        // #1769: ログインシェルは上限つき（`probe::probe_timeout` = 既定 15 秒。外せない）
        _ => {
            let found = tako_core::platform::exe::find_with_timeout(
                spec.program,
                tako_core::probe::probe_timeout(),
            );
            // #1951: PATH に無ければアプリの同梱（stat だけ。打ち切ったときも同梱にあればそれを使う）
            let bundled = || bundled_server(spec);
            match (found.path, found.timeout) {
                (Some(path), _) => Some(path),
                (None, Some(notice)) => match bundled() {
                    Some(path) => Some(path),
                    None => {
                        return Launch::TimedOut {
                            program: spec.program.to_string(),
                            waited_secs: notice.waited_secs,
                        }
                    }
                },
                (None, None) => bundled(),
            }
        }
    };
    let Some(program_path) = resolved else {
        return Launch::NotFound {
            program: spec.program.to_string(),
            override_env: None,
        };
    };
    // #1944: 検出表が確かめ方を持つサーバは、PATH のものが動くかを確かめてから信じる
    // （差し替えの env は利用者の明示なので確かめない）
    if std::env::var(&override_env).map_or(true, |v| v.trim().is_empty()) {
        if let Some(detail) = probe_failure(spec, &program_path) {
            return Launch::Broken {
                program_path,
                detail,
            };
        }
    }
    let args = match launch_args(spec, &program_path) {
        Ok(args) => args,
        Err(missing) => return missing,
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut snippet = format!("exec {}", tako_core::shell::quote_for_shell(&program_path));
    for arg in &args {
        snippet.push(' ');
        snippet.push_str(&tako_core::shell::quote_for_shell(arg));
    }
    match child_cmd::user_env_cli(&snippet, &program_path, &args) {
        Some(plan) => Launch::Found { plan, program_path },
        None => Launch::NotFound {
            program: spec.program.to_string(),
            override_env: None,
        },
    }
}

/// 検証用の注入（#1951）: `TAKO_1951_INJECT_NO_BUNDLE=1` でアプリの同梱を探さない（Arduino IDE を
/// 入れていない PC と同じ解決 = 実機の検査で「ALS なし」を作る。IDE を消さずに済む）
fn inject_no_bundle() -> bool {
    std::env::var("TAKO_1951_INJECT_NO_BUNDLE").is_ok_and(|v| v == "1")
}

/// 検証用の注入（#2716）: `TAKO_2716_INJECT=resolve-ms=<ミリ秒>` で、実行ファイルの解決（覚えに
/// 無いとき = ログインシェルを起こす側）をその長さだけ遅らせる。ログインシェルの遅い機で、前の節が
/// 始めた解決が visual-test の次の節の途中に着地した形を負荷なしで作る（bracket-match の A/B）。
/// 検証プロセスの門の内側でだけ読む（本番の GUI では効かない）。呼び手は背景のスレッド
fn inject_resolve_delay() {
    if !tako_core::paths::is_verification_process() {
        return;
    }
    let Ok(value) = std::env::var("TAKO_2716_INJECT") else {
        return;
    };
    let ms = value
        .split(',')
        .find_map(|part| part.trim().strip_prefix("resolve-ms=")?.parse::<u64>().ok());
    if let Some(ms) = ms {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// 起こした実行ファイルの出どころ（`override` = 差し替えの env / `bundled` = アプリの同梱（#1951）/
/// `path` = 利用者の PATH）。同梱の置き場の下かは文字列で見る（stat しない）
fn found_source(spec: &ServerSpec, program_path: &str) -> &'static str {
    if std::env::var(servers::override_env_name(spec.id)).is_ok_and(|v| !v.trim().is_empty()) {
        return "override";
    }
    let Some(bundle) = spec.bundled else {
        return "path";
    };
    let env = launch::process_env(spec);
    let platform = tako_core::platform::support::Platform::current();
    if tako_core::app_bundle::dirs(bundle, platform, &env)
        .iter()
        .any(|dir| Path::new(program_path).starts_with(dir))
    {
        "bundled"
    } else {
        "path"
    }
}

/// 本物の周り（この OS・ログインシェルの PATH（上限つき）・プロセスの環境・ファイルシステム）で `f` を呼ぶ。
/// `f` へ渡す行は注入を当てたもの（同梱の探索は行の `bundled` を見るので、行ごと差し替える）
fn with_locator<T>(spec: &ServerSpec, f: impl FnOnce(&ServerSpec, &launch::Locator<'_>) -> T) -> T {
    // 注入（`TAKO_1951_INJECT_NO_BUNDLE`）は伴走の探索からも同梱を外す
    let unbundled;
    let spec = if inject_no_bundle() {
        unbundled = ServerSpec {
            bundled: None,
            ..*spec
        };
        &unbundled
    } else {
        spec
    };
    let on_path = |name: &str| {
        tako_core::platform::exe::find_with_timeout(name, tako_core::probe::probe_timeout())
            .path
            .map(PathBuf::from)
    };
    let env = launch::process_env(spec);
    let loc = launch::Locator {
        platform: tako_core::platform::support::Platform::current(),
        on_path: &on_path,
        env: &env,
        fs: &tako_core::runtime_env::RealFs,
    };
    f(spec, &loc)
}

/// 行の `bundled` からサーバを探す（#1951。差し替えの env と PATH に無かったとき）
fn bundled_server(spec: &ServerSpec) -> Option<String> {
    if spec.bundled.is_none() || inject_no_bundle() {
        return None;
    }
    with_locator(spec, launch::bundled_server)
        .filter(|p| tako_core::platform::exe::is_executable_file(p))
        .map(|p| p.to_string_lossy().into_owned())
}

/// 空の設定ファイルの置き場（`<data_dir>/lsp-config`。data dir が決まらなければ一時 dir）
pub fn empty_file_dir() -> PathBuf {
    tako_core::paths::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("lsp-config")
}

/// 起動引数（#1951）: 固定の文字列はそのまま、伴走は見つけたパス（サーバと同じ場所 → PATH → 同梱）、
/// 空の設定ファイルは `<data_dir>/lsp-config/<id>/<名前>` に 0 バイトで用意してそのパス。
/// 伴走が無い・ファイルを作れないなら起こさない（その理由の [`Launch`]）
fn launch_args(spec: &ServerSpec, program_path: &str) -> Result<Vec<String>, Launch> {
    if spec.args.iter().all(|a| matches!(a, servers::Arg::Lit(_))) {
        return Ok(spec.literal_args().iter().map(|a| a.to_string()).collect());
    }
    let built = with_locator(spec, |spec, loc| {
        launch::build(spec, Path::new(program_path), loc, &empty_file_dir())
    })
    .map_err(|companion| Launch::CompanionMissing {
        program_path: program_path.to_string(),
        companion: companion.to_string(),
    })?;
    for path in &built.empty_files {
        // 中身は要らない（在れば触らない = 利用者が書き足していても消さない）
        if path.is_file() {
            continue;
        }
        let made = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, b""));
        if let Err(error) = made {
            return Err(Launch::Broken {
                program_path: program_path.to_string(),
                detail: text::fill(
                    text::EMPTY_FILE_FAILED_DETAIL,
                    &[
                        ("path", &path.display().to_string()),
                        ("error", &error.kind().to_string()),
                    ],
                ),
            });
        }
    }
    Ok(built.args)
}

/// PATH で見つかったものを `probe_args` で起こし、成功で終わらなければその理由（#1944）
fn probe_failure(spec: &ServerSpec, program_path: &str) -> Option<String> {
    let Some(tako_core::lsp::fetch::Fetch::Binary { probe_args, .. }) = spec.fetch else {
        return None;
    };
    if probe_args.is_empty() {
        return None;
    }
    match tako_core::probe::output_with_timeout(
        program_path,
        probe_args,
        tako_core::probe::probe_timeout(),
    ) {
        tako_core::probe::Outcome::Done { status, stderr, .. } if !status.success() => {
            // 理由はサーバの stderr の 1 行目（rustup の「component が無い」）。本文は含まない
            let first = String::from_utf8_lossy(&stderr)
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or_default()
                .chars()
                .take(160)
                .collect::<String>();
            Some(if first.is_empty() {
                format!("exit {}", status.code().unwrap_or(-1))
            } else {
                first
            })
        }
        tako_core::probe::Outcome::Done { .. } => None,
        tako_core::probe::Outcome::TimedOut { waited, .. } => {
            Some(format!("{} 秒で返らない", waited.as_secs()))
        }
        tako_core::probe::Outcome::Failed { reason, .. } => Some(reason),
    }
}

/// 設定
#[derive(Clone)]
pub struct LspConfig {
    pub table: &'static [ServerSpec],
    pub launcher: Launcher,
    pub request_timeout: Duration,
    pub shutdown_timeout: Duration,
    pub idle_grace: Duration,
    pub restart: RestartPolicy,
    /// `Some` なら生の JSON-RPC を `<dir>/<id>.log` へ残す（`TAKO_LSP_DIAG=1`）
    pub raw_log_dir: Option<PathBuf>,
}

impl LspConfig {
    /// 本番の設定（env で値だけを変えられる。**0 / 不正 / 空は既定へ落とす** = #1503）
    pub fn from_env() -> Self {
        Self {
            table: servers::SERVERS,
            launcher: Arc::new(default_launch),
            request_timeout: env_secs("TAKO_LSP_REQUEST_TIMEOUT_SECS")
                .unwrap_or(DEFAULT_REQUEST_TIMEOUT),
            shutdown_timeout: SHUTDOWN_TIMEOUT,
            idle_grace: env_secs("TAKO_LSP_IDLE_GRACE_SECS").unwrap_or(DEFAULT_IDLE_GRACE),
            restart: RestartPolicy::default(),
            raw_log_dir: matches!(
                std::env::var("TAKO_LSP_DIAG").ok().as_deref(),
                Some("1" | "true" | "on")
            )
            .then(|| tako_core::paths::data_dir().map(|d| d.join("lsp")))
            .flatten(),
        }
    }
}

fn env_secs(name: &str) -> Option<Duration> {
    std::env::var(name)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|&n| n > 0)
        .map(Duration::from_secs)
}

/// 編集セッションが持つ LSP とのつながり（UI 側はこれを 1 つ持って [`LspManager::sync`] へ渡す）
#[derive(Debug, Clone, Default)]
pub enum DocLink {
    /// まだ試していない
    #[default]
    Unlinked,
    /// 受け持つサーバが無い / 未導入。`epoch` が進むまで（restart）探し直さない
    Declined { epoch: u64 },
    /// 開いている。最後の 1 つが落ちると `didClose` を送る
    Open(Arc<DocLease>),
}

/// 開いている文書の持ち手 1 つ（編集セッション 1 つにつき 1 つ）。[`Drop`] で持ち手を外し、
/// **最後の持ち手**なら `didClose` と診断の破棄が走る（#1769）
pub struct DocLease {
    shared: Weak<Shared>,
    uri: String,
    /// 持ち手の番号（文書の `holders` の鍵）
    holder: u64,
}

impl std::fmt::Debug for DocLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocLease").field("uri", &self.uri).finish()
    }
}

impl DocLease {
    pub fn uri(&self) -> &str {
        &self.uri
    }
}

impl Drop for DocLease {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade() {
            shared.close(&self.uri, self.holder);
        }
    }
}

/// 言語サーバの束ね（`Clone` は同じ実体を指す）
#[derive(Clone)]
pub struct LspManager {
    shared: Option<Arc<Shared>>,
}

struct Shared {
    config: LspConfig,
    /// 未導入のサーバを取る設定（#1944）。`None` は取らない（`TAKO_1944_LEGACY=1`・テストの既定）
    fetch: Option<FetchConfig>,
    /// 文書を開いた時点で起こすか（#2048。偽 = 隔離起動。[`autostart_from_env`]）
    autostart: bool,
    /// 初期化オプションの上書きを settings.json から読むか（#2035。真 = 本番の [`LspManager::from_env`]。
    /// 起こすたびと `options` のたびに読み直す = 手で直した settings.json も次の起動から効く。
    /// 偽 = テストの manager で、[`LspManager::set_init_overrides`] で渡したものを使う）
    overrides_from_settings: bool,
    inner: Mutex<Inner>,
    /// tako の外で変わったファイルの監視（#2034。全サーバで 1 つ）。
    /// **ロックの順は `watch` → `inner`**（`inner` を持ったまま `watch` を取らない）
    watch: Mutex<WatchHub>,
    /// 自分自身への弱参照（スレッドへ渡す）
    this: Weak<Shared>,
}

#[derive(Default)]
struct Inner {
    servers: BTreeMap<ServerKey, Slot>,
    docs: BTreeMap<String, Doc>,
    diagnostics: DiagnosticsStore,
    /// 診断が変わった文書の URI を UI へ運ぶ（#1679。[`LspManager::diagnostics_events`]）
    events: Option<futures::channel::mpsc::Sender<String>>,
    /// キューが満杯で知らせを捨てた（UI は次に読んだとき全部を読み直す）
    events_overflowed: bool,
    /// 状態が変わったことを UI へ知らせる口（#1944。中身は運ばず起こすだけ = [`LspManager::state_events`]）
    ui_wake: Option<futures::channel::mpsc::Sender<()>>,
    /// 次に起きた UI がつながりを作り直すか（状態が変わった。進捗だけなら偽のまま）
    ui_refresh_wanted: bool,
    /// 未導入と分かったサーバ（ID ごと。restart で消える）
    not_installed: BTreeMap<&'static str, NotInstalled>,
    /// 実行ファイルの解決の結果（ID ごと。#1769 = モジュール冒頭）。**書く口は
    /// [`Shared::remember_resolved`]、捨てる口は [`Shared::forget_resolved`] だけ**（#2746。番犬が名指す）
    resolved: BTreeMap<&'static str, Resolved>,
    /// 解決の覚えの世代（ID ごと。#2746）。覚えを捨てるたびに進め、捨てる前に始まった解決の答えは書かない
    resolved_gen: BTreeMap<&'static str, u64>,
    epoch: u64,
    /// 次に配る持ち手の番号（#1769）
    next_holder: u64,
    /// 打鍵の補完と、選んだ候補の説明の補い（#1682）。列ごとに**生きている要求は 1 つだけ**で、
    /// 次の要求が来たら前の 1 つを `$/cancelRequest` で捨てる
    completion_lane: Inflight,
    resolve_lane: Inflight,
    /// マウスのホバー（#1681）。補完と同じく生きている要求は 1 つだけ
    hover_lane: Inflight,
    /// 次に配る列の番号
    next_ticket: u64,
    /// 未導入のサーバを引き直しているか・最後に引き直した時刻・間隔の中に合図が来たか（#1944）
    rechecking: bool,
    last_recheck: Option<Instant>,
    recheck_pending: bool,
    /// 直前の引き直し 1 巡にかかった時間と、引き直した回数（#1977。次の間隔を決める）
    recheck_cost: Option<Duration>,
    rechecks: u64,
    /// 直前の古い版の片付けの結果（#1977。`tako lsp status` の `fetch.cleanup`）
    last_sweep: Option<(Instant, fetch::Sweep)>,
    /// 初期化オプションの上書き（#2035。サーバ ID ごと。settings から読まない manager だけが使う）
    init_overrides: BTreeMap<String, init_options::Overrides>,
}

/// 取り消し合う要求の列（#1682）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lane {
    /// 打鍵の補完（`textDocument/completion`）
    Completion,
    /// 選んだ候補の説明（`completionItem/resolve`）
    Resolve,
    /// マウスのホバー（`textDocument/hover`。#1681）
    Hover,
}

impl Lane {
    /// `tako lsp status` の `inflight` の名前（#1909）
    const ALL: [(Lane, &'static str); 3] = [
        (Lane::Completion, "completion"),
        (Lane::Resolve, "resolve"),
        (Lane::Hover, "hover"),
    ];
}

/// 列の「いま生きている 1 つ」（#1682）
#[derive(Default)]
struct Inflight {
    /// 生きている要求の番号。これと違う番号の要求は置き換わった
    ticket: u64,
    /// 送ったがまだ答えを受けていない要求（取り消す相手）
    call: Option<(Weak<ServerProcess>, RequestId)>,
    /// 列へ入ってまだ答えを返していない問い合わせの数（#1909。置き換わった古い要求も、抜けるまで
    /// 数える = 取り消しを追い越して読み込みを待ち続けている古い要求が見える）
    running: usize,
}

impl Inner {
    /// 解決の覚えの今の世代（#2746。まだ一度も捨てていなければ 0）
    fn resolved_generation(&self, id: &str) -> u64 {
        self.resolved_gen.get(id).copied().unwrap_or(0)
    }

    fn lane(&mut self, lane: Lane) -> &mut Inflight {
        match lane {
            Lane::Completion => &mut self.completion_lane,
            Lane::Resolve => &mut self.resolve_lane,
            Lane::Hover => &mut self.hover_lane,
        }
    }
}

/// 列へ入った問い合わせ 1 つ（#1909。[`Shared::enter_lane`] が返し、落とすと `inflight` から外れる）
struct LaneCall<'a> {
    shared: &'a Shared,
    lane: Lane,
    ticket: u64,
}

impl LaneCall<'_> {
    fn key(&self) -> (Lane, u64) {
        (self.lane, self.ticket)
    }
}

impl Drop for LaneCall<'_> {
    fn drop(&mut self) {
        let mut inner = self.shared.lock();
        let inflight = inner.lane(self.lane);
        inflight.running = inflight.running.saturating_sub(1);
    }
}

/// 検証用の注入（#1909）: `TAKO_1909_INJECT_HOLD=<ファイル>` があれば、取り消し合う問い合わせは
/// 列の番号を決める**前に**そのファイルができるまで止まる（上限 60 秒）。GUI が要求を背景へ渡してから
/// 背景が走り出すまでの遅れ（background executor が混んでいる）を演じ、その間に UI の取り消しが
/// 入る順序をどの機でも作る（実時間の遅れに任せない）
fn hold_for_injection() {
    let Some(path) = std::env::var_os("TAKO_1909_INJECT_HOLD") else {
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !Path::new(&path).exists() && Instant::now() < deadline {
        std::thread::sleep(super::goto::READY_POLL);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ServerKey {
    id: &'static str,
    root: PathBuf,
}

struct Slot {
    spec: &'static ServerSpec,
    lifecycle: Lifecycle,
    /// spawn のたびに進む。古い世代のスレッドからの知らせは捨てる
    generation: u64,
    process: Option<Arc<ServerProcess>>,
    capabilities: Option<Value>,
    server_info: Option<Value>,
    sync_kind: SyncKind,
    position_encoding: Option<String>,
    /// これまでに起こした回数（偽サーバの「それ以上 spawn しない」の観測にも使う）
    spawn_count: u32,
    last_exit: Option<String>,
    /// 猶予つき停止の取り消し用（文書を開き直したら進める）
    idle_token: u64,
    root_uri: String,
    /// 直近の stderr（プロセスが終わっても `tako lsp logs` で読めるように写しておく）
    last_stderr: Vec<String>,
    /// サーバが知らせた「読み込みが済んだか」（`experimental/serverStatus` の `quiescent`。#1680）。
    /// 送らないサーバは `None` のまま
    quiescent: Option<bool>,
    /// 握手が済んだ時刻（状態を送るサーバかを起動直後の猶予のあいだだけ待って確かめる。#1680）
    running_since: Option<Instant>,
    /// この起動で診断を 1 度でも受けたか（#1977。状態を送らないサーバの読み込みの終わりの合図）
    diagnosed: bool,
    /// 起こした実行ファイルの出どころ（`path` / `override` / `managed`。#1944）と、そのパス・
    /// Node.js で起こしたならその Node.js
    source: Option<&'static str>,
    program_path: Option<String>,
    runtime: Option<String>,
    /// 起こす前提が未設定の理由（前提の側の文）と満たすコマンド（#1951。[`ServerState::Unconfigured`] の
    /// あいだだけ。起こし直すときに捨てる）
    unmet: Option<(String, String)>,
    /// サーバが登録したファイル監視（#2034。プロセスが変わったら捨てる）
    watch: Registrations,
    /// 監視の知らせを送った回数・変化の数・送れなかった変化の数（#2034。起動をまたいで数える）
    watch_sent: (u64, u64, u64),
    /// 隔離起動なので開いても起こさず「止めた」に置いた（#2048。理由の文を替える印。restart・stop で外す）
    autostart_held: bool,
    /// 直近の initialize で送った初期化オプション（#2035。送らなかったら `None`）
    init_options: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncKind {
    None,
    Full,
    Incremental,
}

impl SyncKind {
    fn slug(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Full => "full",
            Self::Incremental => "incremental",
        }
    }
}

struct Doc {
    key: ServerKey,
    language_id: &'static str,
    /// サーバへ送った（= サーバが持っている）本文の写し
    text: String,
    version: i32,
    /// `didOpen` を送った世代。`None` はまだ送っていない
    opened: Option<u64>,
    /// 診断の URI 照合用に正規化した形
    uri_key: String,
    /// 持ち手（編集セッション）ごとに、最後に写しへ取り込んだ**その持ち手のバッファの版**（#1769）。
    /// 空になったら閉じる（[`Self::hidden`] なら閉じない）
    holders: BTreeMap<u64, u64>,
    /// フォルダの形で受け持った仲間（#2113。スケッチの `.h` / `.cpp`）。本体を先に開いてから送る
    member: bool,
    /// 器に仲間が開いているあいだ tako が持つ本体（#2113）。持ち手が空でも閉じず、最後の仲間が
    /// 閉じたら手放す。持ち手が無いあいだの本文はディスクの中身（診断は持ち手のペインにしか出ない）
    hidden: bool,
}

impl Doc {
    /// 利用者の持ち手が無く、tako だけが持っている本体（#2113）
    fn hidden_only(&self) -> bool {
        self.hidden && self.holders.is_empty()
    }
}

/// 持ち手が無い本体へ利用者が加わった印（#2113）。最初の同期で必ず本文を比べる
/// （[`Shared::change`] は版が変わっていない持ち手の同期を送らない）
const UNSYNCED: u64 = u64::MAX;

/// 仲間を開くときに隠れて開く本体（#2113。[`Shared::hidden_main`]）
struct HiddenMain {
    uri: String,
    language_id: &'static str,
    /// ディスクの中身（本体が既に開いていれば読まない = `None`）
    text: Option<String>,
}

#[derive(Clone)]
struct NotInstalled {
    program: String,
    override_env: Option<String>,
    /// 解決のログインシェルを打ち切った（秒。#1769）。`None` は見つからなかった
    timed_out: Option<u64>,
    /// PATH で見つかったが動かなかった（パスと理由。#1944）
    broken: Option<(String, String)>,
    /// サーバは見つかったが伴走の実行ファイルが無い（見つけたサーバのパスと伴走の名前。#1951）
    companion: Option<(String, String)>,
    /// 取りに行って失敗した（#1944）。記録があるあいだは開き直しても自動では取り直さない
    fetch_error: Option<FetchError>,
}

impl NotInstalled {
    /// 解決の答え（見つからない・打ち切った・動かない）から
    fn from_launch(spec: &ServerSpec, launch: Launch) -> Self {
        let mut record = Self {
            program: spec.program.to_string(),
            override_env: None,
            timed_out: None,
            broken: None,
            companion: None,
            fetch_error: None,
        };
        match launch {
            Launch::NotFound {
                program,
                override_env,
            } => {
                record.program = program;
                record.override_env = override_env;
            }
            Launch::TimedOut {
                program,
                waited_secs,
            } => {
                record.program = program;
                record.timed_out = Some(waited_secs);
            }
            Launch::Broken {
                program_path,
                detail,
            } => record.broken = Some((program_path, detail)),
            Launch::CompanionMissing {
                program_path,
                companion,
            } => record.companion = Some((program_path, companion)),
            Launch::Found { .. } => {}
        }
        record
    }
}

/// 解決 1 つぶん（#1769）
struct Resolved {
    launch: Launch,
    /// 引いたときの `shell_activity::epoch`（違えば引き直す）
    activity: u64,
}

impl Resolved {
    /// まだ使えるか: PATH が変わりうる出来事が無く、見つかったパスがまだ実行できる
    fn fresh(&self, activity: u64) -> bool {
        self.activity == activity
            && match &self.launch {
                Launch::Found { program_path, .. } => {
                    tako_core::platform::exe::is_executable_file(Path::new(program_path))
                }
                _ => true,
            }
    }
}

fn to_lsp_version(version: u64) -> i32 {
    i32::try_from(version).unwrap_or(i32::MAX)
}

/// URI の照合用の正規化（`%XX` を解き、Windows のドライブ文字を小文字へ）。
/// サーバが返す URI はこちらが送った綴りと符号化の流儀が違いうる（`%3A` / `C:`）
fn uri_key(uri: &str) -> String {
    let bytes = uri.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let mut decoded = String::from_utf8_lossy(&out).into_owned();
    if let Some(rest) = decoded.strip_prefix("file:///") {
        let rb = rest.as_bytes();
        if rb.len() >= 2 && rb[0].is_ascii_alphabetic() && rb[1] == b':' {
            // 切り出し安全: 先頭 1 バイトは直前で確かめた ASCII の英字
            decoded = format!("file:///{}{}", rest[..1].to_ascii_lowercase(), &rest[1..]);
        }
    }
    decoded
}

impl LspManager {
    /// 設定を渡して作る（未導入のサーバは取らない = #1678 の振る舞い）。
    /// `TAKO_1007_LEGACY=1` なら何もしない manager になる
    pub fn new(config: LspConfig) -> Self {
        Self::with_fetch(config, None)
    }

    /// 取得の設定も渡して作る（#1944。`None` なら取らない）。開いた時点で起こす
    pub fn with_fetch(config: LspConfig, fetch: Option<FetchConfig>) -> Self {
        Self::with_autostart(config, fetch, true)
    }

    /// 開いた時点で起こすかも渡して作る（#2048。偽なら開いた器を「止めた」に置き、restart で起こす）
    pub fn with_autostart(config: LspConfig, fetch: Option<FetchConfig>, autostart: bool) -> Self {
        Self::build(config, fetch, autostart, false)
    }

    fn build(
        config: LspConfig,
        fetch: Option<FetchConfig>,
        autostart: bool,
        overrides_from_settings: bool,
    ) -> Self {
        if legacy() {
            return Self::disabled();
        }
        let shared = Arc::new_cyclic(|this: &Weak<Shared>| {
            // #2034: まとめた変化をサーバへ振り分ける（manager が消えたら何もしない）
            let weak = this.clone();
            let on_batch: file_watch::BatchHandler = Arc::new(move |batch| {
                if let Some(shared) = weak.upgrade() {
                    shared.on_watched_files(batch);
                }
            });
            Shared {
                config,
                fetch,
                autostart,
                overrides_from_settings,
                inner: Mutex::new(Inner::default()),
                watch: Mutex::new(WatchHub::new(on_batch)),
                this: this.clone(),
            }
        });
        // #1944 / #1823 の 2: シェル統合の合図で、未導入のサーバを引き直す（manager が消えたら外れる）
        let weak = Arc::downgrade(&shared);
        tako_core::shell_activity::subscribe(move || match weak.upgrade() {
            Some(shared) => {
                shared.on_shell_activity();
                true
            }
            None => false,
        });
        Self {
            shared: Some(shared),
        }
    }

    /// 本番の設定で作る（未導入のサーバは data dir へ取る。#1944）。隔離起動は自動で起こさず取らない（#2048）
    /// 初期化オプションの上書きは settings.json の `lsp_init_options` から読む（#2035）
    pub fn from_env() -> Self {
        Self::build(
            LspConfig::from_env(),
            FetchConfig::from_env(),
            autostart_from_env(),
            true,
        )
    }

    /// 何もしない manager
    pub fn disabled() -> Self {
        Self { shared: None }
    }

    pub fn is_enabled(&self) -> bool {
        self.shared.is_some()
    }

    /// 編集セッション 1 つぶんを同期する（UI スレッドから打鍵のたびに呼んでよい）。
    ///
    /// 編集していなければつながりを外す（= `didClose`）。開いていれば差分を送り、
    /// まだなら受け持つサーバを探して開く
    pub fn sync(&self, link: &mut DocLink, editing: bool, path: &Path, text: &str, version: u64) {
        let Some(shared) = &self.shared else {
            return;
        };
        if !editing {
            *link = DocLink::Unlinked;
            return;
        }
        match link {
            DocLink::Open(lease) => shared.change(lease, text, version),
            DocLink::Declined { epoch } if *epoch == shared.lock().epoch => {}
            _ => *link = shared.open(path, text, version),
        }
    }

    /// 状態（`tako lsp status`）。`name` はサーバの ID（省略で全部）
    pub fn status(&self, name: Option<&str>) -> Value {
        let Some(shared) = &self.shared else {
            return disabled_status();
        };
        shared.status(name)
    }

    /// 検出表と解決結果（`tako lsp servers`）。**実行ファイルを探すので待ちうる**
    pub fn servers(&self) -> Value {
        let Some(shared) = &self.shared else {
            return disabled_status();
        };
        shared.servers()
    }

    /// 止めて起こし直す（`tako lsp restart`）。未導入・諦めた・止めたも対象
    pub fn restart(&self, name: Option<&str>) -> Value {
        let Some(shared) = &self.shared else {
            return disabled_status();
        };
        shared.restart(name)
    }

    /// 起こす前提（`.ino` の基板 = `sketch.yaml`）を変えたので、**前提つきの器のうちルートが `root` の
    /// ものだけ**を起こし直す（#1952。基板を選んだ直後）。未設定（unconfigured）なら確かめ直して起き、
    /// 動いていれば新しい基板で組み直す。文書を開いていなければ器が無いので何もしない。**待たない**
    /// （起こすのは背景）。他のスケッチ・前提の無いサーバ（clangd 等）は触らない
    pub fn restart_requiring(&self, root: &Path) -> Value {
        let Some(shared) = &self.shared else {
            return disabled_status();
        };
        shared.restart_requiring(root)
    }

    /// 初期化オプションの既定・上書き・実効値（`tako lsp options`。#2035）。`set` があれば先に当てる
    /// （キー → 値。`null` で消す = 表の既定へ戻す。`name` が要る = 呼び手が検査する）。効くのは
    /// 次に起こしたときから（動いているサーバは `running[].current` が偽になる）
    pub fn options(
        &self,
        name: Option<&str>,
        set: Option<&Map<String, Value>>,
    ) -> Result<Value, String> {
        let Some(shared) = &self.shared else {
            return Ok(disabled_status());
        };
        shared.options(name, set)
    }

    /// 初期化オプションの上書きを渡す（#2035。settings.json を読まない manager = テスト用。
    /// 本番の [`Self::from_env`] は起こすたびに settings.json を読むので、これを呼んでも使わない）
    pub fn set_init_overrides(&self, overrides: BTreeMap<String, init_options::Overrides>) {
        if let Some(shared) = &self.shared {
            shared.lock().init_overrides = overrides;
        }
    }

    /// 止める（`tako lsp stop`）。restart まで自動では起こさない
    pub fn stop(&self, name: Option<&str>) -> Value {
        let Some(shared) = &self.shared else {
            return disabled_status();
        };
        shared.stop(name)
    }

    /// 未導入のサーバを data dir へ取る（`tako lsp install`。#1944）。`name` 省略で表の取れるもの全部。
    /// **待つ**（ネットワーク）: dispatch は offload で、GUI の「入れる」は背景で呼ぶ。
    /// グローバルに入っていれば取らない。取れたら、その言語の文書を待っている未導入のサーバを起こす
    pub fn install(&self, name: Option<&str>) -> Value {
        let Some(shared) = &self.shared else {
            return disabled_status();
        };
        shared.install(name)
    }

    /// 編集している文書を受け持つサーバの、画面に出す状態（#1944）。**待たない**（ロックを短く取るのと
    /// 置き場の印の stat だけ。UI スレッドで描くたびに呼んでよい）。受け持つサーバが無い・まだ
    /// 起こしていなければ `None`
    pub fn document_server(&self, path: &Path) -> Option<DocumentServer> {
        self.shared.as_ref()?.document_server(path)
    }

    /// 文書を受け持つ行（#2113）。**開いている文書は開いたときに決めた器**（ファイルシステムを見ない）、
    /// 開いていなければ表の解決（スケッチの `.h` / `.cpp` はフォルダの形を見る）。「この文書に言語サーバが
    /// 付くか・どれか」を問う側（dispatch の整形・名前の変更）はここを通す（表を直接引き直さない）。
    /// LSP を止めていても表の答えを返す
    pub fn resolve(&self, path: &Path) -> Option<servers::Resolved<'static>> {
        match &self.shared {
            Some(shared) => shared.resolve_document(path),
            None => servers::resolve(path),
        }
    }

    /// stderr の直近の行（`tako lsp logs`）
    pub fn logs(&self, name: Option<&str>) -> Value {
        let Some(shared) = &self.shared else {
            return disabled_status();
        };
        shared.logs(name)
    }

    /// 全サーバを止める（GUI の終了経路）。`deadline` を過ぎたら残りは kill
    pub fn shutdown_all(&self, deadline: Duration) {
        if let Some(shared) = &self.shared {
            shared.shutdown_all(deadline);
        }
    }

    /// その文書の診断の数（#1679 の受け入れ条件「閉じたら 0」の観測口）
    pub fn diagnostics_count(&self, path: &Path) -> usize {
        let Some(shared) = &self.shared else {
            return 0;
        };
        let uri = tako_core::file_uri::from_path(path);
        shared.lock().diagnostics.count(&uri)
    }

    /// 保持している診断の総数と URI の数（#1679。閉じたペインのぶんが残っていないかの観測口）
    pub fn diagnostics_retained(&self) -> (usize, usize) {
        let Some(shared) = &self.shared else {
            return (0, 0);
        };
        let inner = shared.lock();
        (inner.diagnostics.total(), inner.diagnostics.uri_count())
    }

    /// 開いている文書 1 つの診断（#1679）。`uri` は [`DocLease::uri`]。
    /// 開いていない URI は `None`（まだ publish が無ければ空の診断で返す）
    pub fn document_diagnostics(&self, uri: &str) -> Option<DocumentDiagnostics> {
        let shared = self.shared.as_ref()?;
        let inner = shared.lock();
        let doc = inner.docs.get(uri)?;
        let state = inner
            .servers
            .get(&doc.key)
            .map_or(ServerState::Starting, |slot| slot.lifecycle.state);
        Some(DocumentDiagnostics {
            server: doc.key.id,
            server_state: state.slug(),
            diagnostics: inner.diagnostics.get(uri).unwrap_or_default(),
        })
    }

    /// 「この文書の診断が変わった」の知らせを受け取る口（#1679。UI が 1 つだけ持つ）。
    ///
    /// 上限 [`DIAGNOSTICS_EVENT_CAPACITY`] の bounded channel。運ぶのは URI だけで、
    /// 中身は受けた側が [`Self::document_diagnostics`] で読む（同じ URI が何度来ても
    /// 最新を 1 回読めば済む）。溢れた回は [`Self::take_events_overflow`] が `true` を返す。
    /// 呼ぶたびに前の口は閉じる。無効な manager（`TAKO_1007_LEGACY=1`）は `None`
    pub fn diagnostics_events(&self) -> Option<futures::channel::mpsc::Receiver<String>> {
        let shared = self.shared.as_ref()?;
        let (tx, rx) = futures::channel::mpsc::channel(DIAGNOSTICS_EVENT_CAPACITY);
        let mut inner = shared.lock();
        inner.events = Some(tx);
        inner.events_overflowed = false;
        Some(rx)
    }

    /// 状態が変わったことの知らせを受け取る口（#1944。UI が 1 つだけ持つ）。中身は運ばず起こすだけで
    /// （容量 1 = 満杯ならもう起こしてある）、起きた UI は [`Self::take_refresh_wanted`] が真なら
    /// 編集セッションを同期し直してから描き直し、偽なら描き直すだけ（取得の進捗）。
    /// 呼ぶたびに前の口は閉じる。無効な manager（`TAKO_1007_LEGACY=1`）は `None`
    pub fn state_events(&self) -> Option<futures::channel::mpsc::Receiver<()>> {
        let shared = self.shared.as_ref()?;
        let (tx, rx) = futures::channel::mpsc::channel(0);
        shared.lock().ui_wake = Some(tx);
        Some(rx)
    }

    /// 状態が変わって UI がつながりを作り直すべきか（読むと倒れる。#1944）
    pub fn take_refresh_wanted(&self) -> bool {
        let Some(shared) = &self.shared else {
            return false;
        };
        std::mem::take(&mut shared.lock().ui_refresh_wanted)
    }

    /// キューが溢れて知らせを捨てたか（読むと倒れる）。`true` なら全文書を読み直す
    pub fn take_events_overflow(&self) -> bool {
        let Some(shared) = &self.shared else {
            return false;
        };
        std::mem::take(&mut shared.lock().events_overflowed)
    }

    /// 動いているサーバの pid（テストと診断用）
    pub fn server_pids(&self) -> Vec<u32> {
        let Some(shared) = &self.shared else {
            return Vec::new();
        };
        shared
            .lock()
            .servers
            .values()
            .filter_map(|slot| slot.process.as_ref().map(|p| p.pid()))
            .collect()
    }

    /// 定義ジャンプの問い合わせ（#1680）。**背景スレッドから呼ぶ**（サーバの起動と応答を待つ。
    /// 上限は `request.timeout`）。
    ///
    /// 文書が開いていなければ（編集モードでないプレビューから ⌘クリックした）、**問い合わせの
    /// あいだだけ** `didOpen` し（本文は `request.document` = 編集セッションの全文、無ければ
    /// ディスクの中身）、答えを受けたら `didClose` する。
    /// 「開いただけではサーバを起こさない」（設計書 §16-2）は保ったまま、利用者が明示的に
    /// 問い合わせたときだけ起こす
    pub fn goto(&self, request: &GotoRequest) -> Result<GotoAnswer, GotoError> {
        match &self.shared {
            Some(shared) => shared.goto(request),
            None => Err(GotoError::Disabled),
        }
    }

    /// 整形の問い合わせ（#1683）。**背景スレッドから呼ぶ**（サーバの起動と応答を待つ。
    /// 上限は `request.timeout`）。
    ///
    /// サーバが見ている本文（送った写し）を `request.text` に揃えてから頼み（打鍵の直後で
    /// 同期がまだ・同じファイルの別のペインが編集した、のどちらでも答えの座標がずれない）、
    /// 答えを待つあいだに写しが変わったら [`FormatError::Stale`] で返す。文書が開いていなければ
    /// 定義ジャンプと同じく問い合わせのあいだだけ `didOpen` する。答えは並べて最小にし、
    /// 範囲の整形なら範囲の外を変えない形へ収めて返す（当てるのは呼び手）
    pub fn format(&self, request: &FormatRequest) -> Result<FormatAnswer, FormatError> {
        match &self.shared {
            Some(shared) => shared.format(request),
            None => Err(FormatError::Lsp(GotoError::Disabled)),
        }
    }

    /// ホバーの問い合わせ（#1681）。**背景スレッドから呼ぶ**（サーバの起動と応答を待つ。
    /// 上限は `request.timeout`）。
    ///
    /// `request.superseding`（GUI のマウス）の要求は、次の `superseding` の要求が来た時点で
    /// `$/cancelRequest` を送って捨て、待っていた側は [`HoverError::Superseded`] で返る
    /// （なぞったあとの古い要求の答えを待たない）。`request.open` が偽（マウス）なら、文書が
    /// 開いていなければ問い合わせずに [`HoverError::NotOpen`]（乗せただけでサーバを起こさない）。
    /// 真（CLI / MCP・メニュー）なら定義ジャンプと同じく問い合わせのあいだだけ `didOpen` する
    pub fn hover(&self, request: &HoverRequest) -> Result<HoverAnswer, HoverError> {
        match &self.shared {
            Some(shared) => shared.hover(request),
            None => Err(GotoError::Disabled.into()),
        }
    }

    /// 参照検索・呼び出し階層・型階層の問い合わせ（#1685）。**背景スレッドから呼ぶ**（サーバの
    /// 起動と応答を待つ。上限は `request.timeout`）。
    ///
    /// 起こし方は定義ジャンプと同じ（開いていなければ問い合わせのあいだだけ `didOpen`）。
    /// 階層は prepare の根それぞれを 1 段だけ展開して返す（GUI のツリーが開いた形で出る）。
    /// 読み込み中のサーバの空の答えは済むのを待って問い直す（定義ジャンプと同じ #1930 の判定）
    pub fn xref(&self, request: &XrefRequest) -> Result<XrefAnswer, GotoError> {
        match &self.shared {
            Some(shared) => shared.xref(request),
            None => Err(GotoError::Disabled),
        }
    }

    /// 階層ツリーの 1 段の展開（#1685。**背景スレッドから呼ぶ**。上限は `request.timeout`）。
    /// 結果を問い合わせた文書を受け持つサーバへ、受けた要素をそのまま送り返す
    pub fn xref_expand(&self, request: &ExpandRequest) -> Result<ExpandAnswer, GotoError> {
        match &self.shared {
            Some(shared) => shared.xref_expand(request),
            None => Err(GotoError::Disabled),
        }
    }

    /// 名前の変更の問い合わせ（#1686）。**背景スレッドから呼ぶ**（サーバの起動と応答を待つ。
    /// 上限は `request.timeout`）。
    ///
    /// `request.document` があればサーバが見ている本文をそれに揃えてから頼む（整形と同じ）。
    /// `prepareProvider` を申告したサーバには先に `prepareRename` を送り、断られたら `rename` を送らない
    /// （[`RenameError::Rejected`]。読み込み中に返った断りは済むのを待って 1 回だけ問い直す = 定義ジャンプの
    /// 空の答えと同じ判定）。答えの `WorkspaceEdit` はファイルごとの箇所と場所・頼んだファイルへの書き換え・
    /// 段階 1 で当てられない理由へ直して返す（**ここでは何も当てない**。当てるのは dispatch）
    pub fn rename(&self, request: &RenameRequest) -> Result<RenameAnswer, RenameError> {
        match &self.shared {
            Some(shared) => shared.rename(request),
            None => Err(RenameError::Lsp(GotoError::Disabled)),
        }
    }

    /// マウスのホバーの取り消しの番号を**UI スレッドで**先に取る（#1893。列の前の要求は取り消す）。
    /// 要求の `ticket` に載せると、背景で番号を取り直さない = この後の `cancel_hover` を追い越さない。
    /// LSP を止めていれば `None`。**待たない**（ロックを短く取るだけ）
    pub fn reserve_hover(&self) -> Option<u64> {
        self.shared
            .as_ref()
            .map(|shared| shared.supersede(Lane::Hover))
    }

    /// 待っているマウスのホバーを捨てる（カードを閉じた・識別子から外れた。#1681）
    pub fn cancel_hover(&self) {
        if let Some(shared) = &self.shared {
            shared.supersede(Lane::Hover);
        }
    }

    /// この文書が言語サーバにつながっているか（#1681。マウスのホバーの入口が、サーバを
    /// 起こさない文書で背景の問い合わせを立てないために見る。ロックを短く取るだけ）
    pub fn has_document(&self, path: &Path) -> bool {
        let Some(shared) = &self.shared else {
            return false;
        };
        let uri = tako_core::file_uri::from_path(path);
        shared.lock().docs.contains_key(&uri)
    }

    /// この文書を受け持つサーバが起動中か、プロジェクトを読み込み中か（#1869。補完の一覧の
    /// 代わりに「読み込み中」を出すかを、打鍵の問い合わせを出すときに GUI が見る）。
    /// **待たない**（ロックを短く取るだけ）。文書が開いていなければ偽（サーバを起こさない）
    pub fn server_loading(&self, path: &Path) -> bool {
        let Some(shared) = &self.shared else {
            return false;
        };
        let uri = tako_core::file_uri::from_path(path);
        let inner = shared.lock();
        inner
            .docs
            .get(&uri)
            .and_then(|doc| inner.servers.get(&doc.key))
            .is_some_and(|slot| {
                matches!(
                    slot.lifecycle.state,
                    ServerState::Starting | ServerState::Fetching
                ) || slot_loading(slot)
            })
    }

    /// 補完の問い合わせ（#1682）。**背景スレッドから呼ぶ**（サーバの起動と応答を待つ。
    /// 上限は `request.timeout`）。
    ///
    /// `request.superseding`（GUI の打鍵）の要求は、次の `superseding` の要求が来た時点で
    /// `$/cancelRequest` を送って捨て、待っていた側は [`CompletionError::Superseded`] で返る
    /// （打鍵のたびに投げた古い要求の答えを待たない）。文書が開いていなければ定義ジャンプと
    /// 同じく問い合わせのあいだだけ `didOpen` する。サーバが読み込み中で空を返したら、打鍵の
    /// 要求も含めて済むのを待って問い直す（#1869。上限に当たれば [`CompletionError::Loading`]）
    pub fn completion(
        &self,
        request: &CompletionRequest,
    ) -> Result<CompletionAnswer, CompletionError> {
        match &self.shared {
            Some(shared) => shared.completion(request),
            None => Err(GotoError::Disabled.into()),
        }
    }

    /// 打鍵の補完の取り消しの番号を**UI スレッドで**先に取る（#1909。列の前の要求は取り消す）。
    /// 要求の `ticket` に載せると、背景で番号を取り直さない = この後の `cancel_completion` を
    /// 追い越さない（ホバーの [`Self::reserve_hover`] と同じ口）。LSP を止めていれば `None`。
    /// **待たない**（ロックを短く取るだけ）
    pub fn reserve_completion(&self) -> Option<u64> {
        self.shared
            .as_ref()
            .map(|shared| shared.supersede(Lane::Completion))
    }

    /// 説明の補いの取り消しの番号を**UI スレッドで**先に取る（#1909。前の説明の要求は取り消す）。
    /// [`Self::resolve_completion`] の `ticket` に渡す。**待たない**
    pub fn reserve_resolve(&self) -> Option<u64> {
        self.shared
            .as_ref()
            .map(|shared| shared.supersede(Lane::Resolve))
    }

    /// 選んだ候補の説明を補う（`completionItem/resolve`。#1682）。**背景スレッドから呼ぶ**。
    /// 文書が開いている（編集中の）ときだけ。前の説明の要求は取り消す（選択を動かすたびに投げる）。
    /// `ticket` は UI が先に取った番号（[`Self::reserve_resolve`]。#1909）で、`None` なら背景で取る
    pub fn resolve_completion(
        &self,
        path: &Path,
        item: &Value,
        ticket: Option<u64>,
    ) -> Result<Value, CompletionError> {
        match &self.shared {
            Some(shared) => shared.resolve_completion(path, item, ticket),
            None => Err(GotoError::Disabled.into()),
        }
    }

    /// 打鍵の補完と説明の要求を捨てる（一覧を閉じた。#1682）。答えを待っていれば
    /// `$/cancelRequest` を送る。**待たない**（UI スレッドから呼んでよい）
    pub fn cancel_completion(&self) {
        if let Some(shared) = &self.shared {
            shared.supersede(Lane::Completion);
            shared.supersede(Lane::Resolve);
        }
    }

    /// 右クリックメニューに出す項目を決める能力（#1684）。**待たない**（右クリックのたびに
    /// UI スレッドから呼ぶ。ロックを短く取り、ルートの検出 = 数十回の stat だけ）。
    ///
    /// 開いている文書ならその文書のサーバ、開いていなければ文書を開いたときと同じ規則
    /// （検出表 + ルート）で決まるサーバの申告を読む。**サーバを起こさない**
    pub fn menu_capabilities_now(&self, path: &Path) -> MenuCapabilities {
        match &self.shared {
            Some(shared) => shared.menu_capabilities_now(path),
            None => MenuCapabilities::Failed(GotoError::Disabled),
        }
    }

    /// 同じく、まだ握手していなければ**問い合わせのあいだだけ**文書を開いてサーバを起こし、
    /// 握手を待つ（#1684。**背景スレッドから呼ぶ**。上限は `request.timeout`）。
    /// 起こし方は定義ジャンプと同じ（設計書 §16-2: 利用者が明示的に問い合わせたときだけ起こす）
    pub fn menu_capabilities(
        &self,
        request: &MenuRequest,
    ) -> Result<(&'static str, Value), GotoError> {
        match &self.shared {
            Some(shared) => shared.menu_capabilities(request),
            None => Err(GotoError::Disabled),
        }
    }

    /// その文書を受け持つサーバが申告した補完のきっかけの文字（`.` / `:` 等。#1682）。
    /// まだ握手していなければ空。**待たない**（打鍵のたびに UI スレッドから呼ぶ）
    pub fn completion_trigger_characters(&self, path: &Path) -> Vec<String> {
        let Some(shared) = &self.shared else {
            return Vec::new();
        };
        let uri = tako_core::file_uri::from_path(path);
        let inner = shared.lock();
        inner
            .docs
            .get(&uri)
            .and_then(|doc| inner.servers.get(&doc.key))
            .and_then(|slot| slot.capabilities.as_ref())
            .map(comp::trigger_characters)
            .unwrap_or_default()
    }
}

/// 編集セッションを持つプレビューペイン 1 つと、言語サーバとのつながり（#1679）。
///
/// ペイン → 文書の対応を知っているのは GUI（`EditState` が [`DocLink`] を持つ）なので、
/// `ControlHost::lsp_documents` がこれを返し、`tako lsp diagnostics` はこれで
/// ペインから URI を引いて [`LspManager::document_diagnostics`] を読む
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspDocument {
    pub pane: u64,
    pub path: String,
    pub editing: bool,
    /// 開いている文書の URI（[`DocLink::Open`]）。つながっていなければ `None`
    pub uri: Option<String>,
    /// そのペインがいま波線として描いている診断の数（GUI の写し = `EditState::diagnostics`。#1769）。
    /// 表（manager）の数と同じになっていれば、そのペインに診断が出ている
    pub drawn: usize,
}

impl LspDocument {
    pub fn new(pane: u64, path: String, editing: bool, link: &DocLink) -> Self {
        let uri = match link {
            DocLink::Open(lease) => Some(lease.uri().to_string()),
            _ => None,
        };
        Self {
            pane,
            path,
            editing,
            uri,
            drawn: 0,
        }
    }

    /// 描いている診断の数を添える（#1769）
    pub fn with_drawn(mut self, drawn: usize) -> Self {
        self.drawn = drawn;
        self
    }
}

/// 開いている文書 1 つの診断と、受け持つサーバ（[`LspManager::document_diagnostics`]）
#[derive(Debug, Clone)]
pub struct DocumentDiagnostics {
    /// 検出表の ID
    pub server: &'static str,
    /// サーバの状態（`tako lsp status` の `state` と同じ綴り）
    pub server_state: &'static str,
    pub diagnostics: DocDiagnostics,
}

/// 編集している文書を受け持つサーバの、画面に出す状態（[`LspManager::document_server`]。#1944）
#[derive(Debug, Clone)]
pub struct DocumentServer {
    /// 検出表の ID
    pub id: &'static str,
    pub state: ServerState,
    /// 稼働しているがプロジェクトを読み込み中（`tako lsp status` の `loading` と同じ判定）
    pub loading: bool,
    /// 取っている最中の様子（状態が未導入でも `tako lsp install` が取っていれば出る）
    pub fetch: Option<fetch::ProgressSnapshot>,
    /// 未導入・諦めた・止めたの理由と次の一手（`tako lsp status` と同じ文）
    pub reason: Option<String>,
    pub next_step: Option<String>,
    /// tako が取って入れられる（この OS / CPU 向けの取得物があり、取得を止めていない）
    pub can_install: bool,
    /// 取りに行って失敗した
    pub fetch_failed: bool,
    /// 隔離起動なので自動では起こさずにいる（#2048。状態は「止めた」）
    pub held: bool,
}

/// 診断が変わった知らせを UI へ積む（満杯なら捨てて印を立てる。待たない）
fn notify_diagnostics(inner: &mut Inner, uri: &str) {
    let Some(tx) = inner.events.as_mut() else {
        return;
    };
    if let Err(error) = tx.try_send(uri.to_string()) {
        if error.is_full() {
            inner.events_overflowed = true;
        } else {
            // 受け手が居なくなった
            inner.events = None;
        }
    }
}

/// 状態が変わったことを UI へ知らせる（#1944。つながりの作り直し + 描き直し）
fn notify_refresh(inner: &mut Inner) {
    inner.ui_refresh_wanted = true;
    wake_ui(inner);
}

/// 取得の進捗が動いたことを UI へ知らせる（#1944。描き直しだけ）
fn notify_redraw(inner: &mut Inner) {
    wake_ui(inner);
}

/// UI を起こす（待たない。満杯 = もう起こしてあるので捨ててよい）
fn wake_ui(inner: &mut Inner) {
    let Some(tx) = inner.ui_wake.as_mut() else {
        return;
    };
    if let Err(error) = tx.try_send(()) {
        if error.is_disconnected() {
            inner.ui_wake = None;
        }
    }
}

/// そのサーバが受け持つ文書の診断を捨てる（サーバが止まった / 落ちた / 起こし直す。
/// 古いサーバの診断を次の publish まで残すと、直したのに消えない波線になる）
fn forget_diagnostics_of(inner: &mut Inner, key: &ServerKey) {
    let uris: Vec<String> = inner
        .docs
        .iter()
        .filter(|(_, d)| d.key == *key)
        .map(|(uri, _)| uri.clone())
        .collect();
    for uri in uris {
        if inner.diagnostics.forget(&uri) {
            notify_diagnostics(inner, &uri);
        }
    }
}

fn disabled_status() -> Value {
    json!({
        "enabled": false,
        "reason": text::DISABLED_REASON.text(),
        "servers": [],
    })
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn arc(&self) -> Option<Arc<Shared>> {
        self.this.upgrade()
    }

    fn step(&self, slot: &mut Slot, event: Event) -> Action {
        let (next, action) = slot.lifecycle.step(event, self.config.restart);
        slot.lifecycle = next;
        action
    }

    /// 文書を開いた（[`Event::Open`]）。自動で起こさない manager（#2048 = 隔離起動）は、未起動の器を
    /// 起こさずに「止めた」へ置く（利用者の stop と同じ遷移 = restart で起きる。理由の文だけ替える）。
    /// 未起動以外（restart で起こした後の前提の確かめ直し等）は従来どおり
    fn step_open(&self, slot: &mut Slot, key: &ServerKey) -> Action {
        if self.autostart || slot.lifecycle.state != ServerState::NotStarted {
            return self.step(slot, Event::Open);
        }
        let action = self.step(slot, Event::UserStop);
        slot.autostart_held = true;
        crate::diag::persist_log(&format!(
            "LSP 自動起動を見送り（隔離起動。#2048）: server={} 起こすには tako lsp restart",
            key.id
        ));
        action
    }

    // --- 文書 ---------------------------------------------------------------

    fn open(&self, path: &Path, text: &str, version: u64) -> DocLink {
        let epoch = self.lock().epoch;
        let Some(resolved) = self.resolve_document(path) else {
            return DocLink::Declined { epoch };
        };
        let spec = resolved.spec;
        if self.lock().not_installed.contains_key(spec.id) {
            return DocLink::Declined { epoch };
        }
        // ファイルシステムを数十回 stat するだけ（git は起こさない）なのでロックの外で
        let root = root::find_root(spec, path);
        let uri = tako_core::file_uri::from_path(path);
        let key = ServerKey {
            id: spec.id,
            root: root.clone(),
        };
        // #2113: フォルダの形の仲間（スケッチの `.h` / `.cpp`）は、サーバが本体を先に開いた順でないと
        // 正しく解けない（実測）。本体が開いていなければディスクから読んで隠れて開く（読むのはロックの外で）
        let main = self.hidden_main(spec, path, &uri);
        let mut guard = self.lock();
        let inner = &mut *guard;
        let holder = inner.next_holder;
        inner.next_holder = inner.next_holder.wrapping_add(1);
        let lease = |uri: String| {
            DocLink::Open(Arc::new(DocLease {
                shared: self.this.clone(),
                uri,
                holder,
            }))
        };
        // #1769: 同じファイルを別のペインが開いていれば、その文書の持ち手に加わるだけ
        // （didOpen は送らない。本文は自分が編集したときに送る = 相手の未保存の編集を上書きしない）
        if let Some(doc) = inner.docs.get_mut(&uri) {
            // #2113: tako だけが持っていた本体（中身はディスク）なら、利用者の本文をこの場で比べて送る
            let adopt = doc.hidden_only();
            doc.holders
                .insert(holder, if adopt { UNSYNCED } else { version });
            drop(guard);
            let link = lease(uri);
            if let (true, DocLink::Open(joined)) = (adopt, &link) {
                self.change(joined, text, version);
            }
            return link;
        }
        inner.docs.insert(
            uri.clone(),
            Doc {
                key: key.clone(),
                language_id: resolved.language_id,
                text: text.to_string(),
                version: to_lsp_version(version),
                opened: None,
                uri_key: uri_key(&uri),
                holders: BTreeMap::from([(holder, version)]),
                member: main.is_some(),
                hidden: false,
            },
        );
        // 本体: 利用者が開いていれば tako も持つ印だけ、開いていなければディスクの中身で（持ち手なし）
        let main_uri = match main {
            Some(HiddenMain {
                uri: main_uri,
                language_id,
                text,
            }) => match inner.docs.get_mut(&main_uri) {
                Some(doc) if doc.key == key => {
                    doc.hidden = true;
                    Some(main_uri)
                }
                // 別の器の文書（開いた後で形が変わった）には触らない
                Some(_) => None,
                None => text.map(|text| {
                    inner.docs.insert(
                        main_uri.clone(),
                        Doc {
                            key: key.clone(),
                            language_id,
                            text,
                            version: 0,
                            opened: None,
                            uri_key: uri_key(&main_uri),
                            holders: BTreeMap::new(),
                            member: false,
                            hidden: true,
                        },
                    );
                    main_uri
                }),
            },
            None => None,
        };
        let slot = inner
            .servers
            .entry(key.clone())
            .or_insert_with(|| Slot::new(spec, &root));
        // 猶予つきの停止を取り消す
        slot.idle_token = slot.idle_token.wrapping_add(1);
        match self.step_open(slot, &key) {
            Action::Spawn => self.begin_spawn(slot, &key, None),
            _ => {
                if slot.lifecycle.state == ServerState::Running {
                    let generation = slot.generation;
                    if let Some(process) = slot.process.clone() {
                        // 本体を先に（まだこの世代へ送っていなければ）
                        for uri in main_uri.iter().chain(std::iter::once(&uri)) {
                            if let Some(doc) = inner.docs.get_mut(uri) {
                                if doc.opened != Some(generation) {
                                    send_did_open(&process, uri, doc, generation);
                                }
                            }
                        }
                    }
                }
            }
        }
        lease(uri)
    }

    /// 文書を受け持つ行（#2113）。**開いている文書は開いたときに決めた行**（フォルダの形はファイル
    /// システムを見るので、開いた後で本体を足し引きすると表の答えが変わる = ホバー・補完・帯が開いた
    /// 器と別の行を指す。開いている文書はファイルシステムも見ない）。開いていなければ表の解決
    fn resolve_document(&self, path: &Path) -> Option<servers::Resolved<'static>> {
        let uri = tako_core::file_uri::from_path(path);
        let recorded = self
            .lock()
            .docs
            .get(&uri)
            .map(|doc| (doc.key.id, doc.language_id));
        match recorded {
            Some((id, language_id)) => servers::find_in(self.config.table, id)
                .map(|spec| servers::Resolved { spec, language_id }),
            None => servers::resolve_in(self.config.table, path),
        }
    }

    /// 仲間を開くときに隠れて開く本体（#2113）。仲間でない・仲間が既に開いていれば `None`。
    /// 本体が開いていなければディスクの中身を読む（読めなければ本文は `None` = 仲間だけを開く）
    fn hidden_main(&self, spec: &'static ServerSpec, path: &Path, uri: &str) -> Option<HiddenMain> {
        let main = servers::folder_main(spec, path)?;
        let extension = main.extension()?.to_str()?;
        let language_id = spec
            .documents
            .iter()
            .find(|kind| kind.extension.eq_ignore_ascii_case(extension))?
            .language_id;
        let main_uri = tako_core::file_uri::from_path(&main);
        let already = {
            let inner = self.lock();
            if inner.docs.contains_key(uri) {
                return None;
            }
            inner.docs.contains_key(&main_uri)
        };
        let text = (!already)
            .then(|| std::fs::read(&main).ok())
            .flatten()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        Some(HiddenMain {
            uri: main_uri,
            language_id,
            text,
        })
    }

    /// 開いている文書へ持ち手として加わる（本文は送らない。#1769 の共有と同じ）。
    /// 開いていなければ `None`（確かめと加わるのを 1 回のロックで行う = すれ違いで閉じた文書へ
    /// 空の本文で開き直さない）
    fn join(&self, uri: &str) -> Option<Arc<DocLease>> {
        let mut guard = self.lock();
        let inner = &mut *guard;
        let doc = inner.docs.get_mut(uri)?;
        let holder = inner.next_holder;
        inner.next_holder = inner.next_holder.wrapping_add(1);
        // 版は文書の今の版（この持ち手は同期しない = change を呼ばない）
        doc.holders
            .insert(holder, u64::try_from(doc.version).unwrap_or_default());
        Some(Arc::new(DocLease {
            shared: self.this.clone(),
            uri: uri.to_string(),
            holder,
        }))
    }

    fn change(&self, lease: &DocLease, text: &str, buffer_version: u64) {
        let uri = lease.uri();
        let mut guard = self.lock();
        let inner = &mut *guard;
        let Some(doc) = inner.docs.get(uri) else {
            return;
        };
        // 自分のバッファが変わっていなければ送らない（#1769: 変わっていないペインの同期 =
        // カーソル移動だけの呼び出しで、別のペインの編集を巻き戻さない）。取り込んだ版を
        // 覚えるのは写しへ取り込めたときだけ（送れなかった回は次の同期で送り直す）
        let holder = lease.holder;
        match doc.holders.get(&holder) {
            Some(&seen) if seen != buffer_version => {}
            _ => return,
        }
        if push_text(inner, uri, text, to_lsp_version(buffer_version)) {
            if let Some(doc) = inner.docs.get_mut(uri) {
                doc.holders.insert(holder, buffer_version);
            }
        }
    }

    fn close(&self, uri: &str, holder: u64) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        // #1769: 持ち手を外す。まだ別のペインが開いていれば文書は開いたまま（didClose を送らない）
        let Some(doc) = inner.docs.get_mut(uri) else {
            return;
        };
        doc.holders.remove(&holder);
        if !doc.holders.is_empty() {
            return;
        }
        if doc.hidden {
            // #2113: 利用者が閉じた本体。器に仲間が開いているあいだは tako が持ち続け、本文はディスクの
            // 中身へ戻す（保存せずに閉じた編集をサーバに残さない。読むのはロックの外で）
            drop(guard);
            self.resync_hidden(uri);
            return;
        }
        let Some(doc) = inner.docs.remove(uri) else {
            return;
        };
        send_did_close(inner, uri, &doc);
        // #2113: 最後の仲間が閉じた = tako が持っていた本体を手放す（利用者も開いていなければ閉じる）
        if doc.member && !inner.docs.values().any(|d| d.key == doc.key && d.member) {
            let mains: Vec<String> = inner
                .docs
                .iter()
                .filter(|(_, d)| d.key == doc.key && d.hidden)
                .map(|(uri, _)| uri.clone())
                .collect();
            for main in mains {
                let Some(held) = inner.docs.get_mut(&main) else {
                    continue;
                };
                held.hidden = false;
                if held.holders.is_empty() {
                    if let Some(held) = inner.docs.remove(&main) {
                        send_did_close(inner, &main, &held);
                    }
                }
            }
        }
        let still_open = inner.docs.values().any(|d| d.key == doc.key);
        let Some(slot) = inner.servers.get_mut(&doc.key) else {
            return;
        };
        if !still_open && slot.lifecycle.state == ServerState::Running {
            self.schedule_idle_stop(slot, &doc.key);
        }
    }

    /// 持ち手の無い本体の本文をディスクの中身へ揃える（#2113。違えば `didChange`）
    fn resync_hidden(&self, uri: &str) {
        let Some(path) = tako_core::lsp::goto::path_of_uri(uri, cfg!(windows)) else {
            return;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut guard = self.lock();
        let inner = &mut *guard;
        // 読んでいるあいだに利用者が開き直した・手放した本体には触らない
        if inner.docs.get(uri).is_some_and(Doc::hidden_only) {
            push_text(inner, uri, &text, 0);
        }
    }

    // --- ライフサイクル -----------------------------------------------------

    /// 起こす（前のプロセスがあれば先に止める）。世代はここで進める
    fn begin_spawn(&self, slot: &mut Slot, key: &ServerKey, previous: Option<Arc<ServerProcess>>) {
        slot.generation = slot.generation.wrapping_add(1);
        slot.capabilities = None;
        slot.server_info = None;
        slot.position_encoding = None;
        slot.quiescent = None;
        slot.running_since = None;
        slot.diagnosed = false;
        slot.unmet = None;
        // #2034: 登録は前のプロセスのもの（監視の根は前のプロセスの on_exit の後で揃え直す）
        slot.watch.clear();
        let generation = slot.generation;
        let Some(shared) = self.arc() else {
            return;
        };
        let key = key.clone();
        let _ = std::thread::Builder::new()
            .name(format!("lsp-start-{}", key.id))
            .spawn(move || {
                if let Some(previous) = previous {
                    stop_process(&previous, shared.config.shutdown_timeout);
                }
                shared.run_start(&key, generation);
            });
    }

    fn run_start(&self, key: &ServerKey, generation: u64) {
        let Some(spec) = self.lock().servers.get(key).map(|slot| slot.spec) else {
            return;
        };
        let (launch, _) = self.resolve(spec);
        // #1944: 差し替えの env → 利用者の PATH → tako の置き場 → 取る の順。グローバルがあればそれ
        let (plan, source, program_path, runtime) = match launch {
            Launch::Found { plan, program_path } => {
                let source = found_source(spec, &program_path);
                (plan, source, program_path, None)
            }
            // 見つからない / 打ち切った / 動かない は同じ「未導入」の扱い（理由の文だけが違う。#1769）
            missing => match self.start_managed(key, generation, spec, missing) {
                Some(managed) => {
                    // #1977: 起こす前に使っている印を置く（別の tako の片付けがこの版を消さない）
                    fetch::take_lease(&managed.lease_dirs);
                    (
                        managed.plan,
                        "managed",
                        managed.program_path,
                        managed.runtime,
                    )
                }
                None => return,
            },
        };
        // #1951: 起こす前提（Arduino の基板）。満たしていなければ起こさず、理由と満たすコマンドを残す
        // （基板の無い ALS は 15 秒待っても診断を 1 回も送らない = 黙って何も出ない。実測）
        if let Some(unmet) = requirement_unmet(spec, &key.root, &program_path) {
            let mut guard = self.lock();
            let inner = &mut *guard;
            let Some(slot) = inner.servers.get_mut(key) else {
                return;
            };
            if slot.generation != generation {
                return;
            }
            self.step(slot, Event::Unconfigured);
            slot.unmet = Some(unmet);
            slot.source = Some(source);
            slot.program_path = Some(program_path);
            crate::diag::persist_log(&format!("LSP 起こす前提が未設定: server={}", spec.id));
            notify_refresh(inner);
            return;
        }
        let handlers = self.handlers(key, generation);
        let raw_log = self
            .config
            .raw_log_dir
            .as_ref()
            .map(|dir| dir.join(format!("{}.log", spec.id)));
        let process = match ServerProcess::spawn(&plan, spec.id, handlers, raw_log) {
            Ok(process) => process,
            Err(error) => {
                let mut inner = self.lock();
                let Some(slot) = inner.servers.get_mut(key) else {
                    return;
                };
                if slot.generation != generation {
                    return;
                }
                slot.last_exit = Some(format!("spawn: {}", error.kind()));
                self.on_crash(slot, key, generation);
                return;
            }
        };
        // #2035: settings.json はロックの外で読む（ファイル 1 つ）
        let init_options = self.init_options_to_send(spec);
        let root_uri = {
            let mut inner = self.lock();
            let Some(slot) = inner.servers.get_mut(key) else {
                return;
            };
            if slot.generation != generation {
                drop(inner);
                process.kill();
                return;
            }
            slot.spawn_count = slot.spawn_count.saturating_add(1);
            slot.process = Some(Arc::clone(&process));
            slot.source = Some(source);
            slot.program_path = Some(program_path);
            slot.runtime = runtime;
            // #2035: 送る初期化オプション（表の既定 + 利用者の上書き）。status で読めるよう写す
            slot.init_options = init_options.clone();
            crate::diag::persist_log(&format!(
                "LSP 起動: server={} pid={} 世代={generation} 回数={}",
                spec.id,
                process.pid(),
                slot.spawn_count
            ));
            slot.root_uri.clone()
        };
        let root_name = key
            .root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let outcome = process.request(
            "initialize",
            initialize_params(&root_uri, &root_name, init_options),
            self.config.request_timeout,
        );
        let mut guard = self.lock();
        let inner = &mut *guard;
        let Some(slot) = inner.servers.get_mut(key) else {
            return;
        };
        if slot.generation != generation {
            return;
        }
        let result = match outcome {
            Ok(result) => result,
            Err(error) => {
                // 殺せば reader が EOF を受けて on_exit → クラッシュとして数える
                slot.last_exit = Some(format!("initialize: {error}"));
                drop(guard);
                process.kill();
                return;
            }
        };
        let capabilities = parse_capabilities(&result);
        slot.sync_kind = sync_kind_of(&capabilities);
        slot.position_encoding = capabilities
            .get("positionEncoding")
            .and_then(Value::as_str)
            .map(str::to_string);
        slot.capabilities = Some(capabilities);
        slot.server_info = result.get("serverInfo").cloned();
        let _ = process.notify("initialized", json!({}));
        self.step(slot, Event::Initialized);
        slot.running_since = Some(Instant::now());
        notify_refresh(inner);
        // #2113: 本体を仲間より先に（サーバは本体から組んだ形でないと仲間を正しく解けない）
        for members in [false, true] {
            for (uri, doc) in inner.docs.iter_mut() {
                if doc.key == *key && doc.member == members {
                    send_did_open(&process, uri, doc, generation);
                }
            }
        }
        // 起動中に最後の文書が閉じられていたら、ここから猶予を数える
        if !inner.docs.values().any(|d| d.key == *key) {
            if let Some(slot) = inner.servers.get_mut(key) {
                self.schedule_idle_stop(slot, key);
            }
        }
    }

    /// 見つからなかったサーバ: 置き場にあればそれを、無ければ取って起こし方を返す（#1944）。
    /// 取れない・取らない・取れなかった・取っているあいだに要らなくなったら状態を遷移させて `None`
    fn start_managed(
        &self,
        key: &ServerKey,
        generation: u64,
        spec: &'static ServerSpec,
        missing: Launch,
    ) -> Option<fetch::Managed> {
        let record = NotInstalled::from_launch(spec, missing);
        if let Some(config) = &self.fetch {
            if let Some(managed) = fetch::installed(config, spec) {
                // #1977: 今の版が済んでいる = 表の版を上げる前の段が残っていれば片付ける
                self.sweep_old_versions(config, spec);
                return Some(managed);
            }
            // 前に取りに行って失敗していれば自動では取り直さない（オフラインで開くたびに取りに行かない。
            // restart / install / 画面の「もう一度」で取り直す）
            let failed_before = self
                .lock()
                .not_installed
                .get(spec.id)
                .is_some_and(|r| r.fetch_error.is_some());
            if config.auto && config.can_fetch(spec) && !failed_before {
                return self.fetch_and_start(config, key, generation, spec, record);
            }
        }
        // 取れない / 取らない: 未導入（#1678 の振る舞い。前の取得の失敗の記録は残す）
        let mut guard = self.lock();
        let inner = &mut *guard;
        let previous_error = inner
            .not_installed
            .get(spec.id)
            .and_then(|r| r.fetch_error.clone());
        let slot = inner.servers.get_mut(key)?;
        if slot.generation != generation {
            return None;
        }
        self.step(slot, Event::NotFound);
        crate::diag::persist_log(
            &match (record.timed_out, &record.broken, &record.companion) {
                (Some(secs), _, _) => format!("LSP 解決の打ち切り: server={} {secs} 秒", spec.id),
                (None, Some(_), _) => format!("LSP PATH のものが動かない: server={}", spec.id),
                (None, None, Some((_, companion))) => {
                    format!(
                        "LSP 伴走が見つからない: server={} 伴走={companion}",
                        spec.id
                    )
                }
                (None, None, None) => format!("LSP 未導入: server={}", spec.id),
            },
        );
        inner.not_installed.insert(
            spec.id,
            NotInstalled {
                fetch_error: previous_error,
                ..record
            },
        );
        notify_refresh(inner);
        None
    }

    /// 取得中へ遷移して取り、取れたら起こし方を返す（起こすのは呼び手 = 同じ起動の流れ）
    fn fetch_and_start(
        &self,
        config: &FetchConfig,
        key: &ServerKey,
        generation: u64,
        spec: &'static ServerSpec,
        record: NotInstalled,
    ) -> Option<fetch::Managed> {
        {
            let mut guard = self.lock();
            let inner = &mut *guard;
            let slot = inner.servers.get_mut(key)?;
            if slot.generation != generation {
                return None;
            }
            self.step(slot, Event::FetchStarted);
            if slot.lifecycle.state != ServerState::Fetching {
                return None;
            }
            notify_refresh(inner);
        }
        crate::diag::persist_log(&format!("LSP 取得の開始: server={}", spec.id));
        let weak = self.this.clone();
        let result = fetch::ensure(config, spec, &move || {
            if let Some(shared) = weak.upgrade() {
                notify_redraw(&mut shared.lock());
            }
        });
        if result.is_ok() {
            // #1977: 今の版を入れた = 前の版の段を片付ける（ロックの外で）
            self.sweep_old_versions(config, spec);
        }
        let mut guard = self.lock();
        let inner = &mut *guard;
        let has_docs = inner.docs.values().any(|d| d.key == *key);
        let slot = inner.servers.get_mut(key)?;
        if slot.generation != generation {
            return None;
        }
        match result {
            Ok(managed) => {
                let event = if has_docs {
                    Event::Fetched
                } else {
                    Event::FetchedUnused
                };
                self.step(slot, event);
                let starting = slot.lifecycle.state == ServerState::Starting;
                notify_refresh(inner);
                // 止めた（取っているあいだの stop）・閉じられた なら起こさない
                starting.then_some(managed)
            }
            Err(error) => {
                self.step(slot, Event::FetchFailed);
                crate::diag::persist_log(&format!(
                    "LSP 取得の失敗: server={} 種別={}",
                    spec.id,
                    error.slug()
                ));
                inner.not_installed.insert(
                    spec.id,
                    NotInstalled {
                        fetch_error: Some(error),
                        ..record
                    },
                );
                notify_refresh(inner);
                None
            }
        }
    }

    /// 表の版を上げる前の段を片付け、結果を `tako lsp status` の `fetch.cleanup` へ残す（#1977）。
    /// **待ちうる**（ディスクの走査と削除）ので背景のスレッド（起動の流れ・install の offload）から呼ぶ。
    /// ロックはディスクを触った後に短く取るだけ。`TAKO_1977_LEGACY=1` は片付けない
    fn sweep_old_versions(&self, config: &FetchConfig, spec: &'static ServerSpec) -> fetch::Sweep {
        if super::goto::legacy_1977() {
            return fetch::Sweep::default();
        }
        let sweep = fetch::sweep_old_versions(config, spec);
        self.lock().last_sweep = Some((Instant::now(), sweep.clone()));
        sweep
    }

    /// 未導入だったサーバが使えるようになった（取れた・PATH に現れた）: 記録を消し、待っている
    /// 未導入の器を起こす（#1944 / #1823 の 2）。断った文書（`DocLink::Declined`）は epoch を
    /// 進めるので、UI が次に同期したとき（状態の知らせ = [`LspManager::state_events`] で直ちに）開き直す
    fn on_installed(&self, id: &'static str) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        inner.not_installed.remove(id);
        // 解決のキャッシュも捨てる（PATH に現れたなら次の起動で拾う）
        self.forget_resolved(inner, Some(id));
        inner.epoch = inner.epoch.wrapping_add(1);
        let keys: Vec<ServerKey> = inner
            .servers
            .iter()
            .filter(|(k, slot)| k.id == id && slot.lifecycle.state == ServerState::NotInstalled)
            .map(|(k, _)| k.clone())
            .collect();
        for key in &keys {
            let has_docs = inner.docs.values().any(|d| d.key == *key);
            let Some(slot) = inner.servers.get_mut(key) else {
                continue;
            };
            if !has_docs {
                // 待っている文書が無い器は未起動へ戻すだけ（次に開いたときに起こす）
                slot.lifecycle = Lifecycle::default();
                continue;
            }
            if self.step(slot, Event::Installed) == Action::Spawn {
                self.begin_spawn(slot, key, None);
            }
        }
        crate::diag::persist_log(&format!(
            "LSP 導入を検知: server={id} 起こす器={} 件",
            keys.len()
        ));
        notify_refresh(inner);
    }

    fn install(&self, name: Option<&str>) -> Value {
        let Some(config) = self.fetch.clone() else {
            return json!({
                "action": "install",
                "enabled": false,
                "reason": text::FETCH_DISABLED_REASON.text(),
            });
        };
        let targets: Vec<&'static ServerSpec> = self
            .config
            .table
            .iter()
            .filter(|spec| match name {
                Some(n) => n == spec.id,
                None => spec.fetch.is_some(),
            })
            .collect();
        let rows: Vec<Value> = targets
            .into_iter()
            .map(|spec| self.install_one(&config, spec))
            .collect();
        json!({
            "action": "install",
            "enabled": true,
            "root": config.root.display().to_string(),
            "servers": rows,
        })
    }

    fn install_one(&self, config: &FetchConfig, spec: &'static ServerSpec) -> Value {
        let command = spec.install.command();
        if !config.can_fetch(spec) {
            return json!({
                "id": spec.id,
                "status": "unavailable",
                "reason": text::FETCH_UNSUPPORTED_REASON.text(),
                "next_step": text::fill(text::NOT_INSTALLED_NEXT_STEP, &[("command", command)]),
                "install_command": command,
            });
        }
        // グローバルに入っていればそれを使う（取らない）
        if let (Launch::Found { program_path, .. }, _) = self.resolve(spec) {
            return json!({ "id": spec.id, "status": "global", "path": program_path });
        }
        let present = fetch::present(config, spec);
        let started = Instant::now();
        let weak = self.this.clone();
        let result = fetch::ensure(config, spec, &move || {
            if let Some(shared) = weak.upgrade() {
                notify_redraw(&mut shared.lock());
            }
        });
        match result {
            Ok(managed) => {
                // #1977: 前の版の段を片付けて、何を消した・残したかを返す
                let sweep = self.sweep_old_versions(config, spec);
                self.on_installed(spec.id);
                json!({
                    "id": spec.id,
                    "status": if present { "present" } else { "installed" },
                    "path": managed.program_path,
                    "runtime": managed.runtime,
                    "runtime_source": managed.runtime_source,
                    "dir": managed.dir.display().to_string(),
                    "disk_bytes": fetch::dir_size(&managed.dir),
                    "elapsed_ms": started.elapsed().as_millis() as u64,
                    "cleanup": sweep.to_json(),
                })
            }
            Err(error) => {
                // 記録があれば理由を差し替える（無ければ作らない = 開いていない言語を断る記録を増やさない）
                {
                    let mut inner = self.lock();
                    if let Some(record) = inner.not_installed.get_mut(spec.id) {
                        record.fetch_error = Some(error.clone());
                    }
                    notify_refresh(&mut inner);
                }
                json!({
                    "id": spec.id,
                    "status": "failed",
                    "error_kind": error.slug(),
                    "reason": error.reason(),
                    "next_step": text::fill(
                        text::FETCH_FAILED_NEXT_STEP,
                        &[("name", spec.id), ("command", command)]
                    ),
                    "install_command": command,
                })
            }
        }
    }

    /// シェル統合の合図（cwd の変化・コマンドの終わり）: 未導入のサーバを引き直す（#1944 / #1823 の 2）。
    /// **待たない**（合図は UI スレッドの OSC の処理 = `TerminalSession::process_osc_event` から来る。
    /// ここはロックを短く取ってスレッドを出すだけで、ログインシェルは背景のスレッド 1 本が起こす）。
    /// 間隔は直前の 1 巡にかかった時間で伸びる（[`recheck_interval`]。#1977）
    fn on_shell_activity(&self) {
        self.recheck_unconfigured();
        let mut inner = self.lock();
        if inner.not_installed.is_empty() || inner.rechecking {
            return;
        }
        if let Some(last) = inner.last_recheck {
            let since = last.elapsed();
            let interval = recheck_interval(inner.recheck_cost);
            if since < interval {
                // 間隔の中: 明けたときに 1 回だけ引き直す
                if !inner.recheck_pending {
                    inner.recheck_pending = true;
                    let weak = self.this.clone();
                    let wait = interval - since;
                    let _ = std::thread::Builder::new()
                        .name("lsp-recheck-wait".into())
                        .spawn(move || {
                            std::thread::sleep(wait);
                            if let Some(shared) = weak.upgrade() {
                                shared.lock().recheck_pending = false;
                                shared.on_shell_activity();
                            }
                        });
                }
                return;
            }
        }
        inner.rechecking = true;
        inner.last_recheck = Some(Instant::now());
        let ids: Vec<&'static str> = inner.not_installed.keys().copied().collect();
        drop(inner);
        let Some(shared) = self.arc() else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("lsp-recheck".into())
            .spawn(move || {
                let started = Instant::now();
                for id in ids {
                    let Some(spec) = servers::find_in(shared.config.table, id) else {
                        continue;
                    };
                    // キャッシュは合図の番号が変わったので引き直しになる
                    let usable = matches!(shared.resolve(spec).0, Launch::Found { .. })
                        || shared
                            .fetch
                            .as_ref()
                            .is_some_and(|config| fetch::present(config, spec));
                    if usable {
                        shared.on_installed(spec.id);
                    }
                }
                let cost = started.elapsed();
                let mut inner = shared.lock();
                let before = recheck_interval(inner.recheck_cost);
                let after = recheck_interval(Some(cost));
                inner.recheck_cost = Some(cost);
                inner.rechecks = inner.rechecks.saturating_add(1);
                inner.rechecking = false;
                drop(inner);
                // 間隔が変わったときだけ残す（打ち続けているあいだ 15 秒ごとに書かない）
                if before.as_secs() != after.as_secs() {
                    crate::diag::persist_log(&format!(
                        "LSP 引き直しの間隔: {} → {} 秒（直前の 1 巡 {:.2} 秒）",
                        before.as_secs(),
                        after.as_secs(),
                        cost.as_secs_f32()
                    ));
                }
            });
    }

    /// 前提が未設定の器（文書を開いているもの）を確かめ直し、満たされていれば起こす（#1951。
    /// `arduino-cli board attach` を tako のターミナルで打てば、コマンドの終わりの合図で起きる）。
    /// 確かめるのはファイル 1 つの読みで、ログインシェルは起こさない。合図は UI スレッドの OSC の処理から
    /// 来るので、読むのは背景のスレッド
    fn recheck_unconfigured(&self) {
        let targets: Vec<(ServerKey, &'static ServerSpec, u64, String)> = {
            let inner = self.lock();
            inner
                .servers
                .iter()
                .filter(|(key, slot)| {
                    slot.lifecycle.state == ServerState::Unconfigured
                        && inner.docs.values().any(|d| d.key == **key)
                })
                .map(|(key, slot)| {
                    (
                        key.clone(),
                        slot.spec,
                        slot.generation,
                        slot.program_path.clone().unwrap_or_default(),
                    )
                })
                .collect()
        };
        if targets.is_empty() {
            return;
        }
        let Some(shared) = self.arc() else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("lsp-recheck-unconfigured".into())
            .spawn(move || {
                for (key, spec, generation, program_path) in targets {
                    if requirement_unmet(spec, &key.root, &program_path).is_some() {
                        continue;
                    }
                    let mut guard = shared.lock();
                    let inner = &mut *guard;
                    let Some(slot) = inner.servers.get_mut(&key) else {
                        continue;
                    };
                    if slot.generation != generation
                        || slot.lifecycle.state != ServerState::Unconfigured
                    {
                        continue;
                    }
                    if shared.step(slot, Event::Configured) == Action::Spawn {
                        crate::diag::persist_log(&format!(
                            "LSP 起こす前提が整った（シェル統合の合図）: server={}",
                            spec.id
                        ));
                        shared.begin_spawn(slot, &key, None);
                        notify_refresh(inner);
                    }
                }
            });
    }

    /// 引き直しの様子（#1977。`tako lsp status` の `recheck`。**待たない**）
    fn recheck_summary(inner: &Inner) -> Value {
        json!({
            "targets": inner.not_installed.keys().collect::<Vec<_>>(),
            "interval_secs": recheck_interval(inner.recheck_cost).as_secs(),
            "last_cost_ms": inner.recheck_cost.map(|c| c.as_millis() as u64),
            "last_secs_ago": inner.last_recheck.map(|t| t.elapsed().as_secs()),
            "count": inner.rechecks,
            "running": inner.rechecking,
            "pending": inner.recheck_pending,
        })
    }

    fn document_server(&self, path: &Path) -> Option<DocumentServer> {
        let resolved = self.resolve_document(path)?;
        let spec = resolved.spec;
        let progress = self
            .fetch
            .as_ref()
            .and_then(|config| fetch::progress_of(config, spec));
        let can_install = self
            .fetch
            .as_ref()
            .is_some_and(|config| config.can_fetch(spec));
        let uri = tako_core::file_uri::from_path(path);
        let inner = self.lock();
        let slot = inner
            .docs
            .get(&uri)
            .and_then(|doc| inner.servers.get(&doc.key));
        let record = inner.not_installed.get(spec.id);
        let state = match (slot, record) {
            (Some(slot), _) => slot.lifecycle.state,
            // 断った文書（未導入と分かったあとに開いた）は記録から
            (None, Some(_)) => ServerState::NotInstalled,
            (None, None) if progress.is_some() => ServerState::Fetching,
            (None, None) => return None,
        };
        let loading = slot.is_some_and(slot_loading);
        let (reason, next_step) = match state {
            ServerState::NotInstalled => {
                let fallback;
                let record = match record {
                    Some(record) => record,
                    None => {
                        fallback = NotInstalled::from_launch(
                            spec,
                            Launch::NotFound {
                                program: spec.program.to_string(),
                                override_env: None,
                            },
                        );
                        &fallback
                    }
                };
                let guidance = not_installed_guidance(spec, record, can_install);
                (
                    guidance["reason"].as_str().map(str::to_string),
                    guidance["next_step"].as_str().map(str::to_string),
                )
            }
            ServerState::GaveUp | ServerState::Stopped => {
                let slot = slot?;
                let (reason, next) = stopped_guidance(slot);
                (Some(reason), Some(next))
            }
            ServerState::Unconfigured => match slot.and_then(unconfigured_guidance) {
                Some((reason, next, _)) => (Some(reason), Some(next)),
                None => (None, None),
            },
            _ => (None, None),
        };
        Some(DocumentServer {
            id: spec.id,
            state,
            loading,
            fetch: progress,
            reason,
            next_step,
            can_install,
            fetch_failed: record.is_some_and(|r| r.fetch_error.is_some()),
            held: slot.is_some_and(|s| s.autostart_held),
        })
    }

    fn handlers(&self, key: &ServerKey, generation: u64) -> Handlers {
        let (weak_n, weak_r, weak_e) = (self.this.clone(), self.this.clone(), self.this.clone());
        let (key_n, key_r, key_e) = (key.clone(), key.clone(), key.clone());
        Handlers {
            on_notification: Box::new(move |method, params| {
                if let Some(shared) = weak_n.upgrade() {
                    shared.on_notification(&key_n, method, params);
                }
            }),
            on_request: Box::new(move |method, params| {
                if let Some(shared) = weak_r.upgrade() {
                    shared.on_server_request(&key_r, generation, method, params);
                }
            }),
            on_exit: Box::new(move || {
                if let Some(shared) = weak_e.upgrade() {
                    shared.on_exit(&key_e, generation);
                    // #2034: 落ちた・止めた・起こし直したプロセスの登録を外したので、見る根を揃え直す
                    // （どのサーバも登録していなければ監視ごと落とす）。`inner` を放してから
                    shared.refresh_watch();
                }
            }),
        }
    }

    /// サーバからの要求の中身を取り込む（#2034: ファイル監視の登録と解除）。応答は reader が返す
    fn on_server_request(&self, key: &ServerKey, generation: u64, method: &str, params: &Value) {
        if file_watch::legacy() {
            return;
        }
        let changed = {
            let mut inner = self.lock();
            let Some(slot) = inner.servers.get_mut(key) else {
                return;
            };
            if slot.generation != generation {
                return;
            }
            match method {
                "client/registerCapability" => {
                    slot.watch.register(params, &key.root, cfg!(windows)) > 0
                }
                "client/unregisterCapability" => slot.watch.unregister(params) > 0,
                _ => false,
            }
        };
        if changed {
            self.refresh_watch();
        }
    }

    /// 監視する根を全サーバの登録へ揃える（#2034）。**`inner` を持ったまま呼ばない**（`watch` → `inner` の順）
    fn refresh_watch(&self) {
        let mut hub = self.watch.lock().unwrap_or_else(|e| e.into_inner());
        let roots = {
            let inner = self.lock();
            inner
                .servers
                .values()
                .flat_map(|slot| slot.watch.roots())
                .collect::<Vec<_>>()
        };
        hub.apply(roots);
    }

    /// まとめた変化を、登録が当たるサーバへ `workspace/didChangeWatchedFiles` で送る（#2034。
    /// まとめ送りのスレッドから呼ばれる）。
    ///
    /// 種別は**今あるか**で決める（stat はロックの外で、どれかのサーバの登録に当たりうるパスだけ）
    fn on_watched_files(&self, batch: file_watch::Batch) {
        let windows = cfg!(windows);
        // 1 段目: どれかのサーバの登録に当たりうるパスだけへ絞る（ビルドの成果物などの大半はここで落ちる）
        let candidates: Vec<(PathBuf, bool)> = {
            let inner = self.lock();
            batch
                .into_iter()
                .filter(|(path, _)| {
                    inner
                        .servers
                        .values()
                        .any(|slot| slot.watch.matched_kinds(path, windows) != 0)
                })
                .collect()
        };
        if candidates.is_empty() {
            return;
        }
        let classified: Vec<(PathBuf, ChangeType)> = candidates
            .into_iter()
            .map(|(path, created)| {
                let change = ChangeType::classify(created, file_watch::exists(&path));
                (path, change)
            })
            .collect();
        let mut inner = self.lock();
        for (key, slot) in inner.servers.iter_mut() {
            if slot.watch.is_empty() || slot.lifecycle.state != ServerState::Running {
                continue;
            }
            let Some(process) = slot.process.clone() else {
                continue;
            };
            let changes: Vec<Value> = classified
                .iter()
                .filter(|(path, change)| slot.watch.wants(path, *change, windows))
                .map(|(path, change)| {
                    json!({
                        "uri": tako_core::file_uri::from_path(path),
                        "type": change.code(),
                    })
                })
                .collect();
            if changes.is_empty() {
                continue;
            }
            let count = changes.len() as u64;
            match process.notify(tako_core::lsp::watch::METHOD, json!({ "changes": changes })) {
                Ok(()) => {
                    slot.watch_sent.0 += 1;
                    slot.watch_sent.1 += count;
                }
                // 送信キューが満杯 = サーバが読んでいない。取り直しはしない（次の変化で読み直す）
                Err(_) => slot.watch_sent.2 += count,
            }
            crate::diag::perf_log(&format!(
                "lsp watched files: server={} paths={count}",
                key.id
            ));
        }
    }

    fn on_notification(&self, key: &ServerKey, method: &str, params: Value) {
        // #1680: 読み込みが済んだか（定義ジャンプが空の答えを「見つからない」と読み違えないため）
        if method == super::goto::SERVER_STATUS_METHOD {
            let mut guard = self.lock();
            let inner = &mut *guard;
            if let Some(slot) = inner.servers.get_mut(key) {
                let quiescent = super::goto::quiescent_of(&params);
                let changed = slot.quiescent != quiescent;
                slot.quiescent = quiescent;
                // #1944: 画面の「読み込み中 → 動作中」を描き直す
                if changed {
                    notify_refresh(inner);
                }
            }
            return;
        }
        if method != "textDocument/publishDiagnostics" {
            // window/logMessage・$/progress 等は S1 では受けて捨てる
            return;
        }
        let mut guard = self.lock();
        let inner = &mut *guard;
        // #1977: 状態を送らないサーバ（pyright）は最初の診断が読み込みの終わりの合図。
        // 「読み込み中 → 動作中」を描き直す（診断の知らせとは別の口）
        if let Some(slot) = inner.servers.get_mut(key) {
            if !slot.diagnosed {
                slot.diagnosed = true;
                if slot.quiescent.is_none() {
                    notify_redraw(inner);
                }
            }
        }
        let docs = &inner.docs;
        // 桁は**サーバへ送った本文の写し**（= サーバが見ている本文）で UTF-8 へ写す
        let published = inner.diagnostics.publish(params, |uri| {
            let wanted = uri_key(uri);
            docs.iter()
                .find(|(_, d)| d.key == *key && d.uri_key == wanted)
                .map(|(ours, doc)| (ours.clone(), doc.text.as_str()))
        });
        if let Some(uri) = published {
            notify_diagnostics(inner, &uri);
        }
    }

    fn on_exit(&self, key: &ServerKey, generation: u64) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        let Some(slot) = inner.servers.get_mut(key) else {
            return;
        };
        if slot.generation != generation {
            return;
        }
        if let Some(process) = slot.process.take() {
            slot.last_stderr = process.stderr_tail();
        }
        // #2034: 登録はこのプロセスのもの（根は handlers の on_exit が揃え直す）
        slot.watch.clear();
        for doc in inner.docs.values_mut() {
            if doc.key == *key {
                doc.opened = None;
            }
        }
        forget_diagnostics_of(inner, key);
        let Some(slot) = inner.servers.get_mut(key) else {
            return;
        };
        if matches!(
            slot.lifecycle.state,
            ServerState::Starting | ServerState::Running
        ) {
            if slot.last_exit.is_none() {
                slot.last_exit = Some("exited".into());
            }
            self.on_crash(slot, key, generation);
            notify_refresh(inner);
        }
    }

    /// 落ちた: 上限までは待ってから起こし直す
    fn on_crash(&self, slot: &mut Slot, key: &ServerKey, generation: u64) {
        let action = self.step(slot, Event::Exited);
        crate::diag::persist_log(&format!(
            "LSP 終了: server={} 世代={generation} 落ちた回数={} 次={}",
            key.id,
            slot.lifecycle.crashes,
            slot.lifecycle.state.slug()
        ));
        let Action::ScheduleRestart { delay_ms, .. } = action else {
            return;
        };
        let Some(shared) = self.arc() else {
            return;
        };
        let key = key.clone();
        let _ = std::thread::Builder::new()
            .name(format!("lsp-restart-{}", key.id))
            .spawn(move || {
                std::thread::sleep(Duration::from_millis(delay_ms));
                let mut inner = shared.lock();
                let Some(slot) = inner.servers.get_mut(&key) else {
                    return;
                };
                if slot.generation != generation || slot.lifecycle.state != ServerState::Crashed {
                    return;
                }
                if shared.step(slot, Event::RestartDue) == Action::Spawn {
                    shared.begin_spawn(slot, &key, None);
                }
            });
    }

    /// 最後の文書を閉じた: 猶予が過ぎても誰も開き直さなければ止める（定期実行ではない 1 回きり）
    fn schedule_idle_stop(&self, slot: &mut Slot, key: &ServerKey) {
        slot.idle_token = slot.idle_token.wrapping_add(1);
        let token = slot.idle_token;
        let Some(shared) = self.arc() else {
            return;
        };
        let key = key.clone();
        let grace = self.config.idle_grace;
        let _ = std::thread::Builder::new()
            .name(format!("lsp-idle-{}", key.id))
            .spawn(move || {
                std::thread::sleep(grace);
                let mut guard = shared.lock();
                let inner = &mut *guard;
                if inner.docs.values().any(|d| d.key == key) {
                    return;
                }
                let Some(slot) = inner.servers.get_mut(&key) else {
                    return;
                };
                if slot.idle_token != token {
                    return;
                }
                if shared.step(slot, Event::IdleTimeout) == Action::Shutdown {
                    shared.begin_stop(slot, &key);
                }
            });
    }

    /// 止める（shutdown → exit → 期限を過ぎたら kill）。状態はもう「停止中」
    fn begin_stop(&self, slot: &mut Slot, key: &ServerKey) {
        let process = slot.process.clone();
        let generation = slot.generation;
        let Some(shared) = self.arc() else {
            return;
        };
        let key = key.clone();
        let _ = std::thread::Builder::new()
            .name(format!("lsp-stop-{}", key.id))
            .spawn(move || {
                if let Some(process) = &process {
                    stop_process(process, shared.config.shutdown_timeout);
                }
                let mut guard = shared.lock();
                let inner = &mut *guard;
                let reopen = inner.docs.values().any(|d| d.key == key);
                let Some(slot) = inner.servers.get_mut(&key) else {
                    return;
                };
                if slot.generation != generation {
                    return;
                }
                if let Some(process) = slot.process.take() {
                    slot.last_stderr = process.stderr_tail();
                }
                shared.step(slot, Event::StopFinished);
                crate::diag::persist_log(&format!(
                    "LSP 停止: server={} 世代={generation} 次={}",
                    key.id,
                    slot.lifecycle.state.slug()
                ));
                for doc in inner.docs.values_mut() {
                    if doc.key == key {
                        doc.opened = None;
                    }
                }
                forget_diagnostics_of(inner, &key);
                // 止めている間に開き直された文書があれば起こし直す
                if reopen {
                    if let Some(slot) = inner.servers.get_mut(&key) {
                        if shared.step_open(slot, &key) == Action::Spawn {
                            shared.begin_spawn(slot, &key, None);
                        }
                    }
                }
            });
    }

    fn restart(&self, name: Option<&str>) -> Value {
        let mut guard = self.lock();
        let inner = &mut *guard;
        inner.epoch = inner.epoch.wrapping_add(1);
        let cleared: Vec<&'static str> = inner
            .not_installed
            .keys()
            .copied()
            .filter(|id| name.is_none_or(|n| n == *id))
            .collect();
        for id in &cleared {
            inner.not_installed.remove(id);
        }
        // #1769: 解決のキャッシュも捨てる（入れた・PATH を直したあとの明示の引き直し）
        self.forget_resolved(inner, name);
        let keys: Vec<ServerKey> = inner
            .servers
            .keys()
            .filter(|k| name.is_none_or(|n| n == k.id))
            .cloned()
            .collect();
        let restarted = self.restart_keys(inner, keys);
        crate::diag::persist_log(&format!(
            "LSP 再起動（利用者）: 対象={} 件 未導入の記録を消した={} 件",
            restarted.len(),
            cleared.len()
        ));
        json!({
            "action": "restart",
            "restarted": restarted,
            "cleared_not_installed": cleared,
        })
    }

    /// 器を止めて起こし直す（`restart` と `restart_requiring` の共通。ロックは呼び手が持つ）
    fn restart_keys(&self, inner: &mut Inner, keys: Vec<ServerKey>) -> Vec<Value> {
        let mut restarted = Vec::new();
        for key in keys {
            let Some(slot) = inner.servers.get_mut(&key) else {
                continue;
            };
            let previous = slot.process.take();
            if let Some(previous) = &previous {
                slot.last_stderr = previous.stderr_tail();
            }
            slot.last_exit = None;
            for doc in inner.docs.values_mut() {
                if doc.key == key {
                    doc.opened = None;
                }
            }
            forget_diagnostics_of(inner, &key);
            let Some(slot) = inner.servers.get_mut(&key) else {
                continue;
            };
            // #2048: 隔離起動で起こさずにいた器も、明示の restart では起こす
            slot.autostart_held = false;
            let action = self.step(slot, Event::UserRestart);
            if matches!(action, Action::Spawn | Action::Respawn) {
                self.begin_spawn(slot, &key, previous);
                restarted.push(json!({ "id": key.id, "root": key.root.display().to_string() }));
            }
        }
        restarted
    }

    fn restart_requiring(&self, root: &Path) -> Value {
        // ルートの比べ方: 器のルートは開いた文書のパスから決まり（/tmp と /private/tmp のような
        // 別名がありうる）、呼び手のルートは正規化済み。両方を正規化して比べる（ロックの外で stat する）
        let canon = |p: &Path| {
            tako_core::platform::path::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
        };
        let want = canon(root);
        let candidates: Vec<ServerKey> = {
            let inner = self.lock();
            // #2048: 隔離起動で起こさずにいた器は、基板を選んでも起こさない（起こすのは明示の restart だけ）
            inner
                .servers
                .iter()
                .filter(|(_, slot)| slot.spec.requires.is_some() && !slot.autostart_held)
                .map(|(key, _)| key.clone())
                .collect()
        };
        let keys: Vec<ServerKey> = candidates
            .into_iter()
            .filter(|k| canon(&k.root) == want)
            .collect();
        let mut guard = self.lock();
        let inner = &mut *guard;
        inner.epoch = inner.epoch.wrapping_add(1);
        let restarted = self.restart_keys(inner, keys);
        drop(guard);
        crate::diag::persist_log(&format!(
            "LSP 起こし直し（起こす前提を変えた = sketch.yaml。#1952）: 対象={} 件",
            restarted.len()
        ));
        json!({ "action": "restart", "restarted": restarted })
    }

    fn stop(&self, name: Option<&str>) -> Value {
        let mut guard = self.lock();
        let inner = &mut *guard;
        let keys: Vec<ServerKey> = inner
            .servers
            .keys()
            .filter(|k| name.is_none_or(|n| n == k.id))
            .cloned()
            .collect();
        let mut stopped = Vec::new();
        for key in keys {
            let Some(slot) = inner.servers.get_mut(&key) else {
                continue;
            };
            // #2048: 明示の stop の後は「stop で止めた」と案内する
            slot.autostart_held = false;
            let action = self.step(slot, Event::UserStop);
            if action == Action::Shutdown {
                self.begin_stop(slot, &key);
            }
            stopped.push(json!({
                "id": key.id,
                "root": key.root.display().to_string(),
                "state": slot.lifecycle.state.slug(),
            }));
        }
        json!({ "action": "stop", "stopped": stopped })
    }

    fn shutdown_all(&self, deadline: Duration) {
        // #2034: 監視も落とす（`watch` → `inner` の順）
        self.watch.lock().unwrap_or_else(|e| e.into_inner()).stop();
        let processes: Vec<Arc<ServerProcess>> = {
            let mut inner = self.lock();
            inner
                .servers
                .values_mut()
                .filter_map(|slot| {
                    slot.watch.clear();
                    slot.generation = slot.generation.wrapping_add(1);
                    slot.lifecycle = Lifecycle {
                        state: ServerState::Stopped,
                        ..slot.lifecycle
                    };
                    slot.process.take()
                })
                .collect()
        };
        let timeout = deadline.min(self.config.shutdown_timeout);
        let handles: Vec<_> = processes
            .into_iter()
            .map(|process| std::thread::spawn(move || stop_process(&process, timeout)))
            .collect();
        for handle in handles {
            let _ = handle.join();
        }
    }

    // --- 読み取り -----------------------------------------------------------

    fn status(&self, name: Option<&str>) -> Value {
        // #2034: 監視の様子（`watch` → `inner` の順に取る）
        let file_watch = self
            .watch
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status();
        let mut inner = self.lock();
        // 取り消し合う要求（打鍵の補完・説明の補い・マウスのホバー）のうち、まだ答えを返していない数
        // （#1909。取り消した古い要求が読み込み待ちに残っていれば 0 に戻らない）
        let inflight: serde_json::Map<String, Value> = Lane::ALL
            .iter()
            .map(|&(lane, name)| (name.to_string(), json!(inner.lane(lane).running)))
            .collect();
        let servers: Vec<Value> = inner
            .servers
            .iter()
            .filter(|(k, _)| name.is_none_or(|n| n == k.id))
            .map(|(key, slot)| slot_status(&inner, self.fetch.as_ref(), key, slot))
            .collect();
        let mut value = json!({
            "enabled": true,
            "servers": servers,
            "documents": inner.docs.len(),
            "diagnostics_total": inner.diagnostics.total(),
            "inflight": inflight,
            // #2048: 文書を開いた時点で起こすか（偽 = 隔離起動。起こさなかった器は state=stopped）
            "autostart": self.autostart,
            // #1944: 未導入のサーバを取るか・置き場（取っている最中のものは各サーバの `fetch`）。
            // #1977: 直前の古い版の片付け（`cleanup`）
            "fetch": fetch_summary(self.fetch.as_ref(), inner.last_sweep.as_ref()),
            // #1977: 未導入のサーバの引き直し（対象・間隔・直前の 1 巡にかかった時間）
            "recheck": Self::recheck_summary(&inner),
            // #2034: tako の外で変わったファイルの監視（全サーバで 1 つ。登録は各サーバの `watched_files`）
            "file_watch": file_watch,
        });
        if inner.servers.is_empty() {
            value["note"] = json!(text::IDLE_NOTE.text());
        }
        value
    }

    // --- 初期化オプション（#2035）---------------------------------------------

    /// 今の上書き（全サーバ）。本番は settings.json を読む（手で直したものも次の起動から効く）。
    /// **`inner` のロックを持ったまま呼ばない**（settings から読まない manager はロックを取る）
    fn current_overrides(&self) -> BTreeMap<String, init_options::Overrides> {
        if self.overrides_from_settings {
            crate::settings::load().lsp_init_options
        } else {
            self.lock().init_overrides.clone()
        }
    }

    /// この行へ送る初期化オプション（表の既定 + 上書き）。`TAKO_2035_LEGACY=1` は送らない
    fn init_options_to_send(&self, spec: &ServerSpec) -> Option<Value> {
        if legacy_2035() {
            return None;
        }
        let overrides = self.current_overrides();
        init_options::to_object(&init_options::effective(
            spec.init_options,
            overrides.get(spec.id),
        ))
    }

    fn options(
        &self,
        name: Option<&str>,
        set: Option<&Map<String, Value>>,
    ) -> Result<Value, String> {
        if let (Some(set), Some(name)) = (set, name) {
            let apply = |all: &mut BTreeMap<String, init_options::Overrides>| {
                let entry = all.entry(name.to_string()).or_default();
                init_options::apply(entry, set).map_err(|e| e.to_string())?;
                if entry.is_empty() {
                    all.remove(name);
                }
                Ok::<(), String>(())
            };
            if self.overrides_from_settings {
                // 錠の内側で読み・当て・書く（#3046）。当てられない変更は書かない
                crate::settings::try_mutate(|settings| apply(&mut settings.lsp_init_options))
                    .map_err(|e| {
                        // 置き場の口の印は枠（Note）と同じ表示言語で引く（#2365）
                        let error = crate::config_io::IoCause::of(&e).to_string();
                        text::fill(text::OPTIONS_SAVE_FAILED, &[("error", &error)])
                    })??;
            } else {
                apply(&mut self.lock().init_overrides)?;
            }
            crate::diag::persist_log(&format!(
                "LSP 初期化オプションを変更: server={name} keys={}",
                set.keys().cloned().collect::<Vec<_>>().join(",")
            ));
        }
        let overrides = self.current_overrides();
        let legacy = legacy_2035();
        let inner = self.lock();
        let rows: Vec<Value> = self
            .config
            .table
            .iter()
            .filter(|spec| match name {
                Some(n) => spec.id == n,
                None => !spec.init_options.is_empty() || overrides.contains_key(spec.id),
            })
            .map(|spec| {
                let entries = init_options::effective(spec.init_options, overrides.get(spec.id));
                let effective = if legacy {
                    None
                } else {
                    init_options::to_object(&entries)
                };
                let running: Vec<Value> = inner
                    .servers
                    .iter()
                    .filter(|(key, slot)| key.id == spec.id && slot.process.is_some())
                    .map(|(key, slot)| {
                        json!({
                            "root": key.root.display().to_string(),
                            "state": slot.lifecycle.state.slug(),
                            "sent": slot.init_options,
                            // 偽 = 変えた値はまだ届いていない（次に起こしたときから）
                            "current": slot.init_options == effective,
                        })
                    })
                    .collect();
                let options: Vec<Value> = entries
                    .iter()
                    .map(|e| {
                        json!({
                            "key": e.key,
                            "value": e.value,
                            "source": e.source.slug(),
                            "default": e.default,
                        })
                    })
                    .collect();
                json!({
                    "id": spec.id,
                    "options": options,
                    "effective": effective,
                    "running": running,
                })
            })
            .collect();
        Ok(json!({
            "action": "options",
            "changed": set.is_some(),
            "servers": rows,
            // A/B（`TAKO_2035_LEGACY=1`）: 何も送らない（`effective` はすべて null）
            "legacy": legacy,
            "settings_key": "lsp_init_options",
            "note": text::OPTIONS_NOTE.text(),
        }))
    }

    fn servers(&self) -> Value {
        let resolved = self.resolve_all(self.config.table);
        let rows: Vec<Value> = self
            .config
            .table
            .iter()
            .zip(resolved)
            .map(|(spec, (launch, cached))| {
                let extensions: Vec<&str> = spec.documents.iter().map(|d| d.extension).collect();
                let mut row = json!({
                    "id": spec.id,
                    "program": spec.program,
                    "extensions": extensions,
                    "install_command": spec.install.command(),
                    // #1769: 解決をキャッシュから答えたか（false = いま引いた）
                    "cached": cached,
                });
                let can_fetch = self.fetch.as_ref().is_some_and(|c| c.can_fetch(spec));
                // #1944: tako が取れるか・取った版（取れない行は `available: false`）
                row["fetch"] = json!({
                    "available": can_fetch,
                    "label": spec.fetch.map(|f| f.label(spec.id)),
                });
                match launch {
                    Launch::Found { program_path, .. } => {
                        row["installed"] = json!(true);
                        row["source"] = json!(found_source(spec, &program_path));
                        row["path"] = json!(program_path);
                    }
                    missing => {
                        // グローバルに無くても tako の置き場にあれば使える（印の stat だけ。Node.js は
                        // 探さない = 2 回目以降の `servers` がログインシェルを起こさない #1769 を保つ）
                        let managed = self
                            .fetch
                            .as_ref()
                            .and_then(|config| fetch::managed_entry(config, spec));
                        if let Launch::TimedOut { .. } = &missing {
                            row["timed_out"] = json!(true);
                        }
                        if let Launch::Broken {
                            program_path,
                            detail,
                        } = &missing
                        {
                            row["broken"] = json!({ "path": program_path, "detail": detail });
                        }
                        match managed {
                            Some((program, dir)) => {
                                row["installed"] = json!(true);
                                row["source"] = json!("managed");
                                row["path"] = json!(program.display().to_string());
                                row["disk_bytes"] = json!(fetch::dir_size(&dir));
                            }
                            None => {
                                row["installed"] = json!(false);
                                let mut record = NotInstalled::from_launch(spec, missing);
                                record.fetch_error = self
                                    .lock()
                                    .not_installed
                                    .get(spec.id)
                                    .and_then(|r| r.fetch_error.clone());
                                merge(&mut row, not_installed_guidance(spec, &record, can_fetch));
                            }
                        }
                    }
                }
                row
            })
            .collect();
        json!({ "enabled": true, "servers": rows })
    }

    /// 実行ファイルの解決（#1769）。キャッシュが使えればそれを、無ければ引いて覚える。
    /// 戻り値の `bool` はキャッシュから答えたか
    fn resolve(&self, spec: &'static ServerSpec) -> (Launch, bool) {
        let activity = tako_core::shell_activity::epoch();
        if let Some(hit) = self.cached_launch(spec, activity) {
            return (hit, true);
        }
        inject_resolve_delay();
        // 引く直前の世代（#2746）。引いている間に覚えが捨てられたら（restart / 入った）この答えは書かない
        let generation = self.lock().resolved_generation(spec.id);
        // 解決は待ちうる（ログインシェル）のでロックの外で
        let launch = (self.config.launcher)(spec);
        self.remember_resolved(
            spec.id,
            generation,
            Resolved {
                launch: launch.clone(),
                activity,
            },
        );
        (launch, false)
    }

    /// 解決の答えを覚える（#1769）。**書く口はここだけ**（#2746。番犬が名指す）。`generation` は引く直前に
    /// 読んだ世代で、その後に覚えが捨てられていれば（restart の前に始まった解決が後から着地した）
    /// 古い答えなので書かない。A/B（`TAKO_2746_LEGACY=1`）は世代を見ずに書く
    fn remember_resolved(&self, id: &'static str, generation: u64, resolved: Resolved) {
        let mut inner = self.lock();
        if !legacy_2746() && inner.resolved_generation(id) != generation {
            return;
        }
        inner.resolved.insert(id, resolved);
    }

    /// 解決の覚えを捨てる（#1769 の引き直し。`name` が `None` なら表の全部）。**捨てる口はここだけ**
    /// （#2746）。捨てたものの世代を進めるので、捨てる前に始まって後から着地する解決の答えは
    /// [`Self::remember_resolved`] が書かない。解決に渡る spec はどれもこの表から来る（`resolve_document`）
    fn forget_resolved(&self, inner: &mut Inner, name: Option<&str>) {
        for spec in self.config.table {
            if name.is_some_and(|n| n != spec.id) {
                continue;
            }
            inner.resolved.remove(spec.id);
            let generation = inner.resolved_gen.entry(spec.id).or_insert(0);
            *generation = generation.wrapping_add(1);
        }
    }

    fn cached_launch(&self, spec: &ServerSpec, activity: u64) -> Option<Launch> {
        self.lock()
            .resolved
            .get(spec.id)
            .filter(|r| r.fresh(activity))
            .map(|r| r.launch.clone())
    }

    /// 表のすべてを解決する。キャッシュに無いものは**並行して**引く
    /// （ログインシェルを 1 つずつ待つと 4 つぶんの合計になる）
    fn resolve_all(&self, specs: &'static [ServerSpec]) -> Vec<(Launch, bool)> {
        let activity = tako_core::shell_activity::epoch();
        let hits: Vec<Option<Launch>> = specs
            .iter()
            .map(|spec| self.cached_launch(spec, activity))
            .collect();
        std::thread::scope(|scope| {
            let handles: Vec<_> = specs
                .iter()
                .zip(hits)
                .map(|(spec, hit)| match hit {
                    Some(launch) => Err((launch, true)),
                    None => Ok(scope.spawn(move || self.resolve(spec))),
                })
                .collect();
            specs
                .iter()
                .zip(handles)
                .map(|(spec, handle)| match handle {
                    Err(hit) => hit,
                    Ok(handle) => handle.join().unwrap_or_else(|_| {
                        (
                            Launch::NotFound {
                                program: spec.program.to_string(),
                                override_env: None,
                            },
                            false,
                        )
                    }),
                })
                .collect()
        })
    }

    fn logs(&self, name: Option<&str>) -> Value {
        let inner = self.lock();
        let servers: Vec<Value> = inner
            .servers
            .iter()
            .filter(|(k, _)| name.is_none_or(|n| n == k.id))
            .map(|(key, slot)| {
                let lines = slot
                    .process
                    .as_ref()
                    .map(|p| p.stderr_tail())
                    .unwrap_or_else(|| slot.last_stderr.clone());
                json!({
                    "id": key.id,
                    "root": key.root.display().to_string(),
                    "stderr": lines,
                })
            })
            .collect();
        json!({
            "enabled": true,
            "note": text::STDERR_NOTE.text(),
            "raw_log_dir": self.config.raw_log_dir.as_ref().map(|d| d.display().to_string()),
            "servers": servers,
        })
    }
}

// --- 右クリックメニュー（#1684）---------------------------------------------

impl Shared {
    fn menu_capabilities_now(&self, path: &Path) -> MenuCapabilities {
        let Some(resolved) = self.resolve_document(path) else {
            return MenuCapabilities::Failed(GotoError::NoServer);
        };
        let spec = resolved.spec;
        if let Some(error) = self.not_installed_error(spec) {
            return MenuCapabilities::Failed(error);
        }
        let uri = tako_core::file_uri::from_path(path);
        let opened = self.lock().docs.get(&uri).map(|doc| doc.key.clone());
        // 開いていなければ `open` と同じ規則でサーバを決める（ルートの検出はロックの外で）
        let key = opened.unwrap_or_else(|| ServerKey {
            id: spec.id,
            root: root::find_root(spec, path),
        });
        let inner = self.lock();
        let Some(slot) = inner.servers.get(&key) else {
            return MenuCapabilities::Pending;
        };
        match (slot.lifecycle.state, &slot.capabilities) {
            (ServerState::Running, Some(capabilities)) => MenuCapabilities::Ready {
                server: spec.id,
                capabilities: capabilities.clone(),
            },
            (ServerState::GaveUp | ServerState::Stopped, _) => {
                MenuCapabilities::Failed(GotoError::Unavailable {
                    server: spec.id,
                    state: slot.lifecycle.state,
                    crashes: slot.lifecycle.crashes,
                    held: slot.autostart_held,
                })
            }
            (ServerState::Unconfigured, _) => match unconfigured_error(spec, slot) {
                Some(error) => MenuCapabilities::Failed(error),
                None => MenuCapabilities::Pending,
            },
            _ => MenuCapabilities::Pending,
        }
    }

    fn menu_capabilities(&self, request: &MenuRequest) -> Result<(&'static str, Value), GotoError> {
        match self.menu_capabilities_now(&request.path) {
            MenuCapabilities::Ready {
                server,
                capabilities,
            } => return Ok((server, capabilities)),
            MenuCapabilities::Failed(error) => return Err(error),
            MenuCapabilities::Pending => {}
        }
        let deadline = Instant::now() + request.timeout;
        let Some(resolved) = self.resolve_document(&request.path) else {
            return Err(GotoError::NoServer);
        };
        let spec = resolved.spec;
        let uri = tako_core::file_uri::from_path(&request.path);
        // 開いていなければ問い合わせのあいだだけ開く（定義ジャンプ・整形・補完と同じ 1 本）
        let _transient =
            self.open_for_request(&request.path, &uri, spec, request.document.as_deref())?;
        let (_, capabilities, _) =
            self.wait_ready(&uri, spec, request.timeout, deadline, &|| false)?;
        Ok((spec.id, capabilities))
    }
}

// --- 参照検索・呼び出し階層・型階層（#1685）---------------------------------

/// 場所の本文の読み置き（1 回の答えの中で同じファイルを何度も読まない）。
/// 開いている文書はサーバが見ている写し、それ以外はディスクの中身から抜粋と桁を取る
struct PlaceSource<'a> {
    shared: &'a Shared,
    texts: std::collections::HashMap<String, Option<String>>,
}

impl PlaceSource<'_> {
    fn place(
        &mut self,
        uri: &str,
        line: usize,
        character: usize,
    ) -> Option<tako_core::lsp::xref::Place> {
        let path = tako_core::lsp::goto::path_of_uri(uri, cfg!(windows))?;
        let shared = self.shared;
        let text = self.texts.entry(uri.to_string()).or_insert_with(|| {
            shared.shadow_text(uri).or_else(|| {
                std::fs::read(&path)
                    .ok()
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
            })
        });
        Some(super::xref::place_of(
            uri.to_string(),
            path,
            line,
            character,
            text.as_deref(),
        ))
    }

    fn seeds(
        &mut self,
        items: Vec<tako_core::lsp::xref::HierarchyItem>,
    ) -> Vec<tako_core::lsp::xref::NodeSeed> {
        items
            .into_iter()
            .filter_map(|item| {
                Some(tako_core::lsp::xref::NodeSeed {
                    place: self.place(&item.uri, item.line, item.character)?,
                    name: item.name,
                    kind: item.kind,
                    detail: item.detail,
                    raw: item.raw,
                })
            })
            .collect()
    }
}

impl Shared {
    fn xref(&self, request: &XrefRequest) -> Result<XrefAnswer, GotoError> {
        use tako_core::lsp::xref as core;
        let deadline = Instant::now() + request.timeout;
        let Some(resolved) = self.resolve_document(&request.path) else {
            return Err(GotoError::NoServer);
        };
        let spec = resolved.spec;
        let uri = tako_core::file_uri::from_path(&request.path);
        // 開いていなければ問い合わせのあいだだけ開く（定義ジャンプと同じ 1 本）
        let _transient =
            self.open_for_request(&request.path, &uri, spec, request.document.as_deref())?;
        let (process, capabilities, key) =
            self.wait_ready(&uri, spec, request.timeout, deadline, &|| false)?;
        if !core::server_supports(&capabilities, request.kind) {
            return Err(GotoError::Unsupported { server: spec.id });
        }
        // 問い合わせる位置は**サーバが見ている本文**で LSP の座標へ直す（#1769）
        let at = {
            let inner = self.lock();
            let Some(doc) = inner.docs.get(&uri) else {
                return Err(GotoError::Closed);
            };
            position::lsp_position_of_line_col(&doc.text, request.line, request.column)
        };
        let mut empty = super::goto::EmptyAnswer::default();
        let mut modified = super::goto::ContentModified::default();
        loop {
            empty.sent(self.sent_while_loading(&key));
            let answer = match self.xref_once(&process, &uri, spec, request, at, deadline) {
                Ok(answer) => answer,
                // #2673: 変更で古くなった答え（prepare・展開のどこで受けても）は済むのを待って問い直す
                Err(error) if error.is_content_modified() => {
                    match self.after_content_modified(
                        &key,
                        request.kind.method(),
                        deadline,
                        &|| false,
                        &mut modified,
                    ) {
                        super::goto::Loading::Retry => continue,
                        super::goto::Loading::Settled => return Err(error),
                        super::goto::Loading::TimedOut => {
                            return Err(GotoError::Timeout {
                                server: spec.id,
                                secs: request.timeout.as_secs(),
                                starting: true,
                            })
                        }
                        super::goto::Loading::Abandoned => return Err(GotoError::Closed),
                    }
                }
                Err(error) => return Err(error),
            };
            if !answer.is_empty() {
                return Ok(answer);
            }
            // 空の答え: 読み込み中のサーバなら済むのを待って問い直す（定義ジャンプと同じ）
            match self.wait_after_empty(&key, deadline, &|| false, &mut empty) {
                super::goto::Loading::Retry => continue,
                super::goto::Loading::Settled => return Ok(answer),
                super::goto::Loading::TimedOut => {
                    return Err(GotoError::Timeout {
                        server: spec.id,
                        secs: request.timeout.as_secs(),
                        starting: true,
                    })
                }
                super::goto::Loading::Abandoned => return Err(GotoError::Closed),
            }
        }
    }

    /// 要求を 1 回投げて、答えを tako の座標へ直す（階層は根ごとに 1 段の展開まで）
    fn xref_once(
        &self,
        process: &ServerProcess,
        uri: &str,
        spec: &'static ServerSpec,
        request: &XrefRequest,
        (line, character): (usize, usize),
        deadline: Instant,
    ) -> Result<XrefAnswer, GotoError> {
        use tako_core::lsp::xref as core;
        let remaining = || {
            deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1))
        };
        let position = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
        });
        let mut source = PlaceSource {
            shared: self,
            texts: std::collections::HashMap::new(),
        };
        let Some(prepare) = request.kind.prepare_method() else {
            let mut params = position;
            // 宣言も参照に含める（一覧の先頭に定義が出る = VSCode の「すべての参照の検索」と同じ）
            params["context"] = json!({ "includeDeclaration": true });
            let answer = process
                .request(request.kind.method(), params, remaining())
                .map_err(|e| rpc_failure(spec, request.timeout, e))?;
            let (locations, total) = core::parse_references(&answer);
            let kept = locations.len();
            let items: Vec<core::Place> = locations
                .into_iter()
                .filter_map(|l| source.place(&l.uri, l.line, l.character))
                .collect();
            return Ok(XrefAnswer::List {
                server: spec.id,
                // 場所へ直せなかったもの（ローカルでない URI）は数えない
                total: total - (kept - items.len()),
                items,
            });
        };
        let answer = process
            .request(prepare, position, remaining())
            .map_err(|e| rpc_failure(spec, request.timeout, e))?;
        let roots: Vec<core::HierarchyItem> = core::parse_items(&answer)
            .into_iter()
            .take(core::MAX_ROOTS)
            .collect();
        let mut out = Vec::with_capacity(roots.len());
        for root in roots {
            let expanded = process
                .request(
                    request.kind.method(),
                    json!({ "item": root.raw }),
                    remaining(),
                )
                .map_err(|e| rpc_failure(spec, request.timeout, e))?;
            let children = source.seeds(core::parse_expand(&expanded, request.kind));
            if let Some(seed) = source.seeds(vec![root]).pop() {
                out.push((seed, Some(children)));
            }
        }
        Ok(XrefAnswer::Tree {
            server: spec.id,
            roots: out,
        })
    }

    fn xref_expand(&self, request: &ExpandRequest) -> Result<ExpandAnswer, GotoError> {
        use tako_core::lsp::xref as core;
        let deadline = Instant::now() + request.timeout;
        let Some(resolved) = self.resolve_document(&request.path) else {
            return Err(GotoError::NoServer);
        };
        let spec = resolved.spec;
        let uri = tako_core::file_uri::from_path(&request.path);
        let _transient = self.open_for_request(&request.path, &uri, spec, None)?;
        let (process, capabilities, key) =
            self.wait_ready(&uri, spec, request.timeout, deadline, &|| false)?;
        if !core::server_supports(&capabilities, request.kind) {
            return Err(GotoError::Unsupported { server: spec.id });
        }
        let mut modified = super::goto::ContentModified::default();
        let answer = loop {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            let error = match process.request(
                request.kind.method(),
                json!({ "item": request.item }),
                remaining,
            ) {
                Ok(answer) => break answer,
                Err(e) => rpc_failure(spec, request.timeout, e),
            };
            // #2673: 変更で古くなった答えは済むのを待って問い直す（参照・階層の 1 段目と同じ判定）
            if error.is_content_modified() {
                match self.after_content_modified(
                    &key,
                    request.kind.method(),
                    deadline,
                    &|| false,
                    &mut modified,
                ) {
                    super::goto::Loading::Retry => continue,
                    super::goto::Loading::Settled => {}
                    super::goto::Loading::TimedOut => {
                        return Err(GotoError::Timeout {
                            server: spec.id,
                            secs: request.timeout.as_secs(),
                            starting: true,
                        })
                    }
                    super::goto::Loading::Abandoned => return Err(GotoError::Closed),
                }
            }
            return Err(error);
        };
        let mut source = PlaceSource {
            shared: self,
            texts: std::collections::HashMap::new(),
        };
        Ok(ExpandAnswer {
            server: spec.id,
            children: source.seeds(core::parse_expand(&answer, request.kind)),
        })
    }
}

// --- 定義ジャンプ（#1680）---------------------------------------------------

impl Shared {
    fn goto(&self, request: &GotoRequest) -> Result<GotoAnswer, GotoError> {
        let deadline = Instant::now() + request.timeout;
        let Some(resolved) = self.resolve_document(&request.path) else {
            return Err(GotoError::NoServer);
        };
        let spec = resolved.spec;
        let uri = tako_core::file_uri::from_path(&request.path);
        // 開いていなければ問い合わせのあいだだけ開く（lease が落ちると didClose）
        let _transient =
            self.open_for_request(&request.path, &uri, spec, request.document.as_deref())?;
        let (process, capabilities, key) =
            self.wait_ready(&uri, spec, request.timeout, deadline, &|| false)?;
        if !tako_core::lsp::goto::server_supports(&capabilities, request.kind) {
            return Err(GotoError::Unsupported { server: spec.id });
        }
        // 問い合わせる位置は**サーバが見ている本文**（送った写し）で LSP の座標へ直す
        // （#1769: 単独の `\r` の後ろは LSP では次の行。画面の 1 行だけでは数えられない）
        let at = {
            let inner = self.lock();
            let Some(doc) = inner.docs.get(&uri) else {
                return Err(GotoError::Closed);
            };
            position::lsp_position_of_line_col(&doc.text, request.line, request.column)
        };
        let mut empty = super::goto::EmptyAnswer::default();
        let mut modified = super::goto::ContentModified::default();
        loop {
            empty.sent(self.sent_while_loading(&key));
            let targets = match self.goto_once(&process, &uri, spec, request, at, deadline) {
                Ok(targets) => targets,
                // #2673: 変更で古くなった答え（読み込み直しの最中の取り消し）は済むのを待って問い直す
                Err(error) if error.is_content_modified() => {
                    match self.after_content_modified(
                        &key,
                        request.kind.method(),
                        deadline,
                        &|| false,
                        &mut modified,
                    ) {
                        super::goto::Loading::Retry => continue,
                        super::goto::Loading::Settled => return Err(error),
                        super::goto::Loading::TimedOut => {
                            return Err(GotoError::Timeout {
                                server: spec.id,
                                secs: request.timeout.as_secs(),
                                starting: true,
                            })
                        }
                        super::goto::Loading::Abandoned => return Err(GotoError::Closed),
                    }
                }
                Err(error) => return Err(error),
            };
            if !targets.is_empty() {
                return Ok(GotoAnswer {
                    server: spec.id,
                    targets,
                });
            }
            // 空の答え: 読み込み中のサーバ（rust-analyzer は読み込みの前の問い合わせに空で答える）
            // なら、済むのを待って問い直す。済んでいる / 状態を送らないサーバなら見つからない
            match self.wait_after_empty(&key, deadline, &|| false, &mut empty) {
                super::goto::Loading::Retry => continue,
                super::goto::Loading::Settled => {
                    return Ok(GotoAnswer {
                        server: spec.id,
                        targets,
                    })
                }
                super::goto::Loading::TimedOut => {
                    return Err(GotoError::Timeout {
                        server: spec.id,
                        secs: request.timeout.as_secs(),
                        starting: true,
                    })
                }
                // 定義ジャンプは待ちを打ち切らない（`|| false`）。届いたら閉じたのと同じに抜ける
                super::goto::Loading::Abandoned => return Err(GotoError::Closed),
            }
        }
    }

    /// 要求を 1 回投げて、答えを tako の座標へ直す
    fn goto_once(
        &self,
        process: &ServerProcess,
        uri: &str,
        spec: &'static ServerSpec,
        request: &GotoRequest,
        (line, character): (usize, usize),
        deadline: Instant,
    ) -> Result<Vec<super::goto::GotoTarget>, GotoError> {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
        });
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        let answer = process
            .request(request.kind.method(), params, remaining)
            .map_err(|e| rpc_failure(spec, request.timeout, e))?;
        Ok(tako_core::lsp::goto::parse_locations(&answer)
            .into_iter()
            .filter_map(|location| {
                let path = tako_core::lsp::goto::path_of_uri(&location.uri, cfg!(windows))?;
                let shadow = self.shadow_text(&location.uri);
                let disk = match &shadow {
                    Some(_) => None,
                    None => std::fs::read(&path)
                        .ok()
                        .map(|b| String::from_utf8_lossy(&b).into_owned()),
                };
                let source = shadow.as_deref().or(disk.as_deref());
                Some(super::goto::locate(
                    location.uri,
                    path,
                    location.line,
                    location.character,
                    source,
                ))
            })
            .collect())
    }

    /// 空の答えのあと、サーバの読み込みが済むのを待つ（上限つき）。
    ///
    /// 読み込み中と知らせていれば（`quiescent: false`）済むまで待って `Retry`。状態を
    /// まだ 1 度も知らせていなければ、最初の診断が届くまで（[`super::goto::WARMUP_LIMIT`] まで。
    /// #1977）待つ（状態を送るサーバはその前に送る）。済んでいるサーバは
    /// 待たずに `Settled`（= 本当に見つからない）。待つあいだに `abandoned` が真になったら
    /// `Abandoned`（#1869: 補完の打鍵の要求は次の打鍵・閉じる・文書を閉じるで抜ける）
    fn wait_loaded(
        &self,
        key: &ServerKey,
        deadline: Instant,
        abandoned: &dyn Fn() -> bool,
    ) -> super::goto::Loading {
        let mut waited = false;
        loop {
            if abandoned() {
                return super::goto::Loading::Abandoned;
            }
            if !self.loading_now(key) {
                return if waited {
                    super::goto::Loading::Retry
                } else {
                    super::goto::Loading::Settled
                };
            }
            if Instant::now() >= deadline {
                return super::goto::Loading::TimedOut;
            }
            waited = true;
            std::thread::sleep(super::goto::READY_POLL);
        }
    }

    /// 空の答えの後: 読み込みを待ち、問い直すかを決める（#1930。定義ジャンプ・補完・ホバーの
    /// 3 つが呼ぶ 1 実装）。待ち方は [`Self::wait_loaded`]、問い直しの判定は
    /// [`super::goto::EmptyAnswer`]（読み込み中に送った要求の空は、見る前に済んでいても 1 回だけ
    /// 問い直す）。`empty` は要求を送る直前に、サーバ自身が読み込み中と知らせているか
    /// （[`slot_reported_loading`]）で記録しておく
    fn wait_after_empty(
        &self,
        key: &ServerKey,
        deadline: Instant,
        abandoned: &dyn Fn() -> bool,
        empty: &mut super::goto::EmptyAnswer,
    ) -> super::goto::Loading {
        empty.decide(self.wait_loaded(key, deadline, abandoned))
    }

    /// `-32801`（ContentModified = 変更で古くなった答え）を受けた後: 問い直すかを決め、要るなら
    /// 読み込みが済むのを待つ（#2673。定義ジャンプ・参照・ホバー・名前の変更・整形が呼ぶ 1 実装。
    /// 補完は呼ばない = 問い直さずに 0 件で返す）。判定は [`super::goto::ContentModified`]、
    /// 待ち方は [`Self::wait_loaded`]（#1930 の空の答えと同じ待ち）。
    ///
    /// 返り値: `Retry` = 問い直す / `Settled` = 問い直さない（上限・A/B の旧腕
    /// `TAKO_2673_LEGACY=1`）= 呼び手は受けたエラーをそのまま返す / `TimedOut` / `Abandoned`
    fn after_content_modified(
        &self,
        key: &ServerKey,
        method: &str,
        deadline: Instant,
        abandoned: &dyn Fn() -> bool,
        modified: &mut super::goto::ContentModified,
    ) -> super::goto::Loading {
        use super::goto::{Loading, Requery};
        if super::goto::legacy_2673() {
            return Loading::Settled;
        }
        let loading = self.loading_now(key);
        let step = modified.step(loading);
        crate::diag::perf_log(&format!(
            "lsp content modified: server={} method={method} loading={loading} next={step:?} retries={}",
            key.id,
            modified.retries()
        ));
        match step {
            Requery::GiveUp => Loading::Settled,
            Requery::Now if Instant::now() >= deadline => Loading::TimedOut,
            Requery::Now => Loading::Retry,
            // 見た時点で済んでいた（`Settled`）も、待って済んだ（`Retry`）も問い直す
            Requery::AfterLoading => match self.wait_loaded(key, deadline, abandoned) {
                Loading::Settled | Loading::Retry => Loading::Retry,
                other => other,
            },
        }
    }

    /// 要求を送る直前: その答えが空なら 1 回だけ問い直す対象か（[`slot_sent_while_loading`]。**待たない**）
    fn sent_while_loading(&self, key: &ServerKey) -> bool {
        self.lock()
            .servers
            .get(key)
            .is_some_and(slot_sent_while_loading)
    }

    /// サーバがいま読み込み中か（**待たない**。ロックを短く取るだけ）。
    ///
    /// `quiescent: false` を知らせている、または状態をまだ 1 度も知らせておらず最初の診断も
    /// まだ届いていない（#1977）なら読み込み中。[`Self::wait_loaded`] と
    /// 補完の「読み込み中」の答え（#1869）・`tako lsp status` の `loading` が同じ判定を引く
    fn loading_now(&self, key: &ServerKey) -> bool {
        self.lock().servers.get(key).is_some_and(slot_loading)
    }

    /// 未導入と分かっていれば、その理由と導入コマンド（#983）
    fn not_installed_error(&self, spec: &'static ServerSpec) -> Option<GotoError> {
        let inner = self.lock();
        let record = inner.not_installed.get(spec.id)?;
        let can_fetch = self.fetch.as_ref().is_some_and(|c| c.can_fetch(spec));
        let guidance = not_installed_guidance(spec, record, can_fetch);
        let field = |key: &str| guidance[key].as_str().unwrap_or_default().to_string();
        Some(GotoError::NotInstalled {
            server: spec.id,
            reason: field("reason"),
            next_step: field("next_step"),
            install_command: spec.install.command(),
        })
    }

    /// 文書を受け持つサーバが握手を終えて `didOpen` まで済むのを待つ（上限つき）
    fn wait_ready(
        &self,
        uri: &str,
        spec: &'static ServerSpec,
        timeout: Duration,
        deadline: Instant,
        abandoned: &dyn Fn() -> bool,
    ) -> Result<(Arc<ServerProcess>, Value, ServerKey), GotoError> {
        loop {
            // 待っているあいだに要らなくなった（#1682: 次の打鍵の補完に置き換わった）。
            // 呼び手が理由を見分ける（ここでは閉じたのと同じに抜ける）
            if abandoned() {
                return Err(GotoError::Closed);
            }
            {
                let inner = self.lock();
                let Some(doc) = inner.docs.get(uri) else {
                    return Err(GotoError::Closed);
                };
                if let Some(slot) = inner.servers.get(&doc.key) {
                    match slot.lifecycle.state {
                        ServerState::Running if doc.opened == Some(slot.generation) => {
                            if let (Some(process), Some(capabilities)) =
                                (&slot.process, &slot.capabilities)
                            {
                                return Ok((
                                    Arc::clone(process),
                                    capabilities.clone(),
                                    doc.key.clone(),
                                ));
                            }
                        }
                        ServerState::GaveUp | ServerState::Stopped => {
                            return Err(GotoError::Unavailable {
                                server: spec.id,
                                state: slot.lifecycle.state,
                                crashes: slot.lifecycle.crashes,
                                held: slot.autostart_held,
                            })
                        }
                        // #1951: 前提が未設定なら待たない（満たされるまで起きない）
                        ServerState::Unconfigured => {
                            if let Some(error) = unconfigured_error(spec, slot) {
                                return Err(error);
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(error) = self.not_installed_error(spec) {
                return Err(error);
            }
            if Instant::now() >= deadline {
                return Err(GotoError::Timeout {
                    server: spec.id,
                    secs: timeout.as_secs(),
                    starting: true,
                });
            }
            std::thread::sleep(super::goto::READY_POLL);
        }
    }

    /// 問い合わせのために文書を開く（#1680 / #1683 / #1682）。既に開いていれば持ち手として加わる。
    ///
    /// 開いていなければ**問い合わせのあいだだけ**開く（返す持ち手が落ちると `didClose`）。本文は
    /// `document`（編集セッションの全文）、無ければディスクの中身。「開いただけではサーバを
    /// 起こさない」（設計書 §16-2）は保ったまま、利用者が明示的に問い合わせたときだけ起こす
    fn open_for_request(
        &self,
        path: &Path,
        uri: &str,
        spec: &'static ServerSpec,
        document: Option<&str>,
    ) -> Result<Option<Arc<DocLease>>, GotoError> {
        // 開いていれば持ち手として加わる（#1682）。加わらずに相乗りすると、同じ文書への
        // 問い合わせが 2 本重なったとき先に終わった側の一時の持ち手が didClose を送り、
        // 後の側が答えの直前で文書を失う
        if let Some(lease) = self.join(uri) {
            return Ok(Some(lease));
        }
        if let Some(error) = self.not_installed_error(spec) {
            return Err(error);
        }
        let source = match document {
            Some(document) => std::borrow::Cow::Borrowed(document),
            None => {
                let bytes = std::fs::read(path).map_err(|e| GotoError::Unreadable {
                    error: e.kind().to_string(),
                })?;
                std::borrow::Cow::Owned(String::from_utf8_lossy(&bytes).into_owned())
            }
        };
        match self.open(path, &source, 0) {
            // すれ違いで別のペインが開いていれば、その文書の持ち手に加わる（#1769）
            DocLink::Open(lease) => Ok(Some(lease)),
            // 断られた = 未導入の記録がある / 受け持つサーバが無い
            _ => Err(self
                .not_installed_error(spec)
                .unwrap_or(GotoError::NoServer)),
        }
    }

    /// 開いている文書ならサーバへ送った本文の写し（URI は照合用の正規化で突き合わせる）
    fn shadow_text(&self, uri: &str) -> Option<String> {
        let wanted = uri_key(uri);
        self.lock()
            .docs
            .values()
            .find(|d| d.uri_key == wanted)
            .map(|d| d.text.clone())
    }

    fn format(&self, request: &FormatRequest) -> Result<FormatAnswer, FormatError> {
        use tako_core::lsp::format as fmt;
        let deadline = Instant::now() + request.timeout;
        let Some(resolved) = self.resolve_document(&request.path) else {
            return Err(FormatError::Lsp(GotoError::NoServer));
        };
        let spec = resolved.spec;
        let uri = tako_core::file_uri::from_path(&request.path);
        let _transient = self
            .open_for_request(&request.path, &uri, spec, Some(&request.text))
            .map_err(FormatError::Lsp)?;
        let (process, capabilities, key) = self
            .wait_ready(&uri, spec, request.timeout, deadline, &|| false)
            .map_err(FormatError::Lsp)?;
        let ranged = request.range.is_some();
        if !fmt::server_supports(&capabilities, ranged) {
            return Err(FormatError::Unsupported {
                server: spec.id,
                ranged,
            });
        }
        // サーバが見ている本文を頼む本文へ揃える（打鍵の直後で同期がまだ / 同じファイルの
        // 別のペインが後から編集した。どちらも答えの座標が頼んだ本文とずれる）
        self.align_shadow(&uri, &request.text, spec)
            .map_err(FormatError::Lsp)?;
        let params = fmt::params(&uri, &request.text, request.options, request.range.clone());
        let mut modified = super::goto::ContentModified::default();
        let answer = loop {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            let error = match process.request(fmt::method(ranged), params.clone(), remaining) {
                Ok(answer) => break answer,
                Err(super::server::RpcError::Timeout(_)) => {
                    return Err(FormatError::Lsp(GotoError::Timeout {
                        server: spec.id,
                        secs: request.timeout.as_secs(),
                        starting: false,
                    }))
                }
                Err(super::server::RpcError::Server(e)) => GotoError::ServerError {
                    server: spec.id,
                    code: e.code,
                    detail: e.message,
                },
                Err(_) => return Err(FormatError::Lsp(GotoError::Crashed { server: spec.id })),
            };
            // #2673: 変更で古くなった答えは済むのを待って問い直す（問い直した答えを当てる。待つあいだに
            // 写しが変わっていれば下の `Stale` で断る = 古い本文への答えは当てない）
            if error.is_content_modified() {
                match self.after_content_modified(
                    &key,
                    fmt::method(ranged),
                    deadline,
                    &|| false,
                    &mut modified,
                ) {
                    super::goto::Loading::Retry => continue,
                    super::goto::Loading::Settled => {}
                    super::goto::Loading::TimedOut => {
                        return Err(FormatError::Lsp(GotoError::Timeout {
                            server: spec.id,
                            secs: request.timeout.as_secs(),
                            starting: true,
                        }))
                    }
                    super::goto::Loading::Abandoned => {
                        return Err(FormatError::Lsp(GotoError::Closed))
                    }
                }
            }
            return Err(FormatError::Lsp(error));
        };
        // 待つあいだに写しが変わった（打鍵・別のペイン）= 答えの座標は今の本文に合わない
        if self.shadow_text(&uri).as_deref() != Some(request.text.as_str()) {
            return Err(FormatError::Stale);
        }
        let invalid = |detail: String| FormatError::InvalidEdits {
            server: spec.id,
            detail,
        };
        let changes =
            fmt::parse_text_edits(&answer, &request.text).map_err(|e| invalid(e.to_string()))?;
        let ordered = tako_core::text_edit::order_changes(&request.text, changes)
            .map_err(|e| invalid(e.to_string()))?;
        let (changes, dropped) = match &request.range {
            Some(range) => {
                fmt::restrict_to_range(&request.text, ordered, range).map_err(|outside| {
                    FormatError::OutsideRange {
                        server: spec.id,
                        count: outside.count,
                    }
                })?
            }
            None => (ordered, 0),
        };
        Ok(FormatAnswer {
            server: spec.id,
            changes,
            dropped,
        })
    }

    /// サーバが見ている本文（写し）を `text` に揃える（#1683。リネーム = #1686 も通る）。揃っていれば何も送らない。
    ///
    /// 版は文書ごとに単調に 1 つ進める（#1769 の規則）。持ち手ごとの「取り込んだ版」は
    /// 触らない: 次にそのペインが同期したとき、本文が同じなら送らずに版だけ覚える
    fn align_shadow(
        &self,
        uri: &str,
        text: &str,
        spec: &'static ServerSpec,
    ) -> Result<(), GotoError> {
        let mut guard = self.lock();
        let inner = &mut *guard;
        let Some(doc) = inner.docs.get_mut(uri) else {
            return Err(GotoError::Closed);
        };
        if doc.text == text {
            return Ok(());
        }
        let version = doc.version.saturating_add(1);
        let live = inner.servers.get(&doc.key).and_then(|slot| {
            (slot.lifecycle.state == ServerState::Running && doc.opened == Some(slot.generation))
                .then(|| slot.process.clone().map(|p| (p, slot.sync_kind)))
                .flatten()
        });
        if let Some((process, kind)) = live {
            if let Some(changes) = content_changes(kind, &doc.text, text) {
                let params = json!({
                    "textDocument": { "uri": uri, "version": version },
                    "contentChanges": changes,
                });
                if process.notify("textDocument/didChange", params).is_err() {
                    return Err(GotoError::Crashed { server: spec.id });
                }
            }
        }
        replace_text(&mut doc.text, text);
        doc.version = version;
        Ok(())
    }
}

// --- リネーム（#1686）-----------------------------------------------------------

impl Shared {
    fn rename(&self, request: &RenameRequest) -> Result<RenameAnswer, RenameError> {
        use tako_core::lsp::rename as core;
        let deadline = Instant::now() + request.timeout;
        let Some(resolved) = self.resolve_document(&request.path) else {
            return Err(RenameError::Lsp(GotoError::NoServer));
        };
        let spec = resolved.spec;
        let uri = tako_core::file_uri::from_path(&request.path);
        // 開いていなければ問い合わせのあいだだけ開く（定義ジャンプ・整形と同じ 1 本）
        let _transient = self
            .open_for_request(&request.path, &uri, spec, request.document.as_deref())
            .map_err(RenameError::Lsp)?;
        let (process, capabilities, key) = self
            .wait_ready(&uri, spec, request.timeout, deadline, &|| false)
            .map_err(RenameError::Lsp)?;
        if !core::server_supports(&capabilities) {
            return Err(RenameError::Unsupported { server: spec.id });
        }
        // サーバが見ている本文を頼む本文へ揃える（整形と同じ理由: 打鍵の直後・別のペインの編集）
        if let Some(document) = &request.document {
            self.align_shadow(&uri, document, spec)
                .map_err(RenameError::Lsp)?;
        }
        let Some(base) = self.shadow_text(&uri) else {
            return Err(RenameError::Lsp(GotoError::Closed));
        };
        // 問い合わせる位置は**サーバが見ている本文**で LSP の座標へ直す（#1769）
        let (line, character) =
            position::lsp_position_of_line_col(&base, request.line, request.column);
        let at = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
        });
        let remaining = || {
            deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1))
        };
        // #2673: 変更で古くなった答え（-32801）は済むのを待って問い直す。prepare と本体の 2 か所が
        // 同じ回数の枠を使う。`Ok(())` = 問い直す / `Err` = その失敗で返す（上限なら受けたエラー）。
        // A/B の旧腕（`TAKO_2673_LEGACY=1`）は呼ばない = prepare は断り・本体は `Refused` のまま
        let mut modified = super::goto::ContentModified::default();
        let mut requery = |method: &str, code: i64, detail: String| -> Result<(), RenameError> {
            match self.after_content_modified(&key, method, deadline, &|| false, &mut modified) {
                super::goto::Loading::Retry => Ok(()),
                super::goto::Loading::Settled => Err(RenameError::Lsp(GotoError::ServerError {
                    server: spec.id,
                    code,
                    detail,
                })),
                super::goto::Loading::TimedOut => Err(RenameError::Lsp(GotoError::Timeout {
                    server: spec.id,
                    secs: request.timeout.as_secs(),
                    starting: true,
                })),
                super::goto::Loading::Abandoned => Err(RenameError::Lsp(GotoError::Closed)),
            }
        };
        let content_modified =
            |code: i64| super::goto::is_content_modified(code) && !super::goto::legacy_2673();
        let mut placeholder = None;
        if core::supports_prepare(&capabilities) {
            let mut empty = super::goto::EmptyAnswer::default();
            loop {
                empty.sent(self.sent_while_loading(&key));
                let detail = match process.request(core::PREPARE_METHOD, at.clone(), remaining()) {
                    Ok(answer) => match core::parse_prepare(&answer) {
                        core::Prepared::Accepted { placeholder: shown } => {
                            // 範囲だけの答え（rust-analyzer）は、その範囲の字面を今の名前にする
                            placeholder = shown.or_else(|| {
                                let (start, end) = core::prepare_range(&answer)?;
                                let index = position::LineIndex::new(&base);
                                let from = index.byte_offset(start.0, start.1);
                                let to = index.byte_offset(end.0, end.1);
                                base.get(from..to).map(str::to_string)
                            });
                            break;
                        }
                        core::Prepared::Rejected => None,
                    },
                    Err(RpcError::Server(e)) if content_modified(e.code) => {
                        requery(core::PREPARE_METHOD, e.code, e.message)?;
                        continue;
                    }
                    // 断りはエラーでも来る（rust-analyzer は「No references found at position」）
                    Err(RpcError::Server(e)) => Some(e.message),
                    Err(e) => return Err(RenameError::Lsp(rpc_failure(spec, request.timeout, e))),
                };
                // 断り: 読み込み中のサーバなら済むのを待って問い直す（定義ジャンプの空の答えと同じ判定）
                match self.wait_after_empty(&key, deadline, &|| false, &mut empty) {
                    super::goto::Loading::Retry => continue,
                    super::goto::Loading::Settled => {
                        return Err(RenameError::Rejected {
                            server: spec.id,
                            detail,
                        })
                    }
                    super::goto::Loading::TimedOut => {
                        return Err(RenameError::Lsp(GotoError::Timeout {
                            server: spec.id,
                            secs: request.timeout.as_secs(),
                            starting: true,
                        }))
                    }
                    super::goto::Loading::Abandoned => {
                        return Err(RenameError::Lsp(GotoError::Closed))
                    }
                }
            }
        }
        let mut params = at;
        params["newName"] = json!(request.new_name);
        // 問い直した答えを当てる（待つあいだに写しが変わっていれば下の `Stale` で断る = 古い答えは当てない）
        let answer = loop {
            match process.request(core::METHOD, params.clone(), remaining()) {
                Ok(answer) => break answer,
                Err(RpcError::Server(e)) if content_modified(e.code) => {
                    requery(core::METHOD, e.code, e.message)?;
                }
                Err(RpcError::Server(e)) => {
                    return Err(RenameError::Refused {
                        server: spec.id,
                        detail: e.message,
                    })
                }
                Err(e) => return Err(RenameError::Lsp(rpc_failure(spec, request.timeout, e))),
            }
        };
        // 待つあいだに写しが変わった（打鍵・別のペイン）= 答えの座標は今の本文に合わない
        if self.shadow_text(&uri).as_deref() != Some(base.as_str()) {
            return Err(RenameError::Stale);
        }
        let invalid = |detail: String| RenameError::InvalidEdits {
            server: spec.id,
            detail,
        };
        let edit = core::parse_workspace_edit(&answer).map_err(|e| invalid(e.to_string()))?;
        let source_key = uri_key(&uri);
        let is_source = |u: &str| uri_key(u) == source_key;
        // 頼んだファイルへの書き換え（座標はサーバが見ていた本文 = `base`）
        let source_edits: Vec<Value> = edit
            .files
            .iter()
            .filter(|f| is_source(&f.uri))
            .flat_map(|f| f.edits.iter().cloned())
            .collect();
        let changes = tako_core::lsp::format::parse_text_edits(&Value::Array(source_edits), &base)
            .map_err(|e| invalid(e.to_string()))?;
        let source_changes = tako_core::text_edit::order_changes(&base, changes)
            .map_err(|e| invalid(e.to_string()))?;
        // 場所の本文: 頼んだファイルは `base`、開いている文書はサーバの写し、それ以外はディスクの中身
        let mut budget = super::rename::MAX_SPOTS;
        let files = edit
            .files
            .iter()
            .map(|file| {
                let source = is_source(&file.uri);
                let path = tako_core::lsp::goto::path_of_uri(&file.uri, cfg!(windows));
                let text = if source {
                    Some(base.clone())
                } else {
                    self.shadow_text(&file.uri).or_else(|| {
                        let bytes = std::fs::read(path.as_ref()?).ok()?;
                        Some(String::from_utf8_lossy(&bytes).into_owned())
                    })
                };
                let take = file.edits.len().min(budget);
                budget -= take;
                RenameFile {
                    uri: file.uri.clone(),
                    path,
                    source,
                    edits: file.edits.len(),
                    // 切り出し安全: edits は編集の Vec
                    spots: core::spots(text.as_deref(), &file.edits[..take]),
                }
            })
            .collect();
        Ok(RenameAnswer {
            server: spec.id,
            placeholder,
            files,
            blocker: core::blocker(&edit, is_source),
            resource_ops: edit.resource_ops,
            source_changes,
        })
    }
}

// --- 補完（#1682）-------------------------------------------------------------

impl Shared {
    /// 列の生きている要求を取り消して新しい番号を配る。前の要求が答えを待っていれば
    /// `$/cancelRequest` を送り、待っていた側を [`RpcError::Cancelled`] で起こす
    fn supersede(&self, lane: Lane) -> u64 {
        let (ticket, previous) = {
            let mut inner = self.lock();
            inner.next_ticket = inner.next_ticket.wrapping_add(1);
            let ticket = inner.next_ticket;
            // 走っている数（`running`）は置き換わった古い要求が抜けるまで数えるので残す
            let inflight = inner.lane(lane);
            inflight.ticket = ticket;
            (ticket, inflight.call.take())
        };
        // 取り消しはロックの外で（待ちの表は別のロック）
        if let Some(process) = previous.and_then(|(p, id)| p.upgrade().map(|p| (p, id))) {
            process.0.cancel_request(&process.1);
        }
        ticket
    }

    /// 取り消し合う要求（打鍵の補完・説明の補い・マウスのホバー）が背景で列へ入る**唯一の口**
    /// （#1893 / #1909）。UI が先に取った番号（`reserved` = `reserve_completion` / `reserve_resolve` /
    /// `reserve_hover`）があればそれを使い、無いときだけここで取る。**背景でここに着く前に** UI が
    /// 取り消していた（一覧を閉じた・語の外へ出た・語から外れた）なら、UI の番号は古くなっているので
    /// 問い合わせずに `Superseded` で抜ける。ここで取り直すと取り消しを追い越して自分が最新になり、
    /// 読み込みが済むまで待ち続ける。返した [`LaneCall`] が生きているあいだは `inflight` に数える
    fn enter_lane(&self, lane: Lane, reserved: Option<u64>) -> LaneCall<'_> {
        self.lock().lane(lane).running += 1;
        // 落とすと数から外れる（注入で止まっているあいだも数える = 背景が走り出したと分かる）
        let mut call = LaneCall {
            shared: self,
            lane,
            ticket: 0,
        };
        hold_for_injection();
        call.ticket = reserved.unwrap_or_else(|| self.supersede(lane));
        call
    }

    fn is_current(&self, lane: Lane, ticket: u64) -> bool {
        self.lock().lane(lane).ticket == ticket
    }

    /// 要求を送って答えを待つ。`lane` があれば列へ載せ、待っているあいだに置き換われば
    /// [`RpcError::Cancelled`] で返る（送る前に置き換わっていたら自分で取り消す）
    fn request_in_lane(
        &self,
        lane: Option<(Lane, u64)>,
        process: &Arc<ServerProcess>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        let call = process.send_request(method, params, timeout)?;
        if let Some((lane, ticket)) = lane {
            let attached = {
                let mut inner = self.lock();
                let inflight = inner.lane(lane);
                if inflight.ticket == ticket {
                    inflight.call = Some((Arc::downgrade(process), call.id.clone()));
                    true
                } else {
                    false
                }
            };
            if !attached {
                process.cancel_request(&call.id);
                return Err(RpcError::Cancelled);
            }
        }
        let result = process.wait(call, timeout);
        if let Some((lane, ticket)) = lane {
            let mut inner = self.lock();
            let inflight = inner.lane(lane);
            if inflight.ticket == ticket {
                inflight.call = None;
            }
        }
        result
    }

    fn completion(&self, request: &CompletionRequest) -> Result<CompletionAnswer, CompletionError> {
        let deadline = Instant::now() + request.timeout;
        // 打鍵の要求は列へ入る（最新の 1 つだけを生かす）。番号は UI が先に取ったもの（#1909。
        // 背景で取り直すと一覧を閉じた取り消しを追い越す = ホバーと同じ口）
        let entered = request
            .superseding
            .then(|| self.enter_lane(Lane::Completion, request.ticket));
        let lane = entered.as_ref().map(LaneCall::key);
        let superseded = || lane.is_some_and(|(lane, ticket)| !self.is_current(lane, ticket));
        let Some(resolved) = self.resolve_document(&request.path) else {
            return Err(GotoError::NoServer.into());
        };
        let spec = resolved.spec;
        let uri = tako_core::file_uri::from_path(&request.path);
        // 開いていなければ問い合わせのあいだだけ開く（定義ジャンプ・整形と同じ 1 本）
        let transient =
            self.open_for_request(&request.path, &uri, spec, request.document.as_deref())?;
        // 起動を待つあいだに次の打鍵に置き換わったら待ちを抜ける（古いスレッドに上限まで
        // 状態を読ませ続けない）
        let ready = self.wait_ready(&uri, spec, request.timeout, deadline, &superseded);
        if superseded() {
            return Err(CompletionError::Superseded);
        }
        let (process, capabilities, key) = ready?;
        if !comp::server_supports(&capabilities) {
            return Err(GotoError::Unsupported { server: spec.id }.into());
        }
        let cursor = comp::At::new(request.line, request.column);
        let started = Instant::now();
        // サーバの読み込みを待ったか（#1869。答えの `waited_for_loading` = CLI / MCP が読み込み中
        // だったと分かる）: 空の答えの後に済むのを待った、か、送ったときにサーバ自身が読み込み中と
        // 知らせていた（rust-analyzer の後半は答えずに済むまで待たせる）
        let mut waited = false;
        // 読み込みを待つあいだに要らなくなったか（次の打鍵・一覧を閉じた・文書を閉じた）。
        // この問い合わせ自身も持ち手として加わっているので、「文書を閉じた」= 始めに居た**ほかの**
        // 持ち手（編集セッション）が全員抜けた（CLI が問い合わせのあいだだけ開いた文書は対象外）
        let own = transient.as_ref().map(|lease| lease.holder);
        let others_hold = || {
            self.lock()
                .docs
                .get(&uri)
                .is_some_and(|doc| doc.holders.keys().any(|holder| Some(*holder) != own))
        };
        let shared_at_start = others_hold();
        let abandoned = || superseded() || (shared_at_start && !others_hold());
        let mut empty = super::goto::EmptyAnswer::default();
        loop {
            // 問い合わせる位置は**サーバが見ている本文**（送った写し）で LSP の座標へ直す（#1769）。
            // 送った時点の文書の版を覚え、答えが届いたときに違っていたらその答えは使わない
            // （候補の範囲は送った本文の座標 = 打ち足した後の本文には当たらない）
            let (at, sent_version) = {
                let inner = self.lock();
                let Some(doc) = inner.docs.get(&uri) else {
                    return Err(GotoError::Closed.into());
                };
                let slot = inner.servers.get(&key);
                let reported = slot.is_some_and(slot_reported_loading);
                empty.sent(slot.is_some_and(slot_sent_while_loading));
                waited |= reported;
                (
                    position::lsp_position_of_line_col(&doc.text, request.line, request.column),
                    doc.version,
                )
            };
            let params = json!({
                "textDocument": { "uri": uri },
                "position": { "line": at.0, "character": at.1 },
                "context": request.trigger.context(),
            });
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            // #2673: 変更で古くなった答え（-32801）は問い直さずに捨てた
            let mut discarded = false;
            let answer = match self.request_in_lane(
                lane,
                &process,
                "textDocument/completion",
                params,
                remaining,
            ) {
                Ok(answer) => answer,
                Err(RpcError::Cancelled) => return Err(CompletionError::Superseded),
                // 答えずに待たせたまま上限（rust-analyzer の読み込みの後半）: 読み込み中と分かる答えに
                Err(RpcError::Timeout(_)) if self.loading_now(&key) => {
                    return Err(CompletionError::Loading {
                        server: spec.id,
                        secs: request.timeout.as_secs(),
                    })
                }
                // #2673: 変更で古くなった答えは問い直さず、未完の 0 件として返す（エラーにしない。
                // 次の打鍵の要求で置き換わる。`isIncomplete` = 打ち足したら問い直す印）。
                // A/B の旧腕（`TAKO_2673_LEGACY=1`）は今までどおり `server-error`
                Err(RpcError::Server(e))
                    if super::goto::is_content_modified(e.code) && !super::goto::legacy_2673() =>
                {
                    crate::diag::perf_log(&format!(
                        "lsp content modified: server={} method=textDocument/completion next=discard",
                        key.id
                    ));
                    discarded = true;
                    json!({ "isIncomplete": true, "items": [] })
                }
                Err(e) => return Err(rpc_failure(spec, request.timeout, e).into()),
            };
            let parsed = comp::parse_response(&answer);
            // 空の答え: 読み込み中のサーバ（rust-analyzer は読み込みの前半の問い合わせに即座に null で
            // 答える = #1869 の実測）なら、済むのを待って問い直す（#1680 と同じ）。**打鍵の要求も待つ**
            // （#1869。待たずに 0 件で返すと GUI は一覧を出さず、済んでも問い直さなかった）。待つあいだに
            // 次の打鍵・一覧を閉じる・文書を閉じるで抜ける（古いスレッドを上限まで残さない）。
            // A/B（`TAKO_1869_LEGACY=1`）は #1869 前 = 打鍵の要求は待たない
            let wait = (!request.superseding || !super::completion::legacy_1869()) && !discarded;
            if parsed.items.is_empty() && wait {
                match self.wait_after_empty(&key, deadline, &abandoned, &mut empty) {
                    super::goto::Loading::Retry => {
                        waited = true;
                        continue;
                    }
                    super::goto::Loading::Settled => {}
                    super::goto::Loading::TimedOut => {
                        return Err(CompletionError::Loading {
                            server: spec.id,
                            secs: request.timeout.as_secs(),
                        })
                    }
                    super::goto::Loading::Abandoned if superseded() => {
                        return Err(CompletionError::Superseded)
                    }
                    super::goto::Loading::Abandoned => return Err(GotoError::Closed.into()),
                }
            }
            // 写しはロックの中で写し取り、座標の変換（行頭の索引 = 本文の長さに比例）は外で行う
            // （打鍵の同期 `sync` を待たせない）
            let text = {
                let inner = self.lock();
                let Some(doc) = inner.docs.get(&uri) else {
                    return Err(GotoError::Closed.into());
                };
                if doc.version != sent_version {
                    return Err(CompletionError::Edited);
                }
                doc.text.clone()
            };
            let is_incomplete = parsed.is_incomplete;
            let dropped = parsed.dropped;
            let mut items = comp::locate(parsed, &text, cursor);
            let line_text = comp::tako_line(&text, request.line).to_string();
            let resolvable = comp::resolve_supported(&capabilities);
            if request.resolve_top > 0 && resolvable {
                let order = comp::rank(&items, &line_text, cursor);
                let top: Vec<usize> = order.into_iter().take(request.resolve_top).collect();
                self.resolve_items(&process, &mut items, &top, deadline);
            }
            return Ok(CompletionAnswer {
                server: spec.id,
                items,
                is_incomplete,
                dropped,
                cursor,
                line_text,
                resolvable,
                waited_for_loading: waited.then(|| started.elapsed()),
            });
        }
    }

    /// 候補の説明を**まとめて**補う（CLI / MCP の `resolve`）。要求を先に全部送ってから順に待つ
    /// （1 つずつ往復を待たない）。届かなかった候補は説明なしのまま
    fn resolve_items(
        &self,
        process: &ServerProcess,
        items: &mut [comp::CompletionItem],
        indices: &[usize],
        deadline: Instant,
    ) {
        let remaining = || {
            deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1))
                .min(super::completion::RESOLVE_TIMEOUT)
        };
        let calls: Vec<(usize, super::server::PendingCall)> = indices
            .iter()
            .filter_map(|&i| {
                let raw = items.get(i)?.raw.clone();
                process
                    .send_request("completionItem/resolve", raw, remaining())
                    .ok()
                    .map(|call| (i, call))
            })
            .collect();
        for (i, call) in calls {
            if let Ok(resolved) = process.wait(call, remaining()) {
                comp::apply_resolved(&mut items[i], &resolved);
            }
        }
    }

    fn resolve_completion(
        &self,
        path: &Path,
        item: &Value,
        ticket: Option<u64>,
    ) -> Result<Value, CompletionError> {
        let timeout = super::completion::RESOLVE_TIMEOUT;
        let deadline = Instant::now() + timeout;
        // 番号は UI が先に取ったもの（#1909。打鍵の補完と同じ口）
        let entered = self.enter_lane(Lane::Resolve, ticket);
        let lane = Some(entered.key());
        let Some(resolved) = self.resolve_document(path) else {
            return Err(GotoError::NoServer.into());
        };
        let spec = resolved.spec;
        let uri = tako_core::file_uri::from_path(path);
        let current = || self.is_current(Lane::Resolve, entered.ticket);
        let ready = self.wait_ready(&uri, spec, timeout, deadline, &|| !current());
        if !current() {
            return Err(CompletionError::Superseded);
        }
        let (process, capabilities, _) = ready?;
        if !comp::resolve_supported(&capabilities) {
            return Err(GotoError::Unsupported { server: spec.id }.into());
        }
        match self.request_in_lane(
            lane,
            &process,
            "completionItem/resolve",
            item.clone(),
            timeout,
        ) {
            Ok(value) => Ok(value),
            Err(RpcError::Cancelled) => Err(CompletionError::Superseded),
            Err(e) => Err(rpc_failure(spec, timeout, e).into()),
        }
    }
}

// --- ホバー（#1681）-------------------------------------------------------------

impl Shared {
    fn hover(&self, request: &HoverRequest) -> Result<HoverAnswer, HoverError> {
        use tako_core::lsp::hover as hv;
        let deadline = Instant::now() + request.timeout;
        // マウスの要求は列へ入る（最新の 1 つだけを生かす。補完と同じ口）。UI が先に取った番号が
        // あればそれを使う（取り直すと UI の取り消しを追い越す。#1893）
        let entered = request
            .superseding
            .then(|| self.enter_lane(Lane::Hover, request.ticket));
        let lane = entered.as_ref().map(LaneCall::key);
        let superseded = || lane.is_some_and(|(lane, ticket)| !self.is_current(lane, ticket));
        let Some(resolved) = self.resolve_document(&request.path) else {
            return Err(GotoError::NoServer.into());
        };
        let spec = resolved.spec;
        let uri = tako_core::file_uri::from_path(&request.path);
        // マウスは開いている文書に持ち手として加わるだけ（乗せただけでサーバを起こさない =
        // 設計書 §16-2）。明示の問い合わせは定義ジャンプ・整形・補完と同じ 1 本で開く
        let held = if request.open {
            self.open_for_request(&request.path, &uri, spec, request.document.as_deref())?
        } else {
            Some(self.join(&uri).ok_or(HoverError::NotOpen)?)
        };
        let ready = self.wait_ready(&uri, spec, request.timeout, deadline, &superseded);
        if superseded() {
            return Err(HoverError::Superseded);
        }
        let (process, capabilities, key) = ready?;
        if !hv::server_supports(&capabilities) {
            return Err(GotoError::Unsupported { server: spec.id }.into());
        }
        let started = Instant::now();
        // サーバの読み込みを待ったか（#1893。補完の #1869 と同じ = 答えの `waited_for_loading`）
        let mut waited = false;
        // 読み込みを待つあいだに要らなくなったか（次のマウスの要求・カードを閉じた・文書を閉じた）。
        // この問い合わせ自身も持ち手として加わっているので、「文書を閉じた」= 始めに居た**ほかの**
        // 持ち手（編集セッション）が全員抜けた（補完の `completion` と同じ組み立て）
        let own = held.as_ref().map(|lease| lease.holder);
        let others_hold = || {
            self.lock()
                .docs
                .get(&uri)
                .is_some_and(|doc| doc.holders.keys().any(|holder| Some(*holder) != own))
        };
        let shared_at_start = others_hold();
        let abandoned = || superseded() || (shared_at_start && !others_hold());
        let mut empty = super::goto::EmptyAnswer::default();
        let mut modified = super::goto::ContentModified::default();
        loop {
            // 問い合わせる位置は**サーバが見ている本文**（送った写し）で LSP の座標へ直す（#1769）
            let at = {
                let inner = self.lock();
                let Some(doc) = inner.docs.get(&uri) else {
                    return Err(GotoError::Closed.into());
                };
                let slot = inner.servers.get(&key);
                let reported = slot.is_some_and(slot_reported_loading);
                empty.sent(slot.is_some_and(slot_sent_while_loading));
                waited |= reported;
                position::lsp_position_of_line_col(&doc.text, request.line, request.column)
            };
            let params = json!({
                "textDocument": { "uri": uri },
                "position": { "line": at.0, "character": at.1 },
            });
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            let answer =
                match self.request_in_lane(lane, &process, "textDocument/hover", params, remaining)
                {
                    Ok(answer) => answer,
                    Err(RpcError::Cancelled) => return Err(HoverError::Superseded),
                    // 答えずに待たせたまま上限（rust-analyzer の読み込みの後半）: 読み込み中と分かる答えに
                    Err(RpcError::Timeout(_)) if self.loading_now(&key) => {
                        return Err(HoverError::Loading {
                            server: spec.id,
                            secs: request.timeout.as_secs(),
                        })
                    }
                    Err(e) => {
                        let error = rpc_failure(spec, request.timeout, e);
                        // #2673: 変更で古くなった答えは済むのを待って問い直す（待つあいだに次のマウスの
                        // 要求・カードを閉じる・文書を閉じるで抜ける = 空の答えの待ちと同じ）
                        if error.is_content_modified() {
                            match self.after_content_modified(
                                &key,
                                "textDocument/hover",
                                deadline,
                                &abandoned,
                                &mut modified,
                            ) {
                                super::goto::Loading::Retry => continue,
                                super::goto::Loading::Settled => {}
                                super::goto::Loading::TimedOut => {
                                    return Err(HoverError::Loading {
                                        server: spec.id,
                                        secs: request.timeout.as_secs(),
                                    })
                                }
                                super::goto::Loading::Abandoned if superseded() => {
                                    return Err(HoverError::Superseded)
                                }
                                super::goto::Loading::Abandoned => {
                                    return Err(GotoError::Closed.into())
                                }
                            }
                        }
                        return Err(error.into());
                    }
                };
            let content = hv::parse_response(&answer);
            // 空の答え: 読み込み中のサーバ（rust-analyzer は読み込みの前半に即座に null で答える）なら、
            // 済むのを待って問い直す（#1680 と同じ）。**マウスの要求も待つ**（#1893。補完の打鍵の
            // 要求 = #1869 と同じ manager の待ち）。待つあいだに次のマウスの要求・カードを閉じる・
            // 文書を閉じるで抜ける。A/B（`TAKO_1893_LEGACY=1`）は #1893 前 = マウスの要求は待たない
            let wait = !request.superseding || !super::hover::legacy_1893();
            if content.is_none() && wait {
                match self.wait_after_empty(&key, deadline, &abandoned, &mut empty) {
                    super::goto::Loading::Retry => {
                        waited = true;
                        continue;
                    }
                    super::goto::Loading::Settled => {}
                    super::goto::Loading::TimedOut => {
                        return Err(HoverError::Loading {
                            server: spec.id,
                            secs: request.timeout.as_secs(),
                        })
                    }
                    super::goto::Loading::Abandoned if superseded() => {
                        return Err(HoverError::Superseded)
                    }
                    super::goto::Loading::Abandoned => return Err(GotoError::Closed.into()),
                }
            }
            // 範囲の写しは写しの全文が要る（ロックの中で写し取り、変換は外で = 打鍵の同期を待たせない）
            let range = match content.as_ref().and_then(|c| c.range) {
                Some(range) => {
                    let text = self.lock().docs.get(&uri).map(|d| d.text.clone());
                    text.map(|text| hv::locate_range(range, &text))
                }
                None => None,
            };
            return Ok(HoverAnswer {
                server: spec.id,
                content,
                range,
                waited_for_loading: waited.then(|| started.elapsed()),
            });
        }
    }
}

/// 要求の失敗を言語サーバの状態の失敗へ（定義ジャンプと補完が共有する）
fn rpc_failure(spec: &'static ServerSpec, timeout: Duration, error: RpcError) -> GotoError {
    match error {
        RpcError::Timeout(_) => GotoError::Timeout {
            server: spec.id,
            secs: timeout.as_secs(),
            starting: false,
        },
        RpcError::Server(e) => GotoError::ServerError {
            server: spec.id,
            code: e.code,
            detail: e.message,
        },
        _ => GotoError::Crashed { server: spec.id },
    }
}

impl Slot {
    fn new(spec: &'static ServerSpec, root: &Path) -> Self {
        Self {
            spec,
            lifecycle: Lifecycle::default(),
            generation: 0,
            process: None,
            capabilities: None,
            server_info: None,
            sync_kind: SyncKind::None,
            position_encoding: None,
            spawn_count: 0,
            last_exit: None,
            idle_token: 0,
            root_uri: tako_core::file_uri::from_path(root),
            last_stderr: Vec::new(),
            quiescent: None,
            running_since: None,
            diagnosed: false,
            source: None,
            program_path: None,
            runtime: None,
            unmet: None,
            watch: Registrations::default(),
            watch_sent: (0, 0, 0),
            autostart_held: false,
            init_options: None,
        }
    }
}

/// サーバ自身が読み込み中と知らせているか（[`Shared::reported_loading`] と、補完・ホバーが
/// 送る直前にロックの中で引く判定の 1 実装。#1930）
fn slot_reported_loading(slot: &Slot) -> bool {
    slot.quiescent == Some(false)
}

/// 要求を送るときに読み込み中だったか（[`super::goto::EmptyAnswer::sent`] へ渡す。#1930 / #1977）:
/// サーバ自身が読み込み中と知らせている、または状態を送らないサーバがまだ読み込み中
/// （最初の診断の前）。その空は、manager が状態を見る前に読み込みが済んで
/// いても（最初の診断が同じ流れで直後に届く = pyright）1 回だけ問い直す。
/// `TAKO_1977_LEGACY=1` は #1930 の判定（知らせだけ）
fn slot_sent_while_loading(slot: &Slot) -> bool {
    slot_reported_loading(slot)
        || (slot.quiescent.is_none() && !super::goto::legacy_1977() && slot_loading(slot))
}

/// サーバがいま読み込み中か（#1680 / #1869 / #1977）。`quiescent: false` を知らせている、または状態を
/// まだ 1 度も知らせておらず最初の診断も届いていない（[`super::goto::WARMUP_LIMIT`] まで）。
/// 判定は [`super::goto::loading_of`] の 1 実装
fn slot_loading(slot: &Slot) -> bool {
    super::goto::loading_of(
        slot.quiescent,
        slot.running_since.map(|t| t.elapsed()),
        slot.diagnosed,
    )
}

fn slot_status(
    inner: &Inner,
    fetch_config: Option<&FetchConfig>,
    key: &ServerKey,
    slot: &Slot,
) -> Value {
    // #2113: tako だけが持っている本体は利用者の文書に数えない（診断も画面に出ない）
    let docs: Vec<&String> = inner
        .docs
        .iter()
        .filter(|(_, d)| d.key == *key && !d.hidden_only())
        .map(|(uri, _)| uri)
        .collect();
    let hidden = inner
        .docs
        .values()
        .filter(|d| d.key == *key && d.hidden_only())
        .count();
    let diagnostics: usize = docs.iter().map(|uri| inner.diagnostics.count(uri)).sum();
    // 文書を開いている持ち手（編集セッション + 問い合わせ中の一時的な持ち手）の数（#1769）
    let views: usize = inner
        .docs
        .values()
        .filter(|d| d.key == *key)
        .map(|d| d.holders.len())
        .sum();
    let mut value = json!({
        "id": key.id,
        "root": key.root.display().to_string(),
        "root_uri": slot.root_uri,
        "state": slot.lifecycle.state.slug(),
        "pid": slot.process.as_ref().map(|p| p.pid()),
        "generation": slot.generation,
        "spawn_count": slot.spawn_count,
        "crashes": slot.lifecycle.crashes,
        "documents": docs.len(),
        // #2113: 仲間（スケッチの `.h` / `.cpp`）のために tako が隠れて開いている本体の数
        "hidden_documents": hidden,
        "views": views,
        "diagnostics": diagnostics,
        "text_document_sync": slot.sync_kind.slug(),
        "position_encoding": slot.position_encoding.as_deref().unwrap_or("utf-16"),
        "server_info": slot.server_info,
        "capabilities": slot.capabilities,
        "last_exit": slot.last_exit,
        // 受け取ったメッセージの数と、本文が JSON でなかった数（本文そのものは出さない）
        "received_messages": slot.process.as_ref().map(|p| p.received_count()),
        "garbage_messages": slot.process.as_ref().map(|p| p.garbage_count()),
        "pending_requests": slot.process.as_ref().map(|p| p.pending_count()),
        // サーバがプロジェクトを読み込み中か（#1869。補完の「読み込み中」と同じ判定）
        "loading": slot_loading(slot),
        // #2035: 直近の initialize で送った初期化オプション（送らなければ null。変えた値は
        // 次に起こしたときから = `tako lsp options` の `running[].current`）
        "init_options": slot.init_options,
        // #1944: 起こした実行ファイルの出どころ（path / override / managed）とパス
        "source": slot.source,
        "program_path": slot.program_path,
        "runtime": slot.runtime,
        // #1944: 取っている最中の様子（取っていなければ null）
        "fetch": fetch_config
            .and_then(|config| fetch::progress_of(config, slot.spec))
            .map(|p| p.to_json()),
        // #2034: サーバが登録したファイル監視と、送った知らせの数
        "watched_files": {
            "registrations": slot.watch.len(),
            "watchers": slot.watch.watcher_count(),
            "rejected": slot.watch.rejected(),
            "patterns": slot.watch.patterns(),
            "notifications": slot.watch_sent.0,
            "changes": slot.watch_sent.1,
            "dropped": slot.watch_sent.2,
        },
    });
    match slot.lifecycle.state {
        ServerState::NotInstalled => {
            let fallback = NotInstalled::from_launch(
                slot.spec,
                Launch::NotFound {
                    program: slot.spec.program.to_string(),
                    override_env: None,
                },
            );
            let record = inner.not_installed.get(key.id).unwrap_or(&fallback);
            let can_fetch = fetch_config.is_some_and(|c| c.can_fetch(slot.spec));
            merge(
                &mut value,
                not_installed_guidance(slot.spec, record, can_fetch),
            );
        }
        ServerState::GaveUp | ServerState::Stopped => {
            let (reason, next_step) = stopped_guidance(slot);
            value["reason"] = json!(reason);
            value["next_step"] = json!(next_step);
        }
        ServerState::Unconfigured => {
            if let Some((reason, next_step, command)) = unconfigured_guidance(slot) {
                value["reason"] = json!(reason);
                value["next_step"] = json!(next_step);
                value["setup_command"] = json!(command);
            }
        }
        _ => {}
    }
    value
}

/// 起こす前提を満たしていなければ、前提の側の理由と満たすコマンド（#1951）。ファイルを 1 つ読み、
/// 案内のコマンドの先頭（伴走）はサーバと同じ場所か同梱にあればフルパス・無ければ名前（ログインシェルは
/// 起こさない = 起動の流れの中でも、シェル統合の合図の確かめ直しでも安い）
fn requirement_unmet(
    spec: &ServerSpec,
    root: &Path,
    program_path: &str,
) -> Option<(String, String)> {
    let requirement = spec.requires?;
    let platform = tako_core::platform::support::Platform::current();
    let name = requirement.companion();
    let no_path = |_: &str| None;
    let env = launch::process_env(spec);
    let loc = launch::Locator {
        platform,
        on_path: &no_path,
        env: &env,
        fs: &tako_core::runtime_env::RealFs,
    };
    let cli = launch::find_companion(spec, name, Path::new(program_path), &loc)
        .map(|c| c.command_name())
        .unwrap_or_else(|| name.to_string());
    requirement.unmet(root, &cli, platform)
}

/// 前提が未設定の理由・次の一手・満たすコマンド（`tako lsp status` と画面の帯と問い合わせの失敗が
/// 同じ文を出す。#1951）
fn unconfigured_guidance(slot: &Slot) -> Option<(String, String, String)> {
    let (detail, command) = slot.unmet.as_ref()?;
    Some((
        text::fill(text::UNCONFIGURED_REASON, &[("detail", detail)]),
        text::fill(text::UNCONFIGURED_NEXT_STEP, &[("command", command)]),
        command.clone(),
    ))
}

/// 前提が未設定の器への問い合わせの失敗（#1951。待たずに理由と満たすコマンドを返す）
fn unconfigured_error(spec: &'static ServerSpec, slot: &Slot) -> Option<GotoError> {
    let (reason, next_step, _) = unconfigured_guidance(slot)?;
    Some(GotoError::Unconfigured {
        server: spec.id,
        reason,
        next_step,
    })
}

/// 諦めた・止めたの理由と次の一手（`tako lsp status` と画面の 1 行が同じ文を出す）
fn stopped_guidance(slot: &Slot) -> (String, String) {
    if slot.lifecycle.state == ServerState::GaveUp {
        (
            text::fill(
                text::GAVE_UP_REASON,
                &[("count", &slot.lifecycle.crashes.to_string())],
            ),
            text::GAVE_UP_NEXT_STEP.text().to_string(),
        )
    } else if slot.autostart_held {
        // #2048: 隔離起動なので自動では起こさなかった
        (
            text::HELD_REASON.text().to_string(),
            text::HELD_NEXT_STEP.text().to_string(),
        )
    } else {
        (
            text::STOPPED_REASON.text().to_string(),
            text::STOPPED_NEXT_STEP.text().to_string(),
        )
    }
}

/// `tako lsp status` の `fetch`（#1944）。`cleanup` は直前の古い版の片付け（#1977。まだなら null）
fn fetch_summary(config: Option<&FetchConfig>, sweep: Option<&(Instant, fetch::Sweep)>) -> Value {
    match config {
        Some(config) => json!({
            "enabled": true,
            "auto": config.auto,
            "root": config.root.display().to_string(),
            "base": config.base,
            "cleanup": sweep.map(|(at, sweep)| {
                let mut value = sweep.to_json();
                value["secs_ago"] = json!(at.elapsed().as_secs());
                value
            }),
        }),
        None => json!({
            "enabled": false,
            "reason": text::FETCH_DISABLED_REASON.text(),
        }),
    }
}

/// 未導入の「理由 + 次の一手（導入コマンド）」（#983 の作法）。`timed_out` は解決の
/// ログインシェルを打ち切った秒数（#1769。見つからないのではなく、確かめられなかった）。
/// #1944: 取りに行って失敗していればその理由（+ 取り直し方）、取れるサーバなら `tako lsp install` を
/// 先に案内する。どちらも導入コマンド（今の案内）は残す
fn not_installed_guidance(spec: &ServerSpec, record: &NotInstalled, can_fetch: bool) -> Value {
    let command = spec.install.command();
    let program = record.program.as_str();
    if let Some(error) = &record.fetch_error {
        return json!({
            "reason": text::fill(text::FETCH_FAILED_REASON, &[("reason", &error.reason())]),
            "next_step": text::fill(
                text::FETCH_FAILED_NEXT_STEP,
                &[("name", spec.id), ("command", command)]
            ),
            "install_command": command,
            "fetch_error": error.slug(),
        });
    }
    let next_step = if can_fetch {
        text::fill(
            text::FETCHABLE_NEXT_STEP,
            &[("name", spec.id), ("command", command)],
        )
    } else {
        text::fill(text::NOT_INSTALLED_NEXT_STEP, &[("command", command)])
    };
    if let Some((path, detail)) = &record.broken {
        return json!({
            "reason": text::fill(text::BROKEN_GLOBAL_NOTE, &[("path", path), ("detail", detail)]),
            "next_step": next_step,
            "install_command": command,
        });
    }
    if let Some((path, companion)) = &record.companion {
        return json!({
            "reason": text::fill(
                text::COMPANION_NOT_FOUND_REASON,
                &[("path", path), ("program", companion)]
            ),
            "next_step": next_step,
            "install_command": command,
            "missing_companion": companion,
        });
    }
    if let Some(secs) = record.timed_out {
        return json!({
            "reason": text::fill(
                text::RESOLVE_TIMEOUT_REASON,
                &[("program", program), ("secs", &secs.to_string())]
            ),
            "next_step": text::RESOLVE_TIMEOUT_NEXT_STEP.text(),
            "install_command": command,
        });
    }
    let reason = match (&record.override_env, spec.bundled) {
        (Some(env), _) => text::fill(
            text::OVERRIDE_INVALID_REASON,
            &[("env", env), ("path", program)],
        ),
        // #1951: アプリの同梱も探した行は、どこを探したかを名指す
        (None, Some(bundle)) => text::fill(
            text::BUNDLED_NOT_INSTALLED_REASON,
            &[("program", program), ("bundle", bundle.label)],
        ),
        (None, None) => text::fill(text::NOT_INSTALLED_REASON, &[("program", program)]),
    };
    json!({
        "reason": reason,
        "next_step": next_step,
        "install_command": command,
    })
}

fn merge(target: &mut Value, extra: Value) {
    if let (Some(target), Value::Object(extra)) = (target.as_object_mut(), extra) {
        target.extend(extra);
    }
}

/// 写しを `text` へ進め、サーバが開いていれば差分を `didChange` で送る（版は `wanted` と「写しの版 + 1」の
/// 大きい方 = 文書ごとに単調。#1769）。送れなかったら写しを進めず偽（次の変更と一緒に差分で送り直す）
fn push_text(inner: &mut Inner, uri: &str, text: &str, wanted: i32) -> bool {
    let Some(doc) = inner.docs.get_mut(uri) else {
        return false;
    };
    if doc.text == text {
        return true;
    }
    // 版は文書ごとに単調に進める（ペインが 1 つならバッファの版そのもの。2 つ目のペインの
    // バッファの版は若いことがあるので、下回るときは 1 つ進める）
    let version = wanted.max(doc.version.saturating_add(1));
    let slot = inner.servers.get(&doc.key);
    let live = slot.and_then(|slot| {
        (slot.lifecycle.state == ServerState::Running && doc.opened == Some(slot.generation))
            .then(|| slot.process.clone().map(|p| (p, slot.sync_kind)))
            .flatten()
    });
    let Some((process, kind)) = live else {
        // まだ開いていない（起動中・未導入）: 写しだけ進める。開いたときに全文で送る
        replace_text(&mut doc.text, text);
        doc.version = version;
        return true;
    };
    if let Some(changes) = content_changes(kind, &doc.text, text) {
        let params = json!({
            "textDocument": { "uri": uri, "version": version },
            "contentChanges": changes,
        });
        if process.notify("textDocument/didChange", params).is_err() {
            return false;
        }
    }
    replace_text(&mut doc.text, text);
    doc.version = version;
    true
}

/// 外した文書の後始末: 診断を捨て、サーバが開いていれば `didClose` を送る
fn send_did_close(inner: &mut Inner, uri: &str, doc: &Doc) {
    if inner.diagnostics.forget(uri) {
        notify_diagnostics(inner, uri);
    }
    let Some(slot) = inner.servers.get(&doc.key) else {
        return;
    };
    if let Some(process) = &slot.process {
        if slot.lifecycle.state == ServerState::Running && doc.opened == Some(slot.generation) {
            let _ = process.notify(
                "textDocument/didClose",
                json!({ "textDocument": { "uri": uri } }),
            );
        }
    }
}

/// `didChange` の `contentChanges`（写し `old` → 今の本文 `new`）。同期しないサーバは `None`
fn content_changes(kind: SyncKind, old: &str, new: &str) -> Option<Vec<Value>> {
    match kind {
        SyncKind::None => None,
        SyncKind::Full => Some(vec![json!({ "text": position::wire_text(new) })]),
        SyncKind::Incremental => sync::diff_change(old, new).map(|change| {
            vec![match change.range {
                Some(((sl, sc), (el, ec))) => json!({
                    "range": {
                        "start": { "line": sl, "character": sc },
                        "end": { "line": el, "character": ec },
                    },
                    "text": change.text,
                }),
                None => json!({ "text": change.text }),
            }]
        }),
    }
}

fn replace_text(shadow: &mut String, text: &str) {
    shadow.clear();
    shadow.push_str(text);
}

fn send_did_open(process: &ServerProcess, uri: &str, doc: &mut Doc, generation: u64) {
    let params = json!({
        "textDocument": {
            "uri": uri,
            "languageId": doc.language_id,
            "version": doc.version,
            // 単独の `\r` は `\n` に替えて送る（写しは替えない。#1769 = `position` の冒頭）
            "text": position::wire_text(&doc.text),
        }
    });
    if process.notify("textDocument/didOpen", params).is_ok() {
        doc.opened = Some(generation);
    }
}

/// shutdown → exit → 待って終わらなければ kill
fn stop_process(process: &ServerProcess, timeout: Duration) {
    if !process.has_exited() {
        let _ = process.request("shutdown", Value::Null, timeout);
        let _ = process.notify("exit", Value::Null);
    }
    if !process.wait_exit(EXIT_WAIT) {
        process.kill();
    }
    process.kill();
}

/// クライアントの能力。**実際に使うものだけ**を申告する（使わない能力を申告すると
/// サーバが無駄な仕事をする）。S1 は文書同期と診断の受信、#1680 が定義ジャンプの 4 種、
/// #1683 が整形、#1682 が補完、#1681 がホバー、#2034 がファイル監視の動的登録、#1686 が名前の変更を足した
///
/// `init_options` は `initializationOptions`（#2035。表の既定 + 利用者の上書き。`None` は送らない）
fn initialize_params(root_uri: &str, root_name: &str, init_options: Option<Value>) -> Value {
    use lsp_types::{
        ClientCapabilities, ClientInfo, CompletionClientCapabilities, CompletionItemCapability,
        CompletionItemCapabilityResolveSupport, CompletionItemTag, CompletionListCapability,
        DidChangeWatchedFilesClientCapabilities, DocumentFormattingClientCapabilities,
        DocumentRangeFormattingClientCapabilities, GeneralClientCapabilities, GotoCapability,
        HoverClientCapabilities, InitializeParams, MarkupKind, PositionEncodingKind,
        PrepareSupportDefaultBehavior, PublishDiagnosticsClientCapabilities,
        RenameClientCapabilities, TagSupport, TextDocumentClientCapabilities,
        TextDocumentSyncClientCapabilities, Uri, WorkspaceClientCapabilities,
        WorkspaceEditClientCapabilities, WorkspaceFolder,
    };
    // #1680: 定義ジャンプの 4 種。`LocationLink` を受けられる（識別子の範囲へ正確に着地する）
    let goto = || {
        Some(GotoCapability {
            dynamic_registration: Some(false),
            link_support: Some(true),
        })
    };
    let uri: Option<Uri> = root_uri.parse().ok();
    // #2034: tako の外で変わったファイルを知らせる（サーバがグロブを登録してくる）。申告しないと
    // サーバ自前の監視次第になる（rust-analyzer 1.95 は根がシンボリックリンクを通ると拾わない = 実測）
    // #1686: 名前の変更の答え（`WorkspaceEdit`）は版つきの `documentChanges` で受ける。ファイルの作成 /
    // 名前の変更 / 削除は申告しない（段階 1 は本文の書き換えだけ。来たら当てずに件数を返す）
    let workspace = WorkspaceClientCapabilities {
        did_change_watched_files: (!super::watch::legacy()).then_some(
            DidChangeWatchedFilesClientCapabilities {
                dynamic_registration: Some(true),
                relative_pattern_support: Some(true),
            },
        ),
        workspace_edit: Some(WorkspaceEditClientCapabilities {
            document_changes: Some(true),
            resource_operations: Some(Vec::new()),
            ..Default::default()
        }),
        ..Default::default()
    };
    #[allow(deprecated)]
    let params = InitializeParams {
        process_id: Some(std::process::id()),
        root_uri: uri.clone(),
        workspace_folders: uri.map(|uri| {
            vec![WorkspaceFolder {
                uri,
                name: root_name.to_string(),
            }]
        }),
        capabilities: ClientCapabilities {
            // #1680: 読み込みが済んだかを知らせてもらう（`experimental/serverStatus`。
            // 送るサーバだけが送り、知らないサーバは無視する）
            experimental: Some(super::goto::experimental_capabilities()),
            general: Some(GeneralClientCapabilities {
                position_encodings: Some(vec![PositionEncodingKind::UTF16]),
                ..Default::default()
            }),
            workspace: Some(workspace),
            text_document: Some(TextDocumentClientCapabilities {
                synchronization: Some(TextDocumentSyncClientCapabilities {
                    dynamic_registration: Some(false),
                    will_save: Some(false),
                    will_save_wait_until: Some(false),
                    did_save: Some(false),
                }),
                publish_diagnostics: Some(PublishDiagnosticsClientCapabilities {
                    version_support: Some(true),
                    ..Default::default()
                }),
                definition: goto(),
                declaration: goto(),
                type_definition: goto(),
                implementation: goto(),
                // #1683: 整形（文書全体 / 範囲）。複数範囲（`rangesSupport`）は使わない
                formatting: Some(DocumentFormattingClientCapabilities {
                    dynamic_registration: Some(false),
                }),
                range_formatting: Some(DocumentRangeFormattingClientCapabilities {
                    dynamic_registration: Some(false),
                }),
                // #1681: ホバー。Markdown を先に（カードは `render_block` で描く）。平文も受ける
                hover: Some(HoverClientCapabilities {
                    dynamic_registration: Some(false),
                    content_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
                }),
                // #1682: 補完。スニペットは申告しない（跳び先の編集を持たない = 平文で入れる）。
                // 長い説明（documentation）だけを後から resolve で補う。型の要約（detail）と
                // 自動 import（additionalTextEdits）は resolve へ回させない = 一覧の答えに最初から
                // 載る（全行に型を出せる・確定を待たずに 1 回で入れられる。実測: detail を回すと
                // rust-analyzer は選んだ 1 行にしか型を返さなかった）
                completion: Some(CompletionClientCapabilities {
                    dynamic_registration: Some(false),
                    completion_item: Some(CompletionItemCapability {
                        snippet_support: Some(false),
                        commit_characters_support: Some(false),
                        documentation_format: Some(vec![
                            MarkupKind::PlainText,
                            MarkupKind::Markdown,
                        ]),
                        deprecated_support: Some(true),
                        preselect_support: Some(true),
                        tag_support: Some(TagSupport {
                            value_set: vec![CompletionItemTag::DEPRECATED],
                        }),
                        insert_replace_support: Some(true),
                        resolve_support: Some(CompletionItemCapabilityResolveSupport {
                            properties: vec!["documentation".into()],
                        }),
                        ..Default::default()
                    }),
                    context_support: Some(true),
                    completion_list: Some(CompletionListCapability {
                        item_defaults: Some(vec![
                            "editRange".into(),
                            "insertTextFormat".into(),
                            "data".into(),
                        ]),
                    }),
                    ..Default::default()
                }),
                // #1686: 名前の変更。`prepareRename` で始めてよい位置かを先に問う（申告しないと
                // サーバは `prepareProvider` を出さない）。範囲を返さない「既定の振る舞い」の答えも受ける
                rename: Some(RenameClientCapabilities {
                    dynamic_registration: Some(false),
                    prepare_support: Some(true),
                    prepare_support_default_behavior: Some(
                        PrepareSupportDefaultBehavior::IDENTIFIER,
                    ),
                    honors_change_annotations: Some(false),
                }),
                ..Default::default()
            }),
            ..Default::default()
        },
        client_info: Some(ClientInfo {
            name: "tako".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
        }),
        initialization_options: init_options,
        ..Default::default()
    };
    serde_json::to_value(params).unwrap_or(Value::Null)
}

/// initialize の応答から `ServerCapabilities` を取り出す。
/// `lsp-types` で読めれば読み直した形（正規化）、読めなければ生の JSON を持つ。
///
/// 読み直しで**型が知らないキーは落ちる**（`lsp-types` 0.97 は LSP 3.17 の
/// `typeHierarchyProvider` を持たない）ので、型に無いキーは生の値のまま戻す（#1685。
/// 落とすと型階層を申告したサーバを「未対応」と読み違える）
fn parse_capabilities(result: &Value) -> Value {
    let raw = result.get("capabilities").cloned().unwrap_or(Value::Null);
    let Some(mut typed) = serde_json::from_value::<lsp_types::ServerCapabilities>(raw.clone())
        .ok()
        .and_then(|typed| serde_json::to_value(typed).ok())
    else {
        return raw;
    };
    if let (Some(typed), Value::Object(raw)) = (typed.as_object_mut(), &raw) {
        for (key, value) in raw {
            if !typed.contains_key(key) && !super::xref::legacy() {
                typed.insert(key.clone(), value.clone());
            }
        }
    }
    typed
}

/// `textDocumentSync` の種別（数値か `{ change: n }`。無ければ None = 送らない）
fn sync_kind_of(capabilities: &Value) -> SyncKind {
    let kind = match capabilities.get("textDocumentSync") {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::Object(options)) => options.get("change").and_then(Value::as_i64),
        _ => None,
    };
    match kind {
        Some(1) => SyncKind::Full,
        Some(2) => SyncKind::Incremental,
        _ => SyncKind::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1685: 型（lsp-types 0.97）が知らない `typeHierarchyProvider` も握手の能力に残る
    /// （落とすと型階層を申告したサーバを「未対応」と読み違える）。型が知るキーは正規化のまま
    #[test]
    fn 型の知らない能力のキーも残す() {
        let caps = parse_capabilities(&json!({ "capabilities": {
            "referencesProvider": true,
            "callHierarchyProvider": true,
            "typeHierarchyProvider": true,
            "experimentalThing": { "x": 1 },
        }}));
        assert_eq!(caps["typeHierarchyProvider"], json!(true));
        assert_eq!(caps["experimentalThing"], json!({ "x": 1 }));
        assert_eq!(caps["referencesProvider"], json!(true));
        assert_eq!(caps["callHierarchyProvider"], json!(true));
        // 型が読めない形はそのまま
        assert_eq!(
            parse_capabilities(&json!({ "capabilities": { "hoverProvider": "x" } })),
            json!({ "hoverProvider": "x" })
        );
    }

    #[test]
    fn 同期の種別は数値でも_options_でも読める() {
        assert_eq!(
            sync_kind_of(&json!({"textDocumentSync": 2})),
            SyncKind::Incremental
        );
        assert_eq!(
            sync_kind_of(&json!({"textDocumentSync": {"openClose": true, "change": 1}})),
            SyncKind::Full
        );
        assert_eq!(sync_kind_of(&json!({})), SyncKind::None);
    }

    #[test]
    fn uri_の照合は符号化とドライブ文字の違いを吸収する() {
        assert_eq!(
            uri_key("file:///c%3A/w/a%20b.rs"),
            uri_key("file:///C:/w/a b.rs")
        );
        assert_eq!(uri_key("file:///w/%E6%97%A5.rs"), "file:///w/日.rs");
        assert_ne!(uri_key("file:///w/a.rs"), uri_key("file:///w/b.rs"));
        // 壊れた `%` はそのまま
        assert_eq!(uri_key("file:///w/%zz"), "file:///w/%zz");
    }

    #[test]
    fn 初期化の申告は_utf16_と文書同期と診断と定義ジャンプと整形と補完とホバーと名前の変更だけ() {
        let params = initialize_params("file:///w", "w", None);
        // #2035: 初期化オプションは渡したときだけ載る（既定を持たない行は変更前と同じ形）
        assert!(params.get("initializationOptions").is_none());
        assert_eq!(
            initialize_params(
                "file:///w",
                "w",
                Some(json!({"cargo": {"targetDir": true}}))
            )["initializationOptions"],
            json!({"cargo": {"targetDir": true}})
        );
        assert_eq!(
            params["capabilities"]["general"]["positionEncodings"],
            json!(["utf-16"])
        );
        let text_document = params["capabilities"]["textDocument"].as_object().unwrap();
        let mut keys: Vec<&String> = text_document.keys().collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "completion",
                "declaration",
                "definition",
                "formatting",
                "hover",
                "implementation",
                "publishDiagnostics",
                "rangeFormatting",
                "rename",
                "synchronization",
                "typeDefinition"
            ]
        );
        // #1686: `prepareRename` を使う（申告しないとサーバは `prepareProvider` を出さない）
        assert_eq!(
            params["capabilities"]["textDocument"]["rename"]["prepareSupport"],
            json!(true)
        );
        // #1682: スニペットは申告せず、resolve へ回すのは長い説明だけ（型の要約と自動 import は
        // 一覧に載せる）
        let item = &params["capabilities"]["textDocument"]["completion"]["completionItem"];
        assert_eq!(item["snippetSupport"], json!(false));
        assert_eq!(
            item["resolveSupport"]["properties"],
            json!(["documentation"])
        );
        assert_eq!(
            params["capabilities"]["textDocument"]["completion"]["contextSupport"],
            json!(true)
        );
        assert_eq!(
            params["capabilities"]["textDocument"]["definition"]["linkSupport"],
            json!(true)
        );
        // #1681: ホバーは Markdown を先に申告する（平文より Markdown を返させる）
        assert_eq!(
            params["capabilities"]["textDocument"]["hover"]["contentFormat"],
            json!(["markdown", "plaintext"])
        );
        assert_eq!(params["rootUri"], json!("file:///w"));
        assert_eq!(params["workspaceFolders"][0]["name"], json!("w"));
        assert_eq!(params["clientInfo"]["name"], json!("tako"));
        // #2034: workspace はファイル監視の動的登録（相対パターンつき）と、#1686 の名前の変更の答えの
        // 受け方（版つきの documentChanges・ファイルの操作は受けない）だけ
        assert_eq!(
            params["capabilities"]["workspace"],
            json!({
                "didChangeWatchedFiles": {
                    "dynamicRegistration": true,
                    "relativePatternSupport": true,
                },
                "workspaceEdit": {
                    "documentChanges": true,
                    "resourceOperations": [],
                },
            })
        );
    }

    #[test]
    fn 版は_i32_に収める() {
        assert_eq!(to_lsp_version(7), 7);
        assert_eq!(to_lsp_version(u64::MAX), i32::MAX);
    }

    /// #1944: PATH で見つかった物を表の `probe_args` で確かめ、落ちたら理由（stderr の 1 行目）を返す。
    /// rustup の代理は component が無くても PATH に居て、起こすと即座に落ちる（諦めた まで 3 回）。
    /// 偽物は作った時点で空打ちし、初回 exec の検査を確かめの上限（15 秒）の外で済ませる（#2222）
    #[cfg(unix)]
    #[test]
    fn path_の物が動かなければ理由を返す() {
        use tako_core::lsp::fetch::{Archive, Asset, Digest, Fetch, PlatformAsset};
        let dir = std::env::temp_dir().join(format!(
            "tako-1944-probe-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.join(name);
            tako_core::fake_exec::write_script(&path, &format!("#!/bin/sh\n{body}\n"));
            path.display().to_string()
        };
        let broken = script(
            "broken",
            "echo \"error: Unknown binary 'x' in official toolchain 'stable'\" >&2; exit 1",
        );
        let fine = script("fine", "echo 'x 1.0.0'");
        const ASSETS: &[PlatformAsset] = &[PlatformAsset {
            os: "macos",
            arch: "aarch64",
            asset: Asset {
                url: "https://example.test/x.gz",
                digest: Digest::Sha256("00"),
                archive: Archive::Gzip,
                size: 1,
            },
        }];
        let mut spec = servers::SERVERS[0];
        spec.fetch = Some(Fetch::Binary {
            version: "t",
            assets: ASSETS,
            probe_args: &["--version"],
        });
        let detail = probe_failure(&spec, &broken).expect("落ちる物は理由を返す");
        assert!(detail.contains("Unknown binary"), "{detail}");
        assert_eq!(probe_failure(&spec, &fine), None, "動く物は信じる");
        // 確かめ方を持たない行は起こさずに信じる（従来どおり）
        spec.fetch = None;
        assert_eq!(probe_failure(&spec, &broken), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
