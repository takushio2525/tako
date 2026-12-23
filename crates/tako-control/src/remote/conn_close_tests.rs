//! #3171 の tiny_http の接続の fd の閉じ方のテスト（macOS だけの形。`remote.rs` の子 = 本番の daemon と同じ組み立て）。
//!
//! tiny_http の接続のスレッドは、次の要求がもう来ないと分かると読み側の fd を閉じる。応答はまだワーカーが
//! 書き側の fd へ書いている途中でありうるので、閉じる瞬間に開いている fd の走査（受信の見張り・ほかのワーカーの
//! 引き当て）が重なると、書き側の待つ書きが EBADF で返り、大きな応答が途中で切れた。読み側を先に閉じるのは 3 つ
//! （[`Cause`]）で、どれも応答の長さや相手の普通の動きだけで起きる。
//!
//! 実の待ち受け（`local_endpoint::bind`）+ 監督 + ワーカー 2 本 + 受信の見張り + `remote_http_send::serve` で、
//! 注入（`test_conn_close`）は読み側の fd の上の syscall の途中を引き伸ばすことだけ。
//! 時間は「待つ上限」にだけ使い、実時間を比べる assert は置かない

use super::*;
use crate::remote_accept::{AcceptConfig, AcceptSupervisor};
use crate::remote_http_recv::{ConnWatch, RecvConfig};
use crate::remote_http_send::{self as send, SendConfig};
use crate::test_conn_close::{self as inject, BIG, BUDGET, HOLD, SETTLE};
use std::io::Write;
use std::net::{Shutdown, TcpStream};
use std::time::Duration;

/// 応答を書いている間に、tiny_http が読み側の fd を閉じる理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    /// 要求が `Connection: close`（次の要求は来ない）
    ConnectionClose,
    /// 相手が要求の後に送信側だけを閉じた（次の要求の頭の読みが EOF）
    HalfClose,
    /// 次の要求の頭を待つ読みが受信の期限で切れた（使い回しの接続で、応答が期限より長く続く = 長いダウンロード）
    RecvStall,
}

/// 読み側の fd に当たる走査
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scanner {
    /// 受信の見張り（#3068）の列挙
    RecvWatch,
    /// もう 1 本のワーカーの引き当て（別の接続の要求の頭）
    OtherWorker,
}

/// 受信の期限・送信の期限（本番と同じ長さ。テストの間は切れない）
const STALL: Duration = Duration::from_secs(30);
/// [`Cause::RecvStall`] で読み側に当てる受信の期限と、その間も掴み続ける時間
const SHORT_RECV: libc::time_t = 1;
const HOLD_OVER_RECV: Duration = Duration::from_secs(8);

struct Daemon {
    port: u16,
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
        let recv = RecvConfig::for_arm(false, STALL);
        let watch = ConnWatch::new(&endpoint, &recv);
        let shutdown = Arc::new(AtomicBool::new(false));
        if scanner == Scanner::RecvWatch {
            assert!(
                crate::remote_http_recv::spawn_watch(watch.clone(), shutdown.clone(), |_, _| {}),
                "受信の見張りが立たない"
            );
        }
        let send_cfg = SendConfig::for_arm(false, STALL).with_recv_stall(recv.request_stall());
        let handle = {
            let shutdown = shutdown.clone();
            std::thread::spawn(move || {
                let dispatch = |request: tiny_http::Request| {
                    let _busy = watch.begin(request.remote_addr().copied());
                    let len = if request.url() == "/big" { BIG } else { 2 };
                    let stalled = send::serve(request, &endpoint, &send_cfg, |request| {
                        let response = tiny_http::Response::from_data(pattern(len))
                            .with_chunked_threshold(usize::MAX);
                        let _ = send::respond(request, response);
                    });
                    assert_eq!(stalled, None, "送信の期限では見切っていない");
                };
                serve_http_requests(&sup, &shutdown, 2, dispatch, |_, why| {
                    eprintln!("ワーカーの panic: {why}")
                })
            })
        };
        Self {
            port,
            shutdown,
            handle: Some(handle),
        }
    }

    fn connect(&self) -> TcpStream {
        let s = TcpStream::connect(("127.0.0.1", self.port)).expect("繋がる");
        s.set_read_timeout(Some(BUDGET)).expect("読みの期限");
        s
    }

    /// 新しい接続の要求に答えるか（ワーカーが 2 本とも戻っている）
    fn assert_answers(&self) {
        for round in 1..=2 {
            let mut c = self.connect();
            ask(&mut c, "/plain", "");
            assert_plain(&mut c, &format!("{round} 本目の新しい接続"));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            // ワーカーが止まったまま（テストが落ちた途中）でも、ここで待ち続けない
            if inject::wait_until(|| handle.is_finished()) {
                let _ = handle.join();
            }
        }
    }
}

