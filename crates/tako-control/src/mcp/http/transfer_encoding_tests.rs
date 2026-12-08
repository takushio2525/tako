//! #3110 の GUI 内蔵の MCP HTTP（`TAKO_MCP_URL`）の `Transfer-Encoding` 付きの要求の断りのテスト
//! （本物の `McpServer::start_with` + 実の待ち受けへ生の TCP で送る）。
//!
//! 腕は `TAKO_3110_LEGACY`（A/B の門 `http_transfer_encoding::issue3110_legacy`）で要求ごとに決まるので、同じ
//! サーバーへ両方の腕を流せる。env を書き換えるので、各テストは `run_alone!` の子で走らせる。
//! 時間は「待つ上限」にだけ使い、実時間を比べる assert は置かない（`tests/test_timing_watchdog.rs`）

use super::*;
use crate::http_transfer_encoding::ISSUE3110_LEGACY_ENV;
use std::io::{Read, Write};
use std::net::TcpStream;

const TOKEN: &str = "t3110";
/// 応答を待つ上限（混み合った CI を見込む。相手が閉じれば待たない）
const BUDGET: Duration = Duration::from_secs(20);
const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t3110","version":"0"}}}"#;

/// 立てた MCP の HTTP（受けのループは子のプロセスが終わるまで回る）
struct Mcp {
    port: u16,
    _rx: futures::channel::mpsc::UnboundedReceiver<IncomingRequest>,
}

impl Mcp {
    fn start() -> Self {
        tako_core::test_child::assert_alone("mcp::http::transfer_encoding_tests::Mcp::start");
        std::env::remove_var(ISSUE3110_LEGACY_ENV);
        let (tx, rx) = futures::channel::mpsc::unbounded();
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
        Self { port, _rx: rx }
    }

    fn connect(&self) -> TcpStream {
        let s = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        s.set_read_timeout(Some(BUDGET)).expect("read timeout");
        s
    }

    /// 要求を書き（別のスレッド = 相手が読まずに畳んでも止まらない）、相手が閉じるか上限まで読んだ応答を返す
    #[cfg(unix)]
    fn exchange(&self, raw: Vec<u8>) -> String {
        let s = self.connect();
        let mut w = s.try_clone().expect("書き手");
        let writer = std::thread::spawn(move || {
            let _ = w.write_all(&raw);
        });
        let out = read_to_close(s);
        let _ = writer.join();
        out
    }

    /// 応答の頭が届くまで読み、最初の状態コードを返す（相手が閉じない形 = Windows でも使える）
    fn first_status(&self, raw: &str) -> Option<u16> {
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
}

#[cfg(unix)]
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

/// `initialize` の POST（トークンつき・`Content-Length`）
fn initialize_request() -> String {
    format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{INITIALIZE}",
        INITIALIZE.len()
    )
}

/// 本文の読みの上限（`MAX_BODY_BYTES`）を超える chunked の本文で、上限の後ろに別の要求（`initialize`）を置いた
/// POST。修正前は上限まで読んで断った後、読み残しが同じ接続の次の要求として捌かれた
#[cfg(unix)]
fn chunked_post_with_trailing_request() -> Vec<u8> {
    let limit = usize::try_from(MAX_BODY_BYTES).expect("上限は usize に収まる");
    let mut body = br#"{"jsonrpc":""#.to_vec();
    body.resize(limit, b'a');
    body.extend_from_slice(initialize_request().as_bytes());
    let mut raw = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(&body);
    raw.extend_from_slice(b"\r\n0\r\n\r\n");
    raw
}

