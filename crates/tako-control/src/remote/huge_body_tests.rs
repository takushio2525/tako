//! #3101 の巨大な Content-Length の要求のテスト（`remote.rs` の子 = 本番の daemon と同じ組み立てで確かめる）。
//!
//! 実の待ち受け（`local_endpoint::bind_with_stalls`）+ 監督（`AcceptSupervisor`）+ ワーカー（`serve_http_requests`。
//! panic は受け止めて数える）+ 送り口（`remote_http_send::serve` = 本番と同じく `into_writer` で書く）+ 本物の
//! `handle_request_v2`。修正前の tiny_http（`EqualReader::drop` が残りの長さぶんを 1 回で確保する）では、
//! 本文を読まずに要求を捨てた時点でこのプロセスが SIGABRT で落ちる（`catch_unwind` では受け止められない）。
//! そのため `run_alone!` の子で走らせ、親は子の終了の状態で落ちる。
//!
//! 送り口は要求を捨ててから応答を書くので、本文を送らない相手への断りは、捨て読みが終わってから返る
//! （相手が送信側を閉じる = すぐ / 送らずに待つ = 受信の期限）。両方を確かめる。
//!
//! 時間は「待つ上限」にだけ使い、実時間を比べる assert は置かない（`tests/test_timing_watchdog.rs`）

use super::*;
use crate::remote_accept::{AcceptConfig, AcceptSupervisor};
use crate::remote_http_recv::RecvConfig;
use crate::remote_http_send::SendConfig;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::Duration;
use tako_core::test_residue::ScratchDir;

/// 仮想アドレス空間を超える値（修正前はこの長さの確保に失敗して abort した）。物理メモリには触れない
const P50: u64 = 1 << 50;
/// 修正前は確保に失敗して abort した上の端（`Layout` が通る最大の長さ）
const ISIZE_MAX: u64 = i64::MAX as u64;
/// 修正前は `capacity overflow` の panic になった値（`isize::MAX + 1`。`usize` には読める）
const ISIZE_MAX_PLUS_1: u64 = ISIZE_MAX + 1;
/// テストの受信の期限（本番は 30 秒）。本文を送らない相手の捨て読みはこれで終わる
const STALL: Duration = Duration::from_millis(600);
/// 送信の期限（読み切る相手しか使わない）
const SEND_STALL: Duration = Duration::from_secs(10);
/// 応答を待つ上限（混み合った CI を見込む。届けば待たない）
const BUDGET: Duration = Duration::from_secs(20);
/// ペアリング済みの端末の tailnet の IP（whois はキャッシュに入れて tailscale CLI を呼ばせない）
const PHONE_IP: &str = "100.64.0.9";
const ADMIN_TOKEN: &str = "test-admin-token";

/// 本番と同じ組み立ての daemon（ワーカー 2 本）
struct Daemon {
    port: u16,
    panics: Arc<Mutex<Vec<String>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<ServeExit>>,
    _scratch: ScratchDir,
}

