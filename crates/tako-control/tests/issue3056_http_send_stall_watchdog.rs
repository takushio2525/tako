//! **#3056 の番犬**: remote daemon の `/ws` 以外の HTTP 応答へ、送信の期限の無い書き込みを戻さない。
//!
//! ## 何が起きていたのか
//!
//! HTTP ワーカー（既定 4 本）は応答をその場で書き、書き終えるか失敗するまで戻らない。#3047 は `/ws` の
//! upgrade 後のソケットにだけ送信の期限を当てたので、unix（macOS は待ち受けの期限を受け入れた接続が
//! 受け継がない）の通常の応答には期限が無かった。スマホが動画・ダウンロードの途中で接続を閉じずに読むのを
//! やめると、その応答を書くワーカーが止まり続け、4 本そろうと daemon がすべての要求に答えなくなった。
//!
//! いまは `remote_http_send::serve` が要求の頭で受け入れた接続を 4 つ組から引き当てて送信の期限を当て、
//! 応答の送り口 `remote_http_send::respond` が期限切れを拾い、`serve` が見切った接続を畳む。
//!
//! ## ここで止めるもの（file:line で名指す）
//!
//! 1. `remote.rs` で `/ws` 以外の要求を捌く `handle_request_v2(` は、`crate::remote_http_send::serve(` の
//!    引数の中でだけ呼ぶ（期限を当てずに捌く形を戻さない）
//! 2. `remote_http_send.rs` の見張りの形:
//!    - `fn arm` は引き当てたソケットへ `set_write_timeout(Some(cfg.stall))` を当てる。期限を当てずに返るのは
//!      A/B の旧アーム（`if cfg.legacy {`）の中だけ。期限を当てた接続に見切りの止め（`GUARDED`）を立てる
//!    - `fn serve` は `arm(` してから `handle(request)` し、その後で `.finish()` する
//!    - `fn respond` は期限切れ（`is_send_stall(`）で印（`STALLED`）を立て、期限を当てた接続は `respond_guarded` で書く
//!    - `fn respond_guarded` は書き手を `StallGuard` で包んで tiny_http の `raw_print` で書き、`StallGuard::pass` は
//!      見切った後の書き込みを下へ流さない（tiny_http の chunked の書き手は失敗の後の drop で塊を書き直すので、
//!      止めが無いと期限をもう 2 回待ち、読み手が戻れば壊れた本文が届く）
//!    - `fn finish` は見切った接続を `shutdown(Shutdown::Both)` で畳む
//! 3. daemon の応答の書き手（`crates/tako-control/src/remote*.rs` と `remote/` の製品コード）は
//!    `remote_http_send::respond` を通す（`.respond(` で tiny_http へ直に書かない = 期限切れを拾えず接続が畳まれない）
//! 4. A/B のゲート（`TAKO_3056_LEGACY`）と期限の注入（`TAKO_3056_SEND_STALL_MS`）は製品コードに 1 か所ずつで、
//!    検証プロセスの門の内側で読む
//!
//! ## 相方
//!
//! 振る舞いの単体テスト: `remote::http_send_tests::issue3056_*`（ワーカー 1 本の daemon と本物のファイル API で、
//! 読まない相手への応答が期限で見切られて `/api/health` が答える・修正前の形では答えない・ゆっくり読む相手には
//! 最後まで届く・Range とダウンロードの応答が修正前と同じ）と `remote_http_send::tests::issue3056_*`、
//! `platform::local_endpoint::tests::issue3047_*`（4 つ組の引き当て）。

use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

#[path = "common/call_graph.rs"]
mod call_graph;

const REMOTE: &str = "crates/tako-control/src/remote.rs";
const SEND: &str = "crates/tako-control/src/remote_http_send.rs";
const FILES: &str = "crates/tako-control/src/remote_files.rs";
/// daemon の応答の書き手が居るところ（`remote*.rs` と `remote/` の下）
const DAEMON_PREFIX: &str = "crates/tako-control/src/remote";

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

