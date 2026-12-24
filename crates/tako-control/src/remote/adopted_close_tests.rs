//! #3162 の引き当てた複製の閉じ方のテスト（macOS だけの形。`remote.rs` の子 = 本番の daemon と同じ組み立て）。
//!
//! XNU の close は、閉じる fd の上で別のスレッドが syscall の途中だと、ソケット本体を排出中（`SS_DRAINING`）にして
//! 二度と戻さない。要求の頭で引き当てた複製（`remote_http_send::serve`）の番号は開いている fd の一覧に載るので、
//! 複製を閉じる瞬間に受信の見張りの列挙・ほかのワーカーの引き当てが当たると、tiny_http が次の要求を待っている読みが
//! EBADF で返り、keep-alive の接続が切れる。
//!
//! 実の待ち受け（`local_endpoint::bind`）+ 監督 + ワーカー 2 本（`serve_http_requests`）+ 要求の頭の印
//! （`ConnWatch::begin`）+ `remote_http_send::serve` で確かめる。走査するのも本番の口（見張りのスレッド
//! `remote_http_recv::spawn_watch`・もう 1 本のワーカーの引き当て）で、注入は「複製の上の syscall の途中」を
//! 引き伸ばすことだけ（`local_endpoint::stretch` = `select` で待つ。負荷は作らない）。順番は毎回同じ:
//!
//! 1. 1 本目の要求のハンドラが、引き当てた複製の fd を的にする
//! 2. 走査が的に当たって掴む（ハンドラはそれを見てから応答を書く）
//! 3. `serve` が返る = 複製を閉じる
//! 4. 相手は同じ接続で次の要求を送る
//!
//! 時間は「待つ上限」と「何も起きないことを見る窓」にだけ使い、実時間を比べる assert は置かない

use super::*;
use crate::platform::local_endpoint::stretch;
use crate::remote_accept::{AcceptConfig, AcceptSupervisor};
use crate::remote_http_recv::{ConnWatch, RecvConfig};
use crate::remote_http_send::{self as send, Close, SendConfig, Stalled};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// 状態を待つ上限（混み合った CI を見込む。満たせば待たない）
const BUDGET: Duration = Duration::from_secs(30);
/// 複製の fd を掴む最長の時間（修正前の形は閉じた時点で放れる。修正後は閉じる側がこの時間だけ待つ）
const HOLD: Duration = Duration::from_secs(3);
/// 掴む者が syscall に入り切るまでの間
const SETTLE: Duration = Duration::from_millis(300);
/// 切れていないことを見る窓（排出中の接続の待つ読みはその場で返る）
const QUIET: Duration = Duration::from_millis(500);
/// 読まない相手を見切る送信の期限（[`HOLD`] より短い = 掴まれている間に見切る）
const SEND_STALL: Duration = Duration::from_millis(500);
/// 受信の期限（本番と同じ長さ。テストの間は切れない）
const RECV_STALL: Duration = Duration::from_secs(30);
/// 読まない相手へ送る本文（ループバックが受け持つ量より大きい）
const BIG: usize = 4 * 1024 * 1024;

/// 複製の fd に当たる走査
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scanner {
    /// 受信の見張り（#3068）の列挙
    RecvWatch,
    /// もう 1 本のワーカーの引き当て（別の接続の要求の頭）
    OtherWorker,
}

fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + BUDGET;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Daemon {
    port: u16,
    /// 複製を的にした（ここから走査が当たると掴む）
    armed: Receiver<()>,
    /// 的にした要求の `serve` が返った（= 複製は閉じた）
    served: Receiver<Option<Stalled>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<ServeExit>>,
}