/// 位置で決まる本文（抜け・書き直しがあれば分かる）
fn pattern(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from(i % 251).expect("251 未満"))
        .collect()
}

fn ask(c: &mut TcpStream, path: &str, header: &str) {
    c.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{header}\r\n").as_bytes())
        .expect("要求を送れる");
}

fn assert_plain(c: &mut TcpStream, what: &str) {
    let got = inject::read_answer(c);
    assert!(got.whole && got.body == pattern(2), "{what}: {got:?}");
}

/// 次の要求の頭を待つ読みに `SHORT_RECV` 秒の期限を当てる（期限はソケットに付くので書き側の fd から当てられる。
/// 本番では要求の頭の `serve` が 30 秒を当てる）
fn set_recv_timeout(fd: i32) {
    let t = libc::timeval {
        tv_sec: SHORT_RECV,
        tv_usec: 0,
    };
    let len = libc::socklen_t::try_from(std::mem::size_of::<libc::timeval>()).expect("長さ");
    // SAFETY: fd は受け入れた接続（要求の前なので閉じない）。t は呼び出しの間生きている
    let rc = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&t as *const libc::timeval).cast(),
            len,
        )
    };
    assert_eq!(rc, 0, "受信の期限を当てる");
}

/// 走査が読み側の fd を掴んでいる間に `cause` で閉じさせ、大きな応答が最後まで届いたかを返す
fn whole_after_overlapped_close(cause: Cause, scanner: Scanner) -> bool {
    let d = Daemon::start(scanner);
    let (mut c, fds) = inject::accepted(|| d.connect());
    let hold = if cause == Cause::RecvStall {
        // 接続のスレッドは最初の要求の頭を待って眠っている（その読みには効かず、次の読みから効く）
        std::thread::sleep(SETTLE);
        set_recv_timeout(fds.write);
        HOLD_OVER_RECV
    } else {
        HOLD
    };
    let other = inject::hold(fds.read, hold, || {
        (scanner == Scanner::OtherWorker).then(|| {
            // 番号の若い順に当てるので、自分の接続を見つける前に `c` の読み側へ当たる
            let mut other = d.connect();
            ask(&mut other, "/plain", "");
            other
        })
    });
    match cause {
        Cause::ConnectionClose => ask(&mut c, "/big", "Connection: close\r\n"),
        Cause::HalfClose => {
            ask(&mut c, "/big", "");
            c.shutdown(Shutdown::Write).expect("送信側だけを閉じる");
        }
        Cause::RecvStall => ask(&mut c, "/big", ""),
    }
    let got = inject::read_after_writer_sleeps(&mut c);
    assert_eq!(got.status, "HTTP/1.1 200 OK");
    assert!(
        pattern(BIG).starts_with(&got.body),
        "届いた本文は正しい頭（{} バイト）",
        got.body.len()
    );
    if let Some(mut other) = other {
        assert_plain(&mut other, "走査した側のワーカーの要求");
    }
    d.assert_answers();
    got.whole
}

fn assert_whole(cause: Cause, scanner: Scanner) {
    assert!(
        whole_after_overlapped_close(cause, scanner),
        "読み側の fd を閉じる瞬間に走査が重なり、大きな応答が途中で切れた（{cause:?}。#3171）"
    );
}

/// 受け入れ条件 2（#3171）: `Connection: close` の要求
#[test]
fn issue3171_接続を閉じる要求の大きな応答は列挙が重なっても最後まで届く() {
    if tako_core::run_alone!(issue3171_接続を閉じる要求の大きな応答は列挙が重なっても最後まで届く)
    {
        return;
    }
    assert_whole(Cause::ConnectionClose, Scanner::RecvWatch);
}

