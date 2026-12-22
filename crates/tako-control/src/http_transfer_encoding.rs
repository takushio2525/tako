//! `Transfer-Encoding` 付きの要求を入口で断る（#3110。remote daemon と GUI 内蔵の MCP HTTP の 1 実装）
//!
//! ## 何が起きていたのか
//!
//! tiny_http 0.12.0（`vendor/tiny_http/`）は `Transfer-Encoding` ヘッダのある要求の本文を、値を見ずに chunked として
//! 読む（`src/request.rs` の `new_request`）。chunked の本文を途中までしか読まずに応答すると、**読み残しを読み捨てず、
//! 同じ接続の次の要求として読む**（`src/util/sequential.rs` の `Drop` は残りを読まずに接続の読み手を次の要求へ渡す。
//! Content-Length の本文は `EqualReader` の drop が読み捨てるので起きない。上流 tiny-http#147 と同じ性質）。
//! tako のハンドラは本文を上限つきで途中まで読むことがある（daemon の JSON の本文・MCP の本文）ので、前段から見れば
//! 本文の続きのバイト列が、tiny_http には次の要求になった（要求の区切りが前段と後段で分かれる）。
//!
//! ## いまの形
//!
//! - **入口で断る**: remote daemon（`remote.rs` の `handle_request_v2` の先頭 = Origin の検証より前。`/ws` の腕へも
//!   回さない）と GUI 内蔵の MCP HTTP（`mcp/http.rs` の `handle_http` の先頭 = Origin・トークンの検証より前）は、
//!   `Transfer-Encoding` ヘッダが 1 本でもある要求を **411 Length Required** で断る。値（`chunked` も含む・空も含む）・
//!   名前の大文字小文字・本数・`Content-Length` の有無を問わない。判定（[`has_transfer_encoding`]）は tiny_http が
//!   本文を chunked で読むと決めるのと同じ式なので、tako のハンドラが chunked の本文を読むことは無い。本文は
//!   1 バイトも読まない
//! - **断った接続は畳む**（[`respond_closing`]）: ① 応答の頭を自分で組んで `Connection: close` 付きで書き（tiny_http は
//!   `Response` へ足した `Connection` ヘッダを捨てる = `src/response.rs` の `add_header`）、② 書き終えたら受け入れた
//!   接続の受信側を畳み（以後に届くバイト列は要求として読まれない）、③ 書き手を手放す前に送信側も畳む（tiny_http が
//!   読み残しを要求として読めずに書く 400 を、断りの後ろへ続けさせない）。前段（Go の `httputil.ReverseProxy`）は
//!   `Connection: close` を見てこの接続を使い回さない。**受信側を畳むのは書いた後**: macOS は受信側を畳んだ後に
//!   届いたデータへ RST を返し、その後の書き込みは相手に届かない（先に書いた分は RST の後も相手が読める = 実測）。
//!   畳んでから書くと、本文を送り続けている相手には断りが何も届かなかった
//! - 受け入れた接続を引き当てられない形（Windows・UDS・#3056 の旧アーム）は畳めない（`Connection: close` だけ）。
//!   本文を読まないので、前段越しの読み残しの先頭は chunk の大きさの行になり、tiny_http が要求の行として読めずに
//!   400 で切る
//! - 既知の制約: tiny_http は `into_writer` が本文の読み手を手放した時点で同じ接続の次の要求の頭を読み始めるので、
//!   受信側を畳むまでに読めたバイト列（要求の頭と同じ読みで先読みしていた最大 1 KiB と、断りを書き終えるまでに
//!   届いた分）に **chunk の形をしていない**要求がまるごとあれば、それは次の要求として読まれる。これは送り手が
//!   本文の外に書いた自分の次の要求（パイプライン）で、本文に隠した要求ではない（前段は本文を chunk に組み直して
//!   送り、応答を受けるまで同じ接続に次の要求を送らないので、前段越しには起きない）。その要求も 1 本ずつ同じ検証を通る
//!
//! 正規の呼び手は `Transfer-Encoding` を付けない: PWA の本文は `JSON.stringify` と `FormData` だけで長さが決まる
//! （`web/tako-remote/src/api.js` / `pages/files.jsx`。Service Worker は `/api/` を素通しする）。CLI の管理 API と停止要求・
//! GUI のセルフテストの MCP の要求は `Content-Length` 付きの生の要求、自己疎通は本文の無い GET。エージェント
//! （claude / codex / agy）は stdio の `tako mcp serve`（IPC）で繋ぐので HTTP を通らない。
//!
//! A/B（`TAKO_3110_LEGACY=1`）は修正前の形 = 断らない。env は検証プロセスの門
//! （`tako_core::paths::is_verification_process`）の内側でだけ読む。番犬は `tests/issue3110_transfer_encoding_watchdog.rs`。

