//! #3106 の操作セッションの区切り・接続の通知の猶予のテスト（`remote.rs` の子）。
//!
//! スマホの入力（`POST /api/panes/<id>/input`）は、15 分以上空いた後の最初の 1 回で「<端末名> が操作を開始しました」
//! の通知と audit.log の `session_start` を出す（FR-6.7）。この「空いたか」を `Instant` だけで測っていたので、
//! Mac のスリープ中の時間が抜け、前夜の入力 → 蓋を閉じる → 朝の入力が「続きの操作」と判定されていた。
//!
//! - 入力の受け口: 本番と同じ組み立て（`handle_api_v2_routes`・本物の `DeviceRegistry` と audit.log・境界 B8 の
//!   通知の口）へ、実の待ち受けでスマホと同じ要求を送る。前夜の最終入力（単調時計は 1 分前・壁時計は 8 時間前）を
//!   注入し、修正後は通知と `session_start` が出て、A/B（`TAKO_3106_LEGACY=1`）は出ない
//! - WS の接続の通知の猶予（10 秒）も同じ測り方（切断の直後に蓋を閉じた Mac の朝のつなぎ直しで通知する）
//!
//! 本物のスリープ・OS の時刻の変更はしない（時刻は注入）。通知は本物を出さない: 境界 B8 の差し替え
//! （`TAKO_3048_INJECT_LAUNCHER`）で、通知の文を記録してすぐ終わる偽物を起こす（macOS だけ。他の OS の通知の口は
//! 何も起こさないので、監査の行だけを見る）。GUI へは繋がない（app の接続は未接続で作り、発見の置き場も空の
//! 一時 dir へ向ける）。env を書き換えるテストは `run_alone!` の子で走らせる（#2400）

use super::*;
use std::path::Path;
use std::time::{Duration, SystemTime};
use tako_core::monotonic::{self, Stamp};
use tako_core::test_residue::ScratchDir;

const MINUTE: Duration = Duration::from_secs(60);
const EIGHT_HOURS: Duration = Duration::from_secs(8 * 60 * 60);
/// 既定の idle timeout（FR-6.7 の 15 分。`remote_auth::DEFAULT_IDLE_TIMEOUT` と同じ値）
const IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const DEVICE_ID: &str = "nTEST3106";
const DEVICE_NAME: &str = "phone";
/// 通知の記録の区切り（この通知が記録に載った時点で、それより前に起こした通知は出揃っている）
#[cfg(target_os = "macos")]
const BARRIER: &str = "tako-3106-barrier";

fn device() -> crate::remote_auth::Device {
    crate::remote_auth::Device {
        id: DEVICE_ID.into(),
        name: DEVICE_NAME.into(),
        login: "user@example.com".into(),
        node_name: "phone.tail0000.ts.net".into(),
        role: DeviceRole::Interact,
        created_at: 0,
        last_seen: 0,
    }
}

fn ctx_with(registry: DeviceRegistry, endpoint: local_endpoint::Endpoint) -> Arc<DaemonCtx> {
    Arc::new(DaemonCtx {
        registry: Mutex::new(registry),
        ts_cli: "tailscale".to_string(),
        admin_token: "test-admin-token".to_string(),
        tmux_socket: "tako-test-3106".to_string(),
        ws_connections: Mutex::new(HashMap::new()),
        base_url: "https://example.tail0000.ts.net".to_string(),
        expected_host: "example.tail0000.ts.net".to_string(),
        endpoint,
        peer_rejects: Mutex::new(PeerRejectState::default()),
        shutdown: Arc::new(AtomicBool::new(false)),
    })
}

/// 起点から単調時計を `mono`・壁時計を `wall` だけ進めた時刻（`Instant` は足すだけ = #1627）
fn after(base: Stamp, mono: Duration, wall: Duration) -> Stamp {
    Stamp::at(base.mono() + mono, base.wall() + wall)
}

