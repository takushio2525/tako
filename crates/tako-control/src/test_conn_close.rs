//! tiny_http が受け入れた接続の fd を閉じる瞬間に、開いている fd の走査を重ねる注入（#3171。macOS のテスト専用。
//! `run_alone!` の子の中だけで使う）。
//!
//! tiny_http は 1 つの接続に fd を 2 本持つ: accept の fd が**書き側**、その `try_clone` が**読み側**
//! （`RefinedTcpStream::new`）。片方を先に閉じるので、XNU がソケット本体を排出中（`SS_DRAINING`）にすると、
//! まだ使っているもう片方の**待つ**読み書きが EBADF で返る:
//!
//! - 読み側が先（[`hold`] の的 = [`Halves::read`]）: 応答を書いている途中で切れる
//! - 書き側が先（的 = [`Halves::write`]）: 断りの後の残りの本文の読み捨てが打ち切られ、本文を送っている相手へ
//!   RST が返る
//!
//! 負荷は作らない: fd を掴む窓は `local_endpoint::stretch`（`select` で待つだけ）。掴むのは本番の走査の口で、
//! 相手（テスト）は**掴まれたのを見てから**要求を送る = 閉じる瞬間は必ず掴まれている間に来る。
//! 使い手: remote daemon（`remote::conn_close_tests`）と GUI 内蔵の MCP の HTTP（`mcp::http::conn_close_tests`）

use std::io::Read;
use std::net::TcpStream;
use std::time::{Duration, Instant};

use crate::platform::local_endpoint::stretch;

/// 状態を待つ上限（混み合った CI を見込む。満たせば待たない）
pub const BUDGET: Duration = Duration::from_secs(30);

/// fd を掴む最長の時間（修正前の形は閉じた時点で放れる。修正後は閉じる側がこの時間だけ待つ）
pub const HOLD: Duration = Duration::from_secs(3);

/// 掴む者・書き手が syscall で眠り切るまでの間
pub const SETTLE: Duration = Duration::from_millis(300);

/// 応答の本文の長さ（読まない相手のソケットのバッファに収まらない = 書き手が必ず待つ）
pub const BIG: usize = 4 * 1024 * 1024;

pub fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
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

/// 要求をまだ送っていない接続の、受け入れた側の fd 2 本
#[derive(Debug, Clone, Copy)]
pub struct Halves {
    pub write: i32,
    pub read: i32,
}

/// `connect` で繋ぎ、受け入れた側の 2 本を引く（要求はまだ送らない）。取り違えると閉じる瞬間に重ならないので、
/// 見分け方は `stretch::accepted_halves` が守る
pub fn accepted(connect: impl FnOnce() -> TcpStream) -> (TcpStream, Halves) {
    let (c, [write, read]) = stretch::accepted_halves(BUDGET, || {
        let c = connect();
        let me = c.local_addr().expect("自分側の名前");
        (c, me)
    })
    .expect("受け入れた接続の fd が 2 本になる");
    (c, Halves { write, read })
}

/// `fd` を的にして `scan`（走査を起こす操作。見張りの周期に任せるなら何もしない）を走らせ、走査が掴むまで待つ
pub fn hold<T>(fd: i32, hold: Duration, scan: impl FnOnce() -> T) -> T {
    stretch::arm(&[fd], hold);
    let out = scan();
    assert!(
        wait_until(|| stretch::held() == [fd]),
        "走査が接続の fd に当たらない（注入が効いていない）"
    );
    std::thread::sleep(SETTLE);
    out
}

/// 読んだ応答
#[derive(Debug)]
pub struct Answer {
    pub status: String,
    /// `Content-Length` の本文が最後まで届いたか
    pub whole: bool,
    pub body: Vec<u8>,
}

/// 応答が始まってから書き手が送信のバッファを埋めて眠るまで読まずに待ち、それから終わりまで読む
/// （読みながらだと、書き手が一度も待たずに書き終えることがある）
pub fn read_after_writer_sleeps(c: &mut TcpStream) -> Answer {
    c.set_read_timeout(Some(BUDGET)).expect("読みの期限");
    let began = c.peek(&mut [0u8; 1]);
    assert!(matches!(began, Ok(1)), "応答が始まらない: {began:?}");
    std::thread::sleep(SETTLE);
    read_answer(c)
}

/// 応答を 1 つ、本文の終わりか接続の終わりまで読む
pub fn read_answer(c: &mut TcpStream) -> Answer {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        c.read_exact(&mut byte).expect("応答の頭が届く");
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let len: usize = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .and_then(|v| v.trim().parse().ok())
        })
        .expect("Content-Length つきの応答");
    let mut body = Vec::new();
    let _ = c
        .take(u64::try_from(len).expect("長さ"))
        .read_to_end(&mut body);
    Answer {
        status: head.lines().next().unwrap_or_default().to_string(),
        whole: body.len() == len,
        body,
    }
}
