//! #3068 の受信の期限のテスト（`remote.rs` の子 = 本番の daemon と同じ組み立てで確かめる）。
//!
//! 実の待ち受け（`local_endpoint::bind_with_stalls`。Windows は待ち受けへ受信の期限を当てる）+ 監督
//! （`AcceptSupervisor`）+ ワーカー（`serve_http_requests`）+ 要求の頭の印（`ConnWatch::begin`）+ 受け入れた
//! 接続の見張り（`spawn_watch`）+ 要求の頭の見張り（`remote_http_send::serve` に受信の期限を載せる）+ 本物の
//! 添付の受け口（`handle_upload`）。期限だけはテストの時計に合わせて縮める（本番は 30 秒）。
//! 腕は `RecvConfig::for_arm` と `handle_upload` の `legacy` で、同じテストの中で両方を走らせる。
//!
//! 時間は「待つ上限」と「何も起きないことを見る窓」にだけ使い、実時間を比べる assert は置かない
//! （`tests/test_timing_watchdog.rs`）

use super::*;
use crate::remote_accept::{AcceptConfig, AcceptSupervisor};
use crate::remote_http_recv::{ConnWatch, RecvConfig};
use crate::remote_http_send::SendConfig;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tako_core::test_residue::ScratchDir;

/// テストの受信の期限（本番は 30 秒）
const STALL: Duration = Duration::from_millis(600);
/// 状態を待つ上限（混み合った CI を見込む。満たせば待たない）
const BUDGET: Duration = Duration::from_secs(20);
/// 「期限を過ぎても畳まれない」を見る窓（期限の 3 倍以上）
const QUIET: Duration = Duration::from_millis(2400);
/// 送信の期限（読み切る相手しか使わない）
const SEND_STALL: Duration = Duration::from_secs(10);
/// ペイン 7 の作業ディレクトリへ添付を受ける
const PANE: &str = "7";

type Events = Arc<Mutex<Vec<(String, Value)>>>;