/// 関数の本体（`{` から `}` まで。バイト位置）と `fn` の行
fn fn_body(
    src: &call_graph::Source,
    owner: Option<&str>,
    name: &str,
) -> Option<(usize, usize, usize)> {
    src.fns()
        .iter()
        .filter(|f| f.name == name)
        .find(|f| match (owner, &f.owner) {
            (None, call_graph::Owner::Free) => true,
            (Some(o), call_graph::Owner::Type(t)) => t == o,
            _ => false,
        })
        .map(|f| (f.body.0, f.body.1 + 1, f.line))
}

fn missing(rel: &str, what: &str) -> String {
    format!("{rel}: `{what}` が無い（改名したなら番犬も追うこと）")
}

/// 1 の本体: `remote.rs` で期限を当てずに `/ws` 以外の要求を捌く行
fn dispatch_offenders(remote_raw: &str) -> Vec<String> {
    let remote = source(REMOTE, remote_raw);
    let code = &remote.code;
    let mut out = Vec::new();
    let mut calls = 0usize;
    for (at, _) in code.match_indices("handle_request_v2(") {
        // 定義（`fn handle_request_v2(`）は呼び出しではない
        if code[..at].trim_end().ends_with("fn") {
            continue;
        }
        calls += 1;
        // 直前の `remote_http_send::serve(` からこの呼び出しまでに文の区切り（`;`）が無い = その引数の中
        let inside = code[..at]
            .rfind("remote_http_send::serve(")
            .is_some_and(|s| !code[s..at].contains(';'));
        if !inside {
            out.push(format!(
                "{REMOTE}:{}: `/ws` 以外の要求を `handle_request_v2` へ直に渡している = 応答の送信に期限が当たらず、\
                 読まない相手への書き込みで HTTP ワーカーが止まり続ける。`crate::remote_http_send::serve(` の中で呼ぶこと（#3056）",
                remote.line_of(at)
            ));
        }
    }
    if calls == 0 {
        out.push(missing(REMOTE, "handle_request_v2( の呼び出し"));
    }
    out
}