impl Daemon {
    /// state の置き場を env で渡す（`TAKO_REMOTE_STATE_DIR`）ので、`run_alone!` の子の中でだけ呼ぶ
    fn start() -> Self {
        tako_core::test_child::assert_alone("huge_body_tests::Daemon::start");
        let scratch = ScratchDir::new("huge-body-3101");
        std::env::set_var("TAKO_REMOTE_STATE_DIR", scratch.as_os_str());
        let who = crate::tailscale::WhoisInfo {
            stable_id: "nTEST3101".to_string(),
            node_name: "phone.tail0000.ts.net".to_string(),
            hostname: "phone".to_string(),
            login: "user@example.com".to_string(),
        };
        let mut registry = DeviceRegistry::open(scratch.path()).expect("レジストリ");
        registry.cache_whois(PHONE_IP, who.clone());
        registry.request_pairing(&who, "phone", DeviceRole::Interact, "");
        registry
            .approve(
                &who.stable_id,
                Some(DeviceRole::Interact),
                &own_change_requester(),
            )
            .expect("承認");
        let recv = RecvConfig::for_arm(false, STALL);
        let (server, endpoint) = local_endpoint::bind_with_stalls(
            &local_endpoint::EndpointSpec::Loopback,
            Some(SEND_STALL),
            recv.request_stall(),
        )
        .expect("bind");
        let port = endpoint.port().expect("ポート");
        let sup = Arc::new(AcceptSupervisor::new(
            server,
            &endpoint,
            AcceptConfig::for_arm(false),
        ));
        let ctx = Arc::new(DaemonCtx {
            registry: Mutex::new(registry),
            ts_cli: "tailscale".to_string(),
            admin_token: ADMIN_TOKEN.to_string(),
            tmux_socket: "tako-test-3101".to_string(),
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
        let send_cfg = SendConfig::for_arm(false, SEND_STALL).with_recv_stall(recv.request_stall());
        let panics = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let handle = {
            let (sup, shutdown, panics) = (Arc::clone(&sup), Arc::clone(&shutdown), panics.clone());
            std::thread::spawn(move || {
                // 本番の dispatch_one の `/ws` 以外の腕と同じ（送り口 → 本物の handle_request_v2）
                let dispatch = |request: tiny_http::Request| {
                    let _ = crate::remote_http_send::serve(request, &endpoint, &send_cfg, |r| {
                        handle_request_v2(r, &ctx, &app_conn, &pane_mapping, &broadcasters)
                    });
                };
                serve_http_requests(&sup, &shutdown, 2, dispatch, |_, panic| {
                    panics
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(panic)
                })
            })
        };
        Self {
            port,
            panics,
            shutdown,
            handle: Some(handle),
            _scratch: scratch,
        }
    }

    /// 要求の頭（と本文の頭）を送り、`half_close` なら送信側を閉じて、応答の状態コードを返す
    /// （上限のうちに応答の頭が届かなければ None）
    fn send(&self, head: &str, half_close: bool) -> Option<u16> {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        s.set_read_timeout(Some(BUDGET)).expect("read timeout");
        s.write_all(head.as_bytes()).expect("要求の頭を送れる");
        if half_close {
            s.shutdown(Shutdown::Write).expect("送信側を閉じる");
        }
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        // 応答の頭が届くまで読む（相手が閉じる・リセット・上限で抜ける）
        while !out.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
            }
        }
        let text = String::from_utf8_lossy(&out);
        text.strip_prefix("HTTP/1.1 ")
            // 切り出し安全: get は文字境界でなければ None を返す（panic しない）。状態コードは ASCII の 3 桁
            .and_then(|rest| rest.get(..3))
            .and_then(|code| code.parse().ok())
    }

    /// 層①を通る `/api/health`（本文なし）が 200 で答えるか
    fn health(&self) -> Option<u16> {
        self.send(
            &format!(
                "GET /api/health HTTP/1.1\r\nHost: localhost\r\n{}Connection: close\r\n\r\n",
                forwarded()
            ),
            false,
        )
    }