/// 受け入れ条件 2（#3171）: もう 1 本のワーカーの引き当てでも同じ
#[test]
fn issue3171_接続を閉じる要求の大きな応答は別のワーカーの引き当てが重なっても最後まで届く() {
    if tako_core::run_alone!(issue3171_接続を閉じる要求の大きな応答は別のワーカーの引き当てが重なっても最後まで届く)
    {
        return;
    }
    assert_whole(Cause::ConnectionClose, Scanner::OtherWorker);
}

/// 受け入れ条件 2（#3171）: 相手が送信側だけを閉じた
#[test]
fn issue3171_相手が片側を閉じた後の大きな応答は列挙が重なっても最後まで届く() {
    if tako_core::run_alone!(issue3171_相手が片側を閉じた後の大きな応答は列挙が重なっても最後まで届く)
    {
        return;
    }
    assert_whole(Cause::HalfClose, Scanner::RecvWatch);
}

/// 受け入れ条件 2（#3171）: 使い回しの接続で、応答が受信の期限より長く続いた
#[test]
fn issue3171_受信の期限より長い応答は列挙が重なっても最後まで届く() {
    if tako_core::run_alone!(issue3171_受信の期限より長い応答は列挙が重なっても最後まで届く)
    {
        return;
    }
    assert_whole(Cause::RecvStall, Scanner::RecvWatch);
}

/// A/B（#3171 の旧アーム = 修正前の形）: 読み側の fd を閉じる瞬間に走査が重なると、大きな応答が途中で切れる
fn assert_cut(cause: Cause, scanner: Scanner) {
    tako_core::test_child::assert_alone("remote::conn_close_tests::assert_cut");
    std::env::set_var(local_endpoint::ISSUE3171_LEGACY_ENV, "1");
    assert!(
        !whole_after_overlapped_close(cause, scanner),
        "旧アームで切れない = 閉じる瞬間に重なっていない（{cause:?}）"
    );
}

#[test]
fn issue3171_ab_の旧アームは接続を閉じる要求の大きな応答が途中で切れる() {
    if tako_core::run_alone!(issue3171_ab_の旧アームは接続を閉じる要求の大きな応答が途中で切れる)
    {
        return;
    }
    assert_cut(Cause::ConnectionClose, Scanner::RecvWatch);
}

#[test]
fn issue3171_ab_の旧アームは別のワーカーの引き当てが重なると大きな応答が途中で切れる() {
    if tako_core::run_alone!(issue3171_ab_の旧アームは別のワーカーの引き当てが重なると大きな応答が途中で切れる)
    {
        return;
    }
    assert_cut(Cause::ConnectionClose, Scanner::OtherWorker);
}

#[test]
fn issue3171_ab_の旧アームは相手が片側を閉じた後の大きな応答が途中で切れる() {
    if tako_core::run_alone!(issue3171_ab_の旧アームは相手が片側を閉じた後の大きな応答が途中で切れる)
    {
        return;
    }
    assert_cut(Cause::HalfClose, Scanner::RecvWatch);
}

#[test]
fn issue3171_ab_の旧アームは受信の期限より長い応答が途中で切れる() {
    if tako_core::run_alone!(issue3171_ab_の旧アームは受信の期限より長い応答が途中で切れる)
    {
        return;
    }
    assert_cut(Cause::RecvStall, Scanner::RecvWatch);
}

/// 端の場合（#3171）: 走査が読み側の fd を掴んでいる間に相手が応答の途中で切っても、閉じる側は札が空けば閉じ、
/// ワーカーは戻って新しい接続に答える
#[test]
fn issue3171_応答の途中で相手が切ってもワーカーは戻り新しい接続に答える() {
    if tako_core::run_alone!(issue3171_応答の途中で相手が切ってもワーカーは戻り新しい接続に答える)
    {
        return;
    }
    let d = Daemon::start(Scanner::RecvWatch);
    let (mut c, fds) = inject::accepted(|| d.connect());
    inject::hold(fds.read, HOLD, || ());
    ask(&mut c, "/big", "Connection: close\r\n");
    let began = c.peek(&mut [0u8; 1]);
    assert!(matches!(began, Ok(1)), "応答が始まらない: {began:?}");
    drop(c);
    d.assert_answers();
}
