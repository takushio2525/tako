//! **#3110 の番犬**: remote daemon と GUI 内蔵の MCP HTTP の入口で、`Transfer-Encoding` 付きの要求を本文を読む前に
//! 断り、断った接続を畳む形を外さない。
//!
//! ## 何が起きていたのか
//!
//! tiny_http 0.12.0 は `Transfer-Encoding` 付きの要求の本文を chunked として読み、途中までしか読まずに応答すると
//! 読み残しを読み捨てずに同じ接続の次の要求として読む。tako のハンドラは本文を上限つきで途中まで読むことがあるので、
//! 前段から見れば本文の続きのバイト列が、tiny_http には次の要求になった（要求の区切りが前段と後段で分かれる）。
//! いまは入口で断り（`http_transfer_encoding`）、本文を 1 バイトも読まない。
//!
//! ## ここで止めるもの（file:line で名指す）
//!
//! 1. daemon: `handle_request_v2` の断り（`http_transfer_encoding::refuses(&request)` → `return refuse_transfer_encoding`）が、
//!    Origin の検証・管理 API・層①・本文の読みのどれよりも前にある。`dispatch_one` の `/ws` の腕の条件は
//!    `Transfer-Encoding` 付きの要求を除く（`/ws` の腕へ回すと断りを通らない）。`refuse_transfer_encoding` は
//!    `remote_http_send::respond_closing`（引き当てたソケットで畳む送り口）で書き、`respond_closing` は `ARMED` を渡す
//! 2. MCP HTTP: `handle_http` の断り（`return refuse_transfer_encoding(request, local)`）が Origin・トークンの検証・
//!    本文の読みより前にあり、`refuse_transfer_encoding` は受け入れた接続を `adopt_upgraded_socket` で引き当てて
//!    `respond_closing` で畳む
//! 3. 判定と送り口（`http_transfer_encoding.rs`）:
//!    - `has_transfer_encoding` は tiny_http が chunked で読むと決めるのと同じ式（`headers.iter().any(|h| h.field.equiv("Transfer-Encoding"))`）
//!    - `refuses` は A/B の旧アームの外で断る
//!    - `respond_closing` は `into_writer()` → 書いて `flush()` → 受信側を畳む → 送信側を畳む（受信側を畳めたら
//!      `Shutdown::Write`。macOS は受信側を畳み済みのソケットへの `SHUT_RDWR` を ENOTCONN で返し送信側を畳まない）→
//!      書き手を手放す、の順。受信側を書く前に畳むと、本文を送り続けている相手へ macOS が RST を返して断りが届かない
//!    - 応答の頭に `Connection: close` を書く（tiny_http は `Response` に足した `Connection` を捨てる）
//! 4. A/B のゲート（`TAKO_3110_LEGACY`）は製品コードに 1 か所で、検証プロセスの門の内側で読む
//!
//! ## 相方
//!
//! 振る舞いのテスト: `remote::transfer_encoding_tests::issue3110_*`（本番と同じ組み立ての daemon へ生の TCP で、
//! chunked の読み残しの要求が修正前は捌かれ修正後は捌かれない・断った接続を読まない・ヘッダの形を問わず最初に断る・
//! Content-Length の JSON と添付は今までどおり通る）、`mcp::http::transfer_encoding_tests::issue3110_*`（同じことを
//! 本物の `McpServer`）、`http_transfer_encoding::tests::issue3110_*`（判定・応答の頭・A/B の門）。

use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

#[path = "common/call_graph.rs"]
mod call_graph;

const REMOTE: &str = "crates/tako-control/src/remote.rs";
const SEND: &str = "crates/tako-control/src/remote_http_send.rs";
const MCP: &str = "crates/tako-control/src/mcp/http.rs";
const TE: &str = "crates/tako-control/src/http_transfer_encoding.rs";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

fn read_rel(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める（消した / 改名したなら番犬も追うこと）: {e}"))
}

/// コメント・文字列・テスト領域を潰した眺め（`code`）と、テスト領域だけを潰した本文（`text`。文字列の字面を見る）。
/// どちらもバイト位置・行番号は原文と同じ
struct View {
    src: call_graph::Source,
    text: String,
}

fn view(rel: &str, raw: &str) -> View {
    let text = production_range::scan(raw).text;
    View {
        src: call_graph::Source::new(rel, &text),
        text,
    }
}

