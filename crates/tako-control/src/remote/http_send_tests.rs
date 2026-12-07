//! #3056 の `/ws` 以外の HTTP 応答の送信の期限のテスト（`remote.rs` の子 = HTTP ワーカーの本体
//! `serve_http_requests` と応答の書き手 `respond` を直に使う）。
//!
//! 本番の daemon と同じ組み立てで確かめる: 実の待ち受け（`local_endpoint::bind_with_send_stall`）+ ワーカー
//! （`serve_http_requests`）+ 要求の頭の見張り（`remote_http_send::serve`）+ 本物のファイル API
//! （`remote_files::handle_files_request`）。ワーカーは **1 本**（= 止まった応答 1 本で daemon 全体が止まる構成）。
//! 腕は `SendConfig::for_arm` で両方を同じテストの中で走らせる。期限だけはテストの時計に合わせて縮める
//! （本番は 30 秒。意味は同じ「送信が 1 バイトも進まない時間の上限」）。
//!
//! 修正前の腕（`legacy = true`）で「ワーカーが戻らない」を確かめるのは unix だけ: Windows は #3047 で待ち受けに
//! 当てた期限を受け入れた接続が受け継ぐので、#3056 の前から期限が効いている（ここで変えない振る舞い）

use super::*;
use crate::remote_http_send::{self as send, SendConfig, Stalled};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// テストの送信の期限（読まない相手を見切らせる形）
const TEST_STALL: Duration = Duration::from_millis(300);
/// 読み切る相手しか使わない形の期限（混み合った CI で読み手のスレッドが待たされても見切らない長さ）
const READER_STALL: Duration = Duration::from_secs(10);
/// 新しい形で「ほかの要求が答える」を待つ上限（期限より桁で長い）
const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// 修正前の形で「ほかの要求が答えない」を見る窓（期限の 10 倍。止まったワーカーを戻すものは何も無いので
/// 窓の長さに依らず答えない）。修正前の形を見るのは unix だけ（Windows は #3047 から期限が効いている）
#[cfg(unix)]
const STUCK_WINDOW: Duration = Duration::from_secs(3);
/// `/api/files/content` の本文（上限 512 KB の内側）。JSON で 2 バイトに膨らむ文字だけで組むので応答は約 2 倍になり、
/// 読まない相手へ macOS のループバックが受け持つ量（実測で約 450〜550 KB。送信のバッファが自動で広がる）を超える
const CONTENT_BYTES: usize = 480 * 1024;
/// ダウンロード（`respond_file`）の本文
const DOWNLOAD_BYTES: usize = 4 * 1024 * 1024;
/// ゆっくり読む相手へ送る本文。ループバックが受け持つ量（約 450〜550 KB）の 3 倍 = 最初の数回の休みのあいだ
/// 送り手は窓が開くのを待って止まる（止まっている時間の合計が期限を超える）
const SLOW_BYTES: usize = 1536 * 1024;
/// ゆっくり読む相手が 1 回の休みまでに読むバイト数
const SLOW_STEP: usize = 192 * 1024;
/// ゆっくり読む相手の休み（期限 `SLOW_STALL` より短い = その間も送信は進む）
const SLOW_PAUSE: Duration = Duration::from_millis(500);
/// ゆっくり読む相手の形の期限。休みとの差（1 秒）を混み合った CI のスケジューリングの遅れより十分大きくとる
/// （休みと期限が近いと、読み手のスレッドが待たされた回に見切られる = CI の macOS で 180ms / 300ms が一度落ちた）
const SLOW_STALL: Duration = Duration::from_millis(1500);
/// Range とダウンロードの見比べに使う本文
const CLIP_BYTES: usize = 300 * 1024;
/// 読まない相手の受信のバッファ（小さくして、送り手の側で早く詰まらせる）
#[cfg(unix)]
const TINY_RCVBUF: libc::c_int = 4096;

/// 決まった中身のテキスト（JSON で 2 バイトの `\"` / `\\` / `\n` に膨らむ文字だけの ASCII）
fn text_body(len: usize) -> Vec<u8> {
    let line = b"\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\"\\\n";
    line.iter().copied().cycle().take(len).collect()
}

/// 決まった中身のバイト列（全 256 値を含む）
fn binary_body(len: usize, salt: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(salt))
        .collect()
}