    fn panics(&self) -> Vec<String> {
        self.panics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// serve と同じ形の転送ヘッダ（接続元の検証を通るかは `TAKO_REMOTE_TRUSTED_PEER_NAMES` で決まる）
fn forwarded() -> String {
    format!("X-Forwarded-For: {PHONE_IP}\r\nX-Forwarded-Host: example.tail0000.ts.net\r\n")
}

/// 修正前に落ちた経路（認証の前の断り・層①の後・添付の上限）と、境目の値のすべてで、要求 1 本の後も
/// daemon が生きていて断り（または応答）を返し、続く `/api/health` に 200 で答える
#[test]
fn issue3101_巨大なcontent_lengthの要求の後もdaemonは答え続ける() {
    // env を書き換え、修正前は abort でプロセスごと落ちるので、この 1 本だけの子で走らせる
    if tako_core::run_alone!(issue3101_巨大なcontent_lengthの要求の後もdaemonは答え続ける)
    {
        return;
    }
    std::env::remove_var("TAKO_841_LEGACY");
    std::env::remove_var("TAKO_REMOTE_TRUSTED_PEER_NAMES");
    let d = Daemon::start();
    let fwd = forwarded();

    // ① 認証の前: Origin の不一致で 403（接続元の検証より手前）
    let origin = format!(
        "GET /api/health HTTP/1.1\r\nHost: localhost\r\nOrigin: https://evil.example\r\nContent-Length: {P50}\r\n\r\n"
    );
    assert_eq!(d.send(&origin, true), Some(403), "Origin の不一致の断り");
    // ② 認証の前: 管理 API のトークンの不一致で 401
    let admin = format!(
        "POST /api/admin/pair/approve HTTP/1.1\r\nHost: localhost\r\nX-Tako-Admin: wrong\r\nContent-Length: {P50}\r\n\r\n"
    );
    assert_eq!(
        d.send(&admin, true),
        Some(401),
        "管理トークンの不一致の断り"
    );
    // ③ 認証の前: 接続元の検証で 403（このテストの実行ファイルは信頼名に無い）
    let peer = format!(
        "GET /api/health HTTP/1.1\r\nHost: localhost\r\n{fwd}Content-Length: {P50}\r\n\r\n"
    );
    assert_eq!(d.send(&peer, true), Some(403), "接続元の検証の断り");

    // ここから層①を通す（正規の tailscaled 経由の代理 = 自分の実行ファイル名を信頼名にする。#841 と同じ）
    let own = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .expect("自分の実行ファイル名");
    std::env::set_var("TAKO_REMOTE_TRUSTED_PEER_NAMES", &own);
    assert_eq!(d.health(), Some(200), "層①を通る health");

    // ④ 層①の後: GET にも Content-Length は付けられる（値ごとに 1 本ずつ。境目の両側を含む）
    for (what, len) in [
        ("2^50", P50),
        ("isize::MAX", ISIZE_MAX),
        ("isize::MAX + 1", ISIZE_MAX_PLUS_1),
    ] {
        let req = format!(
            "GET /api/health HTTP/1.1\r\nHost: localhost\r\n{fwd}Content-Length: {len}\r\n\r\n"
        );
        assert_eq!(
            d.send(&req, true),
            Some(200),
            "health（Content-Length {what}）"
        );
        assert_eq!(d.health(), Some(200), "{what} の後の health");
    }
    // ⑤ 本文を送らず送信側も閉じない相手: 捨て読みは受信の期限で終わり、断りの代わりの応答が届く
    let silent = format!(
        "GET /api/health HTTP/1.1\r\nHost: localhost\r\n{fwd}Content-Length: {P50}\r\n\r\n"
    );
    assert_eq!(
        d.send(&silent, false),
        Some(200),
        "受信の期限の後に応答が届く"
    );
    // ⑥ 添付の上限を超える宣言: 受信側を畳んでから 413（#3068）。本文は送らない
    let upload = format!(
        "POST /api/upload HTTP/1.1\r\nHost: localhost\r\n{fwd}Content-Type: multipart/form-data; boundary=x\r\nContent-Length: {P50}\r\n\r\n"
    );
    assert_eq!(d.send(&upload, false), Some(413), "添付の上限の断り");

    assert_eq!(d.health(), Some(200), "最後まで答え続ける");
    assert!(
        d.panics().is_empty(),
        "どの要求でもワーカーが panic しない（修正前は isize::MAX + 1 で capacity overflow）: {:?}",
        d.panics()
    );
    std::env::remove_var("TAKO_REMOTE_TRUSTED_PEER_NAMES");
    std::env::remove_var("TAKO_REMOTE_STATE_DIR");
}