/// 監査ログ（JSONL）のその event の行数
fn audit_count(state: &Path, event: &str) -> usize {
    std::fs::read_to_string(state.join("audit.log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["event"] == event)
        .count()
}

/// 実の待ち受けへ本番の受け口 `handle_api_v2_routes` を据え、スマホの入力と同じ要求を 1 本送って
/// ステータスを返す（認可の層は通さない = 認可済みの端末として後段だけを走らせる）
fn send_input(ctx: &Arc<DaemonCtx>) -> u16 {
    let (server, endpoint) =
        local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("bind");
    // app 不在の接続: 未接続で作り、再接続の間隔（5 秒）の内側では繋ぎに行かない = GUI へ入力を送らない
    let app_conn = Arc::new(RwLock::new(AppConnection {
        client: None,
        last_attempt: std::time::Instant::now(),
    }));
    let pane_mapping = Arc::new(RwLock::new(PaneMapping::new()));
    let ctx_srv = ctx.clone();
    let handle = std::thread::spawn(move || {
        if let Ok(Some(req)) = server.recv_timeout(Duration::from_secs(10)) {
            let method = req.method().clone();
            let url_full = req.url().to_string();
            let path = url_full.split('?').next().unwrap_or("").to_string();
            handle_api_v2_routes(
                req,
                method,
                &path,
                &url_full,
                &ctx_srv,
                &device(),
                &app_conn,
                &pane_mapping,
            );
        }
    });
    let body = r#"{"text":"ls","newline":true}"#;
    let raw = format!(
        "POST /api/panes/1/input HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let resp =
        local_endpoint::request_raw(&endpoint, &raw, Some(Duration::from_secs(10))).expect("応答");
    handle.join().expect("受け口のスレッド");
    resp.lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .expect("ステータス行")
}

/// 1 つの腕の結果
struct ArmResult {
    /// 受け口の応答（app 不在なので 503 = 入力の経路を最後まで通った）
    status: u16,
    /// audit.log の `session_start` の行数（前夜の 1 行を含む）
    session_starts: usize,
    /// 朝のつなぎ直しで接続の通知を出すと判定したか
    ws_notify: bool,
    /// 記録した通知の文（macOS だけ。区切りの通知は除く）
    notices: Vec<String>,
}

/// 前夜の最終入力（単調時計は 1 分前・壁時計は 8 時間前）の後に、朝の入力を受け口へ送る。
/// `run_alone!` の子の中で呼ぶ（env を書き換える）
fn morning_input_arm(tag: &str, legacy: bool) -> ArmResult {
    tako_core::test_child::assert_alone("morning_input_arm");
    let dir = ScratchDir::new(tag);
    let state = dir.join("state");
    let discovery = dir.join("discovery");
    std::fs::create_dir_all(&state).expect("状態の置き場");
    std::fs::create_dir_all(&discovery).expect("発見の置き場");
    // GUI を探しに行っても空の置き場しか見ない（本番の GUI へ入力を送らない）
    std::env::set_var("TAKO_DISCOVERY_DIR", &discovery);
    std::env::remove_var("TAKO_REMOTE_NO_NOTIFY");
    std::env::remove_var("TAKO_REMOTE_IDLE_TIMEOUT_SECS");
    if legacy {
        std::env::set_var(monotonic::ISSUE3106_LEGACY_ENV, "1");
    } else {
        std::env::remove_var(monotonic::ISSUE3106_LEGACY_ENV);
    }
    assert_eq!(
        monotonic::issue3106_legacy(),
        legacy,
        "検証プロセスの門の内側なので A/B の env が効く"
    );
    #[cfg(target_os = "macos")]
    let notices_log = {
        let log = dir.join("notices.log");
        let script = dir.join("fake-osascript");
        // 引数は osascript と同じ（-e <スクリプト> <本文> <題>）。本文（3 番目）だけを 1 行で残す
        tako_core::fake_exec::write_script(
            &script,
            &format!("#!/bin/sh\nprintf '%s\\n' \"$3\" >> '{}'\n", log.display()),
        );
        std::env::set_var("TAKO_3048_INJECT_LAUNCHER", &script);
        log
    };

    // A/B の腕は開いた時点の門で決まる（`set_clock_legacy` は使わない = env の門を通す）
    let mut registry = DeviceRegistry::open(&state).expect("レジストリ");
    registry.set_idle_timeout(IDLE_TIMEOUT);
    let night = Stamp::at(
        monotonic::rewound(MINUTE),
        SystemTime::now()
            .checked_sub(EIGHT_HOURS)
            .expect("壁時計は 8 時間戻せる"),
    );
    assert!(
        registry.record_input_at(DEVICE_ID, night),
        "前夜の初回は開始"
    );
    let ctx = ctx_with(registry, local_endpoint::Endpoint::Loopback(0));
    let status = send_input(&ctx);
    let session_starts = audit_count(&state, "session_start");

    // WS: 前夜の切断の後、朝（起きていた時間は 5 秒）のつなぎ直し
    let t0 = Stamp::now();
    assert!(ctx.ws_connect_at("nWS3106", t0), "初回の接続は通知する");
    assert!(ctx.ws_disconnect_at("nWS3106", t0), "最後の 1 本が切れた");
    let ws_notify = ctx.ws_connect_at("nWS3106", after(t0, Duration::from_secs(5), EIGHT_HOURS));

    #[cfg(target_os = "macos")]
    let notices = {
        // 区切りの通知が記録に載るまで待つ（それより前に起こした通知は出揃う）
        assert!(notify_desktop(BARRIER), "偽物を起こせた");
        let read = || {
            std::fs::read_to_string(&notices_log)
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let has_barrier = || read().iter().any(|l| l == BARRIER);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !has_barrier() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(has_barrier(), "区切りの通知が記録されない: {:?}", read());
        read().into_iter().filter(|l| l != BARRIER).collect()
    };
    #[cfg(not(target_os = "macos"))]
    let notices = Vec::new();

    let result = ArmResult {
        status,
        session_starts,
        ws_notify,
        notices,
    };
    // 実測の記録（`--nocapture` で見える）
    eprintln!(
        "#3106 legacy={legacy}: 応答 {} / session_start {} 行 / 朝のつなぎ直しの通知 {} / 通知の記録 {:?}",
        result.status, result.session_starts, result.ws_notify, result.notices
    );
    result
}

/// 修正後: スリープをまたいだ朝の入力で「操作を開始しました」の通知と `session_start` が出る。
/// 切断の後に寝ていた Mac への朝のつなぎ直しも接続の通知を出す
#[test]
fn issue3106_入力の受け口はスリープをまたいだ入力で通知とsession_startを出す() {
    if tako_core::run_alone!(issue3106_入力の受け口はスリープをまたいだ入力で通知とsession_startを出す)
    {
        return;
    }
    let r = morning_input_arm("issue3106-input-fixed", false);
    assert_eq!(r.status, 503, "入力の経路を最後まで通った（app 不在）");
    assert_eq!(r.session_starts, 2, "前夜 + 朝の 2 行");
    assert!(r.ws_notify, "朝のつなぎ直しは接続の通知を出す");
    if cfg!(target_os = "macos") {
        assert_eq!(
            r.notices,
            vec![format!("{DEVICE_NAME} が操作を開始しました")],
            "朝の入力の通知"
        );
    }
}

/// 修正前の腕（A/B `TAKO_3106_LEGACY=1`）: 起きていた時間（1 分）だけを数えるので、朝の入力は前夜の続きになり
/// 通知も `session_start` も出ない（= #3106 の症状）
#[test]
fn issue3106_修正前の腕は朝の入力で通知もsession_startも出さない() {
    if tako_core::run_alone!(issue3106_修正前の腕は朝の入力で通知もsession_startも出さない)
    {
        return;
    }
    let r = morning_input_arm("issue3106-input-legacy", true);
    assert_eq!(r.status, 503, "入力の経路を最後まで通った（app 不在）");
    assert_eq!(r.session_starts, 1, "前夜の 1 行だけ");
    assert!(!r.ws_notify, "10 秒以内の再接続に見えて通知しない");
    assert!(r.notices.is_empty(), "通知が出た: {:?}", r.notices);
}

/// WS の接続の通知の猶予（10 秒）の境界と時計の後退（env を書き換えないので親で走る = 門は閉じている）
#[test]
fn issue3106_接続の通知の猶予は短いつなぎ直しだけを抑える() {
    if std::env::var_os(monotonic::ISSUE3106_LEGACY_ENV).is_some() {
        return; // A/B の腕は上の run_alone の子で見る
    }
    let dir = ScratchDir::new("issue3106-ws-grace");
    let ctx = ctx_with(
        DeviceRegistry::open(&dir).expect("レジストリ"),
        local_endpoint::Endpoint::Loopback(0),
    );
    let just = WS_NOTIFY_GRACE;
    let short = WS_NOTIFY_GRACE - Duration::from_secs(1);
    let cases = [
        ("両方 1 秒手前 = 揺れのつなぎ直し", short, short, false),
        ("単調時計がちょうど猶予", just, Duration::ZERO, true),
        (
            "壁時計がちょうど猶予（寝ていた）",
            Duration::ZERO,
            just,
            true,
        ),
    ];
    for (i, (what, mono, wall, want)) in cases.into_iter().enumerate() {
        let id = format!("nWS{i}");
        let t0 = Stamp::now();
        assert!(ctx.ws_connect_at(&id, t0));
        assert!(ctx.ws_disconnect_at(&id, t0));
        assert_eq!(
            ctx.ws_connect_at(&id, after(t0, mono, wall)),
            want,
            "{what}"
        );
    }
    // 壁時計が後退しても（差が負）猶予は延びも縮みもしない = 単調時計の差で測る
    let t0 = Stamp::now();
    assert!(ctx.ws_connect_at("nWSback", t0));
    assert!(ctx.ws_disconnect_at("nWSback", t0));
    let back = t0.wall().checked_sub(EIGHT_HOURS).expect("壁時計は戻せる");
    assert!(
        !ctx.ws_connect_at("nWSback", Stamp::at(t0.mono() + short, back)),
        "後退で通知しない（猶予の内側）"
    );
}
