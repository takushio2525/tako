//! 番犬: remote daemon の受け入れた接続に受信の期限が当たり、添付の本文の読みの誤りを本文の終わりにしない（#3068）
//!
//! ## 何を守るか
//!
//! daemon（`tako remote serve`）は tiny_http で待ち受け、tiny_http は要求のヘッダを期限なしで読む。修正前は
//! 接続を張ったまま要求を送らない相手が、相手が閉じるまで fd 2 本と接続ごとのスレッドを持ち続け、fd 表がそれで
//! 埋まった。本文を止めた添付（`POST /api/upload`）は HTTP ワーカーを止め続け、期限を入れると読みの誤りが本文の
//! 終わりに化けて「pane が要る」という見当違いの 400 になった。直した形を次の字面で押さえる:
//!
//! 1. `remote.rs` の `run_daemon` は受け入れた接続の見張り（`remote_http_recv::spawn_watch(`）を立て、要求の頭で
//!    引き当てたソケットへ受信の期限を載せる（`.with_recv_stall(recv_cfg.request_stall())`）。`dispatch_one` は
//!    捌く前に印を付ける（`conn_watch.begin(`。`/ws` と `/ws` 以外の両方より前）
//! 2. `handle_ws_v2` は upgrade の前に `/ws` の印を付ける（`conn_watch.hold_ws(`）= 何も送らない購読を畳まない
//! 3. `remote_http_send.rs` の `fn arm` は引き当てたソケットへ受信の期限を当てる（`.set_read_timeout(Some(recv))`）。
//!    `fn abandon_request_body` は受信側を畳む（`shutdown(Shutdown::Read)`）
//! 4. `platform/local_endpoint.rs` の `fn bind` は待ち受けの受信の期限（`listener_recv_stall()`）を渡し、
//!    `fn bind_loopback` はそれを待ち受けへ当てる（`prepare_listener_recv_stall(`。Windows は `set_read_timeout`）
//! 5. `remote_http_recv.rs` の `fn read_upload_body` は読みの誤りを本文の終わりにしない（`Err(_) => break` を置かない・
//!    期限切れは `is_recv_stall(&e)`）・上限を 1 バイト超えて読む（`take(max.saturating_add(1))`）・Content-Length と
//!    突き合わせる（`UploadBodyError::Incomplete`）。`fn spawn_watch` は fd 表が満杯でも畳める取っておきの fd
//!    （`CloseSlot::new()`）を取る
//! 6. `remote.rs` の `fn handle_upload` は本文を `read_upload_body(` で読み、`Err(_) => break` を置かない。
//!    `fn refuse_upload_body` は応答の前に受信側を畳む（`abandon_request_body()`）。`fn parse_multipart` は終わりの
//!    区切りが無ければ断る（`return Err(unterminated());` と `None => return Err(unterminated())`）
//! 7. A/B の env（`TAKO_3068_LEGACY`）と期限の注入（`TAKO_3068_RECV_STALL_MS`）を読むのは製品コードに 1 か所ずつで、
//!    検証プロセスの門の内側
//!
//! 修正前の形を差し込むと `file:line` を名指して落ちる（`修正前の形の注入を名指す`）。
//! 振る舞いの確かめは単体 `remote::recv_stall_tests`（本番と同じ組み立ての daemon）・`remote_http_recv::tests`・
//! `platform::local_endpoint::tests::issue3068_*` と実経路 `scripts/test-remote-recv-stall-3068.sh`。

use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

#[path = "common/call_graph.rs"]
mod call_graph;

const REMOTE: &str = "crates/tako-control/src/remote.rs";
const RECV: &str = "crates/tako-control/src/remote_http_recv.rs";
const SEND: &str = "crates/tako-control/src/remote_http_send.rs";
const ENDPOINT: &str = "crates/tako-control/src/platform/local_endpoint.rs";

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

/// テスト領域を空白へ潰した本文（行番号・バイト位置は原文と同じ）
fn product_text(raw: &str) -> String {
    production_range::scan(raw).text
}

/// コメント・文字列・テスト領域を潰した眺め
fn source(rel: &str, raw: &str) -> call_graph::Source {
    call_graph::Source::new(rel, &product_text(raw))
}