/// 2 の本体: `remote_http_send.rs` の見張りの形
fn send_offenders(send_raw: &str) -> Vec<String> {
    let send = source(SEND, send_raw);
    let mut out = Vec::new();

    // fn arm: 引き当てて期限を当てる。当てずに返るのは旧アームの中だけ
    match fn_body(&send, None, "arm") {
        None => out.push(missing(SEND, "fn arm")),
        Some((s, e, line)) => {
            let body = &send.code[s..e];
            if !body.contains("adopt_upgraded_socket(") {
                out.push(format!(
                    "{SEND}:{line}（fn arm）: 受け入れた接続のソケットを `adopt_upgraded_socket(` で引き当てていない \
                     = unix の応答に送信の期限が当たらない（#3056）"
                ));
            }
            if !body.contains(".set_write_timeout(Some(cfg.stall))") {
                out.push(format!(
                    "{SEND}:{line}（fn arm）: 引き当てたソケットへ送信の期限（`set_write_timeout(Some(cfg.stall))`）を当てていない \
                     = 読まない相手への書き込みでワーカーが止まり続ける（#3056）"
                ));
            }
            if !body.contains("GUARDED.with(|g| g.set(sock.is_some()))") {
                out.push(format!(
                    "{SEND}:{line}（fn arm）: 期限を当てた接続に見切りの止め（`GUARDED`）を立てていない（#3056）"
                ));
            }
            // 期限を当てずに返る `return Armed { sock: None }` は `if cfg.legacy {` の中だけ
            for (i, _) in body.match_indices("return Armed") {
                let in_legacy = body[..i]
                    .rfind("if cfg.legacy {")
                    .is_some_and(|g| !body[g..i].contains('}'));
                if !in_legacy {
                    out.push(format!(
                        "{SEND}:{}（fn arm）: 期限を当てずに返るのが A/B の旧アーム（`if cfg.legacy {{`）の外にある（#3056）",
                        send.line_of(s + i)
                    ));
                }
            }
        }
    }

    // fn serve: arm → handle → finish の順
    match fn_body(&send, None, "serve") {
        None => out.push(missing(SEND, "fn serve")),
        Some((s, e, line)) => {
            let body = &send.code[s..e];
            let armed = body.find("arm(");
            let handled = body.find("handle(request)");
            let finished = body.find(".finish()");
            let ordered = matches!(
                (armed, handled, finished),
                (Some(a), Some(h), Some(f)) if a < h && h < f
            );
            if !ordered {
                out.push(format!(
                    "{SEND}:{line}（fn serve）: 期限を当ててから（`arm(`）捌き（`handle(request)`）、その後で見切った接続を畳む \
                     （`.finish()`）順になっていない（#3056）"
                ));
            }
        }
    }

    // fn respond: 期限切れで印を立てる
    match fn_body(&send, None, "respond") {
        None => out.push(missing(SEND, "fn respond")),
        Some((s, e, line)) => {
            let body = &send.code[s..e];
            if !body.contains("is_send_stall(") || !body.contains("STALLED.with(|s| s.set(true))") {
                out.push(format!(
                    "{SEND}:{line}（fn respond）: 期限切れ（`is_send_stall(`）で印（`STALLED`）を立てていない = 見切った接続が畳まれず、\
                     相手は足りない本文を待ち続ける（#3056）"
                ));
            }
            // 期限を当てた接続は見切りの止めを挟んで書く（tiny_http の chunked の書き手は失敗の後の drop で
            // 塊を書き直すので、止めが無いと期限をもう 2 回待ち、読み手が戻れば壊れた本文が届く）
            if !body.contains("if GUARDED.with(Cell::get)") || !body.contains("respond_guarded(") {
                out.push(format!(
                    "{SEND}:{line}（fn respond）: 期限を当てた接続を見切りの止め（`respond_guarded`）を通さずに書いている \
                     = 見切った後も chunked の書き手が塊を書き直し、期限をもう 2 回待つ・壊れた本文が届く（#3056）"
                ));
            }
        }
    }

    // fn respond_guarded: 書き手を StallGuard で包んで tiny_http の raw_print で書く
    match fn_body(&send, None, "respond_guarded") {
        None => out.push(missing(SEND, "fn respond_guarded")),
        Some((s, e, line)) => {
            let body = &send.code[s..e];
            if !body.contains("StallGuard {") || !body.contains(".raw_print(") {
                out.push(format!(
                    "{SEND}:{line}（fn respond_guarded）: 書き手を `StallGuard` で包んで `raw_print` で書いていない（#3056）"
                ));
            }
        }
    }

    // StallGuard::pass: 見切った後は下へ書き込みを流さない
    match fn_body(&send, Some("StallGuard"), "pass") {
        None => out.push(missing(SEND, "fn StallGuard::pass")),
        Some((s, e, line)) => {
            let body = &send.code[s..e];
            let early = body.find("if let Some(kind) = self.tripped");
            let call = body.find("op(&mut self.inner)");
            if !matches!((early, call), (Some(a), Some(b)) if a < b) {
                out.push(format!(
                    "{SEND}:{line}（fn pass）: 見切った後も書き込みを下へ流している（`self.tripped` を見てから `op(&mut self.inner)`）\
                     = 見切った接続へ塊の書き直しと終わりの印が続く（#3056）"
                ));
            }
        }
    }

    // fn finish: 見切った接続を畳む
    match fn_body(&send, Some("Armed"), "finish") {
        None => out.push(missing(SEND, "fn Armed::finish")),
        Some((s, e, line)) => {
            if !send.code[s..e].contains(".shutdown(Shutdown::Both)") {
                out.push(format!(
                    "{SEND}:{line}（fn finish）: 期限で見切った接続を `shutdown(Shutdown::Both)` で畳んでいない \
                     = 途中で切れた本文の後ろへ次の応答が続く（#3056）"
                ));
            }
        }
    }
    out
}

