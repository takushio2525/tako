//! #3110 の `Transfer-Encoding` 付きの要求の断りのテスト（`remote.rs` の子 = 本番の daemon と同じ組み立てで確かめる）。
//!
//! 実の待ち受け（`local_endpoint::bind_with_stalls`）+ 監督（`AcceptSupervisor`）+ ワーカー 2 本
//! （`serve_http_requests`）+ 送り口（`remote_http_send::serve`）+ 本物の `handle_request_v2`。接続元の検証（#841）は
//! 自分の実行ファイル名を信頼名にして通す（正規の前段からの接続と同じ扱い）。
//!
//! 腕は `TAKO_3110_LEGACY`（A/B の門 `http_transfer_encoding::issue3110_legacy`）で**要求ごと**に決まるので、
//! 同じ daemon へ両方の腕を流せる。env を書き換えるので、各テストは `run_alone!` の子で走らせる。
//!
//! 足場の [`Daemon`] は #3123 のテスト（`device_change_audit_tests`）も使う。
//!
//! 時間は「待つ上限」にだけ使い、実時間を比べる assert は置かない（`tests/test_timing_watchdog.rs`）

use super::*;
use crate::http_transfer_encoding::ISSUE3110_LEGACY_ENV;
use crate::remote_accept::{AcceptConfig, AcceptSupervisor};
use crate::remote_http_recv::RecvConfig;
use crate::remote_http_send::SendConfig;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use tako_core::test_residue::ScratchDir;

/// 受信・送信の期限（届けば待たない）
const STALL: Duration = Duration::from_secs(10);
/// 応答を待つ上限（混み合った CI を見込む。相手が閉じれば待たない）
const BUDGET: Duration = Duration::from_secs(20);
pub(super) const HOST: &str = "example.tail0000.ts.net";
pub(super) const ADMIN_TOKEN: &str = "test-admin-token";
/// 登録済みの端末（Admin）
pub(super) const ADMIN_IP: &str = "100.64.0.7";
pub(super) const ADMIN_ID: &str = "nTEST3110A";
/// 登録済みの端末（Observe）
pub(super) const OBSERVER_IP: &str = "100.64.0.8";
pub(super) const OBSERVER_ID: &str = "nTEST3110B";
/// tailnet のノードだが登録していない
pub(super) const STRANGER_IP: &str = "100.64.0.9";
pub(super) const STRANGER_ID: &str = "nTEST3110C";
/// 添付を受けるペイン
const PANE: u64 = 7;

fn node(id: &str, name: &str) -> crate::tailscale::WhoisInfo {
    crate::tailscale::WhoisInfo {
        stable_id: id.to_string(),
        node_name: format!("{name}.tail0000.ts.net"),
        hostname: name.to_string(),
        login: "user@example.com".to_string(),
    }
}

/// 本番と同じ組み立ての daemon（ワーカー 2 本）
pub(super) struct Daemon {
    pub(super) port: u16,
    ctx: Arc<DaemonCtx>,
    cwd: std::path::PathBuf,
    panics: Arc<Mutex<Vec<String>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<ServeExit>>,
    scratch: ScratchDir,
}