/// 名前が `name` の関数の本体（`{` から `}` まで。バイト位置）と `fn` の行（同名が複数あれば全部）
fn fn_bodies(src: &call_graph::Source, name: &str) -> Vec<(usize, usize, usize)> {
    src.fns()
        .iter()
        .filter(|f| f.name == name)
        .map(|f| (f.body.0, f.body.1 + 1, f.line))
        .collect()
}

fn fn_body(src: &call_graph::Source, name: &str) -> Option<(usize, usize, usize)> {
    fn_bodies(src, name).into_iter().next()
}

fn missing(rel: &str, what: &str) -> String {
    format!("{rel}: `{what}` が無い（改名したなら番犬も追うこと）")
}

/// 関数 `name` の本体が `needles` をすべて含むか。含まなければ `{rel}:{line}（fn name）: {why}` を積む
fn require(
    out: &mut Vec<String>,
    src: &call_graph::Source,
    rel: &str,
    name: &str,
    needles: &[&str],
    why: &str,
) {
    match fn_body(src, name) {
        None => out.push(missing(rel, &format!("fn {name}"))),
        Some((s, e, line)) => {
            let body = &src.code[s..e];
            if let Some(n) = needles.iter().find(|n| !body.contains(**n)) {
                out.push(format!(
                    "{rel}:{line}（fn {name}）: `{n}` が無い = {why}（#3068）"
                ));
            }
        }
    }
}

/// 関数 `name` の本体に `needle` が在れば、その行を名指して積む
fn forbid(
    out: &mut Vec<String>,
    src: &call_graph::Source,
    rel: &str,
    name: &str,
    needle: &str,
    why: &str,
) {
    match fn_body(src, name) {
        None => out.push(missing(rel, &format!("fn {name}"))),
        Some((s, e, _)) => {
            for (at, _) in src.code[s..e].match_indices(needle) {
                out.push(format!(
                    "{rel}:{}（fn {name}）: `{needle}` = {why}（#3068）",
                    src.line_of(s + at)
                ));
            }
        }
    }
}

/// 1・2・6 の本体（`remote.rs`）
fn remote_offenders(raw: &str) -> Vec<String> {
    let src = source(REMOTE, raw);
    let mut out = Vec::new();
    require(
        &mut out,
        &src,
        REMOTE,
        "run_daemon",
        &["remote_http_recv::spawn_watch("],
        "受け入れた接続の見張りを立てていない。要求を送らない接続が、相手が閉じるまで fd 2 本とスレッドを持ち続ける",
    );
    require(
        &mut out,
        &src,
        REMOTE,
        "run_daemon",
        &[".with_recv_stall(recv_cfg.request_stall())"],
        "要求の頭で引き当てたソケットへ受信の期限を載せていない。本文を止めた相手でワーカーが止まる",
    );
    // dispatch_one: 捌く前（`/ws` と `/ws` 以外の両方より前）に印を付ける
    match fn_body(&src, "run_daemon") {
        None => out.push(missing(REMOTE, "fn run_daemon")),
        Some((s, e, line)) => {
            let body = &src.code[s..e];
            match body.find("let dispatch_one") {
                None => out.push(missing(REMOTE, "let dispatch_one")),
                Some(d) => {
                    let after = &body[d..];
                    let begin = after.find("conn_watch.begin(");
                    let ws = after.find("handle_ws_v2(");
                    let serve = after.find("remote_http_send::serve(");
                    let ok =
                        matches!((begin, ws, serve), (Some(b), Some(w), Some(v)) if b < w && b < v);
                    if !ok {
                        out.push(format!(
                            "{REMOTE}:{}（fn run_daemon の dispatch_one）: 捌く前に要求の頭の印（`conn_watch.begin(`）を付けていない = \
                             捌いている最中の接続を見張りが畳む・捌き終えてからの期限を数え直さない（#3068。fn は {line} 行）",
                            src.line_of(s + d)
                        ));
                    }
                }
            }
        }
    }
    // handle_ws_v2: upgrade の前に /ws の印
    match fn_body(&src, "handle_ws_v2") {
        None => out.push(missing(REMOTE, "fn handle_ws_v2")),
        Some((s, e, line)) => {
            let body = &src.code[s..e];
            let hold = body.find("conn_watch.hold_ws(");
            let upgrade = body.find(".upgrade(");
            if !matches!((hold, upgrade), (Some(h), Some(u)) if h < u) {
                out.push(format!(
                    "{REMOTE}:{line}（fn handle_ws_v2）: upgrade の前に `/ws` の印（`conn_watch.hold_ws(`）を付けていない = \
                     何も送らない購読（正しい形）を見張りが期限で畳む（#3068）"
                ));
            }
        }
    }
    require(
        &mut out,
        &src,
        REMOTE,
        "handle_upload",
        &["read_upload_body("],
        "添付の本文を 1 実装（期限は 408・ほかは 400・上限 + 1・Content-Length の突き合わせ）で読んでいない",
    );
    forbid(
        &mut out,
        &src,
        REMOTE,
        "handle_upload",
        "Err(_) => break",
        "添付の本文の読みの誤りを本文の終わりにしている。期限で止まった添付が「pane が要る」に化ける",
    );
    require(
        &mut out,
        &src,
        REMOTE,
        "refuse_upload_body",
        &["abandon_request_body()"],
        "本文を諦めても受信側を畳まない。tiny_http が要求を捨てるときに残りの本文を読み、止まった相手をもう一度期限まで待つ",
    );
    require(
        &mut out,
        &src,
        REMOTE,
        "parse_multipart",
        &[
            "return Err(unterminated());",
            "None => return Err(unterminated())",
        ],
        "multipart の終わりの区切りを必須にしていない。途中で切れた添付を 200 で保存しうる",
    );
    out
}