/// 3 の本体: daemon の応答の書き手が tiny_http へ直に書く行（`remote_http_send.rs` の外の `.respond(`）
fn direct_respond_offenders(files: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (rel, raw) in files {
        if rel == SEND || !rel.starts_with(DAEMON_PREFIX) {
            continue;
        }
        let src = source(rel, raw);
        for (at, _) in src.code.match_indices(".respond(") {
            out.push(format!(
                "{rel}:{}: 応答を `.respond(` で tiny_http へ直に書いている = 送信の期限切れを拾えず、見切った接続が畳まれない。\
                 `crate::remote_http_send::respond(request, response)` を通すこと（#3056）",
                src.line_of(at)
            ));
        }
    }
    out
}

fn product_files() -> Vec<(String, String)> {
    let all: Vec<String> = production_range::product_sources()
        .into_iter()
        .filter(|rel| rel.starts_with("crates/tako-control/src"))
        .collect();
    // `#[cfg(test)] mod x;` で読むテスト専用のファイル（`remote/http_send_tests.rs` 等）は製品コードではない
    let test_only = production_range::test_only_files(&all);
    all.into_iter()
        .filter(|rel| !test_only.contains(rel))
        .map(|rel| {
            let raw = read_rel(&rel);
            (rel, raw)
        })
        .collect()
}

#[test]
fn ws以外の応答に送信の期限の無い書き込みを置かない() {
    let mut hits = dispatch_offenders(&read_rel(REMOTE));
    hits.extend(send_offenders(&read_rel(SEND)));
    hits.extend(direct_respond_offenders(&product_files()));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

/// `env` を読む行が製品コードに 1 か所で、その関数の中で検証プロセスの門より後にあるか
fn gate_offenders(needle: &str, fn_name: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (rel, raw) in product_files() {
        let text = product_text(&raw);
        for (i, line) in text.lines().enumerate() {
            if line.contains(needle) {
                found.push(format!("{rel}:{}", i + 1));
            }
        }
    }
    let mut out = Vec::new();
    if found.len() != 1 || !found[0].starts_with(SEND) {
        out.push(format!(
            "`{needle}` を読むのは製品コードに 1 か所（{SEND} の fn {fn_name}）: {found:?}（#3056）"
        ));
    }
    let send = source(SEND, &read_rel(SEND));
    match fn_body(&send, None, fn_name) {
        None => out.push(missing(SEND, &format!("fn {fn_name}"))),
        Some((s, e, line)) => {
            let body = &send.code[s..e];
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
                    "{SEND}:{line}（fn {fn_name}）: env を検証プロセスの門（`is_verification_process()`）の内側で読んでいない \
                     = 本番で効く（#3056）"
                ));
            }
        }
    }
    out
}