/// 関数の本体（`{` から `}` まで。バイト位置）と `fn` の行
fn fn_body(v: &View, name: &str) -> Option<(usize, usize, usize)> {
    v.src
        .fns()
        .iter()
        .find(|f| f.name == name && matches!(f.owner, call_graph::Owner::Free))
        .map(|f| (f.body.0, f.body.1 + 1, f.line))
}

fn missing(rel: &str, what: &str) -> String {
    format!("{rel}: `{what}` が無い（改名したなら番犬も追うこと）")
}

/// `needle` が本体の中で `before` のどれよりも前に（あれば）現れるか。`needle` が無ければ None
fn first_before(body: &str, needle: &str, before: &[&str]) -> Option<Vec<String>> {
    let at = body.find(needle)?;
    Some(
        before
            .iter()
            .filter(|b| body.find(**b).is_some_and(|p| p < at))
            .map(|b| (*b).to_string())
            .collect(),
    )
}

/// 1 の本体: daemon の入口
fn daemon_offenders(remote_raw: &str, send_raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let remote = view(REMOTE, remote_raw);
    let code = &remote.src.code;
    match fn_body(&remote, "handle_request_v2") {
        None => out.push(missing(REMOTE, "fn handle_request_v2")),
        Some((s, e, line)) => {
            let body = &code[s..e];
            let refusal = "if crate::http_transfer_encoding::refuses(&request) {\n        return refuse_transfer_encoding(request,";
            match first_before(
                body,
                refusal,
                &[
                    "check_request_origin(",
                    "check_admin(",
                    "identify_tailnet(",
                    "read_json_body(",
                    "as_reader(",
                    "respond(",
                    "refuse(",
                ],
            ) {
                None => out.push(format!(
                    "{REMOTE}:{line}（fn handle_request_v2）: `Transfer-Encoding` 付きの要求を断る \
                     `if crate::http_transfer_encoding::refuses(&request) {{ return refuse_transfer_encoding(request, … }}` が無い \
                     = chunked の本文の読み残しが同じ接続の次の要求として読まれる（#3110）"
                )),
                Some(earlier) if !earlier.is_empty() => out.push(format!(
                    "{REMOTE}:{line}（fn handle_request_v2）: `Transfer-Encoding` の断りより前に {earlier:?} がある \
                     = 断る前に本文を読む・別の断りで tiny_http に読み残しを渡す（#3110）"
                )),
                Some(_) => {}
            }
        }
    }
    // dispatch_one の `/ws` の腕: `is_ws_upgrade(&request)` を条件にする `if` は Transfer-Encoding 付きを除く
    let mut ws_arms = 0usize;
    for (at, _) in code.match_indices("is_ws_upgrade(&request)") {
        let Some(if_at) = code[..at].rfind("if ") else {
            continue;
        };
        let cond_end = code[at..].find('{').map_or(code.len(), |p| at + p);
        let cond = &code[if_at..cond_end];
        if !cond.contains("path == ") {
            continue;
        }
        ws_arms += 1;
        if !cond.contains("!crate::http_transfer_encoding::refuses(&request)") {
            out.push(format!(
                "{REMOTE}:{}: `/ws` の腕の条件が `Transfer-Encoding` 付きの要求を除いていない \
                 （`&& !crate::http_transfer_encoding::refuses(&request)`）= その要求は断りを通らない（#3110）",
                remote.src.line_of(at)
            ));
        }
    }
    if ws_arms == 0 {
        out.push(missing(
            REMOTE,
            "`/ws` の腕（`path == \"/ws\" && is_ws_upgrade(&request)`）",
        ));
    }
    match fn_body(&remote, "refuse_transfer_encoding") {
        None => out.push(missing(REMOTE, "fn refuse_transfer_encoding")),
        Some((s, e, line)) => {
            if !code[s..e].contains("crate::remote_http_send::respond_closing(request,") {
                out.push(format!(
                    "{REMOTE}:{line}（fn refuse_transfer_encoding）: 断りを `remote_http_send::respond_closing` で書いていない \
                     = 断った接続が畳まれず、同じ接続の次の要求が読まれる（#3110）"
                ));
            }
        }
    }
    let send = view(SEND, send_raw);
    match fn_body(&send, "respond_closing") {
        None => out.push(missing(SEND, "fn respond_closing")),
        Some((s, e, line)) => {
            let body = &send.src.code[s..e];
            if !body.contains("ARMED.with(")
                || !body.contains("crate::http_transfer_encoding::respond_closing(")
            {
                out.push(format!(
                    "{SEND}:{line}（fn respond_closing）: 引き当てたソケット（`ARMED`）を \
                     `http_transfer_encoding::respond_closing` へ渡していない = 断った接続が畳まれない（#3110）"
                ));
            }
        }
    }
    out
}