fn wait_until(mut cond: impl FnMut() -> bool, budget: Duration) -> bool {
    let deadline = Instant::now() + budget;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 本番と同じ組み立ての daemon（ワーカー 2 本）
struct Daemon {
    port: u16,
    events: Events,
    cwd: PathBuf,
    _scratch: ScratchDir,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<ServeExit>>,
}

impl Daemon {
    /// `recv_legacy` = 受信の期限の腕（旧 = 当てない・見張らない）、`upload_legacy` = 添付の読みの腕
    fn start(recv_legacy: bool, upload_legacy: bool) -> Self {
        let recv = RecvConfig::for_arm(recv_legacy, STALL);
        let scratch = ScratchDir::new("recv-3068");
        let state = scratch.path().join("state");
        let cwd = scratch.path().join("work");
        std::fs::create_dir_all(&state).expect("状態の置き場");
        std::fs::create_dir_all(&cwd).expect("作業ディレクトリ");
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
        let watch = ConnWatch::new(&endpoint, &recv);
        let events: Events = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        {
            let sink = events.clone();
            crate::remote_http_recv::spawn_watch(watch.clone(), shutdown.clone(), move |e, v| {
                sink.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push((e.to_string(), v))
            });
        }
        let registry = DeviceRegistry::open(&state).expect("レジストリ");
        let ctx = Arc::new(DaemonCtx {
            registry: Mutex::new(registry),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-3068".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: endpoint.clone(),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        });
        let mut mapping = PaneMapping::new();
        mapping
            .pane_info
            .insert(7, json!({ "id": 7, "cwd": cwd.display().to_string() }));
        let pane_mapping = Arc::new(RwLock::new(mapping));
        let device = crate::remote_auth::Device {
            id: "nTEST3068".into(),
            name: "phone".into(),
            login: "user@example.com".into(),
            node_name: "phone.tail0000.ts.net".into(),
            role: DeviceRole::Interact,
            created_at: 0,
            last_seen: 0,
        };
        let send_cfg = SendConfig::for_arm(false, SEND_STALL).with_recv_stall(recv.request_stall());
        let handle = {
            let (sup, shutdown) = (Arc::clone(&sup), Arc::clone(&shutdown));
            std::thread::spawn(move || {
                let dispatch = |request: tiny_http::Request| {
                    // 本番の dispatch_one と同じ: 要求の頭で印を付ける
                    let _busy = watch.begin(request.remote_addr().copied());
                    let path = request.url().split('?').next().unwrap_or("").to_string();
                    if path == "/ws-hold" {
                        // `/ws` と同じ印の付け方（upgrade の前に hold_ws・送り出しが終わるまで持つ）
                        let hold = watch.hold_ws(request.remote_addr().copied());
                        let mut stream =
                            request.upgrade("tako-test", tiny_http::Response::empty(101));
                        std::thread::spawn(move || {
                            let _hold = hold;
                            // 相手から何も読まないまま窓のあいだ待ち、まだ繋がっていることを書いて知らせる
                            std::thread::sleep(QUIET);
                            let _ = stream.write_all(b"alive\n");
                            let _ = stream.flush();
                            let mut sink = [0u8; 16];
                            let _ = stream.read(&mut sink);
                        });
                        return;
                    }
                    crate::remote_http_send::serve(request, &endpoint, &send_cfg, |request| {
                        if path == "/api/upload" {
                            handle_upload(request, &ctx, &device, &pane_mapping, upload_legacy);
                        } else {
                            let _ = crate::remote_http_send::respond(
                                request,
                                tiny_http::Response::from_string("ok"),
                            );
                        }
                    });
                };
                serve_http_requests(&sup, &shutdown, 2, dispatch, |_, _| {})
            })
        };
        Self {
            port,
            events,
            cwd,
            _scratch: scratch,
            shutdown,
            handle: Some(handle),
        }
    }

    fn connect(&self) -> TcpStream {
        let s = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        s.set_read_timeout(Some(BUDGET)).expect("read timeout");
        s
    }

    /// 受け入れた接続の数（unix だけ数えられる。Windows は列挙しない = None）。tiny_http は 1 接続に
    /// fd を 2 本（同じ 4 つ組）持つので、相手の名前で数える
    fn open_conns(&self) -> Option<usize> {
        local_endpoint::can_list_accepted().then(|| {
            local_endpoint::accepted_conns(SocketAddr::from((
                std::net::Ipv4Addr::LOCALHOST,
                self.port,
            )))
            .iter()
            .map(local_endpoint::AcceptedConn::peer)
            .collect::<std::collections::HashSet<_>>()
            .len()
        })
    }

    /// ふつうの要求が答えるか
    fn answers(&self) -> bool {
        let mut s = self.connect();
        if s.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .is_err()
        {
            return false;
        }
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out.starts_with("HTTP/1.1 200")
    }

    /// 見張りが audit へ渡した `http_recv_stall` の行
    fn stall_events(&self) -> Vec<Value> {
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|(e, _)| e == "http_recv_stall")
            .map(|(_, v)| v.clone())
            .collect()
    }

    /// 見張りが最初の要求の頭を待って畳んだ数の合計
    fn reaped_first_head(&self) -> u64 {
        self.stall_events()
            .iter()
            .map(|v| v["first_head"].as_u64().unwrap_or(0))
            .sum()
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

/// 相手が畳むまで読む（Windows は tiny_http が 408 を書いてから閉じる = 読めた分は捨てる）。
/// 上限のうちに EOF / リセットを見たら true
fn closed_by_peer(s: &mut TcpStream, budget: Duration) -> bool {
    let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
    let deadline = Instant::now() + budget;
    let mut buf = [0u8; 1024];
    while Instant::now() < deadline {
        match s.read(&mut buf) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return true,
        }
    }
    false
}

/// まだ開いているか（短く読んで、EOF でもリセットでもなく読むものが無い）
fn still_open(s: &mut TcpStream) -> bool {
    let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
    let mut buf = [0u8; 16];
    matches!(
        s.read(&mut buf),
        Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
    )
}

/// 応答を読み切って（状態コード, 本文）
fn read_response(s: &mut TcpStream) -> (u16, String) {
    let _ = s.set_read_timeout(Some(BUDGET));
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    (status, body)
}

/// PWA と同じ形（`file` → `pane` の順・`FormData`）の本文と境界
fn pwa_body(data: &[u8]) -> (String, Vec<u8>) {
    let boundary = "----tako3068http".to_string();
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"photo.bin\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(
        format!(
            "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"pane\"\r\n\r\n{PANE}\r\n--{boundary}--\r\n"
        )
        .as_bytes(),
    );
    (boundary, body)
}

/// 添付の要求の頭（`content_length` が None なら `Transfer-Encoding: chunked`）
fn upload_head(boundary: &str, content_length: Option<usize>) -> String {
    let length = match content_length {
        Some(n) => format!("Content-Length: {n}\r\n"),
        None => "Transfer-Encoding: chunked\r\n".to_string(),
    };
    format!(
        "POST /api/upload HTTP/1.1\r\nHost: localhost\r\n\
         Content-Type: multipart/form-data; boundary={boundary}\r\n{length}Connection: close\r\n\r\n"
    )
}

fn sample(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn error_of(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"].as_str().map(str::to_string))
        .unwrap_or_else(|| format!("（JSON でない本文: {body}）"))
}

// ---- 要求の頭が届かない接続 -------------------------------------------------------------------

#[test]
fn issue3068_何も送らない接続は期限で畳まれfdが戻りほかの要求は答える() {
    let d = Daemon::start(false, false);
    let mut silent: Vec<TcpStream> = (0..3).map(|_| d.connect()).collect();
    if let Some(n) = d.open_conns() {
        assert!(
            wait_until(|| d.open_conns() == Some(3), BUDGET),
            "何も送らない接続を 3 本受け入れる（{n} 本）"
        );
    }
    // 何も送らない接続が居る間もふつうの要求は答える
    assert!(
        d.answers(),
        "何も送らない接続の最中にふつうの要求が答えない"
    );
    for (i, s) in silent.iter_mut().enumerate() {
        assert!(closed_by_peer(s, BUDGET), "{i} 本目が期限で畳まれない");
    }
    if d.open_conns().is_some() {
        assert!(
            wait_until(|| d.open_conns() == Some(0), BUDGET),
            "畳んだ接続の fd が戻らない（{:?} 本）",
            d.open_conns()
        );
        assert!(
            wait_until(|| d.reaped_first_head() >= 3, BUDGET),
            "見張りが最初の要求の頭を待って畳んだ数が audit に載らない: {:?}",
            d.stall_events()
        );
        let line = d.stall_events()[0].to_string();
        assert!(!line.contains("127.0.0.1"), "相手の名前を載せない: {line}");
    }
    assert!(d.answers(), "畳んだ後もふつうの要求が答える");
}

#[test]
fn issue3068_旧アームは何も送らない接続を期限を過ぎても持ち続ける() {
    let d = Daemon::start(true, true);
    let mut silent: Vec<TcpStream> = (0..2).map(|_| d.connect()).collect();
    if d.open_conns().is_some() {
        assert!(wait_until(|| d.open_conns() == Some(2), BUDGET));
    }
    std::thread::sleep(QUIET);
    for (i, s) in silent.iter_mut().enumerate() {
        assert!(
            still_open(s),
            "{i} 本目: 修正前の形は相手が閉じるまで持ち続ける"
        );
    }
    assert_eq!(d.open_conns().unwrap_or(2), 2, "fd も戻らない");
    assert!(d.stall_events().is_empty());
    assert!(
        d.answers(),
        "ワーカーは塞がない（持ち続けるのは接続ごとのスレッド）"
    );
}

/// ヘッダを少しずつ送り続ける相手も、要求の頭全体の期限で畳む（1 回の読みごとの期限では畳めない形）。
/// Windows は見張りが無く 1 回の読みごとの期限なので対象外（既知の制約）
#[cfg(unix)]
#[test]
fn issue3068_ヘッダを少しずつ送り続ける相手も期限で畳む() {
    let d = Daemon::start(false, false);
    let mut s = d.connect();
    s.write_all(b"GET /health HTTP/1.1\r\n").expect("頭の 1 行");
    let _ = s.set_read_timeout(Some(STALL / 3));
    let deadline = Instant::now() + BUDGET;
    let mut closed = false;
    let mut buf = [0u8; 64];
    while Instant::now() < deadline {
        if s.write_all(b"X").is_err() {
            closed = true;
            break;
        }
        match s.read(&mut buf) {
            Ok(0) => {
                closed = true;
                break;
            }
            Err(e)
                if !matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                closed = true;
                break;
            }
            _ => {}
        }
    }
    assert!(
        closed,
        "期限より短い間隔で 1 バイトずつ送り続ける相手が畳まれない"
    );
}

#[test]
fn issue3068_keep_aliveで次の要求を送らない相手も期限で畳む() {
    let d = Daemon::start(false, false);
    let mut s = d.connect();
    s.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .expect("1 本目");
    // 応答（"ok" の 2 バイト）を読み切る
    let mut got = Vec::new();
    let mut buf = [0u8; 256];
    while !String::from_utf8_lossy(&got).ends_with("ok") {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    }
    assert!(String::from_utf8_lossy(&got).starts_with("HTTP/1.1 200"));
    assert!(
        closed_by_peer(&mut s, BUDGET),
        "keep-alive で 2 本目を送らない相手が期限で畳まれない"
    );
}

/// 何も送らない `/ws` の購読（正しい形）は期限より長く開いても畳まない
#[test]
fn issue3068_wsの購読は何も送らなくても期限で畳まない() {
    let d = Daemon::start(false, false);
    let mut s = d.connect();
    s.write_all(
        b"GET /ws-hold HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: tako-test\r\n\r\n",
    )
    .expect("upgrade");
    let mut got = Vec::new();
    let mut buf = [0u8; 256];
    // 101 の頭の後、窓（期限の 4 倍）を過ぎてから届く "alive" まで読む（畳まれれば EOF で抜ける）
    while !String::from_utf8_lossy(&got).contains("alive") {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    }
    let text = String::from_utf8_lossy(&got);
    assert!(text.starts_with("HTTP/1.1 101"), "{text}");
    assert!(
        text.contains("alive"),
        "何も送らない /ws の購読が期限で畳まれた: {text:?}"
    );
    assert_eq!(d.reaped_first_head(), 0, "{:?}", d.stall_events());
}

// ---- 添付の本文（`POST /api/upload`）------------------------------------------------------------

/// 本文を途中で止めた添付: 新しい形は受信の期限で 408 と理由を返し、audit に 1 行（パス・トークンを載せない）。
/// 期限を当てたまま添付の読みだけ修正前の形にすると、期限の誤りが本文の終わりに化けて「pane が要る」の 400 になる
#[test]
fn issue3068_本文を止めた添付は408で理由を返し見当違いの断りにならない() {
    let data = sample(64 * 1024);
    let (boundary, body) = pwa_body(&data);
    for upload_legacy in [false, true] {
        let d = Daemon::start(false, upload_legacy);
        let mut s = d.connect();
        s.write_all(upload_head(&boundary, Some(body.len())).as_bytes())
            .expect("頭");
        // 切り出し安全: body は Vec<u8>（バイト列。文字列ではない）で 64 KB を超える
        s.write_all(&body[..4096]).expect("本文の頭だけ");
        let (status, resp) = read_response(&mut s);
        let error = error_of(&resp);
        if upload_legacy {
            assert_eq!(
                (status, error),
                (400, crate::RemoteRefusal::UploadPaneRequired.to_string()),
                "修正前の読みは期限の誤りを本文の終わりにして「pane が要る」になる"
            );
        } else {
            // 断りに載る秒: unix は引き当てたソケットに当たっている期限（このテストの 600ms → 1 秒）。Windows は
            // 接続を引き当てないので daemon の設定の値（本番は待ち受けへ当てた値と同じ起動時の設定。このテストは
            // 待ち受けへ短い期限を直に渡すので設定の 30 秒と食い違う = CI の Windows で実測）
            let stall = if cfg!(unix) {
                STALL
            } else {
                crate::remote_http_recv::RecvConfig::current().stall
            };
            let secs = stall.as_millis().div_ceil(1000) as u64;
            assert_eq!(
                (status, error),
                (
                    408,
                    crate::RemoteRefusal::UploadBodyStalled { secs }.to_string()
                )
            );
        }
        assert!(
            !d.cwd.join(tako_core::uploads::DIR_NAME).exists(),
            "止まった添付は保存しない"
        );
    }
}

/// Content-Length より手前で相手が閉じた添付は 400（途中で切れた本文を本文の終わりとして読まない）
#[test]
fn issue3068_content_lengthに足りない添付は400() {
    let data = sample(32 * 1024);
    let (boundary, body) = pwa_body(&data);
    let d = Daemon::start(false, false);
    let mut s = d.connect();
    s.write_all(upload_head(&boundary, Some(body.len() + 100)).as_bytes())
        .expect("頭");
    s.write_all(&body).expect("本文（100 バイト足りない）");
    s.shutdown(std::net::Shutdown::Write).expect("送り終える");
    let (status, resp) = read_response(&mut s);
    assert_eq!(
        (status, error_of(&resp)),
        (
            400,
            crate::RemoteRefusal::UploadBodyIncomplete {
                expected: body.len() as u64 + 100,
                received: body.len() as u64,
            }
            .to_string()
        )
    );
    assert!(!d.cwd.join(tako_core::uploads::DIR_NAME).exists());
}

/// Content-Length の無い本文（chunked）で上限を 1 バイト超えた添付は 413。修正前は上限で読みを打ち切って
/// 判定が真にならず、切れた本文を multipart として読んで別の断り（「pane が要る」）になっていた
#[test]
fn issue3068_chunkedで上限を1バイト超えた添付は413() {
    let max = tako_core::uploads::MAX_BYTES as usize;
    // 本文全体が上限 + 1 バイトになるようにファイルの大きさを決める
    let (boundary, probe) = pwa_body(&[]);
    let data = sample(max + 1 - probe.len());
    let (_, body) = pwa_body(&data);
    assert_eq!(body.len(), max + 1);
    for upload_legacy in [false, true] {
        let d = Daemon::start(false, upload_legacy);
        let mut s = d.connect();
        s.write_all(upload_head(&boundary, None).as_bytes())
            .expect("頭");
        let writer = {
            let mut w = s.try_clone().expect("複製");
            let body = body.clone();
            std::thread::spawn(move || {
                let _ = w.write_all(format!("{:x}\r\n", body.len()).as_bytes());
                let _ = w.write_all(&body);
                let _ = w.write_all(b"\r\n0\r\n\r\n");
            })
        };
        let (status, resp) = read_response(&mut s);
        let _ = s.shutdown(std::net::Shutdown::Both);
        let _ = writer.join();
        let error = error_of(&resp);
        if upload_legacy {
            assert_ne!(status, 413, "修正前は上限の判定が真にならない: {error}");
        } else {
            assert_eq!(
                (status, error),
                (
                    413,
                    crate::RemoteRefusal::UploadTooLarge(
                        tako_core::uploads::MAX_BYTES / (1024 * 1024)
                    )
                    .to_string()
                )
            );
        }
    }
}

/// PWA と同じ形のふつうの添付（`file` → `pane`・Content-Length つき）は修正の前後で同じく保存される
#[test]
fn issue3068_pwaと同じ形のふつうの添付は保存される() {
    let data = sample(48 * 1024);
    let (boundary, body) = pwa_body(&data);
    for upload_legacy in [false, true] {
        let d = Daemon::start(false, upload_legacy);
        let mut s = d.connect();
        s.write_all(upload_head(&boundary, Some(body.len())).as_bytes())
            .expect("頭");
        s.write_all(&body).expect("本文");
        let (status, resp) = read_response(&mut s);
        assert_eq!(status, 200, "{resp}");
        let v: Value = serde_json::from_str(&resp).expect("JSON");
        let path = v["path"].as_str().expect("path");
        assert_eq!(
            std::fs::read(d.cwd.join(path)).expect("保存したファイル"),
            data,
            "legacy={upload_legacy}"
        );
    }
}