/// 本番の daemon と同じ組み立ての HTTP サーバー（ワーカー 1 本）
struct TestDaemon {
    port: u16,
    root_id: String,
    shutdown: Arc<AtomicBool>,
    stalls: Arc<Mutex<Vec<Stalled>>>,
    worker: Option<std::thread::JoinHandle<()>>,
    files: Vec<(&'static str, Vec<u8>)>,
    _dir: tako_core::test_residue::ScratchDir,
}

impl TestDaemon {
    /// ワーカー 1 本（止まった応答 1 本で daemon 全体が止まる構成）
    fn start(cfg: SendConfig) -> Self {
        Self::start_with(cfg, 1)
    }

    fn start_with(cfg: SendConfig, workers: usize) -> Self {
        let dir = tako_core::test_residue::ScratchDir::new("i3056-http-send");
        let root = dir.path().join("root");
        std::fs::create_dir_all(&root).expect("root");
        let files = vec![
            ("big.txt", text_body(CONTENT_BYTES)),
            ("movie.bin", binary_body(DOWNLOAD_BYTES, 7)),
            ("slow.bin", binary_body(SLOW_BYTES, 3)),
            ("clip.mp4", binary_body(CLIP_BYTES, 11)),
        ];
        for (name, body) in &files {
            std::fs::write(root.join(name), body).expect("本文を書ける");
        }
        let payload = json!({
            "tabs": [{ "tab": 1, "title": "t", "roots": [root.display().to_string()] }]
        });
        let root_id = crate::remote_files::roots_from_payload(&payload)
            .first()
            .expect("ルートが 1 件組める")
            .id
            .clone();
        // 待ち受けの期限は本番（`local_endpoint::bind`）と同じ口で決める（当てるのは Windows だけ）。値だけ縮める
        let listener_stall = crate::remote_ws_feed::listener_send_stall().map(|_| cfg.stall);
        let (server, ep) = local_endpoint::bind_with_send_stall(
            &local_endpoint::EndpointSpec::Loopback,
            listener_stall,
        )
        .expect("待ち受けを開ける");
        let port = ep.port().expect("ループバックのポート");
        // 本番と同じ待ち受けの監督（#3060）に預ける
        let server = Arc::new(crate::remote_accept::AcceptSupervisor::new(
            server,
            &ep,
            crate::remote_accept::AcceptConfig::for_arm(false),
        ));
        let shutdown = Arc::new(AtomicBool::new(false));
        let stalls = Arc::new(Mutex::new(Vec::new()));
        let worker = {
            let shutdown = shutdown.clone();
            let stalls = stalls.clone();
            std::thread::spawn(move || {
                let ipc = move |_: crate::protocol::Request| -> Result<Value, String> {
                    Ok(payload.clone())
                };
                // 本番の `dispatch_one` の `/ws` 以外の枝と同じ形
                let dispatch = |request: tiny_http::Request| {
                    let url_full = request.url().to_string();
                    let path = url_full.split('?').next().unwrap_or("").to_string();
                    let stalled = send::serve(request, &ep, &cfg, |request| {
                        if path == "/api/health" {
                            respond(request, 200, Some(json!({ "ok": true }).to_string()));
                        } else {
                            let deps = crate::remote_files::FilesDeps {
                                send: &ipc,
                                audit: &|_, _| {},
                                cors: Vec::new(),
                                role: DeviceRole::Interact,
                            };
                            crate::remote_files::handle_files_request(
                                request, &path, &url_full, &deps,
                            );
                        }
                    });
                    if let Some(s) = stalled {
                        stalls.lock().unwrap().push(s);
                    }
                };
                serve_http_requests(&server, &shutdown, workers, dispatch, |_, _| {});
            })
        };
        Self {
            port,
            root_id,
            shutdown,
            stalls,
            worker: Some(worker),
            files,
            _dir: dir,
        }
    }

    fn body(&self, name: &str) -> &[u8] {
        &self
            .files
            .iter()
            .find(|(n, _)| *n == name)
            .expect("知っている本文")
            .1
    }

    fn content_url(&self, name: &str) -> String {
        format!("/api/files/content?root={}&path={name}", self.root_id)
    }

    fn download_url(&self, name: &str, inline: bool) -> String {
        let disposition = if inline { "&disposition=inline" } else { "" };
        format!(
            "/api/files/download?root={}&path={name}{disposition}",
            self.root_id
        )
    }

