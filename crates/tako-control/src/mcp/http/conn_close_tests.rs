//! #3171 の GUI 内蔵の MCP HTTP（`TAKO_MCP_URL`）の接続の fd の閉じ方のテスト（macOS だけの形。本物の
//! `McpServer::start_with` + 実の待ち受けへ生の TCP で送る）。
//!
//! - 読み側が先に閉じる: `Connection: close` の大きな応答が途中で切れた（remote daemon と同じ形）
//! - 書き側が先に閉じる: 本文を読まずに断ると、tiny_http は応答を書き終えて書き側を閉じた後に、残りの本文を
//!   読み側で読み捨てる。その待つ読みが EBADF で返ると接続を閉じてしまい、本文を送っている相手へ RST が返る
//!   （remote daemon は応答の前に読み捨てるので、この順にならない）
//!
//! 走査は本番の口（`adopt_upgraded_socket`）を別のスレッドで走らせる。注入の説明は `test_conn_close`。
//! 時間は「待つ上限」にだけ使い、実時間を比べる assert は置かない

use super::*;
use crate::test_conn_close::{self as inject, BIG, BUDGET, HOLD, SETTLE};
use std::io::{Read, Write};
use std::net::TcpStream;

const TOKEN: &str = "t3171";

/// 断られる要求の本文の長さ（tiny_http が頭と一緒に読み切らない 1 KB 超）と、1 回に送る長さ
const UNREAD_BODY: usize = 64 * 1024;
const PIECE: usize = 1024;

struct Mcp {
    port: u16,
}

impl Mcp {
    /// UI スレッドの代わりが、どの操作にも [`BIG`] バイトの文を返す受け口
    fn start() -> Self {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<IncomingRequest>();
        std::thread::spawn(move || {
            while let Some(incoming) =
                futures::executor::block_on(futures::StreamExt::next(&mut rx))
            {
                let _ = incoming.reply.send(Ok(json!({ "text": "x".repeat(BIG) })));
            }
        });
        let log: AcceptLog = Arc::new(|_: &str, _: Value| {});
        let (server, _handle) = McpServer::start_with(
            tx,
            TOKEN.into(),
            AcceptConfig::for_arm(false),
            RevivePolicy::current(),
            log,
        )
        .expect("起動");
        let port = server
            .url()
            .strip_prefix("http://127.0.0.1:")
            .and_then(|rest| rest.strip_suffix("/mcp"))
            .and_then(|p| p.parse().ok())
            .expect("URL のポート");
        Self { port }
    }

    fn connect(&self) -> TcpStream {
        let s = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        s.set_read_timeout(Some(BUDGET)).expect("読みの期限");
        s.set_write_timeout(Some(BUDGET)).expect("書きの期限");
        s
    }

    /// 別の要求の引き当てが `fd` を掴むまで待つ（居ない相手を探す = 開いている fd を全部見る）
    fn hold(&self, fd: i32) -> std::thread::JoinHandle<()> {
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let nobody = SocketAddr::from((Ipv4Addr::LOCALHOST, 1));
        inject::hold(fd, HOLD, || {
            std::thread::spawn(move || {
                assert!(local_endpoint::adopt_upgraded_socket(local, nobody).is_none());
            })
        })
    }

    /// 新しい接続の要求に答えるか
    fn assert_answers(&self) {
        let mut c = self.connect();
        let body = r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#;
        c.write_all(post(Some(TOKEN), body.len()).as_bytes())
            .and_then(|()| c.write_all(body.as_bytes()))
            .expect("要求を送れる");
        let got = inject::read_answer(&mut c);
        assert!(got.whole, "{got:?}");
        assert_eq!(got.status, "HTTP/1.1 200 OK");
    }
}

/// `Connection: close` の POST の頭
fn post(token: Option<&str>, len: usize) -> String {
    let auth = token.map_or_else(String::new, |t| format!("Authorization: Bearer {t}\r\n"));
    format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}Content-Type: application/json\r\n\
         Content-Length: {len}\r\nConnection: close\r\n\r\n"
    )
}

