//! remote — リモートアクセス HTTP API サーバー（独立デーモン方式）
//!
//! スマホからブラウザ経由でペインを操作するための REST API。
//! tako-app とは独立したバックグラウンドプロセスとして動作し、
//! tmux コマンドで直接ペインを操作する（IPC / dispatch に依存しない）。
//!
//! エンドポイント:
//! - `GET  /api/health` — ヘルスチェック
//! - `GET  /api/panes` — ペイン一覧（tmux list-sessions + list-panes）
//! - `GET  /api/panes/:id/screen` — 画面内容（tmux capture-pane。`?ansi=1` で色付き、
//!   `?lines=N` で履歴 N 行込み。cursor / size も返す）
//! - `GET  /api/panes/:id/scrollback` — スクロールバック履歴（プレーンテキスト。
//!   `?lines=N` で履歴 N 行。CLI `tako remote scrollback` / MCP 用）
//! - `POST /api/panes/:id/input` — テキスト送信（dispatch `Send`。`{text, newline}`）か
//!   生のキー送信（`{keys: "Escape"}`・空白区切りで列 `"C-c C-c"`。dispatch `SendKeys` = #2765）
//! - `POST /api/panes/:id/close` — ペインを閉じる（tmux kill-pane）
//! - `POST /api/panes/:id/resize` — 明示リサイズ（`{cols, rows}` で tmux resize-window、
//!   `{reset: true}` で manual 解除。CLI `tako tmux resize` / MCP 用。
//!   PWA のリモート表示はこれを呼ばない — Issue #63「PC 非破壊」）
//! - `GET  /api/v2/panes` — ペイン一覧（IPC 経由のリッチ情報）。ペイン選択画面が
//!   「どれがどれだか分かる」ために、1 ペイン 1 回の画面キャプチャから
//!   `preview`（TUI クロムを落とした中身のスニペット）・`activity`
//!   （permission / busy / error / idle）・`permission_dialog`・`error` を付けて返す
//!   （#621。要約ロジックは `remote_preview`）。最上位の `app_connected` は GUI と繋がって
//!   引いた一覧か（false = GUI 不在で tmux を直に読んだ = ID は tmux のターゲット文字列。
//!   PWA はこの一覧に無いことを「ペインが閉じられた」証拠にしない = #3121）
//! - `GET  /api/agents` — claude agents --json プロキシ + tmux ペイン対応付け
//! - `GET  /api/sessions/:id/messages?tail=N` — Claude Code transcript の正規化読み取り
//! - `GET  /ws?pane=<id>` — WebSocket 画面プッシュ（読み取り専用・ペインサイズ不干渉。
//!   接続時に init（履歴 + 現画面 + カーソル、ANSI 付き）、以後 250ms 差分検知で
//!   update（履歴へ押し出された行 + 現画面）をプッシュ。描画・スクロール・折り返しは
//!   クライアント側の責務（Issue #63）。操作系は REST を使う）
//!
//! 認証（Issue #283: 機器ペアリング二層認証。長寿命 bearer token は全廃）:
//! - 層①: `tailscale serve` が付与する `X-Forwarded-For` を `tailscale whois` で照合し、
//!   tailnet 上の実在ノードのみ通す（ローカル直結・偽装 IP は拒否）
//! - 層②: ノードの恒久 ID をデバイスレジストリと照合し、role（Observe / Interact /
//!   Manage / Admin）で操作を認可する。未登録端末はペアリング要求（`POST /api/pair`）
//!   だけができ、Mac 画面の承認ダイアログで許可されるまで画面データを受け取れない
//! - 管理 API（`/api/admin/*`）: ローカル直結 + `X-Tako-Admin: <管理トークン>` のみ。
//!   ペアリング承認・role 変更は tako-app の GUI ダイアログ専用（`.agent/requirements.md`）
//! - 詳細は `remote_auth` モジュールと計画 `.agent/plans/tako-remote-plan.md` §4
//!
//! PWA は daemon 自身が配信する（同一 origin・バージョン一致。公開 Pages 配信は廃止）。
//!
//! transport（Issue #282 + #287 P1-2 → #1038 で既定をループバック TCP へ）:
//! - daemon の待ち受けは既定が**ループバック TCP**（`127.0.0.1:<エフェメラルポート>`）。
//!   `tailscale serve` が HTTPS:443 → そのローカルエンドポイントのプロキシとして
//!   tailnet 内へ公開する（WireGuard E2E 暗号化・public internet に入口を持たない）。
//!   LAN や外部インタフェースへはバインドしない
//! - Unix domain socket（0600）は `TAKO_REMOTE_ENDPOINT=unix` を明示したときだけの
//!   互換経路。**既定の TCP では「別 OS ユーザーは接続自体が不能」という UDS の保証は
//!   成り立たない**（トレードオフと緩和は `.agent/threat-model-remote.md` / #841）。
//!   実体とプラットフォーム差は `platform::local_endpoint` が持つ
//! - 接続リンクは恒久固定の `https://<ホスト名>.<tailnet>.ts.net`（MagicDNS 名。
//!   serve の off → 再設定でも不変。弾 0 実測 `.agent/investigations/tailscale-serve-poc.md`）
//! - Tailscale 未セットアップ（未導入・デーモン未起動・未ログイン・HTTPS 未有効）での
//!   起動は不足項目を列挙して**拒否**し、`tako remote setup` へ誘導する（黙って失敗させない）
//!
//! デーモン管理:
//! - `tako remote start` → `tako remote serve` をバックグラウンド fork
//! - PID ファイル（`<data_dir>/remote/tako-remote.pid`）で管理
//! - `tako remote stop` → PID ファイルから kill + serve 設定の解除

use std::collections::HashMap;
use std::io;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use rust_embed::Embed;
use serde_json::{json, Value};

use crate::platform::local_endpoint;
use crate::remote_auth::{ChangeRequester, DeviceRegistry, DeviceRole, Identity};
use crate::remote_refusal::ServeRefusal;

const MAX_BODY_BYTES: u64 = 1024 * 1024;
/// interact idle session の定期スイープ間隔
const SESSION_SWEEP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);
/// 起動時の自己疎通チェック（#1038）の HTTP タイムアウト
const SELF_CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);
/// 自己疎通チェックの待ち合わせに足す猶予（HTTP のタイムアウトより必ず後に諦める）
const SELF_CHECK_GRACE: std::time::Duration = std::time::Duration::from_secs(2);
/// #445: TAKO_ISOLATED が有効かどうか。隔離モードでは他インスタンスの
/// state ファイルを cleanup しない二重防御に使う
fn is_isolated() -> bool {
    matches!(
        std::env::var("TAKO_ISOLATED").ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

// --- PID / トークン / ポートファイルのパス ---
// P0-3: 共有 /tmp から <data_dir>/remote/（0700）へ移動。作成時から 0600。

/// state ファイルの置き場所。`TAKO_REMOTE_STATE_DIR` で差し替え可能
/// （検証用デーモンを本番デーモンと衝突させず並走させるため）
pub(crate) fn state_dir() -> std::path::PathBuf {
    if let Ok(dir) = std::env::var("TAKO_REMOTE_STATE_DIR") {
        return std::path::PathBuf::from(dir);
    }
    tako_core::paths::data_dir()
        .map(|d| d.join("remote"))
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp/tako-remote"))
}

/// state_dir を本人だけが入れる形で確保する（unix は 0700・Windows は継承を切った本人 +
/// SYSTEM の DACL を中へ受け継がせる。境界 `platform::private_file`。#1632）
fn ensure_state_dir() -> io::Result<std::path::PathBuf> {
    let dir = state_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| io::Error::other(format!("state ディレクトリの作成に失敗: {e}")))?;
    let _ = tako_core::platform::private_file::restrict_dir(&dir);
    Ok(dir)
}

pub fn pid_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.pid")
}
pub fn token_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.token")
}
/// UDS ソケットのパス。`TAKO_REMOTE_ENDPOINT=unix` を選んだときだけ使う
/// （既定はループバック TCP。#1038）
pub fn socket_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.sock")
}
/// ループバック TCP の待ち受けポートを記録するファイル。
/// デーモンが bind 直後に書き、CLI / status がここから到達先を再構成する
pub fn port_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.port")
}

/// 待ち受けの形を決める環境変数。既定（未指定）は loopback TCP
pub const ENDPOINT_ENV: &str = "TAKO_REMOTE_ENDPOINT";

/// `TAKO_REMOTE_ENDPOINT` の解釈（純関数）。
///
/// 既定をループバック TCP にしているのは、**どの tailscaled 変種でも dial できる
/// 唯一の形**だから（#1038: macOS の GUI 版 Tailscale はサンドボックスなので
/// unix socket を一切 dial できず全リクエストが 502 になる / #971: Windows の
/// tailscale には unix socket の serve target が無い）。
/// `unix` は「standalone tailscaled しか使わない」と分かっている環境向けの
/// 互換 opt-in で、別 OS ユーザーからの到達をカーネルが遮断する強い分離を保つ
pub fn parse_endpoint_spec(
    raw: Option<&str>,
) -> Result<local_endpoint::EndpointSpec, crate::remote_refusal::ServeRefusal> {
    use crate::remote_refusal::ServeRefusal;
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("tcp") | Some("loopback") | Some("loopback-tcp") | Some("auto") => {
            Ok(local_endpoint::EndpointSpec::Loopback)
        }
        Some("unix") | Some("uds") | Some("socket") => {
            if !local_endpoint::unix_supported() {
                return Err(ServeRefusal::EndpointUnixUnsupported);
            }
            Ok(local_endpoint::EndpointSpec::Unix(socket_path()))
        }
        Some(other) => Err(ServeRefusal::EndpointInvalid {
            value: other.to_string(),
        }),
    }
}

/// #1038 前の挙動へ戻す A/B スイッチ（同一バイナリで旧経路を再現する）。
/// 有効にすると待ち受けは UDS 固定になり、起動時の自己疎通チェックも行わない
pub const LEGACY_ENV: &str = "TAKO_1038_LEGACY";
/// 自己疎通チェックの故障注入（検証用）。有効にすると HTTP を打たずに
/// 「backend へ届かない」を返す = 502 検出の経路を決定的に踏める
pub const INJECT_UNREACHABLE_ENV: &str = "TAKO_1038_INJECT_UNREACHABLE";

fn env_on(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1" || v == "true" || v == "on")
}

/// #1038 前の挙動を再現するか
pub fn legacy_mode() -> bool {
    env_on(LEGACY_ENV)
}

/// この環境で使う待ち受けの形
pub fn endpoint_spec() -> Result<local_endpoint::EndpointSpec, crate::remote_refusal::ServeRefusal>
{
    if legacy_mode() {
        // 旧挙動: UDS 固定（#287 P1-2 の形）
        return parse_endpoint_spec(Some("unix"));
    }
    parse_endpoint_spec(std::env::var(ENDPOINT_ENV).ok().as_deref())
}

/// state ファイルから「稼働中デーモンの到達先」を復元する（純関数部は `endpoint_from_state`）。
/// ポートファイルがあればループバック TCP、無ければ UDS（旧形式との互換）
pub fn current_endpoint() -> Option<local_endpoint::Endpoint> {
    let port = std::fs::read_to_string(port_path()).ok();
    let sock = socket_path();
    endpoint_from_state(port.as_deref(), &sock, sock.exists())
}

/// 到達先の復元（テスト可能な純関数）。
/// 旧バージョンの daemon は port ファイルを書かないので、socket ファイルの実在で UDS と判定する
pub fn endpoint_from_state(
    port_file: Option<&str>,
    socket: &std::path::Path,
    socket_exists: bool,
) -> Option<local_endpoint::Endpoint> {
    if let Some(port) = port_file.and_then(|s| s.trim().parse::<u16>().ok()) {
        if port > 0 {
            return Some(local_endpoint::Endpoint::Loopback(port));
        }
    }
    if socket_exists {
        return Some(local_endpoint::Endpoint::Unix(socket.to_path_buf()));
    }
    None
}

/// serve の target 表現から到達先を復元する（純関数。#1049 の生死判定に使う）。
/// `proxy_target_for` の逆写像で、解釈できない形は None（= 生死を問わない）
pub fn endpoint_from_target(target: &str) -> Option<local_endpoint::Endpoint> {
    if let Some(port) = target.strip_prefix("http://127.0.0.1:") {
        return port
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
            .map(local_endpoint::Endpoint::Loopback);
    }
    if let Some(path) = target.strip_prefix("unix:") {
        if path.is_empty() {
            return None;
        }
        return Some(local_endpoint::Endpoint::Unix(path.into()));
    }
    None
}

/// `tailscale serve` のプロキシ先表現（エンドポイントの種別で決まる）
pub fn proxy_target_for(endpoint: &local_endpoint::Endpoint) -> String {
    match endpoint {
        local_endpoint::Endpoint::Loopback(port) => crate::tailscale::proxy_target_for_port(*port),
        local_endpoint::Endpoint::Unix(path) => crate::tailscale::proxy_target_for_socket(path),
    }
}
/// 公開中の固定 ts.net URL を記録するファイル。
/// デーモンが serve 確立時に書き、`daemon_status` が接続リンクの再構成に使う
pub fn url_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.url")
}

/// serve 設定の自己検査結果を残すファイル（#1049）。
/// daemon が書き `daemon_status`（別プロセス）が読む。**pid / port / url と同じ
/// 短命な稼働状態**なので #916 の移行台帳には載せない（次の起動で必ず作り直され、
/// 読めなければ「自己検査の結果が無い」として扱えばよいだけ）
pub fn serve_health_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.serve")
}

/// 自己検査の結果を読む（無い・壊れている = None）
pub fn read_serve_health() -> Option<crate::remote_serve::ServeHealth> {
    let raw = std::fs::read_to_string(serve_health_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

/// 自己検査の結果を書き出す（0600。中身に秘密は無いが state の他ファイルと揃える）
fn write_serve_health(health: &crate::remote_serve::ServeHealth) {
    if let Ok(json) = serde_json::to_string(health) {
        let _ = write_secret_file(&serve_health_path(), &json);
    }
}

/// 接続元検証の状態（#841）。`tako remote status` / MCP `tako_remote_status` が読む。
///
/// **理由コードと件数だけ**を持つ（XFF の IP・ヘッダの中身・トークンは持たない）
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PeerGuardState {
    /// ループバック TCP で検証を効かせているか（UDS / legacy では false）
    pub enforced: bool,
    /// 所有者ゲートの種類（unix = `uid` / Windows = `unavailable`）
    pub owner_check: String,
    /// 起動してから拒否した件数
    pub rejected: u64,
    /// 直近の拒否の理由コード
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_code: Option<String>,
    /// 直近の拒否の時刻（UNIX 秒）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<u64>,
    /// 接続元の実行ファイル名を在籍表から引いて通した最初の時刻（UNIX 秒。#2773）。
    /// Windows の `OpenProcess` で開けない接続元（LocalSystem の tailscaled）が名前ゲートを
    /// 通った印。無い = 名前は全部パスから引けた（または #2773 以前の daemon）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_from_roster_at: Option<u64>,
    /// 接続元の pid をソケット表で引けず、nettop で引いて通した最初の時刻（UNIX 秒。#3010）。
    /// ソケット表が呼び手自身のソケットしか返さない環境（macOS 27）で serve の中継元が検証を通った印。
    /// 無い = pid は全部ソケット表から引けた（または #3010 以前の daemon）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid_from_nettop_at: Option<u64>,
    /// 起動時の自己疎通（#1038）が接続元検証で断られた理由コード（#2786）。serve の中継元（tailscale
    /// デーモン）を信じられていない = スマホからの要求も全部 403 になる。後で serve 経由の接続が検証を
    /// 通ったら下ろす。無い = 断られていない（または #2786 以前の daemon）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_check_rejected: Option<String>,
    /// その時刻（UNIX 秒）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_check_rejected_at: Option<u64>,
}

/// 接続元検証の状態ファイル（#841）
pub fn peer_guard_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.peer")
}

/// 接続元検証の状態を読む（無い = この daemon は #841 以前）
pub fn read_peer_guard() -> Option<PeerGuardState> {
    let raw = std::fs::read_to_string(peer_guard_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

/// 接続元検証の状態を書き出す（0600。他の state ファイルと揃える）
fn write_peer_guard(state: &PeerGuardState) {
    if let Ok(json) = serde_json::to_string(state) {
        let _ = write_secret_file(&peer_guard_path(), &json);
    }
}

// --- 自動復帰（#1485） -------------------------------------------------------
// 「ユーザーが起動していた」という**意図**と、GUI が立て直した**結果**の置き場。
// 判断と形式は `crate::remote_autostart` の 1 実装が持ち、ここは読み書きだけを持つ
// （`serve_health` / `peer_guard` と同じ分け方）

/// 「起動していた」の記録（#1485）。**ファイルが在ること自体が意図**で、
/// `tako remote start` の成功だけが作り `tako remote stop` の成功だけが消す。
///
/// daemon が死んでも消えない（[`cleanup_state_files`] の対象外）のが要点:
/// Mac の再起動で消えるのは daemon であって、ユーザーの意図ではない
pub fn desired_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.desired")
}

/// 自動復帰の直近の結果（#1485）。GUI が書き `tako remote status`（別プロセス）が読む
pub fn autostart_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.autostart")
}

/// 「起動していた」の記録を読む（無い = 意図が無い）。
///
/// **ファイルが在れば内容が壊れていても意図は在ったとみなす**（`since` だけ
/// 分からなくなる）。中身で真偽を二重に持つと「在るのに false」という
/// 読み手ごとに解釈の割れる状態を作ってしまう
pub fn read_desired() -> Option<crate::remote_autostart::DesiredState> {
    let raw = std::fs::read_to_string(desired_path()).ok()?;
    Some(serde_json::from_str(&raw).unwrap_or(crate::remote_autostart::DesiredState { since: 0 }))
}

/// 「起動していた」を残す（#1485。`spawn_daemon` の成功時だけが呼ぶ）。
/// 既に在れば `since` は動かさない（起動し直しても「いつから」が巻き戻らない）
pub fn set_desired() {
    if desired_path().exists() {
        return;
    }
    let state = crate::remote_autostart::DesiredState {
        since: now_epoch_secs(),
    };
    if let Ok(json) = serde_json::to_string(&state) {
        let _ = ensure_state_dir();
        let _ = write_secret_file(&desired_path(), &json);
    }
}

/// 「起動していた」を消す（#1485。`daemon_stop` の成功時だけが呼ぶ）。
/// 直近の結果も一緒に消す（停止済みの環境に古い自動復帰の記録・降りた理由の記録を残さない）。
///
/// **記録（`desired`）を消せたかは返す**（#3112）。消せずに残ると、次の GUI の起動で自動復帰
/// （`remote_autostart::autostart_decision`）が daemon を起こし直す = 利用者が止めたリモートが戻るので、
/// 呼び手（[`forget_if_stopped`]）が stop の応答で断る。もともと無い（`NotFound`）は消えているのと同じで成功。
///
/// 直近の結果（`autostart`）と降りた理由（`exit`）はベストエフォートのまま: どちらも `desired` が無ければ
/// 何も起こさない（起動時の自動復帰も 2 秒の起こし直し `recover_decision` も `desired` を先に見る）ので、
/// 消せずに残っても `tako remote status` に古い記録が見えるだけで、自動復帰しない側に倒れる
pub fn clear_desired() -> io::Result<()> {
    let desired = remove_record(&desired_path());
    let _ = std::fs::remove_file(autostart_path());
    let _ = std::fs::remove_file(exit_path());
    desired
}

/// 記録のファイルを消す。もともと無い（`NotFound`）は消えているのと同じなので成功（#3112）
fn remove_record(path: &std::path::Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// #3112 の A/B の env（`1` = 修正前の形 = 「起動していた」の記録を消せなくても stop の結果をそのまま返す）
pub const ISSUE3112_LEGACY_ENV: &str = "TAKO_3112_LEGACY";

/// #3112 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）。
/// 要求のたびに読む（テストが `run_alone!` の子で切り替えられるよう、値を覚えない）
fn issue3112_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3112_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// daemon が自分で降りた理由の記録（#3060）。daemon が待ち受けを諦めて降りるときに書き、
/// GUI の 2 秒の確認（起こし直すか）と `tako remote status` の `last_exit` が読む。
/// daemon が死んでも消えない（[`cleanup_state_files`] の対象外）。`tako remote stop` が消す（[`clear_desired`]）
pub fn exit_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.exit")
}

/// 降りた理由の記録を読む（無い・読めない = None）
pub fn read_daemon_exit() -> Option<crate::remote_autostart::DaemonExit> {
    let raw = std::fs::read_to_string(exit_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

/// 降りた理由の記録を書く（0600。他の state ファイルと揃える）
fn write_daemon_exit(exit: &crate::remote_autostart::DaemonExit) {
    if let Ok(json) = serde_json::to_string(exit) {
        let _ = ensure_state_dir();
        let _ = write_secret_file(&exit_path(), &json);
    }
}

/// HTTP 受信ループが返った理由を audit.log へ 1 行残し、待ち受けを諦めたときは理由の記録も書く（#3060）。
/// 修正前の形（A/B の旧アーム）は理由を残さなかったので何も書かない
fn record_serve_exit(exit: &ServeExit) {
    match exit {
        ServeExit::Shutdown => audit_serve("daemon_serve_exit", json!({ "reason": "shutdown" })),
        ServeExit::AcceptFailed(gave_up) if gave_up.legacy() => {}
        ServeExit::AcceptFailed(gave_up) => {
            let mut fields = gave_up.fields();
            fields["reason"] = json!(crate::remote_autostart::EXIT_REASON_ACCEPT_FAILED);
            audit_serve("daemon_serve_exit", fields);
            write_daemon_exit(&crate::remote_autostart::DaemonExit::accept_failed(
                std::process::id(),
                gave_up,
            ));
        }
    }
}

/// fd の soft 上限を GUI と同じ規則で引き上げ、結果を audit.log へ 1 行残す（#3060）。
/// 修正前の形（A/B の旧アーム）は引き上げない（受け継いだ値のまま = 修正前と同じ）
fn audit_fd_limit() {
    if crate::remote_accept::issue3060_legacy() {
        return;
    }
    let report = tako_core::platform::fd_limit::raise_at_startup();
    audit_serve(
        "daemon_fd_limit",
        json!({
            "outcome": report.outcome.as_str(),
            "soft_at_launch": report.soft_at_launch,
            "soft": report.soft,
            "target": report.target,
        }),
    );
}

/// 自動復帰の直近の結果を読む（無い・壊れている = 記録なし）
pub fn read_last_autostart() -> Option<crate::remote_autostart::LastAutostart> {
    let raw = std::fs::read_to_string(autostart_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

/// 自動復帰の結果を残す（0600。他の state ファイルと揃える）
pub fn write_last_autostart(last: &crate::remote_autostart::LastAutostart) {
    if let Ok(json) = serde_json::to_string(last) {
        let _ = ensure_state_dir();
        let _ = write_secret_file(&autostart_path(), &json);
    }
}

/// daemon を起こしている途中の印（#2608）。`spawn_daemon` が書き、抜けるときに消す。
/// `tako remote status`（別プロセス）が読み、新しい daemon の待ち受けを
/// 「PID ファイルの無い待ち受け」（#2455）と取り違えないようにする
pub fn starting_path() -> std::path::PathBuf {
    state_dir().join("tako-remote.starting")
}

fn read_starting_marker() -> Option<crate::remote_starting::StartingMarker> {
    let raw = std::fs::read_to_string(starting_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

/// `spawn_daemon` を抜けるまで「起こしている途中」の印を置く（#2608）。
///
/// **書くのは `spawn_daemon` だけ**（テストは印の書き消しを確かめるために直に使う）。
/// Drop で消すので、Err の早期 return でも panic の巻き戻しでも消える。プロセスごと落ちて
/// 消し損ねた印は、status が書き手の生死と期限で効かせない（`remote_starting::is_active`）。
/// 消すのは**自分が書いた印だけ**（後から別の起動が書き直した印は消さない）
pub struct StartingGuard {
    marker: crate::remote_starting::StartingMarker,
}

impl StartingGuard {
    /// 印を置く。`previous_pid` は入れ替えなら止める旧版の pid（#2518）。
    /// 書けなくても起動は止めない（status の案内が #2608 前に戻るだけ）
    pub fn begin(previous_pid: Option<u32>) -> Self {
        let marker = crate::remote_starting::StartingMarker {
            at: now_epoch_secs(),
            pid: std::process::id(),
            via: current_origin_str().to_string(),
            previous_pid,
        };
        if let Ok(json) = serde_json::to_string(&marker) {
            let _ = ensure_state_dir();
            let _ = write_secret_file(&starting_path(), &json);
        }
        Self { marker }
    }
}

impl Drop for StartingGuard {
    fn drop(&mut self) {
        if read_starting_marker().as_ref() == Some(&self.marker) {
            let _ = std::fs::remove_file(starting_path());
        }
    }
}

/// いま効いている「起こしている途中」の印（#2608）。判定は `remote_starting::is_active` の
/// 1 実装で、ここは材料（書き手の生死・起動時刻・今の時刻）を集めるだけ。
/// A/B は読む側が持つ（status = [`start_in_progress`]・明示の start / stop = [`start_blocks_request`]）
fn active_start_marker() -> Option<crate::remote_starting::StartingMarker> {
    let marker = read_starting_marker()?;
    let alive = is_process_alive(marker.pid);
    let started = if alive {
        tako_core::platform::procinfo::start_time_unix(marker.pid)
    } else {
        None
    };
    crate::remote_starting::is_active(&marker, now_epoch_secs(), alive, started).then_some(marker)
}

/// status が読む「起こしている途中」（#2608）。A/B（`TAKO_2608_LEGACY=1`）では見ない = #2608 前の status
fn start_in_progress() -> Option<crate::remote_starting::StartingMarker> {
    if crate::remote_starting::legacy_mode() {
        return None;
    }
    active_start_marker()
}

/// 明示の start / stop を断る理由になる「起こしている途中」（#2613）。
/// A/B（`TAKO_2613_LEGACY=1`）では見ない = 印が効いていても起こしに行く / 止めに行く
fn start_blocks_request() -> Option<crate::remote_starting::StartingMarker> {
    if crate::remote_starting::start_legacy_mode() {
        return None;
    }
    active_start_marker()
}

/// 起こしている途中で断ったことを audit.log へ残す（#2613。頼んだ側の記録 `daemon_*_requested` の続き）
fn audit_refused_while_starting(event: &str, marker: &crate::remote_starting::StartingMarker) {
    audit_serve(
        event,
        json!({
            "reason": "starting",
            "state": marker.state(),
            "since": marker.at,
            "starter_pid": marker.pid,
            "starter_via": marker.via,
            "previous_pid": marker.previous_pid,
        }),
    );
}

/// serve の増減を audit.log へ残す（#1049: 「何が消したか」を後から追えるように）。
/// pid と実行ファイルが載るので、世代違いの tako が犯人なら名指しできる
fn audit_serve(event: &str, extra: serde_json::Value) {
    crate::remote_auth::append_audit(
        &crate::remote_auth::audit_log_path(&state_dir()),
        event,
        extra,
    );
}

// --- 停止・起動の要求元（#2533） ---------------------------------------------
// install も GUI の再起動もしていない時刻に daemon が止められて起こし直され、audit.log には
// **畳んだ daemon 自身の pid しか**残っていなかった（誰が頼んだのか追えない）。
// 頼んだ側が「誰が・どの経路で」を自分で 1 行残し、daemon 側は管理 API の接続元を OS から
// 引いて残す。両方の行は頼んだ側の pid で突き合わせられる

/// daemon の停止・起動（#2533）と端末の変更（#3123）を頼んだ経路。呼び手が [`with_origin`] で名乗る
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestOrigin {
    /// `tako remote start` / `stop` / `devices`（CLI のプロセスが自分で呼ぶ）
    Cli,
    /// GUI の dispatch（MCP `tako_remote_*`・CLI からの IPC・設定画面の開始 / 停止ボタン）
    Dispatch,
    /// GUI のボタン（リモートカードの起動 / 停止・端末の承認 / 拒否 / 失効、設定画面の端末の権限と削除）
    Panel,
    /// GUI 起動時の自動復帰（#1485。旧版の入れ替え #2518 もここから起きる）
    Autostart,
}

impl RequestOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Dispatch => "dispatch",
            Self::Panel => "panel",
            Self::Autostart => "autostart",
        }
    }
}

/// 経路を名乗らなかった呼び出しの記録値（#2533 以後の呼び手で、[`with_origin`] の外）
const ORIGIN_UNSPECIFIED: &str = "unspecified";

/// 管理 API の要求で daemon へ経路を名乗るヘッダ（#2533 / #3123。旧い daemon は読まずに捨てる）
const REQUESTER_VIA_HEADER: &str = "x-tako-requester-via";

thread_local! {
    static REQUEST_ORIGIN: std::cell::Cell<Option<RequestOrigin>> =
        const { std::cell::Cell::new(None) };
}

/// `f` の間、このスレッドからの停止・起動・端末の変更の要求に経路を名乗らせる（#2533 / #3123）。
///
/// `spawn_daemon` / `daemon_stop` のシグネチャを変えずに経路を渡すための口（番犬が
/// シグネチャで縛っている = #1485 / #1599 / #2518）。名乗らない呼び出しは `unspecified` と
/// 記録されるだけで、動作は変わらない
pub fn with_origin<T>(origin: RequestOrigin, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<RequestOrigin>);
    impl Drop for Restore {
        fn drop(&mut self) {
            REQUEST_ORIGIN.with(|o| o.set(self.0));
        }
    }
    let _restore = Restore(REQUEST_ORIGIN.with(|o| o.replace(Some(origin))));
    f()
}

/// A/B: #1555 前へ戻す（IPC と設定画面の `RemoteStart` を UI スレッドで同期に待つ）
pub const START_OFFLOAD_LEGACY_ENV: &str = "TAKO_1555_LEGACY";

/// `RemoteStart` を background へ出さず、修正前と同じく UI スレッドで待つか（#1555 の A/B）。
/// 要求のたびに読む（テストが `run_alone!` の子で切り替えられるよう、値を覚えない）
pub fn start_offload_legacy() -> bool {
    matches!(
        std::env::var(START_OFFLOAD_LEGACY_ENV).ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

/// A/B: #2630 前へ戻す（IPC と設定画面の `RemoteStop` / `RemoteStatus` を UI スレッドで同期に待つ）
pub const STOP_STATUS_OFFLOAD_LEGACY_ENV: &str = "TAKO_2630_LEGACY";

/// `RemoteStop` / `RemoteStatus` を background へ出さず、修正前と同じく UI スレッドで待つか（#2630 の A/B）。
/// 要求のたびに読む（[`start_offload_legacy`] と同じ）
pub fn stop_status_offload_legacy() -> bool {
    matches!(
        std::env::var(STOP_STATUS_OFFLOAD_LEGACY_ENV)
            .ok()
            .as_deref(),
        Some("1" | "true" | "on")
    )
}

/// いまのスレッドが名乗っている経路
fn current_origin_str() -> &'static str {
    REQUEST_ORIGIN
        .with(|o| o.get())
        .map_or(ORIGIN_UNSPECIFIED, RequestOrigin::as_str)
}

/// 名乗りを記録の値へ（既知の値だけ写す。ヘッダは管理トークンを持つ者しか送れないが、
/// 任意の文字列を監査ログへ流し込ませない）
fn origin_label(raw: &str) -> Option<&'static str> {
    [
        RequestOrigin::Cli,
        RequestOrigin::Dispatch,
        RequestOrigin::Panel,
        RequestOrigin::Autostart,
    ]
    .into_iter()
    .map(RequestOrigin::as_str)
    .chain([ORIGIN_UNSPECIFIED])
    .find(|label| *label == raw.trim())
}

/// 祖先を何段まで残すか（#2533）。CLI ← スクリプト ← シェル ← エージェント ← シェル ← 器、まで届く深さ
const REQUESTER_ANCESTRY_DEPTH: usize = 6;

/// 祖先を記録の形へ（`"<pid> <名前>"` を近い順に。名前は起動時の名前で、パスは載せない）
fn ancestry_json(pid: u32) -> Value {
    json!(
        tako_core::platform::procinfo::ancestry(pid, REQUESTER_ANCESTRY_DEPTH)
            .iter()
            .map(|a| format!("{} {}", a.pid, a.name))
            .collect::<Vec<_>>()
    )
}

/// 頼んだ側が自分のことを audit.log へ 1 行残す（#2533）。pid と実行ファイルは
/// [`crate::remote_auth::append_audit`] が載せる。
///
/// **残すのは識別だけ**: 経路・操作・相手の pid・ペイン番号・隔離の有無・祖先の名前。
/// トークン・env の値・コマンドライン・パスは載せない（FR-6.8）
fn audit_daemon_request(event: &str, op: &str, target_pid: Option<u32>) {
    let pane = std::env::var("TAKO_PANE_ID")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok());
    let isolated =
        tako_core::tmux_cleanup::is_isolated_value(std::env::var("TAKO_ISOLATED").ok().as_deref());
    audit_serve(
        event,
        json!({
            "via": current_origin_str(),
            "op": op,
            "target_pid": target_pid,
            "pane": pane,
            "isolated": isolated,
            "ancestry": ancestry_json(std::process::id()),
        }),
    );
}

/// PID ファイルに記録された daemon の pid（停止を頼む相手。無ければ `None`）
fn recorded_daemon_pid() -> Option<u32> {
    parse_pid_file().ok().map(|info| info.pid)
}

/// 管理 API で停止（#2533）・端末の変更（#3123）を頼んできた相手（daemon 側の記録）。
///
/// pid は**名乗りではなく OS から**引く（ループバック TCP の接続元 = #1452 と同じ 1 実装）。
/// UDS・引けない OS では `null`。経路だけはヘッダの名乗りを既知の値に限って写す
/// （名乗らない呼び手 = 旧い版・管理トークンを読んで直に叩くプロセスは `null`）
fn admin_requester(
    endpoint: &local_endpoint::Endpoint,
    peer: Option<std::net::SocketAddr>,
    via: Option<&str>,
) -> Value {
    let pid = crate::remote_role::admin_peer_pid(endpoint, peer);
    requester_json(via.and_then(origin_label), pid)
}

/// 端末の変更を管理 API で頼んできた相手（#3123）。接続元は応答を返す前（接続が生きている間）に引く
fn admin_change_requester(
    ctx: &DaemonCtx,
    request: &tiny_http::Request,
    peer: Option<std::net::SocketAddr>,
) -> ChangeRequester {
    ChangeRequester::admin(admin_requester(
        &ctx.endpoint,
        peer,
        header_value(request, REQUESTER_VIA_HEADER).as_deref(),
    ))
}

/// daemon の停止中に、頼まれたプロセスが自分でレジストリを変えるときの要求元（#3123。形は daemon 側と同じ）
fn own_change_requester() -> ChangeRequester {
    ChangeRequester::admin(requester_json(
        Some(current_origin_str()),
        Some(std::process::id()),
    ))
}

/// 要求元の記録の形（#2533 / #3123 の 1 実装）: 経路・pid・実行ファイル・祖先の名前
fn requester_json(via: Option<&'static str>, pid: Option<u32>) -> Value {
    json!({
        "via": via,
        "pid": pid,
        "exe": pid
            .and_then(tako_core::platform::procinfo::image_path)
            .map(|p| p.display().to_string()),
        "ancestry": pid.map(ancestry_json),
    })
}

/// 実 tailscale を叩く [`crate::remote_serve::ServeOps`]。
/// **どの tailscaled へ話すかを handle に固定する**のが #1049 の要点。
/// 固定した相手が公開したノードのままかは毎周期確かめる（[`Self::refresh_handle`]）
struct TailscaleServeOps {
    handle: crate::tailscale::ServeHandle,
    /// 公開中の ts.net ホスト名（handle の解決先の照合に使う）
    host: String,
}

impl TailscaleServeOps {
    /// 相手が公開したノードのままかを毎回確かめ、ずれていたら解決し直す。
    ///
    /// `--socket` で名指していても**その先のノード名が変わる**ことがある
    /// （tailscaled のログインし直し・ノードの二重登録での改名。#1049 の実測では
    /// `mac` と `mac-1` が入れ替わっていた）ので、固定済みでも確認を省かない。
    /// 費用は 30 秒に `tailscale status --json` 1 回ぶん
    fn refresh_handle(&mut self) -> Result<(), String> {
        let st = crate::tailscale::setup_status_on(
            Some(self.handle.cli.clone()),
            self.handle.socket_arg(),
        );
        if st.daemon_running
            && st
                .dns_name
                .as_deref()
                .is_some_and(|n| crate::tailscale::host_eq(n, &self.host))
        {
            self.handle.node = st.dns_name;
            return Ok(());
        }
        match crate::tailscale::resolve_serve_handle(Some(&self.host)) {
            Ok(h) => {
                if h != self.handle {
                    audit_serve(
                        "serve_node_switch",
                        serde_json::json!({ "from": self.handle.describe(), "to": h.describe() }),
                    );
                    self.handle = h;
                }
                Ok(())
            }
            Err(e) => Err(e.describe()),
        }
    }
}

impl crate::remote_serve::ServeOps for TailscaleServeOps {
    fn read_state(&mut self) -> Result<crate::tailscale::ServeState, String> {
        crate::tailscale::serve_state_on(&self.handle.cli, self.handle.socket_arg())
    }
    fn assert_target(&mut self, target: &str) -> Result<(), String> {
        crate::tailscale::serve_start_target_on(&self.handle.cli, self.handle.socket_arg(), target)
    }
    fn target_alive(&mut self, target: &str) -> bool {
        endpoint_from_target(target).is_some_and(|ep| local_endpoint::probe_alive(&ep))
    }
    fn describe(&self) -> String {
        self.handle.describe()
    }
    fn node(&self) -> Option<String> {
        self.handle.node.clone()
    }
}

/// 共有 handle のロック。**poison しても諦めない**（自己検査を止めないため）
fn lock_handle(
    handle: &Arc<Mutex<crate::tailscale::ServeHandle>>,
) -> std::sync::MutexGuard<'_, crate::tailscale::ServeHandle> {
    handle.lock().unwrap_or_else(|e| e.into_inner())
}

/// unix epoch 秒（自己検査の時刻記録用）
fn now_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// serve 設定の自己検査ループ（#1049）。daemon の生存中だけ回る。
/// 1 周期でやるのは「相手を確かめる → serve を読む → 必要なら張り直す →
/// 結果を state と audit.log に残す」だけ
fn serve_watch_loop(
    shutdown: Arc<AtomicBool>,
    handle: Arc<Mutex<crate::tailscale::ServeHandle>>,
    target: String,
    host: String,
) {
    use crate::remote_serve::{ServeWatch, WatchEvent};
    let interval = crate::remote_serve::watch_interval();
    let mut watch = ServeWatch::new(target.clone(), host.clone());
    let step = std::time::Duration::from_millis(200);
    // ノードを見失っている状態が続いているか（監査を毎周期積まないため）
    let mut node_missing = false;
    loop {
        // 中断へ素早く反応するため細かく刻んで眠る
        let mut slept = std::time::Duration::ZERO;
        while slept < interval {
            if shutdown.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(step);
            slept += step;
        }
        if shutdown.load(Ordering::Relaxed) {
            return;
        }
        let current = lock_handle(&handle).clone();
        let mut ops = TailscaleServeOps {
            handle: current,
            host: host.clone(),
        };
        // 相手が公開したノードのままか（ずれていれば解決し直す）
        if let Err(reason) = ops.refresh_handle() {
            write_serve_health(&crate::remote_serve::health_for_handle_error(
                now_epoch_secs(),
                &target,
                &host,
                &reason,
            ));
            // 状態は health ファイルが持つので、監査へは**落ちた瞬間だけ**書く
            // （30 秒ごとに同じ行を積むと audit.log がローテートで流れてしまう）
            if !node_missing {
                node_missing = true;
                audit_serve(
                    "serve_node_missing",
                    serde_json::json!({ "host": host, "reason": reason }),
                );
            }
            continue;
        }
        node_missing = false;
        let (health, event) = watch.tick(&mut ops, now_epoch_secs());
        // 張り替わった相手を共有側へ反映する（終了時の後始末が同じ相手を見る）
        *lock_handle(&handle) = ops.handle.clone();
        write_serve_health(&health);
        let who = ops.handle.describe();
        match event {
            WatchEvent::Healthy => {}
            WatchEvent::BudgetReset => audit_serve(
                "serve_reassert_budget_reset",
                serde_json::json!({ "handle": who }),
            ),
            // **stdout / stderr へ書かない**: `spawn_daemon` は起動情報 JSON を読んだあと
            // pipe を破棄するので、以後の `println!` / `eprintln!` は EPIPE で **panic** し
            // このスレッドが黙って死ぬ（実測 #1049）。記録先は audit.log 一本にする
            WatchEvent::Reasserted { was } => audit_serve(
                "serve_reasserted",
                serde_json::json!({ "was": was, "target": target, "handle": who }),
            ),
            WatchEvent::ReassertFailed { was, error } => audit_serve(
                "serve_reassert_failed",
                serde_json::json!({ "was": was, "target": target, "handle": who, "error": error }),
            ),
            WatchEvent::GaveUp { was } => audit_serve(
                "serve_reassert_gave_up",
                serde_json::json!({ "was": was, "target": target, "handle": who }),
            ),
            WatchEvent::LeftForeign { target: foreign } => audit_serve(
                "serve_foreign",
                serde_json::json!({ "actual": foreign, "handle": who }),
            ),
            WatchEvent::TakenOver { by } => audit_serve(
                "serve_taken_over",
                serde_json::json!({ "by": by, "target": target, "handle": who }),
            ),
            WatchEvent::CheckFailed { error } => {
                audit_serve("serve_check_failed", serde_json::json!({ "error": error }))
            }
        }
    }
}

/// 秘密を含むファイルを作成時から本人だけが読み書きできる形（unix は 0600・Windows は継承を
/// 切った本人 + SYSTEM の DACL。#1632）で書き込む。
/// temp → atomic rename で symlink race を防ぐ（既に在るファイルは新しい temp ごと置き換わるので、
/// 前の版が書いた緩い権限は残らない）。
/// devices.json（remote_auth）も identity 情報を含むため同じ経路で書く
pub(crate) fn write_state_file(path: &std::path::Path, content: &str) -> io::Result<()> {
    write_secret_file(path, content)
}

fn write_secret_file(path: &std::path::Path, content: &str) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("ファイルの親ディレクトリが無い"))?;
    let tmp = dir.join(format!(
        ".tmp-{}-{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        std::process::id()
    ));
    {
        use std::io::Write;
        // 中身を書く前に絞る（境界 `platform::private_file`。#1632）
        let mut f = tako_core::platform::private_file::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// ファイルを本人だけが読み書きできる形（unix は 0o600・Windows は継承を切った本人 + SYSTEM の
/// DACL。境界 `platform::private_file`。#1632）に絞る。
/// トークン・QR（トークン入り URL を含む）など秘密を含むファイルに使う（#104）
fn restrict_permissions(path: &std::path::Path) {
    let _ = tako_core::platform::private_file::restrict(path);
}

/// 稼働中 daemon の痕跡（pid / トークン / 待ち受け / URL / 自己検査）を消す。
///
/// **`tako-remote.desired` と `tako-remote.autostart` は消さない**（#1485）:
/// 前者はユーザーの意図で、daemon の死とは寿命が違う（Mac の再起動で消えるのは
/// daemon であって意図ではない）。後者は「なぜ戻せなかったか」の記録なので、
/// daemon が居ないときにこそ読みたい。どちらも `tako remote stop` の成功
/// （[`clear_desired`]）だけが消す
fn cleanup_state_files() {
    let _ = std::fs::remove_file(pid_path());
    let _ = std::fs::remove_file(token_path());
    let _ = std::fs::remove_file(socket_path());
    let _ = std::fs::remove_file(url_path());
    let _ = std::fs::remove_file(port_path());
    let _ = std::fs::remove_file(serve_health_path());
    let _ = std::fs::remove_file(peer_guard_path());
    // QR ファイル（ランダム名）を掃除する
    let dir = state_dir();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("qr-") && name.ends_with(".png") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    // 旧 /tmp パスが残っていれば掃除する
    cleanup_legacy_state_files();
}

/// 旧バージョンが /tmp に残した state ファイルを掃除する（移行互換）
fn cleanup_legacy_state_files() {
    let legacy = std::path::PathBuf::from("/tmp");
    for name in [
        "tako-remote.pid",
        "tako-remote.token",
        "tako-remote.port",
        "tako-remote.tunnel",
    ] {
        let _ = std::fs::remove_file(legacy.join(name));
    }
}

/// PWA の dist/ を埋め込む（`npm run build` で生成済みのもの）
#[derive(Embed)]
#[folder = "../../web/tako-remote/dist/"]
struct PwaAssets;

// --- daemon 共有コンテキスト（二層認証・接続追跡。#283）---

/// daemon がリクエストハンドラ間で共有する状態。
/// registry（デバイスレジストリ + 保留 + interact session + whois キャッシュ）と
/// WS 接続数（通知・status 表示用）を持つ
struct DaemonCtx {
    registry: Mutex<DeviceRegistry>,
    /// tailscale CLI のパス（whois 照合に使う）
    ts_cli: String,
    /// ローカル管理トークン（`/api/admin/*` 専用。リモート端末には決して渡らない）
    admin_token: String,
    tmux_socket: String,
    /// デバイスごとの WS 接続数 + 最終切断時刻（短時間の再接続で通知を抑制する）
    ws_connections: Mutex<HashMap<String, WsDeviceState>>,
    /// 公開 URL（admin state 表示用）
    base_url: String,
    /// 自ノードの ts.net ホスト名（XFF 検証用。#287 P1-1）
    expected_host: String,
    /// 待ち受けているエンドポイント（接続元検証の分岐に使う。#841）。
    /// **分岐はプラットフォームではなくこの形**で決まる
    endpoint: local_endpoint::Endpoint,
    /// 接続元検証の拒否の集計（`tako remote status` に出す。#841）
    peer_rejects: Mutex<PeerRejectState>,
    /// daemon を畳む旗（#1599）。admin API の shutdown が立てる = **OS を問わない**停止の
    /// 受け口（unix は SIGTERM / SIGINT のハンドラも同じ旗を立てる。Windows にはそれが無い）
    shutdown: Arc<AtomicBool>,
}

/// 接続元検証で拒否した件数と直近の理由（#841）
#[derive(Debug, Default)]
struct PeerRejectState {
    total: u64,
    last: Option<(&'static str, u64)>,
    /// 実行ファイル名を在籍表から引いて通した最初の時刻（#2773）
    roster_name_at: Option<u64>,
    /// 接続元の pid を nettop で引いて通した最初の時刻（#3010）
    nettop_pid_at: Option<u64>,
    /// 起動時の自己疎通が接続元検証で断られた理由コードと時刻（#2786）。後で serve 経由の接続が
    /// 検証を通ったら下ろす
    self_check: Option<(&'static str, u64)>,
}

/// デバイスごとの WS 接続状態
struct WsDeviceState {
    count: usize,
    /// 最後の WS が切れた時刻。単調時計 + 壁時計の組で持つ（#3106: `Instant` だけだと、切断の直後に
    /// 蓋を閉じた Mac で朝のつなぎ直しが「10 秒以内の再接続」に見え、接続の通知と `conn_open` が出なかった）
    last_disconnect: Option<tako_core::monotonic::Stamp>,
}

/// 再接続で通知を抑制する猶予時間
const WS_NOTIFY_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

impl DaemonCtx {
    /// デバイスの WS 接続数を +1 する。
    /// 接続通知を出すべきなら true（0→1 かつ直前の切断から猶予時間以上経過）
    fn ws_connect(&self, device_id: &str) -> bool {
        self.ws_connect_at(device_id, tako_core::monotonic::Stamp::now())
    }

    /// [`Self::ws_connect`] の時刻を注入できる口（#3106）。猶予の経過はスリープをまたいでも縮まない
    /// （`Stamp::gap_since` = `max(単調時計の差, 壁時計の差)`）
    fn ws_connect_at(&self, device_id: &str, now: tako_core::monotonic::Stamp) -> bool {
        let mut map = self.ws_connections.lock().unwrap();
        let state = map.entry(device_id.to_string()).or_insert(WsDeviceState {
            count: 0,
            last_disconnect: None,
        });
        state.count += 1;
        if state.count == 1 {
            let recently = state
                .last_disconnect
                .is_some_and(|t| now.gap_since(&t) < WS_NOTIFY_GRACE);
            return !recently;
        }
        false
    }

    /// デバイスの WS 接続数を -1 する。
    /// 切断通知を出すべきなら true（全 WS が切断された）。
    /// ただし通知は即時ではなく、猶予時間内の再接続で抑制されるため
    /// 呼び出し側は切断時刻を記録し、猶予後に改めて判定する
    fn ws_disconnect(&self, device_id: &str) -> bool {
        self.ws_disconnect_at(device_id, tako_core::monotonic::Stamp::now())
    }

    /// [`Self::ws_disconnect`] の時刻を注入できる口（#3106）
    fn ws_disconnect_at(&self, device_id: &str, now: tako_core::monotonic::Stamp) -> bool {
        let mut map = self.ws_connections.lock().unwrap();
        match map.get_mut(device_id) {
            Some(state) if state.count > 1 => {
                state.count -= 1;
                false
            }
            Some(state) => {
                state.count = 0;
                state.last_disconnect = Some(now);
                true
            }
            None => false,
        }
    }

    /// 指定デバイスが現在 WS 接続中（count > 0）かを返す
    fn ws_is_connected(&self, device_id: &str) -> bool {
        self.ws_connections
            .lock()
            .unwrap()
            .get(device_id)
            .is_some_and(|s| s.count > 0)
    }

    /// 接続元検証の拒否を記録する（#841）。
    ///
    /// 残すのは**理由コードだけ**。ヘッダの中身・`X-Forwarded-For` の IP・
    /// 管理トークン・ペイン内容は監査ログにも診断ログにも載せない
    fn record_peer_reject(&self, reject: local_endpoint::PeerReject) {
        let at = now_epoch_secs();
        let total = {
            let mut st = self
                .peer_rejects
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            st.total += 1;
            st.last = Some((reject.code(), at));
            st.total
        };
        if let Ok(reg) = self.registry.lock() {
            reg.audit(
                "peer_verification_rejected",
                "",
                "",
                json!({ "code": reject.code(), "endpoint_kind": self.endpoint.kind_str() }),
            );
        }
        crate::diag::persist_log(&format!(
            "remote 接続元検証: 拒否 code={} endpoint_kind={} 累計={total}",
            reject.code(),
            self.endpoint.kind_str()
        ));
        write_peer_guard(&self.peer_guard_state());
    }

    /// 接続元の実行ファイル名を在籍表から引いて通したことを記録する（#2773）。
    ///
    /// 正規の tailscaled が `OpenProcess` で開けない環境では**全リクエスト**がここを通るので、
    /// 記録するのは daemon ごとに最初の 1 回だけ（`persist.log` の 1 行と status の時刻）。
    /// 残すのは引き元の語だけで、接続元の名前・パス・ヘッダの中身は載せない
    fn record_roster_name(&self) {
        let at = now_epoch_secs();
        let first = {
            let mut st = self
                .peer_rejects
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let first = st.roster_name_at.is_none();
            if first {
                st.roster_name_at = Some(at);
            }
            first
        };
        if !first {
            return;
        }
        crate::diag::persist_log(&format!(
            "remote 接続元検証: 実行ファイル名を在籍表から引いて通した name_from={} endpoint_kind={}\
             （OpenProcess で開けない接続元。この daemon では以後記録しない）",
            local_endpoint::ImageNameSource::Roster.code(),
            self.endpoint.kind_str()
        ));
        write_peer_guard(&self.peer_guard_state());
    }

    /// 接続元の pid をソケット表で引けず nettop で引いて通したことを記録する（#3010）。
    ///
    /// ソケット表が呼び手自身のソケットしか返さない環境（macOS 27）では**全リクエスト**がここを通るので、
    /// 記録するのは daemon ごとに最初の 1 回だけ（`persist.log` の 1 行と status の時刻）。
    /// 残すのは引き元の語だけで、接続元の pid・名前・ヘッダの中身は載せない
    fn record_nettop_pid(&self) {
        let at = now_epoch_secs();
        let first = {
            let mut st = self
                .peer_rejects
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let first = st.nettop_pid_at.is_none();
            if first {
                st.nettop_pid_at = Some(at);
            }
            first
        };
        if !first {
            return;
        }
        crate::diag::persist_log(&format!(
            "remote 接続元検証: 接続元の pid をソケット表で引けず nettop で引いて通した pid_from={} endpoint_kind={}\
             （ソケット表が自分のソケットしか返さない環境。この daemon では以後記録しない）",
            local_endpoint::PeerLookup::Nettop.code(),
            self.endpoint.kind_str()
        ));
        write_peer_guard(&self.peer_guard_state());
    }

    /// 起動時の自己疎通が接続元検証で断られたことを残す（#2786）。status の
    /// `peer_verification.self_check_rejected` と persist.log の 1 行。**daemon は止めない**
    fn record_self_check_peer_reject(&self, reject: local_endpoint::PeerReject) {
        {
            let mut st = self
                .peer_rejects
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            st.self_check = Some((reject.code(), now_epoch_secs()));
        }
        crate::diag::persist_log(&format!(
            "remote 自己疎通: 接続元検証で断られた code={} endpoint_kind={}\
             （daemon は止めない。スマホからの要求も 403 になる）",
            reject.code(),
            self.endpoint.kind_str()
        ));
        write_peer_guard(&self.peer_guard_state());
    }

    /// serve 経由の接続が接続元検証を通った（#2786）。自己疎通の断りが残っていれば、中継元を信じられる
    /// ようになったので下ろす（status が「全部断られている」と言い続けない）。普段は何も書かない
    fn record_peer_trusted(&self) {
        let cleared = {
            let mut st = self
                .peer_rejects
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            st.self_check.take()
        };
        let Some((code, _)) = cleared else {
            return;
        };
        crate::diag::persist_log(&format!(
            "remote 自己疎通: 接続元検証の断り（code={code}）が解けた（serve 経由の接続が検証を通った）"
        ));
        write_peer_guard(&self.peer_guard_state());
    }

    /// status へ出す接続元検証の状態（#841）
    fn peer_guard_state(&self) -> PeerGuardState {
        let (total, last, roster_name_at, nettop_pid_at, self_check) = {
            let st = self
                .peer_rejects
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (
                st.total,
                st.last,
                st.roster_name_at,
                st.nettop_pid_at,
                st.self_check,
            )
        };
        PeerGuardState {
            enforced: matches!(self.endpoint, local_endpoint::Endpoint::Loopback(_))
                && !local_endpoint::legacy_mode(),
            owner_check: local_endpoint::owner_check_kind().to_string(),
            rejected: total,
            last_code: last.map(|(c, _)| c.to_string()),
            last_at: last.map(|(_, at)| at),
            name_from_roster_at: roster_name_at,
            pid_from_nettop_at: nettop_pid_at,
            self_check_rejected: self_check.map(|(c, _)| c.to_string()),
            self_check_rejected_at: self_check.map(|(_, at)| at),
        }
    }

    /// 接続中デバイス → WS 接続数のスナップショット
    fn connections_snapshot(&self) -> HashMap<String, usize> {
        self.ws_connections
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, s)| s.count > 0)
            .map(|(k, s)| (k.clone(), s.count))
            .collect()
    }
}

/// デスクトップ通知を表示する（接続開始終了・操作セッション開始。#283）。
/// 経路は境界 B8（`os_integration::notify`）で、macOS は osascript（依存追加なし）。
/// `TAKO_REMOTE_NO_NOTIFY=1` で抑止（テスト・検証用）。
/// 通知文にはデバイス名・イベントのみを載せ、ペイン内容は含めない
///
/// 戻り値は**通知を出せたか**（#617）。抑止したときと、通知の実装が無い
/// プラットフォーム（Windows）では `false`。remote デーモンは自前の UI を持たないので
/// 代替表示の当てが無く、ここでは呼び出し側へそのまま返すだけにしてある
/// （**通知文はログに出さない** = デバイス名が診断ログへ漏れないため）
fn notify_desktop(message: &str) -> bool {
    if std::env::var("TAKO_REMOTE_NO_NOTIFY").is_ok_and(|v| v == "1") {
        return false;
    }
    crate::platform::os_integration::notify("tako remote", message)
}

/// 認可判定の結果
enum AuthDecision {
    /// 承認済みデバイスとして許可
    Allowed(crate::remote_auth::Device),
    /// 拒否（HTTP status, 断り）。本文は [`refuse`] が組む（接続元検証の断りは `kind` / `code` つき。#2786）
    Rejected(u16, crate::RemoteRefusal),
}

/// **`X-Forwarded-For` / `X-Forwarded-Host` を identity として読む唯一の入口**（#841）。
///
/// この 2 つは `tailscale serve` が付けるヘッダで、層①はこれを根拠に接続元の
/// tailnet ノードを決める。ループバック TCP は**同一マシンの別プロセスからも繋がる**ので、
/// 検証が無いと「ペアリング済み端末の tailnet IP を XFF に入れる」だけで interact 以上の
/// role を騙れる（= 実質シェルアクセス）。そこで**読む前に接続元プロセスを検証**し、
/// 信頼できないときはヘッダを渡さずに 403 で落とす。
///
/// XFF が無いリクエスト（= serve を経由していないローカル直結）は検証もせず素通しする。
/// 呼び出し側が `Identity::Local` として扱い、管理 API 以外は 401 になる既存の流れを変えない。
///
/// **role 認可のあるリクエストではこの関数が 1 リクエストにつき 2 回通る**
/// （層①の `identify_tailnet` → 層②の `authorize_device`）。judgement は毎回引き直す:
/// 実測で 1 回あたり約 1.8ms（ソケット約 1800 本の macOS）で、判定を覚えておくより
/// **そのつど事実を見に行くほうが安全**（pid が別の実行ファイルに置き換わった瞬間から
/// 結果が変わる = `procinfo::image_path` の #936 の性質）
fn forwarded_identity(
    ctx: &DaemonCtx,
    request: &tiny_http::Request,
) -> Result<(Option<String>, Option<String>), (u16, crate::RemoteRefusal)> {
    let forwarded = header_value(request, "x-forwarded-for");
    if forwarded.is_none() {
        return Ok((None, None));
    }
    let trust = local_endpoint::verify_peer(&ctx.endpoint, request.remote_addr().copied());
    if let Some(reject) = trust.reject() {
        ctx.record_peer_reject(reject);
        return Err((403, crate::RemoteRefusal::PeerUnverified(reject)));
    }
    if matches!(trust, local_endpoint::PeerTrust::Trusted { .. }) {
        ctx.record_peer_trusted();
    }
    if let local_endpoint::PeerTrust::Trusted {
        name_from,
        pid_from,
    } = trust
    {
        if name_from == local_endpoint::ImageNameSource::Roster {
            ctx.record_roster_name();
        }
        if pid_from == local_endpoint::PeerLookup::Nettop {
            ctx.record_nettop_pid();
        }
    }
    Ok((forwarded, header_value(request, "x-forwarded-host")))
}

/// 層①（identity）+ 層②（デバイス role）を評価する。
/// `required` 以上の role を持つ登録済みデバイスのみ Allowed
fn authorize_device(
    ctx: &DaemonCtx,
    request: &tiny_http::Request,
    required: DeviceRole,
) -> AuthDecision {
    let (forwarded, forwarded_host) = match forwarded_identity(ctx, request) {
        Ok(pair) => pair,
        Err((status, e)) => return AuthDecision::Rejected(status, e),
    };
    match crate::remote_auth::identify(
        &ctx.registry,
        &ctx.ts_cli,
        forwarded.as_deref(),
        forwarded_host.as_deref(),
        &ctx.expected_host,
    ) {
        Ok(Identity::Tailnet(who)) => {
            let mut reg = ctx.registry.lock().unwrap();
            match reg.device(&who.stable_id).cloned() {
                Some(device) if device.role >= required => {
                    reg.touch(&device.id);
                    AuthDecision::Allowed(device)
                }
                Some(device) => AuthDecision::Rejected(
                    403,
                    crate::RemoteRefusal::RoleTooLow {
                        required,
                        current: device.role,
                    },
                ),
                None => AuthDecision::Rejected(403, crate::RemoteRefusal::DeviceNotPaired),
            }
        }
        Ok(Identity::Local) => AuthDecision::Rejected(401, crate::RemoteRefusal::ServeOnly),
        Err(e) => AuthDecision::Rejected(401, e),
    }
}

/// 層①のみ評価する（静的アセット・/api/health・/api/me・/api/pair 用）。
/// tailnet ノードなら Ok(WhoisInfo)
fn identify_tailnet(
    ctx: &DaemonCtx,
    request: &tiny_http::Request,
) -> Result<crate::tailscale::WhoisInfo, (u16, crate::RemoteRefusal)> {
    let (forwarded, forwarded_host) = forwarded_identity(ctx, request)?;
    match crate::remote_auth::identify(
        &ctx.registry,
        &ctx.ts_cli,
        forwarded.as_deref(),
        forwarded_host.as_deref(),
        &ctx.expected_host,
    ) {
        Ok(Identity::Tailnet(who)) => Ok(who),
        Ok(Identity::Local) => Err((401, crate::RemoteRefusal::ServeOnly)),
        Err(e) => Err((401, e)),
    }
}

/// 管理 API の認証: ローカル直結（serve 経由でない）+ `X-Tako-Admin` ヘッダが
/// 管理トークンと一致する場合のみ許可する。
/// serve 経由（X-Forwarded-For あり）は管理トークンが正しくても拒否する
/// （管理トークンは tailnet 上に流れない前提を守る。漏えいの兆候として監査に残す）
fn check_admin(ctx: &DaemonCtx, request: &tiny_http::Request) -> bool {
    if header_value(request, "x-forwarded-for").is_some() {
        if let Ok(reg) = ctx.registry.lock() {
            reg.audit(
                "admin_over_tailnet_rejected",
                "",
                "",
                json!({ "route": request.url().split('?').next().unwrap_or("") }),
            );
        }
        return false;
    }
    header_value(request, "x-tako-admin")
        .is_some_and(|v| constant_time_eq(v.as_bytes(), ctx.admin_token.as_bytes()))
}

// --- IPC クライアント（daemon → app の正規 dispatch 経路。#281 H-7）---

/// daemon → app の IPC で応答を待つ上限（読み取り 1 回あたり）。
///
/// **両 OS がこの 1 つを引く**（#2774）。unix はソケットの `set_read_timeout`、Windows は
/// 名前付きパイプの overlapped 読み取り（`platform::named_pipe::PipeStream`）で同じ値を付ける。
/// GUI が固まっても daemon の HTTP ワーカーがこの時間で戻り、通信失敗（`Reason::ReceiveFailed`）
/// として返す。#2774 まで Windows は同期の `File` で読んでいて上限が無く、ワーカーが戻らなかった
pub(crate) const APP_IPC_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// daemon から tako-app の IPC ソケットへ接続し、Request を dispatch 経由で実行する。
/// discovery::read_candidates で接続情報を自動発見する
pub(crate) struct AppIpcClient {
    socket: String,
    token: String,
    /// 応答を待つ上限（本番は [`APP_IPC_READ_TIMEOUT`]。テストは短い値を入れて上限の経路を見る）
    read_timeout: std::time::Duration,
}

impl AppIpcClient {
    /// discovery 経由で稼働中の tako-app を探して接続する。見つからなければ None。
    /// `TAKO_ISOLATED=1` で置き場を明示していない daemon は既定（本番）の置き場を探さない（#2531）
    fn connect() -> Option<Self> {
        for info in crate::discovery::read_candidates().ok()? {
            if Self::probe(&info.socket, &info.token) {
                return Some(Self {
                    socket: info.socket,
                    token: info.token,
                    read_timeout: APP_IPC_READ_TIMEOUT,
                });
            }
        }
        None
    }

    /// ソケットが生きていてトークンが通るかプローブする
    fn probe(socket: &str, token: &str) -> bool {
        Self::roundtrip_raw(
            socket,
            token,
            crate::protocol::Request::List,
            APP_IPC_READ_TIMEOUT,
        )
        .is_ok()
    }

    /// IPC に Request を送り、結果を返す
    pub(crate) fn request(&self, request: crate::protocol::Request) -> Result<Value, String> {
        Self::roundtrip_raw(&self.socket, &self.token, request, self.read_timeout)
    }

    /// 失敗の**種別つき**で送る（#1078）。
    ///
    /// app が「その要求は通らない」と答えた（存在しないフォルダ・消えたペイン等）のと、
    /// 通信そのものが失敗したのを区別する。前者で接続を捨てると
    /// **健全な IPC 接続を利用者の入力ミスで落とす**ことになる
    fn request_checked(&self, request: crate::protocol::Request) -> Result<Value, AppCallError> {
        Self::roundtrip_checked(&self.socket, &self.token, request, self.read_timeout)
    }

    /// [`Self::roundtrip_raw`] の種別つき版。**同じワイヤ経路**を通す
    /// （`roundtrip_raw` は業務エラーも文字列へ潰すので、そこだけ分けて持つ）
    fn roundtrip_checked(
        socket: &str,
        token: &str,
        request: crate::protocol::Request,
        read_timeout: std::time::Duration,
    ) -> Result<Value, AppCallError> {
        match Self::roundtrip_detailed(socket, token, request, read_timeout) {
            Ok(Ok(v)) => Ok(v),
            // app が答えた = 接続は健全
            Ok(Err(e)) => Err(AppCallError::Rejected {
                code: e.code,
                message: e.message,
            }),
            Err(e) => Err(AppCallError::Transport(e)),
        }
    }

    /// 業務エラーも文字列へ潰す版（既存の呼び出し元はこちら。挙動は不変）。
    /// **ワイヤ処理は [`Self::roundtrip_detailed`] の 1 実装**（2 つ持つと片方だけ直る）
    fn roundtrip_raw(
        socket: &str,
        token: &str,
        request: crate::protocol::Request,
        read_timeout: std::time::Duration,
    ) -> Result<Value, String> {
        match Self::roundtrip_detailed(socket, token, request, read_timeout) {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(e.message),
            Err(e) => Err(e),
        }
    }

    /// 外側 `Result` = 通信、内側 = app の応答（#1078）。
    ///
    /// **ワイヤ処理（1 行 1 JSON）はトランスポート非依存**で、接続の確立だけが
    /// プラットフォームで異なる（unix = Unix domain socket / windows = 名前付き
    /// パイプ = 抽象境界 B3）。tako-cli の `transport` と同じ形（#519 段取り ③ / #467）。
    ///
    /// **Windows 側は #972 まで `Err("Windows の IPC は未実装")` だった**ので、
    /// daemon / CLI から app へ問い合わせる経路（数値ペイン ID → 器のセッションの
    /// 解決を含む）が丸ごと成立していなかった
    ///
    /// 通信の断りを文にするのはここ 1 か所（#2365）。日英の対は [`crate::Reason`]、表示言語は
    /// GUI の外の解決（[`crate::settings::client_lang`]）で、`tako-cli` の ipc.rs の `refusal` と
    /// 同じ引き方。日本語が ipc.rs と同じ文は同じバリアントを使い（文言を 2 か所に書かない）、
    /// 日本語の文言が違っていた 3 つだけ `App…` のバリアント（英語は同じ意味の文を引く）。
    /// app から返った断り（内側の `Err` = [`AppCallError::Rejected`] の中身）は app の表示言語で
    /// 組まれている
    fn roundtrip_detailed(
        socket: &str,
        token: &str,
        request: crate::protocol::Request,
        read_timeout: std::time::Duration,
    ) -> Result<Result<Value, crate::protocol::RpcError>, String> {
        Self::roundtrip_typed(socket, token, request, read_timeout)
            .map_err(|reason| reason.text_in(crate::settings::client_lang()))
    }

    /// [`Self::roundtrip_detailed`] の本体。通信の断りを型で返す（文は言語を選んで引く）。
    /// `read_timeout` を過ぎても app が答えなければ [`crate::Reason::ReceiveFailed`]（両 OS 同じ。#2774）
    fn roundtrip_typed(
        socket: &str,
        token: &str,
        request: crate::protocol::Request,
        read_timeout: std::time::Duration,
    ) -> Result<Result<Value, crate::protocol::RpcError>, crate::Reason> {
        let (read_half, write_half) = Self::connect_stream(socket, read_timeout)?;
        Self::roundtrip_on(read_half, write_half, token, request)
    }

    #[cfg(unix)]
    fn connect_stream(
        socket: &str,
        read_timeout: std::time::Duration,
    ) -> Result<(impl Read, impl Write), crate::Reason> {
        use std::os::unix::net::UnixStream;

        let stream = UnixStream::connect(socket).map_err(|e| crate::Reason::AppCannotConnect {
            socket: socket.to_string(),
            error: e.to_string(),
        })?;
        stream.set_read_timeout(Some(read_timeout)).ok();
        let read_half = stream
            .try_clone()
            .map_err(|e| crate::Reason::ConnectionCloneFailed(e.to_string()))?;
        Ok((read_half, stream))
    }

    /// unix と同じ形（上限を付けてから読みの半分を複製する）。上限は overlapped の読み取りで
    /// 効かせる（境界 B3 の `PipeStream`。#2774 まで同期の `File` で上限が無かった）
    #[cfg(windows)]
    fn connect_stream(
        socket: &str,
        read_timeout: std::time::Duration,
    ) -> Result<(impl Read, impl Write), crate::Reason> {
        let mut stream = crate::platform::named_pipe::connect_client_stream(socket, 3_000)
            .map_err(|e| crate::Reason::AppCannotConnect {
                socket: socket.to_string(),
                error: e.to_string(),
            })?;
        stream.set_read_timeout(Some(read_timeout)).ok();
        let read_half = stream
            .try_clone()
            .map_err(|e| crate::Reason::ConnectionCloneFailed(e.to_string()))?;
        Ok((read_half, stream))
    }

    /// 1 往復ぶんのワイヤ処理（両プラットフォームが通る 1 実装）
    fn roundtrip_on<R: Read, W: Write>(
        read_half: R,
        mut write_half: W,
        token: &str,
        request: crate::protocol::Request,
    ) -> Result<Result<Value, crate::protocol::RpcError>, crate::Reason> {
        use std::io::{BufRead, BufReader};

        let envelope = crate::protocol::RequestEnvelope::new(1, token, request);
        let json = serde_json::to_string(&envelope)
            .map_err(|e| crate::Reason::AppRequestEncodeFailed(e.to_string()))?;
        writeln!(write_half, "{json}").map_err(|e| crate::Reason::SendFailed(e.to_string()))?;

        let mut line = String::new();
        BufReader::new(read_half)
            .read_line(&mut line)
            .map_err(|e| crate::Reason::ReceiveFailed(e.to_string()))?;
        if line.is_empty() {
            return Err(crate::Reason::AppNoReply);
        }
        let response: crate::protocol::ResponseEnvelope = serde_json::from_str(&line)
            .map_err(|e| crate::Reason::ReplyUnreadable(e.to_string()))?;
        match response.error {
            Some(error) => Ok(Err(error)),
            None => Ok(Ok(response.result.unwrap_or(Value::Null))),
        }
    }
}

/// daemon → app の呼び出しが失敗した理由（#1078）
enum AppCallError {
    /// app が「その要求は通らない」と答えた（**接続は健全なので捨てない**）
    Rejected { code: i64, message: String },
    /// 通信そのものの失敗（接続を捨てて次回張り直す）
    Transport(String),
}

/// daemon 起動中に保持する IPC 接続状態。定期的に再接続を試みる。
///
/// `pub(crate)`: 柱ごとのルート実装を別モジュールへ切り出している（#1080 の
/// `remote_ssh` 等）ので、そこから同じ接続を通せる必要がある
pub(crate) struct AppConnection {
    client: Option<AppIpcClient>,
    last_attempt: std::time::Instant,
}

const IPC_RECONNECT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

impl AppConnection {
    fn new() -> Self {
        Self {
            client: AppIpcClient::connect(),
            last_attempt: std::time::Instant::now(),
        }
    }

    /// 接続中の IPC クライアントを返す。未接続なら定期的に再接続を試みる
    pub(crate) fn get(&mut self) -> Option<&AppIpcClient> {
        if self.client.is_none() && self.last_attempt.elapsed() >= IPC_RECONNECT_INTERVAL {
            self.client = AppIpcClient::connect();
            self.last_attempt = std::time::Instant::now();
        }
        self.client.as_ref()
    }

    /// IPC 接続に失敗したら切断状態にする（次の get() で再接続を試みる）
    pub(crate) fn invalidate(&mut self) {
        self.client = None;
        self.last_attempt = std::time::Instant::now();
    }
}

// --- daemon → app の IPC の直列化（#1403）------------------------------------

/// IPC 往復の同時実行数（[`with_app_ipc`] の中だけが増減させる）
static IPC_INFLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// 観測した同時実行数の最大（テストが「2 本同時に走っていない」を固定する量）
static IPC_INFLIGHT_PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// 同時実行数の観測値を 0 に戻す（測る窓の手前で呼ぶ）。
///
/// **`#[cfg(test)]` にはしない**: `remote.rs` を走査する番犬のうち
/// `issue1401_stale_stop_identity_watchdog` は「最初の `#[cfg(test)]` まで」を
/// production の範囲として切るので、ファイル途中に置くと走査範囲が
/// **ここで終わってしまい**、#1401 の 6 本が丸ごと素通りする（実測）。
/// 読み手がテストだけなのは `PANE_MAPPING_TTL` と同じ形で `allow` に留める
#[allow(dead_code)]
pub(crate) fn reset_ipc_inflight_peak() {
    IPC_INFLIGHT_PEAK.store(0, std::sync::atomic::Ordering::SeqCst);
}

/// 観測した IPC 往復の同時実行数の最大。**1 を超えたら直列化が壊れている**
/// （`#[cfg(test)]` にしない理由は [`reset_ipc_inflight_peak`] を参照）
#[allow(dead_code)]
pub(crate) fn ipc_inflight_peak() -> usize {
    IPC_INFLIGHT_PEAK.load(std::sync::atomic::Ordering::SeqCst)
}

/// daemon → app の IPC を 1 本ずつ通す（#1403 の不変条件の**正本**）。
///
/// ## なぜ 1 本ずつなのか
///
/// #1403 で HTTP の受信ループを複数ワーカーにしたので、`/api/files` と
/// `/api/v2/panes` が**別スレッドから同時に** app を呼びうるようになった。
/// 往復そのものは接続を毎回張り直す（[`AppIpcClient::roundtrip_detailed`] が
/// `connect_stream` する）ので 1 本のソケットにフレームが混ざることは無いが、
/// 直列化をやめる判断は app 側の dispatch の並行性まで確かめてからにする。
/// **daemon 側は「同時に 1 本」を明示的に守る**のが #1403 の結論。
///
/// ## この関数を通す理由（= 散らさない理由）
///
/// 直列化の実体は [`AppConnection`] の排他ロックを**往復の間ずっと握る**ことで、
/// 呼び出し側が `get()` の直後にガードを落とすと静かに壊れる。ロックの取得と
/// 解放を 1 実装に閉じ、呼び出し側には `&mut AppConnection` しか渡さない形に
/// してあるので、**構造的に往復の間ロックが生きている**。
/// 番犬 `issue1403_http_workers_watchdog` が `app_conn` のロックを
/// ここ以外で取る形を落とす。
///
/// 返り値の `Err` はロックが毒（= 他スレッドが握ったまま panic した）のときだけ
pub(crate) fn with_app_ipc<T>(
    app_conn: &Arc<RwLock<AppConnection>>,
    call: impl FnOnce(&mut AppConnection) -> T,
) -> Result<T, IpcLockPoisoned> {
    let mut guard = app_conn.write().map_err(|_| IpcLockPoisoned)?;
    // 往復の間だけ在籍する（`call` が panic しても Drop で戻るので、
    // 観測値が回帰の有無と無関係にずれない）
    let _inflight = InflightGuard::enter();
    Ok(call(&mut guard))
}

/// [`with_app_ipc`] のロックが毒だった（呼び出し側は 500 相当で返す）
pub(crate) struct IpcLockPoisoned;

/// 在籍数の増減を Drop に寄せた観測ガード
struct InflightGuard;

impl InflightGuard {
    fn enter() -> Self {
        let now = IPC_INFLIGHT.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        IPC_INFLIGHT_PEAK.fetch_max(now, std::sync::atomic::Ordering::SeqCst);
        Self
    }
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        IPC_INFLIGHT.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

// --- ペイン ID マッピング（tmux target ↔ tako PaneId。#281）---

/// tmux target（`session:window.pane`）から tako PaneId への解決結果キャッシュ
struct PaneMapping {
    /// tmux backend session name → tako PaneId (u64)
    backend_to_pane: HashMap<String, u64>,
    /// tako PaneId → app の List 応答のペイン情報（API v2 用）
    pane_info: HashMap<u64, Value>,
    /// 最後に更新した時刻。**一度も更新していなければ `None`**（= 期限切れ扱い）。
    /// 旧実装は「必ず期限切れ」を `Instant::now() - 999 秒`（過去の時刻を捏造する形）で
    /// 表していたので、**ブートから 999 秒未満のマシンで panic した**（#1627）
    updated_at: Option<std::time::Instant>,
}

#[allow(dead_code)]
const PANE_MAPPING_TTL: std::time::Duration = std::time::Duration::from_secs(2);

impl PaneMapping {
    fn new() -> Self {
        Self {
            backend_to_pane: HashMap::new(),
            pane_info: HashMap::new(),
            updated_at: None,
        }
    }

    #[allow(dead_code)]
    fn is_stale(&self) -> bool {
        // 一度も更新していない = 期限切れ（初回は必ず取り直す）
        self.updated_at
            .is_none_or(|t| t.elapsed() > PANE_MAPPING_TTL)
    }

    /// IPC List の結果からマッピングを更新する
    fn update_from_list(&mut self, list: &Value) {
        self.backend_to_pane.clear();
        self.pane_info.clear();
        if let Some(tabs) = list["tabs"].as_array() {
            for tab in tabs {
                if let Some(panes) = tab["panes"].as_array() {
                    for pane in panes {
                        let Some(id) = pane["id"].as_u64() else {
                            continue;
                        };
                        self.pane_info.insert(id, pane.clone());
                        if let Some(session) = pane["tmux_session"].as_str() {
                            if !session.is_empty() {
                                self.backend_to_pane.insert(session.to_string(), id);
                            }
                        }
                    }
                }
            }
        }
        self.updated_at = Some(std::time::Instant::now());
    }

    /// tako PaneId（数値）→ 器のセッション名。
    /// **ターゲット式を組む前の 1 段**で、scrollback（#972）と `resolve_tmux_target` が共有する
    fn backend_session_of(&self, id: u64) -> Option<String> {
        let info = self.pane_info.get(&id)?;
        info["tmux_session"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    /// tako PaneId（数値文字列）を tmux ターゲット（`session:0.0`）に解決する。
    /// 既に tmux ターゲット形式（`:` を含む）ならそのまま返す
    fn resolve_tmux_target(&self, pane_param: &str) -> Option<String> {
        if pane_param.contains(':') {
            return Some(pane_param.to_string());
        }
        let id: u64 = pane_param.parse().ok()?;
        let session = self.backend_session_of(id)?;
        Some(format!("{session}:0.0"))
    }
}

// --- WS broadcaster（M-5: 接続数分の tmux subprocess 乱立を解消。#281）---

/// ペインごとの共有 broadcaster。1 つの capture ループを共有し、複数 WS クライアントへ配信する。
/// subscriber はデバイス ID つきで登録し、revoke 時に該当デバイスの接続だけを
/// 即時切断できる（#283 受け入れ条件: revoke 即時反映）。
///
/// 購読ごとのキューは**上限つき**（`remote_ws_feed::FEED_QUEUE_CAP`。#3047）。送り出しが追いつかずに
/// 溢れた購読は差分を捨てて「init 待ち」になり、broadcaster が次の採取でその購読へだけ新しい init を送る。
/// init を 1 度でも配った後に来た購読も同じ「init 待ち」で始める（#3074）
struct PaneBroadcaster {
    subscribers: Vec<WsSubscriber>,
    /// init を 1 度でも配ったか（#3074）。配った後に来た購読は「init 待ち」で始め、次の採取の回に
    /// その購読へだけ新しい init を作る。まだ配っていなければ、来た購読は最初の init（か error）をそのまま受け取る
    init_made: bool,
    /// #3074 の A/B の旧アーム（修正前の形 = 最後に作った init を覚えて、後から来た購読へそのまま積む）
    legacy: bool,
    /// 旧アームだけが覚える最後の init。新しい形は init の本文を抱えない（常に None）
    legacy_last_init: Option<String>,
}

/// 購読 1 本（#3047）
struct WsSubscriber {
    device_id: String,
    /// PWA のタブごとの印（`/ws?client=`）。同じ端末・同じ印の購読が来たら、つなぎ直しとして前の購読を外す
    client: Option<String>,
    tx: crate::remote_ws_feed::FeedTx,
}

impl PaneBroadcaster {
    /// 今のプロセスの形（#3074 の A/B の門を引く）
    fn new() -> Self {
        Self::for_arm(crate::remote_ws_feed::issue3074_legacy())
    }

    /// 腕を指定して作る（#3074。`legacy` = 修正前の形）
    fn for_arm(legacy: bool) -> Self {
        Self {
            subscribers: Vec::new(),
            init_made: false,
            legacy,
            legacy_last_init: None,
        }
    }

    /// 新しい subscriber を登録し、受け取り口を返す。
    ///
    /// init を既に配った broadcaster（= 採取のループが回っている）へ来た購読は「init 待ち」で始める（#3074）。
    /// 最後に作った init は何十分も前でありうるので、それを渡すと最後の init より後に押し出された行が
    /// その購読の履歴から永久に抜け、ペインが静かな間は古い画面のままになる。ループは次の採取の回
    /// （`WS_POLL_INTERVAL` 以内）に履歴入りで 1 回だけ採り、ほかの購読への差分とこの購読への init を
    /// 同じ採取から組む（溢れた購読の resync と同じ。#3047）。まだ init を配っていなければ、最初の init
    /// （か error）をそのまま受け取る。A/B の旧アームは修正前の形 = 最後の init をそのまま積む。
    ///
    /// 同じ端末・同じ `client`（印なし同士を含む）の購読があれば、つなぎ直しとして**前の購読を外す**（#3047。
    /// 前の送り出しは受け取り口が閉じたのを見てすぐ抜け、接続を閉じる）。A/B の旧アームは外さない
    fn subscribe(
        &mut self,
        device_id: &str,
        client: Option<&str>,
        cfg: &crate::remote_ws_feed::FeedConfig,
    ) -> crate::remote_ws_feed::FeedRx {
        if !cfg.legacy {
            self.cancel_where(|s| s.device_id == device_id && s.client.as_deref() == client);
        }
        let (tx, rx) = crate::remote_ws_feed::feed(cfg);
        if self.legacy {
            if let Some(ref init) = self.legacy_last_init {
                tx.push_init(init);
            }
        } else if self.init_made {
            tx.await_init();
        }
        self.subscribers.push(WsSubscriber {
            device_id: device_id.to_string(),
            client: client.map(str::to_string),
            tx,
        });
        rx
    }

    /// 指定デバイスの subscriber を除去する（送り口の `cancel` で受け取り側が
    /// Disconnected を検知し、WS 転送スレッドが即座に接続を閉じる。積んであった画面は渡さない = #3047）
    fn drop_device(&mut self, device_id: &str) {
        self.cancel_where(|s| s.device_id == device_id);
    }

    /// 条件に合う購読を外す（#3047。送り口の `cancel` = 送り出しは積んであった分を待たずに抜ける）
    fn cancel_where(&mut self, mut gone: impl FnMut(&WsSubscriber) -> bool) {
        let (out, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.subscribers)
            .into_iter()
            .partition(|s| gone(s));
        self.subscribers = keep;
        for s in out {
            s.tx.cancel();
        }
    }

    /// 全 subscriber にメッセージを配信。切断済みの subscriber は除去する。
    /// init 待ち（溢れた・後から来た）の購読には差分を積まない（`FeedTx::push`）
    fn broadcast(&mut self, msg: &str) {
        self.subscribers
            .retain(|s| s.tx.push(msg) != crate::remote_ws_feed::Push::Closed);
    }

    /// init メッセージを全 subscriber に配信する（init 待ちの購読もここで戻る）
    fn broadcast_init(&mut self, msg: &str) {
        self.note_init(msg);
        self.subscribers
            .retain(|s| s.tx.push_init(msg) != crate::remote_ws_feed::Push::Closed);
    }

    /// init を待っている購読（溢れた購読 #3047・後から来た購読 #3074）があるか（broadcaster が新しい init を作るかを決める）
    fn needs_resync(&self) -> bool {
        self.subscribers.iter().any(|s| s.tx.awaiting_init())
    }

    /// init を配ったことを覚える（#3074。本文を覚えるのは旧アームだけ）
    fn note_init(&mut self, msg: &str) {
        self.init_made = true;
        if self.legacy {
            self.legacy_last_init = Some(msg.to_string());
        }
    }

    /// init を待っている購読（溢れた購読 #3047・後から来た購読 #3074）へだけ新しい init を積む。
    /// ほかの購読は差分のまま
    fn resync(&mut self, msg: &str) {
        self.note_init(msg);
        self.subscribers.retain(|s| {
            if s.tx.awaiting_init() {
                s.tx.push_init(msg) != crate::remote_ws_feed::Push::Closed
            } else {
                !s.tx.is_closed()
            }
        });
    }

    /// 生きている購読の数。送り出しが抜けて受け取り口を落とした購読は数えない
    /// （= 送り出しが抜けた時点で購読は外れる。次の配信で一覧からも消える）
    fn subscriber_count(&self) -> usize {
        self.subscribers
            .iter()
            .filter(|s| !s.tx.is_closed())
            .count()
    }
}

type BroadcasterMap = Arc<Mutex<HashMap<String, Arc<Mutex<PaneBroadcaster>>>>>;

/// broadcaster map を作成する
fn new_broadcaster_map() -> BroadcasterMap {
    Arc::new(Mutex::new(HashMap::new()))
}

/// 指定デバイスの WS 接続をすべて即時切断する（revoke の即時反映。#283）
fn disconnect_device_ws(map: &BroadcasterMap, device_id: &str) {
    let broadcasters: Vec<Arc<Mutex<PaneBroadcaster>>> =
        map.lock().unwrap().values().cloned().collect();
    for bc in broadcasters {
        bc.lock().unwrap().drop_device(device_id);
    }
}

/// 指定ペインの broadcaster を取得するか新規作成する。
/// 新規作成時は capture ループスレッドを起動する
fn get_or_create_broadcaster(
    map: &BroadcasterMap,
    pane: &str,
    device_id: &str,
    client: Option<&str>,
    tmux_socket: &str,
    shutdown: Arc<AtomicBool>,
    cfg: &crate::remote_ws_feed::FeedConfig,
) -> (Arc<Mutex<PaneBroadcaster>>, crate::remote_ws_feed::FeedRx) {
    let mut map_guard = map.lock().unwrap();
    let broadcaster = map_guard
        .entry(pane.to_string())
        .or_insert_with(|| {
            let bc = Arc::new(Mutex::new(PaneBroadcaster::new()));
            let bc_clone = bc.clone();
            let pane_id = pane.to_string();
            let socket = tmux_socket.to_string();
            let map_weak = Arc::downgrade(map);
            std::thread::Builder::new()
                .name(format!("ws-broadcast-{}", &pane_id))
                .spawn(move || {
                    let target = tako_core::tmux::exact_target(&pane_id);
                    let snapshot = |back: u64| ws_snapshot(&socket, &target, back);
                    broadcaster_loop(bc_clone, &pane_id, snapshot, shutdown, map_weak);
                })
                .ok();
            bc
        })
        .clone();
    let rx = broadcaster
        .lock()
        .unwrap()
        .subscribe(device_id, client, cfg);
    (broadcaster, rx)
}

/// broadcaster の capture ループ。subscriber が 0 になったら自動終了する。
///
/// `snapshot(history_back)` がペインの一貫スナップショットを採る（本番は `ws_snapshot` = tmux の
/// display-message + capture-pane。テストは偽のペインで同じループを回す = #3074）
fn broadcaster_loop(
    broadcaster: Arc<Mutex<PaneBroadcaster>>,
    pane: &str,
    mut snapshot: impl FnMut(u64) -> Result<PaneSnapshot, String>,
    shutdown: Arc<AtomicBool>,
    map_weak: std::sync::Weak<Mutex<HashMap<String, Arc<Mutex<PaneBroadcaster>>>>>,
) {
    let mut prev: Option<WsPrevState> = None;
    let mut last_sent = std::time::Instant::now();

    loop {
        if shutdown.load(Ordering::Relaxed) {
            break;
        }

        // subscriber が 0 なら終了して map からも削除
        {
            let guard = broadcaster.lock().unwrap();
            if guard.subscriber_count() == 0 && prev.is_some() {
                // 初回以降で subscriber がいなくなった
                drop(guard);
                if let Some(map) = map_weak.upgrade() {
                    map.lock().unwrap().remove(pane);
                }
                break;
            }
        }

        let snap = match snapshot(0) {
            Ok(s) => s,
            Err(e) => {
                let msg = json!({ "type": "error", "message": e }).to_string();
                broadcaster.lock().unwrap().broadcast(&msg);
                if let Some(map) = map_weak.upgrade() {
                    map.lock().unwrap().remove(pane);
                }
                break;
            }
        };

        let need_init = match &prev {
            None => true,
            Some(p) => {
                snap.history_size < p.history_size
                    || (snap.cols, snap.rows) != p.size
                    || snap.history_size - p.history_size > WS_INIT_HISTORY
            }
        };

        // init を待っている購読（溢れた購読 #3047・後から来た購読 #3074）がいれば、この回は履歴入りで 1 回だけ
        // 採り、ほかの購読への差分とその購読への init を**同じ採取から**組む（採取が 2 回だと、間に流れた行が
        // その購読の履歴で重なるか抜ける）
        let resync = !need_init && broadcaster.lock().unwrap().needs_resync();
        let mut resync_init: Option<String> = None;

        let msg = if need_init {
            match snapshot(WS_INIT_HISTORY) {
                Ok(full) => {
                    let payload = ws_init_payload(&full);
                    prev = Some(WsPrevState {
                        history_size: full.history_size,
                        size: (full.cols, full.rows),
                        screen_hash: full.screen_hash(),
                    });
                    Some(payload)
                }
                Err(e) => {
                    let msg = json!({ "type": "error", "message": e }).to_string();
                    broadcaster.lock().unwrap().broadcast(&msg);
                    if let Some(map) = map_weak.upgrade() {
                        map.lock().unwrap().remove(pane);
                    }
                    break;
                }
            }
        } else if resync {
            match snapshot(WS_INIT_HISTORY) {
                Ok(full) => {
                    let p = prev.as_mut().unwrap();
                    let need = full.history_size.saturating_sub(p.history_size) as usize;
                    if full.history_size < p.history_size
                        || need > full.history_lines
                        || need as u64 > WS_INIT_HISTORY
                        || (full.cols, full.rows) != p.size
                    {
                        // 差分で追えない = 次の回で全員へ init（init を待っている購読もそこで戻る）
                        prev = None;
                        None
                    } else {
                        resync_init = Some(ws_init_payload(&full));
                        let hash = full.screen_hash();
                        let update = (need > 0 || hash != p.screen_hash)
                            .then(|| ws_pushed_update_payload(&full, need));
                        p.history_size = full.history_size;
                        p.screen_hash = hash;
                        update
                    }
                }
                Err(e) => {
                    let msg = json!({ "type": "error", "message": e }).to_string();
                    broadcaster.lock().unwrap().broadcast(&msg);
                    if let Some(map) = map_weak.upgrade() {
                        map.lock().unwrap().remove(pane);
                    }
                    break;
                }
            }
        } else {
            let p = prev.as_mut().unwrap();
            let delta = snap.history_size - p.history_size;
            if delta > 0 {
                match snapshot(delta + WS_PUSH_MARGIN) {
                    Ok(full) => {
                        let need = full.history_size.saturating_sub(p.history_size) as usize;
                        if full.history_size < p.history_size
                            || need > full.history_lines
                            || need as u64 > WS_INIT_HISTORY
                        {
                            prev = None;
                            None
                        } else {
                            let payload = ws_pushed_update_payload(&full, need);
                            p.history_size = full.history_size;
                            p.screen_hash = full.screen_hash();
                            Some(payload)
                        }
                    }
                    Err(e) => {
                        let msg = json!({ "type": "error", "message": e }).to_string();
                        broadcaster.lock().unwrap().broadcast(&msg);
                        if let Some(map) = map_weak.upgrade() {
                            map.lock().unwrap().remove(pane);
                        }
                        break;
                    }
                }
            } else {
                let hash = snap.screen_hash();
                if hash != p.screen_hash {
                    p.screen_hash = hash;
                    Some(
                        json!({
                            "type": "update",
                            "pushed": [],
                            "screen": snap.screen(),
                            "cursor": { "x": snap.cursor_x, "y": snap.cursor_y },
                        })
                        .to_string(),
                    )
                } else {
                    None
                }
            }
        };

        if let Some(payload) = msg {
            if need_init {
                broadcaster.lock().unwrap().broadcast_init(&payload);
            } else {
                broadcaster.lock().unwrap().broadcast(&payload);
            }
            last_sent = std::time::Instant::now();
        } else if last_sent.elapsed() >= WS_KEEPALIVE {
            let keepalive = json!({ "type": "keepalive" }).to_string();
            broadcaster.lock().unwrap().broadcast(&keepalive);
            last_sent = std::time::Instant::now();
        }
        // init を待っている購読へだけ新しい init（ほかの購読は上の差分のまま。#3047 / #3074）
        if let Some(init) = resync_init {
            broadcaster.lock().unwrap().resync(&init);
        }
        std::thread::sleep(WS_POLL_INTERVAL);
    }
}

/// init の本文（履歴 + 現画面 + カーソル + 大きさ）
fn ws_init_payload(full: &PaneSnapshot) -> String {
    json!({
        "type": "init",
        "history": full.history(),
        "screen": full.screen(),
        "cursor": { "x": full.cursor_x, "y": full.cursor_y },
        "size": { "cols": full.cols, "rows": full.rows },
    })
    .to_string()
}

/// 押し出し行つきの update の本文（`need` 行 = 前回から履歴へ押し出された行）
fn ws_pushed_update_payload(full: &PaneSnapshot, need: usize) -> String {
    json!({
        "type": "update",
        "pushed": full.lines[full.history_lines - need..full.history_lines],
        "screen": full.screen(),
        "cursor": { "x": full.cursor_x, "y": full.cursor_y },
    })
    .to_string()
}

/// Tailscale setup の不足項目を列挙した起動拒否エラーを組み立てる。
/// `tako remote start` の誘導文言（Issue #282: 黙って失敗させない）。文は親の表示言語で組む（#2365 の続き）
fn setup_incomplete_error(status: &crate::tailscale::SetupStatus) -> io::Error {
    serve_refused(ServeRefusal::TailscaleSetupIncomplete {
        missing: status.missing.clone(),
    })
}

/// 子の起動前の断りを `io::Error` に包む（`run_daemon` の `?` をそのまま通し、CLI の
/// [`serve_failure_text`] が中から型を取り出す）
fn serve_refused(refusal: ServeRefusal) -> io::Error {
    io::Error::other(refusal)
}

/// 器の門（`remote_backend_gate::check_current`。#2771）の断りを起動の前の断りへ移す（親が表示言語で文にする）
fn gate_refused(refusal: crate::RemoteRefusal) -> io::Error {
    match refusal {
        crate::RemoteRefusal::DaemonNoScreenCapture { container, label } => {
            serve_refused(ServeRefusal::NoScreenCapture {
                container: container.to_string(),
                label: label.to_string(),
            })
        }
        // 門はこの種別しか返さない。増えたら型へ足すまでは従来どおり子の表示言語の文で渡す
        other => io::Error::other(other.to_string()),
    }
}

/// 親（[`spawn_daemon`]）が子へ「起動の前の断りを型で渡して」と頼む env（#2365 の続き）。値は `json`。
/// 旧版の親は付けないので、そのとき子は従来どおりの文を書く（[`serve_failure_text`]）
pub const SERVE_REFUSAL_ENV: &str = "TAKO_REMOTE_SERVE_REFUSAL";

/// 子が断りを渡す行の印（CLI の `main` が前に `error: ` を付ける）
const SERVE_REFUSAL_MARK: &str = "tako-remote-serve-refusal: ";

/// `tako remote serve`（[`run_daemon`]）が失敗したときに stderr へ書く文（CLI の `main` が前に `error: ` を付ける）。
///
/// 起動の前の断り（[`ServeRefusal`]）は、親が [`SERVE_REFUSAL_ENV`] で頼んだときだけ印つきの JSON 1 行
/// （型 `refusal` と日本語の文 `ja`）で渡し、親が型へ戻して自分の表示言語で文にする（自動復帰の記録は
/// 日本語にしたいので、子の表示言語の文では渡さない）。頼まれていない（手で叩いた・旧版の親）ときと、
/// それ以外の失敗（bind・tailscale の CLI ほか）は従来どおりの文
pub fn serve_failure_text(e: &io::Error) -> String {
    let Some(refusal) = e
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ServeRefusal>())
    else {
        return e.to_string();
    };
    let ja = refusal.text_in(tako_core::i18n::Lang::Ja);
    if std::env::var(SERVE_REFUSAL_ENV).is_ok_and(|v| v == "json") {
        let envelope = json!({ "refusal": refusal, "ja": ja });
        return format!("{SERVE_REFUSAL_MARK}{envelope}");
    }
    // 頼まれていない子は種別ごとに従来の文: 器の門（#2771）は門の型を子の表示言語で文にしていたのでそのまま、
    // それ以外は #2365 より前の日本語の固定文
    match refusal {
        ServeRefusal::NoScreenCapture { .. } => refusal.to_string(),
        _ => ja,
    }
}

/// 子の stderr から、起動の前の断りの印つきの 1 行（[`serve_failure_text`]）を拾って型へ戻す。
/// 型へ戻せない（親の知らない種別 = 親より新しい子）ときは同じ行の日本語の文を手を加えずに載せる
fn serve_refusal_in(stderr: &str) -> Option<crate::RemoteRefusal> {
    let line = stderr.lines().rev().find_map(|line| {
        let line = line.trim();
        line.strip_prefix("error: ")
            .unwrap_or(line)
            .strip_prefix(SERVE_REFUSAL_MARK)
    })?;
    let envelope: Value = serde_json::from_str(line).ok()?;
    match serde_json::from_value::<ServeRefusal>(envelope["refusal"].clone()) {
        Ok(refusal) => Some(crate::RemoteRefusal::DaemonServeRefused(refusal)),
        Err(_) => envelope["ja"]
            .as_str()
            .map(|ja| crate::RemoteRefusal::DaemonExitedWithMessage(ja.to_string())),
    }
}

/// Tailscale の setup 状態を検証し、serve を設定して固定 ts.net URL を返す。
/// 返り値: (tailscale CLI パス, 固定 URL)。
/// 既存の serve 設定が tako 管理形式（HTTPS:443 の "/" 単純プロキシ）で自 socket を
/// 向いている場合は再利用し、それ以外の設定は上書きせず拒否する。
/// 旧 TCP 形式（`http://127.0.0.1:*`）は tako の残骸と判定して自動移行する。
///
/// #2793: serve を読んだ後・張る前にガード（`owned`）へ「張った serve」を持たせる。ここから先の `run_daemon` の
/// どの出口で断っても、自分の到達先を向いている設定はガードが外す。返す handle はガードと共有する
/// （稼働中の自己検査が相手を張り替えたら、外すときも同じ相手へ話す）
fn establish_tailscale_serve(
    endpoint: &local_endpoint::Endpoint,
    owned: &mut OwnedDaemonFiles,
) -> io::Result<(Arc<Mutex<crate::tailscale::ServeHandle>>, String)> {
    // #2619: daemon の中の最後の守り（`tako remote serve` を直に起こした隔離の砂場）。
    // 起動の入口 `spawn_daemon` が先に断るので、ここで断るのは入口を通らない起動だけ
    crate::remote_isolated_serve::check()
        .map_err(|_| serve_refused(ServeRefusal::IsolatedServe))?;
    let status = crate::tailscale::setup_status();
    if !status.ready() {
        return Err(setup_incomplete_error(&status));
    }
    let cli = status
        .cli_path
        .clone()
        .ok_or_else(|| serve_refused(ServeRefusal::TailscaleCliUnresolved))?;
    let base_url = status
        .ts_net_url()
        .ok_or_else(|| serve_refused(ServeRefusal::TsNetUrlUnresolved))?;

    // どのノードで公開するかは #1038 の選択のまま。ここで**その相手を固定する**
    // （#1049: 既定探索は tailscaled 側の都合で応答するノードが変わるので、
    //  同じノードへ `--socket` で名指せるならそちらへ寄せる）
    let handle = serve_handle_for(&host_of(&base_url), &cli, status.dns_name.clone());
    let socket = handle.socket_arg().map(str::to_string);
    let socket = socket.as_deref();

    let our_target = proxy_target_for(endpoint);
    let state = crate::tailscale::serve_state_on(&cli, socket).map_err(io::Error::other)?;
    // #2793: 張る（張り替える・前回の同じ到達先を使う）前に持たせる。tako 管理外の設定で断る出口でも
    // ガードは外さない（自分の到達先を向いていないので `serve_stop_if_ours_on` が何もしない）
    let shared = Arc::new(Mutex::new(handle.clone()));
    owned.hold_serve(shared.clone(), our_target.clone());
    match state {
        crate::tailscale::ServeState::NotConfigured => {
            crate::tailscale::serve_start_target_on(&cli, socket, &our_target)
                .map_err(io::Error::other)?;
            audit_serve(
                "serve_set",
                serde_json::json!({ "target": our_target, "handle": handle.describe() }),
            );
        }
        crate::tailscale::ServeState::Proxy(target) if target == our_target => {
            // 前回の設定が残っている（強制終了等）。同じ到達先なのでそのまま再利用する
        }
        crate::tailscale::ServeState::Proxy(ref target)
            if crate::tailscale::is_reclaimable_target(target, Some(&our_target)) =>
        {
            // tako 形状の残骸（旧 UDS / 前回のポート）→ 今回の到達先へ張り替える
            eprintln!(
                "以前の tako の serve 設定を検出しました（{target}）。{our_target} へ張り替えます…"
            );
            crate::tailscale::serve_stop_on(&cli, socket).map_err(io::Error::other)?;
            crate::tailscale::serve_start_target_on(&cli, socket, &our_target)
                .map_err(io::Error::other)?;
            audit_serve(
                "serve_set",
                serde_json::json!({
                    "target": our_target,
                    "replaced": target,
                    "handle": handle.describe(),
                }),
            );
        }
        crate::tailscale::ServeState::Proxy(target) => {
            return Err(serve_refused(ServeRefusal::ServeOccupied { target }));
        }
        crate::tailscale::ServeState::Other => {
            return Err(serve_refused(ServeRefusal::ServeForeign));
        }
    }
    Ok((shared, base_url))
}

/// `https://<host>` から host 部分を取り出す
fn host_of(base_url: &str) -> String {
    base_url
        .trim_end_matches('/')
        .strip_prefix("https://")
        .unwrap_or(base_url)
        .to_string()
}

/// 公開したノードへ話しかける handle を解決する（#1049）。
/// 解決できないときは**従来どおり選択中の系統**へ落として先へ進む
/// （固定できないだけで、これまでと同じ動きになる = 悪化させない）
fn serve_handle_for(host: &str, cli: &str, node: Option<String>) -> crate::tailscale::ServeHandle {
    let fallback = || {
        let selected = crate::tailscale::selected_variant();
        crate::tailscale::ServeHandle {
            cli: cli.to_string(),
            socket: selected.socket_arg().map(str::to_string),
            variant_key: selected.key(),
            node: node.clone(),
        }
    };
    if crate::remote_serve::legacy_mode() {
        return fallback();
    }
    crate::tailscale::resolve_serve_handle(Some(host)).unwrap_or_else(|e| {
        eprintln!("serve の相手を固定できませんでした（{}）", e.describe());
        fallback()
    })
}

/// serve 越しの自己疎通の結果（#1038: 「running を名乗るのに見れない」を無くす）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServeReachability {
    /// serve が backend へ到達できた（認証で 401 / 403 が返るのは正常）
    Reachable(u16),
    /// serve は backend へ届いたが、接続元検証（#841）が serve の中継を断った（#2786）。
    /// スマホからの要求も全部 403 になる。中身は daemon が 403 の本文に添えた理由。
    /// **起動は止めない**（中継元を認めるかは環境の側で直す。理由は start / status で言う）
    PeerRejected(local_endpoint::PeerReject),
    /// serve は動いているが backend を dial できない（502）。
    /// tailscaled が待ち受け先へ接続できていない = tako 側の設定ミスか
    /// tailscaled の制約（サンドボックス版は unix socket を dial できない）
    BackendUnreachable,
    /// 疎通そのものを確かめられなかった（DNS・ネットワーク・タイムアウト）
    Unknown(String),
}

/// 自己疎通の判定（テスト可能な純関数）。**502 だけを「backend へ届いていない」と断定する**。
/// 401 / 403 / 404 は「serve は backend へ届いている」証拠なので正常扱いにする
pub fn classify_self_check(result: Result<u16, String>) -> ServeReachability {
    match result {
        Ok(502) => ServeReachability::BackendUnreachable,
        Ok(code) => ServeReachability::Reachable(code),
        Err(e) => ServeReachability::Unknown(e),
    }
}

/// 自己疎通の判定に 403 の本文も使う形（テスト可能な純関数。#2786）。
///
/// 403 の本文が接続元検証の断り（`kind` = `peer_unverified` と理由コード）なら
/// [`ServeReachability::PeerRejected`]。理由の無い 403・JSON でない本文・それ以外のステータスは
/// [`classify_self_check`] と同じ答え（401 / 403 / 404 は到達・502 は未到達）
pub fn classify_self_check_reply(result: Result<(u16, String), String>) -> ServeReachability {
    if let Ok((403, body)) = &result {
        if let Some(reject) = crate::remote_self_check::peer_reject_of_body(body) {
            return ServeReachability::PeerRejected(reject);
        }
    }
    classify_self_check(result.map(|(code, _)| code))
}

/// 自己疎通が読む 403 の本文の上限（daemon の断りの本文は 1 行の JSON）
const SELF_CHECK_BODY_LIMIT: u64 = 16 * 1024;

/// 自己疎通が GET する先（#1038）。普段は serve の公開 URL（ts.net）で、検証用の注入
/// （`remote_self_check::INJECT_ENV` = `direct`。#2786）のときだけ daemon のループバックの待ち受けへ直に打ち、
/// serve と同じ転送ヘッダを付ける
struct SelfCheckTarget {
    url: String,
    /// (`X-Forwarded-For`, `X-Forwarded-Host`)。直に打つときだけ
    forwarded: Option<(String, String)>,
}

impl SelfCheckTarget {
    fn for_daemon(
        base_url: &str,
        endpoint: &local_endpoint::Endpoint,
        expected_host: &str,
    ) -> Self {
        if let local_endpoint::Endpoint::Loopback(port) = endpoint {
            if crate::remote_self_check::inject_direct() {
                return Self {
                    url: format!("http://127.0.0.1:{port}/api/health"),
                    // tailnet の CGNAT 帯の見本（実在のノードである必要は無い = 接続元検証で先に断られる）
                    forwarded: Some(("100.64.0.1".to_string(), expected_host.to_string())),
                };
            }
        }
        Self {
            url: format!("{}/api/health", base_url.trim_end_matches('/')),
            forwarded: None,
        }
    }
}

/// 自己疎通を測れなかったときの補足（純関数）。**起動は止めない**ので、
/// 「何が測れなかったのか」だけを 1 行で添える。DNS が引けないのはこの Mac の
/// 名前解決の問題で、スマホ側は Tailscale の DNS を使うため到達できることが多い
pub fn unknown_self_check_note(reason: &str) -> String {
    if reason.contains("lookup address") || reason.contains("dns") || reason.contains("DNS") {
        "この Mac から ts.net 名を解決できなかったため疎通は未確認\
         （MagicDNS がこの端末に適用されていない可能性。スマホ側は Tailscale の DNS を\
         使うので到達できることが多い）。\
         確かめるには `tailscale status` の DNS 設定を見る"
            .to_string()
    } else {
        "疎通を確認できなかったが、502（中継先へ届かない）ではないため起動は続行した".to_string()
    }
}

/// backend へ届かなかったときの「理由 + 次の一手」（文は [`ServeRefusal::BackendUnreachable`] の日英の腕）。
/// UDS を選んでいるときは、サンドボックス版 tailscaled の制約を名指しで説明する
pub fn unreachable_refusal(endpoint: &local_endpoint::Endpoint, target: &str) -> ServeRefusal {
    ServeRefusal::BackendUnreachable {
        target: target.to_string(),
        port: match endpoint {
            local_endpoint::Endpoint::Unix(_) => None,
            local_endpoint::Endpoint::Loopback(port) => Some(*port),
        },
    }
}

/// ts.net URL へ 1 回だけ HTTP GET し、serve が backend へ到達できているかを見る。
/// 認証は通らなくてよい（401 でも「届いている」証拠になる）ので資格情報は送らない。
/// 403 だけは本文も読み、接続元検証の断りを到達と数えない（#2786。A/B `TAKO_2786_LEGACY=1` は修正前の分類）
fn probe_serve(target: &SelfCheckTarget, timeout: std::time::Duration) -> ServeReachability {
    if env_on(INJECT_UNREACHABLE_ENV) {
        // 故障注入: サンドボックス版 tailscaled に当たった状況を決定的に再現する
        return ServeReachability::BackendUnreachable;
    }
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .build()
        .new_agent();
    let mut request = agent
        .get(&target.url)
        .header("User-Agent", "tako-remote-selfcheck");
    if let Some((forwarded_for, forwarded_host)) = &target.forwarded {
        request = request
            .header("X-Forwarded-For", forwarded_for)
            .header("X-Forwarded-Host", forwarded_host);
    }
    let result = request
        .call()
        .map(|mut r| {
            let code = r.status().as_u16();
            // 本文を読めなくても状態コードの判定は変えない（理由の無い 403 = 到達）
            let body = if code == 403 {
                r.body_mut()
                    .with_config()
                    .limit(SELF_CHECK_BODY_LIMIT)
                    .read_to_string()
                    .unwrap_or_default()
            } else {
                String::new()
            };
            (code, body)
        })
        .map_err(|e| e.to_string());
    if crate::remote_self_check::legacy_mode() {
        return classify_self_check(result.map(|(code, _)| code));
    }
    classify_self_check_reply(result)
}

// --- HTTP 受信ループの並列化（#1403）---------------------------------------

/// 受信ワーカーの既定本数。
///
/// 遅い 1 本（`/api/files` の SSH 先 = daemon → app の IPC read timeout 10 秒 /
/// `/api/v2/panes` の tmux 5 秒 / 層① の `tailscale whois`）が
/// `/api/health` や `/ws` のアップグレードを塞がないだけの本数があればよく、
/// 相手（app / tmux / tailscaled）が直列なので増やしても伸びない。
/// PWA の同時ポーリング（画面 + 一覧 + health）に 1 本の余りを足した値
const DEFAULT_HTTP_WORKERS: usize = 4;

/// 受信ワーカーの上限。これ以上はスレッドが増えるだけで捌ける量は変わらない
const MAX_HTTP_WORKERS: usize = 32;

/// 受信ワーカー数を決める（#1403）。
///
/// - `TAKO_REMOTE_HTTP_WORKERS=<n>`: 1..=[`MAX_HTTP_WORKERS`] に丸めて採用する
///   （解釈できない値は既定へ倒す = 起動を拒否しない）
/// - `TAKO_1403_LEGACY=1`: **1 本**（= #1403 以前の直列ループと等価）。A/B 用
fn http_worker_count() -> usize {
    if env_on("TAKO_1403_LEGACY") {
        // A/B の旧アーム（= #1403 以前の直列受信）。`LEGACY_ARM` マーカーは付けない:
        // あれは `test_timing_watchdog` が**実時間アサートを除外する**ための仕組みで、
        // ここには実時間の比較が無い（付けると同番犬の「アームは 1 つ」が崩れる）
        return 1;
    }
    match std::env::var("TAKO_REMOTE_HTTP_WORKERS") {
        Ok(v) => match v.trim().parse::<usize>() {
            Ok(n) if n >= 1 => n.min(MAX_HTTP_WORKERS),
            _ => DEFAULT_HTTP_WORKERS,
        },
        Err(_) => DEFAULT_HTTP_WORKERS,
    }
}

/// HTTP 受信ループが返った理由（#3060）
#[derive(Debug, Clone, PartialEq, Eq)]
enum ServeExit {
    /// `shutdown` が立った（SIGTERM / SIGINT = `tako remote stop`・入れ替え）
    Shutdown,
    /// 待ち受けを諦めた（張り直しても accept の誤りが続いた等。理由つき）
    AcceptFailed(crate::remote_accept::GaveUp),
}

/// HTTP 受信ループ（#1403）。`workers` 本のスレッドが**同じ待ち受けの監督
/// （[`crate::remote_accept::AcceptSupervisor`]）から要求を受ける**ので、遅い 1 本が他のリクエストを塞がない。
///
/// `tiny_http` の `Server` は `Sync` で、複数スレッドからの `recv` / `recv_timeout` を
/// 想定している（crate の doc が `Arc<Server>` + 4 スレッドの形をそのまま載せている）。
///
/// **不変条件**:
///
/// - **合流を忘れられない形にする**。[`std::thread::scope`] を使うので、
///   `shutdown` が立って全ワーカーが抜けるまでこの関数は返らない。返った時点で
///   ワーカーは 1 本も残っていない（後始末の `serve_stop_if_ours_on` /
///   `cleanup_state_files` が走る前に、リクエストを捌く側は全部畳まれている）
/// - **1 本の panic で daemon を落とさない**。`dispatch` は `catch_unwind` の下で
///   呼ぶ。直列ループだった頃は panic が `run_daemon` まで抜けて daemon ごと死んだので、
///   これは並列化に伴う後退ではなく改善。握り潰さずに `on_panic` へ渡す
///   （daemon は監査ログへ落とす。**stdout / stderr へは書かない** =
///   `.agent/plans/tako-remote-plan.md` §10）
/// - **accept の誤り 1 回では降りない**（#3060）。tiny_http の受け入れのスレッドは誤りを 1 回受けると
///   止まるので、監督が同じソケットで待ち受けを張り直す。降りるのは監督が諦めたとき（[`ServeExit::AcceptFailed`]）
///   だけで、そのときは**全員で降りる**（1 本だけ抜けて残りが回り続けると「終了したのに終了しない」状態になる）
///
/// daemon → app の IPC を同時に使わないことは、この関数ではなく
/// [`with_app_ipc`] の 1 実装が担保する（そちらの不変条件を参照）
fn serve_http_requests<D, P>(
    server: &crate::remote_accept::AcceptSupervisor,
    shutdown: &AtomicBool,
    workers: usize,
    dispatch: D,
    on_panic: P,
) -> ServeExit
where
    D: Fn(tiny_http::Request) + Sync,
    P: Fn(usize, String) + Sync,
{
    use crate::remote_accept::Next;
    let workers = workers.clamp(1, MAX_HTTP_WORKERS);
    // 監督が待ち受けを諦めたことを全ワーカーへ伝える
    let fatal = AtomicBool::new(false);
    let dispatch = &dispatch;
    let on_panic = &on_panic;
    let fatal = &fatal;
    // ワーカー 1 本ぶんの受信ループ（spawn できなかったときは呼び出し元スレッドで回す）
    let worker = move |index: usize| {
        while !shutdown.load(Ordering::Relaxed) && !fatal.load(Ordering::Relaxed) {
            match server.next(std::time::Duration::from_millis(200)) {
                Next::Request(request) => {
                    let guarded = std::panic::AssertUnwindSafe(|| dispatch(request));
                    if let Err(payload) = std::panic::catch_unwind(guarded) {
                        on_panic(index, describe_panic(payload.as_ref()));
                    }
                }
                Next::Idle => {}
                Next::Fatal => {
                    fatal.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }
    };
    std::thread::scope(|scope| {
        let mut spawned = 0usize;
        for index in 0..workers {
            let builder = std::thread::Builder::new().name(format!("remote-http-{index}"));
            if builder.spawn_scoped(scope, move || worker(index)).is_err() {
                // スレッドを立てられない = 資源が尽きている。立った本数で回す
                break;
            }
            spawned += 1;
        }
        if spawned == 0 {
            // 1 本も立たなかったら**呼び出し元スレッドで**回す。
            // ここで諦めると daemon が「起動しているのに何も答えない」形で黙って死ぬ
            worker(0);
        }
    });
    // 止めるように言われたのなら、その間に監督が諦めていても理由は「止めた」
    if shutdown.load(Ordering::Relaxed) {
        return ServeExit::Shutdown;
    }
    server
        .gave_up()
        .map_or(ServeExit::Shutdown, ServeExit::AcceptFailed)
}

/// `catch_unwind` が返すペイロードを 1 行の文字列にする（監査ログ用）
fn describe_panic(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "不明な panic".to_string()
    }
}

// --- 起こした側の env（#2582）--------------------------------------------------
// ペインの中から CLI（`tako remote start`）で起こした daemon は CLI の env を丸ごと受け継ぎ、ペインの
// 識別（`TAKO_PANE_ID`）・起こした GUI への接続・claude のセッションの印・`GIT_EDITOR=true` を持ったまま
// 常駐していた（`ps eww` と資源の走査はそのペインのプロセスとして数え、daemon が起こす子へも素通し）。
// GUI（#2570）と同じ正本 `tako_core::host_env::STRIP` で外し、起こし直しの要否も同じ判断で決める。
// GUI の自動復帰で起きた daemon は GUI が外した後の env を受け継ぐので、外すものが無く何もしない

/// daemon を起こす引数（[`spawn_daemon`] が渡す形の正本。CLI の `main` の門 [`is_serve_invocation`] も
/// これで見分ける = 食い違うと外さない daemon ができる）
pub const SERVE_ARGS: [&str; 2] = ["remote", "serve"];

/// この起動は daemon（`tako remote serve`）か（`args` は argv[0] を除いたもの）。
/// `--help` などが付いたものは daemon ではない（clap が答えて終わる）
pub fn is_serve_invocation(args: impl IntoIterator<Item = std::ffi::OsString>) -> bool {
    let args: Vec<_> = args.into_iter().collect();
    args.len() == SERVE_ARGS.len() && args.iter().zip(SERVE_ARGS).all(|(a, b)| a == b)
}

/// 起動の最初に外した結果と、起こし直せなかったときの理由（[`run_daemon`] が audit.log へ名前だけ残す）
static STARTUP_ENV: OnceLock<(tako_core::host_env::Applied, Option<String>)> = OnceLock::new();

/// daemon の起動の最初に、ペインの中でだけ意味を持つ env を外す（#2582）。
///
/// **CLI の `main` がスレッドを起こす前に、daemon の起動（[`is_serve_invocation`]）のときだけ呼ぶ**
/// （普段の CLI は呼んだペインの `TAKO_PANE_ID` / `TAKO_SOCKET` を使うので外さない）。unix は外した env の
/// まま自分を exec し直す（同じ pid・argv = PID ファイルと正体の確かめ #2518 / #2533 はそのまま）。
/// A/B は `TAKO_2582_LEGACY=1`（GUI から受け継いだ `TAKO_2570_LEGACY` も同じ）
pub fn strip_inherited_env_at_startup() {
    use tako_core::host_env;
    let applied =
        host_env::apply_at_startup_for(&[host_env::DAEMON_LEGACY_ENV, host_env::LEGACY_ENV]);
    let exec_error = host_env::reexec_if_stripped(&applied).map(|e| e.to_string());
    let _ = STARTUP_ENV.set((applied, exec_error));
}

/// [`strip_inherited_env_at_startup`] の結果を audit.log へ残す（外すものが無ければ書かない）
fn audit_startup_env() {
    if let Some((applied, exec_error)) = STARTUP_ENV.get() {
        if let Some(extra) = startup_env_record(applied, exec_error.as_deref()) {
            audit_serve("daemon_startup_env", extra);
        }
    }
}

/// audit.log の `daemon_startup_env` の中身（純関数。**名前だけ**で値は載せない = トークンを含む）。
///
/// `action`: `exec`（外して起こし直した）/ `in_process`（外したが起こし直していない = Windows か exec の
/// 失敗）/ `legacy`（A/B で外していない）。何もしていなければ None（GUI の自動復帰の daemon = 修正前と同じ）
fn startup_env_record(
    applied: &tako_core::host_env::Applied,
    exec_error: Option<&str>,
) -> Option<Value> {
    let (action, pane, names) = if let Some(carried) = &applied.reexeced {
        ("exec", carried.from_pane.as_deref(), carried.names.clone())
    } else if applied.plan.is_empty() {
        return None;
    } else {
        let names = applied.names().iter().map(|n| n.to_string()).collect();
        let action = if applied.legacy {
            "legacy"
        } else {
            "in_process"
        };
        (action, applied.from_pane.as_deref(), names)
    };
    Some(json!({
        "action": action,
        "pane": pane.and_then(|p| p.trim().parse::<u64>().ok()),
        "names": names,
        "exec_error": exec_error,
    }))
}

/// A/B の env（#2781）: 立っていれば daemon が断った出口で自分の起動の痕跡を回収しない（修正前）
pub const OWNED_FILES_LEGACY_ENV: &str = "TAKO_2781_LEGACY";

/// A/B の env（#2793）: 立っていれば daemon が serve を張った後に断った出口（ガードの Drop）で、張った serve を
/// 外さない（修正前）。修正前から明示で外していた出口（URL の書き出しの失敗・自己疎通の 502）と正常な終了は、
/// この env でも外す（修正前と同じ）
pub const OWNED_SERVE_LEGACY_ENV: &str = "TAKO_2793_LEGACY";

/// 故障注入（#2793）: serve を張った後の断りの出口を踏む。値は `token`（張った直後の最初の出口 = 管理トークンの
/// 生成）/ `self-check`（自己疎通スレッドの起動）。**検証プロセス**（`TAKO_ISOLATED` 等。
/// `tako_core::paths::is_verification_process`）でだけ読む = 本番の daemon は env があっても断らない
pub const INJECT_AFTER_SERVE_ENV: &str = "TAKO_2793_INJECT";

/// [`INJECT_AFTER_SERVE_ENV`] が `point` を指していれば、その位置の出口で断る（#2793。検証プロセスだけ）
fn inject_after_serve(point: &str) -> io::Result<()> {
    if tako_core::paths::is_verification_process()
        && std::env::var(INJECT_AFTER_SERVE_ENV).is_ok_and(|v| v == point)
    {
        return Err(io::Error::other(format!(
            "注入（#2793 の {INJECT_AFTER_SERVE_ENV}={point}）で断った"
        )));
    }
    Ok(())
}

/// ガードが持つ「張った serve」（#2793）
struct HeldServe {
    /// 話しかける相手。稼働中の自己検査（#1049）が相手を張り替えたら同じ共有の handle に反映されるので、
    /// 外すときも張った相手（いまの相手）へ話す
    handle: Arc<Mutex<crate::tailscale::ServeHandle>>,
    /// 自分の到達先（`proxy_target_for`）。serve がこれを向いているときだけ外す
    target: String,
}

/// daemon が自分で書いた起動の痕跡を、`run_daemon` のどの出口でも回収するガード（#2781）。
///
/// `run_daemon` は待ち受けを開いた**後**にも断る出口を持つ（Tailscale の検証・serve の設定・デバイス
/// レジストリ・PID / トークンの書き出し・スレッドの起動）。出口ごとに後片付けを書く形では出口を増やすたびに
/// 抜けが出る（#2781 の前は Tailscale の不足で断るたびに port ファイルが残り、次の start が毎回「stale な
/// 待ち受け」を言い、そのポートを別のプロセスが取っていれば起動ごと断っていた）。そこで待ち受けを開いた直後に
/// このガードを置き、Drop で回収する（Err の早期 return でも panic の巻き戻しでも走る）。
///
/// 消すのは**自分が書いたままの**ファイルだけ（後から別の daemon が書き直したものは消さない）:
/// - 書いたファイル（port / PID / トークン / URL）は [`OwnedDaemonFiles::write_secret`] を通して書き、
///   中身がそのときのままなら消す。port は待ち受けを持っている間は同じポートを他のプロセスが開けないので、
///   中身の一致で自分のものと言える（ガードを待ち受けより後に宣言する = 先に drop する）
/// - 中身が動く記録（serve の自己検査 `tako-remote.serve`・接続元検証 `tako-remote.peer`）は、
///   PID ファイルが自分のままだったときだけ消す（書くのは PID ファイルを書いた daemon だけ）
///
/// UDS の socket（`TAKO_REMOTE_ENDPOINT=unix`）は待ち受け（tiny_http の `Server`）の Drop が消すので
/// ここでは持たない。起こしている途中の印（`tako-remote.starting`。#2608）は書き手が親の `spawn_daemon`
/// なので触らない。外す条件は持たせない: 正常な終了も `cleanup_state_files()` の後にここを通るが、
/// 消す相手が残っていないので何もしない（#840 の `EndpointFileGuard` と同じ考え = 出口を増やしても漏れない）。
/// A/B（`TAKO_2781_LEGACY=1`）は何も消さない = 修正前
///
/// **張った serve も持つ**（#2793）: serve を張った後の出口（管理トークンの生成・デバイスレジストリの破損・
/// PID / トークンの書き出し・スレッドの起動）で断ると、serve の設定（HTTPS:443 → `http://127.0.0.1:<ポート>`）が
/// 誰も待ち受けていないループバックのポートを向いたまま残り、そのポートを別のローカルのプロセスが取れば tailnet の
/// HTTPS がそこへ届いた（`.agent/threat-model-remote.md` の緩和は「毎回エフェメラルなポート」に頼っている）。
/// `establish_tailscale_serve` が serve を読んだ後・張る**前に** [`OwnedDaemonFiles::hold_serve`] で持たせ、
/// Drop で [`OwnedDaemonFiles::release_serve`] を通す。外すのは serve が**自分の到達先を向いているとき**だけ
/// （`serve_stop_if_ours_on`。別の daemon が張り直したもの・利用者の設定は外さない）。Drop の中でも待ち受けを
/// 持ったまま外す（外すまで到達先のポートを他のプロセスが取れない）。明示で外す出口（URL の書き出しの失敗・
/// 自己疎通の 502・正常な終了）も同じ `release_serve` を通し、外した後のガードは何もしない。
/// `TAKO_REMOTE_TEST_MODE=1` は serve を張らないので持たせない。A/B（`TAKO_2793_LEGACY=1`）は Drop で外さない = 修正前
struct OwnedDaemonFiles {
    legacy: bool,
    /// 書いたファイルと、書いた中身
    written: Vec<(std::path::PathBuf, String)>,
    /// PID ファイルの置き場（自分のままかで `pid_scoped` を消すかを決める）
    pid_file: std::path::PathBuf,
    /// PID ファイルが自分のままなら消す記録
    pid_scoped: Vec<std::path::PathBuf>,
    /// 張った serve（#2793）。張る前に持たせ、外したら空にする
    serve: Option<HeldServe>,
    /// A/B（#2793）: Drop で serve を外さない
    serve_legacy: bool,
}

impl OwnedDaemonFiles {
    /// 待ち受けを開いた直後に置く（`run_daemon` の 1 か所）
    fn bound() -> Self {
        let mut owned = Self::new(
            std::env::var_os(OWNED_FILES_LEGACY_ENV).is_some(),
            pid_path(),
            vec![serve_health_path(), peer_guard_path()],
        );
        owned.serve_legacy = std::env::var_os(OWNED_SERVE_LEGACY_ENV).is_some();
        owned
    }

    fn new(
        legacy: bool,
        pid_file: std::path::PathBuf,
        pid_scoped: Vec<std::path::PathBuf>,
    ) -> Self {
        Self {
            legacy,
            written: Vec::new(),
            pid_file,
            pid_scoped,
            serve: None,
            serve_legacy: false,
        }
    }

    /// 起動の痕跡を書いて覚える（書き方は `write_secret_file` と同じ）。書けなかったものは覚えない
    fn write_secret(&mut self, path: &std::path::Path, content: &str) -> io::Result<()> {
        write_secret_file(path, content)?;
        self.written.push((path.to_path_buf(), content.to_string()));
        Ok(())
    }

    /// serve を張る**前に**持たせる（#2793。`establish_tailscale_serve` の 1 か所）。張る途中で断っても
    /// （`serve --bg` の打ち切りで tailscaled 側だけ設定が入った場合も）自分の到達先を向いていれば外せる
    fn hold_serve(&mut self, handle: Arc<Mutex<crate::tailscale::ServeHandle>>, target: String) {
        self.serve = Some(HeldServe { handle, target });
    }

    /// 持っている serve を外す（#2793。持っていなければ tailscale を呼ばない）。外すのは serve が自分の到達先を
    /// 向いているときだけで、外した・外せなかったを audit.log へ残す（`cause` = 外した出口）。
    /// stdout / stderr へは書かない（`spawn_daemon` が pipe を捨てた後は EPIPE で panic する。Drop の中の
    /// panic は巻き戻しの最中なら abort になる）
    fn release_serve(&mut self, cause: &str) {
        let Some(held) = self.serve.take() else {
            return;
        };
        // #1049: 後始末も**張った相手へ**話す。既定探索のまま解除すると、
        // 相手が入れ替わっていたときに本物の設定が消し残る
        let handle = lock_handle(&held.handle).clone();
        match crate::tailscale::serve_stop_if_ours_on(
            &handle.cli,
            handle.socket_arg(),
            Some(&held.target),
        ) {
            Ok(true) => audit_serve(
                "serve_off",
                serde_json::json!({
                    "target": held.target,
                    "handle": handle.describe(),
                    "cause": cause,
                }),
            ),
            Ok(false) => {}
            Err(e) => audit_serve(
                "serve_off_failed",
                serde_json::json!({
                    "target": held.target,
                    "handle": handle.describe(),
                    "error": e,
                    "cause": cause,
                }),
            ),
        }
    }
}

impl Drop for OwnedDaemonFiles {
    fn drop(&mut self) {
        // #2793: 張った serve を先に外す（ファイルの A/B `TAKO_2781_LEGACY` とは別に見る）
        if !self.serve_legacy {
            let cause = if std::thread::panicking() {
                "daemon_panicked"
            } else {
                "daemon_refused"
            };
            self.release_serve(cause);
        }
        if self.legacy {
            return;
        }
        let still_ours = |path: &std::path::Path, content: &str| {
            std::fs::read_to_string(path).is_ok_and(|now| now == content)
        };
        // PID ファイルを消す前に見る
        let pid_ours = self
            .written
            .iter()
            .any(|(path, content)| *path == self.pid_file && still_ours(path, content));
        for (path, content) in &self.written {
            if still_ours(path, content) {
                let _ = std::fs::remove_file(path);
            }
        }
        if pid_ours {
            for path in &self.pid_scoped {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// 独立デーモンとして HTTP サーバーを起動し、SIGTERM まで待機する。
/// `tako remote serve` から呼ばれる内部用関数。
///
/// transport 方針（#287 P1-2 → #1038）: 待ち受けの実体は `platform::local_endpoint` が
/// 決め、既定はループバック TCP（`127.0.0.1:<エフェメラルポート>`）。`tailscale serve` が
/// それをバックエンドとして tailnet 内へ HTTPS プロキシする。`TAKO_REMOTE_ENDPOINT=unix`
/// のときだけ Unix domain socket（0600）で待ち受ける。
/// TCP では「別 OS ユーザーは接続自体が不能」「XFF/XFH 偽装の経路が構造的に消滅」は
/// 成り立たないので、緩和（127.0.0.1 限定のバインド・毎回エフェメラルなポート・管理 API は
/// XFF 付きを常に拒否）で受ける（`.agent/threat-model-remote.md` / #841）。
/// Tailscale が未セットアップなら不足項目を列挙して起動を拒否する
pub fn run_daemon() -> io::Result<()> {
    // #1077: daemon は表示言語を初期化していなかったため、応答に載る `Note` 由来の文言
    // （Remote Control の理由・次の一手）が設定と無関係に英語で凍っていた
    // （`CURRENT` の静的既定が En。#983 で CLI 側が踏んだのと同じ形）。
    // 他の経路が使っている 1 行と同じ形で揃える
    tako_core::i18n::set_lang(crate::settings::load().lang_setting().resolve());
    // P0-3: state ディレクトリを 0700 で確保する（UDS の bind 先にもなる）
    ensure_state_dir()?;
    // #2582: 起動の最初（CLI の main）に外した env を名前だけ残す（待ち受けの前 = 起動に失敗しても残る）
    audit_startup_env();
    // #3060: fd の soft 上限を GUI と同じ規則で引き上げる（CLI の `tako remote start` から起きた daemon は
    // 打ったシェルの値 = Finder 起動のペインなら 256 を受け継ぎ、百数十本の同時接続で accept が EMFILE になる）。
    // 起こす子（tmux・tailscale ほか）へ戻す値も GUI と同じ（`fd_limit::raise_at_startup` の 1 実装）
    audit_fd_limit();
    // #2771: 器への到達の門。daemon は tako-app と別プロセスなのでペインの画面を器から読む（操作は
    // app の IPC へ渡す）= 要るのは採取だけ。**待ち受けを開く前に**置く: 断った後に socket / port ファイルが
    // 残ると、次の start が「stale な待ち受け」を毎回言い、そのポートを別のプロセスが取っていれば起動ごと断る。
    // A/B（`TAKO_2771_LEGACY=1`）は修正前の位置（port ファイルの後）で修正前の判定（送出を求める）
    let gate_legacy = crate::remote_backend_gate::legacy();
    if !gate_legacy {
        crate::remote_backend_gate::check_current().map_err(gate_refused)?;
    }
    // #2365 の続き: 起動の前の断りは `ServeRefusal` で返す（`serve_refused`。親が表示言語で文にする）
    let spec = endpoint_spec().map_err(serve_refused)?;
    if let local_endpoint::EndpointSpec::Unix(ref sock) = spec {
        // エンドポイントのパス長チェック（unix の sun_path 制約に由来）
        if let Some(limit) = local_endpoint::path_byte_limit() {
            let sock_bytes = sock.as_os_str().as_encoded_bytes().len();
            if sock_bytes > limit {
                return Err(serve_refused(ServeRefusal::SocketPathTooLong {
                    bytes: sock_bytes,
                    limit,
                    path: sock.display().to_string(),
                }));
            }
        }
        // stale socket の回収: 既存ファイルがあれば接続試行で生死判定
        if sock.exists() {
            if local_endpoint::probe_alive(&local_endpoint::Endpoint::Unix(sock.clone())) {
                return Err(serve_refused(ServeRefusal::SocketBusy {
                    path: sock.display().to_string(),
                }));
            }
            // stale socket — unlink して起動続行
            let _ = std::fs::remove_file(sock);
        }
    }
    let (server, endpoint) = local_endpoint::bind(&spec)?;
    // #3060: 待ち受けは監督に預ける（待ち受けのソケットの持ち手を引き当て、accept の誤りで止まった
    // tiny_http の受け入れのスレッドを同じソケットで張り直す。失敗しない = ここに断りの出口を作らない）
    let server = crate::remote_accept::AcceptSupervisor::new(
        server,
        &endpoint,
        crate::remote_accept::AcceptConfig::current(),
    )
    .with_audit(audit_serve)
    // 持ち手が無く同じポートへ張り直す形（Windows）も、最初の bind と同じ #3047 の送信の期限を当てる
    .with_rebind_send_stall(crate::remote_ws_feed::listener_send_stall());
    // #1403: 受信は複数ワーカーで行うので共有できる形にする
    let server = Arc::new(server);
    // #2781: ここから先のどの出口でも、自分が書いた起動の痕跡（port / PID / トークン / URL）を回収する。
    // 待ち受けより後に宣言する（drop は宣言の逆順 = 待ち受けを持ったまま port の中身を突き合わせる）。
    // 待ち受け（`bind`）とこの行の間に断りの出口を置かない（番犬 `issue2781_daemon_owned_files_watchdog`）
    let mut owned = OwnedDaemonFiles::bound();
    // 到達先を state ファイルへ残す（CLI / status がここから再構成する）。
    // ループバック TCP はポートが毎回変わるので、これが唯一の手がかりになる
    if let Some(port) = endpoint.port() {
        owned
            .write_secret(&port_path(), &port.to_string())
            .map_err(|e| {
                serve_refused(ServeRefusal::PortFileUnwritable {
                    error: e.to_string(),
                })
            })?;
    } else {
        // UDS で起動したときに前回の TCP のポートファイルが残っていると誤解決する
        let _ = std::fs::remove_file(port_path());
    }

    // tmux バックエンドソケット名を解決
    let tmux_socket = tako_core::tmux_backend::socket_name();

    if gate_legacy {
        crate::remote_backend_gate::check_current().map_err(gate_refused)?;
    }

    // Tailscale setup 検証 + serve 設定（不足があればここで起動拒否）。
    // e2e 検証モード（TAKO_REMOTE_TEST_MODE=1）では実 tailscale serve を張らず、
    // ts CLI パスと fake base URL だけを用意する（本番 tailnet の serve 設定を壊さず、
    // UDS 直叩き + fake identity 注入で認証層を実測するため。#283 の実測方針）
    let test_mode = std::env::var("TAKO_REMOTE_TEST_MODE").is_ok_and(|v| v == "1");
    // 自己検査・後始末はこの handle を通す（#1049: 話しかける相手を固定する）。
    // #2793: serve を張る経路はガードに張った serve を持たせる（ここから先のどの出口でも外す）。
    // test_mode は serve を張らないので持たせない
    let (serve_handle, base_url) = if test_mode {
        let cli = crate::tailscale::find_tailscale().unwrap_or_else(|| "tailscale".to_string());
        (
            Arc::new(Mutex::new(crate::tailscale::ServeHandle {
                cli,
                socket: None,
                variant_key: "auto",
                node: None,
            })),
            "http://tako-remote.test".to_string(),
        )
    } else {
        establish_tailscale_serve(&endpoint, &mut owned)?
    };
    let ts_cli = lock_handle(&serve_handle).cli.clone();

    // ローカル管理トークン生成（/api/admin/* 専用。リモート端末には渡らない。#283）
    inject_after_serve("token")?;
    let token = crate::generate_token()?;

    // デバイスレジストリを開く（devices.json 破損時は黙って全失効させず起動を拒否する）
    let registry = DeviceRegistry::open(&state_dir()).map_err(io::Error::other)?;

    // PID ファイル: 実行ファイルパスと起動時刻も記録（P0-4 の stop 照合用）。
    // 4 行目は実行ファイルの識別（#2518）。同じパスのまま差し替わった（install の
    // contents-swap）ことを GUI 起動時・status が見分けるための材料で、パスの文字列では言えない
    let exe = std::env::current_exe().unwrap_or_default();
    let pid_info = format!(
        "{}\n{}\n{}\n{}",
        std::process::id(),
        exe.display(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        crate::remote_generation::self_stamp_line(&exe),
    );
    owned.write_secret(&pid_path(), &pid_info).map_err(|e| {
        serve_refused(ServeRefusal::PidFileUnwritable {
            error: e.to_string(),
        })
    })?;
    owned.write_secret(&token_path(), &token).map_err(|e| {
        serve_refused(ServeRefusal::TokenFileUnwritable {
            error: e.to_string(),
        })
    })?;

    let shutdown = Arc::new(AtomicBool::new(false));

    // SIGTERM / SIGINT ハンドラ（シグナルマスクを空に戻してから据える = #590。
    // unix 以外は何もしない。OS 差は境界 B5 の制御側 = #2860）
    crate::platform::process::watch_shutdown_signals(&shutdown)?;

    // 公開 URL を state ファイルに残す（`tako remote status` が接続リンクを再構成するため）
    if let Err(e) = owned.write_secret(&url_path(), &base_url) {
        // 起動情報の整合が取れないため中止する。設定した serve と state を片付ける
        // （test_mode ではガードが serve を持っていないので触らない = 本番設定を壊さない）
        owned.release_serve("url_write_failed");
        cleanup_state_files();
        return Err(serve_refused(ServeRefusal::UrlFileUnwritable {
            error: e.to_string(),
        }));
    }

    // CORS 許可 origin を設定（#287 P1: `*` 廃止 → base_url のみエコー）
    CORS_ALLOWED_ORIGIN
        .set(base_url.trim_end_matches('/').to_string())
        .ok();

    // daemon 共有コンテキスト（二層認証・接続追跡。#283）
    // base_url は "https://<host>.ts.net" 形式。expected_host はスキーム除去
    let expected_host = base_url
        .strip_prefix("https://")
        .unwrap_or(&base_url)
        .to_string();
    let ctx = Arc::new(DaemonCtx {
        registry: Mutex::new(registry),
        ts_cli: ts_cli.clone(),
        admin_token: token.clone(),
        tmux_socket: tmux_socket.clone(),
        ws_connections: Mutex::new(HashMap::new()),
        base_url: base_url.clone(),
        expected_host,
        endpoint: endpoint.clone(),
        peer_rejects: Mutex::new(PeerRejectState::default()),
        shutdown: shutdown.clone(),
    });
    // 接続元検証の状態を起動時点で 1 度書く（#841）。
    // 拒否が 1 件も出ていなくても「効いているか」を status から読めるようにする
    write_peer_guard(&ctx.peer_guard_state());

    // IPC 接続（#281: dispatch 正規経路。app 不在時は read-only fallback）
    let app_conn = Arc::new(RwLock::new(AppConnection::new()));
    // ペイン ID マッピングキャッシュ
    let pane_mapping = Arc::new(RwLock::new(PaneMapping::new()));
    // WS broadcaster map（M-5: ペインごとの共有 broadcaster）
    let broadcasters = new_broadcaster_map();

    // interact idle session の定期スイープ（session_end の監査記録。#283）
    {
        let ctx_sweep = ctx.clone();
        let shutdown_sweep = shutdown.clone();
        std::thread::Builder::new()
            .name("remote-session-sweep".into())
            .spawn(move || {
                while !shutdown_sweep.load(Ordering::Relaxed) {
                    std::thread::sleep(SESSION_SWEEP_INTERVAL);
                    if let Ok(mut reg) = ctx_sweep.registry.lock() {
                        let _ = reg.sweep_idle_sessions();
                    }
                }
            })
            .ok();
    }

    // 受信の期限（#3068。A/B と注入は起動時に 1 回だけ読む）。要求の頭が期限のうちに届かない接続
    // （何も送らない相手・ヘッダの途中で止まった相手・keep-alive で黙った相手）を、受け入れた接続の見張りが畳む
    // （unix のループバック TCP。Windows は待ち受けから受け継いだ期限で tiny_http が 408 を返して閉じる）。
    // 畳んだ数は audit.log へ `http_recv_stall`（相手の名前は載せない）。fd 表が満杯でも書けるよう監督の予備の
    // fd を手放して書く
    let recv_cfg = crate::remote_http_recv::RecvConfig::current();
    let conn_watch = crate::remote_http_recv::ConnWatch::new(&endpoint, &recv_cfg);
    {
        let server_audit = server.clone();
        crate::remote_http_recv::spawn_watch(conn_watch.clone(), shutdown.clone(), move |e, v| {
            server_audit.with_spare_fd(|| audit_serve(e, v))
        });
    }
    // `/ws` 以外の応答の送信の期限（#3056。A/B と注入は起動時に 1 回だけ読む）。同じ引き当てに受信の期限も
    // 当てる（#3068: 本文の読み・要求を捨てるときの残りの本文の読み・同じ接続の次の要求のヘッダの読み）
    let send_cfg =
        crate::remote_http_send::SendConfig::current().with_recv_stall(recv_cfg.request_stall());
    // リクエスト 1 件の処理（自己疎通チェック中と本ループで同じ経路を通す）
    let dispatch_one = |request: tiny_http::Request| {
        // #3068: 要求の頭を受けた接続は捌き終えるまで見張りの外（捌き終えた時刻から次の要求の頭の期限を数える）
        let _busy = conn_watch.begin(request.remote_addr().copied());
        let path = request.url().split('?').next().unwrap_or("");
        // #3110: Transfer-Encoding 付きの要求は `/ws` の腕へ回さず、`handle_request_v2` の先頭の断りへ寄せる
        if path == "/ws"
            && is_ws_upgrade(&request)
            && !crate::http_transfer_encoding::refuses(&request)
        {
            handle_ws_v2(
                request,
                &ctx,
                shutdown.clone(),
                broadcasters.clone(),
                &app_conn,
                &pane_mapping,
                &conn_watch,
            );
        } else {
            // 読まない相手への書き込みで HTTP ワーカーが止まり続けないよう、受け入れた接続へ送信の期限を
            // 当ててから捌く（#3056）。見切った接続は畳み、audit.log へ経路だけ残す（クエリ = ファイルの
            // パスは載せない）
            let route = path.to_string();
            let stalled =
                crate::remote_http_send::serve(request, &ctx.endpoint, &send_cfg, |request| {
                    handle_request_v2(request, &ctx, &app_conn, &pane_mapping, &broadcasters)
                });
            if let Some(stalled) = stalled {
                audit_serve(
                    "http_send_stall",
                    json!({
                        "route": route,
                        "close": stalled.close.code(),
                        "stall_ms": u64::try_from(send_cfg.stall.as_millis()).unwrap_or(u64::MAX),
                    }),
                );
            }
        }
    };

    // 自己疎通チェック（#1038）: serve が本当に backend へ届いているかを実測する。
    // 「running を名乗るのに 502 で見れない」を起動時に検出するのが目的。
    // チェック中のリクエストは通常どおり処理する必要があるので、別スレッドから
    // GET しつつこちらは accept ループを回す（daemon は既に応答可能な状態）
    let self_check = if test_mode || legacy_mode() {
        None
    } else {
        let (tx, rx) = std::sync::mpsc::channel();
        let probe_target = SelfCheckTarget::for_daemon(&base_url, &endpoint, &ctx.expected_host);
        inject_after_serve("self-check")?;
        std::thread::Builder::new()
            .name("remote-self-check".into())
            .spawn(move || {
                let _ = tx.send(probe_serve(&probe_target, SELF_CHECK_TIMEOUT));
            })?;
        let deadline = std::time::Instant::now() + SELF_CHECK_TIMEOUT + SELF_CHECK_GRACE;
        let outcome = loop {
            match rx.try_recv() {
                Ok(v) => break v,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    break ServeReachability::Unknown("自己疎通チェックが中断された".into())
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
            if std::time::Instant::now() >= deadline {
                break ServeReachability::Unknown("自己疎通チェックがタイムアウトした".into());
            }
            // 本ループと同じ監督から受ける（ここで受けた accept の誤りも張り直す。#3060）
            if let crate::remote_accept::Next::Request(request) =
                server.next(std::time::Duration::from_millis(50))
            {
                dispatch_one(request);
            }
        };
        Some(outcome)
    };

    if let Some(ServeReachability::BackendUnreachable) = self_check {
        // 起動を続けても全リクエストが 502 になるだけなので、理由と次の一手を出して止める
        let target = proxy_target_for(&endpoint);
        let advice = unreachable_refusal(&endpoint, &target);
        owned.release_serve("backend_unreachable");
        cleanup_state_files();
        return Err(serve_refused(advice));
    }
    // 接続元検証で断られた（#2786）: serve は届いているので**止めない**。中継元を認めるかは環境の側で
    // 直すもの（所有者ゲート #1438・名前のゲート）で、止めると status から理由を読めなくなる。
    // 理由は status（`peer_verification.self_check_rejected`）と下の起動情報の `self_check` で言う
    if let Some(ServeReachability::PeerRejected(reject)) = self_check {
        ctx.record_self_check_peer_reject(reject);
    }

    // serve 設定の自己検査（#1049）: 起動後に消えても気づけるようにする。
    // 起動時点の結果をまず書いてから、定期検査のスレッドを立てる
    if !test_mode && !crate::remote_serve::legacy_mode() {
        let target = proxy_target_for(&endpoint);
        let host = host_of(&base_url);
        let snapshot = lock_handle(&serve_handle).clone();
        write_serve_health(&crate::remote_serve::ServeHealth {
            ok: true,
            checked_at: now_epoch_secs(),
            state: "ok".to_string(),
            target: target.clone(),
            actual: Some(target.clone()),
            host: Some(host.clone()),
            node: snapshot.node.clone(),
            handle: Some(snapshot.describe()),
            reasserts: 0,
            reason: None,
            next_step: None,
        });
        let shutdown_watch = shutdown.clone();
        let handle_watch = serve_handle.clone();
        std::thread::Builder::new()
            .name("remote-serve-watch".into())
            .spawn(move || serve_watch_loop(shutdown_watch, handle_watch, target, host))
            .ok();
    }

    // 起動情報を JSON で stdout に出力（start コマンドが読み取る）。
    // 接続リンクは恒久固定の ts.net URL（tailnet 内限定・WireGuard E2E 暗号化）。
    // #283: URL に token は載せない（接続時の認証は機器ペアリングが行う）
    let mut info = json!({
        "running": true,
        "endpoint": endpoint.describe(),
        "endpoint_kind": endpoint.kind_str(),
        "serve_target": proxy_target_for(&endpoint),
        "url": base_url,
        "transport": "tailscale-serve",
    });
    if let Some(path) = endpoint.socket_path() {
        // 後方互換: 以前の起動情報は socket パスを載せていた
        info["socket"] = json!(path.display().to_string());
    }
    match &self_check {
        Some(ServeReachability::Reachable(code)) => {
            info["self_check"] = json!({ "ok": true, "status": code });
        }
        Some(ServeReachability::Unknown(reason)) => {
            info["self_check"] = json!({
                "ok": false,
                "unknown": reason,
                "note": unknown_self_check_note(reason),
            });
        }
        Some(ServeReachability::PeerRejected(reject)) => {
            info["self_check"] = crate::remote_self_check::start_field(*reject);
        }
        Some(ServeReachability::BackendUnreachable) | None => {}
    }
    println!("{info}");

    // HTTP サーバーループ（#1403: 少数のワーカーが同じ Server から recv する）。
    // 遅い 1 本（/api/files の SSH 先・/api/v2/panes の tmux・層① の whois）が
    // health / 一覧 / WS のアップグレードを塞がないようにするのが目的。
    // 全ワーカーの合流までここで待つので、下の後始末はリクエストを捌く側が
    // 畳まれてから走る
    let exit = serve_http_requests(
        &server,
        &shutdown,
        http_worker_count(),
        dispatch_one,
        |index, message| {
            // stdout / stderr へは書かない（`spawn_daemon` が pipe を捨てるので
            // EPIPE panic になる = plan §10）。監査ログへ落として次のワーカーで続行する
            audit_serve(
                "http_worker_panic",
                serde_json::json!({ "worker": index, "panic": message }),
            );
        },
    );
    // #3060: 降りた理由を残す。待ち受けを諦めたときは理由の記録（`tako-remote.exit`）も書き、
    // GUI の 2 秒の確認が「起動していた」の記録と合わせて起こし直す（`remote_autostart::recover_decision`）。
    // 修正前の形（A/B の旧アーム）は理由を残さなかったので書かない。fd 表が満杯で諦めたときも書けるよう、
    // 監督の予備の fd を手放して書く
    server.with_spare_fd(|| record_serve_exit(&exit));

    // クリーンアップ: 自分が公開に使った serve 設定のみ解除する（張った相手へ話す = #1049）
    // （test_mode ではガードが serve を持っていないので触らない = 本番設定を壊さない）。
    // 記録は audit.log だけ（stdout / stderr へ書くと上と同じ理由で panic し、
    // 直後の `cleanup_state_files` が飛んで state ファイルが残る）
    owned.release_serve("daemon_exit");
    cleanup_state_files();

    Ok(())
}

/// `tako remote scrollback` が受け取る対象指定の解釈（純関数。#972）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ScrollbackTarget {
    /// 数値の tako PaneId。器のセッション名は別途解決する
    Pane(u64),
    /// 器のセッション名
    Session(String),
}

/// 対象指定を分類する。
///
/// - `:` を含む形（`session:0.0` のような tmux ターゲット式）は**セッション部だけ**を採る。
///   器のセッション名はターゲット式ではない（`SessionRef` が構造で弾く）ので、
///   ここで剥がしておかないと到達解決の時点で `InvalidSession` になる
/// - 全桁が数字なら tako PaneId（MCP / CLI が渡す既定の形）
/// - それ以外は器のセッション名
pub(crate) fn parse_scrollback_target(
    spec: &str,
) -> Result<ScrollbackTarget, crate::RemoteRefusal> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Err(crate::RemoteRefusal::ScrollbackTargetEmpty);
    }
    let head = spec.split(':').next().unwrap_or("").trim();
    if head.is_empty() {
        return Err(crate::RemoteRefusal::ScrollbackTargetNoSession(
            spec.to_string(),
        ));
    }
    if head.len() == spec.len() {
        if let Ok(id) = head.parse::<u64>() {
            return Ok(ScrollbackTarget::Pane(id));
        }
    }
    Ok(ScrollbackTarget::Session(head.to_string()))
}

/// ペインのスクロールバック（履歴 + 現画面）をプレーンテキストで取得する。
/// CLI (`tako remote scrollback`) / MCP (`tako_remote_scrollback`) から使う。
///
/// **器の境界（#519 の `DetachedCapture`）を通す**（#972）。直に
/// `tmux::tmux_command` を叩いていた旧実装は 2 つの理由で壊れていた:
///
/// 1. 器が psmux の Windows では、tmux 決め打ちの呼び方が `no server running` になる
/// 2. ターゲットが裸の `=<session>` で、**tmux 3.6 は target-pane として解決できない**
///    （実測 3.6b: `can't find pane: =<name>`）= macOS でも同じく失敗していた
///
/// **CLI 用の入口**。数値の PaneId は稼働中の tako-app へ IPC で問い合わせて
/// 器のセッション名へ解決する。app の内側（dispatch）は解決を自分で済ませて
/// [`scrollback_session`] を呼ぶので、この関数を通らない。
///
/// 断りは [`crate::RemoteRefusal`]（表示言語で文にする。#2365）
pub fn scrollback(pane_id: &str, lines: u32) -> Result<Vec<String>, crate::RemoteRefusal> {
    if legacy_scrollback_enabled() {
        return scrollback_legacy(pane_id, lines).map_err(crate::RemoteRefusal::ScrollbackLegacy);
    }
    let session = resolve_scrollback_session(pane_id)?;
    scrollback_session(&session, lines)
}

/// **解決済みの器のセッション名**で採取する（dispatch 用）。
///
/// [`scrollback`] と違い**この関数は IPC を張らない**。dispatch は tako-app の
/// 内側で走るので、そこから `AppIpcClient` を使うと**自分自身への入れ子 IPC**になり、
/// 要求を捌く側（UI スレッド）が自分の応答を待つ形になりうる
pub fn scrollback_session(session: &str, lines: u32) -> Result<Vec<String>, crate::RemoteRefusal> {
    use crate::remote_refusal::ScrollbackCause;
    if legacy_scrollback_enabled() {
        return scrollback_legacy(session, lines).map_err(crate::RemoteRefusal::ScrollbackLegacy);
    }
    let unreadable = |cause| crate::RemoteRefusal::ScrollbackUnreadable {
        session: session.to_string(),
        cause,
    };
    let (session_ref, capture) = crate::reach::detached_capture(session)
        .ok_or_else(|| unreadable(ScrollbackCause::NoCapture))?;
    capture
        .capture_scrollback(&session_ref, lines as usize)
        .map_err(|e| unreadable(ScrollbackCause::Backend(e)))
}

/// 対象指定 → 器のセッション名（**CLI 経路だけ**が通る。数値 ID は IPC で解決する）
fn resolve_scrollback_session(spec: &str) -> Result<String, crate::RemoteRefusal> {
    match parse_scrollback_target(spec)? {
        ScrollbackTarget::Session(name) => Ok(name),
        ScrollbackTarget::Pane(id) => {
            backend_session_of_pane(id).ok_or(crate::RemoteRefusal::ScrollbackPaneUnresolved(id))
        }
    }
}

/// 稼働中の tako-app へ IPC で問い合わせて tako PaneId → 器のセッション名を解決する。
///
/// **app の内側（dispatch）からは呼ばない**（自分自身への入れ子 IPC になる）。
/// dispatch は `host.backend_session` で解決してからこのモジュールへ来る
fn backend_session_of_pane(pane: u64) -> Option<String> {
    let client = AppIpcClient::connect()?;
    let list = client.request(crate::protocol::Request::List).ok()?;
    let mut mapping = PaneMapping::new();
    mapping.update_from_list(&list);
    mapping.backend_session_of(pane)
}

/// #972 の A/B: `TAKO_972_LEGACY=1` で旧経路（tmux 決め打ち + 裸の `=session`）へ戻す
fn legacy_scrollback_enabled() -> bool {
    std::env::var("TAKO_972_LEGACY").as_deref() == Ok("1")
}

/// #972 以前の実装そのまま。**A/B 専用**で、production の既定経路ではない
/// （境界の番犬はこの関数だけを名指しで許可している）
fn scrollback_legacy(pane_id: &str, lines: u32) -> Result<Vec<String>, String> {
    let tmux_socket = tako_core::tmux_backend::socket_name();
    let target = tako_core::tmux::exact_target(pane_id);
    let output = tako_core::tmux::tmux_command(Some(&tmux_socket))
        .args([
            "capture-pane",
            "-t",
            &target,
            "-p",
            "-S",
            &format!("-{lines}"),
        ])
        .output()
        .map_err(|e| format!("tmux capture-pane の実行に失敗: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "tmux capture-pane がエラー: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|l| l.to_string())
        .collect())
}

/// デーモンの状態を PID ファイルから確認する。
/// 返り値: running=true ならポート/トークンも含む。
/// PID ファイルは 3 行形式（PID / 実行ファイル / 起動時刻。P0-4）のため
/// parse_pid_file で先頭行の PID を取り出す
/// 公開デーモンが生きているなら pid を返す（**読み取りだけ**。#1505）。
///
/// [`daemon_status`] は死んだプロセスの残骸を掃除する（= 書き込みがある）ので、
/// `tako setup --check` / `check_health` の診断はこちらを読む。
/// 「生きているか」の判定そのものは `is_process_alive` の 1 実装を通る
pub fn daemon_pid_if_alive() -> Option<u32> {
    let info = parse_pid_file().ok()?;
    is_process_alive(info.pid).then_some(info.pid)
}

/// A/B: #2539 前へ戻す（生死だけを知りたい口 = GUI の 2 秒ごとの状態の更新と `admin_request` が
/// [`daemon_status`] を丸ごと引く）。立てると daemon の稼働中は GUI が 1 tick に tailscale の系統の
/// 調査を 2 回（= 2 秒ごとに tailscale の CLI を 6 本）起こす = Issue の症状
pub const ISSUE2539_LEGACY_ENV: &str = "TAKO_2539_LEGACY";

/// PID ファイルが指す daemon の生死（[`daemon_status`] と [`daemon_running`] の判定の 1 実装。#2539）
enum Liveness {
    /// PID ファイルが無い・読めない
    NoPidFile,
    /// PID ファイルはあるがプロセスが死んでいる（残骸は掃除済み）
    Dead,
    /// 生きている
    Alive(PidInfo),
}

/// daemon の生死を見る。死んでいれば state の残骸を掃除する（書き込みがある。読み取りだけの口は
/// [`daemon_pid_if_alive`]）。**tailscale には話しかけない**
fn liveness() -> Liveness {
    let Ok(info) = parse_pid_file() else {
        return Liveness::NoPidFile;
    };
    if !is_process_alive(info.pid) {
        // #445: TAKO_ISOLATED が有効なら他インスタンスの state を消さない（二重防御）
        if !is_isolated() {
            cleanup_state_files();
        }
        return Liveness::Dead;
    }
    Liveness::Alive(info)
}

/// daemon が動いているか（`daemon_status()["running"]` と同じ答え。#2539）。
///
/// 生死だけを知りたい口（GUI の 2 秒ごとの状態の更新・[`admin_request`]・端末の操作）はこれを引く。
/// [`daemon_status`] は表示の欄（2 系統の同居の警告 = `tailscale::survey_variants`）のために
/// tailscale の CLI を最大 3 本起こすので、生死の判定に使うと daemon の稼働中は GUI が
/// 2 秒ごとに 6 本（そのまま 1 回 + `admin_request` の中で 1 回）起こし続けた。
/// 死んだ daemon の残骸の掃除は [`daemon_status`] と同じ [`liveness`] を通る
pub fn daemon_running() -> bool {
    if std::env::var(ISSUE2539_LEGACY_ENV).is_ok_and(|v| v == "1") {
        return legacy_running_via_status();
    }
    matches!(liveness(), Liveness::Alive(_))
}

/// #2539 前の生死の判定（A/B 用。[`daemon_status`] を丸ごと引く = tailscale の系統の調査つき）
fn legacy_running_via_status() -> bool {
    daemon_status()["running"].as_bool() == Some(true)
}

/// GUI の状態の更新が 2 秒ごとに引く admin state（#2539。`refresh_remote_state` の中身の 1 実装）。
/// daemon が止まっていれば `{"running": false}`。1 回の呼び出しで tailscale を起こさない
pub fn poll_admin_state() -> Result<Value, crate::RemoteRefusal> {
    if daemon_running() {
        admin_request("GET", "/api/admin/state", None)
    } else {
        Ok(json!({ "running": false }))
    }
}

/// daemon の状態の全欄（`tako remote status` / MCP `tako_remote_status` / 自動復帰の判断が読む）。
/// 引くたびに 2 系統の同居を調べる（tailscale の CLI を最大 3 本）ので、生死だけなら [`daemon_running`]（#2539）
pub fn daemon_status() -> Value {
    let pid_info = match liveness() {
        Liveness::Alive(info) => info,
        Liveness::NoPidFile => {
            return with_autostart_fields(with_pidless_listener(json!({ "running": false })))
        }
        Liveness::Dead => {
            return with_autostart_fields(with_start_in_progress(json!({ "running": false })))
        }
    };
    let pid_num = pid_info.pid;
    // URL ファイル（起動時に確定した固定 ts.net URL）から接続リンクを再構成する。
    // #283: URL に token は含まれない（QR も固定 URL のみ）
    let base_url = std::fs::read_to_string(url_path())
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    // 登録済みデバイス数（devices.json を読むだけ。破損時は数えず None）
    let devices = DeviceRegistry::open(&state_dir())
        .ok()
        .map(|reg| reg.devices().len());
    let endpoint = current_endpoint();
    let mut status = json!({
        "running": true,
        "pid": pid_num,
        "url": base_url,
        "transport": "tailscale-serve",
        "endpoint": endpoint.as_ref().map(|e| e.describe()),
        "endpoint_kind": endpoint.as_ref().map(|e| e.kind_str()),
        "serve_target": endpoint.as_ref().map(proxy_target_for),
    });
    // 後方互換: 以前の status は常に socket パスを載せていた（UDS のときだけ意味がある）
    if let Some(path) = endpoint.as_ref().and_then(|e| e.socket_path()) {
        status["socket"] = json!(path.display().to_string());
    }
    // Tailscale が 2 系統同時に動いていると別ノードとして二重登録される（#1038）。
    // 「動いているのに見れない」の一因になるので状態に出す
    let mut warnings: Vec<String> = Vec::new();
    if let Some(w) = crate::tailscale::coexistence_warning(&crate::tailscale::survey_variants()) {
        warnings.push(w);
    }
    // serve 設定の自己検査の結果（#1049）。**`running: true` だけを名乗らせない**:
    // プロセスが生きていることと、tailnet から見えることは別物
    let health = read_serve_health();
    let fields = crate::remote_serve::status_fields(
        health.as_ref(),
        now_epoch_secs(),
        crate::remote_serve::watch_interval().as_secs(),
    );
    if let Some(obj) = fields.as_object() {
        for (k, v) in obj {
            status[k.clone()] = v.clone();
        }
    }
    if let Some(w) = crate::remote_serve::degraded_warning(&fields) {
        warnings.push(w);
    }
    // daemon の世代（#2518）。install も GUI の再起動も daemon を入れ替えないので、
    // 同じパスのまま差し替わった旧版が動き続けていることをここで言う
    if let Some((field, warning)) = generation_fields(&pid_info) {
        status["serve_generation"] = field;
        warnings.extend(warning);
    }
    // 接続元プロセス検証の状態（#841）。daemon が起動時と拒否のたびに書く。
    // ファイルが無い = #841 以前の daemon が動いている（状態を名乗れない）
    let peer_guard = read_peer_guard();
    // 起動時の自己疎通が接続元検証で断られた（#2786）: running だけを名乗らせない（#1049 と同じ考え）。
    // スマホからの要求も全部 403 になるので、理由と次の一手を warnings にも載せる（文は日本語。
    // CLI は `remote_self_check::detail_of_status_in` で表示言語に組む）
    if let Some(reject) = peer_guard
        .as_ref()
        .and_then(|g| g.self_check_rejected.as_deref())
        .and_then(local_endpoint::PeerReject::from_code)
    {
        warnings.push(crate::remote_self_check::warning_in(
            reject,
            tako_core::i18n::Lang::Ja,
        ));
    }
    if !warnings.is_empty() {
        status["warnings"] = json!(warnings);
    }
    status["peer_verification"] = match peer_guard {
        Some(guard) => serde_json::to_value(&guard).unwrap_or_else(|_| json!({ "known": false })),
        None => json!({ "known": false }),
    };
    // 未選択を "gui" と言わない（既定探索は GUI 版が無ければ standalone に当たる）
    status["tailscale_variant"] = json!(crate::tailscale::selection_label());
    // 稼働中 serve の実行バイナリを可視化する（#432: どの世代の serve が
    // 動いているかを ps なしで確認できるようにする）
    if let Some(exe) = pid_info.exe.as_deref().filter(|e| !e.is_empty()) {
        status["serve_binary"] = json!(exe);
    }
    if let Some(n) = devices {
        status["devices"] = json!(n);
    }
    // 入れ替えの途中（旧版がまだ動いている / 新版が PID ファイルを書いた直後）も言う（#2608）。
    // 旧版の warnings が勧める `tako remote start` を、進行中の入れ替えに重ねさせない
    with_autostart_fields(with_start_in_progress(status))
}

/// PID ファイルが無いときの状態へ、まだ応答している待ち受けを添える（#2455）。
///
/// `running` は PID ファイルで決まるので false のまま。ただし記録された待ち受けがまだ応答して
/// いれば、PID ファイルだけが消えた daemon が動き続けている（スマホからは繋がるのに
/// `running: false` としか言わなかった）ので、その待ち受けと止め方を添える。
/// 普段の停止状態は到達先の記録も消えているので、接続は試さない。
///
/// **起こしている途中なら、応答している待ち受けは起動中の新しい daemon のもの**（#2608）。
/// 新しい daemon は待ち受けを開いてから tailscale の serve を張り終えて PID ファイルを書くので、
/// その間は #2455 と同じ形に見える。stop を案内すると立ち上がったばかりの daemon を止めさせるので、
/// `pidless_listener` の代わりに `starting` を返し、待って読み直すことを言う
fn with_pidless_listener(mut status: Value) -> Value {
    let listener = current_endpoint().filter(local_endpoint::probe_alive);
    if let Some(marker) = start_in_progress() {
        let described = listener.as_ref().map(|e| e.describe());
        return with_start_marker(status, &marker, described.as_deref());
    }
    if let Some(endpoint) = listener {
        status["pidless_listener"] = json!(endpoint.describe());
        status["warnings"] = json!([format!(
            "PID ファイルが無いのに、記録された待ち受け（{}）が応答しています。\
             `tako remote stop` で止めてください（相手を確かめられないときは、\
             止めずに確かめる手順を返します）",
            endpoint.describe()
        )]);
    }
    status
}

/// 起こしている途中なら `starting` と、待って読み直す 1 行を載せる（#2608）
fn with_start_in_progress(status: Value) -> Value {
    match start_in_progress() {
        Some(marker) => with_start_marker(status, &marker, None),
        None => status,
    }
}

/// 印を status へ写す（形は `remote_starting::status_field` の 1 実装）。
/// 1 行は既にある `warnings` の後ろへ足す（旧版の 1 行などを消さない）
fn with_start_marker(
    mut status: Value,
    marker: &crate::remote_starting::StartingMarker,
    listener: Option<&str>,
) -> Value {
    let now = now_epoch_secs();
    status["starting"] = crate::remote_starting::status_field(marker, now, listener);
    let line = json!(crate::remote_starting::detail(marker, now));
    match status["warnings"].as_array_mut() {
        Some(list) => list.push(line),
        None => status["warnings"] = json!([line]),
    }
    status
}

/// 自動復帰の意図と直近の結果を応答へ載せる（#1485）。
///
/// **`running` のどの分岐でも通す**のが要点。止まっているときこそ
/// 「戻すつもりが在ったのか」「戻そうとして失敗したのか」が要る情報なので、
/// `running: false` だけを返す経路に付け忘れると #1485 が消したい「黙る」が残る。
/// 形（キー名・中身）は `remote_autostart::status_fields` の 1 実装が決める
fn with_autostart_fields(mut status: Value) -> Value {
    let desired = read_desired();
    let last = read_last_autostart();
    let fields = crate::remote_autostart::status_fields(desired.as_ref(), last.as_ref());
    if let Some(obj) = fields.as_object() {
        for (k, v) in obj {
            status[k.clone()] = v.clone();
        }
    }
    // #3060: daemon が自分で降りた直近の理由（待ち受けを諦めた。起こし直したかは `last_autostart`）
    if let Some(exit) = read_daemon_exit() {
        status["last_exit"] = serde_json::to_value(&exit).unwrap_or(Value::Null);
    }
    status
}

/// GUI の 2 秒の確認が daemon を起こし直すかを決める材料（#3060。daemon が居ないときだけ読む）
#[derive(Debug, Clone)]
pub struct RecoverFacts {
    pub desired: bool,
    pub exit: Option<crate::remote_autostart::DaemonExit>,
}

/// [`RecoverFacts`] を集める（ファイルを 2 つ読むだけ。tailscale は起こさない = 2 秒ごとに引いてよい）
pub fn recover_facts() -> RecoverFacts {
    RecoverFacts {
        desired: read_desired().is_some(),
        exit: read_daemon_exit(),
    }
}

/// 2 つのバイト列を定数時間で比較する（長さと内容の両方を一定時間で判定）。
/// トークン認証のタイミング攻撃対策。外部依存を増やさない自前の最小実装
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    // 長さ不一致は即 false だが、内容比較は常に一定回数回して早期 return しない。
    // 長さが漏れても 256bit ランダムトークンの探索は不能なので実害はない
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// PID ファイルの内容を解析する。
/// 形式: 行1=PID, 行2=実行ファイルパス, 行3=起動時刻(unix epoch sec),
/// 行4=実行ファイルの識別（#2518。それより前の daemon には無い）
struct PidInfo {
    pid: u32,
    exe: Option<String>,
    start_time: Option<u64>,
    /// 起動時の実行ファイルの識別（#2518。無い = それより前の daemon）
    stamp: Option<crate::remote_generation::ExeStamp>,
}

/// daemon の世代を判定する（#2518。`daemon_status` の `serve_generation` の 1 実装）。
///
/// **比べるのは記録したファイルの識別と、いまそのパスに在るファイルの識別**で、
/// パスの文字列ではない（同じパスのまま中身が替わるのが #2518 の症状）。
/// 判定は `remote_generation::judge` の純関数 1 本。PID ファイルにパスが無ければ判定しない
fn generation_of(info: &PidInfo) -> Option<crate::remote_generation::Generation> {
    let exe = info.exe.as_deref().filter(|e| !e.is_empty())?;
    let now = crate::remote_generation::observe(std::path::Path::new(exe));
    Some(crate::remote_generation::judge(
        info.stamp.as_ref(),
        info.start_time,
        &now,
    ))
}

/// `serve_generation` の欄と、旧版なら `warnings` へ足す 1 行（#2518）。
/// A/B（`TAKO_2518_LEGACY=1`）では載せない = 読む側（自動復帰・`spawn_daemon`）も #2518 前に戻る
fn generation_fields(info: &PidInfo) -> Option<(Value, Option<String>)> {
    if crate::remote_generation::legacy_mode() {
        return None;
    }
    let generation = generation_of(info)?;
    let binary = info.exe.as_deref().unwrap_or("");
    Some((
        crate::remote_generation::status_field(generation, binary, info.pid),
        crate::remote_generation::stale_detail(generation, binary, info.pid),
    ))
}

fn parse_pid_file() -> Result<PidInfo, String> {
    let content = std::fs::read_to_string(pid_path())
        .map_err(|_| "PID ファイルが見つからない".to_string())?;
    let mut lines = content.lines();
    let pid: u32 = lines
        .next()
        .unwrap_or("")
        .trim()
        .parse()
        .map_err(|_| "PID ファイルの内容が不正".to_string())?;
    let exe = lines
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let start_time = lines.next().and_then(|s| s.trim().parse::<u64>().ok());
    let stamp = lines.next().and_then(crate::remote_generation::decode);
    Ok(PidInfo {
        pid,
        exe,
        start_time,
        stamp,
    })
}

/// 「このコマンドラインは `tako remote serve` か」を決める純関数。
///
/// 受け取るのは**起動時のコマンドライン全体**。出どころは OS で違うが規則は同じなので
/// **1 実装を共有する**（unix は `ps -p <pid> -o args=` の出力、Windows は
/// `procinfo::command_line` = `NtQueryInformationProcess`。#1616）。
///
/// **空の出力は「確認できない」= false**（#1401）。#329 で `ps` の**起動失敗**は
/// false に倒したが、起動できて出力が空のときは `!cmd.is_empty() && !is_tako_remote`
/// の形のせいで**検証を通していた** = fail-safe の向きと逆だった
fn command_line_is_tako_remote_serve(args: &str) -> bool {
    let cmd = args.trim();
    !cmd.is_empty() && cmd.contains("tako") && cmd.contains("remote") && cmd.contains("serve")
}

/// stale 経路（PID ファイルが無い）で撃たずに中止したときの説明（#1401）。
///
/// state は**消さない**。応答している相手が本物の daemon かもしれないうちに記録を消すと、
/// 生きている daemon を到達不能にしてしまう（`daemon_stop_impl` の stale 分岐と同じ理由）。
/// 代わりに「誰が居るのか」と「記録を消す手順」を返し、人の判断に委ねる。
/// 文（正規経路と共通の前置き・`tako remote start`）は型の表示（#2365）
fn stale_stop_refusal(pid: u32) -> crate::RemoteRefusal {
    let endpoint = current_endpoint();
    let reach = endpoint.as_ref().map(|e| e.describe());
    let record = endpoint
        .as_ref()
        .and_then(|e| e.socket_path())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(port_path);
    let (inspect, remove) = identity_check_commands(pid, &record);
    crate::RemoteRefusal::StopStalePidUnverified {
        pid,
        reach,
        inspect,
        remove,
    }
}

/// 正体を確かめられなかった pid を人が確かめる手順と、記録を消す手順（#1401 / #2466）。
///
/// 正規経路（PID ファイル）と stale 経路（待ち受けの記録）の 1 実装。
/// 手順は打つ OS のものを出す（Windows に ps / rm は無い）
fn identity_check_commands(pid: u32, record: &std::path::Path) -> (String, String) {
    if cfg!(windows) {
        (
            format!("tasklist /FI \"PID eq {pid}\""),
            format!("Remove-Item {}", record.display()),
        )
    } else {
        (
            format!("ps -p {pid} -o args="),
            format!("rm {}", record.display()),
        )
    }
}

/// P0-4: PID が本当に tako remote serve プロセスか検証する。
/// 実行ファイルパスまたはコマンドラインで確認し、起動時刻もチェックする。
/// 材料が取れない場合（`ps` の起動失敗・**出力が空**・境界が 1 つも引けない）は
/// 安全側に倒す（検証不能 = false = kill しない。#329 / #1401 / #1616）
fn verify_pid_identity(info: &PidInfo) -> bool {
    if !is_process_alive(info.pid) {
        return false;
    }
    // 材料の採り方は OS で違う。**分岐は `cfg!`**（`#[cfg]` ではない）で書き、
    // 両方の腕をどちらの OS でもコンパイルする = Windows 側の綴りだけが腐らない（#1616）
    if cfg!(unix) {
        // ps で実行コマンドを取得し、tako remote serve かどうか確認。
        // 絶対パスで呼び出し PATH 制限環境でも動作する
        let ps_result = Command::new("/bin/ps")
            .args(["-p", &info.pid.to_string(), "-o", "args="])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output();
        match ps_result {
            Ok(output) => {
                // 判定は 1 実装（#1401）。**空の出力も false**（確認できない = 撃たない）
                if !command_line_is_tako_remote_serve(&String::from_utf8_lossy(&output.stdout)) {
                    return false;
                }
            }
            Err(_) => {
                // ps を実行できない = 検証不能。安全側に倒す（kill しない）
                return false;
            }
        }
        // etime ベースの起動時刻チェック（記録がある場合のみ）。
        // ps etime（経過時間）+ 現在 epoch → 起動 epoch を逆算し、記録値と照合する。
        // 規則は境界の腕と 1 実装の片側判定（記録より後に起動 = pid の再利用。#2466）
        if let Some(recorded) = info.start_time {
            let etime_result = Command::new("/bin/ps")
                .args(["-p", &info.pid.to_string(), "-o", "etime="])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .output();
            match etime_result {
                Ok(output) => {
                    let etime_str = String::from_utf8_lossy(&output.stdout);
                    let etime_str = etime_str.trim();
                    if !etime_str.is_empty() {
                        if let Some(elapsed_secs) = parse_etime(etime_str) {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            let actual_start = now.saturating_sub(elapsed_secs);
                            if !tako_core::platform::procinfo::started_before_record(
                                actual_start,
                                recorded,
                            ) {
                                return false;
                            }
                        }
                    }
                }
                Err(_) => {
                    return false;
                }
            }
        }
    } else if !boundary_identity_confirmed(info) {
        return false;
    }
    true
}

/// 境界（`procinfo`）が引ける材料で「この pid は記録した daemon か」を確かめる（#1616）。
///
/// unix の `ps` 経路に対応する Windows 側の腕。**材料（コマンドライン / 実行ファイル /
/// 起動時刻）が 1 つも引けなければ false** で、`ps` を起動できないときと同じ扱いになる
/// （確認できない相手は撃たない = #329 / #1401 と同じ fail-safe 既定）。
///
/// #1616 以前は非 unix に腕が無く `true` へ直行していた = **生きている pid をすべて
/// 「本物の daemon」と答えて**いた。撃たずに済んでいたのは停止の実体が Windows 未実装
/// （#1599）だったからにすぎない。
///
/// この関数自体は OS 分岐を持たない（材料の可否は境界が答える）ので macOS でも
/// 単体テストできる
fn boundary_identity_confirmed(info: &PidInfo) -> bool {
    use tako_core::platform::procinfo::{judge_identity, observe_identity, ExpectedProcess};
    judge_identity(
        &observe_identity(info.pid),
        ExpectedProcess {
            exe: info.exe.as_deref(),
            start_time_unix: info.start_time,
        },
        command_line_is_tako_remote_serve,
    )
    .confirmed()
}

/// ps の etime 出力（"[[DD-]HH:]MM:SS"）を秒数に変換する。
/// 形式: "03:42" / "01:03:42" / "2-01:03:42"
fn parse_etime(s: &str) -> Option<u64> {
    let (days, rest) = if let Some((d, r)) = s.split_once('-') {
        (d.parse::<u64>().ok()?, r)
    } else {
        (0, s)
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let (hours, mins, secs) = match parts.len() {
        2 => (
            0u64,
            parts[0].parse::<u64>().ok()?,
            parts[1].parse::<u64>().ok()?,
        ),
        3 => (
            parts[0].parse::<u64>().ok()?,
            parts[1].parse::<u64>().ok()?,
            parts[2].parse::<u64>().ok()?,
        ),
        _ => return None,
    };
    Some(days * 86400 + hours * 3600 + mins * 60 + secs)
}

/// デーモンを停止する（PID ファイルから kill → 終了確認 → state クリーンアップ）。
/// P0-4: PID + 実行ファイル + 起動時刻を照合し、無関係プロセスを kill しない。
/// PID ファイルが無い場合はポート占有者を探して stale デーモンなら回収する
pub fn daemon_stop() -> Result<Value, crate::RemoteRefusal> {
    // #2533: 誰が・どの経路で止めたかを、止める前に残す
    audit_daemon_request("daemon_stop_requested", "stop", recorded_daemon_pid());
    refuse_stop_while_starting()?;
    forget_if_stopped(daemon_stop_impl(false))
}

/// `--force` 付き停止。SIGTERM を試みた後 SIGKILL を送る
pub fn daemon_force_stop() -> Result<Value, crate::RemoteRefusal> {
    audit_daemon_request("daemon_stop_requested", "force_stop", recorded_daemon_pid());
    refuse_stop_while_starting()?;
    forget_if_stopped(daemon_stop_impl(true))
}

/// 別の起動が daemon を起こしている途中（#2608 の印が効いている）なら止めずに断る（#2613）。
///
/// 区間内の stop は止まっていることを作れない（段 1 で実測）: 入れ替えの途中なら旧版は止まって
/// 「停止しました」と返るが、進行中の起動がそのまま新版を起こし `desired` も戻す。起動の途中なら
/// PID ファイルも管理トークンも無いので、何も止められずに `kill` / 記録の `rm` を案内する。
/// `--force` も同じ（止めても戻るので逃げ道にならない）。**断るのは明示の stop の入口だけ**で、
/// 入れ替えの旧版の停止（`stop_stale_generation` → `daemon_stop_impl`）は通る。
/// 断るときは `forget_if_stopped` を通さない（`desired` を消さない = 起動の結果を待つ）
fn refuse_stop_while_starting() -> Result<(), crate::RemoteRefusal> {
    match start_blocks_request() {
        Some(marker) => {
            audit_refused_while_starting("daemon_stop_refused", &marker);
            let now = now_epoch_secs();
            Err(crate::RemoteRefusal::DaemonStartingStop { marker, now })
        }
        None => Ok(()),
    }
}

/// 停止のあと daemon が居なければ「起動していた」の記録を消す（#1485）。
///
/// **判定は結果の文字列ではなく現況**にする。`daemon_stop_impl` は「止めた」だけでなく
/// 「もともと止まっていた」も `Err` で返す
/// ので、`Ok` だけを見ると *Mac の再起動で daemon が消えた後に `tako remote stop` した*
/// 人の意図（もう起動しないでほしい）を取りこぼし、次の GUI 起動で勝手に戻ってしまう。
/// 逆に「止まらなかった（SIGTERM / SIGKILL のタイムアウト）」「pid の正体を確かめられず
/// 撃たなかった」のときは PID ファイルを残すので記録も残る = **消す条件は「止まっていること」の 1 つ**。
/// #2466 以前は正体を確かめられないと PID ファイルを掃除していたので、本物の daemon が
/// 生きたまま記録まで消えていた
///
/// **記録を消せなければ断る**（#3112。FR-6.37）。daemon は止まっているが、残った記録で次の GUI の起動が
/// daemon を起こし直すので、成功と答えない（CLI は非 0・MCP はエラー・設定画面は停止の失敗の表示）。
/// stop 自体の断り（もともと止まっていた ほか）があれば先に載せる（`prior`）
fn forget_if_stopped(
    result: Result<Value, crate::RemoteRefusal>,
) -> Result<Value, crate::RemoteRefusal> {
    if daemon_status()["running"].as_bool() != Some(true) {
        if let Err(error) = clear_desired() {
            // A/B（`TAKO_3112_LEGACY=1`）: 修正前の形 = 消せたかを見ずに stop の結果を返す
            if !issue3112_legacy() {
                return Err(intent_not_cleared(result.err(), &error));
            }
        }
    }
    result
}

/// 「起動していた」の記録を消せなかった断り（#3112）。手で消す手順は打つ OS のもの
fn intent_not_cleared(
    prior: Option<crate::RemoteRefusal>,
    error: &io::Error,
) -> crate::RemoteRefusal {
    let path = desired_path();
    crate::RemoteRefusal::StopIntentNotCleared {
        path: path.display().to_string(),
        error: error.to_string(),
        remove: remove_record_command(&path),
        prior: prior.map(Box::new),
    }
}

/// 記録のファイルを人が消す手順（打つ OS のもの。[`identity_check_commands`] の `remove` と同じ形）
fn remove_record_command(record: &std::path::Path) -> String {
    if cfg!(windows) {
        format!("Remove-Item {}", record.display())
    } else {
        format!("rm {}", record.display())
    }
}

/// デーモン停止後に残った serve 設定をベストエフォートで解除する。
/// SIGKILL などで daemon 自身のクリーンアップが走らなかったケースの回収。
/// 自 socket + 旧 TCP 残骸の両方を回収する（ユーザー設定は不可侵）
fn cleanup_serve_leftover() {
    // #2624: 隔離中は、この env が serve を張れたとき（偽の tailscale・opt-in・A/B）だけ本物の
    // tailscale へ話す。それ以外の砂場の stop は機械全体の serve を読みも外しもしない
    // （張れない env の daemon は serve を持たない。張った daemon は自分の終了で外す）
    if !crate::remote_isolated_serve::allowed(crate::remote_isolated_serve::Op::ServeCleanup) {
        audit_serve(
            "isolated_serve_cleanup_skipped",
            serde_json::json!({ "cause": "stop_cleanup" }),
        );
        return;
    }
    let Some(cli) = crate::tailscale::find_tailscale() else {
        return;
    };
    let Some(ours) = current_endpoint().map(|e| proxy_target_for(&e)) else {
        return;
    };
    // #1049: 公開していたノードへ話す。既定探索のまま解除すると、相手が
    // 入れ替わっていたときに**本物の設定が消し残る**（そして次回起動の残骸になる）
    let host = std::fs::read_to_string(url_path())
        .ok()
        .map(|u| host_of(u.trim()))
        .filter(|h| !h.is_empty());
    let handle = match host.as_deref() {
        Some(h) => serve_handle_for(h, &cli, None),
        None => crate::tailscale::ServeHandle {
            cli: cli.clone(),
            socket: crate::tailscale::selected_variant()
                .socket_arg()
                .map(str::to_string),
            variant_key: crate::tailscale::selected_variant().key(),
            node: None,
        },
    };
    if let Ok(true) =
        crate::tailscale::serve_stop_if_ours_on(&handle.cli, handle.socket_arg(), Some(&ours))
    {
        audit_serve(
            "serve_off",
            serde_json::json!({
                "target": ours,
                "handle": handle.describe(),
                "cause": "stop_cleanup",
            }),
        );
    }
}

fn daemon_stop_impl(force: bool) -> Result<Value, crate::RemoteRefusal> {
    let pid_info = match parse_pid_file() {
        Ok(info) => info,
        Err(_) => {
            // PID ファイルが無い → 記録された到達先へ繋いで stale daemon を探す
            if let Some(ep) = current_endpoint() {
                // 到達可能かどうかだけで stale を判定する。応答が返らない場合に
                // state を消すと、生きている daemon を到達不能にしてしまう
                if local_endpoint::probe_alive(&ep) {
                    // 生きた待ち受けがいる → 管理トークンで停止要求を送り、受け付けた daemon に
                    // pid を答えさせる（#2455。`/api/health` はローカル直結に 401 で手掛かりに
                    // ならない）。受け付けなければ相手を確かめられないので、撃たずに理由を返す
                    let pid = ask_pidless_shutdown(&ep, &token_path())?;
                    eprintln!(
                        "PID ファイルが消失していますが、記録された待ち受けの daemon（PID {pid}）が停止要求を受け付けました。終了を確かめます…"
                    );
                    // 終わらなければ正体確認は kill_stale_daemon の中（#1401）。
                    // 確認できなければ撃たずに中止の理由を返す。
                    // 止められなかったときも Err（#1599: 撃たずに
                    // `stopped: true` を返す嘘を作らない）
                    let by = kill_stale_daemon(pid, &ep, &LiveStopMeans)?;
                    return Ok(json!({
                        "stopped": true,
                        "stale_pid": pid,
                        "via": by.as_str(),
                    }));
                } else {
                    // stale な到達先 — 記録を消す（UDS はファイル、TCP はポート記録）
                    if let Some(p) = ep.socket_path() {
                        let _ = std::fs::remove_file(p);
                    }
                    let _ = std::fs::remove_file(port_path());
                }
            }
            return Err(crate::RemoteRefusal::StopNoPidFile);
        }
    };
    let pid_num = pid_info.pid;
    // P0-4: PID が本当に tako remote プロセスか検証（検証不能時も kill しない = fail-safe）
    let confirmed = verify_pid_identity(&pid_info);
    // ゾンビ（終了済みで未刈り取り）も「既に終了」として扱う（#619）。確かめた**後**に見るのは、
    // 確認は生きている相手にしか通らないため: 確かめる間に終わった daemon を
    // 「確認できない」と取り違えず、ここで片付ける（#2466）
    if has_terminated(pid_num) {
        cleanup_state_files();
        return Err(crate::RemoteRefusal::StopAlreadyExited);
    }
    if !confirmed {
        // state は**消さない**（#2466）。相手が本物の daemon だったとき、PID ファイルと
        // 管理トークンを消すと止める手掛かりを失い、PID ファイル無しの daemon が残る
        // （しかも `forget_if_stopped` が「止まった」と読んで起動の意図まで消す）。
        // 消すのは止めたと確かめた後だけ。手で確かめる手順を返し、人の判断に委ねる
        // 文（stale 経路と共通の前置き・`tako remote start`）は型の表示（#2365）
        let (inspect, remove) = identity_check_commands(pid_num, &pid_path());
        return Err(crate::RemoteRefusal::StopPidUnverified {
            pid: pid_num,
            inspect,
            manual: manual_stop_command(pid_num),
            remove,
        });
    }
    // 止め方の段は stale 経路と 1 実装（#1599）。止まったのを観測したときだけ Ok で、
    // 止まらなければ Err を返して state を残す（daemon が生きたまま記録を消さない）
    let mode = if force {
        StopMode::Force
    } else {
        StopMode::Graceful
    };
    let by = stop_verified_daemon(pid_num, mode, &LiveStopMeans)?;
    // 畳ませた / SIGTERM ならデーモン自身が serve を解除して終了する。強制終了
    // （--force・Windows の TerminateProcess）や異常終了で残った serve 設定は
    // ここでベストエフォート回収する（冪等）
    cleanup_serve_leftover();
    cleanup_state_files();
    Ok(json!({ "stopped": true, "via": by.as_str() }))
}

/// 正体を確かめられなかった pid を人が止める手順（打つ OS のもの。#1599）
fn manual_stop_command(pid: u32) -> String {
    if cfg!(windows) {
        format!("Stop-Process -Id {pid}")
    } else {
        format!("kill {pid}")
    }
}

/// daemon に畳ませる admin API の道（#1599）
const ADMIN_SHUTDOWN_PATH: &str = "/api/admin/shutdown";

/// 畳ませる往復の上限（#1599）。詰まった daemon に停止全体を待たせすぎない
/// （受け付けなければ境界の終了要求へ進むので、ここで長く待つ意味が無い）
const ADMIN_SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// 停止の段の選び方（#1599）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopMode {
    /// `tako remote stop`: 畳ませる → 穏当な終了要求。止まらなければ強制へは上げず、
    /// `--force` を案内して Err（state は残す。従来の SIGTERM だけの停止と同じ約束）
    Graceful,
    /// `tako remote stop --force`: いきなり強制終了
    Force,
    /// stale 経路（PID ファイルが無い）: 畳む要求は呼び出し側が管理トークンで済ませ、
    /// 予算内に終わらなかった（#2455）ので、穏当 → 強制と上げていく
    Escalate,
}

/// どの段で止まったか（応答の `via`。#1599）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoppedBy {
    /// admin API の shutdown で daemon 自身が畳んだ
    Shutdown,
    /// 穏当な終了要求（unix は SIGTERM。Windows は TerminateProcess）
    Terminate,
    /// 強制終了（unix は SIGKILL。Windows は TerminateProcess）
    ForceTerminate,
}

impl StoppedBy {
    fn as_str(self) -> &'static str {
        match self {
            Self::Shutdown => "shutdown",
            Self::Terminate => "terminate",
            Self::ForceTerminate => "force_terminate",
        }
    }
}

/// 停止の手立て（#1599）。本番は [`LiveStopMeans`]。
///
/// 単体テストが差し替えて、段の順序と「止められなかったら Err」を実時間・実プロセスに
/// 依らず固定する。`graceful_terminate` も差し替えられるので、**Windows の腕の段取り
/// （穏当な要求がそのまま強制終了）を macOS の単体テストでも確かめられる**（#1616 と同じ考え方）
trait StopMeans {
    /// 穏当な終了要求が強制終了と別物か（本番は `platform::process::GRACEFUL_TERMINATE`）
    fn graceful_terminate(&self) -> bool;
    /// daemon 自身に畳ませる（admin API の shutdown）。`pid` の daemon が受け付けたら Ok
    fn ask_shutdown(&self, pid: u32) -> Result<(), crate::remote_refusal::ShutdownReject>;
    /// 境界の終了要求（`platform::process::terminate`）
    fn terminate(&self, pid: u32, force: bool) -> Result<(), String>;
    /// 終了待ち（予算つき。ゾンビも終了として数える = #619）
    fn wait(&self, pid: u32) -> TerminationWait;
    /// もう終わっているか（終了要求を出せなかったときの確かめ）
    fn terminated(&self, pid: u32) -> bool;
}

/// 本番の停止の手立て。**終了要求は境界の 1 実装だけを通す**（#1599 の番犬が縛る）
struct LiveStopMeans;

impl StopMeans for LiveStopMeans {
    fn graceful_terminate(&self) -> bool {
        crate::platform::process::GRACEFUL_TERMINATE
    }

    fn ask_shutdown(&self, pid: u32) -> Result<(), crate::remote_refusal::ShutdownReject> {
        request_admin_shutdown(pid)
    }

    fn terminate(&self, pid: u32, force: bool) -> Result<(), String> {
        crate::platform::process::terminate(pid, force)
    }

    fn wait(&self, pid: u32) -> TerminationWait {
        // **どう抜けたか**は `last_termination_wait()` で観測できる（#962）
        wait_for_termination(pid, TERMINATION_WAIT_BUDGET, TERMINATION_POLL_INTERVAL)
    }

    fn terminated(&self, pid: u32) -> bool {
        has_terminated(pid)
    }
}

/// 正体を確かめた daemon の pid を止める（#1599。正規経路と stale 経路の 1 実装）。
///
/// **正体確認は呼び出し側が済ませてから呼ぶ**（#329 / #1401 / #1616）。`Ok` は止まったのを
/// **観測した**ときだけ。要求を出せない（権限が無い等）・予算内に終わらないときは `Err` で、
/// 呼び出し側は state を残す = daemon が生きたまま `stopped: true` を返さない。
///
/// #1599 以前の stale 経路は撃つ部分が `#[cfg(unix)]` の中にあり、Windows は何も撃たずに
/// state を消して `stopped: true` を返していた（daemon は動いたまま孤児になる）
fn stop_verified_daemon(
    pid: u32,
    mode: StopMode,
    means: &impl StopMeans,
) -> Result<StoppedBy, crate::RemoteRefusal> {
    // 段 1: daemon 自身に畳ませる。後始末（serve の解除・state の掃除）を daemon が
    // やる、OS を問わない穏当な停止（Windows には SIGTERM に当たる要求が無い）。
    // 受け付けない（古い daemon・トークンが無い・届かない）か、受け付けても予算内に
    // 終わらなければ、境界の終了要求へ進む。stale 経路はこの段を呼び出し側で済ませている
    // （pid の手掛かりが停止要求の応答そのもの。#2455）ので、同じ要求を 2 度送らない
    if mode == StopMode::Graceful && means.ask_shutdown(pid).is_ok() && !means.wait(pid).timed_out()
    {
        return Ok(StoppedBy::Shutdown);
    }
    if mode != StopMode::Force {
        // 段 2: 穏当な終了要求（unix は SIGTERM。Windows は TerminateProcess = 強制）
        if request_then_wait(pid, false, means)? {
            return Ok(StoppedBy::Terminate);
        }
        if !means.graceful_terminate() {
            // 段 2 がもう強制終了だった（Windows）。上げる先が無い
            return Err(still_running_after(pid, false));
        }
        if mode == StopMode::Graceful {
            // 通常 stop は強制へ上げず、エラーを返して state を残す
            return Err(crate::RemoteRefusal::StopTimeoutTryForce {
                pid,
                request: crate::platform::process::request_name(false),
                secs: TERMINATION_WAIT_BUDGET.as_secs(),
                force_request: crate::platform::process::request_name(true),
            });
        }
    }
    // 段 3: 強制終了
    if request_then_wait(pid, true, means)? {
        return Ok(StoppedBy::ForceTerminate);
    }
    Err(still_running_after(pid, true))
}

/// 終了要求を出して待つ（#1599）。`Ok(true)` = 終わった / `Ok(false)` = 予算切れ /
/// `Err` = 要求を出せず、相手もまだ生きている
fn request_then_wait(
    pid: u32,
    force: bool,
    means: &impl StopMeans,
) -> Result<bool, crate::RemoteRefusal> {
    if let Err(e) = means.terminate(pid, force) {
        // 確かめてから撃つまでの間に終わっていれば、目的は果たされている
        if means.terminated(pid) {
            return Ok(true);
        }
        // 権限が無い等で撃てない = 止められない。止めたことにしない（境界の文は手を加えずに載せる）
        return Err(crate::RemoteRefusal::StopTerminateFailed(e));
    }
    Ok(!means.wait(pid).timed_out())
}

/// 終了要求の後も終わらないときの説明（state は呼び出し側が残す）
fn still_running_after(pid: u32, force: bool) -> crate::RemoteRefusal {
    crate::RemoteRefusal::StopStillRunning {
        pid,
        request: crate::platform::process::request_name(force),
        secs: TERMINATION_WAIT_BUDGET.as_secs(),
    }
}

/// 記録された到達先と管理トークンで、daemon に畳ませる（#1599）。
///
/// 管理トークンは daemon が起動時に書く秘密（0600）なので、受け付けた相手は
/// **そのトークンを持つ daemon** に限られる。さらに応答の pid が `expected_pid`
/// （正体を確かめた pid）と一致したときだけ Ok にする
fn request_admin_shutdown(expected_pid: u32) -> Result<(), crate::remote_refusal::ShutdownReject> {
    use crate::remote_refusal::ShutdownReject;
    let token = std::fs::read_to_string(token_path())
        .map_err(|e| ShutdownReject::TokenUnreadable(e.to_string()))?;
    let endpoint = current_endpoint().ok_or(ShutdownReject::NoListenerRecord)?;
    send_admin_shutdown(&endpoint, token.trim(), expected_pid)
}

/// shutdown を 1 往復送る（到達先とトークンを受け取る形 = state ファイルに依らずテストできる）
fn send_admin_shutdown(
    endpoint: &local_endpoint::Endpoint,
    token: &str,
    expected_pid: u32,
) -> Result<(), crate::remote_refusal::ShutdownReject> {
    shutdown_accepted(&post_admin_shutdown(endpoint, token)?, expected_pid)
}

/// shutdown の要求を送って応答全体を返す（#1599 / #2455 の 1 実装）
fn post_admin_shutdown(
    endpoint: &local_endpoint::Endpoint,
    token: &str,
) -> Result<String, crate::remote_refusal::ShutdownReject> {
    // #2533: 経路を名乗る（daemon は接続元の pid と合わせて `daemon_shutdown_requested` へ残す）
    let via = current_origin_str();
    let request = format!(
        "POST {ADMIN_SHUTDOWN_PATH} HTTP/1.1\r\nHost: localhost\r\nX-Tako-Admin: {token}\r\n\
         X-Tako-Requester-Via: {via}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    local_endpoint::request_raw(endpoint, &request, Some(ADMIN_SHUTDOWN_TIMEOUT)).map_err(|e| {
        crate::remote_refusal::ShutdownReject::Unreachable {
            endpoint: endpoint.describe(),
            error: e.to_string(),
        }
    })
}

/// shutdown の応答を、正体を確かめた pid と突き合わせて読む（純関数。#1599）。
///
/// 古い daemon（この道を持たない）は 404 = Err で、呼び出し側は境界の終了要求へ進む
fn shutdown_accepted(
    response: &str,
    expected_pid: u32,
) -> Result<(), crate::remote_refusal::ShutdownReject> {
    match shutdown_acceptor_pid(response)? {
        pid if pid == expected_pid => Ok(()),
        pid => Err(crate::remote_refusal::ShutdownReject::OtherDaemon {
            pid,
            expected: expected_pid,
        }),
    }
}

/// shutdown の応答から、受け付けた daemon の pid を読む（純関数。#1599 / #2455）。
///
/// 受け付けた印（`shutting_down: true`）と pid の両方が揃ったときだけ Ok。ステータスだけで
/// 読むと、何にでも 200 を返す相手（ポートを再利用した別のサーバー）を「畳んだ」と取り違える
fn shutdown_acceptor_pid(response: &str) -> Result<u32, crate::remote_refusal::ShutdownReject> {
    use crate::remote_refusal::ShutdownReject;
    let (head, body) = response
        .split_once("\r\n\r\n")
        .ok_or(ShutdownReject::NoHeaderBoundary)?;
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or(ShutdownReject::NoStatusLine)?;
    match status {
        200 => {}
        // 管理 API は管理トークンが合わなければ 401（`check_admin`）。tako の daemon だが
        // この state の daemon ではない（別の data dir）か、トークンが古い
        401 => return Err(ShutdownReject::TokenMismatch),
        404 => return Err(ShutdownReject::NoShutdownRoute),
        other => return Err(ShutdownReject::NotAccepted(other)),
    }
    let value: Value = serde_json::from_str(body.trim())
        .map_err(|e| ShutdownReject::BodyUnparsable(e.to_string()))?;
    if value["shutting_down"].as_bool() != Some(true) {
        return Err(ShutdownReject::NoAcceptMark);
    }
    value["pid"]
        .as_u64()
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid > 0)
        .ok_or(ShutdownReject::NoPid)
}

/// PID ファイルが無いまま応答している待ち受けへ、管理トークンで停止要求を送る（#2455）。
///
/// 受け付けた daemon は自分の pid を答えるので、それが stale 経路の手掛かりになる。
/// `/api/health` は層①（tailnet の身元）を通った要求にしか答えず、ローカル直結は 401 なので
/// 手掛かりにならない（#2455 以前はここで pid が取れず「起動していない」と返し、daemon が
/// 生き残った）。管理トークンは daemon が起動時に書く秘密（0600）なので、受け付けた相手は
/// **この state の daemon** に限られる（別の data dir の daemon はトークンが合わず 401）。
///
/// 受け付けなければ何も撃たず、相手を確かめる手順を添えた理由を返す（state は残す）
fn ask_pidless_shutdown(
    endpoint: &local_endpoint::Endpoint,
    token_file: &std::path::Path,
) -> Result<u32, crate::RemoteRefusal> {
    use crate::remote_refusal::ShutdownReject;
    let token = std::fs::read_to_string(token_file).map_err(|e| {
        let reason = if e.kind() == io::ErrorKind::NotFound {
            ShutdownReject::TokenMissing
        } else {
            ShutdownReject::TokenUnreadable(e.to_string())
        };
        pidless_stop_refusal(endpoint, reason)
    })?;
    post_admin_shutdown(endpoint, token.trim())
        .and_then(|response| shutdown_acceptor_pid(&response))
        .map_err(|reason| pidless_stop_refusal(endpoint, reason))
}

/// 記録された待ち受けに居る相手を確かめるコマンド（打つ OS のもの。#2455）
fn listener_inspect_command(endpoint: &local_endpoint::Endpoint) -> String {
    match endpoint {
        local_endpoint::Endpoint::Loopback(port) if cfg!(windows) => {
            format!("Get-NetTCPConnection -LocalPort {port} -State Listen")
        }
        local_endpoint::Endpoint::Loopback(port) => format!("lsof -nP -iTCP:{port} -sTCP:LISTEN"),
        local_endpoint::Endpoint::Unix(path) => format!("lsof {}", path.display()),
    }
}

/// PID ファイルが無く、記録された待ち受けに停止要求も通らなかったときの説明（#2455）。
///
/// 「起動していない」とは言わない（待ち受けは応答している）。state は**消さない**:
/// 相手が本物の daemon かもしれないうちに記録を消すと到達不能にする（[`stale_stop_refusal`]
/// と同じ理由）。代わりに、相手を確かめて人が止める手順を打つ OS のもので返す
fn pidless_stop_refusal(
    endpoint: &local_endpoint::Endpoint,
    reason: crate::remote_refusal::ShutdownReject,
) -> crate::RemoteRefusal {
    let record = endpoint
        .socket_path()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(port_path);
    let (stop, remove) = if cfg!(windows) {
        (
            "Stop-Process -Id <PID>".to_string(),
            format!("Remove-Item {}", record.display()),
        )
    } else {
        ("kill <PID>".to_string(), format!("rm {}", record.display()))
    };
    crate::RemoteRefusal::StopPidlessRefused(Box::new(crate::remote_refusal::PidlessRefusal {
        reach: endpoint.describe(),
        reason,
        inspect: listener_inspect_command(endpoint),
        stop,
        remove,
    }))
}

/// stale 経路で pid は終わったのに、記録された待ち受けがまだ応答しているときの説明（#2455）
fn pidless_listener_outlived(
    pid: u32,
    endpoint: &local_endpoint::Endpoint,
) -> crate::RemoteRefusal {
    crate::RemoteRefusal::StopListenerOutlived {
        pid,
        reach: endpoint.describe(),
        inspect: listener_inspect_command(endpoint),
    }
}

/// serve 子プロセスに使う tako バイナリを解決する（#432）。
/// ① 隔離・検証モード（TAKO_REMOTE_TEST_MODE / TAKO_ISOLATED）は検証対象の
///    自世代バイナリ: CLI 自身（current_exe）、GUI（tako-app）からは同ディレクトリの
///    `tako`（同ビルドの CLI）。/Applications に飛ばない = 隔離を壊さない
/// ② /Applications の安定バイナリを最優先。GUI（.app）と serve の世代を揃える:
///    旧実装は current_exe 優先で、PATH 先頭に dev の target/release を入れた環境で
///    シェルから `tako remote start` すると dev CLI 世代の serve が立ち、install 済み
///    .app と食い違って実機検証が旧コードを踏む事故が起きた
/// ③ .app が無い環境（cargo install 等）は CLI 自身（current_exe）
/// ④ それ以外（ファイル名が tako でない呼び出し元）は resolve_tako_binary に委ねる
///
/// CLI の実行ファイル名は `dispatch::tako_cli_file_name()`（Windows は `tako.exe`。#2772）
fn serve_binary() -> String {
    let isolated = std::env::var("TAKO_REMOTE_TEST_MODE").is_ok_and(|v| v == "1")
        || matches!(
            std::env::var("TAKO_ISOLATED").ok().as_deref(),
            Some("1" | "true" | "on")
        );
    let stable_exists = std::path::Path::new(crate::dispatch::STABLE_APP_BINARY).is_file();
    serve_binary_impl(
        isolated,
        std::env::current_exe().ok().as_deref(),
        stable_exists,
        &crate::dispatch::tako_cli_file_name(),
        &|p| p.is_file(),
    )
    .unwrap_or_else(crate::dispatch::resolve_tako_binary)
}

/// serve_binary の判定本体（純関数。None = resolve_tako_binary へ委譲）。
///
/// CLI の実行ファイル名を `cfg` ではなく `file_name` の引数で表すのが要点（`resolve_tako_binary_with`
/// と同じ形。**macOS 上から Windows の形も検査できる**）。#2772 前は `"tako"` 決め打ちで、Windows の
/// CLI は `tako.exe` なので ① の隔離の腕（自分自身・同じ世代の兄弟）と ③ が一度も当たらず、
/// `resolve_tako_binary` の PATH の段が勝つ = 隔離の検証でもインストール済みの別の世代が daemon になりえた
fn serve_binary_impl(
    isolated: bool,
    current_exe: Option<&std::path::Path>,
    stable_exists: bool,
    file_name: &str,
    is_file: &dyn Fn(&std::path::Path) -> bool,
) -> Option<String> {
    let is_cli =
        |exe: &std::path::Path| exe.file_name().and_then(|n| n.to_str()) == Some(file_name);
    if isolated {
        if let Some(exe) = current_exe {
            if is_cli(exe) {
                return Some(exe.display().to_string());
            }
            // GUI（tako-app）等からの起動: 同ディレクトリの CLI（同世代）を使う
            if let Some(dir) = exe.parent() {
                let sibling = dir.join(file_name);
                if is_file(&sibling) {
                    return Some(sibling.display().to_string());
                }
            }
        }
    }
    if stable_exists {
        return Some(crate::dispatch::STABLE_APP_BINARY.to_string());
    }
    if let Some(exe) = current_exe {
        if is_cli(exe) {
            return Some(exe.display().to_string());
        }
    }
    None
}

/// デーモンをバックグラウンドで fork 起動する。
/// `tako remote serve` を子プロセスとして起動し、
/// stdout から起動情報 JSON を読み取って返す。
/// Tailscale 未セットアップ時は子プロセスが不足項目を stderr に出して終了するため、
/// その内容がこの関数の Err に載る（#282: `tako remote setup` への誘導）。
///
/// 断りは [`crate::RemoteRefusal`]（#2365）。利用者へ返す口は表示言語で文にし、自動復帰の記録
/// （persist.log・`last_autostart.detail`）は日本語（`into_ja`）で残す
pub fn spawn_daemon() -> Result<Value, crate::RemoteRefusal> {
    // #2533: 誰が・どの経路で起こしたかを残す（初回の起動では置き場がまだ無いので作っておく）
    let _ = ensure_state_dir();
    audit_daemon_request("daemon_start_requested", "start", None);
    // #2619: 隔離中（TAKO_ISOLATED）は本物の tailscale の serve を張らない。serve はこの機械の
    // ノード単位の状態で砂場の外にあり、起こした daemon は既定の tailscale へ張る（本番の公開と
    // 同じノードなら、本番の待ち受けを「前回のポートの残骸」と読んで張り替える）。子を起こす前・
    // 印を置く前に断る（検証モード・偽の tailscale・明示の opt-in は通す = `remote_isolated_serve`）
    if let Err(refusal) = crate::remote_isolated_serve::check() {
        audit_daemon_request("isolated_serve_refused", "start", None);
        return Err(refusal);
    }
    // #2613: 別の起動が daemon を起こしている途中（#2608 の印が効いている）なら、2 本目を起こさずに断る。
    // 見るのは状態を読むより前: 区間内の start は、入れ替えの途中の旧版を自分も「入れ替える相手」と
    // 読んで止めに行き子を起こす（daemon が 2 本になり、PID ファイルに載らない 1 本が残る）か、
    // 起動の途中の新版の待ち受けを見て断る前に印を上書きし、抜けるときに消す（#2608 の status が
    // stop の案内へ戻る）。稼働中の serve バイナリの食い違いで stop を勧める断りより前でもある。
    // 確かめてから印を置くまで（状態の読み取りの間）に割り込んだ起動までは防がない
    if let Some(marker) = start_blocks_request() {
        audit_refused_while_starting("daemon_start_refused", &marker);
        let now = now_epoch_secs();
        return Err(crate::RemoteRefusal::DaemonStarting { marker, now });
    }
    // 既に起動中か確認
    let status = daemon_status();
    let mut renewing: Option<u32> = None;
    if status["running"].as_bool() == Some(true) {
        let running_exe = status["serve_binary"].as_str().unwrap_or("");
        let expected = serve_binary();
        if !running_exe.is_empty() && running_exe != expected {
            return Err(crate::RemoteRefusal::DaemonServeBinaryMismatch {
                running: running_exe.to_string(),
                expected,
            });
        }
        // #2518: パスが同じでも、そのパスのファイルが daemon の起動後に差し替わっていれば
        // 旧版のコードで動いている（install の contents-swap）。**パスの文字列の一致だけで
        // 「既に起動中」と返さない** — 返すと install も GUI の再起動も daemon を入れ替えない
        if !crate::remote_generation::renewable_in_status(&status) {
            return Err(crate::RemoteRefusal::DaemonAlreadyRunning);
        }
        // pid の読み方は `stop_stale_generation` と同じ（running の応答は必ず pid を持つ）
        renewing = Some(status["pid"].as_u64().unwrap_or(0) as u32);
    }

    // #2608: ここから抜けるまで（旧版の停止 → 新版が待ち受けを開く → serve を張る → PID ファイル
    // → 起動情報）を「起こしている途中」として残す。別プロセスの status が、新版の待ち受けを
    // 「PID ファイルの無い待ち受け」（#2455）と読んで stop を案内しないため。抜けると消える
    let _starting = StartingGuard::begin(renewing);
    let renewed_from = match renewing {
        Some(_) => Some(stop_stale_generation(&status)?),
        None => None,
    };

    // stale な待ち受けの回収（PID ファイル消失 + プロセス死亡で state だけ残るケース）
    if let Some(ep) = current_endpoint() {
        if local_endpoint::probe_alive(&ep) {
            return Err(crate::RemoteRefusal::DaemonListenerBusy(ep.describe()));
        }
        eprintln!(
            "stale な待ち受けを検出しました。自動回収します: {}",
            ep.describe()
        );
        if let Some(p) = ep.socket_path() {
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_file(port_path());
    }

    let tako_bin = serve_binary();

    let mut cmd = Command::new(&tako_bin);
    // #586: GUI（リモートパネルの起動ボタン）から立てるので、console サブシステムの
    // tako CLI がコンソールウィンドウを出さないようにする。`platform::process::configure_daemon_child` は
    // Windows では何もしない（unix の setsid 相当が無い）ので、ここで塞ぐ必要がある
    tako_core::platform::process::no_console_window(&mut cmd);
    cmd.args(SERVE_ARGS)
        // #2365 の続き: 起動の前の断りは型で渡してもらう（`serve_failure_text`。下の `serve_refusal_in` が読む）
        .env(SERVE_REFUSAL_ENV, "json")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    crate::platform::process::configure_daemon_child(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| crate::RemoteRefusal::DaemonSpawnFailed(e.to_string()))?;

    // H-6: stdout から起動情報 JSON を reader thread + recv_timeout で読み取る
    let stdout = child
        .stdout
        .take()
        .ok_or(crate::RemoteRefusal::DaemonStdoutUnavailable)?;

    let info = {
        use std::sync::mpsc;
        // 起動情報が来なかったとき（読み取りの失敗・JSON の無いまま stdout が閉じた）は `None`。
        // 理由は下で子の stderr から拾うので、ここでは文を組まない（#2365）
        let (tx, rx) = mpsc::channel::<Option<Value>>();

        std::thread::Builder::new()
            .name("daemon-stdout-reader".into())
            .spawn(move || {
                use std::io::BufRead;
                let reader = std::io::BufReader::new(stdout);
                for line in reader.lines() {
                    match line {
                        Ok(line) => {
                            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                                let _ = tx.send(Some(v));
                                return;
                            }
                        }
                        Err(_) => {
                            let _ = tx.send(None);
                            return;
                        }
                    }
                }
                let _ = tx.send(None);
            })
            .map_err(|e| crate::RemoteRefusal::DaemonReaderThread(e.to_string()))?;

        // JSON を得られず stdout が閉じた（子が起動前チェックで終了した等）場合も
        // タイムアウトと同じ経路に落とし、下で stderr から実際の原因を拾って返す
        match rx.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(Some(v)) => Some(v),
            Ok(None) | Err(_) => None,
        }
    };

    let Some(info) = info else {
        // 起動情報が来なかった。子の終了を少し待ち、stderr から原因を拾う
        // （例: Tailscale 未セットアップの不足項目列挙、ポート使用中で bind 失敗）
        let status = {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            loop {
                match child.try_wait() {
                    Ok(Some(s)) => break Some(s),
                    Ok(None) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                    _ => break None,
                }
            }
        };
        if let Some(status) = status {
            let mut detail = String::new();
            if let Some(mut err) = child.stderr.take() {
                use std::io::Read as _;
                let _ = (&mut err).take(4096).read_to_string(&mut detail);
            }
            let detail = detail.trim();
            // #2365 の続き: 起動の前の断り（Tailscale の不足項目・serve の取り合いほか）は印つきの 1 行で届く。
            // 型へ戻して呼び手の表示言語で文にする（自動復帰の記録は日本語 = `into_ja`）。
            // 名前を隔離の門の `refusal` と分ける（番犬 2619 が門の断りの返し方を字面で引く）
            if let Some(serve_refusal) = serve_refusal_in(detail) {
                return Err(serve_refusal);
            }
            if !detail.is_empty() {
                // それ以外の子の stderr（旧版の子・tailscale の CLI の失敗ほか）はそのまま伝える。
                // 呼び出し側 CLI も「error: 」を付けるため、子側の接頭辞は剥がして二重化を防ぐ
                let detail = detail.strip_prefix("error: ").unwrap_or(detail);
                return Err(crate::RemoteRefusal::DaemonExitedWithMessage(
                    detail.to_string(),
                ));
            }
            return Err(crate::RemoteRefusal::DaemonExitedSilently(
                status.to_string(),
            ));
        }
        let _ = child.kill();
        // kill しただけでは終了ステータスが残る（#619）。ここでも刈り取る
        reap_daemon_child(child);
        return Err(crate::RemoteRefusal::DaemonStartTimeout);
    };

    // 子プロセスの終了ステータスを刈り取る（#619）
    reap_daemon_child(child);

    // 起動応答に serve へ使ったバイナリを含める（#432: start 直後に世代を確認できる）
    let mut info = info;
    info["serve_binary"] = json!(tako_bin);
    // 旧版を止めて起こし直したことを応答で言う（#2518。GUI の自動復帰は last_autostart へ写す）
    if let Some(pid) = renewed_from {
        info["renewed"] = json!({ "previous_pid": pid, "reason": "replaced" });
    }

    // #1485: 「ユーザーが起動していた」を残す。**起動が成った後だけ**書くので、
    // セットアップ不足で拒否された環境に意図だけが溜まることはない。
    // ここが唯一の書き手（GUI の起動ボタン / CLI / MCP はすべてこの関数を通る）
    set_desired();

    Ok(info)
}

/// 同じパスのまま差し替わった旧版の daemon を止める（#2518。`spawn_daemon` の入れ替えの前半）。
///
/// 止め方は `tako remote stop` と同じ `daemon_stop_impl`（正体を確かめてから畳ませる =
/// #329 / #1599 / #2466）。ただし **`forget_if_stopped` は通さない**: 入れ替えは利用者の
/// 「起動していた」を保ったまま行うもので、`desired` を消すと次の GUI 起動で戻らなくなる。
/// 止まったかは結果の文字列ではなく現況（`daemon_status`）で見る。止まらなければ Err で、
/// 旧版は動いたまま残る（起こし直せないのに止めて、動いていた daemon まで失わない）
fn stop_stale_generation(status: &Value) -> Result<u32, crate::RemoteRefusal> {
    let pid = status["pid"].as_u64().unwrap_or(0) as u32;
    // #2533: 入れ替えの停止も「誰が頼んだか」を残す（経路は起動を頼んだ呼び手のもの）
    audit_daemon_request("daemon_stop_requested", "renew", Some(pid));
    let stopped = daemon_stop_impl(false);
    if daemon_status()["running"].as_bool() == Some(true) {
        let why = match stopped {
            Err(e) => e,
            Ok(_) => crate::RemoteRefusal::DaemonLingersAfterStop,
        };
        return Err(crate::RemoteRefusal::DaemonRenewStopFailed {
            pid,
            why: Box::new(why),
        });
    }
    Ok(pid)
}

/// 起動した daemon 子プロセスを刈り取る専用スレッドを立てる（#619）。
///
/// `platform::process::configure_daemon_child` の `setsid()` は**セッションを切り離すだけで親子関係は
/// 変えない**。親（GUI = tako-app）は長命なので、`Child` を捨てて誰も `wait(2)` しないと
/// daemon 終了時に defunct（ゾンビ）がプロセステーブルへ残り続け、起動 / 停止のたびに溜まる。
///
/// 実害はプロセステーブルの残骸に留まらない: `kill(pid, 0)` は**ゾンビにも成功する**
/// （macOS 実測）ため、`daemon_stop` の終了待ちが「終了しない」と誤判定し、実際は
/// 停止できているのに 5 秒待って失敗を返していた（GUI の停止ボタンはそのエラーを表示する）。
///
/// 刈り取りは**起動した本人にしかできない**（`wait(2)` の対象は自分の子だけ）。CLI から
/// GUI 起動の daemon を止める経路では停止側に打つ手が無いので、刈り取りは停止側ではなく
/// 起動側のここに置く。停止側は「ゾンビ = 終了済み」と読めるようにして補う（`has_terminated`）
fn reap_daemon_child(mut child: std::process::Child) {
    let spawned = std::thread::Builder::new()
        .name("daemon-reaper".into())
        .spawn(move || {
            // stderr は起動情報の受信後は誰も読まない。パイプを持ったまま放置すると
            // daemon 側の書き込みがバッファ満杯（macOS: 64KB）で永久ブロックしうるので、
            // 終了まで捨て続ける（閉じると daemon 側が EPIPE になるため閉じない）
            if let Some(mut err) = child.stderr.take() {
                let _ = std::io::copy(&mut err, &mut std::io::sink());
            }
            // daemon の終了までブロックし、終了ステータスを回収してプロセステーブルから消す
            let _ = child.wait();
        });
    if spawned.is_err() {
        // スレッドを立てられない極端な状況。旧挙動（刈り取らない）に落ちるだけで
        // daemon 自体は動く。黙って失敗させないため診断だけ残す
        eprintln!(
            "警告: daemon 刈り取りスレッドを起動できませんでした（終了後に defunct が残ります）"
        );
    }
}

/// その pid のプロセスが生きているか。**判定は境界の 1 実装へ委譲する**（#1557）。
///
/// 以前はここに `libc::kill(pid, 0)` を直書きし、**非 unix では無条件 `false`** を
/// 返していた。Windows では生きている daemon をすべて「居ない」と読むので、
/// `daemon_status` の `running` も、pid 再利用時の誤 kill 防止
/// （[`verify_pid_identity`]）も、残骸 daemon の掃除判断も揃って誤る。
/// 境界（`tako_core::platform::process::pid_alive`）には Windows 実装
/// （`procinfo::snapshot` の在籍）が既にあるので、判定を 2 実装持たない。
///
/// 境界へ寄せると unix でも 2 点変わる。**どちらも安全側**（消さない / 撃たない）:
///
/// - `EPERM`（別ユーザーのプロセス）を「居る」と読む。旧実装は `kill` の失敗を
///   まとめて「居ない」に倒していたので、他ユーザーの pid を掴んだとき
///   `daemon_status` が state ファイルを消しに行った
/// - `pid_t` の範囲外（`u32::MAX` 等）を「居ない」と読む。旧実装の
///   `pid as libc::pid_t` は u32::MAX を -1 =「全プロセス」へ潰すので、
///   `kill` が成功して**存在しない pid が生きて見えた**
///
/// ゾンビは `pid_alive` では「居る」になるが、停止の待ち合わせは
/// [`has_terminated`] が担うのでここはこの意味論で正しい
fn is_process_alive(pid: u32) -> bool {
    tako_core::platform::process::pid_alive(pid)
}

/// プロセスが**終了済み**か（ゾンビも終了済みとして扱う。#619）。
///
/// 停止の待ち合わせはこれを使う。刈り取れない別プロセスから停止したとき
/// （GUI が起動した daemon を CLI から止める等）に、親がまだ刈り取っていない
/// ゾンビを「終了しない」と誤判定してタイムアウトするのを防ぐ
fn has_terminated(pid: u32) -> bool {
    // #1067 で境界（B5 の制御側）へ寄せた。判定は 1 実装
    crate::platform::process::has_terminated(pid)
}

/// 停止の終了待ちの上限（#619 の 5 秒）
const TERMINATION_WAIT_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);
/// 終了待ちの観測の間隔
const TERMINATION_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// 終了待ちの**結末**（#962）。
///
/// 「ゾンビを終了済みと読めたか」「タイムアウト経路へ落ちたか」は、
/// **速く返ったかどうか**（混んだ機では `/bin/ps` の fork+exec が秒単位ブロックして
/// 10 秒まで伸びる = #962 の実測）ではなくこの観測値で判る
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminationWait {
    /// 終了と読めた理由。`None` = 予算を使い切った（= タイムアウト経路）
    pub via: Option<crate::platform::process::TerminatedVia>,
    /// 抜けるまでに**挟んだ待ちの回数**（0 = 最初の観測で終了と読めた）
    pub polls: u32,
}

impl TerminationWait {
    /// 予算を使い切った（タイムアウト経路へ落ちた）か
    pub fn timed_out(self) -> bool {
        self.via.is_none()
    }
}

thread_local! {
    /// 直近の終了待ちの結末（#962 の観測口。**同じスレッドの**観測だけが見える）
    static LAST_TERMINATION_WAIT: std::cell::Cell<Option<TerminationWait>> =
        const { std::cell::Cell::new(None) };
}

/// 直近の終了待ちがどう抜けたかを返す（#962）。
///
/// `cargo test` は並列なのでスレッドローカルで持つ
/// （`.agent/conventions.md`「量を観る口の作り方」と同じ形）
pub fn last_termination_wait() -> Option<TerminationWait> {
    LAST_TERMINATION_WAIT.with(|c| c.get())
}

/// 停止要求を出したあとの終了待ち（#619 / #962）。ゾンビも終了として数える。
///
/// `budget` を使い切ったら諦めて返し、そのあとの経路（エラー / SIGKILL への
/// エスカレート）は呼び出し側が決める
fn wait_for_termination(
    pid: u32,
    budget: std::time::Duration,
    interval: std::time::Duration,
) -> TerminationWait {
    wait_for_termination_with(
        || crate::platform::process::terminated_via(pid),
        budget,
        interval,
    )
}

/// 終了待ちの本体（観測を差し替えられる形。#962）。
///
/// 観測の順序・回数は旧実装と同じ（**観測 → 期限 → 待ち**）。観測を注入できるので、
/// 「何回待ったか / どの経路で抜けたか」を実時間に依らず決定的に固定できる
fn wait_for_termination_with(
    mut observe: impl FnMut() -> Option<crate::platform::process::TerminatedVia>,
    budget: std::time::Duration,
    interval: std::time::Duration,
) -> TerminationWait {
    let deadline = std::time::Instant::now() + budget;
    let mut polls = 0u32;
    let out = loop {
        if let Some(via) = observe() {
            break TerminationWait {
                via: Some(via),
                polls,
            };
        }
        if std::time::Instant::now() >= deadline {
            break TerminationWait { via: None, polls };
        }
        std::thread::sleep(interval);
        polls += 1;
    };
    LAST_TERMINATION_WAIT.with(|c| c.set(Some(out)));
    out
}

/// PID ファイルが消えていて、停止要求を受け付けた daemon が答えた PID だけが手掛かりのときの
/// 停止（stale 経路。手掛かりの取り方は [`ask_pidless_shutdown`]。#2455）。
///
/// まず daemon 自身が畳み終えるのを待つ（何も撃たない）。予算内に終わらなければ、
/// **正体を確認できたときだけ**撃つ: 穏当な終了要求 → 最大 5 秒ポーリング → 終了しなければ
/// 強制終了（段は [`stop_verified_daemon`] の 1 実装。#1599）。確認できなければ何も撃たず
/// state も残し、中止の理由と手で確かめる手順を `Err` で返す（#1401）。
/// **止められなかったとき・pid が終わっても待ち受けが応答しているときも `Err` で state を残す**
/// （#1599 / #2455: 嘘の `stopped: true` を作らない）
fn kill_stale_daemon(
    pid: u32,
    endpoint: &local_endpoint::Endpoint,
    means: &impl StopMeans,
) -> Result<StoppedBy, crate::RemoteRefusal> {
    let mut by = StoppedBy::Shutdown;
    if means.wait(pid).timed_out() {
        // **正体確認をこの関数の中で行う**（#1401）。呼び出し側に委ねていた旧実装では、
        // 記録済みポートを再利用した無関係プロセスへ SIGTERM → 5 秒後 SIGKILL を撃てた
        // （#329 で正規経路に入れた fail-safe が stale 側には無かった）。
        // 手掛かりは PID だけ（exe と起動時刻の記録は PID ファイルと一緒に消えている）
        let info = PidInfo {
            pid,
            exe: None,
            start_time: None,
            stamp: None,
        };
        if !verify_pid_identity(&info) {
            // 確認は生きている相手にしか通らない。待ちの予算を過ぎてから確かめるまでの間に
            // 畳み終えた daemon を「確認できない」と取り違えない
            if !means.terminated(pid) {
                return Err(stale_stop_refusal(pid));
            }
        } else {
            // 撃つのは境界の終了要求だけ（#1599）。#1599 以前はここが `#[cfg(unix)]` の
            // `libc::kill` で、Windows は何も撃たずに下の掃除へ進み `stopped: true` を返していた。
            // 止まったのを観測できなければ `?` で抜けて state を残す
            by = stop_verified_daemon(pid, StopMode::Escalate, means)?;
        }
    }
    // 止めたいのは待ち受け（スマホが繋がる先）。pid が終わっても待ち受けが応答していれば、
    // 停止要求に答えたのは別のプロセスだった = 止めたことにしない（state も残す）
    if local_endpoint::probe_alive(endpoint) {
        return Err(pidless_listener_outlived(pid, endpoint));
    }
    // 畳み終えた daemon は serve の解除も済ませている。強制終了で残った serve 設定は
    // ここで回収する（到達先の記録を読むので、state の掃除より先）
    cleanup_serve_leftover();
    cleanup_state_files();
    Ok(by)
}

// --- ローカル管理クライアント（GUI / CLI / MCP → daemon の admin API。#283）---
//
// 承認・拒否は tako-app の GUI ダイアログ専用（AI フルコントロール不変条件の例外。
// `.agent/requirements.md`）。devices list / revoke は CLI / MCP にも公開する。
// 認証はローカル管理トークン（state_dir の token ファイル、0600 = 同一ユーザーのみ）。

/// admin API の要求の文。経路を名乗る（#3123: daemon は接続元の pid と合わせて、端末の変更の行の
/// `requester` へ残す）
fn admin_request_text(method: &str, path: &str, token: &str, body: Option<&Value>) -> String {
    let via = current_origin_str();
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nX-Tako-Admin: {token}\r\n\
         X-Tako-Requester-Via: {via}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// 稼働中 daemon の admin API を叩く最小 HTTP クライアント。
/// 待ち受けの実体（既定 = ループバック TCP / `TAKO_REMOTE_ENDPOINT=unix` = UDS）は
/// `platform::local_endpoint` が吸収するので、ここは HTTP/1.1 を自前で組むだけ
/// （外部依存を増やさないため）。
///
/// 断りは [`crate::RemoteRefusal`]（表示言語で文にする。#2365）。daemon が `kind` を添えて断った本文
/// （端末が登録されていない・昇格は画面からだけ）は、呼び手の表示言語で組み直す
pub fn admin_request(
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, crate::RemoteRefusal> {
    use crate::RemoteRefusal;
    // 見るのは生死だけ（#2539。`daemon_status` は表示の欄のために tailscale を起こす）
    if !daemon_running() {
        return Err(RemoteRefusal::DaemonNotRunning);
    }
    let endpoint = current_endpoint().ok_or(RemoteRefusal::DaemonEndpointUnknown)?;
    let token = std::fs::read_to_string(token_path())
        .map_err(|e| RemoteRefusal::AdminTokenRead(e.to_string()))?
        .trim()
        .to_string();

    let request = admin_request_text(method, path, &token, body);
    let response = local_endpoint::request_raw(
        &endpoint,
        &request,
        Some(std::time::Duration::from_secs(10)),
    )
    .map_err(|e| RemoteRefusal::DaemonUnreachable {
        endpoint: endpoint.describe(),
        error: e.to_string(),
    })?;
    let (head, body) = response
        .split_once("\r\n\r\n")
        .ok_or(RemoteRefusal::DaemonResponseNoHeader)?;
    let status_code: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or(RemoteRefusal::DaemonResponseNoStatus)?;
    let value: Value = if body.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(body.trim())
            .map_err(|e| RemoteRefusal::DaemonResponseParse(e.to_string()))?
    };
    if !(200..300).contains(&status_code) {
        return Err(RemoteRefusal::DaemonError {
            status: status_code,
            message: RemoteRefusal::from_admin_body(&value),
        });
    }
    Ok(value)
}

/// #1452 の A/B。`TAKO_1452_LEGACY=1` で**同一バイナリのまま**旧挙動へ戻す
/// （登録済み端末に承認待ちを返さず・依頼の起票もしない = 「送ったことに気づけない」の再現）。
///
/// **安全側のゲート（昇格の方向判定と呼び出し元の検証）はこのアームでも外れない**。
/// A/B は導線と通知のためだけのもので、権限の境界を緩める逃げ道にはしない
pub fn legacy_1452() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_1452_LEGACY").map(|v| v == "1") == Ok(true))
}

/// デバイスの role を**弱める**（CLI `tako remote devices role` / MCP / dispatch から使う）。
///
/// # ここが「AI からは上げられない」の 1 段目（#1452）
///
/// **この関数は自分で昇格を断る**。daemon 側の呼び出し元ゲート
/// （[`crate::remote_role::verify_admin_caller`]）だけに任せてはいけない:
/// MCP と CLI の IPC は **tako-app の中の dispatch** で実行されるので、そこから
/// `admin_request` を撃つと daemon には「tako-app からの接続」に見える = GUI と
/// 区別が付かない。だから**方向の判断は daemon へ行く前に済ませ**、ここには
/// `CallerCheck::NotGui` で問うた答えだけを通す。
///
/// 2 段目（daemon 側のゲート）は、この関数を通らない呼び出し —— 管理トークンを
/// 読んで直接 HTTP を撃つプロセス —— を止める。**どちらか片方では穴が残る**。
///
/// 上げる操作は tako の画面（承認ダイアログ / 設定 → リモート）が `admin_request` を
/// 直接叩く経路だけが持つ。dispatch から届くのがこの関数だけであることは
/// 番犬 `issue1452_role_grant_watchdog` がソース走査で縛る。
///
/// daemon 稼働中は admin API（接続中 WS の切断込み）、停止中はレジストリ直接編集
///
/// 断りは [`crate::RemoteRefusal`]（表示言語で文にする。#2365）
pub fn devices_set_role(device_id: &str, role_str: &str) -> Result<Value, crate::RemoteRefusal> {
    use crate::RemoteRefusal;
    let next = crate::remote_auth::DeviceRole::parse(role_str)
        .ok_or_else(|| RemoteRefusal::RoleInvalid(role_str.to_string()))?;
    let running = daemon_running();
    // 現 role は daemon 稼働中でも**同じ答え**（稼働中は admin state、停止中は
    // devices.json。どちらも `devices_list` の 1 実装が吸収する）
    let current = devices_list()?["devices"]
        .as_array()
        .and_then(|list| {
            list.iter()
                .find(|d| d["id"].as_str() == Some(device_id))
                .and_then(|d| d["role"].as_str())
                .and_then(crate::remote_auth::DeviceRole::parse)
        })
        .ok_or_else(|| RemoteRefusal::DeviceNotRegistered(device_id.to_string()))?;
    let change = crate::remote_role::classify(Some(current), next);
    // 断りの文は daemon の 403（`GrantDecision::Deny` の日本語の `message`）と同じ事実を、
    // 呼び手の表示言語で言う
    if let crate::remote_role::GrantDecision::Deny { .. } =
        crate::remote_role::decide(change, crate::remote_role::CallerCheck::NotGui)
    {
        return Err(RemoteRefusal::UpgradeRequiresGui);
    }
    if running {
        // 弱める側だけが HTTP へ行く（接続中 WS の切断と監査は daemon 側で起こる）
        return admin_request(
            "POST",
            "/api/admin/devices/role",
            Some(&json!({ "device_id": device_id, "role": next.as_str() })),
        );
    }
    let mut reg = DeviceRegistry::open_typed(&state_dir())?;
    let (device, _) = reg.set_role_typed(device_id, next, &own_change_requester())?;
    Ok(json!({
        "changed": true,
        "change": change.as_str(),
        "device": device_json(&device),
    }))
}

/// 登録済みデバイスの一覧（CLI `tako remote devices list` / MCP / GUI から使う）。
/// daemon 稼働中は admin API（接続状態込み）、停止中は devices.json を直接読む
pub fn devices_list() -> Result<Value, crate::RemoteRefusal> {
    if daemon_running() {
        return admin_request("GET", "/api/admin/state", None);
    }
    let reg = DeviceRegistry::open_typed(&state_dir())?;
    let devices: Vec<Value> = reg.devices().iter().map(device_json).collect();
    Ok(json!({ "running": false, "devices": devices, "pending": [], "connections": {} }))
}

/// デバイスの登録を失効させる（CLI `tako remote devices revoke` / MCP / GUI から使う）。
/// daemon 稼働中は admin API 経由（接続中 WS の即時切断込み）、停止中はレジストリ直接編集
pub fn devices_revoke(device_id: &str) -> Result<Value, crate::RemoteRefusal> {
    if daemon_running() {
        return admin_request(
            "POST",
            "/api/admin/devices/revoke",
            Some(&json!({ "device_id": device_id })),
        );
    }
    let mut reg = DeviceRegistry::open_typed(&state_dir())?;
    let device = reg.revoke_typed(device_id, &own_change_requester())?;
    Ok(json!({ "revoked": true, "device": device_json(&device) }))
}

/// Device を API 応答用の JSON に変換する
fn device_json(d: &crate::remote_auth::Device) -> Value {
    json!({
        "id": d.id,
        "name": d.name,
        "login": d.login,
        "node_name": d.node_name,
        "role": d.role.as_str(),
        "created_at": d.created_at,
        "last_seen": d.last_seen,
    })
}

/// ホスト名を取得する（表示用）
pub fn hostname() -> String {
    // #586: Windows の `hostname.exe` は素で起動するとコンソールウィンドウを出す
    tako_core::platform::process::no_console_window(&mut Command::new("hostname"))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

// --- tmux 直接操作 ---

const TMUX_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// 応答サイズ上限（8MB）。capture-pane の巨大出力を打ち切る
const MAX_TMUX_OUTPUT: usize = 8 * 1024 * 1024;

/// tmux コマンドをタイムアウト付きで実行する。
/// H-5: stdout/stderr を別スレッドで同時 drain して pipe deadlock を根治する。
/// pipe buffer（macOS: 64KB）を超える出力でも deadlock しない
fn tmux_output_with_timeout(
    tmux_socket: &str,
    args: &[&str],
) -> Result<std::process::Output, String> {
    use std::io::Read;

    let mut child = tako_core::tmux::tmux_command(Some(tmux_socket))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| crate::RemoteRefusal::TmuxSpawn(e.to_string()).to_string())?;

    // stdout/stderr を別スレッドで同時に drain する（H-5 pipe deadlock 対策）。
    // 子プロセスが pipe buffer いっぱいまで書いて write 待ちになっても、
    // 親が同時に読んでいるため deadlock しない
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = std::thread::Builder::new()
        .name("tmux-stdout-drain".into())
        .spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = stdout_pipe {
                let _ = (&mut pipe)
                    .take(MAX_TMUX_OUTPUT as u64)
                    .read_to_end(&mut buf);
            }
            buf
        })
        .map_err(|e| {
            crate::RemoteRefusal::TmuxDrainThread {
                stream: "stdout",
                error: e.to_string(),
            }
            .to_string()
        })?;

    let stderr_handle = std::thread::Builder::new()
        .name("tmux-stderr-drain".into())
        .spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = stderr_pipe {
                let _ = (&mut pipe)
                    .take(MAX_TMUX_OUTPUT as u64)
                    .read_to_end(&mut buf);
            }
            buf
        })
        .map_err(|e| {
            crate::RemoteRefusal::TmuxDrainThread {
                stream: "stderr",
                error: e.to_string(),
            }
            .to_string()
        })?;

    // タイムアウト付きで子プロセスの終了を待つ
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if start.elapsed() > TMUX_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(crate::RemoteRefusal::TmuxTimeout {
                        command: args.first().unwrap_or(&"").to_string(),
                        secs: TMUX_TIMEOUT.as_secs(),
                    }
                    .to_string());
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(crate::RemoteRefusal::TmuxWait(e.to_string()).to_string());
            }
        }
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();

    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// tmux バックエンドから全セッション・ペイン情報を取得して JSON 配列に変換する。
/// PWA が期待する `{ panes: [...] }` のフラット形式を返す
fn tmux_list_panes(tmux_socket: &str) -> Value {
    let sessions = tako_core::tmux::list_sessions(Some(tmux_socket));
    let mut panes = Vec::new();

    for sess in &sessions {
        for win in &sess.windows {
            // 各 window の各 pane を取得
            let pane_list = tmux_list_window_panes(tmux_socket, &sess.name, win.index);
            for (pane_idx, _pane_tty) in pane_list.iter().enumerate() {
                // ペイン ID = "session:window.pane" の文字列表現
                let pane_id = format!("{}:{}.{}", sess.name, win.index, pane_idx);
                panes.push(json!({
                    "id": pane_id,
                    "session": sess.name,
                    "window": win.index,
                    "pane_index": pane_idx,
                    "title": if win.active && pane_idx == 0 {
                        format!("{} ({})", sess.name, win.name)
                    } else {
                        format!("{}:{}.{}", sess.name, win.name, pane_idx)
                    },
                    "state": if sess.attached { "active" } else { "idle" },
                }));
            }
        }
    }

    json!({ "panes": panes })
}

/// tmux バックエンドから全セッション・ペイン情報を v2 API 形式で返す。
/// IPC 不在時のフォールバック用（#424: v1 形式では role / agent_type がなく
/// master/worker の識別ができなかった）。
/// `live` の対話型 claude が動いているセッションは agent_type=claude + session_id を
/// 付与する（#439: app 不在でもチャットビューを提供できる）
fn tmux_list_panes_v2(
    tmux_socket: &str,
    live: &HashMap<String, crate::agents::LiveClaudeSession>,
) -> Value {
    let sessions = tako_core::tmux::list_sessions(Some(tmux_socket));
    let mut panes = Vec::new();

    for sess in &sessions {
        let live_session = live.get(&sess.name);
        for win in &sess.windows {
            let pane_list = tmux_list_window_panes(tmux_socket, &sess.name, win.index);
            for (pane_idx, _pane_tty) in pane_list.iter().enumerate() {
                let pane_id = format!("{}:{}.{}", sess.name, win.index, pane_idx);
                let title = if win.active && pane_idx == 0 {
                    format!("{} ({})", sess.name, win.name)
                } else {
                    format!("{}:{}.{}", sess.name, win.name, pane_idx)
                };
                let agent_type = if live_session.is_some_and(|l| l.interactive) {
                    "claude"
                } else {
                    "plain"
                };
                let mut entry = json!({
                    "id": pane_id,
                    "title": title,
                    "role": "",
                    "agent_type": agent_type,
                    "state": if sess.attached { "running" } else { "idle" },
                    "surface": "background",
                    "position": format!("{}/{}", pane_idx + 1, pane_list.len()),
                    "tmux_target": pane_id,
                });
                if let Some(l) = live_session {
                    entry["session_id"] = json!(l.session_id);
                }
                panes.push(entry);
            }
        }
    }

    panes_v2_body(panes, false)
}

/// `/api/v2/panes` の応答の最上位（2 経路で同じ形）。`app_connected` = GUI と繋がって引いた一覧か
/// （#3121: GUI 不在の一覧は ID の形が違うので、PWA はそこに無いことを閉じた証拠にしない）
fn panes_v2_body(panes: Vec<Value>, app_connected: bool) -> Value {
    json!({ "panes": panes, "api_version": 2, "app_connected": app_connected })
}

/// tmux の特定 window 内のペイン一覧を取得する
fn tmux_list_window_panes(tmux_socket: &str, session: &str, window: u32) -> Vec<String> {
    let target = tako_core::tmux::exact_target(&format!("{session}:{window}"));
    match tmux_output_with_timeout(
        tmux_socket,
        &["list-panes", "-t", &target, "-F", "#{pane_tty}"],
    ) {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(|l| l.to_string())
            .collect(),
        _ => vec![],
    }
}

/// capture-pane の引数を組み立てる。
/// `ansi` = true で `-e`（色・属性のエスケープシーケンス付き。xterm.js 描画用）、
/// `history_lines` = Some(N) で `-S -N`（履歴を N 行さかのぼって含める）
fn capture_pane_args(target: &str, ansi: bool, history_lines: Option<u32>) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "capture-pane".into(),
        "-t".into(),
        target.into(),
        "-p".into(),
    ];
    if ansi {
        args.push("-e".into());
    }
    if let Some(n) = history_lines {
        args.push("-S".into());
        args.push(format!("-{n}"));
    }
    args
}

/// tmux の特定ペインの画面内容を取得する
fn tmux_capture_pane(
    tmux_socket: &str,
    target: &str,
    ansi: bool,
    history_lines: Option<u32>,
) -> Result<Vec<String>, String> {
    let args = capture_pane_args(target, ansi, history_lines);
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let output = tmux_output_with_timeout(tmux_socket, &arg_refs)?;
    if !output.status.success() {
        return Err(crate::RemoteRefusal::TmuxCaptureFailed(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
        .to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|l| l.to_string())
        .collect())
}

/// ペインのカーソル位置とサイズを取得する（cursor_x, cursor_y, pane_width, pane_height）。
/// 取得失敗時は None（screen API はカーソル無しで応答を続行する）
fn tmux_pane_geometry(tmux_socket: &str, target: &str) -> Option<(u32, u32, u32, u32)> {
    let output = tmux_output_with_timeout(
        tmux_socket,
        &[
            "display-message",
            "-p",
            "-t",
            target,
            "#{cursor_x} #{cursor_y} #{pane_width} #{pane_height}",
        ],
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut it = text.split_whitespace();
    let x = it.next()?.parse().ok()?;
    let y = it.next()?.parse().ok()?;
    let w = it.next()?.parse().ok()?;
    let h = it.next()?.parse().ok()?;
    Some((x, y, w, h))
}

/// ペイン target（`sess:0.1`）から window target（`sess:0`）を導出する
fn window_target_of(pane_target: &str) -> String {
    pane_target
        .rsplit_once('.')
        .map(|(w, _)| w.to_string())
        .unwrap_or_else(|| pane_target.to_string())
}

/// tmux window を指定サイズへリサイズする（`resize-window -x -y`。window-size は manual になる）
fn tmux_resize_window(
    tmux_socket: &str,
    window_target: &str,
    cols: u32,
    rows: u32,
) -> Result<(), String> {
    let cols_s = cols.to_string();
    let rows_s = rows.to_string();
    let output = tmux_output_with_timeout(
        tmux_socket,
        &[
            "resize-window",
            "-t",
            window_target,
            "-x",
            &cols_s,
            "-y",
            &rows_s,
        ],
    )?;
    if !output.status.success() {
        return Err(format!(
            "tmux resize-window がエラー: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

/// tmux window の manual サイズを解除しサーバー既定へ戻す
fn tmux_reset_window_size(tmux_socket: &str, window_target: &str) -> Result<(), String> {
    let output = tmux_output_with_timeout(
        tmux_socket,
        &[
            "set-window-option",
            "-t",
            window_target,
            "-u",
            "window-size",
        ],
    )?;
    if !output.status.success() {
        return Err(format!(
            "tmux set-window-option がエラー: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

// --- HTTP サーバー ---

/// daemon 起動時に base_url から設定される許可 origin（#287 P1: cross-origin 遮断）。
/// `Access-Control-Allow-Origin: *` を廃止し、この値のみをエコーする
static CORS_ALLOWED_ORIGIN: OnceLock<String> = OnceLock::new();

fn cors_headers() -> Vec<tiny_http::Header> {
    let origin = CORS_ALLOWED_ORIGIN
        .get()
        .map(|s| s.as_str())
        .unwrap_or("null");
    vec![
        tiny_http::Header::from_bytes(&b"Access-Control-Allow-Origin"[..], origin.as_bytes())
            .expect("固定ヘッダ"),
        // #1084 の `PUT`（保存）と #1451 の `DELETE`（ショートカットの削除）を含める。
        // PWA は daemon 自身から配信される = 同一オリジンなので実際には効かないが、
        // **実装しているメソッドと名乗るメソッドを食い違わせない**
        tiny_http::Header::from_bytes(
            &b"Access-Control-Allow-Methods"[..],
            &b"GET, POST, PUT, DELETE, OPTIONS"[..],
        )
        .expect("固定ヘッダ"),
        tiny_http::Header::from_bytes(
            &b"Access-Control-Allow-Headers"[..],
            &b"Authorization, Content-Type"[..],
        )
        .expect("固定ヘッダ"),
        tiny_http::Header::from_bytes(&b"Vary"[..], &b"Origin"[..]).expect("固定ヘッダ"),
    ]
}

/// Origin ヘッダを base_url と照合する（#287 P1: cross-origin 遮断）。
/// - Origin 欠落 = 同一 origin のブラウザリクエストまたは非ブラウザ（CLI 等）→ 許可
/// - Origin が base_url と一致 → 許可
/// - Origin が base_url と不一致 → 拒否（evil origin）
fn check_request_origin(ctx: &DaemonCtx, request: &tiny_http::Request) -> Result<(), String> {
    if let Some(origin) = header_value(request, "origin") {
        let allowed = ctx.base_url.trim_end_matches('/');
        let given = origin.trim_end_matches('/');
        if !given.eq_ignore_ascii_case(allowed) {
            return Err(crate::RemoteRefusal::OriginNotAllowed(origin).to_string());
        }
    }
    Ok(())
}

fn respond(request: tiny_http::Request, status: u16, body: Option<String>) {
    respond_inner(request, status, body, false);
}

/// 断りを `{"error": …}` の本文で返す（#2365 の続き）。文は daemon の表示言語（起動時に設定から
/// 決まる = #1077）。handler 群は日本語の固定文を直に書かず、ここへ [`crate::RemoteRefusal`] を渡す
fn refuse(request: tiny_http::Request, status: u16, refusal: crate::RemoteRefusal) {
    respond(request, status, Some(refusal.http_body().to_string()));
}

/// `Transfer-Encoding` 付きの要求の断り（#3110）。本文を読まずに 411 + `Connection: close` で返し、接続を畳む
/// （`remote_http_send::respond_closing`）。audit.log へは経路だけを残す（クエリ・ヘッダ・接続元は載せない）
fn refuse_transfer_encoding(request: tiny_http::Request, route: &str) {
    audit_serve("http_transfer_encoding_refused", json!({ "route": route }));
    let body = crate::RemoteRefusal::TransferEncodingNotAccepted
        .http_body()
        .to_string();
    if let Err(e) = crate::remote_http_send::respond_closing(request, &cors_headers(), Some(&body))
    {
        eprintln!("remote 応答の送信に失敗: {e}");
    }
}

/// M-4: 機密データを含む応答。Cache-Control: no-store, private を付与する
fn respond_sensitive(request: tiny_http::Request, status: u16, body: Option<String>) {
    respond_inner(request, status, body, true);
}

fn respond_inner(request: tiny_http::Request, status: u16, body: Option<String>, no_cache: bool) {
    let cors = cors_headers();
    let result = match body {
        Some(body) => {
            let ct = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
                .expect("固定ヘッダ");
            let mut resp = tiny_http::Response::from_string(body)
                .with_header(ct)
                .with_status_code(status);
            for h in cors {
                resp = resp.with_header(h);
            }
            if no_cache {
                resp = resp.with_header(
                    tiny_http::Header::from_bytes(&b"Cache-Control"[..], &b"no-store, private"[..])
                        .expect("固定ヘッダ"),
                );
            }
            crate::remote_http_send::respond(request, resp)
        }
        None => {
            let mut resp = tiny_http::Response::empty(status);
            for h in cors {
                resp = resp.with_header(h);
            }
            crate::remote_http_send::respond(request, resp)
        }
    };
    if let Err(e) = result {
        eprintln!("remote 応答の送信に失敗: {e}");
    }
}

fn content_type_for(path: &str) -> &'static [u8] {
    if path.ends_with(".html") {
        b"text/html; charset=utf-8"
    } else if path.ends_with(".js") {
        b"application/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        b"text/css; charset=utf-8"
    } else if path.ends_with(".json") {
        b"application/json; charset=utf-8"
    } else if path.ends_with(".svg") {
        b"image/svg+xml"
    } else if path.ends_with(".png") {
        b"image/png"
    } else {
        b"application/octet-stream"
    }
}

fn serve_embedded(request: tiny_http::Request, asset_path: &str) {
    let file_path = if asset_path.is_empty() || asset_path == "/" {
        "index.html"
    } else {
        asset_path.trim_start_matches('/')
    };
    let data = PwaAssets::get(file_path).or_else(|| PwaAssets::get("index.html"));
    match data {
        Some(content) => {
            let ct_path = if PwaAssets::get(file_path).is_some() {
                file_path
            } else {
                "index.html"
            };
            let ct = tiny_http::Header::from_bytes(&b"Content-Type"[..], content_type_for(ct_path))
                .expect("固定ヘッダ");
            let resp = tiny_http::Response::from_data(content.data.to_vec()).with_header(ct);
            let _ = crate::remote_http_send::respond(request, resp);
        }
        None => {
            let _ = crate::remote_http_send::respond(request, tiny_http::Response::empty(404));
        }
    }
}

fn header_value(request: &tiny_http::Request, name: &'static str) -> Option<String> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str().to_string())
}

/// リクエストボディを JSON として読む（サイズ上限つき）
fn read_json_body(request: &mut tiny_http::Request) -> Result<Value, String> {
    use std::io::Read as _;
    let mut body = String::new();
    request
        .as_reader()
        .take(MAX_BODY_BYTES)
        .read_to_string(&mut body)
        .map_err(|_| crate::RemoteRefusal::BodyUnreadable.to_string())?;
    if body.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&body)
        .map_err(|e| crate::RemoteRefusal::BodyJsonInvalid(e.to_string()).to_string())
}

// --- WebSocket（画面プッシュ専用チャンネル） ---
//
// `GET /ws?pane=<id>` を WebSocket にアップグレードし、ペインの「中身」を
// サーバー側からプッシュする（Issue #63 の再設計）:
//
// - 接続時: `{"type":"init", history, screen, cursor, size}` —
//   スクロールバック履歴（最大 WS_INIT_HISTORY 行）+ 現画面 + カーソル位置（ANSI 付き）
// - 以後 250ms 間隔の差分検知: `{"type":"update", pushed, screen, cursor}` —
//   `pushed` = 前回以降に履歴へ押し出された行（`#{history_size}` の増分で検出）、
//   `screen` = 現画面。クライアントは pushed を履歴ビューへ追記し、screen を置き換える
//   ことで、履歴とライブ画面を 1 本の連続スクロールとして再構成できる
// - 履歴の減少（clear-history）・ペインサイズ変化・押し出し量が大きすぎる場合は
//   init を再送してクライアント側を作り直す
//
// このチャンネルは読み取り専用で、**ペインのサイズ・表示状態には一切影響を与えない**
// （PC 非破壊の絶対原則。旧実装の cols/rows 自動リサイズは廃止）。
// 操作系（input / close / resize）は既存 REST を使う設計（プッシュ専用の一方向）。
// tiny_http の upgrade が返すソケットは中身の見えない箱で、そのままでは read タイムアウトを
// 設定できないため、接続後にクライアントからの受信を**待つ**設計にはしない。認証は
// ハンドシェイクの HTTP ヘッダで完結させている。受信は Close / Ping を拾うためだけに、
// 送り出しの合間に短い待ちで読む（#3047。ソケットを接続の 4 つ組から引き当てられたときだけ =
// unix のループバック TCP。書き込みの期限・購読キューの上限とあわせて `remote_ws_feed` 参照）。

/// WS サブプロトコル名。ブラウザの WebSocket API は任意ヘッダを付けられないため、
/// クライアントは `new WebSocket(url, ["tako-remote", "token.<TOKEN>"])` の
/// サブプロトコル列でトークンを渡す（Sec-WebSocket-Protocol ヘッダに乗る）
pub(crate) const WS_PROTOCOL: &str = "tako-remote";
/// 画面差分のポーリング間隔
const WS_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);
/// 無変化時のキープアライブ送信間隔（プロキシの idle 切断対策）
const WS_KEEPALIVE: std::time::Duration = std::time::Duration::from_secs(15);
/// init で送るスクロールバック履歴の最大行数。update の押し出し行がこれを超えた場合も
/// init を再送する（250ms にこれ以上流れる出力は差分として追う価値が薄い）
const WS_INIT_HISTORY: u64 = 2000;
/// update で押し出し行を取り直すときの余裕行数。1 回目の観測と取り直しの間に
/// さらに出力が進んでも取りこぼさないためのマージン
const WS_PUSH_MARGIN: u64 = 50;

/// リクエストが WebSocket アップグレードかどうか
fn is_ws_upgrade(request: &tiny_http::Request) -> bool {
    header_value(request, "upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
}

/// ペインの一貫スナップショット。`display-message` と `capture-pane` を 1 回の
/// tmux コマンドシーケンス（`;` 連結）で実行した結果で、`history_size` と行内容の
/// 間に別コマンドが挟まらない（250ms ポーリング間の race を最小化する）
struct PaneSnapshot {
    /// スクロールバックに積まれている総行数（`#{history_size}`）
    history_size: u64,
    cursor_x: u32,
    cursor_y: u32,
    cols: u32,
    rows: u32,
    /// capture-pane の出力行。先頭 `history_lines` 行が履歴、残りが現画面
    /// （tmux は画面下端の連続空行をトリムして返すことがあるため、
    /// 画面部分の行数は rows 以下になりうる）
    lines: Vec<String>,
    /// lines のうち履歴部分の行数（= min(history_size, 要求した履歴行数)）
    history_lines: usize,
}

impl PaneSnapshot {
    fn history(&self) -> &[String] {
        &self.lines[..self.history_lines]
    }
    fn screen(&self) -> &[String] {
        &self.lines[self.history_lines..]
    }
    /// 画面内容 + カーソルのハッシュ（update の差分検知用）
    fn screen_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.screen().hash(&mut h);
        (self.cursor_x, self.cursor_y).hash(&mut h);
        h.finish()
    }
}

/// display-message + capture-pane を 1 回の tmux 呼び出しで実行し、
/// 一貫したスナップショットを取得する。`history_back` > 0 なら履歴を
/// 最大その行数さかのぼって含める（0 なら現画面のみ）
fn ws_snapshot(tmux_socket: &str, target: &str, history_back: u64) -> Result<PaneSnapshot, String> {
    let start = format!("-{history_back}");
    let mut args = vec![
        "display-message",
        "-p",
        "-t",
        target,
        "#{history_size} #{cursor_x} #{cursor_y} #{pane_width} #{pane_height}",
        ";",
        "capture-pane",
        "-e",
        "-p",
        "-t",
        target,
    ];
    if history_back > 0 {
        args.push("-S");
        args.push(&start);
    }
    let output = tmux_output_with_timeout(tmux_socket, &args)?;
    if !output.status.success() {
        return Err(format!(
            "tmux display-message;capture-pane がエラー: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    parse_snapshot(&String::from_utf8_lossy(&output.stdout), history_back)
}

/// ws_snapshot の出力パース。1 行目がメタ
/// （`history_size cursor_x cursor_y pane_width pane_height`）、2 行目以降が
/// capture-pane の行。先頭 min(history_size, history_back) 行が履歴部分
fn parse_snapshot(raw: &str, history_back: u64) -> Result<PaneSnapshot, String> {
    let mut it = raw.lines();
    let meta = it.next().ok_or("スナップショット出力が空")?;
    let mut m = meta.split_whitespace();
    let mut next_num = |name: &str| -> Result<u64, String> {
        m.next()
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or_else(|| format!("スナップショットのメタ行に {name} が無い: {meta}"))
    };
    let history_size = next_num("history_size")?;
    let cursor_x = next_num("cursor_x")? as u32;
    let cursor_y = next_num("cursor_y")? as u32;
    let cols = next_num("pane_width")? as u32;
    let rows = next_num("pane_height")? as u32;
    let lines: Vec<String> = it.map(|l| l.to_string()).collect();
    let history_lines = (history_size.min(history_back) as usize).min(lines.len());
    Ok(PaneSnapshot {
        history_size,
        cursor_x,
        cursor_y,
        cols,
        rows,
        lines,
        history_lines,
    })
}

/// 前回送信時の状態（update の差分基準）
struct WsPrevState {
    history_size: u64,
    size: (u32, u32),
    screen_hash: u64,
}

/// URL のクエリ文字列から指定キーの値を取り出す（`/path?ansi=1&lines=200` の類）
fn query_param(url: &str, key: &str) -> Option<String> {
    let qs = url.split_once('?')?.1;
    for pair in qs.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            return Some(urlencoding::decode(v));
        }
    }
    None
}

/// URL パスからセッション ID を抽出する
/// （`/api/sessions/<uuid>/messages` → Some("<uuid>")）
fn extract_session_id(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.splitn(5, '/').collect();
    // ["", "api", "sessions", "<id>", "messages"]
    if parts.len() >= 5 && parts[1] == "api" && parts[2] == "sessions" && parts[4] == "messages" {
        let id = urlencoding::decode(parts[3]);
        if !id.is_empty() {
            return Some(id);
        }
    }
    None
}

/// URL パスからペイン ID を抽出する（`/api/panes/session%3A0.1/screen` → Some("session:0.1")）
fn extract_pane_target(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.splitn(5, '/').collect();
    // ["", "api", "panes", "<id>", "screen"]
    if parts.len() >= 4 && parts[1] == "api" && parts[2] == "panes" {
        let id = urlencoding::decode(parts[3]);
        if !id.is_empty() {
            return Some(id);
        }
    }
    None
}

// --- dispatch 統合版ハンドラ（#281 H-7）---

/// tako app へ IPC で 1 往復する（#1079: ファイル API が app へ問い合わせる経路）。
///
/// **届かなかったときだけ**接続を落として次回の再接続に任せる（#1084）。
/// app が理由つきで断っただけで捨てると、`IPC_RECONNECT_INTERVAL`（5 秒）のあいだ
/// ファイル API がまるごと 503 になる = **保存の競合 1 回で読み出しまで死ぬ**
/// （実 SSH の通し検証で 7 連続 503 を実測）。書き込み経路では dispatch が
/// 「競合」「プレビューでない」「保存できない」を日常的に返すので、
/// #1078 が用意した種別つきの経路（`request_checked`）を通す
fn app_request(
    app_conn: &Arc<RwLock<AppConnection>>,
    req: crate::protocol::Request,
) -> Result<Value, String> {
    with_app_ipc(app_conn, |conn| {
        let client = conn.get().ok_or_else(|| {
            crate::RemoteRefusal::AppNotRunning(crate::remote_refusal::AppVia::Plain).to_string()
        })?;
        match client.request_checked(req) {
            Ok(v) => Ok(v),
            // app が答えた = 接続は健全。理由だけ返す
            Err(AppCallError::Rejected { message, .. }) => Err(message),
            Err(AppCallError::Transport(e)) => {
                conn.invalidate();
                Err(e)
            }
        }
    })
    .map_err(|_| crate::RemoteRefusal::Internal.to_string())?
}

/// IPC 経由でペイン一覧を取得し、マッピングを更新する。
/// 成功時は List 応答全体を返す
fn refresh_pane_mapping(
    app_conn: &Arc<RwLock<AppConnection>>,
    pane_mapping: &Arc<RwLock<PaneMapping>>,
) -> Option<Value> {
    let list = with_app_ipc(app_conn, |conn| {
        let client = conn.get()?;
        match client.request(crate::protocol::Request::List) {
            Ok(list) => Some(list),
            Err(_) => {
                conn.invalidate();
                None
            }
        }
    })
    .ok()
    .flatten()?;
    // マッピングの更新は IPC のロックの**外**で行う（別の錠を往復の間ずっと
    // 握らないため。#1403）
    if let Ok(mut mapping) = pane_mapping.write() {
        mapping.update_from_list(&list);
    }
    Some(list)
}

/// pane パラメータ（数値 PaneId または tmux ターゲット）を tmux ターゲットに解決する。
/// 数値 PaneId の場合はキャッシュを参照し、未ヒットなら IPC List で更新してから再試行する。
/// tmux ターゲット形式（`:` を含む）ならそのまま返す。
/// 解決できなければ None（#423/#426: v2 API が返す数値 ID への対応）
fn resolve_pane_param(
    pane_param: &str,
    app_conn: &Arc<RwLock<AppConnection>>,
    pane_mapping: &Arc<RwLock<PaneMapping>>,
) -> Option<String> {
    if pane_param.contains(':') {
        return Some(pane_param.to_string());
    }
    if let Ok(mapping) = pane_mapping.read() {
        if let Some(target) = mapping.resolve_tmux_target(pane_param) {
            return Some(target);
        }
    }
    refresh_pane_mapping(app_conn, pane_mapping);
    pane_mapping
        .read()
        .ok()
        .and_then(|m| m.resolve_tmux_target(pane_param))
}

/// List 応答をリモート API v2 形式に変換する。
/// agent 種別・タイトル・role・cwd・タブ内位置・モデル・状態・session_id を含むペイン情報。
/// `live` は agents::live_claude_sessions_by_backend の一括解決マップ
/// （バックエンドセッション → 稼働中 claude セッション）。
/// role が消失したペイン（#439: 復元・handoff・手動 resume 後の master が典型）でも、
/// live 解決（pid 祖先 = 実プロセスの存在証明）が interactive claude を示せば
/// agent_type を claude として扱う
fn list_to_api_v2(list: &Value, live: &HashMap<String, crate::agents::LiveClaudeSession>) -> Value {
    let mut panes = Vec::new();
    let tabs = list["tabs"].as_array().cloned().unwrap_or_default();
    for tab in &tabs {
        let tab_title = tab["title"].as_str().unwrap_or("");
        let tab_id = tab["id"].as_u64().unwrap_or(0);
        let tab_panes = tab["panes"].as_array().cloned().unwrap_or_default();
        let total_panes = tab_panes.len();
        for (idx, pane) in tab_panes.iter().enumerate() {
            let id = pane["id"].as_u64().unwrap_or(0);
            let role = pane["role"].as_str().unwrap_or("");
            let title = pane["title"].as_str().unwrap_or("");
            let cwd = pane["cwd"].as_str();
            let state = pane["state"].as_str().unwrap_or("unknown");
            let surface = pane["surface"].as_str().unwrap_or("background");

            // session_id + model: live 解決 → sessions カタログの順でペインに紐づく情報を解決
            let live_session = pane["tmux_session"]
                .as_str()
                .filter(|s| !s.is_empty())
                .and_then(|s| live.get(s));
            let (session_id, model) = resolve_pane_session_info(id, live_session);

            // agent 種別の推定: role から判定（master/solo/worker は同一ロジック）。
            // role が無くても live の対話型 claude が動いていれば claude（#439）
            let has_agent_role = role.contains("master")
                || role.contains("solo")
                || role.starts_with("orchestrator-worker");
            let agent_type = if has_agent_role {
                if role.contains("codex") {
                    "codex"
                } else if role.contains("agy") {
                    "agy"
                } else {
                    "claude"
                }
            } else if live_session.is_some_and(|l| l.interactive)
                || pane["osc_title"]
                    .as_str()
                    .is_some_and(|t| t.contains("claude"))
            {
                "claude"
            } else {
                "plain"
            };

            // タブ内位置（1/N 形式）
            let position = format!("{}/{}", idx + 1, total_panes);

            // tmux ターゲット: WS / screen API で数値 PaneId の代わりに使う
            let tmux_target = pane["tmux_session"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| format!("{s}:0.0"));

            let mut entry = json!({
                "id": id,
                "title": title,
                "role": role,
                "agent_type": agent_type,
                "cwd": cwd,
                "state": state,
                "surface": surface,
                "position": position,
                "tab_id": tab_id,
                "tab_title": tab_title,
                "cols": pane["cols"],
                "rows": pane["rows"],
                "focused": pane["focused"],
                "tmux_target": tmux_target,
            });
            if let Some(sid) = session_id {
                entry["session_id"] = json!(sid);
            }
            if let Some(m) = model {
                entry["model"] = json!(m);
            }
            panes.push(entry);
        }
    }
    panes_v2_body(panes, true)
}

/// ペイン一覧の各エントリへ Remote Control の公式リンクを付ける（#1069）。
///
/// **`/api/v2/panes` の 2 経路（app 経由 / app 不在の tmux 直読み）と `/api/agents` が
/// 同じ 1 実装を通る**ので、PWA がどの経路の応答を読んでも値が食い違わない。
/// 判定は transcript の読み取りだけ（プロセスを起こさない）
fn attach_remote_links(result: &mut Value) {
    let Some(panes) = result["panes"].as_array_mut() else {
        return;
    };
    for pane in panes {
        let agent = pane["agent_type"].as_str().unwrap_or("plain");
        // 素のシェルには会話が無いので何も付けない（`plain` に理由を出しても意味がない）
        if agent == "plain" {
            continue;
        }
        let session_id = pane["session_id"].as_str();
        let link = crate::claude_remote_link::link_for_agent_session(agent, session_id);
        // #1077: 案内コマンドを具体形で出すために opt-in の所在を role から解く
        // （master / solo は設定ファイルの置き場が別なので混ぜられない）
        let hint = crate::claude_remote_link::ProfileHint::from_role(
            pane["role"].as_str().unwrap_or_default(),
        );
        pane["remote_link"] = link.to_json_with_profile(hint);
    }
}

/// ペインの session_id と model を解決する（#284）。
/// live 解決（agents pid 祖先の一括マップ）→ sessions カタログの順で探す
fn resolve_pane_session_info(
    pane_id: u64,
    live_session: Option<&crate::agents::LiveClaudeSession>,
) -> (Option<String>, Option<String>) {
    let session_id = live_session.map(|l| l.session_id.clone()).or_else(|| {
        let id_str = pane_id.to_string();
        crate::sessions::resolve_session_for_pane(&id_str)
    });
    let model = session_id.as_ref().and_then(|sid| {
        let catalog = crate::sessions::SessionCatalog::load().ok()?;
        catalog.entries.get(sid)?.model.clone()
    });
    (session_id, model)
}

/// 各ペインの画面を **1 回だけ**キャプチャし、カード表示に要る情報を付与する。
///
/// - `permission_dialog: {command, options, highlighted}`（agent ペインのみ。#425）
/// - `preview: [String]` — TUI のクロムを落とした中身のスニペット（#621）
/// - `activity: "permission" | "busy" | "error" | "idle"`（agent ペインのみ。#621）
/// - `error: {kind, detail, recommended_action}` — 異常停止時（#157 と同じ形）
///
/// 承認待ちの判定は transcript の推定ではなく**画面のダイアログ実在**を正とする
/// （transcript は「ツール実行中」と「承認待ち停止」を区別できない。auto mode の
/// 実行中ウィンドウで誤って承認カードが出ていた根因）。
///
/// `preview` をここで作るのは、PWA が「ペイン一覧 + ペインごとの screen」で
/// N+1 リクエストを打っていたのをやめるため。キャプチャ回数はむしろ減る
/// （旧: agent ぶんのダイアログ検知 + 全ペインぶんの screen API → 新: 全ペイン 1 回）。
/// `capture` は tmux ターゲット → 画面行（テスト差し替え用）
fn attach_card_summaries(result: &mut Value, capture: impl Fn(&str) -> Option<Vec<String>>) {
    let Some(panes) = result["panes"].as_array_mut() else {
        return;
    };
    for pane in panes {
        let is_agent = pane["agent_type"].as_str().unwrap_or("plain") != "plain";
        let Some(target) = pane["tmux_target"]
            .as_str()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        // キャプチャ失敗時はフィールドごと省く。PWA は preview 欠落を見て
        // 従来どおり screen API へフォールバックする
        let Some(lines) = capture(&target) else {
            continue;
        };
        let dialog = if is_agent {
            crate::claude_tui::detect_permission_dialog(&lines)
        } else {
            None
        };
        if let Some(dialog) = &dialog {
            pane["permission_dialog"] = json!({
                "command": dialog.command,
                "options": dialog.options,
                "highlighted": dialog.highlighted,
            });
        }
        let summary = crate::remote_preview::summarize(&lines, is_agent, dialog.is_some());
        if let Some(obj) = summary.as_object() {
            for (key, value) in obj {
                pane[key.as_str()] = value.clone();
            }
        }
    }
}

/// カード用の画面キャプチャ（履歴なし・色なしの現在画面 1 枚）。
/// v2 ペイン一覧の `tmux_target` をそのまま使い、**セッション名の完全一致**にする
/// （前方一致のままだと別セッションを掴む）。形はターゲット構文の境界
/// （`tako_core::tmux::exact_target`。#866）が決める。
/// tmux-only モードの `session:win.pane` 形式もそのまま解決できる
fn capture_pane_for_card(tmux_socket: &str, target: &str) -> Option<Vec<String>> {
    tmux_capture_pane(
        tmux_socket,
        &tako_core::tmux::exact_target(target),
        false,
        None,
    )
    .ok()
}

/// tmux ターゲット（`session:0.0` / `session`）からセッション名部分を取り出す。
/// dispatch の tmux_session フィールドはセッション名を期待する（deliver 系が
/// `={session}:` を組み立てるため、`:0.0` が残ると can't find pane になる。#428）
fn session_name_of(target: &str) -> String {
    target.split(':').next().unwrap_or(target).to_string()
}

/// `/api/me` の応答へ daemon の表示言語（`ja` / `en`）を載せる（#3120）。PWA は daemon の断りの文
/// （`error`）を表示に使うだけで言語の判定を持たないので、応答が無かった・ペインが閉じられたのように
/// **daemon の文が無い場面**で PWA が組む文の言語をこれで選ぶ（`web/tako-remote/src/i18n.js`）。
/// 登録済み / 未登録のどちらの枝にも載せる（ペアリング画面も同じ言語で出せる）
fn insert_display_lang(body: &mut Value, lang: tako_core::i18n::Lang) {
    if let Some(obj) = body.as_object_mut() {
        obj.insert("lang".into(), json!(lang.as_str()));
    }
}

/// スマホの入力（`/api/panes/<id>/input`）の応答（#2050）。送らなかった（確認の段で鍵らしき文字が
/// 当たった）ときは 409 と伏せ字を返し、PWA が「送る / やめる」を出す。警告だけの段で送ったときは
/// 200 に伏せ字の警告を添える。**本文は載せない**（dispatch の応答も伏せ字だけ）
fn input_reply(reply: &Value) -> (u16, Value) {
    if reply["sent"] == json!(false) && reply.get("paste_guard").is_some() {
        return (
            409,
            json!({
                "error": crate::RemoteRefusal::InputSecretSuspected.to_string(),
                "paste_guard": reply["paste_guard"],
            }),
        );
    }
    match reply.get("paste_guard") {
        Some(warning) => (200, json!({ "ok": true, "paste_guard": warning })),
        None => (200, json!({ "ok": true })),
    }
}

/// A/B: #2765 前へ戻す（スマホの `{keys}` をキー名の文字のまま `Send` の本文で打つ・断りで接続を捨てる）
pub const KEYS_LEGACY_ENV: &str = "TAKO_2765_LEGACY";

/// スマホの `{keys}` を #2765 前の形で送るか。要求のたびに読む（daemon を立て直さずに切り替えられる）
fn keys_legacy() -> bool {
    env_on(KEYS_LEGACY_ENV)
}

/// `{keys}` の名前の列（#2765）。空白で区切った 1 語ずつがキー名（#42 の `tmux send-keys` と同じ綴り =
/// `"C-c C-c"` は 2 回）。語彙の正本は `tako_core::backend::key_name_bytes`（dispatch の `SendKeys` が
/// 名前をバイト列へ直し、1 つでも知らない名前・空の列なら 1 バイトも送らずに断る）
fn key_names(keys: &str) -> Vec<String> {
    keys.split_whitespace().map(str::to_string).collect()
}

/// スマホの入力（`POST /api/panes/<id>/input`）を dispatch の要求へ写す（#2765）。
///
/// `{keys}` は生のキー = [`Request::SendKeys`](crate::protocol::Request::SendKeys)（MCP
/// `tako_send_input` の `keys` / CLI `tako send --key` と同じ 1 実装。選択肢ダイアログの表示中は
/// Escape・矢印も断る = #2743）。PWA のクイックキー（esc / tab / ^C / ↑ / ↓）と ctrl の組み合わせ
/// （`C-<英字>`）がここを通る。#281 で `tmux send-keys` から dispatch へ寄せたときに `Send` の本文へ
/// 写していたので、キー名が文字のまま打たれていた（`Escape` → `E s c a p e`）。
/// `legacy` は A/B（`TAKO_2765_LEGACY=1`）= その修正前の形
fn input_request(
    pane: Option<u64>,
    tmux_session: Option<String>,
    text: &str,
    newline: bool,
    keys: Option<&str>,
    paste_guard: Option<&str>,
    legacy: bool,
) -> crate::protocol::Request {
    match keys {
        Some(keys) if !legacy => crate::protocol::Request::SendKeys {
            pane,
            keys: key_names(keys),
            tmux_session,
        },
        Some(keys) => crate::protocol::Request::Send {
            pane,
            text: keys.to_string(),
            newline: false,
            tmux_session,
            await_prompt: false,
            paste_guard: None,
            attachments: Vec::new(),
            base_pane: None,
        },
        None => crate::protocol::Request::Send {
            pane,
            text: text.to_string(),
            newline,
            tmux_session,
            await_prompt: false,
            paste_guard: paste_guard.map(str::to_string),
            attachments: Vec::new(),
            base_pane: None,
        },
    }
}

/// IPC 経由で Send dispatch を呼ぶ。app が不在なら 503 を返す。
/// `pane` は tako PaneId（GUI 側 resolve_pane で解決 = 送達検証フローが効く正規経路）、
/// `tmux_session` はペイン消失時のフォールバック用**セッション名**。
/// 注意: "session:0.0" のような tmux ターゲット形式を tmux_session に渡してはならない。
/// deliver 系は `={session}:` を組み立てるため `=session:0.0:` となり
/// can't find pane で無音失敗する（#428 の根因）。
/// `paste_guard`（#2050）はスマホの人の入力の印（`human` / `confirmed`）。キー（`keys`）には付けない
fn dispatch_send(
    app_conn: &Arc<RwLock<AppConnection>>,
    pane: Option<u64>,
    tmux_session: Option<String>,
    text: &str,
    newline: bool,
    keys: Option<&str>,
    paste_guard: Option<&str>,
) -> Result<Value, (u16, String)> {
    let request = input_request(
        pane,
        tmux_session,
        text,
        newline,
        keys,
        paste_guard,
        keys_legacy(),
    );
    // #2765: キーの断り（知らない名前・選択肢ダイアログの表示中）は app の答え = 接続は健全なので
    // 捨てずに 400（[`app_dispatch`] の 1 実装）。捨てると次の再接続まで（5 秒）スマホの操作が全部 503 になる。
    // テキストの送信は従来どおり（断りも 502 + 接続を捨てる）
    if matches!(request, crate::protocol::Request::SendKeys { .. }) {
        return app_dispatch(app_conn, request, crate::remote_refusal::AppVia::Input);
    }

    let mut conn = app_conn
        .write()
        .map_err(|_| (500u16, crate::RemoteRefusal::Internal.to_string()))?;
    let client = conn.get().ok_or_else(|| {
        (
            503u16,
            crate::RemoteRefusal::AppNotRunning(crate::remote_refusal::AppVia::Input).to_string(),
        )
    })?;
    match client.request(request) {
        Ok(v) => Ok(v),
        Err(e) => {
            conn.invalidate();
            Err((502, e))
        }
    }
}

/// IPC 経由で OrchestratorRespond dispatch を呼ぶ（#425: permission ダイアログ応答）。
/// dispatch 側で画面のダイアログ実在を再検証するため、ダイアログが既に解消済みなら
/// エラーが返る（409 相当としてクライアントへ伝える）
fn dispatch_respond(
    app_conn: &Arc<RwLock<AppConnection>>,
    pane_id: u64,
    choice: &str,
    device_name: &str,
) -> Result<Value, (u16, String)> {
    let request = crate::protocol::Request::OrchestratorRespond {
        pane_id,
        choice: Some(choice.to_string()),
        caller_role: Some(format!("remote:{device_name}")),
    };
    let mut conn = app_conn
        .write()
        .map_err(|_| (500u16, crate::RemoteRefusal::Internal.to_string()))?;
    let client = conn.get().ok_or_else(|| {
        (
            503u16,
            crate::RemoteRefusal::AppNotRunning(crate::remote_refusal::AppVia::Respond).to_string(),
        )
    })?;
    match client.request(request) {
        Ok(v) => Ok(v),
        Err(e) => {
            // ダイアログ不在（解消済み）は接続エラーではないので invalidate しない。
            // 理由の文は表示言語で日英どちらにもなる（#2365）ので、読み方は 1 実装を通す
            if crate::dispatch::Reason::says_no_choice_dialog(&e) {
                return Err((409, e));
            }
            conn.invalidate();
            Err((502, e))
        }
    }
}

/// IPC 経由で Close dispatch を呼ぶ。PaneId が必要なため、
/// まず List でマッピングを取得してから Close を実行する
fn dispatch_close(
    app_conn: &Arc<RwLock<AppConnection>>,
    pane_mapping: &Arc<RwLock<PaneMapping>>,
    tmux_target: &str,
) -> Result<Value, (u16, String)> {
    // まず List を取得して PaneId を解決する
    let list = {
        let mut conn = app_conn
            .write()
            .map_err(|_| (500u16, crate::RemoteRefusal::Internal.to_string()))?;
        let client = conn.get().ok_or_else(|| {
            (
                503u16,
                crate::RemoteRefusal::AppNotRunning(crate::remote_refusal::AppVia::Close)
                    .to_string(),
            )
        })?;
        match client.request(crate::protocol::Request::List) {
            Ok(v) => v,
            Err(e) => {
                conn.invalidate();
                return Err((502u16, e));
            }
        }
    };

    if let Ok(mut mapping) = pane_mapping.write() {
        mapping.update_from_list(&list);
    }

    // tmux target からセッション名を取り出して PaneId を探す
    let session_name = tmux_target
        .strip_prefix('=')
        .unwrap_or(tmux_target)
        .split(':')
        .next()
        .unwrap_or(tmux_target);

    let pane_id = find_pane_id_for_tmux_target(&list, session_name);
    let Some(pid) = pane_id else {
        return Err((
            404,
            crate::RemoteRefusal::PaneNotFound(tmux_target.to_string()).to_string(),
        ));
    };

    // Close を実行する
    let mut conn = app_conn
        .write()
        .map_err(|_| (500u16, crate::RemoteRefusal::Internal.to_string()))?;
    let client = conn.get().ok_or_else(|| {
        (
            503u16,
            crate::RemoteRefusal::AppNotRunning(crate::remote_refusal::AppVia::Plain).to_string(),
        )
    })?;
    let result = client.request(crate::protocol::Request::Close {
        pane: Some(pid),
        force: false,
        caller_role: None,
        caller_pane: None,
    });
    match result {
        Ok(v) => Ok(v),
        Err(e) => {
            // 最後のタブの最後のペイン（GUI が閉じない = 409）。理由の文は GUI の表示言語で
            // 日英どちらにもなる（#2365）ので、読み方は 1 実装を通す
            if says_last_pane(&e) {
                Err((409, e))
            } else {
                conn.invalidate();
                Err((502, e))
            }
        }
    }
}

/// close の断りが「最後のタブの最後のペインは閉じない」を言っているか（スマホの close を 409 へ寄せる）。
///
/// GUI の文は表示言語に従う（`WorkspaceError::LastTab` = #2358）ので、日英の正本の文をどちらも読む。
/// 以前の判定（`LastPane` / 「最後」の部分一致）も残す（旧版の GUI。英語表示では当たらず、
/// 502 で IPC の接続まで捨てていた = #2365 の続き）
fn says_last_pane(message: &str) -> bool {
    use tako_core::i18n::Lang;
    message.contains("LastPane")
        || message.contains("最後")
        || [Lang::Ja, Lang::En].into_iter().any(|lang| {
            message.contains(&tako_core::workspace::WorkspaceError::LastTab.text_in(lang))
        })
}

/// List 応答からセッション名にマッチする PaneId を探す
fn find_pane_id_for_tmux_target(list: &Value, session_name: &str) -> Option<u64> {
    let tabs = list["tabs"].as_array()?;
    for tab in tabs {
        let panes = tab["panes"].as_array()?;
        for pane in panes {
            // backend_windows がある = tmux backend ペイン
            if let Some(windows) = pane["backend_windows"].as_array() {
                if !windows.is_empty() {
                    // ペインのタイトルまたは osc_title に session 名が含まれるか確認
                    let title = pane["title"].as_str().unwrap_or("");
                    let role = pane["role"].as_str().unwrap_or("");
                    // backend session 名は通常 `tako-<hash>` 形式。
                    // tmux target の session 部分と一致するか
                    if title.contains(session_name)
                        || role.contains(session_name)
                        || session_name.starts_with("tako-")
                    {
                        return pane["id"].as_u64();
                    }
                }
            }
            // tmux target の session が pane の何らかの属性と一致する場合
            let pane_id = pane["id"].as_u64()?;
            // backend_windows が無くても、全ペインの ID リストから最も合致するものを返す
            // （tmux target ではなく PaneId を直接使える場合）
            if let Ok(id_str) = session_name.parse::<u64>() {
                if pane_id == id_str {
                    return Some(pane_id);
                }
            }
        }
    }
    None
}

/// dispatch 統合版のリクエストハンドラ。
/// 書き込み系（input/close/resize）は IPC 経由で dispatch を通す。
/// 読み取り系は従来どおり tmux 直接 + API v2 は IPC List 経由。
///
/// 認可（#283 二層認証）:
/// - 静的アセット・/api/health・/api/me・/api/pair: 層①のみ（tailnet ノードなら可）
/// - /api/admin/*: ローカル直結 + 管理トークンのみ（GUI / CLI / MCP 用）
/// - その他の /api/*: 層① + 層②（Observe / Interact / Manage / Admin の role 認可）
fn handle_request_v2(
    mut request: tiny_http::Request,
    ctx: &Arc<DaemonCtx>,
    app_conn: &Arc<RwLock<AppConnection>>,
    pane_mapping: &Arc<RwLock<PaneMapping>>,
    broadcasters: &BroadcasterMap,
) {
    let method = request.method().clone();
    let url_full = request.url().to_string();
    let path = url_full.split('?').next().unwrap_or("").to_string();
    let tmux_socket = &ctx.tmux_socket;

    // #3110: Transfer-Encoding 付きの要求は本文を 1 バイトも読まずに断り、接続を畳む（何より先。
    // chunked の読み残しが同じ接続の次の要求として読まれる型を塞ぐ。説明は `http_transfer_encoding`）
    if crate::http_transfer_encoding::refuses(&request) {
        return refuse_transfer_encoding(request, &path);
    }

    // #287 P1: cross-origin 遮断。Origin ヘッダが存在し base_url と不一致なら即拒否
    // （evil origin の fetch / preflight を認証より手前で遮断する）
    if let Err(e) = check_request_origin(ctx, &request) {
        return respond(request, 403, Some(json!({ "error": e }).to_string()));
    }

    // CORS preflight（Origin 検証済みの場合のみ到達する）
    if method == tiny_http::Method::Options {
        return respond(request, 204, None);
    }

    // --- 管理 API（ローカル直結 + 管理トークン。GUI 承認ダイアログ / CLI / MCP 用）---
    if path.starts_with("/api/admin/") {
        if !check_admin(ctx, &request) {
            return refuse(request, 401, crate::RemoteRefusal::AdminTokenRequired);
        }
        return handle_admin_api(request, &method, &path, ctx, app_conn, broadcasters);
    }

    // --- 層①: tailnet identity 検証（serve 経由の実在ノードのみ通す）---
    // 静的アセット（PWA）とペアリング前 API も tailnet ノード限定
    let who = match identify_tailnet(ctx, &request) {
        Ok(who) => who,
        Err((status, refusal)) => return refuse(request, status, refusal),
    };

    // API 以外のパスは PWA 静的ファイルとして配信（層①通過のみで可 —
    // 未登録端末がペアリング画面を表示するために必要。画面データは含まない）
    if !path.starts_with("/api/") {
        return serve_embedded(request, &path);
    }

    // /api/health: 層①のみ。version は PWA の互換チェックに使う。
    // pid は stale daemon の回収の手掛かりにならない（ローカル直結はここへ届く前に 401）。
    // 回収は管理トークンの停止要求が答える pid を使う（`ask_pidless_shutdown`。#2455）
    if path == "/api/health" && method == tiny_http::Method::Get {
        return respond(
            request,
            200,
            Some(
                json!({
                    "status": "ok",
                    "version": env!("CARGO_PKG_VERSION"),
                    "pid": std::process::id(),
                })
                .to_string(),
            ),
        );
    }

    // /api/me: 層①のみ。この端末の登録状態を返す（ペアリング画面のポーリング先）
    if path == "/api/me" && method == tiny_http::Method::Get {
        let mut reg = ctx.registry.lock().unwrap();
        let body = match reg.device(&who.stable_id).cloned() {
            Some(device) => {
                // #1452: **登録済みでも**承認待ちを返す。これが無いと、権限の更新を
                // リクエストしたスマホが「送れたのか」を知る手段が無い（以前は
                // 未登録端末の枝にしか pending / denied が入っていなかった）
                let pending = reg.pending_of(&device.id).cloned();
                let denied = pending.is_none() && reg.recently_denied(&device.id);
                let mut body = json!({
                    "registered": true,
                    "device_id": device.id,
                    "name": device.name,
                    "role": device.role.as_str(),
                    "login": device.login,
                    "host": hostname(),
                    "version": env!("CARGO_PKG_VERSION"),
                    "app_connected": app_conn
                        .read()
                        .ok()
                        .and_then(|c| c.client.as_ref().map(|_| true))
                        .unwrap_or(false),
                });
                // A/B: 旧挙動（登録済みには何も返さない = 送ったことに気づけない）へ
                // 同一バイナリのまま戻す。**安全側のゲートはこのアームでも外れない**
                if !legacy_1452() {
                    if let Some(obj) = body.as_object_mut() {
                        obj.insert("pending".into(), json!(pending.is_some()));
                        obj.insert("denied".into(), json!(denied));
                        if let Some(p) = &pending {
                            obj.insert("requested_role".into(), json!(p.requested_role.as_str()));
                            obj.insert("requested_at".into(), json!(p.requested_at));
                        }
                    }
                }
                body
            }
            None => {
                let pending = reg.pending().iter().any(|p| p.device_id == who.stable_id);
                json!({
                    "registered": false,
                    "pending": pending,
                    "denied": !pending && reg.recently_denied(&who.stable_id),
                    "host": hostname(),
                    "version": env!("CARGO_PKG_VERSION"),
                })
            }
        };
        let mut body = body;
        insert_display_lang(&mut body, tako_core::i18n::lang());
        return respond_sensitive(request, 200, Some(body.to_string()));
    }

    // /api/pair: 層①のみ。ペアリング / role 変更を要求する（Mac 承認待ちになる）
    if path == "/api/pair" && method == tiny_http::Method::Post {
        let parsed = match read_json_body(&mut request) {
            Ok(v) => v,
            Err(e) => {
                return respond(request, 400, Some(json!({ "error": e }).to_string()));
            }
        };
        let name = parsed["name"].as_str().unwrap_or("").to_string();
        // #1452: 端末が書いた理由。整形は `remote_role::sanitize_reason` の 1 実装で、
        // **監査ログには載せない**（FR-6.8）。出すのは承認ダイアログとタスクの本文だけ
        let reason = parsed["reason"].as_str().unwrap_or("").to_string();
        let role_str = parsed["role"].as_str().unwrap_or("observe");
        let Some(role) = DeviceRole::parse(role_str) else {
            return refuse(
                request,
                400,
                crate::RemoteRefusal::RoleInvalid(role_str.to_string()),
            );
        };
        // レジストリのロックは**要求を作るところまで**で外す。起票は daemon → app の
        // IPC 往復なので、ロックを抱えたまま行くと他のリクエストが全部待たされる
        let (result, upgrade) = {
            let mut reg = ctx.registry.lock().unwrap();
            let current = reg.device(&who.stable_id).map(|d| d.role);
            let result = reg.request_pairing(&who, &name, role, &reason);
            let upgrade = reg
                .pending_of(&who.stable_id)
                .filter(|p| p.kind == crate::remote_auth::RequestKind::Upgrade)
                .map(|p| (p.name.clone(), p.requested_role, p.reason.clone()));
            (result, upgrade.map(|(n, r, why)| (n, current, r, why)))
        };
        // 昇格の依頼だけをユーザータスク（#1450 kind=permission）へ起票する。
        // 新規ペアリング（kind=Pair）は #283 の承認ダイアログのままにする（挙動を変えない）
        if let Some((dev_name, current, requested, why)) = upgrade {
            if !legacy_1452() {
                let outcome = crate::remote_role::file_upgrade_task(
                    app_conn,
                    &who.stable_id,
                    &dev_name,
                    current,
                    requested,
                    &why,
                );
                // 無言で落とさない（#1399 系の物差し）。**理由の本文は診断に出さない**
                crate::diag::persist_log(&format!(
                    "リモート権限の依頼: 要求={} 起票={}",
                    requested.as_str(),
                    outcome.code()
                ));
            }
        }
        return respond_sensitive(request, 200, Some(result.to_string()));
    }

    // --- 層②: 機器ペアリング認可（未登録・role 不足は 403）---
    // 読み取り系は Observe、input は Interact、close / resize は Manage、
    // 端末管理は Admin（役割は remote_auth::DeviceRole。強い role は弱い role を包含）
    let required = required_role(&method, &path);
    let device = match authorize_device_checked(ctx, &request, required) {
        Ok(device) => device,
        Err((status, refusal)) => return refuse(request, status, refusal),
    };

    // --- リモート端末管理（Admin role。承認・role 変更は含まない = GUI 限定）---
    if path == "/api/devices" && method == tiny_http::Method::Get {
        let reg = ctx.registry.lock().unwrap();
        let devices: Vec<Value> = reg.devices().iter().map(device_json).collect();
        return respond_sensitive(
            request,
            200,
            Some(json!({ "devices": devices }).to_string()),
        );
    }
    if path == "/api/devices/revoke" && method == tiny_http::Method::Post {
        let parsed = match read_json_body(&mut request) {
            Ok(v) => v,
            Err(e) => {
                return respond(request, 400, Some(json!({ "error": e }).to_string()));
            }
        };
        let Some(target_id) = parsed["device_id"].as_str() else {
            return refuse(request, 400, crate::RemoteRefusal::DeviceIdRequired);
        };
        // #3123: 頼んだのは入口（層②）で認可した端末。自分自身の取り消しでも同じ
        let requester = ChangeRequester::device(&device);
        let result = ctx
            .registry
            .lock()
            .unwrap()
            .revoke_typed(target_id, &requester);
        return match result {
            Ok(revoked) => {
                disconnect_device_ws(broadcasters, target_id);
                respond(
                    request,
                    200,
                    Some(json!({ "revoked": true, "device": device_json(&revoked) }).to_string()),
                )
            }
            Err(e) => refuse(request, 404, e),
        };
    }

    // --- API v2 エンドポイント（IPC 経由のリッチ情報。#281）---
    if path == "/api/v2/panes" && method == tiny_http::Method::Get {
        // live claude セッションの一括解決（#439: role 消失ペインの agent 判定 ground truth）
        let live = crate::agents::live_claude_sessions_by_backend();
        match refresh_pane_mapping(app_conn, pane_mapping) {
            Some(list) => {
                let mut result = list_to_api_v2(&list, &live);
                // 承認待ちの正 = 画面の permission ダイアログ実在（#425）。
                // 同じキャプチャからカード用スニペット・活動状態も導く（#621）
                attach_card_summaries(&mut result, |target| {
                    capture_pane_for_card(tmux_socket, target)
                });
                // #1069: 公式リンク（claude.ai/code）。繋がっていなければ理由が入る
                attach_remote_links(&mut result);
                // #1080: SSH の接続状態（#1010 / #1040）と「このペインを SSH 化できるか」
                // （#1006 の判定）。判定は list の答えをそのまま運ぶ（作り直さない）
                crate::remote_ssh::attach_ssh_state(&mut result, &list);
                return respond_sensitive(request, 200, Some(result.to_string()));
            }
            None => {
                // app 不在: tmux-only のペイン一覧を v2 形式で返す（#424:
                // v1 形式では role / agent_type がなく master の識別ができない）
                let mut result = tmux_list_panes_v2(tmux_socket, &live);
                attach_card_summaries(&mut result, |target| {
                    capture_pane_for_card(tmux_socket, target)
                });
                // #1069: app 不在の経路でも同じ 1 実装を通す（値が食い違わない）
                attach_remote_links(&mut result);
                // #1080: 接続は app 経由でしかできないので、押せない理由を先に出す
                crate::remote_ssh::attach_app_unavailable(&mut result);
                return respond_sensitive(request, 200, Some(result.to_string()));
            }
        }
    }

    // --- API ルーティング（dispatch 統合 + tmux 直接操作）---
    handle_api_v2_routes(
        request,
        method,
        &path,
        &url_full,
        ctx,
        &device,
        app_conn,
        pane_mapping,
    )
}

/// パス・メソッドから必要 role を決める（強い role は弱い role の操作を包含する）
fn required_role(method: &tiny_http::Method, path: &str) -> DeviceRole {
    // #1452: role を動かす / 端末を管理する経路は宣言表が正（`remote_role::ROLE_ROUTES`）。
    // 表が実際の認可を決めるので、番犬が「昇格経路が増えていないか」を同じ表で見られる
    if let Some(role) = crate::remote_role::device_role_for(method.as_str(), path) {
        return role;
    }
    // 表に無い形の `/api/devices*` も Admin のまま（未知の枝が下の Observe へ落ちない）
    if path.starts_with("/api/devices") {
        return DeviceRole::Admin;
    }
    // #1449: リモートから**新しいタブ / ペインを立てる**経路は宣言表が正。
    // role・監査イベント・PWA の呼び口を `remote_launch` の 1 か所で持ち、
    // 番犬が「PWA が呼ぶ API がすべて表に在るか」をソース走査で照合する
    // （#1405 の懸念 = 未知の経路が Observe へこぼれる、を構造で塞ぐ）。
    // #1078 のタブ / master 起動も #1080 の SSH もここに集約した
    if let Some(role) = crate::remote_launch::role_for(method.as_str(), path) {
        return role;
    }
    // #1450 B3: スマホからユーザー向けタスク（人がやること）を片付ける経路も宣言表が正
    // （`remote_tasks::TASK_ROUTES`）。一覧は Observe・返答 / 完了 / 却下は Interact で、
    // **表に無い `/api/tasks…` は表側が Manage へ落とす**（未知の受け口が弱い role へこぼれない）
    if let Some(role) = crate::remote_tasks::role_for(method.as_str(), path) {
        return role;
    }
    // #1724: スマホからコマンド提案カードを見る / 実行する経路も宣言表が正
    // （`remote_cards::CARD_ROUTES`）。一覧は Observe・実行は Interact で、
    // **表に無い `/api/cards…` は表側が Manage へ落とす**
    if let Some(role) = crate::remote_cards::role_for(method.as_str(), path) {
        return role;
    }
    // #1999: スマホから PC の負荷と順番待ちを見る / 優先度を変える / 取り消す経路も宣言表が正
    // （`remote_resources::RESOURCE_ROUTES`）。読むのは Observe・変更は Manage で、
    // **表に無い `/api/resources…` は表側が Manage へ落とす**
    if let Some(role) = crate::remote_resources::role_for(method.as_str(), path) {
        return role;
    }
    // 表に無い形の SSH 系（#1080）も読み書きとも Manage。一覧が GET なのに
    // Observe でないのは、①`~/.ssh/config` の Host 名・user・port は画面に映らない
    // **別の在庫情報**で、画面を見るだけの端末へ配る理由が無い ②一覧の用途は
    // 接続（= Manage）だけなので、押せない端末に見せても操作できない選択肢が並ぶだけ
    if path == "/api/ssh-hosts" || path == "/api/ssh" || path.ends_with("/ssh") {
        return DeviceRole::Manage;
    }
    if *method == tiny_http::Method::Post {
        if path.ends_with("/input") || path.ends_with("/respond") || path == "/api/upload" {
            return DeviceRole::Interact;
        }
        if path.ends_with("/close") || path.ends_with("/resize") {
            return DeviceRole::Manage;
        }
        // #1084 / #1085 / #1451: ファイル API の書き込みは**経路表が正**
        // （`remote_files::FILE_ROUTES`）。メソッドごとに宣言してあるので、
        // 保存 / 送り直しは Interact・ショートカットの編集は Manage と撃ち分く。
        // **表に無い `/api/files/*` の POST は下の Manage のまま安全側に残る**
        if let Some(role) = crate::remote_files::required_role_for_method("POST", path) {
            return role;
        }
        // 未知の POST は安全側（Manage）
        return DeviceRole::Manage;
    }
    // #1079 / #1451: ファイル API は**読み出しでも** Interact 以上（判定の正は
    // remote_files の経路表）。POST の分岐より後に置くのは意図的:
    // 未知の POST は Manage のまま安全側に倒す
    if let Some(role) = crate::remote_files::required_role_for_method(method.as_str(), path) {
        return role;
    }
    DeviceRole::Observe
}

/// authorize_device の Result 版（呼び出し側の early-return 用）
fn authorize_device_checked(
    ctx: &DaemonCtx,
    request: &tiny_http::Request,
    required: DeviceRole,
) -> Result<crate::remote_auth::Device, (u16, crate::RemoteRefusal)> {
    match authorize_device(ctx, request, required) {
        AuthDecision::Allowed(device) => Ok(device),
        AuthDecision::Rejected(status, e) => Err((status, e)),
    }
}

/// 管理 API のルーティング（check_admin 通過後に呼ばれる）。
///
/// 管理トークンは 0600 = **同一ユーザーなら誰でも読める**ので、ここへ来られること自体は
/// 「PC の人が押した」ことを意味しない。**role を上げる操作だけ**は接続元プロセスを
/// 引いて tako-app からの呼び出しかを確かめる（#1452。判断は `remote_role::decide`）
#[allow(clippy::too_many_arguments)]
fn handle_admin_api(
    mut request: tiny_http::Request,
    method: &tiny_http::Method,
    path: &str,
    ctx: &Arc<DaemonCtx>,
    app_conn: &Arc<RwLock<AppConnection>>,
    broadcasters: &BroadcasterMap,
) {
    // read_json_body が request を消費する前に接続元を採っておく
    let peer = request.remote_addr().copied();
    match (method.clone(), path) {
        // 状態スナップショット（GUI の 2 秒ポーリング先）
        (tiny_http::Method::Get, "/api/admin/state") => {
            let reg = ctx.registry.lock().unwrap();
            let devices: Vec<Value> = reg.devices().iter().map(device_json).collect();
            let pending: Vec<Value> = reg
                .pending()
                .iter()
                .map(|p| {
                    json!({
                        "device_id": p.device_id,
                        "name": p.name,
                        "login": p.login,
                        "node_name": p.node_name,
                        "requested_role": p.requested_role.as_str(),
                        "kind": p.kind,
                        "requested_at": p.requested_at,
                        // #1452: 承認ダイアログが「なぜ要るのか」を出せるようにする
                        "reason": p.reason,
                        // 今の role（承認ダイアログが「observe → interact」と書ける）
                        "current_role": reg.device(&p.device_id).map(|d| d.role.as_str()),
                    })
                })
                .collect();
            drop(reg);
            let connections = ctx.connections_snapshot();
            let body = json!({
                "running": true,
                "url": ctx.base_url,
                "devices": devices,
                "pending": pending,
                "connections": connections,
            });
            respond_sensitive(request, 200, Some(body.to_string()))
        }
        // ペアリング / 昇格の承認（GUI 限定経路）
        (tiny_http::Method::Post, "/api/admin/pair/approve") => {
            let parsed = match read_json_body(&mut request) {
                Ok(v) => v,
                Err(e) => {
                    return respond(request, 400, Some(json!({ "error": e }).to_string()));
                }
            };
            let Some(device_id) = parsed["device_id"].as_str() else {
                return refuse(request, 400, crate::RemoteRefusal::DeviceIdRequired);
            };
            let role = parsed["role"].as_str().and_then(DeviceRole::parse);
            let requester = admin_change_requester(ctx, &request, peer);
            // #1452: 承認は role を**上げうる**経路なので、上げる向きのときだけ
            // 接続元が tako-app かを確かめる（管理トークンだけでは GUI と CLI を
            // 区別できない）。据え置き・降格の承認は誰でも通る
            let decision = {
                let reg = ctx.registry.lock().unwrap();
                let current = reg.device(device_id).map(|d| d.role);
                let next = role.or_else(|| reg.pending_of(device_id).map(|p| p.requested_role));
                next.map(|next| {
                    let change = crate::remote_role::classify(current, next);
                    let caller = crate::remote_role::verify_admin_caller(&ctx.endpoint, peer);
                    (change, caller, crate::remote_role::decide(change, caller))
                })
            };
            if let Some((
                change,
                caller,
                crate::remote_role::GrantDecision::Deny { code, message },
            )) = &decision
            {
                audit_role_denied(ctx, device_id, "approve", change, *caller, &requester, code);
                return respond(
                    request,
                    403,
                    Some(json!({ "error": message, "kind": code }).to_string()),
                );
            }
            let result = ctx
                .registry
                .lock()
                .unwrap()
                .approve_typed(device_id, role, &requester);
            match result {
                Ok(device) => {
                    if let Some((change, caller, _)) = &decision {
                        audit_role_allowed(ctx, &device, "approve", change, *caller, &requester);
                    }
                    // 決着した依頼のユーザータスクを閉じる（#1450 kind=permission）。
                    // **閉じても権限は動かない**（逆向きの経路はどこにも無い）
                    let _ = crate::remote_role::resolve_upgrade_task(app_conn, device_id, true);
                    notify_desktop(&format!(
                        "{} を {} として登録しました",
                        device.name,
                        device.role.as_str()
                    ));
                    respond(
                        request,
                        200,
                        Some(
                            json!({ "approved": true, "device": device_json(&device) }).to_string(),
                        ),
                    )
                }
                Err(e) => respond(request, 404, Some(e.admin_body().to_string())),
            }
        }
        // ペアリング / 昇格の拒否（GUI 限定経路）
        (tiny_http::Method::Post, "/api/admin/pair/deny") => {
            let parsed = match read_json_body(&mut request) {
                Ok(v) => v,
                Err(e) => {
                    return respond(request, 400, Some(json!({ "error": e }).to_string()));
                }
            };
            let Some(device_id) = parsed["device_id"].as_str() else {
                return refuse(request, 400, crate::RemoteRefusal::DeviceIdRequired);
            };
            let requester = admin_change_requester(ctx, &request, peer);
            let result = ctx
                .registry
                .lock()
                .unwrap()
                .deny_typed(device_id, &requester);
            match result {
                Ok(()) => {
                    let _ = crate::remote_role::resolve_upgrade_task(app_conn, device_id, false);
                    respond(request, 200, Some(json!({ "denied": true }).to_string()))
                }
                Err(e) => respond(request, 404, Some(e.admin_body().to_string())),
            }
        }
        // role の直接変更（#1452）。**降格は誰でも / 昇格は tako-app からだけ**。
        // 保留を介さないので、承認ダイアログが消えたあとでも設定画面から与えられる
        (tiny_http::Method::Post, "/api/admin/devices/role") => {
            let parsed = match read_json_body(&mut request) {
                Ok(v) => v,
                Err(e) => {
                    return respond(request, 400, Some(json!({ "error": e }).to_string()));
                }
            };
            let Some(device_id) = parsed["device_id"].as_str() else {
                return refuse(request, 400, crate::RemoteRefusal::DeviceIdRequired);
            };
            let role_str = parsed["role"].as_str().unwrap_or("");
            let Some(next) = DeviceRole::parse(role_str) else {
                return refuse(
                    request,
                    400,
                    crate::RemoteRefusal::RoleInvalid(role_str.to_string()),
                );
            };
            let requester = admin_change_requester(ctx, &request, peer);
            let (change, caller, verdict) = {
                let reg = ctx.registry.lock().unwrap();
                let Some(current) = reg.device(device_id).map(|d| d.role) else {
                    drop(reg);
                    return respond(
                        request,
                        404,
                        Some(
                            crate::RemoteRefusal::DeviceNotRegistered(device_id.to_string())
                                .admin_body()
                                .to_string(),
                        ),
                    );
                };
                let change = crate::remote_role::classify(Some(current), next);
                let caller = crate::remote_role::verify_admin_caller(&ctx.endpoint, peer);
                (change, caller, crate::remote_role::decide(change, caller))
            };
            if let crate::remote_role::GrantDecision::Deny { code, message } = &verdict {
                audit_role_denied(
                    ctx, device_id, "set_role", &change, caller, &requester, code,
                );
                return respond(
                    request,
                    403,
                    Some(json!({ "error": message, "kind": code }).to_string()),
                );
            }
            let result = ctx
                .registry
                .lock()
                .unwrap()
                .set_role_typed(device_id, next, &requester);
            match result {
                Ok((device, resolved)) => {
                    audit_role_allowed(ctx, &device, "set_role", &change, caller, &requester);
                    // 弱めたなら、その role では通らなくなった WS を切る（#283 の revoke と
                    // 同じ扱い。**繋ぎっぱなしの端末に古い権限が残らない**）
                    if change == crate::remote_role::RoleChange::Downgrade {
                        disconnect_device_ws(broadcasters, device_id);
                    }
                    // 人が明示的に決めたので、残っていた依頼は畳む
                    if resolved.is_some() {
                        let approved = change != crate::remote_role::RoleChange::Downgrade;
                        let _ =
                            crate::remote_role::resolve_upgrade_task(app_conn, device_id, approved);
                    }
                    respond(
                        request,
                        200,
                        Some(
                            json!({
                                "changed": true,
                                "change": change.as_str(),
                                "device": device_json(&device),
                            })
                            .to_string(),
                        ),
                    )
                }
                Err(e) => respond(request, 404, Some(e.admin_body().to_string())),
            }
        }
        // デバイス失効（CLI / MCP / GUI の revoke。接続中 WS は即時切断）
        (tiny_http::Method::Post, "/api/admin/devices/revoke") => {
            let parsed = match read_json_body(&mut request) {
                Ok(v) => v,
                Err(e) => {
                    return respond(request, 400, Some(json!({ "error": e }).to_string()));
                }
            };
            let Some(device_id) = parsed["device_id"].as_str() else {
                return refuse(request, 400, crate::RemoteRefusal::DeviceIdRequired);
            };
            let requester = admin_change_requester(ctx, &request, peer);
            let result = ctx
                .registry
                .lock()
                .unwrap()
                .revoke_typed(device_id, &requester);
            match result {
                Ok(device) => {
                    disconnect_device_ws(broadcasters, device_id);
                    respond(
                        request,
                        200,
                        Some(
                            json!({ "revoked": true, "device": device_json(&device) }).to_string(),
                        ),
                    )
                }
                Err(e) => respond(request, 404, Some(e.admin_body().to_string())),
            }
        }
        // daemon を畳む（#1599。`tako remote stop` の穏当な停止 = OS を問わない受け口）。
        // 旗を立てて応答を返すだけで、受信のワーカーが降りたあとの後始末（serve の解除・
        // state の掃除）は SIGTERM と同じ経路を通る。応答の pid で、停止側は「畳むと答えたのが
        // 正体を確かめた pid の daemon か」を突き合わせてから終了を待つ
        (tiny_http::Method::Post, ADMIN_SHUTDOWN_PATH) => {
            ctx.shutdown.store(true, Ordering::Relaxed);
            // #2533: 誰が頼んだかを残す。接続元は応答を返す前（接続が生きている間）に引く。
            // この行の pid / exe は畳む daemon 自身なので、頼んだ側は `requester` に分けて載せる
            let requester = admin_requester(
                &ctx.endpoint,
                peer,
                header_value(&request, REQUESTER_VIA_HEADER).as_deref(),
            );
            if let Ok(reg) = ctx.registry.lock() {
                reg.audit(
                    "daemon_shutdown_requested",
                    "",
                    "",
                    json!({ "requester": requester }),
                );
            }
            respond(
                request,
                200,
                Some(json!({ "shutting_down": true, "pid": std::process::id() }).to_string()),
            )
        }
        _ => refuse(request, 404, crate::RemoteRefusal::AdminEndpointNotFound),
    }
}

/// role を動かす操作を断ったことを監査へ残す（#1452）。
///
/// **残すのは種別だけ**（端末 id / 名前 / 方向 / 呼び出し元の分類 / 要求元 #3123 / 理由コード）。
/// 理由の本文・トークン・ヘッダの中身は載せない（FR-6.8 の維持）
fn audit_role_denied(
    ctx: &DaemonCtx,
    device_id: &str,
    op: &str,
    change: &crate::remote_role::RoleChange,
    caller: crate::remote_role::CallerCheck,
    requester: &ChangeRequester,
    code: &str,
) {
    if let Ok(reg) = ctx.registry.lock() {
        let name = reg
            .device(device_id)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        reg.audit_change(
            "role_change_denied",
            device_id,
            &name,
            requester,
            json!({ "op": op, "change": change.as_str(), "caller_check": caller.code(), "reason": code }),
        );
    }
    crate::diag::persist_log(&format!(
        "リモート権限の変更を拒否: op={op} 方向={} 呼び出し元={} 理由={code}",
        change.as_str(),
        caller.code()
    ));
}

/// role を動かした（許した）ことを監査へ残す。`caller_check` を必ず載せるのは、
/// ゲートを**引けなかった**（`unavailable`）通過を後から数えられるようにするため
fn audit_role_allowed(
    ctx: &DaemonCtx,
    device: &crate::remote_auth::Device,
    op: &str,
    change: &crate::remote_role::RoleChange,
    caller: crate::remote_role::CallerCheck,
    requester: &ChangeRequester,
) {
    if let Ok(reg) = ctx.registry.lock() {
        reg.audit_change(
            "role_change_allowed",
            &device.id,
            &device.name,
            requester,
            json!({
                "op": op,
                "change": change.as_str(),
                "caller_check": caller.code(),
                "role": device.role.as_str(),
            }),
        );
    }
}

/// SSH 接続を開くルートの共通処理（#1080）。
///
/// `path_pane` = `POST /api/panes/:id/ssh` の :id（`POST /api/ssh` なら None）。
/// 判断は `remote_ssh` の純粋関数、実行は dispatch の `OpenRemote`（#1006）で、
/// ここは**読み取り・監査・応答の接着だけ**
fn handle_ssh_open(
    mut request: tiny_http::Request,
    path_pane: Option<u64>,
    ctx: &Arc<DaemonCtx>,
    device: &crate::remote_auth::Device,
    app_conn: &Arc<RwLock<AppConnection>>,
) {
    // ボディ無し（`POST /api/panes/:id/ssh` にホストだけ URL で渡す形は無い）は 400
    let parsed = match read_json_body(&mut request) {
        Ok(v) => v,
        Err(e) => {
            return respond(request, 400, Some(json!({ "error": e }).to_string()));
        }
    };
    let open = match crate::remote_ssh::parse_open_request(&parsed, path_pane) {
        Ok(v) => v,
        Err(e) => return refuse(request, e.status, e.reason),
    };
    // 監査には**何をどこへ開こうとしたか**を残す。ホスト名は接続先そのものなので
    // 記録する（ペインの中身・送信テキストとは別種の情報）
    ctx.registry.lock().unwrap().audit(
        "ssh_open",
        &device.id,
        &device.name,
        json!({
            "host": open.host,
            "target": open.target.as_str(),
            "pane": open.pane,
        }),
    );
    match crate::remote_ssh::open_remote(app_conn, &open) {
        Ok(v) => respond(request, 200, Some(v.to_string())),
        Err((status, e)) => respond(request, status, Some(json!({ "error": e }).to_string())),
    }
}

/// 認可済みリクエストの API ルーティング（従来の handle_request_v2 後段）
#[allow(clippy::too_many_arguments)]
fn handle_api_v2_routes(
    mut request: tiny_http::Request,
    method: tiny_http::Method,
    path: &str,
    url_full: &str,
    ctx: &Arc<DaemonCtx>,
    device: &crate::remote_auth::Device,
    app_conn: &Arc<RwLock<AppConnection>>,
    pane_mapping: &Arc<RwLock<PaneMapping>>,
) {
    let tmux_socket = &ctx.tmux_socket;
    match (method, path) {
        (tiny_http::Method::Get, "/api/panes") => {
            // v1: 従来の tmux 直接一覧（後方互換）
            let result = tmux_list_panes(tmux_socket);
            respond(request, 200, Some(result.to_string()))
        }
        // --- SSH の切り替え / 新規接続（#1080。実装は remote_ssh.rs）---
        (tiny_http::Method::Get, "/api/ssh-hosts") => {
            match crate::remote_ssh::list_hosts(app_conn) {
                Ok(v) => respond_sensitive(request, 200, Some(v.to_string())),
                Err((status, e)) => {
                    respond(request, status, Some(json!({ "error": e }).to_string()))
                }
            }
        }
        (tiny_http::Method::Post, "/api/ssh") => {
            handle_ssh_open(request, None, ctx, device, app_conn)
        }
        (tiny_http::Method::Post, p) if p.starts_with("/api/panes/") && p.ends_with("/ssh") => {
            let Some(pane_param) = extract_pane_target(p) else {
                return refuse(request, 400, crate::RemoteRefusal::PaneIdInvalid);
            };
            let Ok(pane_id) = pane_param.parse::<u64>() else {
                return refuse(request, 400, crate::RemoteRefusal::SshPaneIdNotNumeric);
            };
            handle_ssh_open(request, Some(pane_id), ctx, device, app_conn)
        }
        (tiny_http::Method::Get, "/api/agents") => {
            match crate::agents::list_agents_with_panes_typed(Some(tmux_socket)) {
                Ok(mut result) => {
                    // #1069: 公式リンク（claude.ai/code）。dispatch の RemoteAgents
                    // （CLI / MCP）と**同じ 1 実装**を通す
                    crate::claude_remote_link::attach_to_agents(&mut result);
                    respond_sensitive(request, 200, Some(result.to_string()))
                }
                Err(e) => respond(
                    request,
                    502,
                    Some(json!({ "error": e.to_string() }).to_string()),
                ),
            }
        }
        (tiny_http::Method::Get, p)
            if p.starts_with("/api/sessions/") && p.ends_with("/messages") =>
        {
            let Some(session_id) = extract_session_id(p) else {
                return refuse(request, 400, crate::RemoteRefusal::SessionIdMalformed);
            };
            let tail = query_param(url_full, "tail")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(30);
            match crate::transcript::read_messages_typed(&session_id, tail) {
                // #715: システム通知は PWA が描き分けられないので配る手前で落とす
                Ok(result) => respond_sensitive(
                    request,
                    200,
                    Some(crate::transcript::without_system_notices(result).to_string()),
                ),
                Err(e) => refuse(request, 404, e),
            }
        }
        (tiny_http::Method::Get, p) if p.starts_with("/api/panes/") && p.ends_with("/screen") => {
            let Some(pane_param) = extract_pane_target(p) else {
                return refuse(request, 400, crate::RemoteRefusal::PaneIdInvalid);
            };
            let target =
                resolve_pane_param(&pane_param, app_conn, pane_mapping).unwrap_or(pane_param);
            let tmux_target = tako_core::tmux::exact_target(&target);
            let ansi = query_param(url_full, "ansi").is_some_and(|v| v == "1" || v == "true");
            let history = query_param(url_full, "lines").and_then(|v| v.parse::<u32>().ok());
            match tmux_capture_pane(tmux_socket, &tmux_target, ansi, history) {
                Ok(lines) => {
                    let mut body = json!({ "lines": lines });
                    if let Some((x, y, w, h)) = tmux_pane_geometry(tmux_socket, &tmux_target) {
                        body["cursor"] = json!({ "x": x, "y": y });
                        body["size"] = json!({ "cols": w, "rows": h });
                    }
                    respond_sensitive(request, 200, Some(body.to_string()))
                }
                Err(e) => respond(request, 404, Some(json!({ "error": e }).to_string())),
            }
        }
        (tiny_http::Method::Get, p)
            if p.starts_with("/api/panes/") && p.ends_with("/scrollback") =>
        {
            let Some(pane_param) = extract_pane_target(p) else {
                return refuse(request, 400, crate::RemoteRefusal::PaneIdInvalid);
            };
            let target =
                resolve_pane_param(&pane_param, app_conn, pane_mapping).unwrap_or(pane_param);
            let tmux_target = tako_core::tmux::exact_target(&target);
            let history = query_param(url_full, "lines")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(1000);
            match tmux_capture_pane(tmux_socket, &tmux_target, false, Some(history)) {
                Ok(lines) => {
                    let mut body = json!({ "lines": lines });
                    if let Some((_, _, w, h)) = tmux_pane_geometry(tmux_socket, &tmux_target) {
                        body["size"] = json!({ "cols": w, "rows": h });
                    }
                    respond_sensitive(request, 200, Some(body.to_string()))
                }
                Err(e) => respond(request, 404, Some(json!({ "error": e }).to_string())),
            }
        }
        // --- 書き込み系: dispatch 経由（H-7）---
        (tiny_http::Method::Post, p) if p.starts_with("/api/panes/") && p.ends_with("/input") => {
            let Some(pane_param) = extract_pane_target(p) else {
                return refuse(request, 400, crate::RemoteRefusal::PaneIdInvalid);
            };
            let parsed = match read_json_body(&mut request) {
                Ok(v) => v,
                Err(e) => {
                    return respond(request, 400, Some(json!({ "error": e }).to_string()));
                }
            };
            // IPC 経由で dispatch Send を呼ぶ（H-7: #95 送達検証が効く）。`{keys}` は生のキー =
            // dispatch SendKeys（#2765。写し方は `input_request`）
            let keys = parsed["keys"].as_str().map(|s| s.to_string());
            let text = parsed["text"].as_str().unwrap_or("").to_string();
            let newline = parsed["newline"].as_bool().unwrap_or(true);
            // 監査 metadata（バイト数のみ。テキスト内容は記録しない）+ interact session。
            // idle timeout 明けの最初の入力は操作セッション開始として macOS 通知を出す
            let input_bytes = text.len() + keys.as_deref().map(|k| k.len()).unwrap_or(0);
            {
                let mut reg = ctx.registry.lock().unwrap();
                let session_started = reg.record_input(&device.id);
                reg.audit(
                    "input",
                    &device.id,
                    &device.name,
                    json!({ "route": p, "bytes": input_bytes }),
                );
                drop(reg);
                if session_started {
                    notify_desktop(&format!("{} が操作を開始しました", device.name));
                }
            }
            // dispatch Send へは PaneId（数値）を渡して GUI 側の resolve_pane に解決させる
            // （alt_screen の送達検証フロー #32/#95 が効く正規経路）。tmux_session
            // フォールバックには tmux ターゲットではなく**セッション名**を渡す
            // （#428: "session:0.0" を渡すと deliver 系の `={session}:` 組み立てが
            // `=session:0.0:` になり can't find pane で無音失敗していた）
            let pane_id: Option<u64> = pane_param.parse().ok();
            let session_name = resolve_pane_param(&pane_param, app_conn, pane_mapping)
                .map(|t| session_name_of(&t));
            // #2050: スマホの入力は人の入力 = 貼り付けの確認の段に従う。確かめた後の再送は
            // `confirm_secret: true` を付けてくる
            let relay = if parsed["confirm_secret"].as_bool() == Some(true) {
                tako_core::paste_guard::Relay::Confirmed
            } else {
                tako_core::paste_guard::Relay::Human
            };
            match dispatch_send(
                app_conn,
                pane_id,
                session_name,
                &text,
                newline,
                keys.as_deref(),
                Some(relay.as_str()),
            ) {
                Ok(reply) => {
                    let (status, body) = input_reply(&reply);
                    respond(request, status, Some(body.to_string()))
                }
                Err((status, e)) => {
                    respond(request, status, Some(json!({ "error": e }).to_string()))
                }
            }
        }
        // permission ダイアログへの応答（#425）: 画面のダイアログ実在を dispatch 側で
        // 再検証してから番号キー + Enter を送る（OrchestratorRespond と同一経路 = 監査つき）
        (tiny_http::Method::Post, p) if p.starts_with("/api/panes/") && p.ends_with("/respond") => {
            let Some(pane_param) = extract_pane_target(p) else {
                return refuse(request, 400, crate::RemoteRefusal::PaneIdInvalid);
            };
            let Ok(pane_id) = pane_param.parse::<u64>() else {
                return refuse(request, 400, crate::RemoteRefusal::RespondPaneIdNotNumeric);
            };
            let parsed = match read_json_body(&mut request) {
                Ok(v) => v,
                Err(e) => {
                    return respond(request, 400, Some(json!({ "error": e }).to_string()));
                }
            };
            let choice = match &parsed["choice"] {
                Value::String(s) if !s.is_empty() => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => {
                    return refuse(request, 400, crate::RemoteRefusal::ChoiceRequired);
                }
            };
            ctx.registry.lock().unwrap().audit(
                "respond",
                &device.id,
                &device.name,
                json!({ "route": p, "choice": choice }),
            );
            match dispatch_respond(app_conn, pane_id, &choice, &device.name) {
                Ok(v) => respond(request, 200, Some(v.to_string())),
                Err((status, e)) => {
                    respond(request, status, Some(json!({ "error": e }).to_string()))
                }
            }
        }
        (tiny_http::Method::Post, p) if p.starts_with("/api/panes/") && p.ends_with("/close") => {
            let Some(pane_param) = extract_pane_target(p) else {
                return refuse(request, 400, crate::RemoteRefusal::PaneIdInvalid);
            };
            let target =
                resolve_pane_param(&pane_param, app_conn, pane_mapping).unwrap_or(pane_param);
            ctx.registry.lock().unwrap().audit(
                "close",
                &device.id,
                &device.name,
                json!({ "route": p }),
            );
            match dispatch_close(app_conn, pane_mapping, &target) {
                Ok(_) => respond(request, 200, Some(json!({ "ok": true }).to_string())),
                Err((status, e)) => {
                    respond(request, status, Some(json!({ "error": e }).to_string()))
                }
            }
        }
        (tiny_http::Method::Post, p) if p.starts_with("/api/panes/") && p.ends_with("/resize") => {
            let Some(pane_param) = extract_pane_target(p) else {
                return refuse(request, 400, crate::RemoteRefusal::PaneIdInvalid);
            };
            let target =
                resolve_pane_param(&pane_param, app_conn, pane_mapping).unwrap_or(pane_param);
            let parsed = match read_json_body(&mut request) {
                Ok(v) => v,
                Err(e) => {
                    return respond(request, 400, Some(json!({ "error": e }).to_string()));
                }
            };
            ctx.registry.lock().unwrap().audit(
                "resize",
                &device.id,
                &device.name,
                json!({ "route": p }),
            );
            let session_part = target.split(':').next().unwrap_or(&target);
            let window_part = target
                .split(':')
                .nth(1)
                .and_then(|w| w.split('.').next())
                .and_then(|w| w.parse::<u32>().ok())
                .unwrap_or(0);
            let reset = parsed["reset"].as_bool() == Some(true);
            let cols = parsed["cols"].as_u64().map(|c| c as u32);
            let rows = parsed["rows"].as_u64().map(|r| r as u32);

            // IPC 経由で TmuxResize を呼ぶ（#1403: 往復は with_app_ipc の 1 実装を通す）
            let result = with_app_ipc(app_conn, |conn| {
                conn.get().map(|client| {
                    client.request(crate::protocol::Request::TmuxResize {
                        socket: Some(tako_core::tmux_backend::socket_name()),
                        session: session_part.to_string(),
                        window: window_part,
                        cols: if reset { None } else { cols },
                        rows: if reset { None } else { rows },
                        reset,
                    })
                })
            });
            let result = match result {
                Ok(v) => v,
                Err(_) => {
                    return refuse(request, 500, crate::RemoteRefusal::Internal);
                }
            };
            match result {
                Some(result) => match result {
                    Ok(_) => respond(request, 200, Some(json!({ "ok": true }).to_string())),
                    Err(e) => respond(request, 502, Some(json!({ "error": e }).to_string())),
                },
                None => {
                    // app 不在時は tmux 直接操作にフォールバック（resize は読み取りに近い操作）
                    let window_target = tako_core::tmux::exact_target(&window_target_of(&target));
                    let result = if reset {
                        tmux_reset_window_size(tmux_socket, &window_target)
                    } else {
                        match (cols, rows) {
                            (Some(c), Some(r)) if c > 0 && r > 0 => {
                                tmux_resize_window(tmux_socket, &window_target, c, r)
                            }
                            _ => {
                                return refuse(
                                    request,
                                    400,
                                    crate::RemoteRefusal::ResizeSizeRequired,
                                );
                            }
                        }
                    };
                    match result {
                        Ok(()) => respond(request, 200, Some(json!({ "ok": true }).to_string())),
                        Err(e) => respond(request, 500, Some(json!({ "error": e }).to_string())),
                    }
                }
            }
        }
        // --- ファイルアップロード（#285）: Interact role 必須 ---
        (tiny_http::Method::Post, "/api/upload") => handle_upload(
            request,
            ctx,
            device,
            pane_mapping,
            crate::remote_http_recv::issue3068_legacy(),
        ),
        // --- #1078: スマホから「新しいタブ + master 起動」---
        // 一覧（Observe）: どのプロファイルで立てられるか + Remote Control の opt-in 状態
        (tiny_http::Method::Get, "/api/master/profiles") => handle_master_profiles(request),
        // タブ作成（Manage）: `TabNew` を dispatch する
        (tiny_http::Method::Post, "/api/tabs") => handle_tab_new(request, ctx, device, app_conn),
        // そのタブで master を起動（Manage）
        (tiny_http::Method::Post, p) if p.starts_with("/api/tabs/") && p.ends_with("/master") => {
            handle_tab_master(request, ctx, device, app_conn, p)
        }
        // #1450 B3: ユーザー向けタスクの一覧 / 返答 / 完了 / 却下。実装は `remote_tasks` に
        // 閉じてあり、中身は B1 の `Request::UserTask` を素通しするだけ（操作を新設しない）
        (_, p) if crate::remote_tasks::owns_path(p) => {
            let deps = crate::remote_tasks::TasksDeps {
                // **status つきで受ける**（`app_dispatch` が「app の拒否 = 400」と
                // 「届かない = 503」を分ける 1 実装。タスク側で分類し直さない）
                send: &|req| app_dispatch(app_conn, req, crate::remote_refusal::AppVia::Tasks),
                audit: &|event, extra| {
                    ctx.registry
                        .lock()
                        .unwrap()
                        .audit(event, &device.id, &device.name, extra)
                },
                cors: cors_headers(),
                // 添付をどこまで解決できるかはこの値だけで決まる（再判定しない）
                role: device.role,
            };
            crate::remote_tasks::handle_tasks_request(request, p, url_full, &deps)
        }
        // #1724: コマンド提案カードの一覧 / 実行。実装は `remote_cards` に閉じてあり、
        // 中身は FR-2.22 の `Request::ShowCommand`（list / run）を素通しするだけ
        // = PC のカードのボタン・CLI・MCP と同じ dispatch を通る（実行ロジックを新設しない）
        (_, p) if crate::remote_cards::owns_path(p) => {
            let deps = crate::remote_cards::CardsDeps {
                send: &|req| app_dispatch(app_conn, req, crate::remote_refusal::AppVia::Cards),
                audit: &|event, extra| {
                    ctx.registry
                        .lock()
                        .unwrap()
                        .audit(event, &device.id, &device.name, extra)
                },
                cors: cors_headers(),
                // 認可済みの role をそのまま渡す（受け口の二重の門はこの値で判定する）
                role: device.role,
                device_id: &device.id,
            };
            crate::remote_cards::handle_cards_request(request, p, url_full, &deps)
        }
        // #1999: PC の負荷と順番待ち（読む / 優先度 / 取り消し）。実装は `remote_resources` に
        // 閉じてあり、中身は FR-2.43 の `Request::Queue`（status / priority / cancel）を素通しするだけ
        // = PC の resources ビュー・CLI `tako queue`・MCP `tako_queue` と同じ口を通る（操作を新設しない）
        (_, p) if crate::remote_resources::owns_path(p) => {
            let deps = crate::remote_resources::ResourcesDeps {
                send: &|req| app_dispatch(app_conn, req, crate::remote_refusal::AppVia::Resources),
                audit: &|event, extra| {
                    ctx.registry
                        .lock()
                        .unwrap()
                        .audit(event, &device.id, &device.name, extra)
                },
                cors: cors_headers(),
                // 認可済みの role をそのまま渡す（受け口の二重の門はこの値で判定する）
                role: device.role,
                device_id: &device.id,
            };
            crate::remote_resources::handle_resources_request(request, p, &deps)
        }
        // #1079: ファイル API（一覧 / プレビュー / ダウンロード）と
        // #1084 / #1085 の書き込み（保存 / 送り直し）。実装は `remote_files` に
        // 閉じてあり、ここは受け渡しだけ（メソッドの振り分けも向こう側）
        // #1451: `DELETE`（ショートカットの削除）が加わったので、メソッドの列挙ではなく
        // **経路表が受け持つパスか**で渡す（表に載せた瞬間に配線される = 表が飾りにならない）
        (_, p) if crate::remote_files::owns_path(p) => {
            let deps = crate::remote_files::FilesDeps {
                send: &|req| app_request(app_conn, req),
                audit: &|event, extra| {
                    ctx.registry
                        .lock()
                        .unwrap()
                        .audit(event, &device.id, &device.name, extra)
                },
                cors: cors_headers(),
                // 全体閲覧の門（#1451）はこの値だけで決まる。
                // 認可はこの行より前の `required_role` + `authorize_device` が済ませており、
                // ここでは**確定した role をそのまま渡す**（再判定して食い違わせない）
                role: device.role,
            };
            crate::remote_files::handle_files_request(request, p, url_full, &deps)
        }
        _ => refuse(request, 404, crate::RemoteRefusal::ApiEndpointNotFound),
    }
}

/// `/api/tabs/<id>/master` から タブ id を取り出す
fn extract_tab_id(path: &str) -> Option<u64> {
    path.strip_prefix("/api/tabs/")?
        .strip_suffix("/master")?
        .parse::<u64>()
        .ok()
}

/// GET /api/master/profiles: master プロファイルの一覧（#1078）
///
/// **`tako orchestrator profiles list` と同じ 1 実装**（`dispatch_orchestrator_profiles`）を
/// 通すので、スマホが見る選択肢と AI / GUI が見る値が食い違わない。
/// ファイル直読みなので tako app が起動していなくても引ける（Observe role）
fn handle_master_profiles(request: tiny_http::Request) {
    let params = crate::dispatch::ProfilesParams {
        action: "list".into(),
        kind: Some("master".into()),
        ..Default::default()
    };
    match crate::dispatch::dispatch_orchestrator_profiles(params) {
        Ok(v) => respond(request, 200, Some(v.to_string())),
        Err(e) => respond(
            request,
            500,
            Some(json!({ "error": e.to_string() }).to_string()),
        ),
    }
}

/// POST /api/tabs: 新しいタブを作る（#1078。Manage role）
///
/// ボディは `{ "cwd": "<パス>" }`（省略可）。cwd の検査は `TabNew` の dispatch 側が正
/// （存在しない / フォルダでないは 400 相当で返る）。
/// **タブを作るだけ**で、master を立てるのは `/api/tabs/:id/master`
fn handle_tab_new(
    mut request: tiny_http::Request,
    ctx: &Arc<DaemonCtx>,
    device: &crate::remote_auth::Device,
    app_conn: &Arc<RwLock<AppConnection>>,
) {
    let parsed = match read_json_body(&mut request) {
        Ok(v) => v,
        Err(e) => return respond(request, 400, Some(json!({ "error": e }).to_string())),
    };
    let cwd = parsed["cwd"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from);
    ctx.registry.lock().unwrap().audit(
        "tab_new",
        &device.id,
        &device.name,
        // パスは監査ログへ書かない（#287 P2-2 と同基準）。指定の有無だけ残す
        json!({ "cwd_given": cwd.is_some() }),
    );
    let req = crate::protocol::Request::TabNew {
        title: None,
        // スマホから作ったタブは Mac 画面でも前に出す（受け入れ条件 ④ の「Mac 画面にも出る」を
        // 見つけやすくする。close / resize と同じ Manage 権限の範囲）
        focus: Some(true),
        cwd,
        pane: None,
    };
    match app_dispatch(app_conn, req, crate::remote_refusal::AppVia::TabNew) {
        Ok(v) => respond(request, 200, Some(v.to_string())),
        Err((status, e)) => respond(request, status, Some(json!({ "error": e }).to_string())),
    }
}

/// POST /api/tabs/:id/master: そのタブで master を起動する（#1078。Manage role）
///
/// ボディは `{ "profile": "<名前>" }`（省略時 `default`）。
///
/// **組み立て（プロファイル検証 / system prompt / 起動コマンド / role）は
/// `orchestrator::master_launch` が正**で、CLI の `tako master` と同じ順・同じ検証を通る。
/// ここがやるのは「どのペインへ流すか」と流し込みだけ。
/// 組み立てに失敗したらペインには何もしない（`command not found` を出さない = #983）
fn handle_tab_master(
    mut request: tiny_http::Request,
    ctx: &Arc<DaemonCtx>,
    device: &crate::remote_auth::Device,
    app_conn: &Arc<RwLock<AppConnection>>,
    path: &str,
) {
    let Some(tab_id) = extract_tab_id(path) else {
        return refuse(request, 400, crate::RemoteRefusal::TabIdInvalid);
    };
    let parsed = match read_json_body(&mut request) {
        Ok(v) => v,
        Err(e) => return respond(request, 400, Some(json!({ "error": e }).to_string())),
    };
    let profile = parsed["profile"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_string();

    // 組み立て（ペインに触る前）。プロファイル不正・CLI 不在はここで 400 になる
    let plan = match crate::orchestrator::master_launch::plan(&profile) {
        Ok(p) => p,
        Err(e) => return respond(request, 400, Some(json!({ "error": e }).to_string())),
    };

    // 流し先のペイン = そのタブのフォーカスペイン（新しいタブなら初期ペイン 1 枚）
    let list = match app_dispatch(
        app_conn,
        crate::protocol::Request::List,
        crate::remote_refusal::AppVia::MasterLaunch,
    ) {
        Ok(v) => v,
        Err((status, e)) => {
            return respond(request, status, Some(json!({ "error": e }).to_string()))
        }
    };
    let Some(pane_id) = focused_pane_of_tab(&list, tab_id) else {
        return refuse(request, 404, crate::RemoteRefusal::TabNotFound(tab_id));
    };

    ctx.registry.lock().unwrap().audit(
        "master_launch",
        &device.id,
        &device.name,
        json!({ "tab": tab_id, "pane": pane_id, "profile": plan.profile_name }),
    );

    // role を貼る（先に貼るので、コマンドが走り出した時点で master として見える）
    if let Err((status, e)) = app_dispatch(
        app_conn,
        crate::protocol::Request::Title {
            pane: Some(pane_id),
            title: None,
            role: Some(plan.pane_role.clone()),
        },
        crate::remote_refusal::AppVia::MasterLaunch,
    ) {
        return respond(request, status, Some(json!({ "error": e }).to_string()));
    }
    // タブ名は CLI と同じ決め方（#2120: 管轄プロジェクトの自動名。汎用 master は触らない）。
    // 自動名はユーザーが手で付けた名前を上書きしないので、応答には実際のタブ名を返す
    let mut tab_title = tab_title_of(&list, tab_id);
    if let Some(naming) = &plan.tab_naming {
        if let Ok(v) = app_dispatch(
            app_conn,
            crate::protocol::Request::TabRename {
                tab: Some(tab_id),
                pane: None,
                title: naming.title.clone(),
                source: naming.source.clone(),
            },
            crate::remote_refusal::AppVia::MasterLaunch,
        ) {
            if let Some(title) = v["title"].as_str() {
                tab_title = Some(title.to_string());
            }
        }
    }
    // 起動コマンドを流す（CLI の `tako master` と同じ `Send`）
    if let Err((status, e)) = app_dispatch(
        app_conn,
        crate::protocol::Request::Send {
            pane: Some(pane_id),
            text: plan.command.clone(),
            newline: true,
            tmux_session: None,
            await_prompt: false,
            paste_guard: None,
            attachments: Vec::new(),
            base_pane: None,
        },
        crate::remote_refusal::AppVia::MasterLaunch,
    ) {
        return respond(request, status, Some(json!({ "error": e }).to_string()));
    }

    let mut body = plan.to_json();
    body["tab"] = json!(tab_id);
    body["pane"] = json!(pane_id);
    body["tab_title"] = json!(tab_title);
    body["ok"] = json!(true);
    respond(request, 200, Some(body.to_string()))
}

/// タブ id からそのタブの名前を引く（`List` の応答を読むだけ）
fn tab_title_of(list: &Value, tab_id: u64) -> Option<String> {
    list["tabs"]
        .as_array()?
        .iter()
        .find(|t| t["id"].as_u64() == Some(tab_id))?["title"]
        .as_str()
        .map(str::to_string)
}

/// タブ id からそのタブのフォーカスペインを解く（`List` の応答を読むだけ）。
/// フォーカス情報が無いタブでは先頭ペインへ落とす（新しいタブは 1 枚しかない）
fn focused_pane_of_tab(list: &Value, tab_id: u64) -> Option<u64> {
    let tab = list["tabs"]
        .as_array()?
        .iter()
        .find(|t| t["id"].as_u64() == Some(tab_id))?;
    let panes = tab["panes"].as_array()?;
    panes
        .iter()
        .find(|p| p["focused"].as_bool() == Some(true))
        .or_else(|| panes.first())
        .and_then(|p| p["id"].as_u64())
}

/// IPC 経由で任意の dispatch を呼ぶ（#1078）。
///
/// 失敗の対応は 3 通り: app 不在 = 503 / **app が拒否 = 400（接続は捨てない）** /
/// 通信失敗 = 502 + 接続を捨てる。`via` は 503 の断りの括弧に入る操作の名前（表示言語で引く）。
/// 既存の `dispatch_input` / `dispatch_respond` / `dispatch_close` は
/// 拒否と通信失敗をまとめて 502 にするが（#425 が「ダイアログ不在」だけ 409 へ分けた形）、
/// ここは新規経路なので最初から分けている
fn app_dispatch(
    app_conn: &Arc<RwLock<AppConnection>>,
    request: crate::protocol::Request,
    via: crate::remote_refusal::AppVia,
) -> Result<Value, (u16, String)> {
    let mut conn = app_conn
        .write()
        .map_err(|_| (500u16, crate::RemoteRefusal::Internal.to_string()))?;
    let client = conn
        .get()
        .ok_or_else(|| (503u16, crate::RemoteRefusal::AppNotRunning(via).to_string()))?;
    match client.request_checked(request) {
        Ok(v) => Ok(v),
        // app が拒否した = 頼み方が悪い（存在しないフォルダ等）。
        // **接続は健全なので捨てない**（利用者の入力ミスで IPC を落とさない）
        Err(AppCallError::Rejected { code, message }) => {
            let status = if code == crate::protocol::error_code::INTERNAL {
                500
            } else {
                400
            };
            Err((status, message))
        }
        Err(AppCallError::Transport(e)) => {
            conn.invalidate();
            Err((502, e))
        }
    }
}

/// 添付の上限（正本は `tako_core::uploads`。`tako_send_input` の attachments と共有。#2743）
const MAX_UPLOAD_SIZE: u64 = tako_core::uploads::MAX_BYTES; // 20MB

/// POST /api/upload: リモート端末からのファイルアップロード（#285）
///
/// Interact role 必須 / 20MB 上限 / 保存先は対象ペインの cwd 配下
/// `.tako-remote-uploads/` 固定 / パス traversal 検証 / 実行権限なし。
/// 書くのは CLI / MCP の添付と同じ 1 実装（[`store_upload`] → `tako_core::uploads::stage_bytes`。
/// #3055）なので、同じ名前は上書きせずにずらし（返す `path` が実際の名前）、置き場に `.gitignore` を置く。
///
/// 本文の読み（#3068）: 読みの誤りを本文の終わりにしない（受信の期限切れは 408・ほかは 400 で理由つき）・
/// Content-Length と読んだ量を突き合わせる・上限を 1 バイト超えたら 413・multipart の終わりの区切りを必須にする。
/// 修正前は期限で止まった添付が「本文の終わり」と読まれ、`pane` が無いという見当違いの 400 になっていた。
/// `legacy` = #3068 の A/B の旧アーム（本文の読みと multipart の判定が修正前の形。呼び手が
/// `remote_http_recv::issue3068_legacy()` を渡す = テストは両方の腕を同じテストの中で走らせる）
fn handle_upload(
    mut request: tiny_http::Request,
    ctx: &Arc<DaemonCtx>,
    device: &crate::remote_auth::Device,
    pane_mapping: &Arc<RwLock<PaneMapping>>,
    legacy: bool,
) {
    const UPLOAD_DIR: &str = tako_core::uploads::DIR_NAME;

    // Content-Length の事前チェック（無い・読めないなら None = tiny_http も無いものとして読む）
    let declared = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Content-Length"))
        .and_then(|h| h.value.as_str().parse::<u64>().ok());
    if declared.unwrap_or(0) > MAX_UPLOAD_SIZE {
        // #3068: 読まない本文を tiny_http が要求を捨てるときに読み切ろうとして止まらないよう、受信側を畳む
        if !legacy {
            crate::remote_http_send::abandon_request_body();
        }
        return refuse(
            request,
            413,
            crate::RemoteRefusal::UploadTooLarge(MAX_UPLOAD_SIZE / (1024 * 1024)),
        );
    }

    // Content-Type が multipart/form-data であることを確認
    let content_type = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Content-Type"))
        .map(|h| h.value.as_str().to_string())
        .unwrap_or_default();
    let boundary = extract_multipart_boundary(&content_type);
    let Some(boundary) = boundary else {
        return refuse(request, 400, crate::RemoteRefusal::UploadNotMultipart);
    };

    // ボディを全て読む（#3068: 読みの誤りを本文の終わりにしない・上限を 1 バイト超えたら 413・
    // Content-Length と読んだ量を突き合わせる。1 実装 `remote_http_recv::read_upload_body`）
    let body = match crate::remote_http_recv::read_upload_body(
        request.as_reader(),
        declared,
        MAX_UPLOAD_SIZE,
        legacy,
    ) {
        Ok(body) => body,
        Err(e) => return refuse_upload_body(request, e),
    };

    // multipart パーシング（最小実装: file と pane フィールドを抽出）
    let (file_name, file_data, pane_id) = match parse_multipart(&body, &boundary, legacy) {
        Ok(parts) => parts,
        Err(e) => {
            return respond(request, 400, Some(json!({ "error": e }).to_string()));
        }
    };

    // ファイル名の traversal 検証
    if file_name.contains('/')
        || file_name.contains('\\')
        || file_name.contains("..")
        || file_name.is_empty()
    {
        return refuse(request, 400, crate::RemoteRefusal::UploadFileNameInvalid);
    }

    // cwd を取得（pane_mapping の pane_info から）
    let cwd = {
        let mapping = pane_mapping.read().unwrap();
        pane_id
            .parse::<u64>()
            .ok()
            .and_then(|id| mapping.pane_info.get(&id))
            .and_then(|info| info["cwd"].as_str())
            .map(String::from)
    };

    let Some(cwd) = cwd else {
        return refuse(request, 404, crate::RemoteRefusal::UploadPaneCwdUnknown);
    };

    // 置き場へ写す（#3055: CLI / MCP の添付と同じ 1 実装 `tako_core::uploads::stage_bytes` を通す =
    // 同じ名前を上書きせず `名前-2.拡張子` へずらし、置き場に `.gitignore` を置く）
    let stored_name = match store_upload(std::path::Path::new(&cwd), &file_name, &file_data) {
        Ok(name) => name,
        Err((status, refusal)) => return refuse(request, status, refusal),
    };

    // 監査ログ（ファイル名はペイン内容に準じ記録しない。バイト数のみ。#287 P2-2）
    ctx.registry.lock().unwrap().audit(
        "upload",
        &device.id,
        &device.name,
        json!({
            "bytes": file_data.len(),
            "pane": pane_id,
        }),
    );

    // 返すのは実際に書いた名前（同じ名前が在ってずらしたときは `名前-2.拡張子`。#3055）
    let relative_path = format!("{UPLOAD_DIR}/{stored_name}");
    respond(
        request,
        200,
        Some(
            json!({
                "ok": true,
                "path": relative_path,
                "size": file_data.len(),
            })
            .to_string(),
        ),
    )
}

/// 添付の本文を読めなかったときの断り（#3068）。応答の前に受信側を畳み（tiny_http が要求を捨てるときに残りの本文を
/// 読み切ろうとして、止まった相手を受信の期限ぶんもう一度待たない = `remote_http_send::abandon_request_body`）、
/// 受信の期限切れは audit.log へ `http_recv_stall` の 1 行を残す（経路と届いたバイト数だけ。ファイル名・
/// ペインの cwd・トークンは載せない）
fn refuse_upload_body(
    request: tiny_http::Request,
    error: crate::remote_http_recv::UploadBodyError,
) {
    use crate::remote_http_recv::UploadBodyError as E;
    // 実際に当たっている期限を畳む前に読む（受信側を畳んだソケットは macOS で SO_RCVTIMEO を読めない = 実測）。
    // 引き当てていない Windows は待ち受けへ当てた値 = 起動時の設定
    let stall = crate::remote_http_send::armed_read_timeout()
        .unwrap_or_else(|| crate::remote_http_recv::RecvConfig::current().stall);
    crate::remote_http_send::abandon_request_body();
    let refusal = match &error {
        E::TooLarge => crate::RemoteRefusal::UploadTooLarge(MAX_UPLOAD_SIZE / (1024 * 1024)),
        E::Incomplete { expected, received } => crate::RemoteRefusal::UploadBodyIncomplete {
            expected: *expected,
            received: *received,
        },
        E::Stalled { received } => {
            audit_serve(
                "http_recv_stall",
                json!({
                    "phase": "body",
                    "route": "/api/upload",
                    "received": received,
                    "stall_ms": u64::try_from(stall.as_millis()).unwrap_or(u64::MAX),
                }),
            );
            crate::RemoteRefusal::UploadBodyStalled {
                secs: stall.as_millis().div_ceil(1000) as u64,
            }
        }
        E::Read { error, .. } => crate::RemoteRefusal::UploadBodyUnreadable(error.clone()),
    };
    refuse(request, error.status(), refusal)
}

/// スマホの添付を対象ペインの作業ディレクトリの置き場へ写す（#3055）。返すのは置き場の中で
/// 実際に書いた名前（`handle_upload` はこれを相手へ返す）。
///
/// 書くのは CLI / MCP の添付と同じ 1 実装 `tako_core::uploads::stage_bytes`（上書きしない・
/// `.gitignore` を無ければ置く・リンクの置き場を断る・本人だけが読める形）。修正前の受け口が
/// 持っていた守りのうち、置き場の外へ書かないことの最後の確かめ（canonicalize の突き合わせ）と
/// 書き先の名前が既存のリンクなら断る（#287 P2-4）はここで続ける。A/B（`TAKO_3055_LEGACY=1`）は
/// 修正前の書き方 [`store_upload_legacy`] へ戻す
fn store_upload(
    cwd: &std::path::Path,
    file_name: &str,
    data: &[u8],
) -> Result<String, (u16, crate::RemoteRefusal)> {
    use crate::RemoteRefusal as R;
    if tako_core::uploads::issue3055_legacy() {
        return store_upload_legacy(cwd, file_name, data);
    }
    let upload_dir = tako_core::uploads::dir_in(cwd);
    let is_link = |p: &std::path::Path| {
        p.symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    };
    // 書き先の名前が既存のリンクなら断る（#287 P2-4）。`stage_bytes` は在る名前（リンクを含む）を
    // 使わずにずらすので外へは書かないが、置き場に仕込まれたリンクは修正前と同じく断って知らせる。
    // 置き場そのものがリンクのときは `stage_bytes` が断る（修正前と同じ順で置き場の断りを先に返す）
    if !is_link(&upload_dir) && is_link(&upload_dir.join(file_name)) {
        return Err((400, R::UploadTargetSymlink));
    }
    let staged = tako_core::uploads::stage_bytes(cwd, file_name, data)
        .map_err(|refusal| upload_refusal(&upload_dir, refusal))?;
    // 書いた先が置き場の中か最後に確かめる（traversal の二重の守り。名前は検査済みなので届かない想定）
    // 両辺とも境界 B26（`platform::path::canonicalize`）で解く = Windows の verbatim の有無で食い違わない
    let canonical_dir = tako_core::platform::path::canonicalize(&upload_dir)
        .map_err(|e| (500, R::UploadPathResolve(e.to_string())))?;
    if let Ok(canonical_target) = tako_core::platform::path::canonicalize(&staged.path) {
        if !canonical_target.starts_with(&canonical_dir) {
            let _ = std::fs::remove_file(&staged.path);
            return Err((400, R::UploadTraversal));
        }
    }
    staged
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or((500, R::UploadWrite(String::new())))
}

/// `tako_core::uploads` の断りをスマホの受け口の断り（状態コード + 文言）へ写す（#3055）。
/// 修正前から在る断りは同じ状態コード・同じ文言のまま返す
fn upload_refusal(
    upload_dir: &std::path::Path,
    refusal: tako_core::uploads::StageRefusal,
) -> (u16, crate::RemoteRefusal) {
    use crate::RemoteRefusal as R;
    use tako_core::uploads::StageRefusal as S;
    match refusal {
        S::DirSymlink(_) => (400, R::UploadDirSymlink),
        S::NameInvalid(_) | S::NoName(_) => (400, R::UploadFileNameInvalid),
        S::TooLarge { limit_mb, .. } => (413, R::UploadTooLarge(limit_mb)),
        // ペインの作業ディレクトリが消えている（修正前は置き場ごと作り直していた）
        S::CwdMissing(_) => (404, R::UploadPaneCwdUnknown),
        S::NamesExhausted(_) => (409, R::UploadNamesExhausted),
        S::Io { path, error } if path == upload_dir => (500, R::UploadDirCreate(error)),
        S::Io { error, .. } => (500, R::UploadWrite(error)),
        // ファイルの添付だけの断り（バイト列の写しでは起きない）
        other @ (S::NotAbsolute(_) | S::SourceMissing(_) | S::NotFile(_)) => {
            (500, R::UploadWrite(other.to_string()))
        }
    }
}

/// 修正前（#3055 の前）のスマホの添付の書き方。A/B（`TAKO_3055_LEGACY=1`）でだけ通る:
/// 置き場を素で作り（`.gitignore` を置かない）、同じ名前を切り詰めて上書きする
fn store_upload_legacy(
    cwd: &std::path::Path,
    file_name: &str,
    data: &[u8],
) -> Result<String, (u16, crate::RemoteRefusal)> {
    use crate::RemoteRefusal as R;
    let upload_dir = tako_core::uploads::dir_in(cwd);
    std::fs::create_dir_all(&upload_dir).map_err(|e| (500, R::UploadDirCreate(e.to_string())))?;
    if upload_dir
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err((400, R::UploadDirSymlink));
    }
    let target_path = upload_dir.join(file_name);
    if target_path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err((400, R::UploadTargetSymlink));
    }
    let canonical_dir = upload_dir
        .canonicalize()
        .map_err(|e| (500, R::UploadPathResolve(e.to_string())))?;
    save_received_file(&target_path, data).map_err(|e| (500, R::UploadWrite(e.to_string())))?;
    if let Ok(canonical_target) = target_path.canonicalize() {
        if !canonical_target.starts_with(&canonical_dir) {
            let _ = std::fs::remove_file(&target_path);
            return Err((400, R::UploadTraversal));
        }
    }
    Ok(file_name.to_string())
}

/// リモート端末から受け取ったファイルを本人だけが読み書きできる形で書く（#287 P2-1。本人以外が
/// 触る必要がない）。unix は 0600、Windows は中身を書く前に継承を切った本人 + SYSTEM の DACL
/// （境界 `platform::private_file`・#2581）。同じ名前を上書きしたときも書いた後で絞り直す
/// （作るときの mode は既に在るファイルへ効かない）。置き場（`.tako-remote-uploads/`）は
/// ペインの作業ディレクトリの中なので、unix と同じく絞らない。
///
/// #3055 からは修正前の書き方 [`store_upload_legacy`]（A/B の腕）だけが使う（本筋は
/// `tako_core::uploads::stage_bytes` = 上書きしない `create_new`）
fn save_received_file(path: &std::path::Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    tako_core::platform::private_file::create(path)?.write_all(data)?;
    let _ = tako_core::platform::private_file::restrict(path);
    Ok(())
}

/// multipart/form-data の boundary を抽出する
fn extract_multipart_boundary(content_type: &str) -> Option<String> {
    if !content_type.starts_with("multipart/form-data") {
        return None;
    }
    content_type.split(';').find_map(|part| {
        let part = part.trim();
        part.strip_prefix("boundary=")
            .map(|b| b.trim_matches('"').to_string())
    })
}

/// multipart ボディから file パートと pane フィールドを抽出する最小実装。
///
/// #3068: 終わりの区切り（`\r\n--<boundary>--`）を必須にし、ファイルの部分は次の区切りまでに限る（区切りが
/// 無ければ途中で切れた本文 = 断る）。修正前（`legacy` = A/B の旧アーム）は終わりの区切りを見ず、次の区切りが
/// 無ければファイルを本文の末尾までとして受けていた（途中で切れたファイルを 200 で保存しうる）
fn parse_multipart(
    body: &[u8],
    boundary: &str,
    legacy: bool,
) -> Result<(String, Vec<u8>, String), String> {
    let delimiter = format!("--{boundary}");
    let unterminated = || crate::RemoteRefusal::UploadMultipartUnterminated.to_string();
    if !legacy {
        let close = format!("\r\n{delimiter}--");
        if !body.windows(close.len()).any(|w| w == close.as_bytes()) {
            return Err(unterminated());
        }
    }
    let body_str_lossy = String::from_utf8_lossy(body);
    let parts: Vec<&str> = body_str_lossy.split(&delimiter).collect();

    let mut file_name = String::new();
    let mut file_data: Option<Vec<u8>> = None;
    let mut pane_id = String::new();

    for part in &parts {
        if part.starts_with("--") || part.is_empty() {
            continue;
        }
        let Some(header_end) = part.find("\r\n\r\n") else {
            continue;
        };
        let headers = &part[..header_end];
        let body_start = header_end + 4;
        let body_part = &part[body_start..];
        // 末尾の \r\n を除去
        let body_part = body_part.strip_suffix("\r\n").unwrap_or(body_part);

        if headers.contains("name=\"pane\"") {
            pane_id = body_part.trim().to_string();
        } else if headers.contains("name=\"file\"") {
            // filename の抽出
            if let Some(fname_start) = headers.find("filename=\"") {
                let rest = &headers[fname_start + 10..];
                if let Some(fname_end) = rest.find('"') {
                    file_name = rest[..fname_end].to_string();
                }
            }
            // バイナリデータの正確な抽出（lossy 変換ではなく元のバイト列から）
            let header_bytes = format!("{delimiter}{}", &part[..body_start]);
            let offset_in_body = body
                .windows(header_bytes.len())
                .position(|w| w == header_bytes.as_bytes());
            if let Some(offset) = offset_in_body {
                let data_start = offset + header_bytes.len();
                let next_delim = format!("\r\n{delimiter}");
                let data_end = body[data_start..]
                    .windows(next_delim.len())
                    .position(|w| w == next_delim.as_bytes())
                    .map(|p| data_start + p);
                // #3068: 次の区切りが無いファイルは途中で切れている（修正前は本文の末尾までを受けた）
                let data_end = match data_end {
                    Some(end) => end,
                    None if legacy => body.len(),
                    None => return Err(unterminated()),
                };
                file_data = Some(body[data_start..data_end].to_vec());
            }
        }
    }

    if file_name.is_empty() {
        return Err(crate::RemoteRefusal::UploadNoFile.to_string());
    }
    if pane_id.is_empty() {
        return Err(crate::RemoteRefusal::UploadPaneRequired.to_string());
    }
    let data = file_data.ok_or_else(|| crate::RemoteRefusal::UploadDataUnreadable.to_string())?;
    Ok((file_name, data, pane_id))
}

/// WS broadcaster 版のハンドラ（M-5: ペインごとの共有 broadcaster で接続数分の
/// tmux subprocess 乱立を解消）。
///
/// 認証（#283）: 機器ペアリングの二層認証（Observe 以上）。
/// 旧方式の `token.<T>` サブプロトコルは全廃 — serve が付与する identity ヘッダは
/// WS の upgrade リクエストにも載る（弾 0 実測）ため、REST と同じ認可を通せる。
/// デバイスの WS 接続数 0→1 / 1→0 で接続開始・終了の通知と監査を行い、
/// revoke 時は該当デバイスの subscriber を落として即時切断する
///
/// 受信の期限の見張り（#3068 `conn_watch`）: upgrade する接続は購読が続く間は見張りの外にする
/// （何も送らない購読が正しい形。送り出しが終わったら印を落とす）
fn handle_ws_v2(
    request: tiny_http::Request,
    ctx: &Arc<DaemonCtx>,
    shutdown: Arc<AtomicBool>,
    broadcasters: BroadcasterMap,
    app_conn: &Arc<RwLock<AppConnection>>,
    pane_mapping: &Arc<RwLock<PaneMapping>>,
    conn_watch: &Arc<crate::remote_http_recv::ConnWatch>,
) {
    // #287 P1: WS upgrade でも Origin を検証（ブラウザは WS に必ず Origin を付与する）
    if let Err(e) = check_request_origin(ctx, &request) {
        return respond(request, 403, Some(json!({ "error": e }).to_string()));
    }
    // #287 P1: クライアントが WS_PROTOCOL を提示していることを検証
    // （ブラウザは `new WebSocket(url, ["tako-remote"])` で送る）
    let ws_protocols = header_value(&request, "sec-websocket-protocol").unwrap_or_default();
    if !ws_protocols
        .split(',')
        .any(|p| p.trim().eq_ignore_ascii_case(WS_PROTOCOL))
    {
        return refuse(request, 400, crate::RemoteRefusal::WsProtocolRequired);
    }

    let url_full = request.url().to_string();
    // 二層認証（画面データは Observe role から）
    let device = match authorize_device_checked(ctx, &request, DeviceRole::Observe) {
        Ok(device) => device,
        Err((status, refusal)) => return refuse(request, status, refusal),
    };
    let Some(pane_param) = query_param(&url_full, "pane") else {
        return refuse(request, 400, crate::RemoteRefusal::WsPaneQueryRequired);
    };
    // 数値 PaneId → tmux ターゲットの解決（#423/#426: v2 API が返す数値 ID 対応）
    let pane = resolve_pane_param(&pane_param, app_conn, pane_mapping);
    let Some(ref pane) = pane else {
        return refuse(request, 404, crate::RemoteRefusal::PaneNotFound(pane_param));
    };
    let Some(ws_key) = header_value(&request, "sec-websocket-key") else {
        return refuse(request, 400, crate::RemoteRefusal::WsKeyMissing);
    };

    // 101 Switching Protocols
    let accept = tungstenite::handshake::derive_accept_key(ws_key.as_bytes());
    let response = tiny_http::Response::empty(101)
        .with_header(
            tiny_http::Header::from_bytes(&b"Sec-WebSocket-Accept"[..], accept.as_bytes())
                .expect("固定ヘッダ"),
        )
        .with_header(
            tiny_http::Header::from_bytes(&b"Sec-WebSocket-Protocol"[..], WS_PROTOCOL.as_bytes())
                .expect("固定ヘッダ"),
        );
    // upgrade で箱に入る前に、接続の 4 つ組の相手側を控える（#3047。送り出しが同じソケットを引き当てる）
    let peer = request.remote_addr().copied();
    // #3068: 購読の間は受信の期限の見張りの外（送り出しのスレッドが終わるまで印を持つ）
    let ws_hold = conn_watch.hold_ws(peer);
    // PWA のタブごとの印（#3047。同じ端末・同じ印のつなぎ直しで前の購読を外す）
    let client =
        query_param(&url_full, "client").filter(|c| crate::remote_ws_feed::valid_client_key(c));
    let feed_cfg = crate::remote_ws_feed::FeedConfig::current();
    let stream = request.upgrade("websocket", response);

    // broadcaster に subscribe して WS 配信スレッドを起動（subscriber はデバイス ID つき =
    // revoke 時に disconnect_device_ws で該当デバイスだけ即時切断できる）
    let (_, rx) = get_or_create_broadcaster(
        &broadcasters,
        pane,
        &device.id,
        client.as_deref(),
        &ctx.tmux_socket,
        shutdown,
        &feed_cfg,
    );

    // 接続開始（このデバイスの 1 本目の WS）なら通知 + 監査
    if ctx.ws_connect(&device.id) {
        ctx.registry.lock().unwrap().audit(
            "conn_open",
            &device.id,
            &device.name,
            json!({ "route": "/ws" }),
        );
        notify_desktop(&format!("{} が接続しました", device.name));
    }

    let ctx_fwd = ctx.clone();
    let device_fwd = device.clone();
    std::thread::Builder::new()
        .name("tako-remote-ws-forward".into())
        .spawn(move || {
            // broadcaster からのメッセージを WS クライアントへ中継する（#3047: 期限つきで書き、受信も読む）。
            // ループバック TCP なら upgrade 後のソケットを 4 つ組から引き当てて期限と受信の待ちを当てる
            let sock = match (&ctx_fwd.endpoint, peer) {
                (local_endpoint::Endpoint::Loopback(port), Some(peer)) if !feed_cfg.legacy => {
                    local_endpoint::adopt_upgraded_socket(
                        std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, *port)),
                        peer,
                    )
                }
                _ => None,
            };
            crate::remote_ws_feed::forward(stream, sock, rx, &feed_cfg);
            // 購読が終わった = 受信の期限の見張りへ戻す（#3068。接続はもう閉じている）
            drop(ws_hold);
            // 全 WS 切断（このデバイスの最後の 1 本）なら通知 + 監査。
            // 短時間の再接続（ネットワーク揺れ等）で通知が嵐にならないよう、
            // 猶予時間後にまだ切断中の場合のみ通知する（#423）
            if ctx_fwd.ws_disconnect(&device_fwd.id) {
                let device_id = device_fwd.id.clone();
                let device_name = device_fwd.name.clone();
                let ctx_delayed = ctx_fwd.clone();
                std::thread::Builder::new()
                    .name("ws-disconnect-notify".into())
                    .spawn(move || {
                        std::thread::sleep(WS_NOTIFY_GRACE);
                        if !ctx_delayed.ws_is_connected(&device_id) {
                            if let Ok(reg) = ctx_delayed.registry.lock() {
                                reg.audit(
                                    "conn_close",
                                    &device_id,
                                    &device_name,
                                    json!({ "route": "/ws" }),
                                );
                            }
                            notify_desktop(&format!("{device_name} が切断しました"));
                        }
                    })
                    .ok();
            }
        })
        .ok();
}

/// QR コードを PNG 画像として生成する。生成先のパスを返す
pub fn generate_qr_png(url: &str) -> io::Result<std::path::PathBuf> {
    use image::{GrayImage, Luma};
    use qrcode::QrCode;

    let code = QrCode::new(url.as_bytes())
        .map_err(|e| io::Error::other(format!("QR コードの生成に失敗: {e}")))?;

    let module_count = code.width() as u32;
    let module_px = 10u32;
    let quiet_zone = 4u32;
    let total = (module_count + quiet_zone * 2) * module_px;

    let mut img = GrayImage::from_pixel(total, total, Luma([255u8]));
    for y in 0..module_count {
        for x in 0..module_count {
            if code[(x as usize, y as usize)] == qrcode::Color::Dark {
                for dy in 0..module_px {
                    for dx in 0..module_px {
                        let px = (x + quiet_zone) * module_px + dx;
                        let py = (y + quiet_zone) * module_px + dy;
                        img.put_pixel(px, py, Luma([0u8]));
                    }
                }
            }
        }
    }

    // P0-3: QR はランダム名で state_dir 配下に保存（停止時に cleanup_state_files で削除される）
    let dir = ensure_state_dir()?;
    let nonce: u64 = {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut h = DefaultHasher::new();
        std::process::id().hash(&mut h);
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            .hash(&mut h);
        h.finish()
    };
    let path = dir.join(format!("qr-{nonce:016x}.png"));
    img.save(&path)
        .map_err(|e| io::Error::other(format!("PNG の保存に失敗: {e}")))?;
    restrict_permissions(&path);

    Ok(path)
}

// --- URL エンコーディング（最小実装。外部依存なし）---

mod urlencoding {
    pub fn decode(s: &str) -> String {
        let mut result = Vec::with_capacity(s.len());
        let bytes = s.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let Ok(b) =
                    u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
                {
                    result.push(b);
                    i += 3;
                    continue;
                }
            }
            result.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&result).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #2765: スマホの `{keys}` は生のキー（`SendKeys`）へ写り、名前は空白で区切る（#42 の綴り）。
    /// テキストの送信は従来どおり `Send`（貼り付けの確認の印つき）。A/B は修正前の形 = 名前を本文で打つ
    #[test]
    fn issue2765_keysはsend_keysへ写り名前は空白で区切る() {
        use crate::protocol::Request;
        let keys_of = |keys: &str| match input_request(
            Some(7),
            Some("tako-s".into()),
            "",
            true,
            Some(keys),
            Some("human"),
            false,
        ) {
            Request::SendKeys {
                pane,
                keys,
                tmux_session,
            } => {
                assert_eq!(pane, Some(7));
                assert_eq!(tmux_session.as_deref(), Some("tako-s"));
                keys
            }
            other => {
                panic!("#2765: {{keys}} が SendKeys へ写らない（名前を文字で打つ）: {other:?}")
            }
        };
        // PWA のクイックキーの名前（esc / tab / ^C / ↑ / ↓）と ctrl の組み合わせ（`C-<英字>`）
        for name in ["Escape", "Tab", "C-c", "Up", "Down", "C-a"] {
            assert_eq!(keys_of(name), vec![name.to_string()]);
        }
        assert_eq!(keys_of("C-c C-c"), vec!["C-c", "C-c"]);
        assert_eq!(keys_of("  Escape   Enter "), vec!["Escape", "Enter"]);
        // 空の列は dispatch が断る（`KeyRefusal::Empty`）。ここで本文へ落とさない
        assert_eq!(keys_of(""), Vec::<String>::new());

        // テキストは Send のまま（paste_guard の印も付く）
        match input_request(Some(7), None, "ls", true, None, Some("human"), false) {
            Request::Send {
                text,
                newline,
                paste_guard,
                ..
            } => {
                assert_eq!((text.as_str(), newline), ("ls", true));
                assert_eq!(paste_guard.as_deref(), Some("human"));
            }
            other => panic!("テキストは Send: {other:?}"),
        }
        // A/B（TAKO_2765_LEGACY=1）: 修正前は名前を改行なしの本文で打っていた
        match input_request(Some(7), None, "", true, Some("Escape"), Some("human"), true) {
            Request::Send {
                text,
                newline,
                paste_guard,
                ..
            } => {
                assert_eq!((text.as_str(), newline), ("Escape", false));
                assert_eq!(paste_guard, None, "キーには貼り付けの印を付けない（#2050）");
            }
            other => panic!("A/B は修正前の Send: {other:?}"),
        }
    }

    /// #2765 の偽の app: 1 本ずつ受けて要求の封筒（`method` / `params`）を控え、`reply` の封筒で答える
    #[cfg(unix)]
    fn fake_app_2765(
        dir: &std::path::Path,
        reply: crate::protocol::ResponseEnvelope,
        connections: usize,
    ) -> (String, std::thread::JoinHandle<Vec<Value>>) {
        use std::io::{BufRead, BufReader, Write};
        let sock = dir.join("app.sock");
        let listener = std::os::unix::net::UnixListener::bind(&sock).expect("UDS");
        let body = serde_json::to_string(&reply).expect("JSON");
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..connections {
                let Ok((stream, _)) = listener.accept() else {
                    break;
                };
                let mut line = String::new();
                let _ = BufReader::new(stream.try_clone().expect("clone")).read_line(&mut line);
                let envelope: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                seen.push(envelope);
                let mut w = stream;
                let _ = writeln!(w, "{body}");
            }
            seen
        });
        (sock.display().to_string(), server)
    }

    /// #2765: キーの断り（知らない名前・ダイアログ中）は app の答え = 400 で返し、IPC の接続を捨てない
    /// （捨てると次の再接続まで 5 秒、スマホの操作が全部 503 になる）。送る要求は SendKeys。
    /// A/B（`TAKO_2765_LEGACY=1`）は修正前 = 名前を本文の Send で打ち、断りは 502 で接続を捨てる
    #[cfg(unix)]
    #[test]
    fn issue2765_keysの断りは400でipc接続を捨てない() {
        // A/B の env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue2765_keysの断りは400でipc接続を捨てない) {
            return;
        }
        let refusal = "選択肢ダイアログ（usage_limit）が表示中のため送信を中止した";
        let run = |legacy: bool| {
            if legacy {
                std::env::set_var(KEYS_LEGACY_ENV, "1");
            } else {
                std::env::remove_var(KEYS_LEGACY_ENV);
            }
            let dir = tako_core::test_residue::ScratchDir::new("i2765");
            let (socket, server) = fake_app_2765(
                &dir,
                crate::protocol::ResponseEnvelope::err(
                    1,
                    crate::protocol::error_code::OPERATION,
                    refusal,
                ),
                1,
            );
            let app_conn = Arc::new(RwLock::new(AppConnection {
                client: Some(AppIpcClient {
                    socket,
                    token: "t".into(),
                    read_timeout: APP_IPC_READ_TIMEOUT,
                }),
                last_attempt: std::time::Instant::now(),
            }));
            let out = dispatch_send(
                &app_conn,
                Some(3),
                None,
                "",
                true,
                Some("Escape"),
                Some("human"),
            );
            // 接続を捨てたか。ロックは取らない（IPC のロックは `with_app_ipc` の中だけ = #1403 の番犬）。
            // 呼び終えた後は持ち主がこの 1 つだけなので取り出して読む（#2774 のテストと同じ形）
            let kept = Arc::try_unwrap(app_conn)
                .ok()
                .and_then(|lock| lock.into_inner().ok())
                .expect("呼び終えた後は接続の持ち主が 1 つだけ残る")
                .client
                .is_some();
            let seen = server.join().expect("偽 app");
            (out, kept, seen)
        };

        let (out, kept, seen) = run(false);
        assert_eq!(
            out.as_ref().map_err(|e| e.0),
            Err(400),
            "#2765: キーの断りは 400: {out:?}"
        );
        assert!(
            out.as_ref().is_err_and(|e| e.1 == refusal),
            "断りの文は app の文のまま: {out:?}"
        );
        assert!(
            kept,
            "#2765: 断りで IPC の接続を捨てた（次の 5 秒が 503 になる）"
        );
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0]["method"], "send_keys",
            "#2765: {{keys}} が SendKeys で届かない: {}",
            seen[0]
        );
        assert_eq!(seen[0]["params"]["keys"], json!(["Escape"]));

        // A/B: 修正前の形（名前を本文で打つ・断りで接続を捨てる）
        let (out, kept, seen) = run(true);
        std::env::remove_var(KEYS_LEGACY_ENV);
        assert_eq!(out.as_ref().map_err(|e| e.0), Err(502), "{out:?}");
        assert!(!kept, "A/B は修正前どおり接続を捨てる");
        assert_eq!(seen[0]["method"], "send", "{}", seen[0]);
        assert_eq!(seen[0]["params"]["text"], "Escape");
    }

    /// #2582: daemon の門は `tako remote serve` ちょうどだけ（`--help` や別のサブコマンドでは外さない）
    #[test]
    fn issue2582_daemonの門はserveの起動だけ() {
        let args = |a: &[&str]| a.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        assert!(is_serve_invocation(args(&SERVE_ARGS)));
        assert!(is_serve_invocation(args(&["remote", "serve"])));
        for other in [
            &["remote", "serve", "--help"][..],
            &["remote", "start"],
            &["mcp", "serve"],
            &["serve", "remote"],
            &["remote"],
            &[],
        ] {
            assert!(!is_serve_invocation(args(other)), "{other:?}");
        }
    }

    /// #2781 の砂場: 置き場と、そこを指すガード（PID ファイル = `pid`・PID に紐づく記録 = `serve` / `peer`）
    fn owned_files_in(dir: &std::path::Path, legacy: bool) -> OwnedDaemonFiles {
        OwnedDaemonFiles::new(
            legacy,
            dir.join("pid"),
            vec![dir.join("serve"), dir.join("peer")],
        )
    }

    /// #2781: 断った出口（ガードの drop）で、自分が書いたままのファイルと PID に紐づく記録を消す。
    /// 書いていないファイル（起こしている途中の印・利用者の意図の記録）は残す
    #[test]
    fn issue2781_断った出口で自分が書いた起動の痕跡を消す() {
        let scratch = tako_core::test_residue::ScratchDir::new("remote-2781-owned");
        let dir = scratch.path();
        let mut owned = owned_files_in(dir, false);
        owned.write_secret(&dir.join("port"), "54330").unwrap();
        owned
            .write_secret(&dir.join("pid"), "4242\n/x/tako\n1\n")
            .unwrap();
        owned.write_secret(&dir.join("token"), "t0ken").unwrap();
        for other in ["serve", "peer", "starting", "desired"] {
            std::fs::write(dir.join(other), "{}").unwrap();
        }
        drop(owned);
        for gone in ["port", "pid", "token", "serve", "peer"] {
            assert!(!dir.join(gone).exists(), "{gone} が残っている");
        }
        for kept in ["starting", "desired"] {
            assert!(dir.join(kept).exists(), "書いていない {kept} まで消した");
        }
    }

    /// #2781: 書いた後に別の daemon が書き直したファイルは消さない。PID ファイルが書き直されていれば、
    /// PID に紐づく記録（自己検査・接続元検証）もその daemon のものなので消さない
    #[test]
    fn issue2781_別のdaemonが書き直したファイルは消さない() {
        let scratch = tako_core::test_residue::ScratchDir::new("remote-2781-rewritten");
        let dir = scratch.path();
        let mut owned = owned_files_in(dir, false);
        owned.write_secret(&dir.join("port"), "54330").unwrap();
        owned.write_secret(&dir.join("pid"), "4242\n").unwrap();
        owned.write_secret(&dir.join("token"), "t0ken").unwrap();
        std::fs::write(dir.join("port"), "54331").unwrap();
        std::fs::write(dir.join("pid"), "4343\n").unwrap();
        std::fs::write(dir.join("serve"), "{}").unwrap();
        drop(owned);
        assert_eq!(std::fs::read_to_string(dir.join("port")).unwrap(), "54331");
        assert_eq!(std::fs::read_to_string(dir.join("pid")).unwrap(), "4343\n");
        assert!(
            dir.join("serve").exists(),
            "別の daemon の自己検査の記録を消した"
        );
        assert!(!dir.join("token").exists(), "自分のトークンが残っている");
    }

    /// #2781: PID ファイルを書く前に断った出口（Tailscale の不足ほか）は port だけを消し、
    /// PID に紐づく記録（前の daemon のもの）には触らない。正常な終了（`cleanup_state_files` の後）は何もしない
    #[test]
    fn issue2781_pidを書く前の出口と正常な終了() {
        let scratch = tako_core::test_residue::ScratchDir::new("remote-2781-early");
        let dir = scratch.path();
        let mut owned = owned_files_in(dir, false);
        owned.write_secret(&dir.join("port"), "54330").unwrap();
        std::fs::write(dir.join("serve"), "{}").unwrap();
        drop(owned);
        assert!(!dir.join("port").exists(), "port ファイルが残っている");
        assert!(
            dir.join("serve").exists(),
            "PID を書く前なのに PID に紐づく記録を消した"
        );

        // 正常な終了: 掃除の後に来るので消す相手が無い（後から来た daemon の port も消さない）
        let mut owned = owned_files_in(dir, false);
        owned.write_secret(&dir.join("port"), "54330").unwrap();
        std::fs::remove_file(dir.join("port")).unwrap();
        std::fs::write(dir.join("port"), "54332").unwrap();
        drop(owned);
        assert_eq!(std::fs::read_to_string(dir.join("port")).unwrap(), "54332");
    }

    /// #2781: A/B（`TAKO_2781_LEGACY=1`）は何も消さない = 修正前。書けなかったファイルは覚えない
    #[test]
    fn issue2781_abでは消さず書けなかったものは覚えない() {
        let scratch = tako_core::test_residue::ScratchDir::new("remote-2781-legacy");
        let dir = scratch.path();
        let mut owned = owned_files_in(dir, true);
        owned.write_secret(&dir.join("port"), "54330").unwrap();
        owned.write_secret(&dir.join("pid"), "4242\n").unwrap();
        drop(owned);
        assert!(dir.join("port").exists() && dir.join("pid").exists());

        let mut owned = owned_files_in(dir, false);
        let missing = dir.join("no-such-dir").join("port");
        assert!(owned.write_secret(&missing, "1").is_err());
        assert!(owned.written.is_empty(), "書けなかったファイルを覚えた");
    }

    /// #2793 の偽 tailscale: serve の設定は隣の `serve.json` に持ち、呼び出しを `calls.log` に残す
    #[cfg(unix)]
    const FAKE_SERVE_TS: &str = r#"#!/bin/sh
D="$(dirname "$0")"
while [ $# -gt 0 ]; do case "$1" in --socket) shift 2 ;; *) break ;; esac; done
echo "$*" >> "$D/calls.log"
case "$1 ${2:-} ${3:-}" in
  "serve status "*) cat "$D/serve.json" ;;
  "serve --https=443 off") echo '{}' > "$D/serve.json" ;;
  *) exit 1 ;;
esac
"#;

    /// #2793 の serve の設定（HTTPS:443 の "/" → `target`）
    #[cfg(unix)]
    fn serve_json_to(target: &str) -> String {
        format!(
            "{{\"TCP\":{{\"443\":{{\"HTTPS\":true}}}},\"Web\":{{\"fake-2793.tailfake.ts.net:443\":\
             {{\"Handlers\":{{\"/\":{{\"Proxy\":\"{target}\"}}}}}}}}}}"
        )
    }

    /// #2793 の砂場: 偽 tailscale と、いまの serve の設定を置き、その相手を指す handle を返す
    #[cfg(unix)]
    fn fake_serve_handle(
        dir: &std::path::Path,
        serve_json: &str,
    ) -> Arc<Mutex<crate::tailscale::ServeHandle>> {
        std::fs::write(dir.join("serve.json"), serve_json).unwrap();
        let cli = dir.join("tailscale");
        tako_core::fake_exec::write_script(&cli, FAKE_SERVE_TS);
        Arc::new(Mutex::new(crate::tailscale::ServeHandle {
            cli: cli.display().to_string(),
            socket: None,
            variant_key: "auto",
            node: None,
        }))
    }

    /// #2793 の砂場の偽 tailscale の呼び出し（1 行 1 回。`--socket` を外した引数）
    #[cfg(unix)]
    fn fake_serve_calls(dir: &std::path::Path) -> Vec<String> {
        std::fs::read_to_string(dir.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[cfg(unix)]
    const OURS_2793: &str = "http://127.0.0.1:54883";

    /// #2793: 張った後の出口で断る（ガードの drop）と、自分の到達先を向いている serve を外す
    #[cfg(unix)]
    #[test]
    fn issue2793_断った出口で自分が張ったserveを外す() {
        let scratch = tako_core::test_residue::ScratchDir::new("remote-2793-release");
        let dir = scratch.path();
        let handle = fake_serve_handle(dir, &serve_json_to(OURS_2793));
        let mut owned = owned_files_in(dir, false);
        owned.hold_serve(handle, OURS_2793.to_string());
        drop(owned);
        assert_eq!(
            std::fs::read_to_string(dir.join("serve.json")).unwrap(),
            "{}\n",
            "張った serve が残っている"
        );
        assert_eq!(
            fake_serve_calls(dir),
            vec!["serve status --json", "serve --https=443 off"]
        );
    }

    /// #2793: 自分の到達先を向いていない設定（別の daemon が張り直したもの・利用者の設定・パス分け）は外さない
    #[cfg(unix)]
    #[test]
    fn issue2793_自分の到達先を向いていない設定は外さない() {
        let other_handlers = "{\"TCP\":{\"443\":{\"HTTPS\":true}},\"Web\":{\"fake-2793.tailfake.ts.net:443\":\
             {\"Handlers\":{\"/a\":{\"Proxy\":\"http://127.0.0.1:1\"},\"/b\":{\"Proxy\":\"http://127.0.0.1:2\"}}}}}";
        for (name, serve) in [
            ("別の daemon", serve_json_to("http://127.0.0.1:54884")),
            ("利用者の設定", serve_json_to("http://192.168.1.5:8080")),
            ("パス分け", other_handlers.to_string()),
            ("設定なし", "{}".to_string()),
        ] {
            let scratch = tako_core::test_residue::ScratchDir::new("remote-2793-foreign");
            let dir = scratch.path();
            let handle = fake_serve_handle(dir, &serve);
            let mut owned = owned_files_in(dir, false);
            owned.hold_serve(handle, OURS_2793.to_string());
            drop(owned);
            assert_eq!(
                std::fs::read_to_string(dir.join("serve.json")).unwrap(),
                serve,
                "{name} の設定を外した"
            );
            assert_eq!(
                fake_serve_calls(dir),
                vec!["serve status --json"],
                "{name}: 読むだけで外さない"
            );
        }
    }

    /// #2793: 明示で外した後（URL の書き出しの失敗・502・正常な終了）のガードは tailscale を呼ばない。
    /// 持たせていない（`TAKO_REMOTE_TEST_MODE=1` = serve を張らない）ガードも呼ばない
    #[cfg(unix)]
    #[test]
    fn issue2793_外した後と持たせていないガードはtailscaleを呼ばない() {
        let scratch = tako_core::test_residue::ScratchDir::new("remote-2793-once");
        let dir = scratch.path();
        let handle = fake_serve_handle(dir, &serve_json_to(OURS_2793));
        let mut owned = owned_files_in(dir, false);
        owned.hold_serve(handle, OURS_2793.to_string());
        owned.release_serve("daemon_exit");
        assert_eq!(
            std::fs::read_to_string(dir.join("serve.json")).unwrap(),
            "{}\n"
        );
        // 外した後に別の daemon が同じ到達先へ張り直しても（ありえないが）、2 度目は外さない
        std::fs::write(dir.join("serve.json"), serve_json_to(OURS_2793)).unwrap();
        drop(owned);
        assert_eq!(
            fake_serve_calls(dir),
            vec!["serve status --json", "serve --https=443 off"],
            "外した後のガードが tailscale を呼んだ"
        );

        let scratch = tako_core::test_residue::ScratchDir::new("remote-2793-unheld");
        let dir = scratch.path();
        let _handle = fake_serve_handle(dir, &serve_json_to(OURS_2793));
        drop(owned_files_in(dir, false));
        assert!(
            fake_serve_calls(dir).is_empty(),
            "持たせていないガードが tailscale を呼んだ"
        );
    }

    /// #2793: A/B（`TAKO_2793_LEGACY=1`）は Drop で外さない = 修正前。明示で外す出口は A/B でも外す（修正前と同じ）。
    /// ファイルの A/B（`TAKO_2781_LEGACY=1`）は serve を外すかに影響しない
    #[cfg(unix)]
    #[test]
    fn issue2793_abではdropで外さず明示の出口は外す() {
        let scratch = tako_core::test_residue::ScratchDir::new("remote-2793-legacy");
        let dir = scratch.path();
        let handle = fake_serve_handle(dir, &serve_json_to(OURS_2793));
        let mut owned = owned_files_in(dir, false);
        owned.serve_legacy = true;
        owned.hold_serve(handle.clone(), OURS_2793.to_string());
        drop(owned);
        assert_eq!(
            std::fs::read_to_string(dir.join("serve.json")).unwrap(),
            serve_json_to(OURS_2793),
            "A/B なのに外した"
        );
        assert!(fake_serve_calls(dir).is_empty());

        let mut owned = owned_files_in(dir, false);
        owned.serve_legacy = true;
        owned.hold_serve(handle.clone(), OURS_2793.to_string());
        owned.release_serve("backend_unreachable");
        drop(owned);
        assert_eq!(
            std::fs::read_to_string(dir.join("serve.json")).unwrap(),
            "{}\n",
            "A/B でも明示の出口は外す"
        );

        std::fs::write(dir.join("serve.json"), serve_json_to(OURS_2793)).unwrap();
        let mut owned = owned_files_in(dir, true);
        owned.hold_serve(handle, OURS_2793.to_string());
        drop(owned);
        assert_eq!(
            std::fs::read_to_string(dir.join("serve.json")).unwrap(),
            "{}\n",
            "ファイルの A/B（TAKO_2781_LEGACY）で serve まで外さなくなった"
        );
    }

    /// #2793: 外す相手は共有の handle の**いまの**相手（稼働中の自己検査が張り替えた相手 = #1049）
    #[cfg(unix)]
    #[test]
    fn issue2793_外す相手は共有のhandleのいまの相手() {
        let scratch = tako_core::test_residue::ScratchDir::new("remote-2793-follow");
        let dir = scratch.path();
        let old = fake_serve_handle(dir, &serve_json_to(OURS_2793));
        let moved = dir.join("node-b");
        std::fs::create_dir_all(&moved).unwrap();
        let now = fake_serve_handle(&moved, &serve_json_to(OURS_2793));
        let mut owned = owned_files_in(dir, false);
        owned.hold_serve(old.clone(), OURS_2793.to_string());
        let switched = lock_handle(&now).clone();
        *lock_handle(&old) = switched;
        drop(owned);
        assert_eq!(
            std::fs::read_to_string(moved.join("serve.json")).unwrap(),
            "{}\n",
            "いまの相手の設定が残っている"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("serve.json")).unwrap(),
            serve_json_to(OURS_2793),
            "張り替える前の相手へ話した"
        );
    }

    /// #2582: audit.log の 1 行は名前だけ（値 = トークン・セッション ID を載せない）。外すものが無ければ書かない
    #[test]
    fn issue2582_起動時に外したenvの記録は名前だけで何もしなければ書かない() {
        use tako_core::host_env::{plan, Applied, Carried};
        let env: HashMap<&str, &str> = [
            ("TAKO_PANE_ID", "7"),
            ("TAKO_TOKEN", "token-not-for-logs"),
            ("CLAUDECODE", "1"),
            ("CLAUDE_CODE_SESSION_ID", "session-not-for-logs"),
            ("GIT_EDITOR", "true"),
            ("TAKO_ISOLATED", "1"),
        ]
        .into_iter()
        .collect();
        let get = |n: &str| env.get(n).map(std::ffi::OsString::from);
        let applied = Applied {
            legacy: false,
            from_pane: Some("7".into()),
            plan: plan(&get, ':'),
            reexeced: None,
        };
        // 外したが起こし直していない（Windows か exec の失敗）
        let row = startup_env_record(&applied, Some("No such file or directory (os error 2)"))
            .expect("1 行");
        assert_eq!(row["action"], "in_process");
        assert_eq!(row["pane"], 7);
        assert_eq!(row["exec_error"], "No such file or directory (os error 2)");
        let names = row["names"].as_array().expect("names");
        for want in [
            "TAKO_PANE_ID",
            "TAKO_TOKEN",
            "CLAUDECODE",
            "CLAUDE_CODE_SESSION_ID",
            "GIT_EDITOR",
        ] {
            assert!(names.contains(&json!(want)), "{want}: {row}");
        }
        assert!(
            !names.contains(&json!("TAKO_ISOLATED")),
            "隔離の指定まで外した: {row}"
        );
        let text = row.to_string();
        assert!(
            !text.contains("token-not-for-logs") && !text.contains("session-not-for-logs"),
            "{text}"
        );
        // A/B（外していない）
        let legacy = Applied {
            legacy: true,
            ..applied.clone()
        };
        assert_eq!(
            startup_env_record(&legacy, None).expect("1 行")["action"],
            "legacy"
        );
        // 起こし直した後の自分（前の自分が外した名前を印で受け取った）
        let reexeced = Applied {
            reexeced: Some(Carried {
                from_pane: Some("7".into()),
                names: vec!["TAKO_PANE_ID".into(), "GIT_EDITOR".into()],
            }),
            ..Applied::default()
        };
        let row = startup_env_record(&reexeced, None).expect("1 行");
        assert_eq!(row["action"], "exec");
        assert_eq!(row["pane"], 7);
        assert_eq!(row["names"], json!(["TAKO_PANE_ID", "GIT_EDITOR"]));
        assert_eq!(row["exec_error"], Value::Null);
        // 何もしていない（GUI の自動復帰の daemon = GUI が外した後の env）は書かない
        assert_eq!(startup_env_record(&Applied::default(), None), None);
    }

    /// #2050: スマホの入力の応答。確認の段で送らなかったら 409 と伏せ字、警告だけの段は 200 に
    /// 伏せ字を添え、当たらない入力は今までどおり 200 だけ
    #[test]
    fn issue2050_入力の応答は送らなかったら409と伏せ字_警告は200に添える() {
        let guard = json!({
            "verdict": "confirm",
            "findings": [{ "rule": "github_token", "line": 1, "masked": "ghp_…qrst" }],
        });
        let (status, body) = input_reply(&json!({ "sent": false, "paste_guard": guard }));
        assert_eq!(status, 409);
        assert_eq!(body["paste_guard"]["findings"][0]["masked"], "ghp_…qrst");
        // 文は daemon の表示言語（#2365）。日英どちらの正本の文でも当たる
        let error = body["error"].as_str().unwrap();
        assert!(
            [tako_core::i18n::Lang::Ja, tako_core::i18n::Lang::En]
                .into_iter()
                .any(|lang| error == crate::RemoteRefusal::InputSecretSuspected.text_in(lang)),
            "{error}"
        );
        let warned = json!({ "queued": true, "paste_guard": { "verdict": "warn" } });
        let (status, body) = input_reply(&warned);
        assert_eq!((status, body["ok"].clone()), (200, json!(true)));
        assert_eq!(body["paste_guard"]["verdict"], "warn");
        for plain in [Value::Null, json!({ "queued": true })] {
            assert_eq!(input_reply(&plain), (200, json!({ "ok": true })));
        }
    }

    /// #3120: `/api/me` は daemon の表示言語を `lang` で返す（PWA が自分で組む文の言語。
    /// 登録済み / 未登録のどちらの枝にも載り、他の欄は変えない）
    #[test]
    fn issue3120_api_meは表示言語をlangで返す() {
        use tako_core::i18n::Lang;
        for (lang, want) in [(Lang::Ja, "ja"), (Lang::En, "en")] {
            let mut registered = json!({ "registered": true, "role": "observe" });
            insert_display_lang(&mut registered, lang);
            assert_eq!(
                registered,
                json!({ "registered": true, "role": "observe", "lang": want })
            );
            let mut unregistered = json!({ "registered": false, "pending": false });
            insert_display_lang(&mut unregistered, lang);
            assert_eq!(unregistered["lang"], want);
        }
        // 本文が object でない（起こりえないが）なら何もしない = 壊さない
        let mut not_object = Value::Null;
        insert_display_lang(&mut not_object, Lang::Ja);
        assert_eq!(not_object, Value::Null);
    }

    /// 既定の state_dir（差し替えない = テストの data dir の下の `remote/`）を共有するテストを直列にする。
    ///
    /// env（`TAKO_REMOTE_STATE_DIR` 等）を書き換えるテストは、#2400 から `run_alone!` で
    /// **その 1 本だけの子**で走る（親のプロセスの env は誰も書き換えない）。以前はこのロックで
    /// env の窓を囲んでいたが、同じ env を読む別のモジュール（`platform::local_endpoint` の
    /// `TAKO_841_LEGACY` など）は別のロックを取るので止められなかった。子の中で取っても空振りする
    static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    // --- #972: scrollback の対象指定の解釈 -------------------------------------

    /// **#972 の回帰**: 数値の PaneId を器のセッション名として扱わない。
    ///
    /// 旧実装は指定をそのまま tmux ターゲットにしていたので、`1` は
    /// `=1` になり Windows では `no server running on session '<socket>__1'` になった
    #[test]
    fn 数値の対象指定はペインidとして解釈する() {
        assert_eq!(
            parse_scrollback_target("1").unwrap(),
            ScrollbackTarget::Pane(1)
        );
        assert_eq!(
            parse_scrollback_target("  42\t").unwrap(),
            ScrollbackTarget::Pane(42)
        );
        assert_eq!(
            parse_scrollback_target("0").unwrap(),
            ScrollbackTarget::Pane(0)
        );
    }

    #[test]
    fn 器のセッション名はそのまま通る() {
        assert_eq!(
            parse_scrollback_target("tako-abc123def456").unwrap(),
            ScrollbackTarget::Session("tako-abc123def456".into())
        );
    }

    /// ターゲット式で来たらセッション部だけを採る。`SessionRef` はターゲット式を
    /// 構造で弾く（#428）ので、剥がさないと到達解決の時点で InvalidSession になる
    #[test]
    fn ターゲット式はセッション部だけを採る() {
        for spec in ["tako-abc:0.0", "tako-abc:", "tako-abc:1.2"] {
            assert_eq!(
                parse_scrollback_target(spec).unwrap(),
                ScrollbackTarget::Session("tako-abc".into()),
                "spec={spec}"
            );
        }
    }

    #[test]
    fn 空の対象指定は理由つきで断る() {
        for spec in ["", "   ", ":0.0"] {
            assert!(parse_scrollback_target(spec).is_err(), "spec={spec:?}");
        }
    }

    /// 解釈した結果は必ず `SessionRef` として通る形であること
    /// （ここで通らない形を作ると到達解決が InvalidSession で落ちる）
    #[test]
    fn 解釈済みのセッション名は到達解決を通る形になる() {
        let ScrollbackTarget::Session(name) = parse_scrollback_target("tako-abc:0.0").unwrap()
        else {
            panic!("セッション名として解釈されなかった");
        };
        assert!(
            tako_core::backend::SessionRef::new(&name).is_ok(),
            "SessionRef が受け付けない形: {name}"
        );
    }

    // --- #1038: ループバック TCP の待ち受けと自己疎通チェック -------------------

    #[test]
    fn 待ち受けの既定はループバックtcp() {
        // 既定（未指定 / 空）はループバック TCP。どの tailscaled 変種でも dial できる形
        for raw in [None, Some(""), Some("tcp"), Some("loopback"), Some("auto")] {
            assert_eq!(
                parse_endpoint_spec(raw).unwrap(),
                local_endpoint::EndpointSpec::Loopback,
                "raw={raw:?}"
            );
        }
    }

    #[test]
    fn unixは明示したときだけ選ばれる() {
        let spec = parse_endpoint_spec(Some("unix"));
        if local_endpoint::unix_supported() {
            assert!(matches!(
                spec.unwrap(),
                local_endpoint::EndpointSpec::Unix(_)
            ));
        } else {
            // unix socket を持たない OS では理由と次の一手を返す
            let e = spec.unwrap_err().text_in(tako_core::i18n::Lang::Ja);
            assert!(e.contains("ループバック TCP"), "{e}");
        }
    }

    #[test]
    fn 待ち受け指定の不正値は理由つきで拒否される() {
        let e = parse_endpoint_spec(Some("http"))
            .unwrap_err()
            .text_in(tako_core::i18n::Lang::Ja);
        assert!(e.contains("tcp"), "{e}");
        assert!(e.contains("unix"), "{e}");
    }

    #[test]
    fn 到達先はポートファイル優先で復元される() {
        let sock = std::path::Path::new("/tmp/tako-test.sock");
        // ポートファイルがあれば TCP
        assert_eq!(
            endpoint_from_state(Some("54321\n"), sock, true),
            Some(local_endpoint::Endpoint::Loopback(54321))
        );
        // ポートファイルが無ければ UDS（旧バージョンの daemon との互換）
        assert_eq!(
            endpoint_from_state(None, sock, true),
            Some(local_endpoint::Endpoint::Unix(sock.to_path_buf()))
        );
        // どちらも無ければ「稼働していない」
        assert_eq!(endpoint_from_state(None, sock, false), None);
        // 壊れたポートファイルは socket へフォールバックする
        assert_eq!(
            endpoint_from_state(Some("なにか"), sock, true),
            Some(local_endpoint::Endpoint::Unix(sock.to_path_buf()))
        );
        assert_eq!(endpoint_from_state(Some("0"), sock, false), None);
    }

    #[test]
    fn serveのプロキシ先は待ち受けの形で決まる() {
        assert_eq!(
            proxy_target_for(&local_endpoint::Endpoint::Loopback(18080)),
            "http://127.0.0.1:18080"
        );
        assert_eq!(
            proxy_target_for(&local_endpoint::Endpoint::Unix(std::path::PathBuf::from(
                "/tmp/a.sock"
            ))),
            "unix:/tmp/a.sock"
        );
    }

    #[test]
    fn 自己疎通は502だけをbackend未到達と断定する() {
        // 502 = serve は動いているが backend を dial できていない
        assert_eq!(
            classify_self_check(Ok(502)),
            ServeReachability::BackendUnreachable
        );
        // 401 / 403 / 404 は「serve が backend へ届いている」証拠なので正常扱い
        for code in [200, 401, 403, 404, 500] {
            assert_eq!(
                classify_self_check(Ok(code)),
                ServeReachability::Reachable(code),
                "code={code}"
            );
        }
        // 疎通そのものが測れないときは断定しない（起動は止めない）
        assert!(matches!(
            classify_self_check(Err("timeout".into())),
            ServeReachability::Unknown(_)
        ));
    }

    /// #2786: 接続元検証（#841）の 403 は「届いているが断られている」で、到達とは数えない。
    /// 修正前は 403 を本文に依らず `Reachable` とし、全リクエストが断られていても start が成功を名乗った
    #[test]
    fn 自己疎通は接続元検証の403を到達と数えない() {
        for reject in local_endpoint::PeerReject::ALL {
            let body = crate::RemoteRefusal::PeerUnverified(reject)
                .http_body()
                .to_string();
            assert_eq!(
                classify_self_check_reply(Ok((403, body.clone()))),
                ServeReachability::PeerRejected(reject),
                "接続元検証の 403 を到達と数えている（#2786）: {body}"
            );
            // 401 / 404 / 502 の分類は本文に依らず従来どおり
            assert_eq!(
                classify_self_check_reply(Ok((401, body.clone()))),
                ServeReachability::Reachable(401)
            );
            assert_eq!(
                classify_self_check_reply(Ok((404, body.clone()))),
                ServeReachability::Reachable(404)
            );
            assert_eq!(
                classify_self_check_reply(Ok((502, body))),
                ServeReachability::BackendUnreachable
            );
        }
        // 理由の無い 403・JSON でない 403・別のゲートの 403（Origin・role）は従来どおり到達
        for body in [
            String::new(),
            "Forbidden".to_string(),
            r#"{"error":"x"}"#.to_string(),
            crate::RemoteRefusal::OriginNotAllowed("https://evil".into())
                .http_body()
                .to_string(),
            crate::RemoteRefusal::DeviceNotPaired
                .http_body()
                .to_string(),
        ] {
            assert_eq!(
                classify_self_check_reply(Ok((403, body.clone()))),
                ServeReachability::Reachable(403),
                "{body}"
            );
        }
        assert!(matches!(
            classify_self_check_reply(Err("timeout".into())),
            ServeReachability::Unknown(_)
        ));
    }

    /// #2786: 断りの本文は接続元検証のときだけ `kind` と理由コードを添え、ほかは `{"error": …}` のまま
    /// （修正前とバイト一致 = PWA の読み方を変えない）
    #[test]
    fn 断りの本文は接続元検証のときだけkindとcodeを添える() {
        let reject = local_endpoint::PeerReject::NotTailscaleDaemon;
        let refusal = crate::RemoteRefusal::PeerUnverified(reject);
        let body = refusal.http_body();
        assert_eq!(body["error"], json!(refusal.to_string()));
        assert_eq!(
            body["kind"],
            json!(crate::remote_refusal::KIND_PEER_UNVERIFIED)
        );
        assert_eq!(body["code"], json!("not_tailscale_daemon"));
        for other in [
            crate::RemoteRefusal::ServeOnly,
            crate::RemoteRefusal::DeviceNotPaired,
            crate::RemoteRefusal::OriginNotAllowed("https://evil".into()),
        ] {
            assert_eq!(
                other.http_body().to_string(),
                json!({ "error": other.to_string() }).to_string(),
                "接続元検証でない断りの本文が変わった"
            );
        }
    }

    /// #2786: 偽の相手（決めた状態と本文を返すローカルの HTTP）へ実際に自己疎通を打ち、本文まで読んで
    /// 分類する。所有者ゲート（#1438）の 403 は断り・理由の無い 403 と JSON でない 403 は到達・
    /// 401 / 404 / 502 は従来どおり。直に打つ注入の形（転送ヘッダつき）も相手へ届く
    #[test]
    fn 自己疎通は偽の相手が返す接続元検証の403を名指す() {
        use std::io::{Read, Write};
        let owner_body =
            crate::RemoteRefusal::PeerUnverified(local_endpoint::PeerReject::OwnerUntrusted)
                .http_body()
                .to_string();
        let cases: Vec<(&str, String, ServeReachability)> = vec![
            (
                "403 Forbidden",
                owner_body,
                ServeReachability::PeerRejected(local_endpoint::PeerReject::OwnerUntrusted),
            ),
            (
                "403 Forbidden",
                r#"{"error":"forbidden"}"#.to_string(),
                ServeReachability::Reachable(403),
            ),
            (
                "403 Forbidden",
                "<html>Forbidden</html>".to_string(),
                ServeReachability::Reachable(403),
            ),
            (
                "401 Unauthorized",
                r#"{"error":"x"}"#.to_string(),
                ServeReachability::Reachable(401),
            ),
            (
                "404 Not Found",
                String::new(),
                ServeReachability::Reachable(404),
            ),
            (
                "502 Bad Gateway",
                String::new(),
                ServeReachability::BackendUnreachable,
            ),
        ];
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("偽の相手の bind");
        let port = listener.local_addr().expect("偽の相手の addr").port();
        let replies: Vec<(String, String)> = cases
            .iter()
            .map(|(status, body, _)| (status.to_string(), body.clone()))
            .collect();
        let server = std::thread::spawn(move || {
            let mut heads = Vec::new();
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().expect("偽の相手の accept");
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                    .ok();
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut byte) {
                        Ok(1) => head.push(byte[0]),
                        _ => break,
                    }
                }
                heads.push(String::from_utf8_lossy(&head).to_string());
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
            heads
        });
        let timeout = std::time::Duration::from_secs(10);
        for (i, (status, body, expected)) in cases.iter().enumerate() {
            // 最初の 1 本は直に打つ注入の形（serve と同じ転送ヘッダつき）で打つ
            let target = SelfCheckTarget {
                url: format!("http://127.0.0.1:{port}/api/health"),
                forwarded: (i == 0).then(|| {
                    (
                        "100.64.0.1".to_string(),
                        "example.tail0000.ts.net".to_string(),
                    )
                }),
            };
            assert_eq!(
                &probe_serve(&target, timeout),
                expected,
                "偽の相手が {status} / {body:?} を返した"
            );
        }
        let heads = server.join().expect("偽の相手のスレッド");
        let first = heads[0].to_ascii_lowercase();
        assert!(
            first.contains("x-forwarded-for: 100.64.0.1")
                && first.contains("x-forwarded-host: example.tail0000.ts.net"),
            "直に打つ形は serve と同じ転送ヘッダを付ける: {}",
            heads[0]
        );
        assert!(
            !heads[1].to_ascii_lowercase().contains("x-forwarded-for"),
            "普段の形は転送ヘッダを付けない（serve が付ける）: {}",
            heads[1]
        );
    }

    /// #2786: 自己疎通の断りは status（`peer_verification.self_check_rejected`）と persist.log に残り、
    /// 後で serve 経由の接続が検証を通ったら下ろす（「全部断られている」と言い続けない）
    #[test]
    fn issue2786_自己疎通の断りを残し検証を通った接続で下ろす() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue2786_自己疎通の断りを残し検証を通った接続で下ろす)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tako_core::test_residue::ScratchDir::new("2786-self-check");
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        let ctx = DaemonCtx {
            registry: Mutex::new(DeviceRegistry::open(&dir).expect("レジストリ")),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-2786".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: local_endpoint::Endpoint::Loopback(40002),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        };
        let count = |needle: &str| {
            crate::diag::persist_log_path()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default()
                .matches(needle)
                .count()
        };
        const REJECTED: &str = "remote 自己疎通: 接続元検証で断られた code=owner_untrusted";
        const CLEARED: &str = "remote 自己疎通: 接続元検証の断り（code=owner_untrusted）が解けた";
        let (rejected_before, cleared_before) = (count(REJECTED), count(CLEARED));

        // 断りが無い間は検証を通っても何も書かない
        ctx.record_peer_trusted();
        assert_eq!(
            read_peer_guard(),
            None,
            "断りが無いのに状態ファイルを書いた"
        );

        ctx.record_self_check_peer_reject(local_endpoint::PeerReject::OwnerUntrusted);
        let guard = read_peer_guard().expect("接続元検証の状態ファイル");
        assert_eq!(
            guard.self_check_rejected.as_deref(),
            Some("owner_untrusted")
        );
        assert!(guard.self_check_rejected_at.is_some());
        assert_eq!(
            count(REJECTED),
            rejected_before + 1,
            "persist.log に 1 行残る"
        );
        let status = json!({ "peer_verification": serde_json::to_value(&guard).unwrap() });
        assert_eq!(
            crate::remote_self_check::reject_of_status(&status),
            Some(local_endpoint::PeerReject::OwnerUntrusted),
            "status の欄から理由を読める"
        );

        ctx.record_peer_trusted();
        let cleared = read_peer_guard().expect("接続元検証の状態ファイル");
        assert_eq!(
            cleared.self_check_rejected, None,
            "検証を通った接続で下ろす"
        );
        assert_eq!(cleared.self_check_rejected_at, None);
        assert_eq!(count(CLEARED), cleared_before + 1);
        ctx.record_peer_trusted();
        assert_eq!(count(CLEARED), cleared_before + 1, "下ろした後は書かない");
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
    }

    #[test]
    fn 疎通を測れなかったときは起動を止めず理由を添える() {
        let dns = unknown_self_check_note(
            "io: failed to lookup address information: nodename nor servname provided",
        );
        assert!(dns.contains("MagicDNS"), "{dns}");
        let other = unknown_self_check_note("timed out");
        assert!(other.contains("502"), "{other}");
        assert!(other.contains("起動は続行"), "{other}");
    }

    #[test]
    fn backend未到達の説明は理由と次の一手を持つ() {
        // UDS を選んでいるときはサンドボックス版 tailscaled の制約を名指しする
        let uds = unreachable_refusal(
            &local_endpoint::Endpoint::Unix(std::path::PathBuf::from("/tmp/a.sock")),
            "unix:/tmp/a.sock",
        )
        .text_in(tako_core::i18n::Lang::Ja);
        assert!(uds.contains("502"), "{uds}");
        assert!(uds.contains("Unix domain socket"), "{uds}");
        assert!(uds.contains(ENDPOINT_ENV), "{uds}");
        assert!(uds.contains("tako remote start"), "{uds}");
        // TCP のときはポートの取り合いと serve の張り直しを案内する
        let tcp = unreachable_refusal(
            &local_endpoint::Endpoint::Loopback(18080),
            "http://127.0.0.1:18080",
        )
        .text_in(tako_core::i18n::Lang::Ja);
        assert!(tcp.contains("502"), "{tcp}");
        assert!(tcp.contains("127.0.0.1:18080"), "{tcp}");
        assert!(tcp.contains("tako remote start"), "{tcp}");
    }

    /// 子が印つきの 1 行で渡した起動前の断りを、親が型へ戻す（#2365 の続き）。前に別の行があっても・
    /// CLI の `error: ` が付いていても拾い、利用者へは表示言語・自動復帰の記録は日本語で文にする
    #[test]
    fn 子の起動前の断りの印つきの行は型へ戻る() {
        use tako_core::i18n::Lang;
        let refusal = ServeRefusal::EndpointInvalid {
            value: "bogus".into(),
        };
        let line = format!(
            "{SERVE_REFUSAL_MARK}{}",
            json!({ "refusal": refusal, "ja": refusal.text_in(Lang::Ja) })
        );
        for stderr in [
            line.clone(),
            format!("error: {line}"),
            format!("warning: 先に出た別の行\nerror: {line}\n"),
        ] {
            let Some(crate::RemoteRefusal::DaemonServeRefused(back)) = serve_refusal_in(&stderr)
            else {
                panic!("型へ戻らない: {stderr}");
            };
            assert_eq!(back, refusal);
            let wrapped = crate::RemoteRefusal::DaemonServeRefused(back);
            assert_eq!(
                wrapped.text_in(Lang::En),
                "invalid value for TAKO_REMOTE_ENDPOINT: bogus (tcp | unix)"
            );
            assert_eq!(
                wrapped.into_ja(),
                "TAKO_REMOTE_ENDPOINT の値が不正です: bogus（tcp | unix）"
            );
        }
    }

    /// 親の知らない種別（親より新しい子）は同じ行の日本語の文を手を加えずに載せる。印の後ろが JSON として
    /// 読めない・印が無いときは拾わない（`spawn_daemon` が従来どおり stderr 全体を載せる = 黙って消さない）
    #[test]
    fn 子の起動前の断りの印が読めないときは日本語の文か従来の経路へ落ちる() {
        let newer = format!(
            "error: {SERVE_REFUSAL_MARK}{}",
            json!({ "refusal": { "kind": "from_the_future", "x": 1 }, "ja": "新しい子の断り" })
        );
        match serve_refusal_in(&newer) {
            Some(crate::RemoteRefusal::DaemonExitedWithMessage(ja)) => {
                assert_eq!(ja, "新しい子の断り")
            }
            other => panic!("親の知らない種別が日本語の文へ落ちない: {other:?}"),
        }
        for broken in [
            format!("error: {SERVE_REFUSAL_MARK}{{\"refusal\": {{\"kind\":"),
            format!("error: {SERVE_REFUSAL_MARK}"),
            "error: Tailscale が見つかりません".to_string(),
            String::new(),
        ] {
            assert!(
                serve_refusal_in(&broken).is_none(),
                "読めない行を拾った: {broken:?}"
            );
        }
        // 印つきでも種別も日本語の文も無い（壊れた封筒）なら拾わない
        let empty = format!("error: {SERVE_REFUSAL_MARK}{{}}");
        assert!(serve_refusal_in(&empty).is_none(), "{empty}");
    }

    /// スマホの close が「最後のタブの最後のペイン」を断られたら、GUI の表示言語に依らず 409 へ寄る
    /// （#2365 の続き。英語表示の GUI の文は `LastPane` も「最後」も含まず、502 で IPC を捨てていた）
    #[test]
    fn closeの最後のペインの断りは日英どちらの文でも当たる() {
        use tako_core::i18n::Lang;
        use tako_core::workspace::WorkspaceError;
        for lang in [Lang::Ja, Lang::En] {
            let text = WorkspaceError::LastTab.text_in(lang);
            assert!(says_last_pane(&text), "{lang:?}: {text}");
            // dispatch の断りの枠に包まれても当たる
            assert!(says_last_pane(&format!("operation failed: {text}")));
        }
        // 旧版の GUI の言い方も読む
        assert!(says_last_pane("LastPane"));
        // ほかの断りは当たらない（502 のまま = 接続を捨てる側）
        assert!(!says_last_pane("pane 3 not found"));
        assert!(!says_last_pane("tab 3 not found"));
    }

    /// #841: **偽の `X-Forwarded-For` を付けたローカルプロセスは認証を通れない**。
    ///
    /// 修正前は、ループバック TCP へ繋げる誰でも「ペアリング済み端末の tailnet IP を
    /// XFF に入れる」だけで層①を通り、role 次第で実質シェルアクセスになった。
    /// この 1 本が **A/B を同居**させる:
    ///
    /// - 既定（検証あり）= 403 + 理由コード
    /// - `TAKO_841_LEGACY=1`（検証なし）= 200 / 層②も通過 = **修正前の再現**
    /// - `TAKO_REMOTE_TRUSTED_PEER_NAMES` で接続元を信頼名にする = 200
    ///   （正規の tailscaled 経由の代理。実 tailscaled は root で動くのでテストから起こせない）
    #[test]
    fn 偽のxffを付けたローカルプロセスは接続元検証で拒否される() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(偽のxffを付けたローカルプロセスは接続元検証で拒否される)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "tako-841-peer-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("一時ディレクトリ");
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        std::env::remove_var("TAKO_841_LEGACY");
        std::env::remove_var("TAKO_REMOTE_TRUSTED_PEER_NAMES");

        // 偽装に使う「ペアリング済み端末」を仕込む。whois はキャッシュに入れて
        // tailscale CLI を呼ばせない（テストが実環境の tailnet に依存しないため）
        let who = crate::tailscale::WhoisInfo {
            stable_id: "nTESTPEER841".to_string(),
            node_name: "phone.tail0000.ts.net".to_string(),
            hostname: "phone".to_string(),
            login: "user@example.com".to_string(),
        };
        let mut registry = DeviceRegistry::open(&dir).expect("レジストリ");
        registry.cache_whois("100.64.0.9", who.clone());
        registry.request_pairing(&who, "phone", DeviceRole::Admin, "");
        registry
            .approve(
                &who.stable_id,
                Some(DeviceRole::Admin),
                &own_change_requester(),
            )
            .expect("承認");

        let (server, endpoint) =
            local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("bind");
        let ctx = Arc::new(DaemonCtx {
            registry: Mutex::new(registry),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-841".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: endpoint.clone(),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        });
        let app_conn = Arc::new(RwLock::new(AppConnection::new()));
        let pane_mapping = Arc::new(RwLock::new(PaneMapping::new()));
        let broadcasters = new_broadcaster_map();

        // 下で撃つ本数と同じにする（多いと最後の recv_timeout をまるごと待つ）
        const REQUESTS: usize = 5;
        let handle = std::thread::spawn(move || {
            for _ in 0..REQUESTS {
                match server.recv_timeout(std::time::Duration::from_secs(10)) {
                    Ok(Some(req)) => {
                        handle_request_v2(req, &ctx, &app_conn, &pane_mapping, &broadcasters)
                    }
                    _ => break,
                }
            }
        });

        let call = |raw: &str| -> (u16, String) {
            let resp = local_endpoint::request_raw(
                &endpoint,
                raw,
                Some(std::time::Duration::from_secs(10)),
            )
            .expect("応答");
            let status = resp
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse().ok())
                .expect("ステータス行");
            (status, resp)
        };
        // serve を名乗る偽リクエスト（XFF / XFH は本物の serve と同じ形に揃えてある）
        let forged = |path: &str| {
            format!(
                "GET {path} HTTP/1.1\r\nHost: localhost\r\n\
                 X-Forwarded-For: 100.64.0.9\r\n\
                 X-Forwarded-Host: example.tail0000.ts.net\r\n\
                 Connection: close\r\n\r\n"
            )
        };

        // ① 修正後: 接続元がこのテストプロセス（= tailscaled ではない）なので 403
        let (status, body) = call(&forged("/api/me"));
        assert_eq!(status, 403, "偽の XFF は層①へ届く前に落ちる: {body}");
        // 理由の文は daemon の表示言語（#2365）。日英どちらの文でも当たる
        assert!(
            [tako_core::i18n::Lang::Ja, tako_core::i18n::Lang::En]
                .into_iter()
                .any(|lang| body
                    .contains(local_endpoint::PeerReject::NotTailscaleDaemon.describe_in(lang))),
            "拒否理由が返る: {body}"
        );
        // #2786: 本文は理由コードを添え、起動時の自己疎通が字面に依らず「接続元検証で断られた」と読む
        let payload = body.split("\r\n\r\n").nth(1).unwrap_or("");
        assert_eq!(
            crate::remote_self_check::peer_reject_of_body(payload),
            Some(local_endpoint::PeerReject::NotTailscaleDaemon),
            "daemon の 403 の本文を自己疎通が読めない: {body}"
        );
        // ② 層②（role 認可）が要る経路も同じ入口で落ちる。
        //    IPC を触らない `/api/devices`（Admin role）を使う = #1403 の
        //    「IPC の往復は同時に 1 本」テストと並列に走っても互いを壊さない
        let (status, _) = call(&forged("/api/devices"));
        assert_eq!(status, 403, "role を持つ端末を騙っても通らない");

        // 拒否は理由コードで残る（本文・トークン・XFF の IP は残さない）
        let guard = read_peer_guard().expect("接続元検証の状態ファイル");
        assert!(guard.enforced, "ループバック TCP では検証が効いている");
        assert_eq!(guard.rejected, 2);
        assert_eq!(guard.last_code.as_deref(), Some("not_tailscale_daemon"));
        assert_eq!(guard.owner_check, local_endpoint::owner_check_kind());
        let log = crate::diag::persist_log_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        assert!(
            log.contains("remote 接続元検証: 拒否 code=not_tailscale_daemon"),
            "persist.log に理由コードが残る"
        );
        assert!(
            !log.contains("100.64.0.9") && !log.contains("test-admin-token"),
            "XFF の IP や管理トークンは診断ログへ出さない"
        );

        // ③ 修正前の再現（A/B）: 検証を切ると同じリクエストが通ってしまう
        std::env::set_var("TAKO_841_LEGACY", "1");
        let (status, body) = call(&forged("/api/me"));
        assert_eq!(status, 200, "legacy = 偽の XFF がそのまま identity になる");
        assert!(body.contains("\"registered\":true"), "{body}");
        let (status, body) = call(&forged("/api/devices"));
        assert_eq!(
            status, 200,
            "legacy では Admin role の端末制御まで通ってしまう"
        );
        assert!(body.contains("\"devices\""), "{body}");
        std::env::remove_var("TAKO_841_LEGACY");

        // ④ 正規経路の代理: 接続元を信頼名に載せれば 200 のまま（検証が厳しすぎない）
        let own = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .expect("自分の実行ファイル名");
        std::env::set_var("TAKO_REMOTE_TRUSTED_PEER_NAMES", &own);
        let (status, body) = call(&forged("/api/me"));
        assert_eq!(status, 200, "信頼できる接続元なら従来どおり通る: {body}");
        // #3120: 実際の応答に daemon の表示言語が載る（PWA が自分で組む文の言語）
        assert!(
            body.contains(&format!(
                "\"lang\":\"{}\"",
                tako_core::i18n::lang().as_str()
            )),
            "/api/me に lang が載る: {body}"
        );
        std::env::remove_var("TAKO_REMOTE_TRUSTED_PEER_NAMES");

        handle.join().expect("サーバースレッド");
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #2773: 接続元の名前を在籍表から引いて通したことは、daemon ごとに**最初の 1 回だけ**
    /// persist.log の 1 行と status の `name_from_roster_at` に残る（正規の tailscaled が
    /// 開けない環境では全リクエストが通るので、毎回は書かない）
    #[test]
    fn issue2773_在籍表の名前で通したことは最初の1回だけ記録する() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue2773_在籍表の名前で通したことは最初の1回だけ記録する)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tako_core::test_residue::ScratchDir::new("2773-roster-name");
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        std::env::remove_var("TAKO_841_LEGACY");
        let ctx = DaemonCtx {
            registry: Mutex::new(DeviceRegistry::open(&dir).expect("レジストリ")),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-2773".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: local_endpoint::Endpoint::Loopback(40001),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        };
        const LINE: &str =
            "remote 接続元検証: 実行ファイル名を在籍表から引いて通した name_from=roster";
        let lines = || {
            crate::diag::persist_log_path()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default()
                .matches(LINE)
                .count()
        };
        let before = lines();

        ctx.record_roster_name();
        let first = read_peer_guard().expect("接続元検証の状態ファイル");
        let at = first
            .name_from_roster_at
            .expect("在籍表の名前で通した時刻が status に出る");
        assert_eq!(first.rejected, 0, "通したのは拒否ではない");
        assert_eq!(lines(), before + 1, "persist.log に 1 行残る");

        ctx.record_roster_name();
        ctx.record_roster_name();
        let again = read_peer_guard().expect("接続元検証の状態ファイル");
        assert_eq!(again.name_from_roster_at, Some(at), "最初の時刻のまま");
        assert_eq!(lines(), before + 1, "2 回目以降は書かない");
        let log = crate::diag::persist_log_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        assert!(
            !log.contains("test-admin-token"),
            "管理トークンは診断ログへ出さない"
        );
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
    }

    /// #3010: 接続元の pid をソケット表で引けず nettop で引いて通したことは、daemon ごとに
    /// **最初の 1 回だけ** persist.log の 1 行と status の `pid_from_nettop_at` に残る（macOS 27 では
    /// 全リクエストがここを通るので、毎回は書かない）。拒否の件数には数えない
    #[test]
    fn issue3010_nettopで引いて通したことは最初の1回だけ記録する() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue3010_nettopで引いて通したことは最初の1回だけ記録する)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tako_core::test_residue::ScratchDir::new("3010-nettop-pid");
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        std::env::remove_var("TAKO_841_LEGACY");
        let ctx = DaemonCtx {
            registry: Mutex::new(DeviceRegistry::open(&dir).expect("レジストリ")),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-3010".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: local_endpoint::Endpoint::Loopback(40001),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        };
        const LINE: &str =
            "remote 接続元検証: 接続元の pid をソケット表で引けず nettop で引いて通した pid_from=nettop";
        let lines = || {
            crate::diag::persist_log_path()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default()
                .matches(LINE)
                .count()
        };
        let before = lines();
        assert_eq!(ctx.peer_guard_state().pid_from_nettop_at, None);

        ctx.record_nettop_pid();
        let first = read_peer_guard().expect("接続元検証の状態ファイル");
        let at = first
            .pid_from_nettop_at
            .expect("nettop で引いて通した時刻が status に出る");
        assert_eq!(first.rejected, 0, "通したのは拒否ではない");
        assert_eq!(first.name_from_roster_at, None, "名前の引き元とは別の印");
        assert_eq!(lines(), before + 1, "persist.log に 1 行残る");

        ctx.record_nettop_pid();
        ctx.record_nettop_pid();
        let again = read_peer_guard().expect("接続元検証の状態ファイル");
        assert_eq!(again.pid_from_nettop_at, Some(at), "最初の時刻のまま");
        assert_eq!(lines(), before + 1, "2 回目以降は書かない");
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
    }

    /// #1724: **権限外からのコマンドカード実行は API で拒否される**（画面で隠すだけにしない）。
    ///
    /// 実 HTTP を層①（接続元検証）→ 層②（`required_role` + `authorize_device`）→ 受け口
    /// （`remote_cards::handle_cards_request`）まで通して、
    ///
    /// - observe / **降格した直後** / 失効 / 未登録の端末の実行は **403**
    /// - interact の実行は認可を通って app へ届く（この器には app が居ないので **503** =
    ///   「認可は通った」の証拠。403 と取り違えない）
    /// - observe でも一覧は認可を通る（カードは見えるが実行は出ない = Issue の記載）
    /// - 断った実行は受け口へ届かない = persist.log に「実行」の行が残らない
    ///
    /// を見る。**表の role を Observe へ緩める / `required_role` が表を引かなくなる**と
    /// ①の observe が 403 でなくなり、この assert が落ちる（番犬の A/B は
    /// `tests/issue1724_remote_card_run_watchdog.rs` に書いた手順で再現できる）
    #[test]
    fn issue1724_権限外からのカード実行はapiで拒否される() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue1724_権限外からのカード実行はapiで拒否される)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "tako-1724-cards-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("一時ディレクトリ");
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        std::env::remove_var("TAKO_841_LEGACY");
        // 層①は本番と同じ経路を通す。接続元（= このテストプロセス）を信頼名に載せる
        // （#841 のテスト ④ と同じ代理。実 tailscaled は root で動くので起こせない）
        let own = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .expect("自分の実行ファイル名");
        std::env::set_var("TAKO_REMOTE_TRUSTED_PEER_NAMES", &own);

        let who = |id: &str, host: &str| crate::tailscale::WhoisInfo {
            stable_id: id.to_string(),
            node_name: format!("{host}.tail0000.ts.net"),
            hostname: host.to_string(),
            login: "user@example.com".to_string(),
        };
        // 端末 ID に**この回の印**を入れ、persist.log はこの印の行だけを数える（#1814）。
        // persist.log は data dir に積もるので、明示の `TAKO_DATA_DIR` を使い回すと
        // 前の回の「実行」の行まで数えて偽の FAILED になる
        let run_mark = format!(
            "R{}T{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        );
        let observe = who(&format!("nTEST1724OBSERVE{run_mark}"), "phone-observe");
        let interact = who(&format!("nTEST1724INTERACT{run_mark}"), "phone-interact");
        let revoked = who(&format!("nTEST1724REVOKED{run_mark}"), "phone-revoked");
        let stranger = who(&format!("nTEST1724STRANGER{run_mark}"), "phone-stranger");
        let mut registry = DeviceRegistry::open(&dir).expect("レジストリ");
        for (ip, w, role) in [
            ("100.64.0.21", &observe, Some(DeviceRole::Observe)),
            ("100.64.0.22", &interact, Some(DeviceRole::Interact)),
            ("100.64.0.23", &revoked, Some(DeviceRole::Interact)),
            ("100.64.0.24", &stranger, None),
        ] {
            registry.cache_whois(ip, w.clone());
            if let Some(role) = role {
                registry.request_pairing(w, &w.hostname, role, "");
                registry
                    .approve(&w.stable_id, Some(role), &own_change_requester())
                    .expect("承認");
            }
        }
        registry
            .revoke(&revoked.stable_id, &own_change_requester())
            .expect("失効");

        let (server, endpoint) =
            local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("bind");
        let ctx = Arc::new(DaemonCtx {
            registry: Mutex::new(registry),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-1724".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: endpoint.clone(),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        });
        let app_conn = Arc::new(RwLock::new(AppConnection::new()));
        let pane_mapping = Arc::new(RwLock::new(PaneMapping::new()));
        let broadcasters = new_broadcaster_map();

        // 下で撃つ本数と同じにする（多いと最後の recv_timeout をまるごと待つ）
        const REQUESTS: usize = 8;
        let server_ctx = Arc::clone(&ctx);
        let handle = std::thread::spawn(move || {
            for _ in 0..REQUESTS {
                match server.recv_timeout(std::time::Duration::from_secs(10)) {
                    Ok(Some(req)) => {
                        handle_request_v2(req, &server_ctx, &app_conn, &pane_mapping, &broadcasters)
                    }
                    _ => break,
                }
            }
        });

        let call = |method: &str, path: &str, ip: &str, body: &str| -> (u16, String) {
            let raw = format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\n\
                 X-Forwarded-For: {ip}\r\n\
                 X-Forwarded-Host: example.tail0000.ts.net\r\n\
                 Content-Type: application/json\r\n\
                 Content-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
            let resp = local_endpoint::request_raw(
                &endpoint,
                &raw,
                Some(std::time::Duration::from_secs(10)),
            )
            .expect("応答");
            let status = resp
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse().ok())
                .expect("ステータス行");
            (status, resp)
        };
        let run = |ip: &str| call("POST", "/api/cards/7/run", ip, r#"{"index":1}"#);

        // ① observe の実行は層②で 403（受け口へ届かない）
        let (status, body) = run("100.64.0.21");
        assert_eq!(status, 403, "observe の端末が実行できてしまう: {body}");
        // 文は daemon の表示言語（#2365）。日英どちらの正本の文でも、足りない role を名指す
        let too_low = crate::RemoteRefusal::RoleTooLow {
            required: DeviceRole::Interact,
            current: DeviceRole::Observe,
        };
        assert!(
            [tako_core::i18n::Lang::Ja, tako_core::i18n::Lang::En]
                .into_iter()
                .any(|lang| body.contains(&too_low.text_in(lang))),
            "足りない role を名指す: {body}"
        );
        // ② observe でも一覧は認可を通る（app が居ないので 503 = 認可は通った）
        let (status, body) = call("GET", "/api/cards?pane=1", "100.64.0.21", "");
        assert_eq!(
            status, 503,
            "observe は一覧を読める（Issue の記載）: {body}"
        );
        // ③ interact の実行は認可を通って app へ届く（403 ではない）
        let (status, body) = run("100.64.0.22");
        assert_eq!(status, 503, "interact は実行の認可を通る: {body}");
        assert!(body.contains("app_unreachable"), "{body}");
        // ④ **その場で降格した直後**の実行は 403（認可は毎回レジストリを引く）
        ctx.registry
            .lock()
            .unwrap()
            .set_role(
                &interact.stable_id,
                DeviceRole::Observe,
                &own_change_requester(),
            )
            .expect("降格");
        let (status, body) = run("100.64.0.22");
        assert_eq!(status, 403, "降格した直後の端末が実行できてしまう: {body}");
        // ⑤ 失効した端末 / ⑥ 未登録の端末
        let (status, body) = run("100.64.0.23");
        assert_eq!(status, 403, "失効した端末が実行できてしまう: {body}");
        let (status, body) = run("100.64.0.24");
        assert_eq!(status, 403, "未登録の端末が実行できてしまう: {body}");
        // ⑦ 表に無い操作（カードを作る / PC のクリップボードを書く）は interact 以上でも通らない
        ctx.registry
            .lock()
            .unwrap()
            .set_role(
                &interact.stable_id,
                DeviceRole::Interact,
                &own_change_requester(),
            )
            .expect("戻す");
        let (status, body) = call(
            "POST",
            "/api/cards/7/show",
            "100.64.0.22",
            r#"{"commands":["rm -rf /"]}"#,
        );
        assert_eq!(status, 403, "表に無い受け口は床の Manage: {body}");
        let (status, body) = call("POST", "/api/cards/7/copy", "100.64.0.22", "{}");
        assert_eq!(status, 403, "表に無い受け口は床の Manage: {body}");

        handle.join().expect("サーバースレッド");

        // 断った実行は受け口へ届いていない = 「実行」の行は interact の 1 回だけ
        let log = crate::diag::persist_log_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        let ran: Vec<&str> = log
            .lines()
            .filter(|l| l.contains("リモートからコマンドカードを実行"))
            .filter(|l| l.contains(run_mark.as_str()))
            .collect();
        assert_eq!(ran.len(), 1, "受け口へ届いた実行は 1 回だけのはず: {ran:?}");
        assert!(
            ran[0].contains(&format!(
                "端末={} カード=7 番号=1 結果=app_unreachable",
                interact.stable_id
            )),
            "どの端末から・どのカードを・どうなったかが残る: {ran:?}"
        );

        std::env::remove_var("TAKO_REMOTE_TRUSTED_PEER_NAMES");
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1999: **権限外からの順番待ちの変更（優先度・取り消し）は API で拒否される**（画面で隠すだけにしない）。
    ///
    /// 実 HTTP を層①（接続元検証）→ 層②（`required_role` + `authorize_device`）→ 受け口
    /// （`remote_resources::handle_resources_request`）まで通して、
    ///
    /// - observe / interact / **降格した直後** / 失効 / 未登録の端末の変更は **403**
    /// - manage の変更は認可を通って app へ届く（この器には app が居ないので **503** =
    ///   「認可は通った」の証拠。403 と取り違えない）
    /// - observe でも読む経路は通る（app が居ないので daemon が機の状態だけ採る = 200・`gui: false`）
    /// - 表に無い操作（上限の書き換え・wrapper 専用）は manage でも 404、メソッド違いは 405
    /// - 断った変更は受け口へ届かない = persist.log に「操作」の行が残らない
    ///
    /// を見る。**表の role を Observe へ緩める / `required_role` が表を引かなくなる**と
    /// ①の observe が 403 でなくなり、この assert が落ちる（番犬の A/B は
    /// `tests/issue1999_remote_resources_watchdog.rs` に書いた手順で再現できる）
    #[test]
    fn issue1999_権限外からの順番待ちの変更はapiで拒否される() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue1999_権限外からの順番待ちの変更はapiで拒否される)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tako_core::test_residue::ScratchDir::new("1999-resources");
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        std::env::remove_var("TAKO_841_LEGACY");
        // 層①は本番と同じ経路を通す。接続元（= このテストプロセス）を信頼名に載せる（#1724 と同じ代理）
        let own = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .expect("自分の実行ファイル名");
        std::env::set_var("TAKO_REMOTE_TRUSTED_PEER_NAMES", &own);

        let who = |id: &str, host: &str| crate::tailscale::WhoisInfo {
            stable_id: id.to_string(),
            node_name: format!("{host}.tail0000.ts.net"),
            hostname: host.to_string(),
            login: "user@example.com".to_string(),
        };
        // 端末 ID に**この回の印**を入れ、persist.log はこの印の行だけを数える（#1814 と同じ）
        let run_mark = format!(
            "R{}T{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        );
        let observe = who(&format!("nTEST1999OBSERVE{run_mark}"), "phone-observe");
        let interact = who(&format!("nTEST1999INTERACT{run_mark}"), "phone-interact");
        let manage = who(&format!("nTEST1999MANAGE{run_mark}"), "phone-manage");
        let revoked = who(&format!("nTEST1999REVOKED{run_mark}"), "phone-revoked");
        let stranger = who(&format!("nTEST1999STRANGER{run_mark}"), "phone-stranger");
        let mut registry = DeviceRegistry::open(&dir).expect("レジストリ");
        for (ip, w, role) in [
            ("100.64.0.31", &observe, Some(DeviceRole::Observe)),
            ("100.64.0.32", &interact, Some(DeviceRole::Interact)),
            ("100.64.0.33", &manage, Some(DeviceRole::Manage)),
            ("100.64.0.34", &revoked, Some(DeviceRole::Manage)),
            ("100.64.0.35", &stranger, None),
        ] {
            registry.cache_whois(ip, w.clone());
            if let Some(role) = role {
                registry.request_pairing(w, &w.hostname, role, "");
                registry
                    .approve(&w.stable_id, Some(role), &own_change_requester())
                    .expect("承認");
            }
        }
        registry
            .revoke(&revoked.stable_id, &own_change_requester())
            .expect("失効");

        let (server, endpoint) =
            local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("bind");
        let ctx = Arc::new(DaemonCtx {
            registry: Mutex::new(registry),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-1999".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: endpoint.clone(),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        });
        let app_conn = Arc::new(RwLock::new(AppConnection::new()));
        let pane_mapping = Arc::new(RwLock::new(PaneMapping::new()));
        let broadcasters = new_broadcaster_map();

        // 下で撃つ本数と同じにする（多いと最後の recv_timeout をまるごと待つ）
        const REQUESTS: usize = 13;
        let server_ctx = Arc::clone(&ctx);
        let handle = std::thread::spawn(move || {
            for _ in 0..REQUESTS {
                match server.recv_timeout(std::time::Duration::from_secs(10)) {
                    Ok(Some(req)) => {
                        handle_request_v2(req, &server_ctx, &app_conn, &pane_mapping, &broadcasters)
                    }
                    _ => break,
                }
            }
        });

        let call = |method: &str, path: &str, ip: &str, body: &str| -> (u16, String) {
            let raw = format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\n\
                 X-Forwarded-For: {ip}\r\n\
                 X-Forwarded-Host: example.tail0000.ts.net\r\n\
                 Content-Type: application/json\r\n\
                 Content-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
            let resp = local_endpoint::request_raw(
                &endpoint,
                &raw,
                Some(std::time::Duration::from_secs(10)),
            )
            .expect("応答");
            let status = resp
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse().ok())
                .expect("ステータス行");
            (status, resp)
        };
        let priority = |ip: &str| {
            call(
                "POST",
                "/api/resources/jobs/4242/priority",
                ip,
                r#"{"priority":"top"}"#,
            )
        };
        let too_low = |current| crate::RemoteRefusal::RoleTooLow {
            required: DeviceRole::Manage,
            current,
        };
        let names_role = |body: &str, current| {
            [tako_core::i18n::Lang::Ja, tako_core::i18n::Lang::En]
                .into_iter()
                .any(|lang| body.contains(&too_low(current).text_in(lang)))
        };

        // ① observe / interact の変更は層②で 403（受け口へ届かない）。文は daemon の表示言語
        let (status, body) = priority("100.64.0.31");
        assert_eq!(
            status, 403,
            "observe の端末が優先度を変えられてしまう: {body}"
        );
        assert!(
            names_role(&body, DeviceRole::Observe),
            "足りない role を名指す: {body}"
        );
        let (status, body) = call(
            "POST",
            "/api/resources/jobs/4242/cancel",
            "100.64.0.31",
            "{}",
        );
        assert_eq!(status, 403, "observe の端末が取り消せてしまう: {body}");
        let (status, body) = call(
            "POST",
            "/api/resources/panes/7/priority",
            "100.64.0.32",
            r#"{"priority":"low"}"#,
        );
        assert_eq!(
            status, 403,
            "interact の端末がペインの既定を変えられてしまう: {body}"
        );
        assert!(names_role(&body, DeviceRole::Interact), "{body}");
        // ② observe でも読む経路は通る（app が居ないので daemon が機の状態だけ採る）
        let (status, body) = call("GET", "/api/resources", "100.64.0.31", "");
        assert_eq!(
            status, 200,
            "observe は PC の負荷を読める（Issue の記載）: {body}"
        );
        let json_part = body.split("\r\n\r\n").nth(1).unwrap_or_default();
        let read: Value = serde_json::from_str(json_part).expect("本文は JSON");
        assert_eq!(read["gui"], false, "app が居ないことを言う: {read}");
        assert!(
            read["note"].as_str().is_some_and(|n| !n.is_empty()),
            "{read}"
        );
        assert!(
            read.get("jobserver").is_none(),
            "札の fifo のパスを配らない: {read}"
        );
        // ③ manage の変更は認可を通って app へ届く（403 ではない）
        let (status, body) = priority("100.64.0.33");
        assert_eq!(status, 503, "manage は優先度の変更の認可を通る: {body}");
        assert!(body.contains("app_unreachable"), "{body}");
        let (status, body) = call(
            "POST",
            "/api/resources/jobs/4242/cancel",
            "100.64.0.33",
            "{}",
        );
        assert_eq!(status, 503, "manage は取り消しの認可を通る: {body}");
        // 段の無い変更は app へ頼まずに 400（形だけ見る）
        let (status, body) = call(
            "POST",
            "/api/resources/panes/7/priority",
            "100.64.0.33",
            "{}",
        );
        assert_eq!(status, 400, "段の無い変更は断る: {body}");
        // ④ **その場で降格した直後**の変更は 403（認可は毎回レジストリを引く）
        ctx.registry
            .lock()
            .unwrap()
            .set_role(
                &manage.stable_id,
                DeviceRole::Interact,
                &own_change_requester(),
            )
            .expect("降格");
        let (status, body) = priority("100.64.0.33");
        assert_eq!(status, 403, "降格した直後の端末が変更できてしまう: {body}");
        ctx.registry
            .lock()
            .unwrap()
            .set_role(
                &manage.stable_id,
                DeviceRole::Manage,
                &own_change_requester(),
            )
            .expect("戻す");
        // ⑤ 失効した端末 / ⑥ 未登録の端末
        let (status, body) = priority("100.64.0.34");
        assert_eq!(status, 403, "失効した端末が変更できてしまう: {body}");
        let (status, body) = priority("100.64.0.35");
        assert_eq!(status, 403, "未登録の端末が変更できてしまう: {body}");
        // ⑦ 表に無い操作（上限の書き換え・wrapper 専用）は manage でも 404、メソッド違いは 405
        let (status, body) = call(
            "POST",
            "/api/resources/limits",
            "100.64.0.33",
            r#"{"max_jobs":9}"#,
        );
        assert_eq!(
            status, 404,
            "上限の書き換えはスマホから受け付けない: {body}"
        );
        let (status, body) = call(
            "POST",
            "/api/resources/jobs/4242/enqueue",
            "100.64.0.33",
            "{}",
        );
        assert_eq!(status, 404, "wrapper 専用の操作は受け付けない: {body}");
        let (status, body) = call("GET", "/api/resources/jobs/4242/cancel", "100.64.0.33", "");
        assert_eq!(status, 405, "メソッド違いは 405: {body}");

        handle.join().expect("サーバースレッド");

        // 断った変更は受け口へ届いていない = 「操作」の行は manage の 3 回（優先度・取り消し・段なし）だけ
        let log = crate::diag::persist_log_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        let ops: Vec<&str> = log
            .lines()
            .filter(|l| l.contains("リモートから順番待ちを操作"))
            .filter(|l| l.contains(run_mark.as_str()))
            .collect();
        assert_eq!(
            ops.len(),
            3,
            "受け口へ届いた変更は manage の 3 回だけのはず: {ops:?}"
        );
        assert!(
            ops.iter().all(|l| l.contains(&manage.stable_id)),
            "どの端末からかが残る: {ops:?}"
        );
        assert!(
            ops[0].contains("操作=job_priority 受付番号=4242 段=top 結果=app_unreachable"),
            "何を・どうなったかが残る: {ops:?}"
        );

        std::env::remove_var("TAKO_REMOTE_TRUSTED_PEER_NAMES");
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
    }

    /// #1038: 待ち受けを TCP にしても認証層は同じに効くことを、**実際の HTTP 経路**で固定する。
    /// UDS の「同一ユーザーしか繋げない」がカーネル任せでなくなるぶん、
    /// ヘッダ由来の認証（層① identity / Origin / 管理トークン）が抜けないことが要になる
    #[test]
    fn ループバックtcpでも認証とorigin検証は同じに効く() {
        let dir = std::env::temp_dir().join(format!(
            "tako-1038-auth-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("一時ディレクトリ");
        let registry = DeviceRegistry::open(&dir).expect("レジストリ");
        let (server, endpoint) =
            local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("bind");
        let ctx = Arc::new(DaemonCtx {
            registry: Mutex::new(registry),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-1038".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: endpoint.clone(),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        });
        let app_conn = Arc::new(RwLock::new(AppConnection::new()));
        let pane_mapping = Arc::new(RwLock::new(PaneMapping::new()));
        let broadcasters = new_broadcaster_map();

        // 3 リクエストだけ捌くサーバースレッド
        let handle = std::thread::spawn(move || {
            for _ in 0..3 {
                match server.recv_timeout(std::time::Duration::from_secs(5)) {
                    Ok(Some(req)) => {
                        handle_request_v2(req, &ctx, &app_conn, &pane_mapping, &broadcasters)
                    }
                    _ => break,
                }
            }
        });

        let status_of = |raw: &str| -> u16 {
            let resp = local_endpoint::request_raw(
                &endpoint,
                raw,
                Some(std::time::Duration::from_secs(5)),
            )
            .expect("応答");
            resp.lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse().ok())
                .expect("ステータス行")
        };

        // ① tailnet identity が無い（= serve を経由していない直結）→ 401
        assert_eq!(
            status_of("GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
            401,
            "identity 無しは 401 のまま（UDS でも TCP でも）"
        );
        // ② evil origin は認証より手前で 403（#287 P1）
        assert_eq!(
            status_of(
                "GET /api/health HTTP/1.1\r\nHost: localhost\r\n\
                 Origin: https://evil.example\r\nConnection: close\r\n\r\n"
            ),
            403,
            "cross-origin は 403 のまま"
        );
        // ③ 管理 API は serve 経由（XFF あり）だと管理トークンが正しくても拒否する。
        //    ループバック TCP は同一マシンの別プロセスからも繋がるので、この拒否が要
        assert_eq!(
            status_of(
                "GET /api/admin/state HTTP/1.1\r\nHost: localhost\r\n\
                 X-Tako-Admin: test-admin-token\r\nX-Forwarded-For: 100.64.0.9\r\n\
                 Connection: close\r\n\r\n"
            ),
            401,
            "XFF が付いた管理 API は拒否する"
        );

        handle.join().expect("サーバースレッド");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_pane_targetからidを取り出せる() {
        assert_eq!(
            extract_pane_target("/api/panes/sess:0.1/screen"),
            Some("sess:0.1".to_string())
        );
        assert_eq!(
            extract_pane_target("/api/panes/myses:0.0/close"),
            Some("myses:0.0".to_string())
        );
        assert_eq!(extract_pane_target("/api/panes//input"), None);
        assert_eq!(extract_pane_target("/api/health"), None);
    }

    #[test]
    fn extract_session_idの抽出() {
        assert_eq!(
            extract_session_id("/api/sessions/a45899a8-96a6-4fa6/messages"),
            Some("a45899a8-96a6-4fa6".to_string())
        );
        assert_eq!(extract_session_id("/api/sessions//messages"), None);
        assert_eq!(extract_session_id("/api/panes/x/screen"), None);
        assert_eq!(extract_session_id("/api/sessions/abc/other"), None);
    }

    #[test]
    fn window_target_ofの導出() {
        assert_eq!(window_target_of("sess:0.1"), "sess:0");
        assert_eq!(window_target_of("tako-abc123:2.0"), "tako-abc123:2");
        // ペイン部が無い場合はそのまま
        assert_eq!(window_target_of("sess:0"), "sess:0");
    }

    #[cfg(unix)]
    #[test]
    fn dispatchが断っただけでipc接続を捨てない() {
        // #1084 の実 SSH 検証で踏んだ回帰: 業務エラー（競合・プレビューでない・
        // 保存できない）で `invalidate()` すると `IPC_RECONNECT_INTERVAL`（5 秒）の
        // あいだファイル API がまるごと 503 になる。**保存の競合 1 回で読み出しまで死ぬ**。
        // 種別つきの経路（#1078 の `request_checked`）を通していることを固定する
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;

        let dir = std::env::temp_dir().join(format!(
            "tako-1084-ipc-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("一時ディレクトリ");
        let sock = dir.join("app.sock");
        // 前回の残骸があると bind が AlreadyExists で落ちる（UDS はファイル）
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).expect("UDS");
        // dispatch が理由つきで断る app を模す（2 回受ける）
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let Ok((stream, _)) = listener.accept() else {
                    return;
                };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut line = String::new();
                let _ = reader.read_line(&mut line);
                let body = serde_json::to_string(&crate::protocol::ResponseEnvelope::err(
                    1,
                    -32000,
                    "ファイルが外部で変更されたため保存しなかった",
                ))
                .expect("JSON");
                let mut w = stream;
                let _ = writeln!(w, "{body}");
            }
        });

        let client = AppIpcClient {
            socket: sock.display().to_string(),
            token: "t".into(),
            read_timeout: APP_IPC_READ_TIMEOUT,
        };
        match client.request_checked(crate::protocol::Request::List) {
            Err(AppCallError::Rejected { message, .. }) => {
                assert!(
                    message.contains("外部で変更"),
                    "理由がそのまま届く: {message}"
                );
            }
            _ => panic!("app が答えた失敗として分類されない"),
        }
        // 同じ接続情報でもう一度通る（= 捨てる理由が無い）
        assert!(
            matches!(
                client.request_checked(crate::protocol::Request::List),
                Err(AppCallError::Rejected { .. })
            ),
            "2 回目も app の応答として届く"
        );
        let _ = server.join();

        // 届かない相手は Transport（こちらは捨ててよい）
        let dead = AppIpcClient {
            socket: dir.join("nope.sock").display().to_string(),
            token: "t".into(),
            read_timeout: APP_IPC_READ_TIMEOUT,
        };
        assert!(
            matches!(
                dead.request_checked(crate::protocol::Request::List),
                Err(AppCallError::Transport(_))
            ),
            "接続できない相手は伝送エラー"
        );

        assert!(
            dir.starts_with(std::env::temp_dir()),
            "一時ディレクトリ配下以外は消さない"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #2365: daemon → app の通信の断りは型（`Reason`）のまま返り、文は言語を選んで引く。
    /// 実ソケットで「繋がらない・答えずに閉じる・壊れた行を返す」を起こし、ipc.rs と同じ意味の
    /// 断りは同じバリアントになること・日本語は #2365 より前の文とバイト一致・英語に日本語が
    /// 混ざらないこと・文にする口（`roundtrip_detailed`）が GUI の外の表示言語で引くことを見る
    #[cfg(unix)]
    #[test]
    fn app_への通信の断りは型で返り言語を選んで文になる() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;
        use tako_core::i18n::Lang;

        let dir = std::env::temp_dir().join(format!(
            "tako-2365-ipc-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("一時ディレクトリ");
        let has_japanese = |s: &str| {
            s.chars()
                .any(|c| matches!(c as u32, 0x3000..=0x30FF | 0x4E00..=0x9FFF | 0xFF00..=0xFFEF))
        };

        // 繋がらない（ソケットが無い）
        let gone = dir.join("gone.sock").display().to_string();
        let err = AppIpcClient::roundtrip_typed(
            &gone,
            "t",
            crate::protocol::Request::List,
            APP_IPC_READ_TIMEOUT,
        )
        .expect_err("繋がらない");
        let crate::Reason::AppCannotConnect { socket, error } = &err else {
            panic!("繋がらないのは AppCannotConnect: {err:?}");
        };
        assert_eq!(socket, &gone);
        assert_eq!(
            err.text_in(Lang::Ja),
            format!("tako app へ接続できない ({gone}): {error}"),
            "日本語は #2365 より前の文とバイト一致"
        );
        // 文にする口は GUI の外の表示言語で引く（ipc.rs の `refusal` と同じ）
        let text = AppIpcClient::roundtrip_detailed(
            &gone,
            "t",
            crate::protocol::Request::List,
            APP_IPC_READ_TIMEOUT,
        )
        .expect_err("繋がらない");
        assert_eq!(text, err.text_in(crate::settings::client_lang()));

        // 答えずに閉じる・壊れた行を返す app を模す（1 回ずつ受ける）
        let sock = dir.join("app.sock");
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).expect("UDS");
        let server = std::thread::spawn(move || {
            for reply in [None, Some("not json")] {
                let Ok((stream, _)) = listener.accept() else {
                    return;
                };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut line = String::new();
                let _ = reader.read_line(&mut line);
                if let Some(reply) = reply {
                    let mut w = stream;
                    let _ = writeln!(w, "{reply}");
                }
            }
        });
        let socket = sock.display().to_string();
        let no_reply = AppIpcClient::roundtrip_typed(
            &socket,
            "t",
            crate::protocol::Request::List,
            APP_IPC_READ_TIMEOUT,
        )
        .expect_err("答えずに閉じる");
        assert_eq!(no_reply, crate::Reason::AppNoReply);
        assert_eq!(
            no_reply.text_in(Lang::Ja),
            "tako app から応答が返らなかった"
        );
        let unreadable = AppIpcClient::roundtrip_typed(
            &socket,
            "t",
            crate::protocol::Request::List,
            APP_IPC_READ_TIMEOUT,
        )
        .expect_err("壊れた行");
        let crate::Reason::ReplyUnreadable(error) = &unreadable else {
            panic!("壊れた行は ipc.rs と同じ ReplyUnreadable: {unreadable:?}");
        };
        assert_eq!(
            unreadable.text_in(Lang::Ja),
            format!("応答を解釈できない: {error}")
        );
        let _ = server.join();

        for reason in [&err, &no_reply, &unreadable] {
            let en = reason.text_in(Lang::En);
            assert!(!has_japanese(&en), "英語に日本語が混ざる: {en}");
            assert_ne!(en, reason.text_in(Lang::Ja));
        }
        // 日本語の文言が ipc.rs と違う 3 つは、英語だけ ipc.rs と同じ意味の文を引く
        assert_eq!(
            crate::Reason::AppNoReply.text_in(Lang::En),
            crate::Reason::NoReply.text_in(Lang::En)
        );

        assert!(
            dir.starts_with(std::env::temp_dir()),
            "一時ディレクトリ配下以外は消さない"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- #2774: 答えない app への IPC は両 OS とも同じ上限の経路で通信失敗になる ---

    /// 要求を 1 行受け取ったまま答えない偽 app（GUI が固まった形）。`connections` 本の接続を
    /// 受けて握り、`release` が送られる（か落ちる）まで閉じない。`app` は受けた接続数を返す
    struct SilentApp2774 {
        /// daemon が繋ぐ先（unix はソケットのパス・Windows はパイプ名）
        socket: String,
        release: std::sync::mpsc::Sender<()>,
        app: std::thread::JoinHandle<usize>,
        /// unix のソケットを置く使い捨ての dir（Windows は使わない）
        _dir: Option<tako_core::test_residue::ScratchDir>,
    }

    #[cfg(unix)]
    fn silent_app_2774(connections: usize) -> SilentApp2774 {
        use std::io::{BufRead, BufReader};
        use std::os::unix::net::UnixListener;

        let dir = tako_core::test_residue::ScratchDir::new("2774-app");
        let sock = dir.join("app.sock");
        let listener = UnixListener::bind(&sock).expect("UDS");
        let (release, released) = std::sync::mpsc::channel::<()>();
        let app = std::thread::spawn(move || {
            let mut held = Vec::new();
            for _ in 0..connections {
                let Ok((stream, _)) = listener.accept() else {
                    break;
                };
                let mut line = String::new();
                let _ = BufReader::new(&stream).read_line(&mut line);
                held.push(stream);
            }
            let _ = released.recv();
            held.len()
        });
        SilentApp2774 {
            socket: sock.display().to_string(),
            release,
            app,
            _dir: Some(dir),
        }
    }

    #[cfg(windows)]
    fn silent_app_2774(connections: usize) -> SilentApp2774 {
        use crate::platform::named_pipe;
        use std::io::{BufRead, BufReader};

        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let name = format!(
            r"\\.\pipe\tako-test-2774-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        // 最初のインスタンスは返す前に作る（daemon が繋ぐ時点で待ち受けている）
        let first = named_pipe::create_server_instance(&name, true).expect("パイプを作れる");
        let (release, released) = std::sync::mpsc::channel::<()>();
        let accept_name = name.clone();
        let app = std::thread::spawn(move || {
            let mut held = Vec::new();
            let mut next = Some(first);
            for i in 0..connections {
                let Some(instance) = next.take() else {
                    break;
                };
                let Ok(stream) = instance.wait_client() else {
                    break;
                };
                // 次の接続のインスタンスを先に作る（daemon の 2 本目は 1 本目を握ったまま来る）
                if i + 1 < connections {
                    next = named_pipe::create_server_instance(&accept_name, false).ok();
                }
                let mut line = String::new();
                let _ = BufReader::new(&stream).read_line(&mut line);
                held.push(stream);
            }
            let _ = released.recv();
            held.len()
        });
        SilentApp2774 {
            socket: name,
            release,
            app,
            _dir: None,
        }
    }

    /// #2774: 答えない app（GUI が固まった形）への daemon の IPC は、**両 OS とも**読み取りの上限で
    /// 戻り、unix と同じ断り（`Reason::ReceiveFailed`。HTTP は 502 で接続を捨てる）になる。
    ///
    /// Windows は #2774 まで同期の `File` で読んでいて上限が無く、ここで戻らなかった（daemon の
    /// HTTP ワーカーが固まる）。上限は短い値を注入し、テスト側の待ち（`GUARD`）を過ぎたら名指しで
    /// 落とす（CI をハングで止めない）。判定は時間ではなく戻り方（状態コードと断りの種別）で書く
    #[test]
    fn issue2774_答えないappへのipcは上限で戻り両osとも502と受信失敗の断りになる() {
        const GUARD: std::time::Duration = std::time::Duration::from_secs(20);
        let limit = std::time::Duration::from_millis(200);
        let silent = silent_app_2774(2);
        let socket = silent.socket.clone();

        let app_conn = Arc::new(RwLock::new(AppConnection {
            client: Some(AppIpcClient {
                socket: socket.clone(),
                token: "t".into(),
                read_timeout: limit,
            }),
            last_attempt: std::time::Instant::now(),
        }));
        let (tx, rx) = std::sync::mpsc::channel();
        let conn = Arc::clone(&app_conn);
        let caller = std::thread::spawn(move || {
            let started = std::time::Instant::now();
            // HTTP の段（通信失敗 = 502 + 接続を捨てる）
            let dispatched = app_dispatch(
                &conn,
                crate::protocol::Request::List,
                crate::remote_refusal::AppVia::Plain,
            );
            let took = started.elapsed();
            // 型の段: 同じ相手へもう 1 本（断りのバリアントを直接見る）
            let typed =
                AppIpcClient::roundtrip_typed(&socket, "t", crate::protocol::Request::List, limit);
            println!(
                "TAKO2774_APP_DISPATCH status={:?} took={took:?}",
                dispatched.as_ref().map(|_| 200u16).map_err(|e| e.0)
            );
            let _ = tx.send((dispatched, typed));
        });
        let Ok((dispatched, typed)) = rx.recv_timeout(GUARD) else {
            panic!(
                "#2774: 答えない app への daemon の IPC が {GUARD:?} 待っても戻らない\
                 （読み取りに上限が無い = HTTP ワーカーが固まる）"
            );
        };
        let (status, message) = dispatched.expect_err("答えない app は通信失敗");
        assert_eq!(status, 502, "通信失敗は unix と同じ 502: {message}");
        let receive_failed =
            crate::Reason::ReceiveFailed(String::new()).text_in(crate::settings::client_lang());
        assert!(
            message.starts_with(&receive_failed),
            "断りは unix と同じ受信失敗（{receive_failed}…）: {message}"
        );
        // 接続を捨てたか（unix と同じ）。ロックは取らない: `with_app_ipc` を通すとプロセス全体の
        // 同時実行数（`IPC_INFLIGHT`）を数えてしまい、並走する #1403 のテストの測定窓を汚す
        // （実測: CI の macOS で peak 2）。呼び手のスレッドが抜けた後の 1 つを取り出して読む
        caller.join().expect("呼び手");
        let left = Arc::try_unwrap(app_conn)
            .ok()
            .and_then(|lock| lock.into_inner().ok())
            .expect("呼び手が抜けた後は接続の持ち主が 1 つだけ残る");
        assert!(
            left.client.is_none(),
            "通信失敗なので接続を捨てる（次の get() で張り直す）"
        );
        assert!(
            matches!(typed, Err(crate::Reason::ReceiveFailed(_))),
            "型の段も受信失敗: {typed:?}"
        );

        let _ = silent.release.send(());
        assert_eq!(
            silent.app.join().expect("偽 app"),
            2,
            "偽 app は 2 本とも受けていた（繋がらなかったのではなく読み取りを打ち切った）"
        );
    }

    #[test]
    fn required_roleは操作種別ごとに正しいroleを要求する() {
        use tiny_http::Method;
        // 読み取り系は Observe
        assert_eq!(
            required_role(&Method::Get, "/api/panes"),
            DeviceRole::Observe
        );
        assert_eq!(
            required_role(&Method::Get, "/api/v2/panes"),
            DeviceRole::Observe
        );
        assert_eq!(
            required_role(&Method::Get, "/api/panes/s:0.0/screen"),
            DeviceRole::Observe
        );
        assert_eq!(
            required_role(&Method::Get, "/api/panes/s:0.0/scrollback"),
            DeviceRole::Observe
        );
        assert_eq!(
            required_role(&Method::Get, "/api/sessions/abc/messages"),
            DeviceRole::Observe
        );
        // input は Interact
        assert_eq!(
            required_role(&Method::Post, "/api/panes/s:0.0/input"),
            DeviceRole::Interact
        );
        // permission ダイアログ応答も Interact（#425）
        assert_eq!(
            required_role(&Method::Post, "/api/panes/648/respond"),
            DeviceRole::Interact
        );
        // close / resize は Manage
        assert_eq!(
            required_role(&Method::Post, "/api/panes/s:0.0/close"),
            DeviceRole::Manage
        );
        assert_eq!(
            required_role(&Method::Post, "/api/panes/s:0.0/resize"),
            DeviceRole::Manage
        );
        // SSH の一覧・接続は Manage（#1080）。一覧が GET でも Observe に落とさない:
        // `~/.ssh/config` の在庫は画面に映らない別種の情報で、押せない端末に見せる理由も無い
        assert_eq!(
            required_role(&Method::Get, "/api/ssh-hosts"),
            DeviceRole::Manage
        );
        assert_eq!(required_role(&Method::Post, "/api/ssh"), DeviceRole::Manage);
        assert_eq!(
            required_role(&Method::Post, "/api/panes/648/ssh"),
            DeviceRole::Manage
        );
        // 端末管理は Admin
        assert_eq!(
            required_role(&Method::Get, "/api/devices"),
            DeviceRole::Admin
        );
        assert_eq!(
            required_role(&Method::Post, "/api/devices/revoke"),
            DeviceRole::Admin
        );
        // upload は Interact
        assert_eq!(
            required_role(&Method::Post, "/api/upload"),
            DeviceRole::Interact
        );
        // #1078: タブとプロセスを作る操作は Manage（observe / interact では 403）
        assert_eq!(
            required_role(&Method::Post, "/api/tabs"),
            DeviceRole::Manage
        );
        assert_eq!(
            required_role(&Method::Post, "/api/tabs/7/master"),
            DeviceRole::Manage
        );
        // プロファイルの一覧は読み取りだけなので Observe
        assert_eq!(
            required_role(&Method::Get, "/api/master/profiles"),
            DeviceRole::Observe
        );
        // 未知の POST は安全側（Manage）
        // #1079: ファイル API は GET でも Interact（読み出し = 持ち出し）
        for p in ["/api/files", "/api/files/content", "/api/files/download"] {
            assert_eq!(
                required_role(&Method::Get, p),
                DeviceRole::Interact,
                "path={p}"
            );
        }
        // 未知の POST は従来どおり安全側（Manage）。ファイル API のパスでも変わらない
        assert_eq!(
            required_role(&Method::Post, "/api/files"),
            DeviceRole::Manage
        );
        // #1084 / #1085: 書き込み（保存 / 送り直し）は `/api/upload` と同じ Interact
        assert_eq!(
            required_role(&Method::Put, "/api/files/content"),
            DeviceRole::Interact
        );
        assert_eq!(
            required_role(&Method::Post, "/api/files/push"),
            DeviceRole::Interact
        );
        // 明示列挙なので、未知の `/api/files/*` の POST は Manage のまま残る
        assert_eq!(
            required_role(&Method::Post, "/api/files/wipe"),
            DeviceRole::Manage
        );
        assert_eq!(
            required_role(&Method::Post, "/api/unknown"),
            DeviceRole::Manage
        );
    }

    // --- #439: agent_type の live claude 判定 ---

    /// list_to_api_v2 のテスト用 List（1 タブ 3 ペイン: role 消失 master 相当 /
    /// role あり worker / plain シェル）
    fn sample_list() -> Value {
        json!({
            "tabs": [{
                "id": 1,
                "title": "tab1",
                "panes": [
                    { "id": 648, "title": "master相当", "role": null, "osc_title": null,
                      "cwd": "/Users/u", "state": "running", "surface": "foreground",
                      "tmux_session": "tako-master648" },
                    { "id": 700, "title": "worker", "role": "orchestrator-worker:proj:x",
                      "cwd": "/w", "state": "running", "surface": "foreground",
                      "tmux_session": "tako-worker700" },
                    { "id": 701, "title": "shell", "role": null, "osc_title": null,
                      "cwd": "/", "state": "idle", "surface": "foreground",
                      "tmux_session": "tako-shell701" },
                ]
            }]
        })
    }

    #[test]
    fn role消失ペインでもlive_claudeが動いていればagent_typeはclaude() {
        // #439 の実機再現形: role=null / osc_title=null だが対話型 claude が稼働
        let live: HashMap<String, crate::agents::LiveClaudeSession> = [(
            "tako-master648".to_string(),
            crate::agents::LiveClaudeSession {
                session_id: "sid-648".into(),
                interactive: true,
                model: None,
                ctx_percent: None,
                status: None,
            },
        )]
        .into();
        let v2 = list_to_api_v2(&sample_list(), &live);
        let panes = v2["panes"].as_array().unwrap();
        let p648 = panes.iter().find(|p| p["id"] == 648).unwrap();
        assert_eq!(
            p648["agent_type"], "claude",
            "live 解決で claude 化: {p648}"
        );
        assert_eq!(p648["session_id"], "sid-648");
        // worker は従来どおり role 由来で claude
        let p700 = panes.iter().find(|p| p["id"] == 700).unwrap();
        assert_eq!(p700["agent_type"], "claude");
        // plain シェルは plain のまま
        let p701 = panes.iter().find(|p| p["id"] == 701).unwrap();
        assert_eq!(p701["agent_type"], "plain");
        assert!(p701["session_id"].is_null());
    }

    #[test]
    fn 一時的なheadless_claudeではclaude化しない() {
        // シェルペインで claude -p が走った瞬間の誤 claude 化を防ぐ（kind != interactive）
        let live: HashMap<String, crate::agents::LiveClaudeSession> = [(
            "tako-shell701".to_string(),
            crate::agents::LiveClaudeSession {
                session_id: "sid-p".into(),
                interactive: false,
                model: None,
                ctx_percent: None,
                status: None,
            },
        )]
        .into();
        let v2 = list_to_api_v2(&sample_list(), &live);
        let panes = v2["panes"].as_array().unwrap();
        let p701 = panes.iter().find(|p| p["id"] == 701).unwrap();
        assert_eq!(p701["agent_type"], "plain", "headless では claude 化しない");
        // session_id 自体は付く（transcript は存在するため。チャット判定は agent_type 側で抑止）
        assert_eq!(p701["session_id"], "sid-p");
    }

    #[test]
    fn live不在ならrole判定へフォールバックする() {
        let live = HashMap::new();
        let v2 = list_to_api_v2(&sample_list(), &live);
        let panes = v2["panes"].as_array().unwrap();
        let p648 = panes.iter().find(|p| p["id"] == 648).unwrap();
        assert_eq!(p648["agent_type"], "plain", "live 不在 + role なしは plain");
        let p700 = panes.iter().find(|p| p["id"] == 700).unwrap();
        assert_eq!(
            p700["agent_type"], "claude",
            "role ありは live 不在でも claude"
        );
    }

    #[test]
    fn issue3121_v2_panesはgui経由かをapp_connectedで返す() {
        // GUI 経由の一覧（ID = GUI の数値）は true
        let v2 = list_to_api_v2(&sample_list(), &HashMap::new());
        assert_eq!(v2["app_connected"], true, "{v2}");
        assert_eq!(v2["api_version"], 2);
        assert_eq!(v2["panes"].as_array().unwrap().len(), 3);
        // GUI 不在の一覧（tmux_list_panes_v2 が組む形 = ID は tmux のターゲット文字列）は false。
        // PWA はこの一覧に無いことを「閉じられた」証拠にしない
        let absent = panes_v2_body(vec![json!({ "id": "tako-s9:0.0" })], false);
        assert_eq!(absent["app_connected"], false, "{absent}");
        assert_eq!(absent["api_version"], 2);
        assert_eq!(absent["panes"][0]["id"], "tako-s9:0.0");
    }

    // --- #425: 画面ダイアログ実在ベースの承認判定 ---

    /// permission ダイアログの画面（claude v2.x 実採取形式の要点再現）
    fn dialog_screen() -> Vec<String> {
        [
            "  Bash command",
            "  rm -rf build/",
            "  Do you want to proceed?",
            "  ❯ 1. Yes",
            "    2. Yes, and don't ask again for rm commands",
            "    3. No, and tell Claude what to do differently (esc)",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    #[test]
    fn attach_card_summariesはagentペインの画面ダイアログを付与する() {
        let mut result = json!({ "panes": [
            { "id": 648, "agent_type": "claude", "tmux_target": "tako-a:0.0" },
            { "id": 700, "agent_type": "claude", "tmux_target": "tako-b:0.0" },
            { "id": 701, "agent_type": "plain", "tmux_target": "tako-c:0.0" },
        ]});
        let captured = std::cell::RefCell::new(Vec::new());
        attach_card_summaries(&mut result, |target| {
            captured.borrow_mut().push(target.to_string());
            if target == "tako-a:0.0" {
                Some(dialog_screen())
            } else {
                // tako-b は通常画面（入力欄のみ）
                Some(vec!["❯ ".to_string()])
            }
        });
        let panes = result["panes"].as_array().unwrap();
        let dialog = &panes[0]["permission_dialog"];
        assert!(dialog.is_object(), "ダイアログ画面のペインに付与: {dialog}");
        assert_eq!(dialog["options"].as_array().unwrap().len(), 3);
        assert_eq!(dialog["highlighted"], 0);
        assert!(
            panes[1]["permission_dialog"].is_null(),
            "通常画面には付与しない"
        );
        assert!(panes[2]["permission_dialog"].is_null(), "plain は対象外");
        // キャプチャはペイン単位で 1 回ずつ（plain も preview のために撮る。#621）
        assert_eq!(
            *captured.borrow(),
            vec!["tako-a:0.0", "tako-b:0.0", "tako-c:0.0"]
        );
    }

    #[test]
    fn attach_card_summariesは活動状態とスニペットを付与する() {
        let mut result = json!({ "panes": [
            { "id": 648, "agent_type": "claude", "tmux_target": "tako-a:0.0" },
            { "id": 700, "agent_type": "claude", "tmux_target": "tako-b:0.0" },
            { "id": 701, "agent_type": "plain", "tmux_target": "tako-c:0.0" },
        ]});
        attach_card_summaries(&mut result, |target| match target {
            "tako-a:0.0" => Some(dialog_screen()),
            "tako-b:0.0" => Some(vec![
                "⏺ テストを実行します".to_string(),
                "✽ Herding… (12s)".to_string(),
                "──────".to_string(),
                "❯ ".to_string(),
                "  ctx 30%".to_string(),
            ]),
            _ => Some(vec![
                "$ npm run dev".to_string(),
                "ready in 320 ms".to_string(),
            ]),
        });
        let panes = result["panes"].as_array().unwrap();
        assert_eq!(
            panes[0]["activity"].as_str(),
            Some("permission"),
            "ダイアログ実在なら承認待ち"
        );
        assert_eq!(panes[1]["activity"].as_str(), Some("busy"));
        assert_eq!(
            panes[1]["preview"].as_array().unwrap().last().unwrap(),
            "✽ Herding… (12s)",
            "入力欄・フッターを落とした中身が載ること"
        );
        assert!(
            panes[2]["activity"].is_null(),
            "plain の状態は OSC 133 が正なので活動状態は付けない"
        );
        assert_eq!(
            panes[2]["preview"].as_array().map(Vec::len),
            Some(2),
            "plain にもスニペットは載せる"
        );
    }

    /// #3086: スマホの承認カード（`permission_dialog` / `activity: permission`）は、人の打った
    /// スラッシュコマンドの窓（Claude Code 2.1.323 の `/login`・`/model`・`/config` の写し）を
    /// AI の問いとして出さない。対照の承認の画面は今までどおり承認カードになる
    #[test]
    fn issue3086_スラッシュコマンドの窓は承認カードにしない() {
        let windows = [
            include_str!("../tests/fixtures/issue3086-login-120.txt"),
            include_str!("../../tako-core/tests/fixtures/issue3088-model-120.txt"),
            include_str!("../../tako-core/tests/fixtures/issue3088-config-120.txt"),
        ];
        for screen in windows {
            let lines: Vec<String> = screen.lines().map(str::to_string).collect();
            // 前提: 窓は選択肢ダイアログとしては読める（kind = command_window）
            assert_eq!(
                crate::claude_tui::detect_choice_dialog(&lines).map(|d| d.kind),
                Some(crate::claude_tui::DialogKind::CommandWindow)
            );
            let mut result = json!({ "panes": [
                { "id": 648, "agent_type": "claude", "tmux_target": "tako-a:0.0" },
                { "id": 700, "agent_type": "claude", "tmux_target": "tako-b:0.0" },
            ]});
            attach_card_summaries(&mut result, |target| match target {
                "tako-a:0.0" => Some(lines.clone()),
                _ => Some(dialog_screen()),
            });
            let panes = result["panes"].as_array().unwrap();
            assert!(
                panes[0]["permission_dialog"].is_null(),
                "窓が承認カードになった: {}",
                panes[0]
            );
            assert_ne!(panes[0]["activity"], "permission", "{}", panes[0]);
            assert!(panes[1]["permission_dialog"].is_object(), "対照の承認");
            assert_eq!(panes[1]["activity"], "permission");
        }
    }

    #[test]
    fn attach_card_summariesはキャプチャ失敗時にフィールドを省く() {
        let mut result = json!({ "panes": [
            { "id": 648, "agent_type": "claude", "tmux_target": "tako-a:0.0" },
        ]});
        attach_card_summaries(&mut result, |_| None);
        assert!(result["panes"][0]["permission_dialog"].is_null());
        // preview 欠落 = PWA が screen API へフォールバックする合図
        assert!(result["panes"][0]["preview"].is_null());
        assert!(result["panes"][0]["activity"].is_null());
    }

    #[test]
    fn attach_card_summariesはtmuxを持たないペインを飛ばす() {
        let mut result = json!({ "panes": [
            { "id": 900, "agent_type": "plain", "tmux_target": Value::Null },
            { "id": 901, "agent_type": "plain", "tmux_target": "" },
        ]});
        let calls = std::cell::RefCell::new(0);
        attach_card_summaries(&mut result, |_| {
            *calls.borrow_mut() += 1;
            Some(vec!["x".to_string()])
        });
        assert_eq!(*calls.borrow(), 0, "プレビューペイン等はキャプチャしない");
        assert!(result["panes"][0]["preview"].is_null());
        assert!(result["panes"][1]["preview"].is_null());
    }

    #[test]
    fn device_jsonは全フィールドを含む() {
        let d = crate::remote_auth::Device {
            id: "nDEV1".into(),
            name: "iPhone".into(),
            login: "u@e.com".into(),
            node_name: "iphone.tail1234.ts.net".into(),
            role: DeviceRole::Interact,
            created_at: 100,
            last_seen: 200,
        };
        let v = device_json(&d);
        assert_eq!(v["id"], "nDEV1");
        assert_eq!(v["name"], "iPhone");
        assert_eq!(v["role"], "interact");
        assert_eq!(v["created_at"], 100);
        assert_eq!(v["last_seen"], 200);
    }

    #[test]
    fn capture_pane_argsの組み立て() {
        assert_eq!(
            capture_pane_args("=s:0.0", false, None),
            vec!["capture-pane", "-t", "=s:0.0", "-p"]
        );
        assert_eq!(
            capture_pane_args("=s:0.0", true, None),
            vec!["capture-pane", "-t", "=s:0.0", "-p", "-e"]
        );
        assert_eq!(
            capture_pane_args("=s:0.0", true, Some(200)),
            vec!["capture-pane", "-t", "=s:0.0", "-p", "-e", "-S", "-200"]
        );
    }

    #[test]
    fn parse_snapshotはメタと履歴と画面を分離する() {
        let raw = "5 3 1 93 50\nhist1\nhist2\nline1\nline2\n";
        let snap = parse_snapshot(raw, 2).unwrap();
        assert_eq!(snap.history_size, 5);
        assert_eq!((snap.cursor_x, snap.cursor_y), (3, 1));
        assert_eq!((snap.cols, snap.rows), (93, 50));
        assert_eq!(snap.history(), ["hist1".to_string(), "hist2".to_string()]);
        assert_eq!(snap.screen(), ["line1".to_string(), "line2".to_string()]);
    }

    #[test]
    fn endpoint_from_targetはserveのtargetを到達先へ戻す() {
        use local_endpoint::Endpoint;
        assert_eq!(
            endpoint_from_target("http://127.0.0.1:51047"),
            Some(Endpoint::Loopback(51047))
        );
        assert_eq!(
            endpoint_from_target("unix:/tmp/tako-remote.sock"),
            Some(Endpoint::Unix("/tmp/tako-remote.sock".into()))
        );
        // 生死を問えない形は None（= 張り合いの判定では「応答なし」に倒れない）
        assert_eq!(endpoint_from_target("http://192.168.1.5:8080"), None);
        assert_eq!(endpoint_from_target("http://127.0.0.1:0"), None);
        assert_eq!(endpoint_from_target("unix:"), None);
        assert_eq!(endpoint_from_target(""), None);
        // proxy_target_for の逆写像であること
        for ep in [
            Endpoint::Loopback(1234),
            Endpoint::Unix("/x/tako-remote.sock".into()),
        ] {
            assert_eq!(endpoint_from_target(&proxy_target_for(&ep)), Some(ep));
        }
    }

    #[test]
    fn host_ofはスキームと末尾スラッシュを落とす() {
        assert_eq!(
            host_of("https://mac.tail1234.ts.net"),
            "mac.tail1234.ts.net"
        );
        assert_eq!(
            host_of("https://mac.tail1234.ts.net/"),
            "mac.tail1234.ts.net"
        );
        assert_eq!(host_of("mac.tail1234.ts.net"), "mac.tail1234.ts.net");
    }

    #[test]
    fn parse_snapshotは履歴なしで全行を画面とする() {
        let raw = "0 0 0 80 24\nprompt $ \n";
        let snap = parse_snapshot(raw, 0).unwrap();
        assert_eq!(snap.history_lines, 0);
        assert_eq!(snap.screen(), ["prompt $ ".to_string()]);
    }

    #[test]
    fn parse_snapshotは履歴が要求より少なければあるだけ切り出す() {
        let raw = "1 0 0 80 24\nold\nscreen\n";
        let snap = parse_snapshot(raw, 2000).unwrap();
        assert_eq!(snap.history(), ["old".to_string()]);
        assert_eq!(snap.screen(), ["screen".to_string()]);
    }

    #[test]
    fn parse_snapshotは画面全トリムでも壊れない() {
        // capture-pane が画面下端の空行を全部トリムし、画面部分が 0 行になるケース
        let raw = "2 0 0 80 24\nh1\nh2\n";
        let snap = parse_snapshot(raw, 10).unwrap();
        assert_eq!(snap.history_lines, 2);
        assert!(snap.screen().is_empty());
    }

    #[test]
    fn parse_snapshotは画面中の空行を保持する() {
        let raw = "0 0 4 80 24\nline1\n\n\nline4\n";
        let snap = parse_snapshot(raw, 0).unwrap();
        assert_eq!(snap.screen().len(), 4);
        assert_eq!(snap.screen()[1], "");
    }

    #[test]
    fn parse_snapshotは不正メタをエラーにする() {
        assert!(parse_snapshot("", 0).is_err());
        assert!(parse_snapshot("abc def ghi jkl mno\nx\n", 0).is_err());
        assert!(parse_snapshot("1 2 3\nx\n", 0).is_err());
    }

    #[test]
    fn screen_hashはカーソル位置を含み履歴サイズを含まない() {
        let a = parse_snapshot("0 0 0 80 24\nx\n", 0).unwrap();
        let b = parse_snapshot("0 1 0 80 24\nx\n", 0).unwrap();
        assert_ne!(a.screen_hash(), b.screen_hash());
        let c = parse_snapshot("5 0 0 80 24\nx\n", 0).unwrap();
        assert_eq!(a.screen_hash(), c.screen_hash());
    }

    #[test]
    fn query_paramの抽出() {
        assert_eq!(
            query_param("/api/panes/s:0.0/screen?ansi=1&lines=200", "ansi"),
            Some("1".to_string())
        );
        assert_eq!(
            query_param("/api/panes/s:0.0/screen?ansi=1&lines=200", "lines"),
            Some("200".to_string())
        );
        assert_eq!(query_param("/api/panes/s:0.0/screen", "ansi"), None);
        assert_eq!(query_param("/path?a=%3A", "a"), Some(":".to_string()));
        assert_eq!(query_param("/path?flag", "flag"), Some("".to_string()));
    }

    #[test]
    fn extract_pane_targetはurlエンコード済みidをデコードする() {
        // コロンが %3A にエンコードされたケース
        assert_eq!(
            extract_pane_target("/api/panes/tako-abc123%3A0.0/screen"),
            Some("tako-abc123:0.0".to_string())
        );
        // エンコードなし（コロンはパスセグメントで有効な文字）
        assert_eq!(
            extract_pane_target("/api/panes/tako-abc123:0.0/screen"),
            Some("tako-abc123:0.0".to_string())
        );
    }

    #[test]
    fn urlデコーディング() {
        assert_eq!(urlencoding::decode("hello"), "hello");
        assert_eq!(urlencoding::decode("sess%3A0.1"), "sess:0.1");
        assert_eq!(
            urlencoding::decode("tako-5728aacf5f80%3A0.0"),
            "tako-5728aacf5f80:0.0"
        );
        // 不正な %XX はそのまま保持
        assert_eq!(urlencoding::decode("bad%ZZend"), "bad%ZZend");
        // 末尾の不完全な % はそのまま
        assert_eq!(urlencoding::decode("end%2"), "end%2");
    }

    #[test]
    fn qr_pngを生成できる() {
        // generate_qr_png は state_dir（TAKO_REMOTE_STATE_DIR の影響下）に保存するため直列化する
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = super::generate_qr_png("http://192.168.1.100:7749#token=abc123def456")
            .expect("PNG 生成に失敗");
        assert!(path.exists());
        assert!(std::fs::metadata(&path).unwrap().len() > 100);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn daemon_statusはpidファイルがないときfalse() {
        // env var 窓中に他テストの pid ファイルを読んで cleanup しないよう直列化
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // テスト中に PID ファイルが存在しないことを前提にしない（他のテストが使うかも）
        // ので、存在しないパスを使う代わりに関数の戻り値形式を検証する
        let status = daemon_status();
        // running が true か false のどちらかの bool であること
        assert!(status["running"].is_boolean());
    }

    /// **Windows でも回す**（#1557 で `ignore` を外した）。#1278 が付けた skip の理由は
    /// 「`is_process_alive` が非 unix で無条件 `false` を返す私的ヘルパのまま」だったが、
    /// いまは境界 `tako_core::platform::process::pid_alive`（Windows は
    /// `procinfo::snapshot` の在籍）へ委譲しているので、**実 Windows でこれが緑に
    /// なること自体が #1557 の実行証拠**になる
    #[test]
    fn is_process_aliveは現在のプロセスをtrueで返す() {
        assert!(is_process_alive(std::process::id()));
    }

    /// 存在しない pid は false。
    ///
    /// **#1557 以前はこれが偽の緑だった**（非 unix は無条件 `false` を返すので、
    /// 何を渡しても通る）。境界へ寄せた後は「境界の規則をそのまま持つ」ことまで見る:
    /// `pid_t` の範囲外と 0 は**どの OS でも**居ない扱いになる。
    /// 私的ヘルパの `pid as libc::pid_t` では u32::MAX が -1 =「全プロセス」の指定に
    /// なって `kill` が成功し、**存在しない pid が生きて見えていた**
    #[test]
    fn is_process_aliveは存在しないpidをfalseで返す() {
        // 99999999 は通常存在しない PID
        assert!(!is_process_alive(99_999_999));
        assert!(!is_process_alive(u32::MAX), "pid_t の範囲外");
        assert!(!is_process_alive(0), "0 はプロセスグループの指定");
    }

    #[test]
    fn constant_time_eqは一致判定と長さ違いを正しく扱う() {
        assert!(constant_time_eq(b"abc123", b"abc123"));
        assert!(!constant_time_eq(b"abc123", b"abc124"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(constant_time_eq(b"", b""));
        assert!(!constant_time_eq(b"", b"x"));
    }

    /// 停止要求に存在しない pid を答えた相手は、pid が「終わった」ように見えても待ち受けが
    /// 応答し続ける。止めたことにせず、記録も消さない（#2455。嘘の `stopped: true` を作らない）
    #[test]
    fn kill_stale_daemonは存在しないpidを撃たずに中止する() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(kill_stale_daemonは存在しないpidを撃たずに中止する)
        {
            return;
        }
        // cleanup_state_files が state_dir を掃除するため、env var 窓中の他テストを壊さないよう直列化
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // **state_dir をテンポラリへ差し替えてから呼ぶこと**。差し替えないと
        // cleanup_state_files が本番 state（socket / pid / token）を消し、
        // 稼働中の remote daemon が到達不能になる（`cargo test` のたびに
        // スマホからの接続が黙って切れる。#621 の検証中に踏んだ）
        let dir = std::env::temp_dir().join(format!("tako-test-kill-stale-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        std::env::set_var("TAKO_TAILSCALE_BIN", "/nonexistent/tako-test-tailscale");
        let live = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("待ち受けの bind");
        let port = live.local_addr().expect("待ち受けの addr").port();
        std::fs::write(port_path(), port.to_string()).expect("port ファイルを書く");
        let endpoint = local_endpoint::Endpoint::Loopback(port);
        let result = kill_stale_daemon(999_999_999, &endpoint, &LiveStopMeans);
        let kept = port_path().exists();
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        std::env::remove_var("TAKO_TAILSCALE_BIN");
        drop(live);
        let _ = std::fs::remove_dir_all(&dir);
        let err = result
            .expect_err("待ち受けが残っているのに止めたことにした")
            .into_ja();
        assert!(err.contains("まだ応答しています"), "中止理由が返る: {err}");
        assert!(kept, "止めていないのに到達先の記録を消した");
    }

    /// 上のテストの回帰止め: state_dir 未差し替えで cleanup 系を呼ぶと
    /// 本番 state を消しうることを、**消さずに**パス比較だけで示す
    #[test]
    fn state_dirは環境変数未設定なら本番ディレクトリを指す() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(state_dirは環境変数未設定なら本番ディレクトリを指す)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        let production = state_dir();
        let tmp = std::env::temp_dir().join(format!("tako-test-statedir-{}", std::process::id()));
        std::env::set_var("TAKO_REMOTE_STATE_DIR", tmp.as_os_str());
        assert_eq!(state_dir(), tmp, "環境変数があればそちらを指す");
        assert_ne!(
            production, tmp,
            "未設定時は本番 state を指す = 掃除系テストは必ず差し替えてから呼ぶ"
        );
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
    }

    #[test]
    fn daemon_statusはpidファイルが無ければnot_running() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(daemon_statusはpidファイルが無ければnot_running) {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // state_dir をテンポラリに差し替えて検証
        let dir = std::env::temp_dir().join(format!("tako-test-remote-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        let status = daemon_status();
        assert_eq!(status["running"], json!(false));
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- P0-3 テスト ---

    #[test]
    fn state_dirはdata_dir配下のremoteを返す() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = state_dir();
        let s = dir.to_string_lossy();
        assert!(
            s.contains("remote") || s.contains("tako"),
            "state_dir は /tmp ではなく data_dir 配下: {s}"
        );
    }

    #[test]
    fn write_secret_fileは0600で書ける() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tako-test-wsf-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("secret.txt");
        write_secret_file(&path, "hello").expect("書き込み成功");
        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(content, "hello");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "パーミッションは 0600: {mode:o}");
        }
        // 両 OS で本人だけ（Windows は継承を切った DACL。#1632）
        let got = tako_core::platform::private_file::inspect(&path).expect("読み戻せる");
        assert!(got.owner_only && !got.inherits, "{got:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_state_dirは0700でディレクトリを作る() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(ensure_state_dirは0700でディレクトリを作る) {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tako-test-esd-{}", std::process::id()));
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        let result = ensure_state_dir();
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        assert!(result.is_ok());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "ディレクトリパーミッションは 0700: {mode:o}");
        }
        // 両 OS で本人だけ（Windows は継承を切った DACL。#1632）
        let got = tako_core::platform::private_file::inspect(&dir).expect("読み戻せる");
        assert!(got.owner_only && !got.inherits, "{got:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1632 の読み戻し 1 件（名前・Win32 の読み戻し・Windows では icacls の ACE の行）
    type Issue1632Seen = (
        &'static str,
        tako_core::platform::private_file::Inspection,
        Vec<String>,
    );

    /// #1632 の場面: 置き場（state_dir）とトークン・QR を、remote の実際の書き手で作って読み戻す。
    ///
    /// 置き場とトークンは**わざと誰でも読める形にしてから**始める（#1632 前の版が残した形 +
    /// 明示の Everyone）。既に在る置き場・既に在るトークンを上書きしても緩さが残らないことまで見る。
    /// 読み戻しは Win32（境界の [`tako_core::platform::private_file::inspect`]）と、Windows では
    /// 別の口の icacls の 2 通り。どちらも CI のログへ `TAKO1632_<tag>` の行で残す（`--nocapture`）
    fn issue1632_scenario(tag: &str) -> (tako_core::test_residue::ScratchDir, Vec<Issue1632Seen>) {
        // env を書き換えるので、呼び手は `run_alone!` の子の中（#2400）
        tako_core::test_child::assert_alone("issue1632_scenario");
        // 使い捨ての置き場（呼び手のスコープで消える = #1312）
        let held = tako_core::test_residue::ScratchDir::new(&format!("1632-{tag}"));
        let dir = held.path().to_path_buf();
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        let token = token_path();
        issue1632_loosen(&dir, true);
        std::fs::write(&token, "old-token").unwrap();
        issue1632_loosen(&token, false);

        ensure_state_dir().expect("置き場を確保できる");
        write_secret_file(&token, "new-token").expect("トークンを書ける");
        let qr = generate_qr_png("https://example.invalid/#token=abc123").expect("QR を作れる");
        // 境界を通らずに置き場へ作られるもの（監査ログ・shortcuts.json と同じ形）
        let plain = dir.join("plain.txt");
        std::fs::write(&plain, "x").unwrap();
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        assert_eq!(std::fs::read_to_string(&token).unwrap(), "new-token");

        let mut out = Vec::new();
        for (label, path) in [
            ("dir", &dir),
            ("token", &token),
            ("qr", &qr),
            ("plain", &plain),
        ] {
            let got = tako_core::platform::private_file::inspect(path).expect("読み戻せる");
            println!(
                "TAKO1632_{tag} {label} owner_only={} inherits={} {}",
                got.owner_only, got.inherits, got.detail
            );
            let aces = if cfg!(windows) {
                issue1632_icacls(path)
            } else {
                Vec::new()
            };
            for ace in &aces {
                println!("TAKO1632_{tag} {label} icacls {ace}");
            }
            out.push((label, got, aces));
        }
        (held, out)
    }

    /// 誰でも読める形へ緩める（#1632 前の版が残しうる形の再現）
    fn issue1632_loosen(path: &std::path::Path, is_dir: bool) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if is_dir { 0o755 } else { 0o644 };
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        if cfg!(windows) {
            // Everyone（S-1-1-0）へ明示の読み取り。置き場は中へも受け継がせる
            let grant = if is_dir {
                "*S-1-1-0:(OI)(CI)(R)"
            } else {
                "*S-1-1-0:(R)"
            };
            let mut cmd = std::process::Command::new("icacls");
            tako_core::platform::process::no_console_window(&mut cmd);
            let out = cmd
                .arg(path)
                .args(["/grant", grant])
                .output()
                .expect("icacls を起こせる");
            assert!(
                out.status.success(),
                "icacls /grant: {}",
                String::from_utf8_lossy(&out.stdout)
            );
        }
    }

    /// icacls が読んだ ACE の行（`:(` を含む行。1 行目はパスの後ろに最初の ACE が続く）
    fn issue1632_icacls(path: &std::path::Path) -> Vec<String> {
        let mut cmd = std::process::Command::new("icacls");
        tako_core::platform::process::no_console_window(&mut cmd);
        let out = cmd.arg(path).output().expect("icacls を起こせる");
        let text = String::from_utf8_lossy(&out.stdout);
        let path_text = path.display().to_string();
        text.lines()
            .filter(|l| l.contains(":("))
            .map(|l| l.replace(&path_text, "").trim().to_string())
            .collect()
    }

    /// **#1632**: 置き場・トークン・QR が本人だけになり、継承が切れている（Windows は本人 + SYSTEM）。
    /// unix は修正前と同じ mode（置き場 0700・トークンと QR 0600）
    #[test]
    fn issue1632_トークンとqrの置き場は本人だけが読める() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue1632_トークンとqrの置き場は本人だけが読める)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (_held, seen) = issue1632_scenario("FIX");
        for (label, got, aces) in &seen {
            if *label == "plain" {
                // 境界を通らないものは、Windows では置き場の 2 者だけを受け継ぐ（unix は置き場の 0700 が守る）
                if cfg!(windows) {
                    assert!(got.owner_only && got.inherits, "{label}: {got:?}");
                    assert_eq!(aces.len(), 2, "{label}: {aces:?}");
                    assert!(aces.iter().all(|a| a.contains("(I)")), "{label}: {aces:?}");
                }
                continue;
            }
            assert!(got.owner_only, "{label} が本人だけになっていない: {got:?}");
            assert!(!got.inherits, "{label} の継承が切れていない: {got:?}");
            if cfg!(windows) {
                // 別の口（icacls）でも 2 者だけ・受け継いだ ACE（`(I)`）が無い・SYSTEM が居る
                assert_eq!(aces.len(), 2, "{label}: {aces:?}");
                assert!(!aces.iter().any(|a| a.contains("(I)")), "{label}: {aces:?}");
                assert!(
                    aces.iter().any(|a| a.contains("SYSTEM")),
                    "{label}: {aces:?}"
                );
            } else {
                let want = if *label == "dir" { "0700" } else { "0600" };
                assert_eq!(got.detail, want, "{label}");
            }
        }
    }

    /// #2581 の場面: 秘密を含む残りの書き手（IPC の接続情報 control.json と `instances/`・IPC / MCP の
    /// 常設トークン・usage の鍵の塩・`remote/remote_shortcuts.json`・スマホから受け取ったファイル）を
    /// 実際の書き手で作り、#1632 と同じ 2 通り（Win32 / icacls）で読み戻す。
    ///
    /// 書き手ごとに別の置き場を**わざと誰でも読める形にしてから**始め（明示の Everyone を中へも
    /// 受け継がせる）、前の版が残した緩い control.json・短すぎるトークン・shortcuts・受け取り済みの
    /// ファイルを上書きしても緩さが残らないことまで見る。CI のログへ `TAKO2581_<tag>` の行で残す
    fn issue2581_scenario(tag: &str) -> (tako_core::test_residue::ScratchDir, Vec<Issue1632Seen>) {
        // 使い捨ての置き場（呼び手のスコープで消える = #1312）
        let held = tako_core::test_residue::ScratchDir::new(&format!("2581-{tag}"));
        let root = held.path().to_path_buf();
        let loose_dir = |name: &str| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            issue1632_loosen(&dir, true);
            dir
        };
        let loose_file = |path: &std::path::Path, content: &str| {
            std::fs::write(path, content).unwrap();
            issue1632_loosen(path, false);
        };

        // control.json の置き場（本番は data dir そのもの）と instances/
        let disc = loose_dir("disc");
        let instances = disc.join("instances");
        std::fs::create_dir_all(&instances).unwrap();
        issue1632_loosen(&instances, true);
        let control = disc.join("control.json");
        loose_file(&control, "{}");
        let instance = instances.join("control-4242.json");
        let info = crate::discovery::ControlInfo {
            version: 1,
            pid: 4242,
            socket: "sock-2581".into(),
            token: "t".repeat(64),
            mcp_url: Some("http://127.0.0.1:1/mcp".into()),
        };
        crate::discovery::write_to(&instance, &info).expect("instances/ へ書ける");
        crate::discovery::write_to(&control, &info).expect("control.json を書ける");
        // 読む側の形は変えていない（同じ JSON がそのまま戻る）
        let back: crate::discovery::ControlInfo =
            serde_json::from_str(&std::fs::read_to_string(&control).unwrap()).unwrap();
        assert_eq!(back, info);
        // 境界を通らずに data dir へ作られるもの（ログ・設定と同じ形）
        let disc_plain = disc.join("plain.txt");
        std::fs::write(&disc_plain, "x").unwrap();

        // IPC / MCP の常設トークン（短すぎる前のファイルを書き直す経路）
        let tok_dir = loose_dir("tok");
        let token = tok_dir.join("token");
        loose_file(&token, "short");
        let made = crate::load_or_create_token_at(&token).expect("トークンを作れる");
        assert!(made.len() >= 32);
        assert_eq!(std::fs::read_to_string(&token).unwrap(), made);

        // usage の鍵の塩（無いときだけ作る経路）
        let salt = loose_dir("salt").join("machine_id");
        let salted = crate::usage::load_or_create_salt(&salt).expect("塩を作れる");
        assert_eq!(std::fs::read_to_string(&salt).unwrap(), salted);

        // remote/remote_shortcuts.json（置き場ごと。前の版の緩いファイルを上書きする）
        let remote_dir = loose_dir("remote");
        let shortcuts = remote_dir.join("remote_shortcuts.json");
        loose_file(&shortcuts, "{}");
        crate::data_files::save_remote_shortcuts_to(
            &shortcuts,
            &tako_core::remote_shortcuts::ShortcutsFile::default(),
        )
        .expect("shortcuts を書ける");

        // スマホから受け取ったファイル（新しく作る・同じ名前を上書きする）
        let uploads = loose_dir("cwd").join(".tako-remote-uploads");
        std::fs::create_dir_all(&uploads).unwrap();
        issue1632_loosen(&uploads, true);
        let upload_new = uploads.join("photo.jpg");
        save_received_file(&upload_new, b"jpeg").expect("受け取ったファイルを書ける");
        let upload_over = uploads.join("again.txt");
        loose_file(&upload_over, "old");
        save_received_file(&upload_over, b"new").expect("上書きできる");
        assert_eq!(std::fs::read(&upload_over).unwrap(), b"new");

        let mut out = Vec::new();
        for (label, path) in [
            ("disc", &disc),
            ("instances", &instances),
            ("control", &control),
            ("instance", &instance),
            ("disc_plain", &disc_plain),
            ("token", &token),
            ("salt", &salt),
            ("shortcuts_dir", &remote_dir),
            ("shortcuts", &shortcuts),
            ("uploads_dir", &uploads),
            ("upload_new", &upload_new),
            ("upload_over", &upload_over),
        ] {
            let got = tako_core::platform::private_file::inspect(path).expect("読み戻せる");
            println!(
                "TAKO2581_{tag} {label} owner_only={} inherits={} {}",
                got.owner_only, got.inherits, got.detail
            );
            let aces = if cfg!(windows) {
                issue1632_icacls(path)
            } else {
                Vec::new()
            };
            for ace in &aces {
                println!("TAKO2581_{tag} {label} icacls {ace}");
            }
            out.push((label, got, aces));
        }
        (held, out)
    }

    /// #2581 の場面で、書き手が絞らないもの（data dir へ素で作られたもの・受け取りの置き場）
    const ISSUE2581_UNRESTRICTED: [&str; 2] = ["disc_plain", "uploads_dir"];
    /// #2581 の場面で、置き場（unix は 0700）のもの
    const ISSUE2581_DIRS: [&str; 3] = ["disc", "instances", "shortcuts_dir"];

    /// **#2581**: control.json と `instances/`・トークン・塩・shortcuts・受け取ったファイルが本人だけになり、
    /// 継承が切れている（Windows は本人 + SYSTEM）。unix は修正前と同じ mode（置き場 0700・ファイル 0600）。
    /// env を書き換えないので親のプロセスで走る
    #[test]
    fn issue2581_秘密を含む残りのファイルも本人だけが読める() {
        let (_held, seen) = issue2581_scenario("FIX");
        for (label, got, aces) in &seen {
            match *label {
                // data dir へ素で作られたものは、Windows では置き場の 2 者だけを受け継ぐ
                // （unix は置き場の 0700 が守る = 修正前と同じ）
                "disc_plain" => {
                    if cfg!(windows) {
                        assert!(got.owner_only && got.inherits, "{label}: {got:?}");
                        assert_eq!(aces.len(), 2, "{label}: {aces:?}");
                        assert!(aces.iter().all(|a| a.contains("(I)")), "{label}: {aces:?}");
                    }
                }
                // 受け取りの置き場はペインの作業ディレクトリの中なので、unix と同じく絞らない
                "uploads_dir" => {
                    assert!(!got.owner_only, "{label} を絞っている: {got:?}");
                    if !cfg!(windows) {
                        assert_eq!(got.detail, "0755", "{label}");
                    }
                }
                _ => {
                    assert!(got.owner_only, "{label} が本人だけになっていない: {got:?}");
                    assert!(!got.inherits, "{label} の継承が切れていない: {got:?}");
                    if cfg!(windows) {
                        // 別の口（icacls）でも 2 者だけ・受け継いだ ACE（`(I)`）が無い・SYSTEM が居る
                        assert_eq!(aces.len(), 2, "{label}: {aces:?}");
                        assert!(!aces.iter().any(|a| a.contains("(I)")), "{label}: {aces:?}");
                        assert!(
                            aces.iter().any(|a| a.contains("SYSTEM")),
                            "{label}: {aces:?}"
                        );
                    } else {
                        let want = if ISSUE2581_DIRS.contains(label) {
                            "0700"
                        } else {
                            "0600"
                        };
                        assert_eq!(got.detail, want, "{label}");
                    }
                }
            }
        }
    }

    /// **#2581 の旧アーム**（`TAKO_1632_LEGACY=1` = 修正前）: Windows は緩めた Everyone が残る =
    /// 上の読み戻しが修正前と修正後を見分けられることの陰性対照。unix は旧アームでも同じ mode
    #[test]
    fn issue2581_旧アームでは秘密のファイルが継承のまま() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue2581_旧アームでは秘密のファイルが継承のまま)
        {
            return;
        }
        std::env::set_var(tako_core::platform::private_file::ENV_LEGACY, "1");
        let (_held, seen) = issue2581_scenario("LEGACY");
        std::env::remove_var(tako_core::platform::private_file::ENV_LEGACY);
        for (label, got, aces) in &seen {
            if ISSUE2581_UNRESTRICTED.contains(label) {
                continue;
            }
            if cfg!(windows) {
                assert!(
                    !got.owner_only,
                    "{label} が旧アームで本人だけになっている: {got:?}"
                );
                assert!(got.inherits, "{label}: {got:?}");
                assert!(aces.iter().any(|a| a.contains("(I)")), "{label}: {aces:?}");
            } else {
                let want = if ISSUE2581_DIRS.contains(label) {
                    "0700"
                } else {
                    "0600"
                };
                assert_eq!(got.detail, want, "{label}");
            }
        }
    }

    /// **#1632 の旧アーム**（`TAKO_1632_LEGACY=1` = 修正前）: Windows は置き場もトークンも QR も
    /// 継承のままで、緩めた Everyone が残る = 上の読み戻しが修正前と修正後を見分けられることの陰性対照。
    /// unix は旧アームでも変わらない（修正前から 0700 / 0600）
    #[test]
    fn issue1632_旧アームでは置き場が継承のまま() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue1632_旧アームでは置き場が継承のまま) {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var(tako_core::platform::private_file::ENV_LEGACY, "1");
        let (_held, seen) = issue1632_scenario("LEGACY");
        std::env::remove_var(tako_core::platform::private_file::ENV_LEGACY);
        for (label, got, aces) in &seen {
            if *label == "plain" {
                continue;
            }
            if cfg!(windows) {
                assert!(
                    !got.owner_only,
                    "{label} が旧アームで本人だけになっている: {got:?}"
                );
                assert!(got.inherits, "{label}: {got:?}");
                assert!(aces.iter().any(|a| a.contains("(I)")), "{label}: {aces:?}");
            } else {
                let want = if *label == "dir" { "0700" } else { "0600" };
                assert_eq!(got.detail, want, "{label}");
            }
        }
    }

    // --- P0-4 テスト ---

    #[test]
    fn parse_pid_fileは3行形式を解析する() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(parse_pid_fileは3行形式を解析する) {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tako-test-ppf-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        let pid_file = dir.join("tako-remote.pid");
        std::fs::write(&pid_file, "12345\n/usr/bin/tako\n1700000000\n").unwrap();
        let info = parse_pid_file().expect("パースに成功");
        assert_eq!(info.pid, 12345);
        assert_eq!(info.exe, Some("/usr/bin/tako".to_string()));
        assert_eq!(info.start_time, Some(1700000000));
        assert_eq!(info.stamp, None, "#2518 より前の 3 行形式は識別なし");
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #2518: 4 行目の実行ファイルの識別を読む。読めない 4 行目は「記録なし」（3 行形式と同じ）
    #[test]
    fn parse_pid_fileは4行目の実行ファイルの識別を読む() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(parse_pid_fileは4行目の実行ファイルの識別を読む) {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tako-test-2518-ppf-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        let pid_file = dir.join("tako-remote.pid");
        std::fs::write(
            &pid_file,
            "12345\n/usr/bin/tako\n1700000000\nexe-v1:1:2:3:4\n",
        )
        .unwrap();
        let with_stamp = parse_pid_file().expect("パースに成功");
        std::fs::write(&pid_file, "12345\n/usr/bin/tako\n1700000000\nbroken\n").unwrap();
        let broken = parse_pid_file().expect("パースに成功");
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(with_stamp.start_time, Some(1700000000));
        assert_eq!(
            with_stamp.stamp,
            Some(crate::remote_generation::ExeStamp {
                dev: 1,
                ino: 2,
                mtime_ns: 3,
                len: 4
            })
        );
        assert_eq!(broken.pid, 12345, "4 行目が読めなくても PID は読む");
        assert_eq!(broken.stamp, None);
    }

    /// #2518: 同じパスのまま差し替わった実行ファイルを `serve_generation` で旧版と言う。
    /// **パスの文字列は同じ**なので、#2518 前の比べ方（`serve_binary` と解決先の文字列）では
    /// 見分けられない形を実ファイルで作る
    #[test]
    fn generation_fieldsは同じパスの差し替えを旧版と言う() {
        if tako_core::run_alone!(generation_fieldsは同じパスの差し替えを旧版と言う)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var(crate::remote_generation::LEGACY_ENV);
        let dir = std::env::temp_dir().join(format!("tako-test-2518-gen-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let exe = dir.join("tako");
        std::fs::write(&exe, b"generation-1").unwrap();
        let info = PidInfo {
            pid: 4242,
            exe: Some(exe.display().to_string()),
            start_time: Some(now_epoch_secs()),
            stamp: crate::remote_generation::observe(&exe).stamp,
        };
        let before = generation_fields(&info);

        // install の contents-swap と同じ形: 隣で作った新しいファイルを同じパスへ rename。
        // 長さも変える（inode を持たない Windows でも、更新時刻の刻みに依らず別物と言える）
        let staged = dir.join("tako.staged");
        std::fs::write(&staged, b"generation-two").unwrap();
        std::fs::rename(&staged, &exe).unwrap();
        let after = generation_fields(&info);
        std::env::set_var(crate::remote_generation::LEGACY_ENV, "1");
        let legacy = generation_fields(&info);
        std::env::remove_var(crate::remote_generation::LEGACY_ENV);
        std::fs::remove_file(&exe).unwrap();
        let missing = generation_fields(&info);
        let _ = std::fs::remove_dir_all(&dir);

        let (field, warning) = before.expect("パスがあれば判定する");
        assert_eq!(field["state"], "current");
        assert_eq!(field["renewable"], false);
        assert_eq!(warning, None);

        let (field, warning) = after.expect("パスがあれば判定する");
        assert_eq!(field["state"], "replaced", "{field}");
        assert_eq!(field["basis"], "stamp");
        assert_eq!(field["renewable"], true);
        let warning = warning.expect("旧版は warnings に 1 行足す");
        assert!(warning.contains("PID 4242"), "{warning}");

        assert!(
            legacy.is_none(),
            "A/B では欄を載せない = 読む側も #2518 前に戻る"
        );

        let (field, _) = missing.expect("パスがあれば判定する");
        assert_eq!(field["state"], "missing");
        assert_eq!(field["renewable"], false, "起こし直す先が無いので止めない");
    }

    #[test]
    fn verify_pid_identityは存在しないpidをfalseで返す() {
        let info = PidInfo {
            pid: 99_999_999,
            exe: None,
            start_time: None,
            stamp: None,
        };
        assert!(!verify_pid_identity(&info));
    }

    /// pid 再利用を検知して kill しないこと。**両 OS とも正体確認で止まる**（#1616）。
    ///
    /// unix は `verify_pid_identity` が `ps` の args を見て「`tako remote serve`
    /// ではない」と判定し、撃つ前に中止する（#329 / #1401 の fail-safe）。
    ///
    /// Windows も #1616 で同じ結論へ揃った: 境界（`procinfo`）が引ける材料
    /// （コマンドライン / 実行ファイル名 / 起動時刻）を記録と突き合わせ、1 つでも
    /// 食い違えば撃たない。**#1616 以前は非 unix に腕が無く `true` へ直行していた**
    /// = 生きている pid をすべて「本物」と答えていて、撃たずに済んでいたのは
    /// その先の `platform::process::terminate` が当時 Windows 未実装（#1599 で実装）で
    /// `Err` を返すからにすぎなかった（#1557 以前は `is_process_alive` が非 unix で常に
    /// `false` だったので**穴がもう 1 つの穴で塞がれていた**）。
    ///
    /// なので**期待する中止理由は両 OS で同じ**（`pid_identity_refusal` の文言）。
    /// ここが「未対応」= 停止経路まで進んだ証拠へ戻ったら、Windows の正体確認が
    /// 抜けている（#1599 を #1616 より先に入れると `tako remote stop` が pid を
    /// 再利用した無関係なプロセスを `TerminateProcess` する）
    #[test]
    fn daemon_stop_implはpid再利用時にkillしない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(daemon_stop_implはpid再利用時にkillしない) {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 自分の PID を書いたが、args が "tako remote serve" でないのでエラーになる
        let dir = std::env::temp_dir().join(format!("tako-test-dsi-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        let my_pid = std::process::id();
        let pid_file = dir.join("tako-remote.pid");
        std::fs::write(&pid_file, format!("{my_pid}\n/bin/zsh\n0\n")).unwrap();
        let result = daemon_stop_impl(false);
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        assert!(result.is_err(), "PID 再利用を検知してエラーになる");
        let err = result.unwrap_err().into_ja();
        assert!(
            err.contains("確認できません"),
            "撃つ前に正体確認で中止する（#1616）。`未対応` なら停止経路まで進んでいる = \
             Windows の正体確認が抜けている: {err}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1616: Windows 側の腕（境界の材料での照合）を**このランナーで**実測する。
    ///
    /// 本番で通るのは `cfg!(unix)` の ps 経路だが、`boundary_identity_confirmed`
    /// 自体は OS 分岐を持たない（材料の可否は境界が答える）ので、Windows で使われる
    /// 判定を macOS でも直接動かせる。渡す形は上の
    /// `daemon_stop_implはpid再利用時にkillしない` と同じ
    /// 「生きている自分の pid + 別プロセスの記録」
    #[test]
    fn boundary_identity_confirmedは記録と食い違うpidを弾く() {
        let reused = PidInfo {
            pid: std::process::id(),
            exe: Some("/bin/zsh".to_string()),
            start_time: Some(0),
            stamp: None,
        };
        assert!(
            !boundary_identity_confirmed(&reused),
            "記録した実行ファイル名・起動時刻と食い違う = pid の再利用"
        );
    }

    /// 材料が 1 つも引けなければ false（撃たない）。**ここが true へ倒れると
    /// #1616 以前の素通りに戻る**
    #[test]
    fn boundary_identity_confirmedは材料が無ければ弾く() {
        let gone = PidInfo {
            pid: 99_999_999,
            exe: Some("/usr/local/bin/tako".to_string()),
            start_time: Some(1_700_000_000),
            stamp: None,
        };
        assert!(
            !boundary_identity_confirmed(&gone),
            "居ない pid からは材料が引けない = 確認できない"
        );
        let no_record = PidInfo {
            pid: std::process::id(),
            exe: None,
            start_time: None,
            stamp: None,
        };
        assert!(
            !boundary_identity_confirmed(&no_record),
            "記録が無ければ照合できる材料も無い（生きている pid でも通さない）"
        );
    }

    /// **常に false へ倒れていないこと**（偽の緑の防止。#1557 の教訓）。
    ///
    /// 自分自身の実行ファイルと起動時刻を記録として渡せば `Confirmed` になる。
    /// Windows はコマンドラインの規則（`tako remote serve`）も見るのでテスト
    /// バイナリでは成立しない = そちらの向きは `judge_identity` と
    /// `command_line_is_tako_remote_serve` の単体テストが両 OS で持つ
    #[cfg(not(windows))]
    #[test]
    fn boundary_identity_confirmedは記録が一致すれば通す() {
        let me = PidInfo {
            pid: std::process::id(),
            exe: std::env::current_exe()
                .ok()
                .map(|p| p.display().to_string()),
            start_time: tako_core::platform::procinfo::start_time_unix(std::process::id()),
            stamp: None,
        };
        assert!(
            me.exe.is_some() && me.start_time.is_some(),
            "材料が引けている前提（引けないなら偽の緑になる）: {:?} / {:?}",
            me.exe,
            me.start_time
        );
        assert!(boundary_identity_confirmed(&me), "自分自身の記録は一致する");
    }

    #[cfg(unix)]
    #[test]
    fn verify_pid_identityはps実行不能環境でfalseを返す() {
        // /bin/ps が存在しない PID で呼ぶ（プロセス生存チェックで先に false）ので、
        // ps 起動失敗の分岐を直接テストするため生存プロセスの PID を使う。
        // 自プロセスは "tako remote serve" ではないので、ps 成功時も false になる。
        // ここでは fail-safe 原則が守られていることだけを確認する
        let info = PidInfo {
            pid: std::process::id(),
            exe: None,
            start_time: None,
            stamp: None,
        };
        // 正常環境でも自プロセスは tako remote serve ではないため false
        assert!(!verify_pid_identity(&info));
    }

    /// 使い捨ての犠牲プロセスを起動する（#329 / #1401 / #1599 のテストが共有する 1 実装）。
    ///
    /// 「PID を再利用した / ポートを再利用した無関係プロセス」の見立て。
    /// 呼び出し側が末尾で `kill` + `wait` して回収する（ゾンビを残さない）。
    /// #1599 で Windows でも回す（停止が実装されたので、正体確認が撃つ手前で止めることを
    /// **実際に撃てる状態で**確かめる意味が出た）。Windows は ping で眠る
    fn spawn_disposable_sleep() -> std::process::Child {
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            ("ping", &["-n", "60", "127.0.0.1"])
        } else {
            ("/bin/sleep", &["60"])
        };
        let mut cmd = std::process::Command::new(program);
        cmd.args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        tako_core::platform::process::no_console_window(&mut cmd)
            .spawn()
            .expect("眠るだけのプロセスの起動")
    }

    #[test]
    fn daemon_stop_implはps実行不能でもkillしない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(daemon_stop_implはps実行不能でもkillしない) {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 使い捨てプロセスを起動して PID を取得（テスト末尾で kill + wait 回収）
        let mut child = spawn_disposable_sleep();
        let child_pid = child.id();

        let dir = std::env::temp_dir().join(format!("tako-test-ps-fail-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        let pid_file = dir.join("tako-remote.pid");
        // sleep プロセスの PID を書く（"tako remote serve" ではない）
        std::fs::write(&pid_file, format!("{child_pid}\n/bin/sleep\n0\n")).unwrap();

        let result = daemon_stop_impl(false);
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");

        // sleep プロセスがまだ生存していることを確認（SIGTERM されていない）。
        // 観測は `has_terminated`: sleep は自分の子なので SIGTERM 後はゾンビになり、
        // `kill(pid, 0)` は**ゾンビにも成功する** = 撃たれたことが見えない（#619 / #1401）
        let alive = !has_terminated(child_pid);
        assert!(alive, "sleep プロセスが SIGTERM されていないこと");

        // 後始末（kill + wait で zombie を残さない）
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);

        assert!(result.is_err(), "検証失敗でエラーが返る");
        let err = result.unwrap_err().into_ja();
        assert!(
            err.contains("確認できません"),
            "検証不能時のエラーメッセージ: {err}"
        );
    }

    /// #2466: 正体を確かめられずに断るときは state を**消さない**。
    ///
    /// 修正前は断る直前に `cleanup_state_files()` を呼んでいた。本物の daemon を取り違えると
    /// PID ファイルと管理トークンが消え、PID ファイル無しの daemon が残った（本番で実測）。
    /// 相手が本当に別のプロセス（pid の再利用）でも、撃たずに記録を残して手順を返す
    #[test]
    fn daemon_stop_implは正体を確かめられないときstateを残す() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(daemon_stop_implは正体を確かめられないときstateを残す)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut child = spawn_disposable_sleep();
        let child_pid = child.id();

        let dir = std::env::temp_dir().join(format!("tako-test-2466-keep-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        std::fs::write(pid_path(), format!("{child_pid}\n/bin/sleep\n0\n")).unwrap();
        std::fs::write(token_path(), "test-token").unwrap();

        let result = daemon_stop_impl(false);
        let kept = [pid_path().exists(), token_path().exists()];
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");

        let alive = !has_terminated(child_pid);
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);

        let err = result
            .expect_err("正体を確かめられない相手は止めない")
            .into_ja();
        assert!(alive, "撃っていない");
        assert!(
            err.contains("確認できません") && err.contains("残しました"),
            "断った理由と、記録を残したことを言う: {err}"
        );
        assert_eq!(
            kept,
            [true, true],
            "PID ファイルと管理トークンを残す（#2466）: {err}"
        );
    }

    /// #2466: 起動から PID ファイルを書くまでに 5 秒を超える間があった本物の daemon を通す。
    ///
    /// daemon は tailscale の serve を張り終えてから記録を書くので、起動直後の tailscale が
    /// 遅いと間が開く。旧実装は記録と `ps` の起動時刻を両側 ±5 秒で比べ、本物を
    /// 「pid の再利用」と判定して止められなかった。記録より**後**に起動した相手（再利用）は
    /// 従来どおり弾く。unix の ps 経路を実プロセスで動かす（境界の腕の規則は
    /// procinfo の単体テストが持つ）
    ///
    /// 使い捨ての子は **spawn が返った時点で args が読めるもの**にする（#2874）。macOS の
    /// `/bin/sh` は選んだシェル（`/private/var/select/sh` = bash）へ exec し直す shim で、
    /// その execve の最中（spawn から約 1 ms 後の約 0.2 ms）は args を読めず、`ps -o args=` が
    /// `(sh)` だけを返す。判定はそれを「確かめられない」= false と正しく答えるので、判定の `ps` が
    /// その窓に重なった回だけこのテストが落ちていた（混んだ CI で 1 回・静かな機械でも 3000 回に 3 回）。
    /// `/bin/sleep` は exec し直さないので、`arg0` で `tako remote serve` に見せて使う
    /// （`daemon_stop_implはゾンビpidを終了済みとして扱う` と同じ形）
    #[cfg(unix)]
    #[test]
    fn verify_pid_identityは記録より前に起動した本物を通す() {
        use std::os::unix::process::CommandExt as _;
        // コマンドラインが `tako remote serve` に見える使い捨てのプロセス（kill すれば後に何も残らない）
        let mut cmd = std::process::Command::new("/bin/sleep");
        cmd.arg0("tako remote serve")
            .arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // 起動の形は spawn_disposable_sleep と揃える（#628 の番犬が数える）
        let mut child = tako_core::platform::process::no_console_window(&mut cmd)
            .spawn()
            .expect("使い捨ての sleep");
        let pid = child.id();
        let now = now_epoch_secs();
        let late = verify_pid_identity(&PidInfo {
            pid,
            exe: None,
            start_time: Some(now + 30),
            stamp: None,
        });
        let reused = verify_pid_identity(&PidInfo {
            pid,
            exe: None,
            start_time: Some(now.saturating_sub(3600)),
            stamp: None,
        });
        // 落ちたときは判定が読んだ材料を読み直して添える（#2874。CI の 1 回は材料が残らなかった）
        let seen = if late && !reused {
            String::new()
        } else {
            ps_identity_materials(pid)
        };
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            late,
            "記録の 30 秒前に起動した本物（起動 → 記録が遅い daemon）を通す。{seen}"
        );
        assert!(
            !reused,
            "記録の 1 時間後に起動した相手 = pid の再利用は弾く。{seen}"
        );
    }

    /// `verify_pid_identity` の unix の腕が読む材料（`ps` の args と etime）を同じ口で読み直す。
    /// 失敗の説明に添えるだけで判定には使わない（#2874）。args が `(名前)` だけなら読み直した
    /// 時点でも args を読めていない（exec の途中など）、`<defunct>` なら子はもう終わっている
    #[cfg(unix)]
    fn ps_identity_materials(pid: u32) -> String {
        let read = |field: &str| {
            let mut cmd = Command::new("/bin/ps");
            cmd.args(["-p", &pid.to_string(), "-o", field])
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            tako_core::platform::process::no_console_window(&mut cmd)
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_else(|e| format!("ps を起動できない: {e}"))
        };
        format!(
            "判定の直後に読み直した材料: args=[{}] etime=[{}]",
            read("args="),
            read("etime=")
        )
    }

    /// 偽の待ち受けの答え方（#2455）
    #[derive(Clone, Copy)]
    enum FakeListenerKind {
        /// 実 daemon の形: `/api/health` もほかの道もローカル直結には 401。停止要求は管理トークンが
        /// 合えば受け付けて `pid` を答え、その pid を止めてから待ち受けを閉じる（daemon が畳む形）
        Daemon { token: &'static str, pid: u32 },
        /// 何を聞かれても 200 と health の形（`pid` 付き）を返す無関係なサーバー
        Foreign { pid: u32 },
    }

    /// 実 daemon の受け口をなぞる偽の待ち受け（#2455 の再現・回帰に使う）。
    ///
    /// #2455 以前のテストは「`/api/health` が誰にでも `pid` を答える」偽物で stale 経路を回して
    /// いたので、実 daemon（health はローカル直結に 401）では pid が取れずに「起動していない」で
    /// 終わる欠陥を見逃した。ここは認証の形を実 daemon に合わせる（実 daemon の形そのものは
    /// `admin_apiのshutdownは管理トークンでだけ旗を立ててpidを返す` が実際の受け口で固定する）。
    ///
    /// stale 経路は ①`probe_alive` の接続 ②停止要求の往復 で 2 回以上繋ぐので accept を
    /// 回し続ける。停止は旗 + nonblocking accept で、`Drop` が join まで見届ける
    /// （テストが終わったあとにポートを掴んだスレッドを残さない）
    struct FakeStaleListener {
        port: u16,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl FakeStaleListener {
        fn start(kind: FakeListenerKind) -> Self {
            use std::io::{Read, Write};
            fn respond(stream: &mut std::net::TcpStream, status: &str, body: &str) {
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("listener の bind");
            let port = listener.local_addr().expect("listener の addr").port();
            listener.set_nonblocking(true).expect("nonblocking");
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let flag = stop.clone();
            let handle = std::thread::spawn(move || {
                while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                    let mut stream = match listener.accept() {
                        Ok((s, _)) => s,
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                            continue;
                        }
                        Err(_) => break,
                    };
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    // ヘッダの終わりまで読む（probe_alive は何も送らずに切る = 0 バイト）
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => raw.extend_from_slice(&buf[..n]),
                        }
                    }
                    if raw.is_empty() {
                        continue;
                    }
                    let request = String::from_utf8_lossy(&raw).into_owned();
                    match kind {
                        FakeListenerKind::Foreign { pid } => {
                            let body =
                                format!("{{\"status\":\"ok\",\"version\":\"test\",\"pid\":{pid}}}");
                            respond(&mut stream, "200 OK", &body);
                        }
                        FakeListenerKind::Daemon { token, pid } => {
                            let shutdown =
                                request.starts_with(&format!("POST {ADMIN_SHUTDOWN_PATH} "));
                            let admitted = request.lines().any(|l| {
                                l.split_once(':').is_some_and(|(k, v)| {
                                    k.eq_ignore_ascii_case("x-tako-admin") && v.trim() == token
                                })
                            });
                            if shutdown && admitted {
                                // 畳む: 自分（pid）を止めてから待ち受けを閉じ、受け付けた印を返す
                                let _ = crate::platform::process::terminate(pid, true);
                                drop(listener);
                                let body = format!("{{\"shutting_down\":true,\"pid\":{pid}}}");
                                respond(&mut stream, "200 OK", &body);
                                return;
                            }
                            respond(
                                &mut stream,
                                "401 Unauthorized",
                                "{\"error\":\"unauthorized\"}",
                            );
                        }
                    }
                }
            });
            Self {
                port,
                stop,
                handle: Some(handle),
            }
        }
    }

    impl Drop for FakeStaleListener {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    /// [`stale_stop_against`] の観測
    struct StaleStopOutcome {
        result: Result<Value, String>,
        /// 待ち受けの持ち主に見立てた子の pid
        child_pid: u32,
        /// 停止の後も子が生きていたか
        alive: bool,
        /// 停止の後も到達先の記録（port ファイル）が残っていたか
        port_kept: bool,
        status_before: Value,
        status_after: Value,
    }

    /// stale 経路（PID ファイルが無く、記録された待ち受けだけが残る）を作って
    /// `daemon_stop_impl` を呼ぶ（#2455）。
    ///
    /// 使い捨ての子（[`spawn_disposable_sleep`]）を「待ち受けの持ち主」に見立てる。`kind` は子の
    /// pid を受け取って偽の待ち受けの答え方を返す。`token` は管理トークンのファイルへ書く中身
    /// （`None` = ファイルを置かない）
    fn stale_stop_against(
        tag: &str,
        kind: impl FnOnce(u32) -> FakeListenerKind,
        token: Option<&str>,
    ) -> StaleStopOutcome {
        tako_core::test_child::assert_alone("stale_stop_against");
        let mut child = spawn_disposable_sleep();
        let child_pid = child.id();
        let listener = FakeStaleListener::start(kind(child_pid));

        let dir = std::env::temp_dir().join(format!("tako-test-{tag}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        // 停止の成功経路は cleanup_serve_leftover で tailscale CLI を起こす。
        // 本番の serve 設定へ触らせないため存在しないパスへ向けておく（#445 の二重防御）
        std::env::set_var("TAKO_TAILSCALE_BIN", "/nonexistent/tako-test-tailscale");
        // PID ファイルは**書かない**（= stale 経路の入口）。port ファイルと管理トークンだけ残す
        std::fs::write(port_path(), listener.port.to_string()).expect("port ファイルを書く");
        if let Some(t) = token {
            std::fs::write(token_path(), t).expect("管理トークンを書く");
        }
        assert!(!pid_path().exists(), "PID ファイルが無い状態を作る");

        let status_before = daemon_status();
        let result = daemon_stop_impl(false).map_err(crate::RemoteRefusal::into_ja);
        let status_after = daemon_status();
        let port_kept = port_path().exists();

        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        std::env::remove_var("TAKO_TAILSCALE_BIN");
        // **止まったかを観測してから**自分で後片付けする（順序を逆にすると検出力が消える）。
        // 観測は `has_terminated`: 子は止められた後ゾンビになり、`kill(pid, 0)` は
        // **ゾンビにも成功する** = 生存判定では撃たれたことが見えない（#619）
        let alive = !has_terminated(child_pid);
        let _ = child.kill();
        let _ = child.wait();
        drop(listener);
        let _ = std::fs::remove_dir_all(&dir);
        StaleStopOutcome {
            result,
            child_pid,
            alive,
            port_kept,
            status_before,
            status_after,
        }
    }

    /// 相手を確かめる手順（打つ OS のもの。`listener_inspect_command`）
    fn inspect_step() -> &'static str {
        if cfg!(windows) {
            "Get-NetTCPConnection"
        } else {
            "lsof"
        }
    }

    /// **#2455 の回帰**: PID ファイルが消えた daemon を、管理トークンの停止要求で止める。
    ///
    /// 修正前は `/api/health` で pid を聞いていたが、実 daemon はローカル直結に 401 を返すので
    /// pid が取れず、「起動していない（PID ファイルが無い）」と返して daemon が生き残った
    #[test]
    fn daemon_stop_implはpidファイルが無くても管理トークンでdaemonを止める() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(daemon_stop_implはpidファイルが無くても管理トークンでdaemonを止める)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let out = stale_stop_against(
            "stale-2455",
            |pid| FakeListenerKind::Daemon {
                token: "t-2455",
                pid,
            },
            Some("t-2455\n"),
        );
        // 止める前の status は running: false のまま、PID ファイルの無い待ち受けを言う
        assert_eq!(out.status_before["running"], json!(false));
        assert!(
            out.status_before["pidless_listener"]
                .as_str()
                .is_some_and(|ep| ep.starts_with("127.0.0.1:")),
            "status が PID ファイルの無い待ち受けを言わない: {}",
            out.status_before
        );
        let v = out
            .result
            .unwrap_or_else(|e| panic!("PID ファイルの無い daemon を止められない（#2455）: {e}"));
        assert_eq!(v["stopped"], json!(true), "{v}");
        assert_eq!(v["stale_pid"], json!(out.child_pid), "{v}");
        assert_eq!(v["via"], json!("shutdown"), "{v}");
        assert!(
            !out.alive,
            "Ok なのに daemon（子 {}）が生きている",
            out.child_pid
        );
        assert!(!out.port_kept, "止めた後も到達先の記録が残っている");
        assert!(
            out.status_after.get("pidless_listener").is_none(),
            "止めた後も status が待ち受けを言う: {}",
            out.status_after
        );
    }

    /// 管理トークンが合わない相手（別の data dir の daemon・トークンが古い）は止めない。
    /// 「起動していない」とも言わず、相手を確かめる手順を返して state を残す（#2455）
    #[test]
    fn 管理トークンが合わない待ち受けはpidファイルが無くても止めない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(管理トークンが合わない待ち受けはpidファイルが無くても止めない)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let out = stale_stop_against(
            "stale-badtoken",
            |pid| FakeListenerKind::Daemon {
                token: "t-real",
                pid,
            },
            Some("t-other\n"),
        );
        assert!(out.alive, "管理トークンの合わない相手の pid が止められた");
        assert!(out.port_kept, "止めていないのに到達先の記録を消した");
        let err = out
            .result
            .expect_err("管理トークンの合わない相手を止めたことにした");
        assert!(err.contains("管理トークンが合わない"), "{err}");
        assert!(
            !err.contains("起動していない"),
            "待ち受けが応答しているのに「起動していない」と言った: {err}"
        );
        assert!(
            err.contains(inspect_step()),
            "相手を確かめる手順が返る: {err}"
        );
        assert!(
            out.status_after["pidless_listener"].is_string(),
            "止められなかった待ち受けを status が言わない: {}",
            out.status_after
        );
    }

    /// 管理トークンが無いときも止めず、理由と手順を返す（#2455）
    #[test]
    fn 管理トークンが無ければpidファイルの無い待ち受けを止めない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(管理トークンが無ければpidファイルの無い待ち受けを止めない)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let out = stale_stop_against(
            "stale-notoken",
            |pid| FakeListenerKind::Daemon {
                token: "t-real",
                pid,
            },
            None,
        );
        assert!(out.alive, "管理トークンが無いのに相手の pid が止められた");
        assert!(out.port_kept, "止めていないのに到達先の記録を消した");
        let err = out
            .result
            .expect_err("管理トークンが無いのに止めたことにした");
        assert!(err.contains("管理トークンも無い"), "{err}");
        assert!(
            err.contains(inspect_step()),
            "相手を確かめる手順が返る: {err}"
        );
        assert!(err.contains("tako remote start"), "復旧の手順が返る: {err}");
    }

    /// **#1401 の回帰**: 記録済みポートを再利用した無関係なサーバーが pid を名乗っても撃たない。
    /// 停止要求を受け付けた印が無い = tako の daemon と確かめられない（#2455 で pid の
    /// 手掛かりを health から停止要求の応答へ移した後も同じ約束）
    #[test]
    fn daemon_stop_implはstale経路でも正体不明のpidをkillしない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(daemon_stop_implはstale経路でも正体不明のpidをkillしない)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let out = stale_stop_against(
            "stale-foreign",
            |pid| FakeListenerKind::Foreign { pid },
            Some("t-stale\n"),
        );
        assert!(
            out.alive,
            "stale 経路が無関係なサーバーの名乗った PID を撃った（#1401）"
        );
        assert!(out.port_kept, "止めていないのに到達先の記録を消した");
        let err = out.result.expect_err("撃たずに中止する = Err");
        assert!(err.contains("受け付けた印が無い"), "{err}");
        assert!(
            err.contains(inspect_step()),
            "相手を確かめる手順が返る: {err}"
        );
    }

    /// `ps` の出力が**空**のときは「確認できない」= kill しない（#1401 の受け入れ条件 3）。
    ///
    /// #329 で `ps` の**起動失敗**は false へ倒したが、起動できて出力が空のときは
    /// `!cmd.is_empty() && !is_tako_remote` の形のせいで**検証を通していた**。
    /// 生きたプロセスで空出力を作れないので、判定の純関数でこの向きを固定する。
    ///
    /// #1616 でこの規則は Windows のコマンドライン（`procinfo::command_line`）とも
    /// 共有になったので、**両 OS で回す**（入力の形が違うだけで規則は 1 つ）
    #[test]
    fn ps出力が空なら確認できない扱いになる() {
        assert!(
            !command_line_is_tako_remote_serve(""),
            "空の出力は確認できない = kill しない"
        );
        assert!(
            !command_line_is_tako_remote_serve("   \n"),
            "空白だけの出力も確認できない"
        );
        assert!(
            !command_line_is_tako_remote_serve("/bin/sleep 60"),
            "無関係なプロセスは false"
        );
        assert!(
            !command_line_is_tako_remote_serve("/usr/local/bin/tako master"),
            "tako でも remote serve でなければ false"
        );
        assert!(
            command_line_is_tako_remote_serve(
                "/Applications/tako.app/Contents/MacOS/tako remote serve"
            ),
            "配布バイナリの daemon は true"
        );
        assert!(
            command_line_is_tako_remote_serve("target/debug/tako remote serve"),
            "dev ビルドの daemon も true"
        );
        // Windows の `NtQueryInformationProcess` はプログラムパスを引用符で括った
        // 1 本の文字列を返す（#1616）
        assert!(
            command_line_is_tako_remote_serve("\"C:\\Program Files\\tako\\tako.exe\" remote serve"),
            "Windows の daemon のコマンドラインも true"
        );
        assert!(
            !command_line_is_tako_remote_serve("\"C:\\Windows\\System32\\notepad.exe\""),
            "pid を再利用した無関係なプロセスは false"
        );
    }

    // --- #1599: 停止の段（正規経路と stale 経路の 1 実装）---

    /// 停止の段を差し替えて固定する偽の手立て（#1599）。呼ばれた順を記録する。
    /// `graceful` を `false` にすると **Windows の段取り**（穏当な要求がそのまま強制終了）になる
    #[derive(Default)]
    struct FakeStopMeans {
        graceful: bool,
        /// daemon が畳む要求を受け付けるか
        shutdown_ok: bool,
        /// この番号（0 始まり）以降の待ちで「終わった」と答える。`None` は終わらない
        ends_on_wait: Option<usize>,
        /// 終了要求を出せないときの理由（権限が無い等）
        terminate_err: Option<&'static str>,
        /// 要求を出せなかったあとの確かめで「もう終わっていた」と答えるか
        terminated_after_err: bool,
        calls: std::cell::RefCell<Vec<String>>,
    }

    impl FakeStopMeans {
        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl StopMeans for FakeStopMeans {
        fn graceful_terminate(&self) -> bool {
            self.graceful
        }

        fn ask_shutdown(&self, _pid: u32) -> Result<(), crate::remote_refusal::ShutdownReject> {
            self.calls.borrow_mut().push("shutdown".into());
            if self.shutdown_ok {
                Ok(())
            } else {
                // 古い daemon（404）
                Err(crate::remote_refusal::ShutdownReject::NoShutdownRoute)
            }
        }

        fn terminate(&self, _pid: u32, force: bool) -> Result<(), String> {
            self.calls
                .borrow_mut()
                .push(format!("terminate(force={force})"));
            match self.terminate_err {
                Some(e) => Err(e.to_string()),
                None => Ok(()),
            }
        }

        fn wait(&self, _pid: u32) -> TerminationWait {
            let n = self.calls.borrow().iter().filter(|c| *c == "wait").count();
            self.calls.borrow_mut().push("wait".into());
            let ended = self.ends_on_wait.is_some_and(|k| n >= k);
            TerminationWait {
                via: ended.then_some(crate::platform::process::TerminatedVia::Gone),
                polls: 0,
            }
        }

        fn terminated(&self, _pid: u32) -> bool {
            self.calls.borrow_mut().push("terminated".into());
            self.terminated_after_err
        }
    }

    /// 段 1: まず daemon 自身に畳ませる（OS を問わない穏当な停止）。畳めば終了要求は出さない
    #[test]
    fn 停止の芯はまずdaemon自身に畳ませる() {
        for graceful in [true, false] {
            let m = FakeStopMeans {
                graceful,
                shutdown_ok: true,
                ends_on_wait: Some(0),
                ..Default::default()
            };
            assert_eq!(
                stop_verified_daemon(42, StopMode::Graceful, &m),
                Ok(StoppedBy::Shutdown)
            );
            assert_eq!(m.calls(), ["shutdown", "wait"], "graceful={graceful}");
        }
    }

    /// 段 2: 畳む道が無い（古い daemon・トークンが無い）か、畳むと答えても終わらなければ
    /// 境界の終了要求へ進む
    #[test]
    fn 畳めなければ境界の終了要求へ進む() {
        let refused = FakeStopMeans {
            graceful: true,
            ends_on_wait: Some(0),
            ..Default::default()
        };
        assert_eq!(
            stop_verified_daemon(42, StopMode::Graceful, &refused),
            Ok(StoppedBy::Terminate)
        );
        assert_eq!(
            refused.calls(),
            ["shutdown", "terminate(force=false)", "wait"]
        );

        let slow = FakeStopMeans {
            graceful: true,
            shutdown_ok: true,
            ends_on_wait: Some(1),
            ..Default::default()
        };
        assert_eq!(
            stop_verified_daemon(42, StopMode::Graceful, &slow),
            Ok(StoppedBy::Terminate)
        );
        assert_eq!(
            slow.calls(),
            ["shutdown", "wait", "terminate(force=false)", "wait"]
        );
    }

    /// 通常の stop は強制へ上げない（従来の約束）。止まらなければ `--force` を案内して Err
    #[test]
    fn 通常のstopは強制へ上げずに止まらなければerrを返す() {
        let m = FakeStopMeans {
            graceful: true,
            ..Default::default()
        };
        let err = stop_verified_daemon(42, StopMode::Graceful, &m)
            .expect_err("止まっていない")
            .into_ja();
        assert!(err.contains("--force"), "{err}");
        assert!(
            !m.calls().contains(&"terminate(force=true)".to_string()),
            "通常 stop が強制終了まで上げた: {:?}",
            m.calls()
        );
    }

    /// stale 経路は強制まで上げ、**それでも止まらなければ Err**（#1599 の嘘の成功を作らない）。
    /// 畳む要求は呼び出し側が済ませている（#2455）ので、ここでは 2 度目を送らない
    #[test]
    fn stale経路は強制まで上げて止まらなければerrを返す() {
        let stuck = FakeStopMeans {
            graceful: true,
            shutdown_ok: true,
            ..Default::default()
        };
        let err = stop_verified_daemon(42, StopMode::Escalate, &stuck)
            .expect_err("止まっていない")
            .into_ja();
        assert!(err.contains("state ファイルは残してあります"), "{err}");
        assert_eq!(
            stuck.calls(),
            [
                "terminate(force=false)",
                "wait",
                "terminate(force=true)",
                "wait"
            ]
        );
        let escalated = FakeStopMeans {
            graceful: true,
            shutdown_ok: true,
            ends_on_wait: Some(1),
            ..Default::default()
        };
        assert_eq!(
            stop_verified_daemon(42, StopMode::Escalate, &escalated),
            Ok(StoppedBy::ForceTerminate)
        );
        assert_eq!(
            escalated.calls(),
            [
                "terminate(force=false)",
                "wait",
                "terminate(force=true)",
                "wait"
            ]
        );
    }

    /// 終わらない相手を確かめる前の待ち受けの片付け用: 何も待ち受けていないループバックの到達先
    fn closed_loopback_endpoint() -> local_endpoint::Endpoint {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        local_endpoint::Endpoint::Loopback(port)
    }

    /// stale 経路の段（#2455）: 停止要求を受け付けた daemon は自分で畳む。終わるのを待つだけで
    /// 何も撃たない（正体確認も終了要求も呼ばない）
    #[test]
    fn stale経路は畳み終えたdaemonへ何も撃たない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(stale経路は畳み終えたdaemonへ何も撃たない) {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 成功の経路は state を掃除するので、本番の state を指さない置き場へ差し替える
        let dir = std::env::temp_dir().join(format!("tako-test-2455-done-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        std::env::set_var("TAKO_TAILSCALE_BIN", "/nonexistent/tako-test-tailscale");
        let m = FakeStopMeans {
            graceful: true,
            ends_on_wait: Some(0),
            ..Default::default()
        };
        let result = kill_stale_daemon(42, &closed_loopback_endpoint(), &m);
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        std::env::remove_var("TAKO_TAILSCALE_BIN");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(result, Ok(StoppedBy::Shutdown));
        assert_eq!(m.calls(), ["wait"], "畳み終えた daemon へ何かを撃った");
    }

    /// stale 経路の段（#1401 / #2455）: 停止要求を受け付けたと答えたのに予算内に終わらない相手は、
    /// 正体を確かめられなければ撃たない（無関係なプロセスの pid・停止操作をしている自分自身の pid）
    #[test]
    fn stale経路は畳み終えない相手の正体を確かめられなければ撃たない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(stale経路は畳み終えない相手の正体を確かめられなければ撃たない)
        {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 誤って成功の経路へ進んでも本番の state を消さない置き場へ差し替える
        let dir = std::env::temp_dir().join(format!("tako-test-2455-stuck-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        std::env::set_var("TAKO_TAILSCALE_BIN", "/nonexistent/tako-test-tailscale");
        let mut child = spawn_disposable_sleep();
        let endpoint = closed_loopback_endpoint();
        let mut outcomes = Vec::new();
        for pid in [child.id(), std::process::id()] {
            let m = FakeStopMeans {
                graceful: true,
                ..Default::default()
            };
            outcomes.push((pid, kill_stale_daemon(pid, &endpoint, &m), m.calls()));
        }
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        std::env::remove_var("TAKO_TAILSCALE_BIN");
        // 観測してから片付ける（順序を逆にすると検出力が消える）
        let alive = !has_terminated(child.id());
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(alive, "正体を確かめられない pid が撃たれた（#1401）");
        for (pid, result, calls) in outcomes {
            let err = result
                .expect_err("確かめられない相手を止めたことにした")
                .into_ja();
            assert!(err.contains("確認できません"), "pid {pid}: {err}");
            assert_eq!(calls, ["wait", "terminated"], "pid {pid}: 撃つ段へ進んだ");
        }
    }

    /// **Windows の段取り**: 穏当な要求がそのまま `TerminateProcess` なので、その後に
    /// 強制へ上げる先が無い。止まらなければ Err で、`--force` も案内しない（同じ操作になる）
    #[test]
    fn 穏当な要求が強制終了と同じosでは上げずにerrを返す() {
        for mode in [StopMode::Graceful, StopMode::Escalate] {
            let m = FakeStopMeans {
                graceful: false,
                ..Default::default()
            };
            let err = stop_verified_daemon(42, mode, &m)
                .expect_err("止まっていない")
                .into_ja();
            assert!(!err.contains("--force"), "{mode:?}: {err}");
            assert!(
                err.contains("state ファイルは残してあります"),
                "{mode:?}: {err}"
            );
            // stale 経路は畳む要求を呼び出し側で済ませている（#2455）
            let expected: &[&str] = if mode == StopMode::Graceful {
                &["shutdown", "terminate(force=false)", "wait"]
            } else {
                &["terminate(force=false)", "wait"]
            };
            assert_eq!(m.calls(), expected, "{mode:?}");
        }
    }

    /// `--force` は畳ませずにいきなり強制終了する
    #[test]
    fn forceは畳ませずに強制終了する() {
        let m = FakeStopMeans {
            graceful: true,
            shutdown_ok: true,
            ends_on_wait: Some(0),
            ..Default::default()
        };
        assert_eq!(
            stop_verified_daemon(42, StopMode::Force, &m),
            Ok(StoppedBy::ForceTerminate)
        );
        assert_eq!(m.calls(), ["terminate(force=true)", "wait"]);
    }

    /// エッジケース「権限の無い pid」: 撃てない相手は**止めたことにしない**（全モード・両 OS の段取り）。
    /// 境界の理由をそのまま返す
    #[test]
    fn 撃てない相手は止めたことにしない() {
        for graceful in [true, false] {
            for mode in [StopMode::Graceful, StopMode::Force, StopMode::Escalate] {
                let m = FakeStopMeans {
                    graceful,
                    terminate_err: Some("PID 42 への signal 送信に失敗（errno: EPERM）"),
                    ..Default::default()
                };
                let err = stop_verified_daemon(42, mode, &m)
                    .expect_err("撃てなかったのに止めたことにした")
                    .into_ja();
                assert!(err.contains("EPERM"), "{mode:?}: 境界の理由を返す: {err}");
                assert!(
                    !m.calls().iter().any(|c| c == "wait"),
                    "{mode:?}: 撃てていないのに終了を待った: {:?}",
                    m.calls()
                );
            }
        }
    }

    /// エッジケース「既に終わった pid」: 確かめてから撃つまでに終わっていたら、
    /// 要求が失敗しても止まった扱い（state を残して「止まらない」と言わない）
    #[test]
    fn 撃つ前に終わっていた相手は止まった扱いになる() {
        let m = FakeStopMeans {
            graceful: true,
            terminate_err: Some("PID 42 への signal 送信に失敗（errno: ESRCH）"),
            terminated_after_err: true,
            ..Default::default()
        };
        assert_eq!(
            stop_verified_daemon(42, StopMode::Escalate, &m),
            Ok(StoppedBy::Terminate)
        );
    }

    /// 停止の手立てから「畳ませる」だけを外したもの（daemon が居ない実プロセスのテスト用）
    struct TerminateOnlyMeans;

    impl StopMeans for TerminateOnlyMeans {
        fn graceful_terminate(&self) -> bool {
            LiveStopMeans.graceful_terminate()
        }

        fn ask_shutdown(&self, _pid: u32) -> Result<(), crate::remote_refusal::ShutdownReject> {
            // テスト: 畳む相手の daemon は居ない
            Err(crate::remote_refusal::ShutdownReject::NoListenerRecord)
        }

        fn terminate(&self, pid: u32, force: bool) -> Result<(), String> {
            LiveStopMeans.terminate(pid, force)
        }

        fn wait(&self, pid: u32) -> TerminationWait {
            LiveStopMeans.wait(pid)
        }

        fn terminated(&self, pid: u32) -> bool {
            LiveStopMeans.terminated(pid)
        }
    }

    /// 受け入れ条件 2: 停止の芯が**本番の境界**で、自分で起こした子を実際に止める（両 OS）。
    ///
    /// Windows では `TerminateProcess` の腕と、`has_terminated`（終了コード）での終了待ちを
    /// 通る。#1599 以前は境界が常に Err だったので、どのモードでもここで落ちる
    #[test]
    fn 停止の芯は本番の境界で自分の子を実際に止める() {
        for mode in [StopMode::Graceful, StopMode::Force, StopMode::Escalate] {
            let mut child = spawn_disposable_sleep();
            let pid = child.id();
            let result = stop_verified_daemon(pid, mode, &TerminateOnlyMeans);
            // 観測してから片付ける（順序を逆にすると検出力が消える）
            let stopped = has_terminated(pid);
            let _ = child.kill();
            let _ = child.wait();
            let by =
                result.unwrap_or_else(|e| panic!("{mode:?}: 自分の子 {pid} を止められない: {e}"));
            assert!(stopped, "{mode:?}: Ok なのに子 {pid} が生きている");
            let expected = if mode == StopMode::Force {
                StoppedBy::ForceTerminate
            } else {
                StoppedBy::Terminate
            };
            assert_eq!(by, expected, "{mode:?}");
        }
    }

    /// shutdown の応答の読み方（純関数）: 受け付けた印と pid の一致を両方見る
    #[test]
    fn shutdown_acceptedは印とpidの一致を両方見る() {
        let ok =
            |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{body}");
        assert_eq!(
            shutdown_accepted(&ok(r#"{"shutting_down":true,"pid":42}"#), 42),
            Ok(())
        );
        let other = shutdown_accepted(&ok(r#"{"shutting_down":true,"pid":7}"#), 42)
            .expect_err("別の pid の daemon を確かめた相手と取り違えた")
            .text_in(tako_core::i18n::Lang::Ja);
        assert!(other.contains("別の daemon"), "{other}");
        // 何にでも 200 を返す相手（health の形）を「畳んだ」と読まない
        assert!(shutdown_accepted(&ok(r#"{"status":"ok","pid":42}"#), 42).is_err());
        // 古い daemon（この道を持たない）は 404
        let old = "HTTP/1.1 404 Not Found\r\n\r\n{\"error\":\"x\"}";
        assert!(shutdown_accepted(old, 42).is_err());
        assert!(shutdown_accepted("壊れた応答", 42).is_err());
    }

    /// stale 経路の手掛かり（#2455）: 受け付けた daemon の pid を読む。受け付けた印と pid の
    /// 両方が揃わなければ Err で、断られた理由（管理トークン / 受け口が無い）を言い分ける
    #[test]
    fn shutdown_acceptor_pidは受け付けた印とpidを読む() {
        let resp = |status: &str, body: &str| {
            format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\r\n{body}")
        };
        assert_eq!(
            shutdown_acceptor_pid(&resp("200 OK", r#"{"shutting_down":true,"pid":42}"#)),
            Ok(42)
        );
        let denied = shutdown_acceptor_pid(&resp("401 Unauthorized", r#"{"error":"x"}"#))
            .expect_err("管理トークンを断った相手を受け付けたと読んだ")
            .text_in(tako_core::i18n::Lang::Ja);
        assert!(denied.contains("管理トークンが合わない"), "{denied}");
        let old = shutdown_acceptor_pid(&resp("404 Not Found", r#"{"error":"x"}"#))
            .expect_err("受け口の無い相手を受け付けたと読んだ")
            .text_in(tako_core::i18n::Lang::Ja);
        assert!(old.contains("受け口が無い"), "{old}");
        // 何にでも 200 を返す相手（health の形）を「受け付けた」と読まない
        let foreign = shutdown_acceptor_pid(&resp("200 OK", r#"{"status":"ok","pid":42}"#))
            .expect_err("health の形を受け付けたと読んだ")
            .text_in(tako_core::i18n::Lang::Ja);
        assert!(foreign.contains("受け付けた印が無い"), "{foreign}");
        for body in [
            r#"{"shutting_down":true}"#,
            r#"{"shutting_down":true,"pid":0}"#,
            r#"{"shutting_down":true,"pid":4294967296}"#,
        ] {
            assert!(
                shutdown_acceptor_pid(&resp("200 OK", body)).is_err(),
                "撃つ相手にならない pid を読んだ: {body}"
            );
        }
        assert!(shutdown_acceptor_pid("壊れた応答").is_err());
    }

    /// admin API の shutdown（#1599）を**実際の HTTP 経路**で: 管理トークンがあるときだけ旗を
    /// 立て、自分の pid を返す。serve 経由（XFF）とトークン無しは 401 で旗を立てない。
    /// state ファイルにも env にも依らない（到達先とトークンを直に渡す）
    #[test]
    fn admin_apiのshutdownは管理トークンでだけ旗を立ててpidを返す() {
        let dir = std::env::temp_dir().join(format!(
            "tako-1599-shutdown-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("一時ディレクトリ");
        let registry = DeviceRegistry::open(&dir).expect("レジストリ");
        let (server, endpoint) =
            local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("bind");
        let shutdown = Arc::new(AtomicBool::new(false));
        let ctx = Arc::new(DaemonCtx {
            registry: Mutex::new(registry),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-1599".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: endpoint.clone(),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: shutdown.clone(),
        });
        let app_conn = Arc::new(RwLock::new(AppConnection::new()));
        let pane_mapping = Arc::new(RwLock::new(PaneMapping::new()));
        let broadcasters = new_broadcaster_map();
        let handle = std::thread::spawn(move || {
            for _ in 0..4 {
                match server.recv_timeout(std::time::Duration::from_secs(5)) {
                    Ok(Some(req)) => {
                        handle_request_v2(req, &ctx, &app_conn, &pane_mapping, &broadcasters)
                    }
                    _ => break,
                }
            }
        });
        let status_of = |raw: &str| -> u16 {
            let resp = local_endpoint::request_raw(
                &endpoint,
                raw,
                Some(std::time::Duration::from_secs(5)),
            )
            .expect("応答");
            resp.lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse().ok())
                .expect("ステータス行")
        };

        // ① 管理トークンが無い → 401・旗は立たない
        assert_eq!(
            status_of(&format!(
                "POST {ADMIN_SHUTDOWN_PATH} HTTP/1.1\r\nHost: localhost\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            )),
            401
        );
        assert!(
            !shutdown.load(Ordering::Relaxed),
            "トークン無しで旗が立った"
        );
        // ② serve 経由（XFF）はトークンが正しくても 401（スマホからは止められない）
        assert_eq!(
            status_of(&format!(
                "POST {ADMIN_SHUTDOWN_PATH} HTTP/1.1\r\nHost: localhost\r\n\
                 X-Tako-Admin: test-admin-token\r\nX-Forwarded-For: 100.64.0.9\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            )),
            401
        );
        assert!(!shutdown.load(Ordering::Relaxed), "serve 経由で旗が立った");
        // ③ 停止側の送り手: 確かめた pid の daemon が受け付けたら Ok・旗が立つ
        let me = std::process::id();
        assert_eq!(
            send_admin_shutdown(&endpoint, "test-admin-token", me),
            Ok(())
        );
        assert!(
            shutdown.load(Ordering::Relaxed),
            "受け付けたのに旗が立っていない"
        );
        // ④ 別の pid を確かめていた送り手は Err（境界の終了要求へ進む）
        let err = send_admin_shutdown(&endpoint, "test-admin-token", me.wrapping_add(1))
            .expect_err("別の daemon の受け付けを確かめた pid の停止と取り違えた")
            .text_in(tako_core::i18n::Lang::Ja);
        assert!(err.contains("別の daemon"), "{err}");

        handle.join().expect("サーバースレッド");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// audit.log から `event` の行を順に読む（#2533）
    fn audit_events(dir: &std::path::Path, event: &str) -> Vec<Value> {
        std::fs::read_to_string(crate::remote_auth::audit_log_path(dir))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["event"] == json!(event))
            .collect()
    }

    /// #2533: 停止の受け口が、頼んできた相手を**接続元から**引いて `daemon_shutdown_requested` へ
    /// 残す（#2533 以前は畳む daemon 自身の pid しか無かった）。このテストのプロセス自身が
    /// 接続元なので、pid・実行ファイル・祖先は自分のものになる。経路の名乗りは既知の値だけ写し、
    /// 名乗らない旧い呼び手・知らない値は `null`。管理トークンは載らない。
    /// state ファイルにも env にも依らない（到達先とトークンを直に渡す）
    #[test]
    fn 停止の受け口は頼んだ相手を接続元から引いて残す() {
        let dir = std::env::temp_dir().join(format!(
            "tako-2533-requester-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("一時ディレクトリ");
        let registry = DeviceRegistry::open(&dir).expect("レジストリ");
        let (server, endpoint) =
            local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("bind");
        let ctx = Arc::new(DaemonCtx {
            registry: Mutex::new(registry),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-2533".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: endpoint.clone(),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        });
        let app_conn = Arc::new(RwLock::new(AppConnection::new()));
        let pane_mapping = Arc::new(RwLock::new(PaneMapping::new()));
        let broadcasters = new_broadcaster_map();
        let handle = std::thread::spawn(move || {
            for _ in 0..3 {
                match server.recv_timeout(std::time::Duration::from_secs(5)) {
                    Ok(Some(req)) => {
                        handle_request_v2(req, &ctx, &app_conn, &pane_mapping, &broadcasters)
                    }
                    _ => break,
                }
            }
        });
        let me = std::process::id();
        // ① 経路を名乗る停止（#2533 以後の送り手 = 本物の `post_admin_shutdown`）
        assert_eq!(
            with_origin(RequestOrigin::Panel, || send_admin_shutdown(
                &endpoint,
                "test-admin-token",
                me
            )),
            Ok(())
        );
        // ② 名乗らない旧い送り手（ヘッダなし）③ 知らない値を名乗る送り手
        for extra in ["", "X-Tako-Requester-Via: evil\"}{\r\n"] {
            let raw = format!(
                "POST {ADMIN_SHUTDOWN_PATH} HTTP/1.1\r\nHost: localhost\r\n\
                 X-Tako-Admin: test-admin-token\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let resp = local_endpoint::request_raw(
                &endpoint,
                &raw,
                Some(std::time::Duration::from_secs(5)),
            )
            .expect("応答");
            assert_eq!(shutdown_acceptor_pid(&resp), Ok(me), "{resp}");
        }
        handle.join().expect("サーバースレッド");

        let rows = audit_events(&dir, "daemon_shutdown_requested");
        assert_eq!(rows.len(), 3, "{rows:#?}");
        let vias: Vec<Value> = rows.iter().map(|r| r["requester"]["via"].clone()).collect();
        assert_eq!(vias, vec![json!("panel"), Value::Null, Value::Null]);
        // 接続元を OS から引ける OS（#841 の `loopback_tcp_peer`）では、頼んだのは自分
        #[cfg(any(target_os = "macos", windows))]
        {
            // 比べるのは名前（パスの表記は OS の API ごとに揺れる: /private の付け方・verbatim）
            let name_of = |p: &std::path::Path| p.file_name().map(|n| n.to_owned());
            let exe = std::env::current_exe().expect("自分の実行ファイル");
            for row in &rows {
                let who = &row["requester"];
                assert_eq!(who["pid"], json!(me), "{row}");
                assert_eq!(
                    who["exe"]
                        .as_str()
                        .and_then(|p| name_of(std::path::Path::new(p))),
                    name_of(&exe),
                    "{row}"
                );
                let ancestry = who["ancestry"].as_array().expect("祖先が配列でない");
                assert!(!ancestry.is_empty(), "祖先が空: {row}");
            }
        }
        let raw = std::fs::read_to_string(crate::remote_auth::audit_log_path(&dir)).unwrap();
        assert!(
            !raw.contains("test-admin-token"),
            "管理トークンが記録された"
        );
        assert!(!raw.contains("evil"), "知らない名乗りがそのまま記録された");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #2533: 頼む側（`daemon_stop` / `spawn_daemon` の入口）は、動く前に自分のことを 1 行残す。
    /// 経路（`with_origin`）・ペイン番号・祖先が載り、名乗らなければ `unspecified`。
    /// 止める相手が居なくても「頼んだ」ことは残る（10/30 の入れ替えはこの行が無くて追えなかった）
    #[test]
    fn 頼んだ側は経路とペインと祖先を残す() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(頼んだ側は経路とペインと祖先を残す) {
            return;
        }
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tako-2533-req-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("一時ディレクトリ");
        std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
        std::env::set_var("TAKO_PANE_ID", "4242");

        // daemon は居ない（PID ファイルも無い）= 止められないが、頼んだことは残る
        assert!(with_origin(RequestOrigin::Cli, daemon_stop).is_err());
        // 名乗らない呼び手
        audit_daemon_request("daemon_start_requested", "start", None);

        let stops = audit_events(&dir, "daemon_stop_requested");
        assert_eq!(stops.len(), 1, "{stops:#?}");
        let row = &stops[0];
        assert_eq!(row["via"], json!("cli"));
        assert_eq!(row["op"], json!("stop"));
        assert_eq!(row["pane"], json!(4242));
        assert_eq!(row["target_pid"], Value::Null);
        assert_eq!(row["pid"], json!(std::process::id()));
        #[cfg(any(target_os = "macos", windows))]
        assert!(
            row["ancestry"].as_array().is_some_and(|a| !a.is_empty()),
            "祖先が空: {row}"
        );
        let starts = audit_events(&dir, "daemon_start_requested");
        assert_eq!(starts.len(), 1, "{starts:#?}");
        assert_eq!(starts[0]["via"], json!(ORIGIN_UNSPECIFIED));

        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        std::env::remove_var("TAKO_PANE_ID");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #2533: 経路の名乗りは抜けると元へ戻る（入れ子・panic でも）。名乗りの読み取りは既知の値だけ
    #[test]
    fn 経路の名乗りは抜けると元へ戻り既知の値だけを写す() {
        assert_eq!(current_origin_str(), ORIGIN_UNSPECIFIED);
        with_origin(RequestOrigin::Autostart, || {
            assert_eq!(current_origin_str(), "autostart");
            with_origin(RequestOrigin::Panel, || {
                assert_eq!(current_origin_str(), "panel")
            });
            assert_eq!(current_origin_str(), "autostart");
        });
        assert_eq!(current_origin_str(), ORIGIN_UNSPECIFIED);
        let caught = std::panic::catch_unwind(|| {
            with_origin(RequestOrigin::Dispatch, || {
                panic!("#2533 の注入: 名乗りの途中で落ちる")
            })
        });
        assert!(caught.is_err());
        assert_eq!(
            current_origin_str(),
            ORIGIN_UNSPECIFIED,
            "panic で名乗りが残った"
        );

        for (raw, want) in [
            ("cli", Some("cli")),
            (" dispatch ", Some("dispatch")),
            ("panel", Some("panel")),
            ("autostart", Some("autostart")),
            ("unspecified", Some("unspecified")),
            ("CLI", None),
            ("evil\"}{", None),
            ("", None),
        ] {
            assert_eq!(origin_label(raw), want, "{raw:?}");
        }
    }

    /// **#2455 の前提を実際の受け口で固定する**: PID ファイルが無いときの手掛かりは
    /// `/api/health` からは取れない（ローカル直結は 401）が、管理トークンの停止要求なら
    /// daemon 自身が pid を答える。トークンが合わない・無いときは旗を立てずに断る。
    /// state ファイルにも env にも依らない（到達先とトークンのファイルを直に渡す）
    #[test]
    fn pidファイルが無いときの手掛かりは管理トークンの停止要求から取る() {
        let dir = std::env::temp_dir().join(format!(
            "tako-2455-pidless-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("一時ディレクトリ");
        let registry = DeviceRegistry::open(&dir).expect("レジストリ");
        let (server, endpoint) =
            local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("bind");
        let shutdown = Arc::new(AtomicBool::new(false));
        let ctx = Arc::new(DaemonCtx {
            registry: Mutex::new(registry),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-2455".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: endpoint.clone(),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: shutdown.clone(),
        });
        let app_conn = Arc::new(RwLock::new(AppConnection::new()));
        let pane_mapping = Arc::new(RwLock::new(PaneMapping::new()));
        let broadcasters = new_broadcaster_map();
        let handle = std::thread::spawn(move || {
            for _ in 0..3 {
                match server.recv_timeout(std::time::Duration::from_secs(5)) {
                    Ok(Some(req)) => {
                        handle_request_v2(req, &ctx, &app_conn, &pane_mapping, &broadcasters)
                    }
                    _ => break,
                }
            }
        });

        // ① health はローカル直結に 401 で pid を返さない（#2455 の原因）
        let health = local_endpoint::request_raw(
            &endpoint,
            "GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
            Some(std::time::Duration::from_secs(5)),
        )
        .expect("health の応答");
        assert!(
            health.starts_with("HTTP/1.1 401"),
            "health がローカル直結に答えた: {health}"
        );
        assert!(
            !health.contains("\"pid\""),
            "health が pid を返した: {health}"
        );

        // ② 管理トークンが合わない → 断る・旗は立たない
        let wrong = dir.join("wrong.token");
        std::fs::write(&wrong, "not-the-admin-token\n").expect("トークンを書く");
        let err = ask_pidless_shutdown(&endpoint, &wrong)
            .expect_err("合わないトークンで止めた")
            .into_ja();
        assert!(err.contains("管理トークンが合わない"), "{err}");
        assert!(
            !shutdown.load(Ordering::Relaxed),
            "合わないトークンで旗が立った"
        );
        // ③ 管理トークンが無い → 送らずに断る
        let err = ask_pidless_shutdown(&endpoint, &dir.join("missing.token"))
            .expect_err("トークンが無いのに止めた")
            .into_ja();
        assert!(err.contains("管理トークンも無い"), "{err}");
        assert!(
            !shutdown.load(Ordering::Relaxed),
            "トークンが無いのに旗が立った"
        );
        // ④ 管理トークンが合う → daemon が受け付けて自分の pid を答える
        let good = dir.join("good.token");
        std::fs::write(&good, "test-admin-token\n").expect("トークンを書く");
        assert_eq!(
            ask_pidless_shutdown(&endpoint, &good),
            Ok(std::process::id())
        );
        assert!(
            shutdown.load(Ordering::Relaxed),
            "受け付けたのに旗が立っていない"
        );

        handle.join().expect("サーバースレッド");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_etimeは経過時間を秒に変換する() {
        assert_eq!(parse_etime("03:42"), Some(222));
        assert_eq!(parse_etime("01:03:42"), Some(3822));
        assert_eq!(parse_etime("2-01:03:42"), Some(2 * 86400 + 3822));
        assert_eq!(parse_etime("00:05"), Some(5));
        assert_eq!(parse_etime("bad"), None);
    }

    // --- upload API テスト (#285) ---

    #[test]
    fn extract_multipart_boundaryはboundaryを抽出する() {
        assert_eq!(
            extract_multipart_boundary("multipart/form-data; boundary=----WebKitFormBoundary"),
            Some("----WebKitFormBoundary".to_string())
        );
        assert_eq!(
            extract_multipart_boundary("multipart/form-data; boundary=\"abc123\""),
            Some("abc123".to_string())
        );
        assert_eq!(extract_multipart_boundary("application/json"), None);
    }

    #[test]
    fn parse_multipartはfileとpaneを抽出する() {
        let boundary = "----boundary";
        let body = "------boundary\r\nContent-Disposition: form-data; name=\"pane\"\r\n\r\n42\r\n\
             ------boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"test.txt\"\r\n\
             Content-Type: text/plain\r\n\r\nhello world\r\n------boundary--\r\n";
        // 修正の前後（#3068 の A/B の両腕）で同じ答え
        for legacy in [false, true] {
            let (name, data, pane) = parse_multipart(body.as_bytes(), boundary, legacy).unwrap();
            assert_eq!(name, "test.txt");
            assert_eq!(data, b"hello world");
            assert_eq!(pane, "42");
        }
    }

    #[test]
    fn parse_multipartはファイルなしでエラーを返す() {
        let boundary = "----boundary";
        let body = "------boundary\r\nContent-Disposition: form-data; name=\"pane\"\r\n\r\n42\r\n------boundary--\r\n";
        for legacy in [false, true] {
            assert!(parse_multipart(body.as_bytes(), boundary, legacy).is_err());
        }
    }

    /// PWA と同じ形（`file` → `pane` の順。`api.js` の `FormData`）の本文
    fn pwa_multipart(boundary: &str, data: &[u8], pane: &str) -> Vec<u8> {
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(
            format!(
                "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"pane\"\r\n\r\n{pane}\r\n\
                 --{boundary}--\r\n"
            )
            .as_bytes(),
        );
        body
    }

    /// #3068 (c): 終わりの区切りが無い本文（途中で切れた添付）は断る。修正前は切れた位置次第で、
    /// 切れたファイルや別のペイン（`pane` の値の途中で切れた = `42` → `4`）を 200 で受けていた
    #[test]
    fn issue3068_multipartは終わりの区切りが無ければ断る() {
        let boundary = "----tako3068";
        let data: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
        let whole: Vec<u8> = pwa_multipart(boundary, &data, "42");
        let (_, got, pane) =
            parse_multipart(&whole, boundary, false).expect("ふつうの添付は受ける");
        assert_eq!((got.as_slice(), pane.as_str()), (data.as_slice(), "42"));
        let unterminated = crate::RemoteRefusal::UploadMultipartUnterminated.to_string();
        // `pane` の値の途中で切れた（`42` の `2` から後ろが届かない）
        let cut_in_pane = whole.len() - format!("2\r\n--{boundary}--\r\n").len();
        // ファイルの途中で切れた（次の区切りが無い）
        let cut_in_file = 200;
        for (label, cut) in [
            ("pane の値の途中", cut_in_pane),
            ("ファイルの途中", cut_in_file),
        ] {
            let truncated = &whole[..cut];
            assert_eq!(
                parse_multipart(truncated, boundary, false),
                Err(unterminated.clone()),
                "{label}で切れた本文は断る"
            );
        }
        // 修正前の形: pane の値の途中で切れた本文を別のペイン（4）へ受けていた
        let legacy =
            parse_multipart(&whole[..cut_in_pane], boundary, true).expect("修正前は受けた");
        assert_eq!(legacy.2, "4", "修正前は切れた pane の値（42 → 4）を受けた");
        // 修正前の形: ファイルの途中で切れた本文は pane が無いので「pane が要る」（見当違いの断り）
        assert_eq!(
            parse_multipart(&whole[..cut_in_file], boundary, true),
            Err(crate::RemoteRefusal::UploadPaneRequired.to_string())
        );
    }

    #[test]
    fn upload_roleはinteractが必要() {
        use tiny_http::Method;
        assert_eq!(
            required_role(&Method::Post, "/api/upload"),
            DeviceRole::Interact
        );
    }

    #[test]
    fn session_name_ofはtmuxターゲットからセッション名を取り出す() {
        // #428: dispatch の tmux_session に ":0.0" が残ると deliver 系の
        // `={session}:` 組み立てが `=session:0.0:` になり can't find pane で無音失敗する
        assert_eq!(session_name_of("tako-abc123:0.0"), "tako-abc123");
        assert_eq!(session_name_of("tako-abc123:"), "tako-abc123");
        assert_eq!(session_name_of("tako-abc123"), "tako-abc123");
    }

    #[test]
    fn pane_mappingは数値idをtmuxターゲットとセッション名に解決する() {
        let mut mapping = PaneMapping::new();
        mapping.update_from_list(&json!({
            "tabs": [{ "id": 1, "panes": [
                { "id": 42, "tmux_session": "tako-deadbeef" },
                { "id": 7, "tmux_session": "" },
            ]}]
        }));
        // 数値 PaneId → "session:0.0"（WS / screen 用）
        assert_eq!(
            mapping.resolve_tmux_target("42").as_deref(),
            Some("tako-deadbeef:0.0")
        );
        // dispatch 用にはセッション名へ分離できる（#428 回帰）
        let session = mapping
            .resolve_tmux_target("42")
            .map(|t| session_name_of(&t));
        assert_eq!(session.as_deref(), Some("tako-deadbeef"));
        // tmux_session が空のペインは解決不能（tmux フォールバック不可）
        assert_eq!(mapping.resolve_tmux_target("7"), None);
        // tmux ターゲット形式はそのまま通す
        assert_eq!(
            mapping.resolve_tmux_target("sess:0.1").as_deref(),
            Some("sess:0.1")
        );
    }

    /// #1627: 初期状態は**期限切れ**（初回は必ず取り直す）。
    ///
    /// 旧実装はこれを `Instant::now() - 999 秒` = 過去の時刻を作ることで表していたので、
    /// **ブートから 999 秒未満のマシンで panic した**（`Instant` の起点はブート）。
    /// `Option<Instant>` の `None` へ移したので、`is_none_or` が `is_some_and` へ
    /// 1 語ずれたらここが落ちる
    #[test]
    fn pane_mappingの初期状態は期限切れ() {
        let mut mapping = PaneMapping::new();
        assert!(
            mapping.is_stale(),
            "一度も更新していないマッピングは期限切れ扱い"
        );
        mapping.update_from_list(&json!({
            "tabs": [{ "id": 1, "panes": [{ "id": 42, "tmux_session": "tako-deadbeef" }]}]
        }));
        assert!(
            !mapping.is_stale(),
            "更新直後は期限内（TTL は {PANE_MAPPING_TTL:?}）"
        );
    }

    /// [`serve_binary_impl`] をこの OS の実行ファイル名と実ファイルで引く（#432 の検査の形）
    fn serve_binary_here(
        isolated: bool,
        current_exe: &std::path::Path,
        stable_exists: bool,
    ) -> Option<String> {
        serve_binary_impl(
            isolated,
            Some(current_exe),
            stable_exists,
            &crate::dispatch::tako_cli_file_name(),
            &|p| p.is_file(),
        )
    }

    #[test]
    fn serve_binary_implは通常モードで安定バイナリを優先する() {
        // #432: PATH 上の dev CLI から start しても .app 世代の serve を立てる
        let dev_cli = std::path::Path::new("/tmp/dev/target/release")
            .join(crate::dispatch::tako_cli_file_name());
        assert_eq!(
            serve_binary_here(false, &dev_cli, true).as_deref(),
            Some(crate::dispatch::STABLE_APP_BINARY)
        );
        // .app が無い環境では CLI 自身
        assert_eq!(
            serve_binary_here(false, &dev_cli, false),
            Some(dev_cli.display().to_string())
        );
    }

    #[test]
    fn serve_binary_implは検証モードで自世代バイナリを返す() {
        // #432: 隔離・検証時は /Applications に飛ばず検証対象の世代で serve を立てる
        let dev_cli = std::path::Path::new("/tmp/dev/target/release")
            .join(crate::dispatch::tako_cli_file_name());
        assert_eq!(
            serve_binary_here(true, &dev_cli, true),
            Some(dev_cli.display().to_string())
        );
        // GUI（tako-app）から: 同ディレクトリに実在する CLI（同世代）へ
        let dir = tako_core::test_residue::ScratchDir::new("tako-432-test");
        let sibling = dir.path().join(crate::dispatch::tako_cli_file_name());
        std::fs::write(&sibling, b"stub").unwrap();
        let gui = dir.path().join("tako-app");
        assert_eq!(
            serve_binary_here(true, &gui, true),
            Some(sibling.display().to_string())
        );
        // sibling が無ければ通常フロー（安定バイナリ）へ落ちる
        std::fs::remove_file(&sibling).unwrap();
        assert_eq!(
            serve_binary_here(true, &gui, true).as_deref(),
            Some(crate::dispatch::STABLE_APP_BINARY)
        );
    }

    /// #2772: Windows の CLI（`tako.exe`）でも隔離の腕が当たる。#2772 前は `"tako"` 決め打ちで
    /// 自分自身も同じ世代の兄弟も見つけられず、`resolve_tako_binary`（PATH が先）へ落ちて
    /// インストール済みの別の世代が daemon になりえた。OS を問わず両方の名前の形を検査する
    #[test]
    fn serve_binary_implはwindowsのtako_exeでも自世代を返す() {
        let dir = std::path::Path::new("/opt/tako-2772");
        for file_name in ["tako.exe", "tako"] {
            let cli = dir.join(file_name);
            let gui = dir.join(if file_name.ends_with(".exe") {
                "tako-app.exe"
            } else {
                "tako-app"
            });
            let only_cli = |p: &std::path::Path| p == cli;
            // CLI 自身から（隔離）: 自分自身
            assert_eq!(
                serve_binary_impl(true, Some(&cli), true, file_name, &only_cli),
                Some(cli.display().to_string()),
                "{file_name}: 隔離の CLI 自身を serve に使わない"
            );
            // GUI から（隔離）: 同じディレクトリの CLI（同じ世代）
            assert_eq!(
                serve_binary_impl(true, Some(&gui), true, file_name, &only_cli),
                Some(cli.display().to_string()),
                "{file_name}: 隔離の GUI の隣の CLI を serve に使わない"
            );
            // .app の無い環境（Windows の通常）: CLI 自身
            assert_eq!(
                serve_binary_impl(false, Some(&cli), false, file_name, &only_cli),
                Some(cli.display().to_string()),
                "{file_name}: .app の無い環境で CLI 自身を serve に使わない"
            );
            // GUI から（通常・.app 無し）は resolve_tako_binary へ委ねる（#432 のまま）
            assert_eq!(
                serve_binary_impl(false, Some(&gui), false, file_name, &only_cli),
                None
            );
        }
        // 名前の違う隣（Windows の CLI の名前で探して `tako` しか無い等）は拾わない
        let gui = dir.join("tako-app.exe");
        let only_bare = |p: &std::path::Path| p == dir.join("tako");
        assert_eq!(
            serve_binary_impl(true, Some(&gui), false, "tako.exe", &only_bare),
            None
        );
    }

    /// 使い捨ての子プロセスを起動する（#619 のテスト用）。
    /// パイプ構成は `spawn_daemon` と同じにして、刈り取り側の stderr 処理も通す。
    /// `argv` は `sh -c <script> $0 $1 …` の位置引数 = ps の args 欄に出る文字列。
    /// P0-4 の同一性検証（args に tako / remote / serve を要求）を通したいときに使う
    #[cfg(unix)]
    fn spawn_throwaway_child(argv: &[&str]) -> std::process::Child {
        Command::new("/bin/sh")
            .args(["-c", "echo boot >&2; exit 0"])
            .args(argv)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("sh を起動できる")
    }

    /// 条件が満たされるまで待つ（満たされたら true）
    #[cfg(unix)]
    fn wait_until(secs: u64, mut cond: impl FnMut() -> bool) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        while std::time::Instant::now() < deadline {
            if cond() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        cond()
    }

    /// #619: 起動した daemon の子プロセスを刈り取らないと defunct（ゾンビ）が残る。
    ///
    /// 実 daemon を立てずに刈り取り機構だけを検証する。合わせて、旧実装が誤判定した
    /// 前提（親が wait しない子はゾンビで残り、`kill(pid, 0)` はそれを alive と答える）と、
    /// `has_terminated` がそこを終了済みと読めることも固定する。
    /// `reap_daemon_child` の `child.wait()` を消すとこのテストは失敗する
    #[cfg(unix)]
    #[test]
    fn reap_daemon_childは終了した子をプロセステーブルから消す() {
        // 前提の確認: 誰も wait しない子は終了後もプロセステーブルに Z で残る
        let mut leaked = spawn_throwaway_child(&[]);
        let leaked_pid = leaked.id();
        assert!(
            wait_until(10, || crate::platform::process::is_zombie(leaked_pid)),
            "前提: wait しない子は終了後 defunct になる"
        );
        assert!(
            is_process_alive(leaked_pid),
            "前提: kill(pid, 0) はゾンビにも成功する（旧実装が終了を検知できなかった原因）"
        );
        assert!(
            has_terminated(leaked_pid),
            "has_terminated はゾンビを終了済みと読む"
        );
        let _ = leaked.wait(); // テストプロセスに残骸を残さない

        // 本題: reap_daemon_child に渡した子は刈り取られて消える
        let child = spawn_throwaway_child(&[]);
        let pid = child.id();
        reap_daemon_child(child);
        assert!(
            wait_until(10, || !is_process_alive(pid)
                && !crate::platform::process::is_zombie(pid)),
            "reap_daemon_child 後は defunct が残らない（zombie={}）",
            crate::platform::process::is_zombie(pid)
        );
    }

    /// #962: 終了待ちは「どの経路で抜けたか / 何回待ったか」を返す。
    ///
    /// 観測を差し替えるので**実時間に一切依存しない**（`interval` を 0 にすれば
    /// 待ちは即座に返る）。実プロセスを使う下のテストは「ゾンビを Zombie と
    /// 読めること」を担い、回数と経路の意味づけはここで固定する
    #[test]
    fn 終了待ちは経路と待ち回数を返す() {
        use crate::platform::process::TerminatedVia;
        let zero = std::time::Duration::ZERO;

        // 3 回「まだ動いている」と読まれたら、待ちを 3 回挟んでから抜ける
        let mut seen = 0u32;
        let wait = wait_for_termination_with(
            || {
                seen += 1;
                (seen > 3).then_some(TerminatedVia::Zombie)
            },
            std::time::Duration::from_secs(5),
            zero,
        );
        assert_eq!(
            wait,
            TerminationWait {
                via: Some(TerminatedVia::Zombie),
                polls: 3
            },
            "ゾンビと読めた回で抜け、挟んだ待ちの回数を返す"
        );
        assert!(!wait.timed_out(), "予算は使い切っていない");

        // 予算を使い切ったら経路は None（= タイムアウト経路）。
        // 予算 0 なら「1 回観測して期限切れ」= 待ちは 0 回で決定的
        let wait = wait_for_termination_with(|| None, zero, zero);
        assert_eq!(
            wait,
            TerminationWait {
                via: None,
                polls: 0
            },
            "終了と読めないまま予算が尽きたらタイムアウト経路"
        );
        assert!(wait.timed_out(), "予算を使い切ったことが判る");

        // 最初の観測で終了と読めたら待ちは挟まない
        let wait = wait_for_termination_with(|| Some(TerminatedVia::Gone), zero, zero);
        assert_eq!(
            wait,
            TerminationWait {
                via: Some(TerminatedVia::Gone),
                polls: 0
            }
        );
        // 直近の結末は観測口から読める（`daemon_stop_impl` の検査が使う経路）
        assert_eq!(last_termination_wait(), Some(wait));
    }

    /// #962: 実 pid でも経路の読み分けが合っている（刈り取り済み = `Gone`）。
    ///
    /// 予算 0 で「1 回だけ観測する」形にしてあるので、`/bin/ps` が何秒詰まっても
    /// 結果は変わらない
    #[cfg(unix)]
    #[test]
    fn 終了待ちは刈り取り済みのpidを消滅として読む() {
        let mut done = spawn_throwaway_child(&[]);
        let gone_pid = done.id();
        let _ = done.wait(); // 起動した本人として刈り取る = pid ごと消える
        let wait = wait_for_termination(
            gone_pid,
            std::time::Duration::ZERO,
            std::time::Duration::ZERO,
        );
        assert_eq!(
            wait,
            TerminationWait {
                via: Some(crate::platform::process::TerminatedVia::Gone),
                polls: 0
            },
            "刈り取り済みの pid は Gone（ゾンビ判定の `ps` を待たずに読める）"
        );
    }

    /// #619: 停止側は刈り取り前のゾンビを「終了済み」と読む。
    ///
    /// GUI が起動した daemon を CLI から止める経路では停止側で `wait(2)` できない。
    /// 旧実装はゾンビを生存と誤判定し、実際は停止できているのに 5 秒待って
    /// 「SIGTERM 後 5 秒経っても終了しない」を返していた
    #[cfg(unix)]
    #[test]
    fn daemon_stop_implはゾンビpidを終了済みとして扱う() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(daemon_stop_implはゾンビpidを終了済みとして扱う) {
            return;
        }
        use std::os::unix::process::CommandExt as _;
        let _env = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tako-test-zombie-{}", std::process::id()));
        let pid_file = dir.join("tako-remote.pid");
        // PID ファイルを置く。起動時刻は「今」= P0-4 の同一性検証を通す値にする
        let arm = |pid: u32| {
            let _ = std::fs::create_dir_all(&dir);
            std::env::set_var("TAKO_REMOTE_STATE_DIR", dir.as_os_str());
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            std::fs::write(&pid_file, format!("{pid}\n/bin/sleep\n{now}\n")).unwrap();
        };

        // ① 停止の本筋: 生存中の daemon を止める。SIGTERM で即死するが、刈り取るのは
        //    起動した親（ここではテストプロセス）なので、終了待ちの最中はゾンビに見える。
        //    旧実装はこれを生存と誤判定し、5 秒待ってエラーを返していた。
        //    ps の args を "tako remote serve" に見せるため arg0 を差し替える
        let mut child = Command::new("/bin/sleep")
            .arg0("tako remote serve")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("sleep を起動できる");
        let pid = child.id();
        arm(pid);
        // 直近の結末は同じスレッドで先に走ったテストが残していることがあるので空にする
        LAST_TERMINATION_WAIT.with(|c| c.set(None));
        let started = std::time::Instant::now();
        let result = daemon_stop_impl(false);
        let elapsed = started.elapsed();
        let wait = last_termination_wait();
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        let pid_file_left = pid_file.exists();
        let zombie_during_wait = crate::platform::process::is_zombie(pid);
        let _ = child.wait(); // 起動した本人として刈り取る（= spawn_daemon 側の役目）

        // #962: 「速く返ったか」で見てはいけない。混んだ機では観測 1 回ぶんの
        // `/bin/ps`（fork+exec）が秒単位ブロックするので、正しく動いていても所要は
        // 2.27 / 5.10 / 10.07 秒まで伸びる（Issue の実測）。
        // 見るのは機構の観測値で、#619 の回帰は必ず「Zombie と読めない」形で出る
        // （読めなければ予算を使い切って `timed_out` になる）
        let wait = wait.unwrap_or_else(|| {
            panic!("終了待ちまで到達していない（実際: {result:?}、所要 {elapsed:?}）")
        });
        assert!(
            !wait.timed_out(),
            "終了待ちの予算（{} 秒）を使い切っていない（実際: {wait:?}、所要 {elapsed:?}）",
            TERMINATION_WAIT_BUDGET.as_secs()
        );
        assert_eq!(
            wait.via,
            Some(crate::platform::process::TerminatedVia::Zombie),
            "刈り取り前のゾンビとして終了を読む（実際: {wait:?}、所要 {elapsed:?}）"
        );
        assert!(
            result.is_ok(),
            "ゾンビを終了と読めるので停止は成功する（実際: {result:?}、所要 {elapsed:?}）"
        );
        // TAKO_962_LEGACY_ARM 開始（#962 **前**の「2 秒以内に返る」を再現する A/B のアーム。
        // 番犬 `test_timing_watchdog` はここを対象外にする）
        if std::env::var("TAKO_962_LEGACY").is_ok_and(|v| v == "1") {
            assert!(
                elapsed < std::time::Duration::from_secs(2),
                "終了待ちのタイムアウト（5 秒）に落ちない（実際: {elapsed:?}）"
            );
        }
        // TAKO_962_LEGACY_ARM 終了
        assert!(
            zombie_during_wait,
            "前提: 停止直後の子は刈り取り前なので defunct として見える"
        );
        assert!(!pid_file_left, "停止に成功したら state ファイルを掃除する");

        // ② 既にゾンビの PID を止めようとしたら「既に終了」と報告して掃除する
        let mut leftover = spawn_throwaway_child(&["tako", "remote", "serve"]);
        let leftover_pid = leftover.id();
        assert!(
            wait_until(10, || crate::platform::process::is_zombie(leftover_pid)),
            "前提: 子が defunct になるまで待つ"
        );
        arm(leftover_pid);
        let result = daemon_stop_impl(false);
        std::env::remove_var("TAKO_REMOTE_STATE_DIR");
        let pid_file_left = pid_file.exists();
        let _ = leftover.wait();
        let _ = std::fs::remove_dir_all(&dir);
        let err = result
            .expect_err("既に終了しているのでエラーを返す")
            .into_ja();
        assert!(
            err.contains("既に終了"),
            "ゾンビは「既に終了」と報告する（実際: {err}）"
        );
        assert!(!pid_file_left, "state ファイルを掃除する");
    }

    // --- #287 P1: cross-origin 遮断テスト ---

    #[test]
    fn origin検証_同一originは許可() {
        let base = "https://host.example.ts.net";
        let allowed = base.trim_end_matches('/');

        // 完全一致
        let given = "https://host.example.ts.net".trim_end_matches('/');
        assert!(given.eq_ignore_ascii_case(allowed));

        // 末尾スラッシュの違いを許容
        let given = "https://host.example.ts.net/".trim_end_matches('/');
        assert!(given.eq_ignore_ascii_case(allowed));

        // 大文字小文字を無視
        let given = "HTTPS://HOST.EXAMPLE.TS.NET".trim_end_matches('/');
        assert!(given.eq_ignore_ascii_case(allowed));
    }

    #[test]
    fn origin検証_evil_originは拒否() {
        let base = "https://host.example.ts.net";
        let allowed = base.trim_end_matches('/');

        // 別ドメイン
        let evil = "https://evil.example.com".trim_end_matches('/');
        assert!(!evil.eq_ignore_ascii_case(allowed));

        // サブドメイン偽装
        let evil = "https://host.example.ts.net.evil.com".trim_end_matches('/');
        assert!(!evil.eq_ignore_ascii_case(allowed));

        // スキーム違い（http vs https）
        let evil = "http://host.example.ts.net".trim_end_matches('/');
        assert!(!evil.eq_ignore_ascii_case(allowed));
    }

    #[test]
    fn origin検証_テストモードのlocalhostも正しく照合() {
        let base = "http://127.0.0.1:7749";
        let allowed = base.trim_end_matches('/');

        // 同一ポート = 許可
        let given = "http://127.0.0.1:7749".trim_end_matches('/');
        assert!(given.eq_ignore_ascii_case(allowed));

        // 異なるポート = 拒否
        let evil = "http://127.0.0.1:8080".trim_end_matches('/');
        assert!(!evil.eq_ignore_ascii_case(allowed));
    }

    #[test]
    fn cors_headersにワイルドカードが含まれない() {
        // OnceLock は一度しか set できないため、既に設定済みでも OK を返す
        CORS_ALLOWED_ORIGIN
            .set("https://test.ts.net".to_string())
            .ok();
        let headers = cors_headers();
        for h in &headers {
            if h.field.equiv("Access-Control-Allow-Origin") {
                assert_ne!(h.value.as_str(), "*", "CORS に * が含まれてはならない");
            }
        }
        // Vary: Origin が含まれること
        assert!(
            headers
                .iter()
                .any(|h| h.field.equiv("Vary") && h.value.as_str().contains("Origin")),
            "Vary: Origin ヘッダが必要"
        );
    }

    #[test]
    fn ws_subprotocol検証のロジック() {
        // WS_PROTOCOL が含まれるケース
        let protocols = "tako-remote";
        assert!(protocols
            .split(',')
            .any(|p| p.trim().eq_ignore_ascii_case(WS_PROTOCOL)));

        // 複数プロトコルの中に含まれるケース
        let protocols = "other, tako-remote, another";
        assert!(protocols
            .split(',')
            .any(|p| p.trim().eq_ignore_ascii_case(WS_PROTOCOL)));

        // 含まれないケース
        let protocols = "other-protocol";
        assert!(!protocols
            .split(',')
            .any(|p| p.trim().eq_ignore_ascii_case(WS_PROTOCOL)));

        // 空文字列
        let protocols = "";
        assert!(!protocols
            .split(',')
            .any(|p| p.trim().eq_ignore_ascii_case(WS_PROTOCOL)));
    }

    // --- #1078: スマホから「新しいタブ + master 起動」---

    #[test]
    fn タブ_id_を経路から取り出す() {
        assert_eq!(extract_tab_id("/api/tabs/7/master"), Some(7));
        assert_eq!(extract_tab_id("/api/tabs/12/master"), Some(12));
        // 形が違うものは受けない（誤ったタブへ master を立てない）
        assert_eq!(extract_tab_id("/api/tabs//master"), None);
        assert_eq!(extract_tab_id("/api/tabs/abc/master"), None);
        assert_eq!(extract_tab_id("/api/tabs/7"), None);
        assert_eq!(extract_tab_id("/api/tabs"), None);
        assert_eq!(extract_tab_id("/api/panes/7/master"), None);
    }

    #[test]
    fn タブのフォーカスペインを解く() {
        let list = json!({
            "tabs": [
                { "id": 1, "panes": [
                    { "id": 10, "focused": false },
                    { "id": 11, "focused": true },
                ]},
                // 新しいタブは 1 枚だけ（focused が付かない場合もある）
                { "id": 2, "panes": [{ "id": 20, "focused": false }]},
                { "id": 3, "panes": []},
            ]
        });
        assert_eq!(focused_pane_of_tab(&list, 1), Some(11));
        // フォーカス情報が無ければ先頭ペイン
        assert_eq!(focused_pane_of_tab(&list, 2), Some(20));
        // ペインが無いタブ・存在しないタブは None（404 になる）
        assert_eq!(focused_pane_of_tab(&list, 3), None);
        assert_eq!(focused_pane_of_tab(&list, 99), None);
        assert_eq!(focused_pane_of_tab(&json!({}), 1), None);
    }

    // --- #1403: HTTP 受信ループの並列化と IPC の直列化 ------------------------

    /// 状態待ちの上限。混み具合で**伸ばすだけ**（`.agent/conventions.md`）
    fn budget_1403(base_ms: u64) -> std::time::Duration {
        tako_core::wait_budget::state_wait_budget(
            std::time::Duration::from_millis(base_ms),
            tako_core::wait_budget::machine_busy(),
        )
    }

    /// 状態が立つまで待つ（立たなければ false）。**実時間の比較には使わない**
    fn wait_until_1403(mut cond: impl FnMut() -> bool, budget: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + budget;
        while std::time::Instant::now() < deadline {
            if cond() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        cond()
    }

    /// `shutdown` を**必ず**立てる番人（#1403 のテスト用）。
    ///
    /// 受信ループは `std::thread::scope` の中で回るので、`shutdown` を立てる前に
    /// scope の中で assert が落ちると、**join が終わらず FAILED がハングに化ける**
    /// （実測: `catch_unwind` を外す注入で 22 分待っても終わらなかった）。
    /// scope 内のローカルは巻き戻しの途中で drop されるので、ここで立てておけば
    /// ワーカーが抜けて join が完了し、テストは素直に FAILED になる
    struct StopOnDrop<'a>(&'a AtomicBool);

    impl Drop for StopOnDrop<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// 127.0.0.1 のエフェメラルポートで待ち受け、本番と同じ待ち受けの監督（#3060）に預ける
    fn supervised_loopback_1403() -> (Arc<crate::remote_accept::AcceptSupervisor>, u16) {
        let server = tiny_http::Server::http("127.0.0.1:0").expect("bind");
        let port = server.server_addr().to_ip().expect("ip").port();
        let server = crate::remote_accept::AcceptSupervisor::new(
            server,
            &local_endpoint::Endpoint::Loopback(port),
            crate::remote_accept::AcceptConfig::for_arm(false),
        );
        (Arc::new(server), port)
    }

    /// 1 本の HTTP GET を投げて応答本文を読む（Connection: close）
    fn get_1403(port: u16, path: &str) -> String {
        use std::io::Write as _;
        let mut sock = std::net::TcpStream::connect(("127.0.0.1", port)).expect("接続");
        sock.set_read_timeout(Some(std::time::Duration::from_secs(60)))
            .ok();
        write!(
            sock,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
        )
        .expect("送信");
        let mut raw = String::new();
        sock.read_to_string(&mut raw).expect("受信");
        raw
    }

    /// #1403 の A/B を 1 実装で回す。
    ///
    /// A（`/slow`）は解放の合図が来るまで返らないリクエスト、B（`/fast`）はすぐ返る
    /// リクエスト。**「B の応答が A の完了より先か」を順序で判定する**
    /// （実時間は比較しない = `.agent/conventions.md`「効果を測る単体テストは
    /// 実時間で比べない」）。戻り値は `(B の順番, A の順番)`
    fn slow_then_fast_order(workers: usize) -> (usize, usize) {
        use std::sync::atomic::AtomicUsize;

        let (server, port) = supervised_loopback_1403();
        let shutdown = AtomicBool::new(false);

        // 事象が起きた順に 1, 2, ... を振る（負荷に依らない量）
        let order = AtomicUsize::new(0);
        let a_entered = AtomicBool::new(false);
        let a_done = AtomicUsize::new(0);
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        // 回帰時（直列）に固まらないための上限。合図が来れば即座に抜ける
        let hold = budget_1403(3_000);

        let dispatch = |request: tiny_http::Request| {
            let path = request.url().to_string();
            if path == "/slow" {
                a_entered.store(true, Ordering::SeqCst);
                // 「B が返った」を状態で待つ（来なければ予算で降りる）
                let _ = release_rx.lock().expect("受信口").recv_timeout(hold);
                a_done.store(order.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            }
            let _ = request.respond(tiny_http::Response::from_string("ok"));
        };

        let b_order = std::thread::scope(|scope| {
            // 途中で落ちても必ず受信ループを畳む（ハングではなく FAILED にする）
            let _stop = StopOnDrop(&shutdown);
            let loop_handle = scope.spawn(|| {
                serve_http_requests(&server, &shutdown, workers, dispatch, |_, _| {});
            });
            // A を投げる（応答は待たない）
            let a_client = scope.spawn(|| get_1403(port, "/slow"));
            // **A がハンドラに入ったことを待つ**。ここを待たないと、直列でも
            // たまたま B が先に捌かれて偽 PASS になる
            assert!(
                wait_until_1403(|| a_entered.load(Ordering::SeqCst), budget_1403(3_000)),
                "A がハンドラへ入らない（受信ループが動いていない）"
            );
            // B を投げて応答を待つ
            let b = get_1403(port, "/fast");
            assert!(b.contains("200 OK"), "B の応答: {b}");
            let b_order = order.fetch_add(1, Ordering::SeqCst) + 1;
            // A を解放して畳む
            let _ = release_tx.send(());
            let a = a_client.join().expect("A のクライアント");
            assert!(a.contains("200 OK"), "A の応答: {a}");
            shutdown.store(true, Ordering::SeqCst);
            loop_handle.join().expect("受信ループ");
            b_order
        });
        (b_order, a_done.load(Ordering::SeqCst))
    }

    /// **#1403 の本体**: 遅い 1 本が走っている最中でも別のリクエストが返る。
    ///
    /// 修正前（直列ループ = ワーカー 1 本）では B が A の完了を待たされ、
    /// 隔離 daemon の実測で `B(no-xff) 401 2.713462s` になっていた
    #[test]
    fn 遅い1本の最中でも別のリクエストが先に返る() {
        let (b_order, a_order) = slow_then_fast_order(4);
        assert!(
            b_order < a_order,
            "B は A の完了より先に返るはず（B={b_order} / A={a_order}）"
        );
    }

    /// **ワーカー 1 本は #1403 以前の直列ループと等価**（A/B の旧アーム）。
    ///
    /// 同じ材料で順序が反転することを固定しておくと、上のテストが
    /// 「並列だから通った」ことの証拠になる（材料が緩くて通ったのではない）
    #[test]
    fn ワーカー1本では遅い1本が別のリクエストを塞ぐ() {
        let (b_order, a_order) = slow_then_fast_order(1);
        assert!(
            a_order < b_order,
            "直列なら A の完了が先になるはず（B={b_order} / A={a_order}）"
        );
    }

    /// ワーカーが panic しても daemon は受信を続ける（#1403）。
    ///
    /// 直列ループだった頃は panic が `run_daemon` まで抜けて daemon ごと死んだので、
    /// これは並列化に伴う後退ではなく改善。握り潰さず `on_panic` へ渡る
    #[test]
    fn ワーカーのpanicで受信が止まらない() {
        let (server, port) = supervised_loopback_1403();
        let shutdown = AtomicBool::new(false);
        let panics: Mutex<Vec<String>> = Mutex::new(Vec::new());

        let dispatch = |request: tiny_http::Request| {
            if request.url() == "/boom" {
                // 応答を返さずに落ちる（クライアント側は接続断になる）
                panic!("#1403 のテスト用 panic");
            }
            let _ = request.respond(tiny_http::Response::from_string("ok"));
        };

        std::thread::scope(|scope| {
            // 途中で落ちても必ず受信ループを畳む（ハングではなく FAILED にする）
            let _stop = StopOnDrop(&shutdown);
            let loop_handle = scope.spawn(|| {
                serve_http_requests(&server, &shutdown, 2, dispatch, |_, message| {
                    panics.lock().expect("記録").push(message);
                });
            });
            // 落ちる経路を踏ませる（応答は返らないので中身は見ない）
            let _ = get_1403(port, "/boom");
            assert!(
                wait_until_1403(
                    || !panics.lock().expect("記録").is_empty(),
                    budget_1403(3_000)
                ),
                "panic が on_panic へ渡らない"
            );
            // **落ちたあとも捌ける**
            let after = get_1403(port, "/fine");
            assert!(after.contains("200 OK"), "panic 後の応答: {after}");
            shutdown.store(true, Ordering::SeqCst);
            loop_handle.join().expect("受信ループ");
        });

        let recorded = panics.lock().expect("記録").clone();
        assert_eq!(recorded.len(), 1, "panic の記録: {recorded:?}");
        assert!(
            recorded[0].contains("#1403 のテスト用 panic"),
            "panic の理由がそのまま渡る: {recorded:?}"
        );
    }

    /// `shutdown` で**全ワーカーが合流してから**関数が返る（#1403）。
    ///
    /// 後始末（serve 解除・state ファイル削除）はこの後に走るので、
    /// 「まだリクエストを捌いている最中に片付けが始まる」ことがあってはならない
    #[test]
    fn shutdownで全ワーカーが合流してから返る() {
        use std::sync::atomic::AtomicUsize;

        let (server, _port) = supervised_loopback_1403();
        let shutdown = Arc::new(AtomicBool::new(false));
        // ワーカーの在籍数（Drop まで数える）
        let alive = Arc::new(AtomicUsize::new(0));

        let server_thread = Arc::clone(&server);
        let shutdown_thread = Arc::clone(&shutdown);
        let alive_thread = Arc::clone(&alive);
        let handle = std::thread::spawn(move || {
            let dispatch = |request: tiny_http::Request| {
                let _ = request.respond(tiny_http::Response::from_string("ok"));
            };
            alive_thread.fetch_add(1, Ordering::SeqCst);
            serve_http_requests(&server_thread, &shutdown_thread, 4, dispatch, |_, _| {});
            alive_thread.fetch_sub(1, Ordering::SeqCst);
        });

        assert!(
            wait_until_1403(|| alive.load(Ordering::SeqCst) == 1, budget_1403(3_000)),
            "受信ループが始まらない"
        );
        shutdown.store(true, Ordering::SeqCst);
        handle.join().expect("受信ループ");
        assert_eq!(
            alive.load(Ordering::SeqCst),
            0,
            "合流せずに返っている（scope を外したら落ちる）"
        );
    }

    /// ワーカー数の決め方（#1403）。既定 4 / env で 1..=32 / 壊れた値は既定へ倒す
    #[test]
    fn ワーカー数はenvで1から32に丸められる() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(ワーカー数はenvで1から32に丸められる) {
            return;
        }
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let restore = std::env::var("TAKO_REMOTE_HTTP_WORKERS").ok();
        let legacy = std::env::var("TAKO_1403_LEGACY").ok();
        std::env::remove_var("TAKO_1403_LEGACY");

        std::env::remove_var("TAKO_REMOTE_HTTP_WORKERS");
        assert_eq!(http_worker_count(), DEFAULT_HTTP_WORKERS);
        std::env::set_var("TAKO_REMOTE_HTTP_WORKERS", "1");
        assert_eq!(http_worker_count(), 1, "1 本（= 直列）も選べる");
        std::env::set_var("TAKO_REMOTE_HTTP_WORKERS", "  8 ");
        assert_eq!(http_worker_count(), 8, "前後の空白は無視する");
        std::env::set_var("TAKO_REMOTE_HTTP_WORKERS", "999");
        assert_eq!(http_worker_count(), MAX_HTTP_WORKERS, "上限で丸める");
        // 解釈できない値で**起動を拒否しない**（既定へ倒す）
        for bad in ["0", "-3", "four", ""] {
            std::env::set_var("TAKO_REMOTE_HTTP_WORKERS", bad);
            assert_eq!(http_worker_count(), DEFAULT_HTTP_WORKERS, "不正値: {bad:?}");
        }
        // A/B の口
        std::env::set_var("TAKO_REMOTE_HTTP_WORKERS", "8");
        std::env::set_var("TAKO_1403_LEGACY", "1");
        assert_eq!(
            http_worker_count(),
            1,
            "legacy は env より優先して直列へ倒す"
        );

        std::env::remove_var("TAKO_1403_LEGACY");
        match restore {
            Some(v) => std::env::set_var("TAKO_REMOTE_HTTP_WORKERS", v),
            None => std::env::remove_var("TAKO_REMOTE_HTTP_WORKERS"),
        }
        if let Some(v) = legacy {
            std::env::set_var("TAKO_1403_LEGACY", v);
        }
    }

    /// **#1403 の不変条件**: HTTP が複数ワーカーになっても daemon → app の IPC は
    /// 同時に 1 本しか走らない（フレームが混ざらない）。
    ///
    /// 偽 app（実 UDS・接続ごとにスレッド = 本物と同じ形）を相手に、
    /// 複数スレッドから同時に `app_request` を撃つ。見るのは**量**（同時に開いた
    /// 接続数の最大）と**対応**（自分が送った marker が自分へ返るか）で、
    /// どちらも負荷に依らない
    #[cfg(unix)]
    #[test]
    fn ipcの往復は同時に1本しか走らない() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;
        use std::sync::Condvar;

        const CALLERS: usize = 4;

        let dir = std::env::temp_dir().join(format!(
            "tako-1403-ipc-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("一時ディレクトリ");
        let sock = dir.join("app.sock");
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).expect("UDS");

        /// 偽 app 側で観測する「いま何本開いているか / 最大何本開いたか」
        #[derive(Default)]
        struct Open {
            now: usize,
            peak: usize,
        }
        let observed = Arc::new((Mutex::new(Open::default()), Condvar::new()));
        // 2 本目が来れば即座に気づく。来なければ予算で降りる（直列なら毎回こちら）
        let overlap_window = budget_1403(250);

        // 受け付けをやめる合図（**待ち続けない**: 呼び出しが 1 本でも届かなかった回に
        // accept で固まると、原因の違うテストが「ハング」になって読めなくなる）
        let stop = Arc::new(AtomicBool::new(false));
        listener.set_nonblocking(true).expect("nonblocking");
        let observed_app = Arc::clone(&observed);
        let stop_app = Arc::clone(&stop);
        let app = std::thread::spawn(move || {
            let mut conns = Vec::new();
            while !stop_app.load(Ordering::SeqCst) {
                let stream = match listener.accept() {
                    Ok((stream, _)) => stream,
                    Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        continue;
                    }
                    Err(_) => break,
                };
                stream.set_nonblocking(false).expect("blocking");
                let observed_conn = Arc::clone(&observed_app);
                conns.push(std::thread::spawn(move || {
                    let (lock, cv) = &*observed_conn;
                    {
                        let mut st = lock.lock().expect("観測");
                        st.now += 1;
                        st.peak = st.peak.max(st.now);
                        cv.notify_all();
                        // 「同時に 2 本開いた」を状態で待つ（直列なら予算で降りる）
                        if st.now < 2 {
                            let (g, _) = cv.wait_timeout(st, overlap_window).expect("待ち");
                            st = g;
                        }
                        st.now -= 1;
                    }
                    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                    let mut line = String::new();
                    let _ = reader.read_line(&mut line);
                    // 受け取った marker を**そのまま**返す（混ざれば対応が崩れる）。
                    // `RequestEnvelope` は `#[serde(flatten)]` なので params は最上位に出る
                    let sent: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                    let marker = sent["params"]["title"].clone();
                    let body = serde_json::to_string(&crate::protocol::ResponseEnvelope::ok(
                        1,
                        json!({ "echo": marker }),
                    ))
                    .expect("JSON");
                    let mut w = stream;
                    let _ = writeln!(w, "{body}");
                }));
            }
            for c in conns {
                let _ = c.join();
            }
        });

        let app_conn = Arc::new(RwLock::new(AppConnection {
            client: Some(AppIpcClient {
                socket: sock.display().to_string(),
                token: "t".into(),
                read_timeout: APP_IPC_READ_TIMEOUT,
            }),
            last_attempt: std::time::Instant::now(),
        }));

        reset_ipc_inflight_peak();
        let results: Vec<(String, Result<Value, String>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..CALLERS)
                .map(|i| {
                    let app_conn = Arc::clone(&app_conn);
                    scope.spawn(move || {
                        let marker = format!("marker-{i}");
                        let got = app_request(
                            &app_conn,
                            crate::protocol::Request::Title {
                                pane: None,
                                title: Some(marker.clone()),
                                role: None,
                            },
                        );
                        (marker, got)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("呼び出し"))
                .collect()
        });
        let peak_daemon = ipc_inflight_peak();
        stop.store(true, Ordering::SeqCst);
        app.join().expect("偽 app");

        // ① daemon 側: 往復が重なっていない
        assert_eq!(
            peak_daemon, 1,
            "IPC の往復が同時に {peak_daemon} 本走った（直列化が壊れている）"
        );
        // ② app 側: 接続も同時に開いていない
        let peak_app = observed.0.lock().expect("観測").peak;
        assert_eq!(
            peak_app, 1,
            "app 側で同時に {peak_app} 本の接続が開いた（直列化が壊れている）"
        );
        // ③ フレームが混ざっていない（自分の marker が自分へ返る）
        for (marker, got) in &results {
            let value = got.as_ref().unwrap_or_else(|e| panic!("{marker}: {e}"));
            assert_eq!(
                value["echo"].as_str(),
                Some(marker.as_str()),
                "応答が別の要求のものになっている: {value}"
            );
        }
        assert_eq!(results.len(), CALLERS);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// #3047 の配信の購読と送り出しのテスト（実の待ち受けと WebSocket で確かめる）
#[cfg(test)]
mod ws_feed_tests;

/// #3074 の動いている broadcaster へ後から来た購読のテスト（偽のペインと実の tmux で採取のループを回す）
#[cfg(test)]
mod ws_subscribe_tests;

/// #3056 の `/ws` 以外の HTTP 応答の送信の期限のテスト（ワーカー 1 本の daemon と本物のファイル API で確かめる）
#[cfg(test)]
mod http_send_tests;

/// #3055 のスマホの添付の受け取りのテスト（上書きしない・`.gitignore`・既存の守り）
#[cfg(test)]
mod upload_tests;

/// #3068 の受信の期限のテスト（要求の頭が届かない接続の見張り・`/ws` の購読・添付の本文の読みを、本番と同じ
/// 組み立ての daemon で確かめる）
#[cfg(test)]
mod recv_stall_tests;

/// #3106 の操作セッションの区切り・接続の通知の猶予のテスト（スリープをまたいだ時刻を注入し、本番と同じ
/// 組み立ての受け口 `handle_api_v2_routes` へスマホの入力と同じ要求を送って、`session_start` の監査と通知を数える）
#[cfg(test)]
mod session_clock_tests;

/// #3101 の巨大な Content-Length の要求のテスト（本文を読まずに捨てる要求で daemon が落ちないことを、本番と
/// 同じ組み立ての daemon と本物の `handle_request_v2` で確かめる）
#[cfg(test)]
mod huge_body_tests;

/// #3110 の `Transfer-Encoding` 付きの要求の断りのテスト（chunked の読み残しが次の要求として読まれないこと・
/// 断った接続を畳むこと・Content-Length の要求が今までどおり通ることを、本番と同じ組み立ての daemon と本物の
/// `handle_request_v2` で確かめる）
#[cfg(test)]
mod transfer_encoding_tests;

/// #3123 の「端末の変更を誰が・どこから頼んだか」の記録のテスト（スマホの API と管理の口の本番の呼び手から
/// 変えて、audit.log の行を読む）
#[cfg(test)]
mod device_change_audit_tests;

/// #3060 の accept の誤りで daemon が降りないことのテスト（実の待ち受け + fd 表の注入）。
/// fd の soft 上限と `/dev/null` で fd 表を埋める注入が unix の形なので、モジュールごと unix だけで組む
#[cfg(all(test, unix))]
mod accept_tests;

/// #3162 の引き当てた複製の閉じ方のテスト（複製を閉じる瞬間に開いている fd の走査を重ね、同じ接続の次の要求に
/// 答えることを、本番と同じ組み立ての daemon で確かめる）。macOS のソケットだけの形なので macOS でだけ組む
#[cfg(all(test, target_os = "macos"))]
mod adopted_close_tests;

/// #3171 の tiny_http の接続の fd の閉じ方のテスト（応答を書いている間に読み側の fd を閉じる瞬間へ走査を重ね、
/// 応答が最後まで届くことを、本番と同じ組み立ての daemon で確かめる）。macOS のソケットだけの形
#[cfg(all(test, target_os = "macos"))]
mod conn_close_tests;
