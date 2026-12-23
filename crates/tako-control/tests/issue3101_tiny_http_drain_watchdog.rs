//! #3101 の番犬: 本文を読まずに捨てる要求の巨大な Content-Length で、HTTP の受け口がプロセスごと落ちない。
//!
//! ## 何が起きていたのか
//!
//! tiny_http 0.12.0（crates.io の最新）は、本文を読み切っていない要求を捨てるとき、残りの本文を読み捨てる前に
//! 「残りの長さ」ぶんのバッファを 1 回で確保していた（`EqualReader::drop` の `vec![0; remaining_to_read]`）。
//! 長さは相手が宣言した Content-Length そのものなので、仮想アドレス空間を超える値（例 2^50）の要求 1 本で
//! 確保が失敗し、`handle_alloc_error` でプロセスごと abort した。remote daemon は認証の前の断り（Origin の
//! 不一致・接続元の検証）でも、GUI 内蔵の MCP HTTP はトークン無しの 401 でも、要求を捨てた時点で落ちた
//! （同じ機械のプロセスなら誰でも送れる）。
//!
//! ## いまの形
//!
//! crates.io の配布物そのものへ `EqualReader::drop` の差分（上流 PR tiny-http/tiny-http#294 と同じ = 固定の
//! 8 KiB のバッファで読み捨てる）だけを当てた写し（`vendor/tiny_http/`）を `[patch.crates-io]` で使う。
//! 差分・理由・外す条件は `vendor/tiny_http/PATCHES.md`。同じ写しへ #3125 で `TaskPool::spawn` の差分
//! （上流 PR tiny-http/tiny-http#291 と同じ）も当てた（その形と振る舞いは `issue3125_tiny_http_task_pool_watchdog.rs`）。
//! #3147 で受け入れのスレッドの印と閉じるのを待たせる札（`src/lib.rs`）、#3171 で接続の fd を閉じるのを待たせる札
//! （`src/lib.rs`・`src/util/refined_tcp_stream.rs`）も足した（どちらも `issue3147_listener_fd_watchdog.rs`）。
//!
//! ## この番犬が見ること
//!
//! - 写しの各ファイルが PATCHES.md の表（配布物の sha256）と一致する。差分を当てた 5 ファイルと PATCHES.md
//!   だけが例外で、表に無いファイルが増えていない・写さなかったファイルが戻っていない（一括の書き換えで
//!   写しが黙って変わらない）
//! - `EqualReader::drop` が残りの長さで確保しない
//! - `Cargo.toml` の `[patch.crates-io]` / `exclude` と `Cargo.lock` が写しを指す
//! - 振る舞い: 素の tiny_http のサーバーと GUI 内蔵の MCP HTTP（`McpServer::start`）が、巨大な Content-Length の
//!   要求を捨てた後も生きていて次の要求に答える。修正前の tiny_http ではプロセスごと落ちるので
//!   `run_alone!` の子で走らせる（親は子の終了の状態で落ちる）
//!
//! remote daemon の振る舞いは `remote::huge_body_tests`（本番と同じ組み立て + 本物の `handle_request_v2`）。
//! 時間は「待つ上限」にだけ使い、実時間を比べる assert は置かない（`tests/test_timing_watchdog.rs`）

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

/// 仮想アドレス空間を超える値（修正前はこの長さの確保に失敗して abort した）。物理メモリには触れない
const P50: u64 = 1 << 50;
/// 修正前は `capacity overflow` の panic になった値（`isize::MAX + 1`）
const ISIZE_MAX_PLUS_1: u64 = i64::MAX as u64 + 1;
/// 応答を待つ上限（混み合った CI を見込む。届けば待たない）
const BUDGET: Duration = Duration::from_secs(20);

/// 差分を当てたファイル（配布物の sha256 と一致しないのが正しい。中身は下の検査と
/// `issue3125_tiny_http_task_pool_watchdog.rs`（`task_pool.rs`）・`issue3147_listener_fd_watchdog.rs`（`lib.rs`・
/// `refined_tcp_stream.rs`）で見る）
const PATCHED: [&str; 5] = [
    "src/lib.rs",
    "src/util/equal_reader.rs",
    "src/util/refined_tcp_stream.rs",
    "src/util/task_pool.rs",
    "Cargo.toml",
];
/// 写しに足したファイル
const ADDED: [&str; 1] = ["PATCHES.md"];
/// 写さなかったファイル（上流の TLS の例の鍵と証明書。鍵・証明書をリポジトリへ入れない = ルートの `.gitignore`）
const NOT_COPIED: [&str; 2] = ["examples/ssl-key.pem", "examples/ssl-cert.pem"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("リポジトリのルート")
        .to_path_buf()
}

fn vendor_dir() -> PathBuf {
    repo_root().join("vendor").join("tiny_http")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{} を読めない: {e}", path.display()))
}

/// PATCHES.md の表（`<sha256>  <相対パス>` の行）
fn manifest() -> BTreeMap<String, String> {
    let text = read(&vendor_dir().join("PATCHES.md"));
    text.lines()
        .filter_map(|line| {
            let (hash, path) = line.split_once("  ")?;
            (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| (path.to_string(), hash.to_string()))
        })
        .collect()
}