use std::io::{self, Write as _};
use std::net::{Shutdown, TcpStream};

/// #3110 の A/B の env（`1` = 修正前の形 = `Transfer-Encoding` 付きの要求を断らない）
pub const ISSUE3110_LEGACY_ENV: &str = "TAKO_3110_LEGACY";

/// 断りの状態コード（Length Required = 本文は `Content-Length` で送ること）
pub const STATUS: u16 = 411;

/// #3110 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3110_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3110_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// ヘッダの並びに `Transfer-Encoding` があるか。tiny_http が本文を chunked で読むと決めるのと**同じ式**
/// （`vendor/tiny_http/src/request.rs` の `new_request` = 名前を大文字小文字を無視して比べ、値は見ない）
pub fn has_transfer_encoding(headers: &[tiny_http::Header]) -> bool {
    headers.iter().any(|h| h.field.equiv("Transfer-Encoding"))
}

/// この要求を入口で断るか（A/B の旧アームでは断らない）
pub fn refuses(request: &tiny_http::Request) -> bool {
    has_transfer_encoding(request.headers()) && !issue3110_legacy()
}

/// 断りの応答を書いて接続を畳む（daemon と MCP HTTP の 1 実装。手順はモジュールの頭）。
///
/// `sock` は受け入れた接続の複製（引き当てられない形 = None。畳めず `Connection: close` だけになる）。
/// `headers` は足すヘッダ（CORS など。CR / LF を含むものは書かない）。`body` があれば
/// `Content-Type: application/json` で送る（HEAD の要求には本文を書かない）
pub fn respond_closing(
    request: tiny_http::Request,
    headers: &[tiny_http::Header],
    body: Option<&str>,
    sock: Option<&TcpStream>,
) -> io::Result<()> {
    let head_only = *request.method() == tiny_http::Method::Head;
    let head = response_head(headers, body);
    // ① tiny_http は `Response` へ足した `Connection` を捨てるので、頭を自分で組んで書き手へ直に書く
    let mut writer = request.into_writer();
    let written = writer.write_all(head.as_bytes()).and_then(|()| {
        match body {
            Some(b) if !head_only => writer.write_all(b.as_bytes())?,
            _ => {}
        }
        writer.flush()
    });
    if let Some(s) = sock {
        // ② 書き終えてから受信側を畳む（以後に届くバイト列は要求として読まれない）。先に畳むと、本文を送り続けている
        //    相手へ macOS が RST を返し、断りが届かない（先に書いた分は RST の後も相手が読める = 実測）
        let read_closed = s.shutdown(Shutdown::Read).is_ok();
        // ③ 書き手を手放す前に送信側も畳む（手放すと、tiny_http が読み残しを読めずに書く 400 が後ろへ続く）。
        //    受信側を畳めていたら `Write` だけを畳む: macOS（XNU の `soshutdownlock`）は受信側を畳み済みのソケットへの
        //    `SHUT_RDWR` を ENOTCONN で返し、**送信側を畳まない**（実測）
        let _ = s.shutdown(if read_closed {
            Shutdown::Write
        } else {
            Shutdown::Both
        });
    }
    drop(writer);
    ignore_client_closing(written)
}