impl Daemon {
    fn start(scanner: Scanner) -> Self {
        let (server, endpoint) =
            local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("待ち受け");
        let port = endpoint.port().expect("ポート");
        let sup = Arc::new(AcceptSupervisor::new(
            server,
            &endpoint,
            AcceptConfig::for_arm(false),
        ));
        let recv = RecvConfig::for_arm(false, RECV_STALL);
        let watch = ConnWatch::new(&endpoint, &recv);
        let shutdown = Arc::new(AtomicBool::new(false));
        if scanner == Scanner::RecvWatch {
            assert!(
                crate::remote_http_recv::spawn_watch(watch.clone(), shutdown.clone(), |_, _| {}),
                "受信の見張りが立たない"
            );
        }
        let send_cfg = SendConfig::for_arm(false, SEND_STALL).with_recv_stall(recv.request_stall());
        let (armed_tx, armed) = channel();
        let (served_tx, served) = channel();
        let handle = {
            let shutdown = shutdown.clone();
            std::thread::spawn(move || {
                let dispatch = |request: tiny_http::Request| {
                    let _busy = watch.begin(request.remote_addr().copied());
                    let path = request.url().to_string();
                    let stalled = send::serve(request, &endpoint, &send_cfg, |request| {
                        if path != "/plain" {
                            let fd = send::armed_fd().expect("受け入れた接続を引き当てている");
                            stretch::arm(&[fd], HOLD);
                            armed_tx.send(()).expect("テストが待っている");
                            if !wait_until(|| stretch::held() == [fd]) {
                                let body = "走査が複製の fd に当たらない（注入が効いていない）";
                                respond_text(request, body.to_string());
                                return;
                            }
                            std::thread::sleep(SETTLE);
                        }
                        let len = if path == "/big" { BIG } else { 0 };
                        respond_text(request, format!("ok{}", "x".repeat(len)));
                    });
                    if path != "/plain" {
                        served_tx.send(stalled).expect("テストが待っている");
                    }
                };
                serve_http_requests(&sup, &shutdown, 2, dispatch, |_, why| {
                    eprintln!("ワーカーの panic: {why}")
                })
            })
        };
        Self {
            port,
            armed,
            served,
            shutdown,
            handle: Some(handle),
        }
    }

    fn connect(&self) -> TcpStream {
        let s = TcpStream::connect(("127.0.0.1", self.port)).expect("繋がる");
        s.set_read_timeout(Some(BUDGET)).expect("読みの期限");
        s
    }

    /// `c` で `path` を要求し、複製が的になってから走査が当たるように仕向ける。もう 1 本のワーカーに当てさせる形では、
    /// 別の接続を返す（その要求にも答えることを [`Self::other_answers`] で見る）
    fn overlap(&self, c: &mut TcpStream, path: &str, scanner: Scanner) -> Option<TcpStream> {
        ask(c, path);
        self.armed.recv_timeout(BUDGET).expect("複製を的にする");
        // 見張りのスレッドは自分の周期（最長 1 秒）で当たる。もう 1 本のワーカーは、複製より後に受け入れた接続の
        // 要求で起こす（番号の若い順に当てるので、自分の接続を見つける前に複製へ当たる）
        (scanner == Scanner::OtherWorker).then(|| {
            let mut other = self.connect();
            ask(&mut other, "/plain");
            other
        })
    }

    /// 的にした要求の `serve` が返るのを待つ（返った = 複製は閉じた）
    fn wait_served(&self) -> Option<Stalled> {
        self.served
            .recv_timeout(BUDGET)
            .expect("ワーカーが戻らない（札を待ったまま止まった）")
    }

    /// 新しい接続の要求に答えるか（ワーカーが 2 本とも戻っている）
    fn assert_answers(&self) {
        for round in 1..=2 {
            let mut c = self.connect();
            ask(&mut c, "/plain");
            assert_eq!(
                answer(&mut c).as_deref(),
                Some("ok"),
                "{round} 本目の新しい接続"
            );
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            // ワーカーが止まったまま（テストが落ちた途中）でも、ここで待ち続けない
            if wait_until(|| handle.is_finished()) {
                let _ = handle.join();
            }
        }
    }
}

fn respond_text(request: tiny_http::Request, body: String) {
    let _ = send::respond(request, tiny_http::Response::from_string(body));
}

/// 接続を使い回す `GET`（HTTP/1.1 の既定 = 応答の後も tiny_http は接続を閉じず、次の要求を待つ）
fn ask(c: &mut TcpStream, path: &str) {
    // 切れた接続への書き込みは失敗しうる（切れたことは `answer` / `cut_within` で見る）
    let _ = c.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes());
}