impl Daemon {
    /// state の置き場と信頼名を env で渡すので、`run_alone!` の子の中でだけ呼ぶ
    pub(super) fn start() -> Self {
        tako_core::test_child::assert_alone("transfer_encoding_tests::Daemon::start");
        let scratch = ScratchDir::new("transfer-encoding-3110");
        std::env::set_var("TAKO_REMOTE_STATE_DIR", scratch.as_os_str());
        std::env::remove_var("TAKO_841_LEGACY");
        std::env::remove_var(ISSUE3110_LEGACY_ENV);
        // 正規の前段（tailscale serve）からの接続と同じく接続元の検証を通す（#841 のテストと同じ）
        let own = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .expect("自分の実行ファイル名");
        std::env::set_var("TAKO_REMOTE_TRUSTED_PEER_NAMES", &own);

        let mut registry = DeviceRegistry::open(scratch.path()).expect("レジストリ");
        for (ip, id, name, role) in [
            (ADMIN_IP, ADMIN_ID, "admin", Some(DeviceRole::Admin)),
            (
                OBSERVER_IP,
                OBSERVER_ID,
                "observer",
                Some(DeviceRole::Observe),
            ),
            (STRANGER_IP, STRANGER_ID, "stranger", None),
        ] {
            let who = node(id, name);
            registry.cache_whois(ip, who.clone());
            if let Some(role) = role {
                registry.request_pairing(&who, name, role, "");
                registry
                    .approve(id, Some(role), &own_change_requester())
                    .expect("承認");
            }
        }
        let recv = RecvConfig::for_arm(false, STALL);
        let (server, endpoint) = local_endpoint::bind_with_stalls(
            &local_endpoint::EndpointSpec::Loopback,
            Some(STALL),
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
            tmux_socket: "tako-test-3110".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: format!("https://{HOST}"),
            expected_host: HOST.to_string(),
            endpoint: endpoint.clone(),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        });
        let cwd = scratch.path().join("work");
        std::fs::create_dir_all(&cwd).expect("ペインの作業ディレクトリ");
        let mut mapping = PaneMapping::new();
        mapping.pane_info.insert(
            PANE,
            json!({ "id": PANE, "cwd": cwd.display().to_string() }),
        );
        let pane_mapping = Arc::new(RwLock::new(mapping));
        let app_conn = Arc::new(RwLock::new(AppConnection::new()));
        let broadcasters = new_broadcaster_map();
        let send_cfg = SendConfig::for_arm(false, STALL).with_recv_stall(recv.request_stall());
        let panics = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let handle = {
            let (sup, shutdown, panics, ctx) = (
                Arc::clone(&sup),
                Arc::clone(&shutdown),
                panics.clone(),
                Arc::clone(&ctx),
            );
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
            ctx,
            cwd,
            panics,
            shutdown,
            handle: Some(handle),
            scratch,
        }
    }

    fn connect(&self) -> TcpStream {
        let s = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        s.set_read_timeout(Some(BUDGET)).expect("read timeout");
        s
    }

    /// 要求を書き（書き込みは別のスレッド = 相手が読まずに畳んでも止まらない）、相手が閉じるか上限まで読んだ
    /// 応答のバイト列を返す
    fn exchange(&self, raw: Vec<u8>) -> String {
        let s = self.connect();
        let mut w = s.try_clone().expect("書き手");
        let writer = std::thread::spawn(move || {
            // 相手が先に畳めば書き込みは失敗する（それで正しい）
            let _ = w.write_all(&raw);
        });
        let out = read_to_close(s);
        let _ = writer.join();
        out
    }

    /// 応答の頭が届くまで読み、最初の状態コードを返す（相手が閉じない形 = Windows でも使える）
    pub(super) fn first_status(&self, raw: &str) -> Option<u16> {
        let mut s = self.connect();
        s.write_all(raw.as_bytes()).expect("要求を送れる");
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        while !out.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
            }
        }
        statuses(&String::from_utf8_lossy(&out)).first().copied()
    }

    /// 登録済みの端末の ID（並べて返す）
    pub(super) fn device_ids(&self) -> Vec<String> {
        let reg = self.ctx.registry.lock().expect("レジストリ");
        let mut ids: Vec<String> = reg.devices().iter().map(|d| d.id.clone()).collect();
        ids.sort();
        ids
    }

    /// audit.log の全文
    pub(super) fn audit_log(&self) -> String {
        std::fs::read_to_string(crate::remote_auth::audit_log_path(self.scratch.path()))
            .unwrap_or_default()
    }

    /// audit.log の `event` の行数
    fn audited(&self, event: &str) -> usize {
        self.audit_log()
            .lines()
            .filter(|l| l.contains(&format!("\"{event}\"")))
            .count()
    }

    pub(super) fn panics(&self) -> Vec<String> {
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
        // env は `run_alone!` の子のプロセスと一緒に消える（ここで戻さない）
    }
}