    fn connect(&self) -> TcpStream {
        TcpStream::connect(("127.0.0.1", self.port)).expect("繋がる")
    }

    /// 受信のバッファを小さくして繋ぐ（unix。Windows は既定のまま）
    fn connect_not_reading(&self) -> TcpStream {
        #[cfg(unix)]
        {
            connect_with_rcvbuf(self.port, TINY_RCVBUF)
        }
        #[cfg(not(unix))]
        {
            self.connect()
        }
    }

    /// `/api/health` を投げ、`limit` のうちに答えが来れば本文を返す（来なければ None）
    fn health_within(&self, limit: Duration) -> Option<String> {
        let mut c = self.connect();
        c.set_read_timeout(Some(limit)).expect("読みの上限");
        c.write_all(&get("/api/health", "")).expect("送れる");
        let mut buf = Vec::new();
        match c.read_to_end(&mut buf) {
            Ok(_) => {
                let (head, body) = split_response(&buf);
                assert!(head.starts_with("HTTP/1.1 200"), "{head}");
                Some(String::from_utf8_lossy(body).into_owned())
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                None
            }
            Err(e) => panic!("/api/health の読みが失敗した: {e}"),
        }
    }

    /// 要求を投げて応答をまるごと読む（`Connection: close` なので相手が閉じるまで）
    fn fetch(&self, target: &str, extra: &str) -> Vec<u8> {
        let mut c = self.connect();
        c.set_read_timeout(Some(ANSWER_WAIT)).expect("読みの上限");
        c.write_all(&get(target, extra)).expect("送れる");
        let mut buf = Vec::new();
        c.read_to_end(&mut buf).expect("応答を読み切れる");
        buf
    }

    fn stalls(&self) -> Vec<Stalled> {
        self.stalls.lock().unwrap().clone()
    }
}

impl Drop for TestDaemon {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            // ワーカーが止まったまま（テストが落ちた途中）でも、ここで待ち続けて全体を止めない
            let deadline = std::time::Instant::now() + ANSWER_WAIT;
            while !worker.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

/// `GET` の要求（`Connection: close` = 応答を書き終えたら閉じる）
fn get(target: &str, extra: &str) -> Vec<u8> {
    format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n{extra}\r\n")
        .into_bytes()
}

/// 接続を使い回す `GET`（HTTP/1.1 の既定。中継の tailscale serve と同じ形 = 応答の後も tiny_http は接続を閉じない）
fn get_keep_alive(target: &str) -> Vec<u8> {
    format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").into_bytes()
}

/// 応答を頭（状態行 + ヘッダ）と本文に分ける
fn split_response(buf: &[u8]) -> (String, &[u8]) {
    let at = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("応答の頭が終わらない: {}", String::from_utf8_lossy(buf)));
    (
        String::from_utf8_lossy(&buf[..at]).into_owned(),
        &buf[at + 4..],
    )
}

/// 頭のヘッダの値（名前は大小を問わない）
fn header_in(head: &str, name: &str) -> Option<String> {
    head.lines().skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case(name)
            .then(|| v.trim().to_string())
    })
}