/// 応答を 1 つだけ読んで本文を返す（接続は開いたまま）。途中で切れたら None。
///
/// 読みの期限はここで入れ直さない（[`Daemon::connect`] が入れた [`BUDGET`] で読む）。切れた接続へ [`ask`] で書くと
/// RST が返り、届いた後は送受信の両方が閉じるので、macOS は期限の setsockopt を EINVAL で断る（#3183）
fn answer(c: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        c.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
    let len = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse().ok())?;
    let mut body = vec![0u8; len];
    c.read_exact(&mut body).ok()?;
    Some(String::from_utf8_lossy(&body).into_owned())
}

/// 何も送らずに `limit` まで読み、相手（daemon）が接続を切ったか。切れていなければ、読みの期限を [`BUDGET`] へ
/// 戻してから返す（次の [`ask`] の後では入れ直せないことがある。[`answer`] の説明）
fn cut_within(c: &mut TcpStream, limit: Duration) -> bool {
    c.set_read_timeout(Some(limit)).expect("読みの期限");
    let cut = match c.read(&mut [0u8; 1]) {
        Ok(0) => true,
        Ok(_) => panic!("応答の後ろに余分なバイト列が届いた"),
        Err(e) => !matches!(
            e.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ),
    };
    if !cut {
        c.set_read_timeout(Some(BUDGET)).expect("読みの期限");
    }
    cut
}

/// 複製を閉じる瞬間に走査を重ねた後の、同じ接続のようす
#[derive(Debug, PartialEq, Eq)]
struct After {
    /// 次の要求を送る前に daemon が接続を切った（切れたと見るまで最長 `look`）
    cut: bool,
    /// 同じ接続で送った次の要求の答え
    second: Option<String>,
}

fn after_overlapped_close(scanner: Scanner, look: Duration) -> After {
    let d = Daemon::start(scanner);
    let mut c = d.connect();
    let other = d.overlap(&mut c, "/hold", scanner);
    assert_eq!(answer(&mut c).as_deref(), Some("ok"), "1 本目の要求");
    assert_eq!(d.wait_served(), None, "見切っていない");
    // 複製が閉じた後: tiny_http は同じ接続の次の要求を待って読みで眠っている
    let cut = cut_within(&mut c, look);
    ask(&mut c, "/plain");
    let second = answer(&mut c);
    if let Some(mut other) = other {
        assert_eq!(
            answer(&mut other).as_deref(),
            Some("ok"),
            "走査した側のワーカーの要求"
        );
    }
    d.assert_answers();
    After { cut, second }
}

fn assert_kept(scanner: Scanner) {
    assert_eq!(
        after_overlapped_close(scanner, QUIET),
        After {
            cut: false,
            second: Some("ok".into())
        },
        "引き当てた複製を閉じる瞬間に走査が重なり、同じ接続の次の要求に答えない（#3162）"
    );
}

fn assert_cut(scanner: Scanner) {
    assert_eq!(
        after_overlapped_close(scanner, BUDGET),
        After {
            cut: true,
            second: None
        },
        "修正前の形なのに接続が切れない（注入が効いていない）"
    );
}

/// 受け入れ条件 1（#3162）: 受信の見張りの列挙が複製の fd の上で syscall の途中でも、複製を閉じるのは列挙が
/// 終わってから = 同じ接続の次の要求に答える
#[test]
fn issue3162_列挙が複製を掴んでいる間に要求が終わっても同じ接続の次の要求に答える() {
    if tako_core::run_alone!(issue3162_列挙が複製を掴んでいる間に要求が終わっても同じ接続の次の要求に答える)
    {
        return;
    }
    assert_kept(Scanner::RecvWatch);
}

/// 受け入れ条件 1（#3162）: もう 1 本のワーカーの引き当てでも同じ
#[test]
fn issue3162_別のワーカーの引き当てが複製を掴んでいる間に要求が終わっても次の要求に答える() {
    if tako_core::run_alone!(issue3162_別のワーカーの引き当てが複製を掴んでいる間に要求が終わっても次の要求に答える)
    {
        return;
    }
    assert_kept(Scanner::OtherWorker);
}