/// 3 の本体（`remote_http_send.rs`）
fn send_offenders(raw: &str) -> Vec<String> {
    let src = source(SEND, raw);
    let mut out = Vec::new();
    require(
        &mut out,
        &src,
        SEND,
        "arm",
        &["cfg.recv_stall", ".set_read_timeout(Some(recv))"],
        "要求の頭で引き当てたソケットへ受信の期限を当てていない。本文の読みと残りの本文の読みが期限なしで止まる",
    );
    require(
        &mut out,
        &src,
        SEND,
        "abandon_request_body",
        &["shutdown(Shutdown::Read)"],
        "本文を諦めた接続の受信側を畳んでいない",
    );
    out
}

/// 4 の本体（`platform/local_endpoint.rs`）
fn endpoint_offenders(raw: &str) -> Vec<String> {
    let src = source(ENDPOINT, raw);
    let mut out = Vec::new();
    require(
        &mut out,
        &src,
        ENDPOINT,
        "bind",
        &["remote_http_recv::listener_recv_stall()"],
        "待ち受けの受信の期限を渡していない。Windows の受け入れた接続が期限を受け継がない",
    );
    require(
        &mut out,
        &src,
        ENDPOINT,
        "bind_loopback",
        &["prepare_listener_recv_stall("],
        "待ち受けへ受信の期限を当てていない",
    );
    let bodies = fn_bodies(&src, "prepare_listener_recv_stall");
    if bodies.is_empty() {
        out.push(missing(ENDPOINT, "fn prepare_listener_recv_stall"));
    } else if !bodies
        .iter()
        .any(|(s, e, _)| src.code[*s..*e].contains(".set_read_timeout(Some(stall))"))
    {
        out.push(format!(
            "{ENDPOINT}:{}（fn prepare_listener_recv_stall）: どの OS の形も待ち受けへ受信の期限（`.set_read_timeout(Some(stall))`）を\
             当てていない = Windows の受け入れた接続が期限を受け継がない（#3068）",
            bodies[0].2
        ));
    }
    require(
        &mut out,
        &src,
        ENDPOINT,
        "shutdown_via_slot",
        &["dup2_cloexec(conn.fd", "libc::SHUT_RDWR"],
        "取っておきの fd へ掴んでから畳んでいない。fd 表が満杯のとき畳めない",
    );
    out
}

/// 5 の本体（`remote_http_recv.rs`）
fn recv_offenders(raw: &str) -> Vec<String> {
    let src = source(RECV, raw);
    let mut out = Vec::new();
    require(
        &mut out,
        &src,
        RECV,
        "read_upload_body",
        &[
            "take(max.saturating_add(1))",
            "is_recv_stall(&e)",
            "UploadBodyError::Incomplete",
        ],
        "添付の本文の読みが修正前の形（上限の判定が死ぬ・期限切れを見分けない・Content-Length と突き合わせない）",
    );
    forbid(
        &mut out,
        &src,
        RECV,
        "read_upload_body",
        "Err(_) => break",
        "読みの誤りを本文の終わりにしている",
    );
    require(
        &mut out,
        &src,
        RECV,
        "spawn_watch",
        &["CloseSlot::new()"],
        "取っておきの fd を取っていない。fd 表が満杯のとき（= 畳むべきとき）に畳めない",
    );
    require(
        &mut out,
        &src,
        RECV,
        "sweep_once",
        &["shutdown_accepted("],
        "期限を過ぎた接続を畳んでいない",
    );
    out
}