/// 相手が閉じるか上限まで読む
fn read_to_close(mut s: TcpStream) -> String {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 応答の状態行の状態コード（届いた順）
fn statuses(text: &str) -> Vec<u16> {
    text.match_indices("HTTP/1.1 ")
        .filter_map(|(at, m)| {
            text.get(at + m.len()..at + m.len() + 3)
                .and_then(|code| code.parse().ok())
        })
        .collect()
}

/// serve と同じ形の転送ヘッダ（接続元の検証を通るかは `TAKO_REMOTE_TRUSTED_PEER_NAMES` で決まる）
pub(super) fn forwarded(ip: &str) -> String {
    format!("X-Forwarded-For: {ip}\r\nX-Forwarded-Host: {HOST}\r\n")
}

/// 終わりの印の無い chunk 1 つ（`<大きさ>\r\n<中身>\r\n`）
#[cfg(unix)]
fn one_chunk_body(data: &[u8]) -> Vec<u8> {
    let mut out = format!("{:x}\r\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
    out
}

/// 本文 `body` を 1 つの chunk にした `Transfer-Encoding: chunked` の本文
#[cfg(unix)]
fn one_chunk(body: &[u8]) -> Vec<u8> {
    let mut out = format!("{:x}\r\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out.extend_from_slice(b"\r\n0\r\n\r\n");
    out
}

/// 本文の読みの上限（`MAX_BODY_BYTES`）を超える chunked の本文で、上限の後ろに別の要求（Observe の端末の取り消し）
/// を置いた `POST /api/pair`（未登録のノードから）。修正前は上限まで読んで断った後、読み残しが同じ接続の次の
/// 要求として捌かれた
#[cfg(unix)]
fn chunked_pair_with_trailing_request() -> Vec<u8> {
    let inner_body = format!(r#"{{"device_id":"{OBSERVER_ID}"}}"#);
    let inner = format!(
        "POST /api/devices/revoke HTTP/1.1\r\nHost: localhost\r\n{}Content-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{inner_body}",
        forwarded(ADMIN_IP),
        inner_body.len()
    );
    let limit = usize::try_from(MAX_BODY_BYTES).expect("上限は usize に収まる");
    let mut body = br#"{"name":""#.to_vec();
    body.resize(limit, b'a');
    body.extend_from_slice(inner.as_bytes());
    let mut raw = format!(
        "POST /api/pair HTTP/1.1\r\nHost: localhost\r\n{}Content-Type: application/json\r\n\
         Transfer-Encoding: chunked\r\n\r\n",
        forwarded(STRANGER_IP)
    )
    .into_bytes();
    raw.extend_from_slice(&one_chunk(&body));
    raw
}

/// 受け入れ条件 1: chunked の本文の読み残しが同じ接続の次の要求として読まれない。
/// 修正後は断りが 1 本だけ返って接続が閉じ、登録は変わらない。修正前（`TAKO_3110_LEGACY=1`）は応答が 2 本返り、
/// 読み残しの要求（端末の取り消し）が捌かれて登録が変わる。
/// 断った接続を畳むのは受け入れた接続を引き当てられる unix だけ（Windows は `Connection: close` だけ）
#[cfg(unix)]
#[test]
fn issue3110_chunkedの読み残しが次の要求として読まれない() {
    if tako_core::run_alone!(issue3110_chunkedの読み残しが次の要求として読まれない)
    {
        return;
    }
    let d = Daemon::start();
    let all = vec![ADMIN_ID.to_string(), OBSERVER_ID.to_string()];
    assert_eq!(d.device_ids(), all, "前提: 2 台が登録済み");

    // 修正後: 断り（411）だけが返って接続が閉じる。登録は変わらない
    let fixed = d.exchange(chunked_pair_with_trailing_request());
    assert_eq!(
        statuses(&fixed),
        vec![411],
        "応答は断りの 1 本だけ: {fixed:.400}"
    );
    assert!(
        fixed.contains("\r\nConnection: close\r\n"),
        "断りは接続を使い回させない: {fixed:.400}"
    );
    assert!(
        fixed.contains("Transfer-Encoding"),
        "断りの本文は理由を言う: {fixed:.400}"
    );
    assert_eq!(d.device_ids(), all, "読み残しの要求は捌かれない");
    assert_eq!(d.audited("http_transfer_encoding_refused"), 1);
    assert_eq!(d.audited("device_revoked"), 0);

    // 修正前の形: 上限まで読んで断った後、読み残しが同じ接続の次の要求として捌かれる
    std::env::set_var(ISSUE3110_LEGACY_ENV, "1");
    let legacy = d.exchange(chunked_pair_with_trailing_request());
    std::env::remove_var(ISSUE3110_LEGACY_ENV);
    assert_eq!(
        statuses(&legacy),
        vec![400, 200],
        "修正前は読み残しの要求にも答える: {legacy:.400}"
    );
    assert_eq!(
        d.device_ids(),
        vec![ADMIN_ID.to_string()],
        "修正前は読み残しの要求で登録が変わる"
    );
    assert_eq!(d.audited("device_revoked"), 1);
    assert!(d.panics().is_empty(), "{:?}", d.panics());
}

/// 受け入れ条件 2 の daemon 側: 断った後の同じ接続はもう読まれない（相手が閉じる・後から書いた要求は捌かれない）
#[cfg(unix)]
#[test]
fn issue3110_断った後の同じ接続の要求は捌かれない() {
    if tako_core::run_alone!(issue3110_断った後の同じ接続の要求は捌かれない) {
        return;
    }
    let d = Daemon::start();
    let all = vec![ADMIN_ID.to_string(), OBSERVER_ID.to_string()];
    let mut s = d.connect();
    let head = format!(
        "POST /api/pair HTTP/1.1\r\nHost: localhost\r\n{}Content-Type: application/json\r\n\
         Transfer-Encoding: chunked\r\n\r\n",
        forwarded(STRANGER_IP)
    );
    s.write_all(head.as_bytes()).expect("要求の頭を送れる");
    // 断りの後に相手が閉じる（本文を待たない）
    let first = read_to_close(s.try_clone().expect("読み手"));
    assert_eq!(statuses(&first), vec![411], "{first:.400}");
    // 同じ接続へ後から書いた要求（端末の取り消し）は捌かれない
    let body = format!(r#"{{"device_id":"{OBSERVER_ID}"}}"#);
    let later = format!(
        "POST /api/devices/revoke HTTP/1.1\r\nHost: localhost\r\n{}Content-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{body}",
        forwarded(ADMIN_IP),
        body.len()
    );
    let _ = s.write_all(later.as_bytes());
    let after = read_to_close(s);
    assert!(
        statuses(&after).is_empty(),
        "後から書いた要求に答えた: {after:.400}"
    );
    assert_eq!(d.device_ids(), all);
    // 別の接続の要求には今までどおり答える
    let health = format!(
        "GET /api/health HTTP/1.1\r\nHost: localhost\r\n{}Connection: close\r\n\r\n",
        forwarded(ADMIN_IP)
    );
    assert_eq!(d.first_status(&health), Some(200));
    assert!(d.panics().is_empty(), "{:?}", d.panics());
}

/// 本文を送り続けている相手にも断り（411）が届く。macOS は受信側を畳んだ後に届いたデータへ RST を返し、
/// その後の書き込みは相手に届かない（先に書いた分は RST の後も相手が読める = 実測）。受信側を畳んでから書く形だと、
/// 本文がまだ届いている間の断りは相手に何も届かなかった（全体のテストの負荷の下で MCP 側が `[]` で落ちた）。
/// 畳んでから書くまでの間はマイクロ秒なので、このテストは負荷の無い実行では古い順でも通りうる（順は番犬
/// `issue3110_transfer_encoding_watchdog` が字面で固定する）。ここで見るのは今の順で断りが届くこと
#[cfg(unix)]
#[test]
fn issue3110_本文を送り続ける相手にも断りが届く() {
    if tako_core::run_alone!(issue3110_本文を送り続ける相手にも断りが届く) {
        return;
    }
    let d = Daemon::start();
    let s = d.connect();
    let mut w = s.try_clone().expect("書き手");
    let head = format!(
        "POST /api/pair HTTP/1.1\r\nHost: localhost\r\n{}Content-Type: application/json\r\n\
         Transfer-Encoding: chunked\r\n\r\n",
        forwarded(STRANGER_IP)
    );
    let writer = std::thread::spawn(move || {
        if w.write_all(head.as_bytes()).is_err() {
            return;
        }
        // 相手が畳むまで chunk を送り続ける（上限 64 MiB。負荷にならない 1 本の接続）
        let chunk = one_chunk_body(&[b'a'; 16 * 1024]);
        for _ in 0..4096 {
            if w.write_all(&chunk).is_err() {
                return;
            }
        }
    });
    let out = read_to_close(s);
    let _ = writer.join();
    assert_eq!(
        statuses(&out),
        vec![411],
        "本文を送り続ける相手にも断りが届く: {out:.400}"
    );
    assert!(d.panics().is_empty(), "{:?}", d.panics());
}

/// エッジケース: ヘッダの形・経路・他の断りとの順を問わず、`Transfer-Encoding` があれば最初に 411 で断る
/// （本文は送らない = 相手が畳まない Windows でも読み残しが無い）。登録は変わらず、続く要求に答える
#[test]
fn issue3110_ヘッダの形と経路を問わず最初に断る() {
    if tako_core::run_alone!(issue3110_ヘッダの形と経路を問わず最初に断る) {
        return;
    }
    let d = Daemon::start();
    let all = vec![ADMIN_ID.to_string(), OBSERVER_ID.to_string()];
    let fwd_admin = forwarded(ADMIN_IP);
    let fwd_stranger = forwarded(STRANGER_IP);
    let cases: Vec<(&str, String)> = vec![
        (
            "Transfer-Encoding と Content-Length の両方",
            format!(
                "POST /api/pair HTTP/1.1\r\nHost: localhost\r\n{fwd_stranger}Content-Type: application/json\r\n\
                 Content-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\n"
            ),
        ),
        (
            "値が空",
            format!(
                "POST /api/pair HTTP/1.1\r\nHost: localhost\r\n{fwd_stranger}Transfer-Encoding:\r\n\r\n"
            ),
        ),
        (
            "名前が小文字・値が chunked 以外",
            format!(
                "POST /api/pair HTTP/1.1\r\nHost: localhost\r\n{fwd_stranger}transfer-encoding: gzip\r\n\r\n"
            ),
        ),
        (
            "大文字・2 本",
            format!(
                "POST /api/pair HTTP/1.1\r\nHost: localhost\r\n{fwd_stranger}TRANSFER-ENCODING: chunked\r\n\
                 Transfer-Encoding: chunked\r\n\r\n"
            ),
        ),
        (
            "/ws の upgrade（`/ws` の腕へ回さない）",
            format!(
                "GET /ws?pane={PANE} HTTP/1.1\r\nHost: localhost\r\n{fwd_admin}Upgrade: websocket\r\n\
                 Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
                 Sec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: {WS_PROTOCOL}\r\n\
                 Transfer-Encoding: chunked\r\n\r\n"
            ),
        ),
        (
            "管理 API（正しい管理トークンでも先に断る）",
            format!(
                "POST /api/admin/pair/approve HTTP/1.1\r\nHost: localhost\r\nX-Tako-Admin: {ADMIN_TOKEN}\r\n\
                 Transfer-Encoding: chunked\r\n\r\n"
            ),
        ),
        (
            "Origin の不一致より先",
            "POST /api/pair HTTP/1.1\r\nHost: localhost\r\nOrigin: https://evil.example\r\n\
             Transfer-Encoding: chunked\r\n\r\n"
                .to_string(),
        ),
    ];
    for (what, raw) in &cases {
        assert_eq!(d.first_status(raw), Some(411), "{what}");
    }
    assert_eq!(d.device_ids(), all, "登録は変わらない");
    assert_eq!(d.audited("http_transfer_encoding_refused"), cases.len());
    // 修正前の形では同じ要求を断らない（Origin の不一致は 403 のまま）
    std::env::set_var(ISSUE3110_LEGACY_ENV, "1");
    let origin = &cases.last().expect("Origin の行").1;
    assert_eq!(d.first_status(origin), Some(403), "修正前は Origin の断り");
    std::env::remove_var(ISSUE3110_LEGACY_ENV);
    let health = format!(
        "GET /api/health HTTP/1.1\r\nHost: localhost\r\n{fwd_admin}Connection: close\r\n\r\n"
    );
    assert_eq!(d.first_status(&health), Some(200), "続く要求に答える");
    assert!(d.panics().is_empty(), "{:?}", d.panics());
}

/// 受け入れ条件 3: `Content-Length` の正規の要求（JSON・multipart の添付）は今までどおり通る
#[test]
fn issue3110_content_lengthのjsonと添付は今までどおり通る() {
    if tako_core::run_alone!(issue3110_content_lengthのjsonと添付は今までどおり通る) {
        return;
    }
    let d = Daemon::start();
    // JSON（PWA の `JSON.stringify` の本文 = 長さが決まる）: 未登録のノードのペアリング依頼
    let pair = r#"{"name":"stranger","role":"observe"}"#;
    let raw = format!(
        "POST /api/pair HTTP/1.1\r\nHost: localhost\r\n{}Content-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{pair}",
        forwarded(STRANGER_IP),
        pair.len()
    );
    let out = d.exchange(raw.into_bytes());
    assert_eq!(statuses(&out), vec![200], "{out:.400}");
    assert!(
        d.ctx
            .registry
            .lock()
            .expect("レジストリ")
            .pending()
            .iter()
            .any(|p| p.device_id == STRANGER_ID),
        "ペアリングの依頼が届いた"
    );
    // multipart（PWA の `FormData` = 長さが決まる）: Admin の端末からペインへの添付
    let boundary = "----tako3110boundary";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"note.txt\"\r\n\
         Content-Type: application/octet-stream\r\n\r\nhello-3110\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"pane\"\r\n\r\n{PANE}\r\n\
         --{boundary}--\r\n"
    );
    let raw = format!(
        "POST /api/upload HTTP/1.1\r\nHost: localhost\r\n{}\
         Content-Type: multipart/form-data; boundary={boundary}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        forwarded(ADMIN_IP),
        body.len()
    );
    let out = d.exchange(raw.into_bytes());
    assert_eq!(statuses(&out), vec![200], "{out:.400}");
    let stored = d.cwd.join(tako_core::uploads::DIR_NAME).join("note.txt");
    assert_eq!(
        std::fs::read_to_string(&stored).expect("添付が置かれた"),
        "hello-3110"
    );
    assert_eq!(d.audited("http_transfer_encoding_refused"), 0);
    assert!(d.panics().is_empty(), "{:?}", d.panics());
}