/// A/B（#3162 の旧アーム = 修正前の形）: 列挙が重なると接続が排出中になり、次の要求を待てずに切れる
#[test]
fn issue3162_ab_の旧アームは列挙が重なると接続が切れて次の要求に答えない() {
    if tako_core::run_alone!(issue3162_ab_の旧アームは列挙が重なると接続が切れて次の要求に答えない)
    {
        return;
    }
    std::env::set_var(local_endpoint::ISSUE3162_LEGACY_ENV, "1");
    assert_cut(Scanner::RecvWatch);
}

/// A/B（#3162 の旧アーム）: もう 1 本のワーカーの引き当てが重なっても同じ
#[test]
fn issue3162_ab_の旧アームは別のワーカーの引き当てが重なると接続が切れて次の要求に答えない() {
    if tako_core::run_alone!(issue3162_ab_の旧アームは別のワーカーの引き当てが重なると接続が切れて次の要求に答えない)
    {
        return;
    }
    std::env::set_var(local_endpoint::ISSUE3162_LEGACY_ENV, "1");
    assert_cut(Scanner::OtherWorker);
}

/// 端の場合（#3162）: 走査が複製を掴んでいる間に相手が先に切っても、ワーカーは戻り、ほかの要求に答える
#[test]
fn issue3162_相手が先に切ってもワーカーは戻りほかの要求に答える() {
    if tako_core::run_alone!(issue3162_相手が先に切ってもワーカーは戻りほかの要求に答える)
    {
        return;
    }
    let d = Daemon::start(Scanner::RecvWatch);
    let mut c = d.connect();
    assert!(d.overlap(&mut c, "/hold", Scanner::RecvWatch).is_none());
    drop(c);
    assert_eq!(d.wait_served(), None, "見切っていない");
    d.assert_answers();
}

/// 端の場合（#3162）: 走査が複製を掴んでいる間に応答が送信の期限で見切られても、接続を畳んでワーカーは戻る
#[test]
fn issue3162_応答が期限で見切られても接続を畳んでワーカーは戻る() {
    if tako_core::run_alone!(issue3162_応答が期限で見切られても接続を畳んでワーカーは戻る)
    {
        return;
    }
    let d = Daemon::start(Scanner::RecvWatch);
    let mut c = d.connect();
    assert!(d.overlap(&mut c, "/big", Scanner::RecvWatch).is_none());
    // 読まない相手。期限で見切り、引き当てた複製で畳む
    let stalled = d.wait_served().expect("期限で見切る");
    assert_eq!(stalled.close, Close::Closed);
    let mut got = Vec::new();
    let _ = c.read_to_end(&mut got);
    assert!(got.len() < BIG, "見切ったのに最後まで届いた");
    d.assert_answers();
}

/// 切れた接続の読み方（#3183）: 相手が閉じただけ・閉じた相手へ書いて RST が届いた後・応答の途中で切れた、の
/// どれでも [`answer`] は落ちずに None を返す
#[test]
fn issue3183_切れた接続の応答は落ちずにnoneになる() {
    // 受け入れて `sent` だけ書いて閉じる相手へ繋いだ接続（読みの期限は `Daemon::connect` と同じ）
    let cut_after = |sent: &[u8]| {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("待ち受け");
        let c = TcpStream::connect(listener.local_addr().expect("名前")).expect("繋がる");
        c.set_read_timeout(Some(BUDGET)).expect("読みの期限");
        let (mut peer, _) = listener.accept().expect("受け入れる");
        peer.write_all(sent).expect("書ける");
        c
    };

    let mut closed = cut_after(b"");
    assert_eq!(answer(&mut closed), None, "相手が閉じただけ（FIN）");

    let mut reset = cut_after(b"");
    assert!(cut_within(&mut reset, BUDGET), "相手が閉じた");
    ask(&mut reset, "/plain");
    // RST が届くまで待つ = 期限を入れ直せなくなった状態を毎回作る（#3183 は RST が先に届いた回だけ落ちていた）
    assert!(
        wait_until(|| reset
            .set_read_timeout(Some(BUDGET))
            .is_err_and(|e| e.raw_os_error() == Some(libc::EINVAL))),
        "RST が届いた接続の期限を入れ直せる（macOS の返し方が変わった）"
    );
    assert_eq!(answer(&mut reset), None, "書いた後に RST が届いた");

    let mut half = cut_after(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nok");
    assert_eq!(answer(&mut half), None, "応答の途中で切れた");
}