/// 走査が読み側の fd を掴んでいる間に閉じさせ、道具の大きな応答が最後まで届いたか
fn big_answer_is_whole() -> bool {
    let mcp = Mcp::start();
    let (mut c, fds) = inject::accepted(|| mcp.connect());
    let scan = mcp.hold(fds.read);
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"tako_read_pane","arguments":{"pane":1}}}"#;
    c.write_all(format!("{}{body}", post(Some(TOKEN), body.len())).as_bytes())
        .expect("要求を送れる");
    let got = inject::read_after_writer_sleeps(&mut c);
    assert_eq!(got.status, "HTTP/1.1 200 OK");
    scan.join().expect("走査");
    if got.whole {
        let answer: Value = serde_json::from_slice(&got.body).expect("JSON-RPC の応答");
        assert_eq!(answer["id"], 1);
        assert!(got.body.len() > BIG, "道具の応答が大きい");
    }
    mcp.assert_answers();
    got.whole
}

/// 走査が書き側の fd を掴んでいる間に、本文を読まずに断らせる。断りの後も残りの本文を最後まで受け取り、
/// 接続をきれいに閉じたか（途中で閉じると、送っている相手には RST が返る）
fn refusal_takes_the_rest_of_the_body() -> bool {
    let mcp = Mcp::start();
    let (mut c, fds) = inject::accepted(|| mcp.connect());
    let scan = mcp.hold(fds.write);
    let piece = [b'a'; PIECE];
    c.write_all(post(None, UNREAD_BODY).as_bytes())
        .and_then(|()| c.write_all(&piece))
        .expect("頭と本文の始まりを送れる");
    let got = inject::read_answer(&mut c);
    assert!(got.whole, "{got:?}");
    assert_eq!(got.status, "HTTP/1.1 401 Unauthorized");
    // 書き側を閉じるところまで進ませてから、残りを送る
    std::thread::sleep(SETTLE);
    let sent = (1..UNREAD_BODY / PIECE).all(|_| {
        let ok = c.write_all(&piece).is_ok();
        std::thread::sleep(Duration::from_millis(1));
        ok
    });
    let closed_cleanly = matches!(c.read(&mut [0u8; 1]), Ok(0));
    scan.join().expect("走査");
    mcp.assert_answers();
    sent && closed_cleanly
}

/// 受け入れ条件 2（#3171）: MCP の大きな応答（読み側が先に閉じる）
#[test]
fn issue3171_mcpの大きな応答は引き当てが重なっても最後まで届く() {
    if tako_core::run_alone!(issue3171_mcpの大きな応答は引き当てが重なっても最後まで届く)
    {
        return;
    }
    assert!(
        big_answer_is_whole(),
        "読み側の fd を閉じる瞬間に走査が重なり、大きな応答が途中で切れた（#3171）"
    );
}

/// 受け入れ条件 2（#3171）: MCP の断り（書き側が先に閉じる）
#[test]
fn issue3171_mcpの断りは引き当てが重なっても残りの本文を受け取ってから閉じる() {
    if tako_core::run_alone!(issue3171_mcpの断りは引き当てが重なっても残りの本文を受け取ってから閉じる)
    {
        return;
    }
    assert!(
        refusal_takes_the_rest_of_the_body(),
        "書き側の fd を閉じる瞬間に走査が重なり、本文を送っている途中の相手の接続を切った（#3171）"
    );
}

/// A/B（#3171 の旧アーム = 修正前の形）: 大きな応答が途中で切れる
#[test]
fn issue3171_ab_の旧アームはmcpの大きな応答が途中で切れる() {
    if tako_core::run_alone!(issue3171_ab_の旧アームはmcpの大きな応答が途中で切れる)
    {
        return;
    }
    std::env::set_var(local_endpoint::ISSUE3171_LEGACY_ENV, "1");
    assert!(
        !big_answer_is_whole(),
        "旧アームで切れない = 閉じる瞬間に重なっていない"
    );
}

/// A/B（#3171 の旧アーム）: 本文を送っている途中の相手の接続を切る
#[test]
fn issue3171_ab_の旧アームはmcpの断りの後に本文を送っている相手を切る() {
    if tako_core::run_alone!(issue3171_ab_の旧アームはmcpの断りの後に本文を送っている相手を切る)
    {
        return;
    }
    std::env::set_var(local_endpoint::ISSUE3171_LEGACY_ENV, "1");
    assert!(
        !refusal_takes_the_rest_of_the_body(),
        "旧アームで切れない = 閉じる瞬間に重なっていない"
    );
}