/// 2 の本体: MCP HTTP の入口
fn mcp_offenders(mcp_raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mcp = view(MCP, mcp_raw);
    let code = &mcp.src.code;
    match fn_body(&mcp, "handle_http") {
        None => out.push(missing(MCP, "fn handle_http")),
        Some((s, e, line)) => {
            let body = &code[s..e];
            let refusal = "if crate::http_transfer_encoding::refuses(&request) {\n        return refuse_transfer_encoding(request, local);";
            match first_before(body, refusal, &["header_value(", "as_reader(", "respond("]) {
                None => out.push(format!(
                    "{MCP}:{line}（fn handle_http）: `Transfer-Encoding` 付きの要求を断る \
                     `if crate::http_transfer_encoding::refuses(&request) {{ return refuse_transfer_encoding(request, local); }}` が無い（#3110）"
                )),
                Some(earlier) if !earlier.is_empty() => out.push(format!(
                    "{MCP}:{line}（fn handle_http）: `Transfer-Encoding` の断りより前に {earlier:?} がある \
                     = Origin・トークンの検証や本文の読みの後で断っている（#3110）"
                )),
                Some(_) => {}
            }
        }
    }
    match fn_body(&mcp, "refuse_transfer_encoding") {
        None => out.push(missing(MCP, "fn refuse_transfer_encoding")),
        Some((s, e, line)) => {
            let body = &code[s..e];
            if !body.contains("adopt_upgraded_socket(local, peer)")
                || !body.contains("crate::http_transfer_encoding::respond_closing(")
            {
                out.push(format!(
                    "{MCP}:{line}（fn refuse_transfer_encoding）: 受け入れた接続を引き当てて \
                     （`adopt_upgraded_socket(local, peer)`）`respond_closing` で畳んでいない（#3110）"
                ));
            }
        }
    }
    out
}

/// 3 の本体: 判定と送り口
fn module_offenders(te_raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let te = view(TE, te_raw);
    let code = &te.src.code;
    match fn_body(&te, "has_transfer_encoding") {
        None => out.push(missing(TE, "fn has_transfer_encoding")),
        Some((s, e, line)) => {
            let body: String = te.text[s..e]
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if body != r#"{headers.iter().any(|h|h.field.equiv("Transfer-Encoding"))}"# {
                out.push(format!(
                    "{TE}:{line}（fn has_transfer_encoding）: 判定が tiny_http が chunked で読むと決める式 \
                     （`headers.iter().any(|h| h.field.equiv(\"Transfer-Encoding\"))` = 値を見ない）と違う \
                     = 断らずに chunked で読まれる要求が残る（#3110）: {body}"
                ));
            }
        }
    }
    match fn_body(&te, "refuses") {
        None => out.push(missing(TE, "fn refuses")),
        Some((s, e, line)) => {
            let body = &code[s..e];
            if !body.contains("has_transfer_encoding(request.headers())")
                || !body.contains("!issue3110_legacy()")
            {
                out.push(format!(
                    "{TE}:{line}（fn refuses）: `has_transfer_encoding(request.headers())` を A/B の旧アームの外で断っていない（#3110）"
                ));
            }
        }
    }
    match fn_body(&te, "respond_closing") {
        None => out.push(missing(TE, "fn respond_closing")),
        Some((s, e, line)) => {
            let body = &code[s..e];
            let steps = [
                "request.into_writer()",
                "writer.flush()",
                "s.shutdown(Shutdown::Read)",
                "Shutdown::Write",
                "drop(writer)",
            ];
            let at: Vec<Option<usize>> = steps.iter().map(|n| body.find(n)).collect();
            let ordered = at.iter().all(Option::is_some)
                && at
                    .windows(2)
                    .all(|w| matches!(w, [Some(a), Some(b)] if a < b));
            if !ordered {
                out.push(format!(
                    "{TE}:{line}（fn respond_closing）: `into_writer()` → 書いて `flush()` → 受信側を畳む → 送信側を畳む \
                     （受信側を畳めたら `Shutdown::Write`。macOS は畳み済みの受信側があると `SHUT_RDWR` で送信側を畳まない）\
                     → 書き手を手放す、の順になっていない = 書く前に受信側を畳むと本文を送り続ける相手へ RST で断りが届かない・\
                     断りの後ろに tiny_http の 400 が続く・次の要求が読まれる（#3110）: {steps:?} → {at:?}"
                ));
            }
        }
    }
    match fn_body(&te, "response_head") {
        None => out.push(missing(TE, "fn response_head")),
        Some((s, e, line)) => {
            if !te.text[s..e].contains(r"Connection: close\r\n") {
                out.push(format!(
                    "{TE}:{line}（fn response_head）: 断りの頭に `Connection: close` を書いていない \
                     = 前段がこの接続を使い回す（#3110）"
                ));
            }
        }
    }
    out
}