/// 受け入れ条件 2: 認証の前に断り、断りの後に同じ接続で次の要求は処理されない。
/// 修正後は断りが 1 本だけ返って接続が閉じる。修正前（`TAKO_3110_LEGACY=1`）は読み残しの `initialize` にも答える。
/// 断った接続を畳むのは受け入れた接続を引き当てられる unix だけ（Windows は `Connection: close` だけ）
#[cfg(unix)]
#[test]
fn issue3110_mcpはchunkedの読み残しを次の要求として捌かない() {
    if tako_core::run_alone!(issue3110_mcpはchunkedの読み残しを次の要求として捌かない)
    {
        return;
    }
    let m = Mcp::start();
    let fixed = m.exchange(chunked_post_with_trailing_request());
    assert_eq!(
        statuses(&fixed),
        vec![411],
        "応答は断りの 1 本だけ: {fixed:.400}"
    );
    assert!(fixed.contains("\r\nConnection: close\r\n"), "{fixed:.400}");
    assert!(
        !fixed.contains("protocolVersion"),
        "読み残しの要求に答えた: {fixed:.400}"
    );

    std::env::set_var(ISSUE3110_LEGACY_ENV, "1");
    let legacy = m.exchange(chunked_post_with_trailing_request());
    std::env::remove_var(ISSUE3110_LEGACY_ENV);
    assert_eq!(
        statuses(&legacy),
        vec![400, 200],
        "修正前は読み残しの要求にも答える: {legacy:.400}"
    );
    assert!(legacy.contains("protocolVersion"), "{legacy:.400}");
}

/// 受け入れ条件 2: トークンの無い要求でも認証の前に 411 で断り、相手が閉じる。同じ接続へ後から書いた
/// 正しい要求は捌かれない。別の接続の `Content-Length` の要求には今までどおり答える（受け入れ条件 3）
#[cfg(unix)]
#[test]
fn issue3110_mcpは認証の前に断り断った接続を読まない() {
    if tako_core::run_alone!(issue3110_mcpは認証の前に断り断った接続を読まない) {
        return;
    }
    let m = Mcp::start();
    let mut s = m.connect();
    s.write_all(b"POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nTransfer-Encoding: chunked\r\n\r\n")
        .expect("要求の頭を送れる");
    let first = read_to_close(s.try_clone().expect("読み手"));
    assert_eq!(statuses(&first), vec![411], "{first:.400}");
    let _ = s.write_all(initialize_request().as_bytes());
    let after = read_to_close(s);
    assert!(
        statuses(&after).is_empty(),
        "後から書いた要求に答えた: {after:.400}"
    );
    // 別の接続の正規の要求
    let ok = m.exchange(initialize_request().into_bytes());
    assert_eq!(statuses(&ok), vec![200], "{ok:.400}");
    assert!(ok.contains("protocolVersion"), "{ok:.400}");
}

/// エッジケース: ヘッダの形・Origin・トークンの有無を問わず、`Transfer-Encoding` があれば最初に 411 で断る
/// （本文は送らない = 相手が畳まない Windows でも読み残しが無い）。修正前の形では従来の断り（401）のまま
#[test]
fn issue3110_mcpはヘッダの形を問わず最初に断る() {
    if tako_core::run_alone!(issue3110_mcpはヘッダの形を問わず最初に断る) {
        return;
    }
    let m = Mcp::start();
    let cases: Vec<(&str, String)> = vec![
        (
            "Transfer-Encoding と Content-Length の両方（トークンつき）",
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\n\
                 Content-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\n"
            ),
        ),
        (
            "値が空",
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nTransfer-Encoding:\r\n\r\n".to_string(),
        ),
        (
            "名前が小文字・値が chunked 以外",
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\ntransfer-encoding: gzip\r\n\r\n".to_string(),
        ),
        (
            "Origin の不一致より先",
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\n\
             Transfer-Encoding: chunked\r\n\r\n"
                .to_string(),
        ),
        (
            "トークン無し（401 より先）",
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nTransfer-Encoding: chunked\r\n\r\n"
                .to_string(),
        ),
    ];
    for (what, raw) in &cases {
        assert_eq!(m.first_status(raw), Some(411), "{what}");
    }
    std::env::set_var(ISSUE3110_LEGACY_ENV, "1");
    let no_token = &cases.last().expect("トークン無しの行").1;
    assert_eq!(
        m.first_status(no_token),
        Some(401),
        "修正前はトークンの断り"
    );
    std::env::remove_var(ISSUE3110_LEGACY_ENV);
    assert_eq!(
        m.first_status(&initialize_request()),
        Some(200),
        "Content-Length の要求には今までどおり答える"
    );
}