/// 断りの応答の頭（状態行・足すヘッダ・`Content-Length`・`Connection: close`・空行）
fn response_head(headers: &[tiny_http::Header], body: Option<&str>) -> String {
    let mut head = format!("HTTP/1.1 {STATUS} Length Required\r\n");
    if body.is_some() {
        head.push_str("Content-Type: application/json\r\n");
    }
    for h in headers {
        let (name, value) = (h.field.as_str().as_str(), h.value.as_str());
        // 固定の値しか渡らないが、頭の区切りを崩すものは書かない
        if name.contains(['\r', '\n']) || value.contains(['\r', '\n']) {
            continue;
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    let len = body.map_or(0, str::len);
    head.push_str(&format!(
        "Content-Length: {len}\r\nConnection: close\r\n\r\n"
    ));
    head
}

/// 相手が閉じた誤りは成功として扱う（tiny_http の `Request::respond` と同じ集合）
fn ignore_client_closing(result: io::Result<()>) -> io::Result<()> {
    result.or_else(|e| match e.kind() {
        io::ErrorKind::BrokenPipe
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::ConnectionRefused
        | io::ErrorKind::ConnectionReset => Ok(()),
        _ => Err(e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(raw: &str) -> tiny_http::Header {
        raw.parse().expect("ヘッダとして読める")
    }

    #[test]
    fn issue3110_値と大文字小文字と本数を問わずに見つける() {
        for raw in [
            "Transfer-Encoding: chunked",
            "transfer-encoding: chunked",
            "TRANSFER-ENCODING: gzip, chunked",
            "Transfer-Encoding: identity",
            "Transfer-Encoding:",
        ] {
            assert!(has_transfer_encoding(&[header(raw)]), "{raw:?}");
        }
        // Content-Length と並んでいても・2 本あっても断る
        assert!(has_transfer_encoding(&[
            header("Content-Length: 10"),
            header("Transfer-Encoding: chunked"),
            header("Transfer-Encoding: chunked"),
        ]));
        // 無ければ断らない（Content-Length・TE（応答の転送の形の希望）・似た名前）
        for raw in [
            "Content-Length: 10",
            "TE: trailers",
            "X-Transfer-Encoding: chunked",
        ] {
            assert!(!has_transfer_encoding(&[header(raw)]), "{raw:?}");
        }
        assert!(!has_transfer_encoding(&[]));
    }

    #[test]
    fn issue3110_応答の頭は_connection_close_付きで区切りを崩すヘッダを書かない() {
        let cors = [
            header("Access-Control-Allow-Origin: https://example.ts.net"),
            tiny_http::Header::from_bytes(&b"X-Bad"[..], &b"a\r\nX-Injected: 1"[..])
                .expect("ASCII なので組める"),
        ];
        let head = response_head(&cors, Some(r#"{"error":"x"}"#));
        assert!(
            head.starts_with("HTTP/1.1 411 Length Required\r\n"),
            "{head}"
        );
        assert!(head.contains("\r\nConnection: close\r\n"), "{head}");
        assert!(head.contains("\r\nContent-Length: 13\r\n"), "{head}");
        assert!(
            head.contains("\r\nContent-Type: application/json\r\n"),
            "{head}"
        );
        assert!(
            head.contains("\r\nAccess-Control-Allow-Origin: https://example.ts.net\r\n"),
            "{head}"
        );
        assert!(!head.contains("X-Injected"), "{head}");
        assert!(head.ends_with("\r\n\r\n"), "{head}");
        // 本文なし（MCP HTTP の断り）
        let bare = response_head(&[], None);
        assert_eq!(
            bare,
            "HTTP/1.1 411 Length Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    }

    #[test]
    fn issue3110_ab_は検証プロセスの中でだけ読む() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue3110_ab_は検証プロセスの中でだけ読む) {
            return;
        }
        assert!(tako_core::paths::is_verification_process());
        std::env::remove_var(ISSUE3110_LEGACY_ENV);
        assert!(!issue3110_legacy());
        for on in ["1", "true", "on"] {
            std::env::set_var(ISSUE3110_LEGACY_ENV, on);
            assert!(issue3110_legacy(), "{on:?}");
        }
        for off in ["0", "", "off", "yes"] {
            std::env::set_var(ISSUE3110_LEGACY_ENV, off);
            assert!(!issue3110_legacy(), "{off:?}");
        }
        std::env::remove_var(ISSUE3110_LEGACY_ENV);
    }
}