/// 4 の本体: A/B の env を読む行が製品コードに 1 か所で、その関数の中で検証プロセスの門より後にあるか
const GATE_NEEDLE: &str = "std::env::var(ISSUE3110_LEGACY_ENV)";

/// `text` の中で `GATE_NEEDLE` を読む行（`rel:行`）
fn gate_reads(rel: &str, raw: &str) -> Vec<String> {
    production_range::scan(raw)
        .text
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(GATE_NEEDLE))
        .map(|(i, _)| format!("{rel}:{}", i + 1))
        .collect()
}

/// 判定と送り口のファイル以外で A/B の env を読む行（製品コード全体を 1 回だけ走査する）
fn gate_reads_elsewhere() -> &'static [String] {
    static OTHERS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    OTHERS.get_or_init(|| {
        let all = production_range::product_sources();
        let test_only = production_range::test_only_files(&all);
        all.iter()
            .filter(|rel| *rel != TE && !test_only.contains(*rel))
            .flat_map(|rel| gate_reads(rel, &read_rel(rel)))
            .collect()
    })
}

fn gate_offenders(te_raw: &str) -> Vec<String> {
    let needle = GATE_NEEDLE;
    let mut found = gate_reads(TE, te_raw);
    found.extend(gate_reads_elsewhere().iter().cloned());
    let mut out = Vec::new();
    if found.len() != 1 || !found[0].starts_with(TE) {
        out.push(format!(
            "`{needle}` を読むのは製品コードに 1 か所（{TE} の fn issue3110_legacy）: {found:?}（#3110）"
        ));
    }
    let te = view(TE, te_raw);
    match fn_body(&te, "issue3110_legacy") {
        None => out.push(missing(TE, "fn issue3110_legacy")),
        Some((s, e, line)) => {
            let body = &te.src.code[s..e];
            let gate = body.find("is_verification_process()");
            let read = body.find("std::env::var(");
            let inside =
                matches!((gate, read), (Some(g), Some(r)) if g < r && body[g..r].contains("&&"));
            if !inside {
                out.push(format!(
                    "{TE}:{line}（fn issue3110_legacy）: env を検証プロセスの門（`is_verification_process()`）の内側で読んでいない \
                     = 本番で効く（#3110）"
                ));
            }
        }
    }
    out
}