/// 写しの中のファイル（相対パス・区切りは `/`）
fn files_in(dir: &Path) -> BTreeSet<String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).expect("写しの dir を読める") {
            let path = entry.expect("dir の項目").path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path.strip_prefix(root).expect("写しの下");
                let parts: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                out.insert(parts.join("/"));
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(dir, dir, &mut out);
    out
}

fn sha256_hex(path: &Path) -> String {
    let bytes =
        std::fs::read(path).unwrap_or_else(|e| panic!("{} を読めない: {e}", path.display()));
    Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn 写しは配布物そのものに差分だけを当てた形() {
    let dir = vendor_dir();
    let manifest = manifest();
    assert_eq!(
        manifest.len(),
        47,
        "PATCHES.md の表は tiny_http-0.12.0.crate の全 47 ファイル"
    );
    let files = files_in(&dir);
    for path in &NOT_COPIED {
        assert!(manifest.contains_key(*path), "表に {path} がある");
        assert!(!files.contains(*path), "{path} は写さない（鍵・証明書）");
    }
    let expected: BTreeSet<String> = manifest
        .keys()
        .filter(|p| !NOT_COPIED.contains(&p.as_str()))
        .cloned()
        .chain(ADDED.iter().map(|p| (*p).to_string()))
        .collect();
    assert_eq!(
        files, expected,
        "写しのファイルの並びが配布物（写さなかった物を除く）+ PATCHES.md と一致する"
    );
    let mut drifted = Vec::new();
    for (path, hash) in &manifest {
        if NOT_COPIED.contains(&path.as_str()) || PATCHED.contains(&path.as_str()) {
            continue;
        }
        let actual = sha256_hex(&dir.join(path));
        if &actual != hash {
            drifted.push(path.clone());
        }
    }
    assert!(
        drifted.is_empty(),
        "写しのファイルが配布物と違う（差分は EqualReader::drop・TaskPool::spawn（#3125）・受け入れのスレッドの印と札（#3147）・接続の fd を閉じる所の札（#3171）と Cargo.toml の lints だけ）: {drifted:?}"
    );
    for path in &PATCHED {
        assert_ne!(
            &sha256_hex(&dir.join(path)),
            &manifest[*path],
            "{path} には差分が当たっている"
        );
    }
}

#[test]
fn equal_readerのdropは残りの長さで確保しない() {
    let src = read(&vendor_dir().join("src/util/equal_reader.rs"));
    let start = src
        .find("impl<R> Drop for EqualReader<R>")
        .expect("EqualReader の Drop");
    let end = start + src[start..].find("\n}\n").expect("Drop の終わり");
    let body = &src[start..end];
    assert!(
        !body.contains("vec!["),
        "捨て読みで残りの長さ（相手が宣言した Content-Length）ぶんを確保しない:\n{body}"
    );
    assert!(
        body.contains("let mut buf = [0u8; 8192];"),
        "固定の大きさのバッファで読み捨てる:\n{body}"
    );
    assert!(
        body.contains("remaining_to_read.min(buf.len())")
            && body.contains("self.reader.read(&mut buf[..want])"),
        "1 回の読みは残りとバッファの小さい方:\n{body}"
    );
}

#[test]
fn cargoの配線は写しを指す() {
    let root = repo_root();
    let manifest = read(&root.join("Cargo.toml"));
    // 節の見出しの行で切る（コメントの中の字面では切らない）
    let patch = manifest
        .split_once("\n[patch.crates-io]\n")
        .map(|(_, rest)| rest)
        .expect("ワークスペースの Cargo.toml に [patch.crates-io] がある");
    assert!(
        patch
            .lines()
            .take_while(|l| !l.starts_with('['))
            .any(|l| l.trim() == r#"tiny_http = { path = "vendor/tiny_http" }"#),
        "[patch.crates-io] で tiny_http を写しへ向ける"
    );
    assert!(
        manifest
            .lines()
            .any(|l| l.starts_with("exclude = ") && l.contains("\"vendor\"")),
        "写しは workspace の member にしない（fmt / clippy / test の対象外）"
    );
    let lock = read(&root.join("Cargo.lock"));
    let block = lock
        .split("[[package]]")
        .find(|b| b.contains("\nname = \"tiny_http\"\n"))
        .expect("Cargo.lock の tiny_http");
    assert!(
        !block.contains("source = "),
        "Cargo.lock の tiny_http は registry ではなく写し（path）を指す:\n{block}"
    );
    let vendored = read(&vendor_dir().join("Cargo.toml"));
    assert!(
        block.contains("\nversion = \"0.12.0\"\n") && vendored.contains("\nversion = \"0.12.0\"\n"),
        "写しと Cargo.lock の版が 0.12.0（写しを上げるなら PATCHES.md と表も作り直す）"
    );
    assert!(
        vendored.ends_with("\n[lints.rust]\nwarnings = \"allow\"\n"),
        "写しの警告は registry の依存だった頃と同じく黙らせる（警告ゲートを落とさない）"
    );
}

/// 要求の頭（と本文の頭）を送り、送信側を閉じて、応答の状態コードを返す（上限のうちに頭が届かなければ None）
fn send(port: u16, raw: &str) -> Option<u16> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(BUDGET)).expect("read timeout");
    s.write_all(raw.as_bytes()).expect("要求を送れる");
    s.shutdown(Shutdown::Write).expect("送信側を閉じる");
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out);
    text.strip_prefix("HTTP/1.1 ")
        // 切り出し安全: get は文字境界でなければ None を返す（panic しない）。状態コードは ASCII の 3 桁
        .and_then(|rest| rest.get(..3))
        .and_then(|code| code.parse().ok())
}