/// 応答の本文を取り出す。2 つ目は終わりまで届いたか。
/// tiny_http は HTTP/1.1 で 32 KB 以上の応答を `Transfer-Encoding: chunked` で送る（既定のしきい値）ので、
/// そのときは塊をほどく（終わりの 0 の塊まで届いていなければ途中で切れた応答）
fn decode_body(head: &str, raw: &[u8]) -> (Vec<u8>, bool) {
    let chunked =
        header_in(head, "transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
    if !chunked {
        let len: usize = header_in(head, "content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| panic!("Content-Length も chunked も無い: {head}"));
        return (raw[..raw.len().min(len)].to_vec(), raw.len() >= len);
    }
    let mut out = Vec::new();
    let mut rest = raw;
    loop {
        let Some(eol) = rest.windows(2).position(|w| w == b"\r\n") else {
            return (out, false);
        };
        let Some(size) = std::str::from_utf8(&rest[..eol])
            .ok()
            .and_then(|s| usize::from_str_radix(s.split(';').next()?.trim(), 16).ok())
        else {
            panic!(
                "塊の長さが読めない: {:?}",
                String::from_utf8_lossy(&rest[..eol])
            );
        };
        rest = &rest[eol + 2..];
        if size == 0 {
            return (out, rest.starts_with(b"\r\n"));
        }
        if rest.len() < size + 2 {
            out.extend_from_slice(&rest[..rest.len().min(size)]);
            return (out, false);
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
    }
}

/// 見比べ用に、時刻で変わる `Date` を落とした頭
fn head_without_date(head: &str) -> String {
    head.lines()
        .filter(|l| !l.to_ascii_lowercase().starts_with("date:"))
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// 受信のバッファを `rcvbuf` にしてから繋ぐ（繋いだ後に縮めても、最初に広告した窓は縮まない）
#[cfg(unix)]
fn connect_with_rcvbuf(port: u16, rcvbuf: libc::c_int) -> TcpStream {
    use std::os::unix::io::FromRawFd;
    // SAFETY: 新しいソケットを作り、所有を TcpStream へ渡すまでこの関数だけが持つ
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        assert!(fd >= 0, "ソケットを作れる");
        let sock = TcpStream::from_raw_fd(fd);
        let set = libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            (&rcvbuf as *const libc::c_int).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
        assert_eq!(set, 0, "受信のバッファを縮められる");
        let mut addr: libc::sockaddr_in = std::mem::zeroed();
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        {
            addr.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
        }
        addr.sin_family = libc::AF_INET as libc::sa_family_t;
        addr.sin_port = port.to_be();
        addr.sin_addr.s_addr = u32::from(std::net::Ipv4Addr::LOCALHOST).to_be();
        let rc = libc::connect(
            fd,
            (&addr as *const libc::sockaddr_in).cast(),
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        );
        assert_eq!(rc, 0, "繋がる");
        sock
    }
}

/// 読まない相手を作る: `target` を接続を使い回す形で要求し、応答が届き始めたのを読まずに確かめる
/// （`peek` は受信のバッファを空けない = 送り手の窓は開かない）。ここから先、ワーカーはこの応答を書いている
fn start_stuck(daemon: &TestDaemon, target: &str) -> TcpStream {
    let mut stuck = daemon.connect_not_reading();
    stuck.write_all(&get_keep_alive(target)).expect("送れる");
    stuck
        .set_read_timeout(Some(ANSWER_WAIT))
        .expect("読みの上限");
    let mut one = [0u8; 1];
    let n = stuck.peek(&mut one).expect("応答が届き始める");
    assert_eq!(n, 1, "応答が届き始めない");
    stuck
}

// ---- AC1: 読まない相手への応答は期限で見切られ、ほかの要求が答える ------------------------------------

/// 読まない相手を作ったあと、ワーカー 1 本の daemon が `/api/health` に答えるかを、新しい形と修正前の形で見る
fn stalled_case(target_of: impl Fn(&TestDaemon) -> String, expected_len: usize) {
    // --- 新しい形: 期限で見切られてワーカーが戻り、health が答える
    let daemon = TestDaemon::start(SendConfig::for_arm(false, TEST_STALL));
    let stuck = start_stuck(&daemon, &target_of(&daemon));
    let answered = daemon.health_within(ANSWER_WAIT);
    assert!(
        answered.is_some(),
        "読まない相手への応答を書くワーカーが {ANSWER_WAIT:?} 待っても戻らない（送信の期限 {TEST_STALL:?} が効いていない）"
    );
    #[cfg(unix)]
    {
        // 見切った接続は畳まれている: 読み出すと届いていた分のあと EOF（本文は足りない = 続きを待たせない）。
        // 接続を使い回す要求なので、畳まなければ tiny_http は接続を開けたまま次の要求を待ち、ここは EOF に
        // ならず読みの上限で失敗する
        assert_eq!(
            daemon.stalls(),
            vec![Stalled {
                close: send::Close::Closed
            }],
            "期限で見切った応答の接続を畳んでいない"
        );
        let mut stuck = stuck;
        let mut got = Vec::new();
        stuck
            .read_to_end(&mut got)
            .expect("畳まれた接続は EOF で終わる（足りない本文を待ち続けない）");
        let (head, raw) = split_response(&got);
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        let (body, complete) = decode_body(&head, raw);
        assert!(
            !complete && body.len() < expected_len,
            "見切ったはずの応答が全部届いた（{} / {expected_len}）= 詰まっていない",
            body.len()
        );
    }
    // Windows は引き当てない（畳む口が無い）ので、相手の側の終わり方はここでは見ない
    #[cfg(not(unix))]
    {
        let _ = expected_len;
        drop(stuck);
    }
    drop(daemon);

    // --- 修正前の形（unix）: 期限が無いのでワーカーが戻らず、health が答えない
    #[cfg(unix)]
    {
        let daemon = TestDaemon::start(SendConfig::for_arm(true, TEST_STALL));
        let stuck = start_stuck(&daemon, &target_of(&daemon));
        assert_eq!(
            daemon.health_within(STUCK_WINDOW),
            None,
            "修正前の形なのに、読まない相手への応答を書くワーカーが戻った（= 再現できていない）"
        );
        assert!(daemon.stalls().is_empty());
        // 相手が閉じればワーカーは戻る（止まっていたのが読まない相手への書き込みだったことの確かめ）
        let _ = stuck.shutdown(std::net::Shutdown::Both);
        drop(stuck);
        assert!(
            daemon.health_within(ANSWER_WAIT).is_some(),
            "相手が閉じた後もワーカーが戻らない"
        );
    }
}

#[test]
fn issue3056_読まない相手へのファイルの中身の応答は期限で見切られてほかの要求が答える() {
    stalled_case(
        |d| d.content_url("big.txt"),
        // JSON の本文の長さは中身から決まるので、読み切れる相手で 1 回取って測る
        expected_content_json_len(),
    );
}

#[test]
fn issue3056_読まない相手へのダウンロードは期限で見切られてほかの要求が答える() {
    stalled_case(|d| d.download_url("movie.bin", false), DOWNLOAD_BYTES);
}

/// `/api/files/content` の JSON の長さ（同じ本文を本番と同じ組み立てで JSON にした長さ）
fn expected_content_json_len() -> usize {
    let daemon = TestDaemon::start(SendConfig::for_arm(false, READER_STALL));
    let full = daemon.fetch(&daemon.content_url("big.txt"), "");
    let (head, raw) = split_response(&full);
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    let (body, complete) = decode_body(&head, raw);
    assert!(complete, "読み切れる相手へ最後まで届く");
    let v: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(
        v["text"].as_str().map(str::len),
        Some(CONTENT_BYTES),
        "中身がそのまま載る"
    );
    body.len()
}

// ---- AC2: ゆっくりでも読み進める相手には、期限を超えても最後まで届く ------------------------------------

#[test]
fn issue3056_ゆっくりでも読み進める相手には期限を超える時間がかかっても最後まで届く() {
    // 休みの合計が期限を何倍も超える（= 期限が「応答を書き終えるまでの時間」なら切られる）
    let pauses = SLOW_BYTES / SLOW_STEP;
    assert!(SLOW_PAUSE < SLOW_STALL, "休みは期限より短い");
    assert!(
        SLOW_PAUSE * pauses as u32 > SLOW_STALL * 2,
        "休みの合計が期限を超えない = 確かめにならない"
    );
    let daemon = TestDaemon::start(SendConfig::for_arm(false, SLOW_STALL));
    let mut c = daemon.connect_not_reading();
    c.set_read_timeout(Some(ANSWER_WAIT)).expect("読みの上限");
    c.write_all(&get(&daemon.download_url("slow.bin", false), ""))
        .expect("送れる");
    // 1 バイトずつ読み、SLOW_STEP ごとに期限より短く休む
    let mut got = Vec::new();
    let mut one = [0u8; 1];
    let mut since_pause = 0usize;
    loop {
        match c.read(&mut one) {
            Ok(0) => break,
            Ok(_) => {
                got.push(one[0]);
                since_pause += 1;
                if since_pause >= SLOW_STEP {
                    since_pause = 0;
                    std::thread::sleep(SLOW_PAUSE);
                }
            }
            Err(e) => panic!(
                "ゆっくり読む相手の読みが失敗した（{} バイト目）: {e}",
                got.len()
            ),
        }
    }
    let (head, raw) = split_response(&got);
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    let (body, complete) = decode_body(&head, raw);
    assert!(complete, "ゆっくり読む相手へ最後まで届いていない");
    assert!(
        body == daemon.body("slow.bin"),
        "ゆっくり読む相手へ届いた中身が違う（{} / {SLOW_BYTES} バイト）",
        body.len()
    );
    assert!(
        daemon.stalls().is_empty(),
        "読み進めている相手を見切った: {:?}",
        daemon.stalls()
    );
}

// ---- AC3: Range とダウンロードの応答は修正前と同じ ------------------------------------------------------

#[test]
fn issue3056_rangeとダウンロードの応答は修正前と同じ() {
    let new = TestDaemon::start(SendConfig::for_arm(false, READER_STALL));
    let old = TestDaemon::start(SendConfig::for_arm(true, READER_STALL));
    let clip = new.body("clip.mp4").to_vec();
    let last = CLIP_BYTES - 1;
    // (説明, inline か, 足すヘッダ, 期待する状態, 期待する本文)
    let cases: Vec<(&str, bool, String, &str, Vec<u8>)> = vec![
        ("全体", false, String::new(), "200", clip.clone()),
        (
            "全体（インライン）",
            true,
            String::new(),
            "200",
            clip.clone(),
        ),
        (
            "先頭から 100 バイト",
            true,
            "Range: bytes=0-99\r\n".into(),
            "206",
            clip[..100].to_vec(),
        ),
        (
            "途中の範囲",
            true,
            "Range: bytes=1000-70999\r\n".into(),
            "206",
            clip[1000..71000].to_vec(),
        ),
        (
            "末尾から 50 バイト",
            true,
            "Range: bytes=-50\r\n".into(),
            "206",
            clip[CLIP_BYTES - 50..].to_vec(),
        ),
        (
            "途中から最後まで",
            false,
            "Range: bytes=200000-\r\n".into(),
            "206",
            clip[200000..].to_vec(),
        ),
        (
            "最後の 1 バイト",
            true,
            format!("Range: bytes={last}-{last}\r\n"),
            "206",
            clip[last..].to_vec(),
        ),
        (
            "満たせない範囲",
            true,
            format!("Range: bytes={CLIP_BYTES}-\r\n"),
            "416",
            Vec::new(),
        ),
    ];
    for (what, inline, extra, status, want) in cases {
        let a = new.fetch(&new.download_url("clip.mp4", inline), &extra);
        let b = old.fetch(&old.download_url("clip.mp4", inline), &extra);
        let (head_a, raw_a) = split_response(&a);
        let (head_b, raw_b) = split_response(&b);
        let (body_a, complete_a) = decode_body(&head_a, raw_a);
        let (body_b, complete_b) = decode_body(&head_b, raw_b);
        assert!(complete_a && complete_b, "{what}: 最後まで届いていない");
        assert!(
            head_a.starts_with(&format!("HTTP/1.1 {status}")),
            "{what}: {head_a}"
        );
        assert_eq!(
            head_without_date(&head_a),
            head_without_date(&head_b),
            "{what}: 頭が修正前と違う"
        );
        assert!(body_a == body_b, "{what}: 本文が修正前と違う");
        assert!(body_a == want, "{what}: 本文が実体と違う");
    }
    assert!(new.stalls().is_empty() && old.stalls().is_empty());
}

// ---- 既定のワーカー 4 本がそろって塞がれる形（スマホで動画を 4 本止めた形）------------------------------

#[test]
fn issue3056_既定のワーカーがそろって読まない相手に塞がれてもほかの要求が答える() {
    let daemon =
        TestDaemon::start_with(SendConfig::for_arm(false, TEST_STALL), DEFAULT_HTTP_WORKERS);
    let stuck: Vec<TcpStream> = (0..DEFAULT_HTTP_WORKERS)
        .map(|_| start_stuck(&daemon, &daemon.download_url("movie.bin", false)))
        .collect();
    assert!(
        daemon.health_within(ANSWER_WAIT).is_some(),
        "既定の {DEFAULT_HTTP_WORKERS} 本のワーカーがそろって読まない相手に塞がれたまま戻らない"
    );
    #[cfg(unix)]
    {
        // 1 本目が空いた時点で health は答えるので、残りが見切られるのを上限つきで待つ。
        // 同時に塞がれた接続も 1 本ずつ引き当てて畳む（並んだ引き当てで別の接続を取り違えない）
        let deadline = std::time::Instant::now() + ANSWER_WAIT;
        let mut seen = daemon.stalls();
        while seen.len() < DEFAULT_HTTP_WORKERS && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            seen = daemon.stalls();
        }
        assert_eq!(
            seen,
            vec![
                Stalled {
                    close: send::Close::Closed
                };
                DEFAULT_HTTP_WORKERS
            ],
            "塞がれたワーカーがすべて見切られて畳まれていない"
        );
    }
    drop(stuck);
}