#[test]
fn transfer_encodingの要求は入口で本文を読む前に断り接続を畳む() {
    let mut hits = daemon_offenders(&read_rel(REMOTE), &read_rel(SEND));
    hits.extend(mcp_offenders(&read_rel(MCP)));
    hits.extend(module_offenders(&read_rel(TE)));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn ab_のゲートは1か所で検証プロセスの門の内側() {
    let hits = gate_offenders(&read_rel(TE));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn 修正前の形の注入を名指す() {
    let remote_raw = read_rel(REMOTE);
    let send_raw = read_rel(SEND);
    let mcp_raw = read_rel(MCP);
    let te_raw = read_rel(TE);
    assert!(
        daemon_offenders(&remote_raw, &send_raw).is_empty()
            && mcp_offenders(&mcp_raw).is_empty()
            && module_offenders(&te_raw).is_empty()
            && gate_offenders(&te_raw).is_empty(),
        "今の形を名指している（番犬の誤検知）"
    );
    // (説明, 差し替えるファイル, 元, 先)
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "daemon の入口で断らない",
            REMOTE,
            "    if crate::http_transfer_encoding::refuses(&request) {\n        return refuse_transfer_encoding(request, &path);\n    }\n",
            "",
        ),
        (
            "daemon の断りを Origin の検証の後ろへ動かす",
            REMOTE,
            "    if crate::http_transfer_encoding::refuses(&request) {\n        return refuse_transfer_encoding(request, &path);\n    }\n",
            "    let _ = check_request_origin(ctx, &request);\n    if crate::http_transfer_encoding::refuses(&request) {\n        return refuse_transfer_encoding(request, &path);\n    }\n",
        ),
        (
            "/ws の腕へ Transfer-Encoding 付きの要求を回す",
            REMOTE,
            "            && !crate::http_transfer_encoding::refuses(&request)\n",
            "",
        ),
        (
            "断りを畳まない送り口で書く",
            REMOTE,
            "crate::remote_http_send::respond_closing(request, &cors_headers(), Some(&body))",
            "crate::remote_http_send::respond(request, tiny_http::Response::from_string(body))",
        ),
        (
            "引き当てたソケットを渡さない",
            SEND,
            "    let sock = ARMED.with(|a| a.borrow().clone());\n",
            "    let sock: Option<Rc<TcpStream>> = None;\n",
        ),
        (
            "MCP の入口で断らない",
            MCP,
            "    if crate::http_transfer_encoding::refuses(&request) {\n        return refuse_transfer_encoding(request, local);\n    }\n",
            "",
        ),
        (
            "MCP の断りを Origin の検証の後ろへ動かす",
            MCP,
            "    if crate::http_transfer_encoding::refuses(&request) {\n        return refuse_transfer_encoding(request, local);\n    }\n",
            "    let _ = header_value(&request, \"origin\");\n    if crate::http_transfer_encoding::refuses(&request) {\n        return refuse_transfer_encoding(request, local);\n    }\n",
        ),
        (
            "MCP の断った接続を引き当てない",
            MCP,
            ".and_then(|peer| local_endpoint::adopt_upgraded_socket(local, peer));",
            ".and_then(|_| None::<std::net::TcpStream>);",
        ),
        (
            "判定が chunked の値だけを見る",
            TE,
            "    headers.iter().any(|h| h.field.equiv(\"Transfer-Encoding\"))\n",
            "    headers.iter().any(|h| {\n        h.field.equiv(\"Transfer-Encoding\") && h.value.as_str().eq_ignore_ascii_case(\"chunked\")\n    })\n",
        ),
        (
            "受信側を畳まない",
            TE,
            "        let read_closed = s.shutdown(Shutdown::Read).is_ok();\n",
            "        let read_closed = false;\n",
        ),
        (
            "受信側を書く前に畳む（本文を送り続ける相手へ RST で断りが届かない）",
            TE,
            "    let head_only = *request.method() == tiny_http::Method::Head;\n",
            "    let _ = sock.map(|s| s.shutdown(Shutdown::Read));\n    let head_only = *request.method() == tiny_http::Method::Head;\n",
        ),
        (
            "受信側を畳んだ後に SHUT_RDWR で畳む（macOS では送信側が畳まれない）",
            TE,
            "        let _ = s.shutdown(if read_closed {\n            Shutdown::Write\n        } else {\n            Shutdown::Both\n        });\n",
            "        let _ = (read_closed, s.shutdown(Shutdown::Both));\n",
        ),
        (
            "Connection: close を書かない",
            TE,
            "Content-Length: {len}\\r\\nConnection: close\\r\\n\\r\\n",
            "Content-Length: {len}\\r\\n\\r\\n",
        ),
        (
            "A/B を検証プロセスの門の外で読む",
            TE,
            "    tako_core::paths::is_verification_process()\n        && matches!(",
            "    matches!(",
        ),
    ];
    let mut blind = Vec::new();
    for (what, file, from, to) in cases {
        let base = match *file {
            REMOTE => &remote_raw,
            SEND => &send_raw,
            MCP => &mcp_raw,
            _ => &te_raw,
        };
        assert_eq!(
            base.matches(from).count(),
            1,
            "注入の元が {file} にちょうど 1 か所無い（番犬の注入を今の形へ追うこと）: {what}"
        );
        let injected = base.replacen(from, to, 1);
        let pick = |rel: &str, orig: &String| -> String {
            if rel == *file {
                injected.clone()
            } else {
                orig.clone()
            }
        };
        let (r, s, m, t) = (
            pick(REMOTE, &remote_raw),
            pick(SEND, &send_raw),
            pick(MCP, &mcp_raw),
            pick(TE, &te_raw),
        );
        let mut hits = daemon_offenders(&r, &s);
        hits.extend(mcp_offenders(&m));
        hits.extend(module_offenders(&t));
        if *file == TE {
            hits.extend(gate_offenders(&t));
        }
        if hits.is_empty() {
            blind.push(*what);
        }
    }
    assert!(blind.is_empty(), "注入を名指せない: {blind:?}");
}