fn all_offenders(remote: &str, send: &str, endpoint: &str, recv: &str) -> Vec<String> {
    let mut hits = remote_offenders(remote);
    hits.extend(send_offenders(send));
    hits.extend(endpoint_offenders(endpoint));
    hits.extend(recv_offenders(recv));
    hits
}

#[test]
fn 受け入れた接続に受信の期限が当たり添付の読みの誤りを本文の終わりにしない() {
    let hits = all_offenders(
        &read_rel(REMOTE),
        &read_rel(SEND),
        &read_rel(ENDPOINT),
        &read_rel(RECV),
    );
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

/// 製品コード（`crates/tako-control/src` の本体）で `needle` を読む行
fn product_lines_with(needle: &str) -> Vec<String> {
    let mut found = Vec::new();
    for rel in production_range::product_sources() {
        if !rel.starts_with("crates/tako-control/src") {
            continue;
        }
        let text = product_text(&read_rel(&rel));
        for (i, line) in text.lines().enumerate() {
            if line.contains(needle) {
                found.push(format!("{rel}:{}", i + 1));
            }
        }
    }
    found
}

/// `env` を読む行が製品コードに 1 か所で、その関数の中で検証プロセスの門より後にあるか
fn gate_offenders(needle: &str, fn_name: &str) -> Vec<String> {
    let found = product_lines_with(needle);
    let mut out = Vec::new();
    if found.len() != 1 || !found[0].starts_with(RECV) {
        out.push(format!(
            "`{needle}` を読むのは製品コードに 1 か所（{RECV} の fn {fn_name}）: {found:?}（#3068）"
        ));
    }
    let recv = source(RECV, &read_rel(RECV));
    match fn_body(&recv, fn_name) {
        None => out.push(missing(RECV, &format!("fn {fn_name}"))),
        Some((s, e, line)) => {
            let body = &recv.code[s..e];
            let gate = body.find("is_verification_process()");
            let read = body.find("std::env::var(");
            let inside = match (gate, read) {
                (Some(g), Some(r)) if g < r => {
                    let between = &body[g..r];
                    between.contains("&&") || between.contains("return None")
                }
                _ => false,
            };
            if !inside {
                out.push(format!(
                    "{RECV}:{line}（fn {fn_name}）: env を検証プロセスの門（`is_verification_process()`）の内側で読んでいない \
                     = 本番で効く（#3068）"
                ));
            }
        }
    }
    out
}

#[test]
fn ab_のゲートと期限の注入は1か所で検証プロセスの門の内側() {
    let mut hits = gate_offenders("std::env::var(ISSUE3068_LEGACY_ENV)", "issue3068_legacy");
    hits.extend(gate_offenders(
        "std::env::var(RECV_STALL_ENV)",
        "injected_stall",
    ));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn 修正前の形の注入を名指す() {
    let originals = [
        (REMOTE, read_rel(REMOTE)),
        (SEND, read_rel(SEND)),
        (ENDPOINT, read_rel(ENDPOINT)),
        (RECV, read_rel(RECV)),
    ];
    let get = |rel: &str| {
        originals
            .iter()
            .find(|(r, _)| *r == rel)
            .map(|(_, t)| t.clone())
            .expect("読んだファイル")
    };
    assert!(
        all_offenders(&get(REMOTE), &get(SEND), &get(ENDPOINT), &get(RECV)).is_empty(),
        "今の形を名指している（番犬の誤検知）"
    );
    // (説明, 差し替えるファイル, 元, 先)
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "受け入れた接続の見張りを立てない",
            REMOTE,
            "crate::remote_http_recv::spawn_watch(conn_watch.clone(), shutdown.clone(), move |e, v| {",
            "crate::remote_http_recv::not_spawned(conn_watch.clone(), shutdown.clone(), move |e, v| {",
        ),
        (
            "要求の頭で受信の期限を載せない",
            REMOTE,
            "SendConfig::current().with_recv_stall(recv_cfg.request_stall());",
            "SendConfig::current();",
        ),
        (
            "要求の頭で印を付けない",
            REMOTE,
            "let _busy = conn_watch.begin(request.remote_addr().copied());",
            "let _busy = request.remote_addr().copied();",
        ),
        (
            "/ws に印を付けない",
            REMOTE,
            "let ws_hold = conn_watch.hold_ws(peer);",
            "let ws_hold = ();",
        ),
        (
            "添付の本文を修正前の形で読む（誤りを本文の終わりにする）",
            REMOTE,
            "        Ok(body) => body,\n        Err(e) => return refuse_upload_body(request, e),",
            "        Ok(body) => body,\n        Err(_) => break,",
        ),
        (
            "本文を諦めても受信側を畳まない",
            REMOTE,
            "    crate::remote_http_send::abandon_request_body();\n    let refusal = match &error {",
            "    let refusal = match &error {",
        ),
        (
            "multipart の終わりの区切りを見ない",
            REMOTE,
            "None => return Err(unterminated()),",
            "None => body.len(),",
        ),
        (
            "引き当てたソケットへ受信の期限を当てない",
            SEND,
            "let _ = s.set_read_timeout(Some(recv));",
            "let _ = (s, recv);",
        ),
        (
            "本文を諦めた接続の受信側を畳まない",
            SEND,
            ".is_some_and(|s| s.shutdown(Shutdown::Read).is_ok())",
            ".is_some_and(|s| s.set_nodelay(true).is_ok())",
        ),
        (
            "待ち受けへ受信の期限を当てない",
            ENDPOINT,
            "imp::prepare_listener_recv_stall(&listener, stall)",
            "Ok::<(), io::Error>(())",
        ),
        (
            "Windows の待ち受けへ受信の期限を当てない",
            ENDPOINT,
            "        borrowed.set_read_timeout(Some(stall))\n    }\n\n    /// Windows は受け入れた接続を列挙しない",
            "        let _ = (borrowed, stall);\n        Ok(())\n    }\n\n    /// Windows は受け入れた接続を列挙しない",
        ),
        (
            "fd 表が満杯だと畳めない形で畳む",
            ENDPOINT,
            "        dup2_cloexec(conn.fd, at)?;",
            "        let at = libc::fcntl(conn.fd, libc::F_DUPFD_CLOEXEC, 0);",
        ),
        (
            "読みの誤りを本文の終わりにする",
            RECV,
            "            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,",
            "            Err(_) => break,",
        ),
        (
            "上限の判定が死んでいる（take(max)）",
            RECV,
            "let mut limited = reader.take(max.saturating_add(1));",
            "let mut limited = reader.take(max);",
        ),
        (
            "Content-Length と読んだ量を突き合わせない",
            RECV,
            "return Err(UploadBodyError::Incomplete { expected, received });",
            "let _ = (expected, received);",
        ),
        (
            "取っておきの fd を取らない",
            RECV,
            "let slot = local_endpoint::CloseSlot::new().ok();",
            "let slot: Option<local_endpoint::DupOnly> = None;",
        ),
    ];
    for &(what, rel, from, to) in cases {
        let mut texts: Vec<(&str, String)> =
            originals.iter().map(|(r, t)| (*r, t.clone())).collect();
        let slot = texts
            .iter_mut()
            .find(|(r, _)| *r == rel)
            .expect("差し替えるファイル");
        assert!(
            slot.1.contains(from),
            "注入の起点が {rel} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
        );
        slot.1 = slot.1.replacen(from, to, 1);
        let text_of = |r: &str| {
            texts
                .iter()
                .find(|(x, _)| *x == r)
                .map(|(_, t)| t.clone())
                .expect("読んだファイル")
        };
        let hits = all_offenders(
            &text_of(REMOTE),
            &text_of(SEND),
            &text_of(ENDPOINT),
            &text_of(RECV),
        );
        assert!(
            hits.iter().any(|h| {
                h.starts_with(&format!("{rel}:"))
                    && h[rel.len() + 1..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_digit())
                    && h.contains("#3068")
            }),
            "注入（{what}）を {rel} の file:line で名指せない: {hits:?}"
        );
    }
}