/// 素の tiny_http（写し）: 本文を読まずに応答する・応答の前に要求を捨てる（`into_writer`）のどちらでも、
/// 巨大な Content-Length の要求の後もサーバーが生きていて次の要求に答え、panic もしない
#[test]
fn 素のtiny_httpは巨大なcontent_lengthの要求を捨てても答え続ける() {
    // 修正前はプロセスごと abort するので、この 1 本だけの子で走らせる
    if tako_core::run_alone!(素のtiny_httpは巨大なcontent_lengthの要求を捨てても答え続ける)
    {
        return;
    }
    let server = std::sync::Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind"));
    let port = server.server_addr().to_ip().expect("TCP").port();
    let panics = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    {
        let (server, panics) = (server.clone(), panics.clone());
        std::thread::spawn(move || loop {
            let Ok(request) = server.recv() else { return };
            let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if request.url() == "/writer" {
                    // daemon の送り口と同じ: 要求を捨ててから書く
                    let mut w = request.into_writer();
                    let _ = w.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
                    let _ = w.flush();
                } else {
                    // MCP HTTP と同じ: 本文を読まずに書き、その後に要求を捨てる
                    let _ = request.respond(tiny_http::Response::empty(401));
                }
            }));
            if let Err(e) = handled {
                let text = e
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| e.downcast_ref::<String>().cloned())
                    .unwrap_or_default();
                panics.lock().unwrap().push(text);
            }
        });
    }
    for path in ["/respond", "/writer"] {
        for len in [P50, ISIZE_MAX_PLUS_1] {
            let raw =
                format!("POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {len}\r\n\r\n");
            let want = if path == "/writer" { 403 } else { 401 };
            assert_eq!(send(port, &raw), Some(want), "{path}・Content-Length {len}");
            let next = "GET /respond HTTP/1.1\r\nHost: localhost\r\n\r\n";
            assert_eq!(send(port, next), Some(401), "{path}・{len} の後も答える");
        }
    }
    assert!(
        panics.lock().unwrap().is_empty(),
        "panic しない（修正前は isize::MAX + 1 で capacity overflow）: {:?}",
        panics.lock().unwrap()
    );
}

/// GUI 内蔵の MCP HTTP（本物の `McpServer::start`）: トークン無しの 401・Origin の不一致の 403・認証の後に
/// 本文の途中で閉じる、のどれでも、巨大な Content-Length の要求の後も生きていて `initialize` に答える
#[test]
fn mcp_httpは巨大なcontent_lengthの要求の後も答え続ける() {
    // 修正前は GUI のプロセスごと abort した形なので、この 1 本だけの子で走らせる
    if tako_core::run_alone!(mcp_httpは巨大なcontent_lengthの要求の後も答え続ける) {
        return;
    }
    const TOKEN: &str = "tok3101";
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let server = tako_control::McpServer::start(tx, TOKEN.into()).expect("MCP HTTP を立てる");
    let port: u16 = server
        .url()
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches("/mcp")
        .parse()
        .expect("ポート");
    let initialize = || {
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t3101","version":"0"}}}"#;
        let raw = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        send(port, &raw)
    };
    assert_eq!(initialize(), Some(200), "立てた直後");
    let cases = [
        (
            "トークン無し",
            format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {P50}\r\n\r\n"),
            Some(401),
        ),
        (
            "Origin の不一致",
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\nContent-Length: {P50}\r\n\r\n"
            ),
            Some(403),
        ),
        (
            "認証の後に本文の途中で閉じる",
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {P50}\r\n\r\n{{}}"
            ),
            None,
        ),
        (
            "認証の後に本文の途中で閉じる（isize::MAX + 1）",
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {ISIZE_MAX_PLUS_1}\r\n\r\n{{}}"
            ),
            None,
        ),
    ];
    for (what, raw, want) in cases {
        let got = send(port, &raw);
        if let Some(want) = want {
            assert_eq!(got, Some(want), "{what} の断り");
        } else {
            // 本文 `{}` は JSON-RPC として読めるが要求ではない。応答の中身は問わず、返ることだけを見る
            assert!(got.is_some(), "{what} にも応答が返る");
        }
        assert_eq!(initialize(), Some(200), "{what} の後も initialize に答える");
    }
}