#[test]
fn ab_のゲートと期限の注入は1か所で検証プロセスの門の内側() {
    let mut hits = gate_offenders("std::env::var(ISSUE3056_LEGACY_ENV)", "issue3056_legacy");
    hits.extend(gate_offenders(
        "std::env::var(SEND_STALL_ENV)",
        "injected_stall",
    ));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn 修正前の形の注入を名指す() {
    let remote_raw = read_rel(REMOTE);
    let send_raw = read_rel(SEND);
    let files_raw = read_rel(FILES);
    assert!(
        dispatch_offenders(&remote_raw).is_empty()
            && send_offenders(&send_raw).is_empty()
            && direct_respond_offenders(&[(FILES.to_string(), files_raw.clone())]).is_empty(),
        "今の形を名指している（番犬の誤検知）"
    );
    // (説明, 差し替えるファイル, 元, 先)
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "dispatch_one が期限を当てずに捌く",
            REMOTE,
            "let stalled =\n                crate::remote_http_send::serve(request, &ctx.endpoint, &send_cfg, |request| {\n                    handle_request_v2(request, &ctx, &app_conn, &pane_mapping, &broadcasters)\n                });",
            "handle_request_v2(request, &ctx, &app_conn, &pane_mapping, &broadcasters);\n            let stalled: Option<crate::remote_http_send::Stalled> = None;",
        ),
        (
            "引き当てたソケットへ期限を当てない",
            SEND,
            "let sock = sock.filter(|s| s.set_write_timeout(Some(cfg.stall)).is_ok());",
            "let sock = sock;",
        ),
        (
            "期限を当てた接続に見切りの止めを立てない",
            SEND,
            "GUARDED.with(|g| g.set(sock.is_some()));",
            "let _ = sock.is_some();",
        ),
        (
            "送り口が見切りの止めを挟まない",
            SEND,
            "    let result = if GUARDED.with(Cell::get) {\n        respond_guarded(request, response)\n    } else {\n        request.respond(response)\n    };\n",
            "    let result = request.respond(response);\n",
        ),
        (
            "見切った後も書き込みを下へ流す",
            SEND,
            "        if let Some(kind) = self.tripped {\n            return Err(io::Error::from(kind));\n        }\n",
            "",
        ),
        (
            "受け入れた接続を引き当てない",
            SEND,
            "(Endpoint::Loopback(port), Some(peer)) => local_endpoint::adopt_upgraded_socket(\n            SocketAddr::from((Ipv4Addr::LOCALHOST, *port)),\n            peer,\n        ),",
            "(Endpoint::Loopback(_), Some(_)) => None::<TcpStream>,",
        ),
        (
            "旧アームの外で期限を当てずに返る",
            SEND,
            "    if cfg.legacy {\n        // A/B の旧アーム: 修正前の形 = 期限を当てない\n        return Armed { sock: None };\n    }\n",
            "    if cfg.legacy {}\n    return Armed { sock: None };\n",
        ),
        (
            "見張らずに捌く",
            SEND,
            "    let armed = arm(endpoint, request.remote_addr().copied(), cfg);\n    handle(request);\n    armed.finish()\n",
            "    let _ = (endpoint, cfg);\n    handle(request);\n    None\n",
        ),
        (
            "期限切れで印を立てない",
            SEND,
            "            STALLED.with(|s| s.set(true));\n",
            "",
        ),
        (
            "見切った接続を畳まない",
            SEND,
            "Some(s) => match s.shutdown(Shutdown::Both) {",
            "Some(s) => match s.set_nodelay(true) {",
        ),
    ];
    for &(what, rel, from, to) in cases {
        let (r, s) = match rel {
            REMOTE => {
                assert!(
                    remote_raw.contains(from),
                    "注入の起点が {REMOTE} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
                );
                (remote_raw.replacen(from, to, 1), send_raw.clone())
            }
            _ => {
                assert!(
                    send_raw.contains(from),
                    "注入の起点が {SEND} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
                );
                (remote_raw.clone(), send_raw.replacen(from, to, 1))
            }
        };
        let mut hits = dispatch_offenders(&r);
        hits.extend(send_offenders(&s));
        assert!(
            hits.iter()
                .any(|h| h.starts_with(&format!("{rel}:")) && h.contains("#3056")),
            "注入（{what}）を {rel} の file:line で名指せない: {hits:?}"
        );
    }
    // 応答の書き手が tiny_http へ直に書く（respond_file の送り出しを戻す）
    let from = "    let _ = crate::remote_http_send::respond(request, resp);\n}\n\n/// tako app へ届かなかった";
    assert!(
        files_raw.contains(from),
        "注入の起点が {FILES} に無い（respond_file の送り口。形を変えたなら注入も追うこと）"
    );
    let injected = files_raw.replacen(
        from,
        "    let _ = request.respond(resp);\n}\n\n/// tako app へ届かなかった",
        1,
    );
    let at = injected
        .find("    let _ = request.respond(resp);\n}\n\n/// tako app へ届かなかった")
        .expect("差し替えた");
    let line = injected[..at].lines().count() + 1;
    let hits = direct_respond_offenders(&[(FILES.to_string(), injected)]);
    assert!(
        hits.iter()
            .any(|h| h.starts_with(&format!("{FILES}:{line}:")) && h.contains("#3056")),
        "応答を tiny_http へ直に書く注入を {FILES}:{line} で名指せない: {hits:?}"
    );
}
