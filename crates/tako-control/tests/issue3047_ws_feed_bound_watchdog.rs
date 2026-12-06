//! **#3047 の番犬**: remote daemon のターミナル配信（`/ws`）へ、上限の無いキューと期限の無い書き込みを戻さない。
//!
//! ## 何が起きていたのか
//!
//! `/ws` の購読ごとのキューは上限の無い `mpsc::channel` で、接続ごとの送り出しは書き込みの期限なしで
//! `ws.send` し、相手から一度も読まず、同じ端末のつなぎ直しでも前の購読を外さなかった。スマホの受け取りが
//! 詰まると `ws.send` が戻らないまま採取のループが画面を積み続け、daemon のメモリが際限なく増え、
//! つなぎ直しのたびに購読とスレッドが重なった。
//!
//! いまは `remote_ws_feed` の上限つきの購読キュー（`FeedTx` / `FeedRx`。溢れたら差分を捨てて次は init）と、
//! 期限つきの送り出し（`forward`: unix は upgrade 後のソケットを引き当てて送信の期限を当て、受信も読む・
//! 引き当てられないときは書き手を別スレッドへ出して進みを見張る）を通る。つなぎ直しは前の購読を外す。
//!
//! ## ここで止めるもの（file:line で名指す）
//!
//! 1. 配信の経路（`remote.rs` の `PaneBroadcaster` / `WsSubscriber` / `get_or_create_broadcaster` /
//!    `broadcaster_loop` / `disconnect_device_ws` / `handle_ws_v2` と `remote_ws_feed.rs` 全体）に
//!    **上限の無い channel**（`channel(` / `channel::<`。`sync_channel` は上限つきなので可）と `mpsc::Sender<` を置かない
//! 2. 購読キューは上限を見る（`FeedTx::push_inner` が `st.items.len() >= self.q.cap` で溢れを判定する）
//! 3. 送り出しは期限を当てる: `forward` は引き当てたソケットに `arm_socket`（`set_write_timeout`）が
//!    通ったときだけ同じスレッドで書き、それ以外は `forward_detached`（`wait_written` が進みを見張る）。
//!    期限を当てない書き方（`forward_inline(stream, None, …)`）は A/B の旧アーム（`if cfg.legacy {`）の中だけ
//! 4. WebSocket へ書くのは `remote_ws_feed.rs` の送り出しだけ（製品コード 4 クレートで
//!    `WebSocket::from_raw_socket(` と `.send(tungstenite::Message` をほかに置かない）。
//!    `handle_ws_v2` は `remote_ws_feed::forward(` を通し、`adopt_upgraded_socket(` で引き当てる
//! 5. つなぎ直しは前の購読を外す（`PaneBroadcaster::subscribe` が `remote_ws_feed::feed(` の前に、
//!    旧アームの外で `self.cancel_where(` する。外した購読は `tx.cancel()` で閉じる）
//! 6. A/B のゲート（`TAKO_3047_LEGACY`）は製品コードに 1 か所で、検証プロセスの門の内側で読む
//!
//! ## 相方
//!
//! 振る舞いの単体テスト: `remote::ws_feed_tests::issue3047_*`（実の待ち受けと WebSocket で、上限・溢れた後の
//! init・書き込みの期限・相手の Close / Ping・つなぎ直し・読む相手への順序）と `remote_ws_feed::tests::issue3047_*`
//! （キュー単体）、`platform::local_endpoint::tests::issue3047_*`（4 つ組の引き当て・待ち受けの期限の受け継ぎ）。
//! `TAKO_3047_LEGACY=1` を付けて走らせると、振る舞いの単体テストは修正前の形で落ちる。

use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

#[path = "common/call_graph.rs"]
mod call_graph;

const REMOTE: &str = "crates/tako-control/src/remote.rs";
const FEED: &str = "crates/tako-control/src/remote_ws_feed.rs";
/// 製品コードを持つ 4 クレート
const ROOTS: &[&str] = &[
    "crates/tako-core/src",
    "crates/tako-control/src",
    "crates/tako-cli/src",
    "crates/tako-app/src",
];
/// `remote.rs` のうち配信の経路の関数（持ち主, 名前）
const REMOTE_FEED_FNS: &[(Option<&str>, &str)] = &[
    (Some("PaneBroadcaster"), "new"),
    (Some("PaneBroadcaster"), "subscribe"),
    (Some("PaneBroadcaster"), "drop_device"),
    (Some("PaneBroadcaster"), "broadcast"),
    (Some("PaneBroadcaster"), "broadcast_init"),
    (Some("PaneBroadcaster"), "needs_resync"),
    (Some("PaneBroadcaster"), "resync"),
    (Some("PaneBroadcaster"), "subscriber_count"),
    (Some("PaneBroadcaster"), "cancel_where"),
    (None, "disconnect_device_ws"),
    (None, "get_or_create_broadcaster"),
    (None, "broadcaster_loop"),
    (None, "handle_ws_v2"),
];
/// `remote.rs` のうち配信の経路の型（購読の送り口の型を持つ）
const REMOTE_FEED_STRUCTS: &[&str] = &["struct PaneBroadcaster {", "struct WsSubscriber {"];
/// WebSocket へ書く字面（`remote_ws_feed.rs` の送り出しの外では使わない）
const WS_WRITES: &[&str] = &["WebSocket::from_raw_socket(", ".send(tungstenite::Message"];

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

/// `s..e` の中の上限の無い channel（`channel(` / `channel::<` で、直前が `sync_` でないもの）と `mpsc::Sender<`
fn unbounded_in(src: &call_graph::Source, s: usize, e: usize) -> Vec<(usize, &'static str)> {
    let code = &src.code[s..e];
    let mut out = Vec::new();
    for needle in ["channel(", "channel::<"] {
        for (i, _) in code.match_indices(needle) {
            if !code[..i].ends_with("sync_") {
                out.push((s + i, "上限の無い channel"));
            }
        }
    }
    for (i, _) in code.match_indices("mpsc::Sender<") {
        out.push((s + i, "上限の無い mpsc の送り口"));
    }
    out
}

/// 1〜5 の本体（`remote.rs` と `remote_ws_feed.rs` の形）
fn feed_offenders(remote_raw: &str, feed_raw: &str) -> Vec<String> {
    let remote = source(REMOTE, remote_raw);
    let feed = source(FEED, feed_raw);
    let mut out = Vec::new();
    let missing =
        |rel: &str, what: &str| format!("{rel}: `{what}` が無い（改名したなら番犬も追うこと）");

    // 1. 上限の無い channel / Sender（remote.rs の配信の経路）
    for &(owner, name) in REMOTE_FEED_FNS {
        let Some((s, e, _)) = fn_body(&remote, owner, name) else {
            out.push(missing(REMOTE, &format!("fn {name}")));
            continue;
        };
        for (at, what) in unbounded_in(&remote, s, e) {
            out.push(format!(
                "{REMOTE}:{}（fn {name}）: {what}を配信の経路に置いている = 読まない購読へ画面が際限なく溜まる（#3047）。\
                 購読キューは `remote_ws_feed::feed` を通すこと",
                remote.line_of(at)
            ));
        }
    }
    for head in REMOTE_FEED_STRUCTS {
        let Some(s) = remote.code.find(head) else {
            out.push(missing(REMOTE, head));
            continue;
        };
        let e = remote.code[s..]
            .find('}')
            .map_or(remote.code.len(), |i| s + i);
        for (at, what) in unbounded_in(&remote, s, e) {
            out.push(format!(
                "{REMOTE}:{}（{head}）: 購読の送り口に{what}を持たせている（#3047。`remote_ws_feed::FeedTx` を持つこと）",
                remote.line_of(at)
            ));
        }
    }
    // 1. 上限の無い channel（remote_ws_feed.rs 全体）
    for (at, what) in unbounded_in(&feed, 0, feed.code.len()) {
        out.push(format!(
            "{FEED}:{}: {what}を置いている = 送り出しの経路に上限の無いキューが戻る（#3047）",
            feed.line_of(at)
        ));
    }

    // 2. 購読キューの上限
    match fn_body(&feed, Some("FeedTx"), "push_inner") {
        None => out.push(missing(FEED, "fn FeedTx::push_inner")),
        Some((s, e, line)) => {
            if !feed.code[s..e].contains("st.items.len() >= self.q.cap") {
                out.push(format!(
                    "{FEED}:{line}（fn push_inner）: 積む前に上限（`st.items.len() >= self.q.cap`）を見ていない = \
                     読まない購読へ画面が際限なく溜まる（#3047）"
                ));
            }
        }
    }

    // 3. 送り出しは期限を当てる
    match fn_body(&feed, None, "arm_socket") {
        None => out.push(missing(FEED, "fn arm_socket")),
        Some((s, e, line)) => {
            if !feed.code[s..e].contains("set_write_timeout(Some(cfg.write_stall))") {
                out.push(format!(
                    "{FEED}:{line}（fn arm_socket）: 引き当てたソケットへ書き込みの期限（`set_write_timeout(Some(cfg.write_stall))`）を当てていない（#3047）"
                ));
            }
        }
    }
    match fn_body(&feed, None, "forward") {
        None => out.push(missing(FEED, "fn forward")),
        Some((s, e, line)) => {
            let body = &feed.code[s..e];
            let legacy = body.find("if cfg.legacy {");
            let legacy_end = legacy.and_then(|l| body[l..].find('}').map(|i| l + i));
            // 期限を当てない書き方は旧アームの中だけ
            for (i, _) in body.match_indices("forward_inline(stream, None") {
                let inside = matches!((legacy, legacy_end), (Some(l), Some(le)) if l < i && i < le);
                if !inside {
                    out.push(format!(
                        "{FEED}:{}（fn forward）: 期限を当てずに書く（`forward_inline(stream, None, …)`）のが A/B の旧アームの外にある（#3047）",
                        feed.line_of(s + i)
                    ));
                }
            }
            for (i, _) in body.match_indices("forward_inline(stream, Some(") {
                // 同じ腕（直前の `=>` から）で arm_socket を通していること
                let arm = body[..i]
                    .rfind("=>")
                    .and_then(|a| body[..a].rfind('\n'))
                    .unwrap_or(0);
                if !body[arm..i].contains("arm_socket(") {
                    out.push(format!(
                        "{FEED}:{}（fn forward）: 引き当てたソケットへ期限（`arm_socket`）を当てずに同じスレッドで書く = \
                         詰まった相手で `ws.send` が戻らない（#3047）",
                        feed.line_of(s + i)
                    ));
                }
            }
            if !body.contains("=> forward_detached(") {
                out.push(format!(
                    "{FEED}:{line}（fn forward）: 引き当てられない接続を `forward_detached`（進みの見張り）へ渡していない（#3047）"
                ));
            }
        }
    }
    match fn_body(&feed, None, "forward_detached") {
        None => out.push(missing(FEED, "fn forward_detached")),
        Some((s, e, line)) => {
            if !feed.code[s..e].contains("wait_written(") {
                out.push(format!(
                    "{FEED}:{line}（fn forward_detached）: 書き手の書き終わりを `wait_written`（進みが止まったら見切る）で待っていない = \
                     詰まった相手で送り出しが抜けない（#3047）"
                ));
            }
        }
    }
    match fn_body(&feed, None, "wait_written") {
        None => out.push(missing(FEED, "fn wait_written")),
        Some((s, e, line)) => {
            if !feed.code[s..e].contains("since.elapsed() >= stall") {
                out.push(format!(
                    "{FEED}:{line}（fn wait_written）: 進みが止まった時間を期限（`since.elapsed() >= stall`）で見切っていない（#3047）"
                ));
            }
        }
    }

    // 4. handle_ws_v2 は remote_ws_feed::forward を通し、ソケットを引き当てる
    match fn_body(&remote, None, "handle_ws_v2") {
        None => out.push(missing(REMOTE, "fn handle_ws_v2")),
        Some((s, e, line)) => {
            let body = &remote.code[s..e];
            for want in ["remote_ws_feed::forward(", "adopt_upgraded_socket("] {
                if !body.contains(want) {
                    out.push(format!(
                        "{REMOTE}:{line}（fn handle_ws_v2）: 送り出しが `{want}` を通っていない = 期限と上限の無い送り出しへ戻る（#3047）"
                    ));
                }
            }
        }
    }

    // 5. つなぎ直しは前の購読を外す（旧アームの外で、新しいキューを作る前に）
    match fn_body(&remote, Some("PaneBroadcaster"), "subscribe") {
        None => out.push(missing(REMOTE, "fn PaneBroadcaster::subscribe")),
        Some((s, e, line)) => {
            let body = &remote.code[s..e];
            let guard = body.find("if !cfg.legacy {");
            let cancel = body.find("self.cancel_where(");
            let feed_at = body.find("remote_ws_feed::feed(");
            let ok =
                matches!((guard, cancel, feed_at), (Some(g), Some(c), Some(f)) if g < c && c < f);
            if !ok {
                out.push(format!(
                    "{REMOTE}:{line}（fn subscribe）: 同じ端末・同じ印の前の購読を外して（`if !cfg.legacy {{ self.cancel_where(`）から \
                     新しいキュー（`remote_ws_feed::feed(`）を作っていない = つなぎ直しのたびに購読が重なる（#3047）"
                ));
            }
        }
    }
    // 外した購読は送り口の cancel で閉じる（drop だけだと積んであった画面を渡し切るまで抜けない）
    match fn_body(&remote, Some("PaneBroadcaster"), "cancel_where") {
        None => out.push(missing(REMOTE, "fn PaneBroadcaster::cancel_where")),
        Some((s, e, line)) => {
            if !remote.code[s..e].contains(".tx.cancel()") {
                out.push(format!(
                    "{REMOTE}:{line}（fn cancel_where）: 外した購読を `tx.cancel()` で閉じていない = revoke・つなぎ直しの後も \
                     積んであった画面を渡し続ける（#3047）"
                ));
            }
        }
    }
    out
}

/// 4 の本体（製品コード全体）: `remote_ws_feed.rs` の外で WebSocket へ書く行
fn ws_write_offenders(files: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (rel, raw) in files {
        if rel == FEED {
            continue;
        }
        let src = source(rel, raw);
        for needle in WS_WRITES {
            for (at, _) in src.code.match_indices(needle) {
                out.push(format!(
                    "{rel}:{}: `{needle}` で WebSocket へ直に書いている = 期限と上限の無い送り出しが戻る。\
                     `remote_ws_feed::forward` を通すこと（#3047）",
                    src.line_of(at)
                ));
            }
        }
    }
    out
}

fn product_files() -> Vec<(String, String)> {
    let all: Vec<String> = production_range::product_sources()
        .into_iter()
        .filter(|rel| ROOTS.iter().any(|r| rel.starts_with(r)))
        .collect();
    // `#[cfg(test)] mod x;` で読むテスト専用のファイル（`remote/ws_feed_tests.rs` 等）は製品コードではない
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
fn 配信の経路に上限の無いキューと期限の無い書き込みを置かない() {
    let mut hits = feed_offenders(&read_rel(REMOTE), &read_rel(FEED));
    hits.extend(ws_write_offenders(&product_files()));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn ab_のゲートは1か所で検証プロセスの門の内側() {
    let mut found = Vec::new();
    for (rel, raw) in product_files() {
        let text = product_text(&raw);
        for (i, line) in text.lines().enumerate() {
            if line.contains("std::env::var(ISSUE3047_LEGACY_ENV)")
                || line.contains("std::env::var(\"TAKO_3047_LEGACY\")")
            {
                found.push(format!("{rel}:{}", i + 1));
            }
        }
    }
    assert_eq!(
        found.len(),
        1,
        "A/B のゲート `TAKO_3047_LEGACY` を読むのは製品コードに 1 か所（remote_ws_feed::issue3047_legacy）: {found:?}"
    );
    assert!(found[0].starts_with(FEED), "{found:?}");
    let feed = source(FEED, &read_rel(FEED));
    let (s, e, line) = fn_body(&feed, None, "issue3047_legacy").expect("fn issue3047_legacy");
    let body = &feed.code[s..e];
    let gate = body.find("is_verification_process()");
    let read = body.find("std::env::var(");
    assert!(
        matches!((gate, read), (Some(g), Some(r)) if g < r && body[g..r].contains("&&")),
        "{FEED}:{line}（fn issue3047_legacy）: env を検証プロセスの門（`is_verification_process() &&`）の内側で読んでいない = 本番で A/B が効く"
    );
}

#[test]
fn 修正前の形の注入を名指す() {
    let remote_raw = read_rel(REMOTE);
    let feed_raw = read_rel(FEED);
    assert!(
        feed_offenders(&remote_raw, &feed_raw).is_empty(),
        "今の形を名指している（番犬の誤検知）"
    );
    // (説明, 差し替えるファイル, 元, 先)
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "購読キューを上限の無い channel に戻す",
            REMOTE,
            "let (tx, rx) = crate::remote_ws_feed::feed(cfg);",
            "let (tx, rx) = std::sync::mpsc::channel::<String>();",
        ),
        (
            "購読の送り口を mpsc::Sender に戻す",
            REMOTE,
            "    tx: crate::remote_ws_feed::FeedTx,\n",
            "    tx: std::sync::mpsc::Sender<String>,\n",
        ),
        (
            "つなぎ直しで前の購読を外さない",
            REMOTE,
            "            self.cancel_where(|s| s.device_id == device_id && s.client.as_deref() == client);\n",
            "",
        ),
        (
            "外した購読を cancel せずに落とすだけ",
            REMOTE,
            "        for s in out {\n            s.tx.cancel();\n        }\n",
            "        drop(out);\n",
        ),
        (
            "handle_ws_v2 が送り出しを通さず直に書く",
            REMOTE,
            "crate::remote_ws_feed::forward(stream, sock, rx, &feed_cfg);",
            "let _ = (sock, rx, &feed_cfg); let mut ws = tungstenite::protocol::WebSocket::from_raw_socket(stream, tungstenite::protocol::Role::Server, None); let _ = ws.send(tungstenite::Message::text(String::new()));",
        ),
        (
            "キューが上限を見ない",
            FEED,
            "} else if st.items.len() >= self.q.cap {",
            "} else if false {",
        ),
        (
            "送り出しのキューを上限の無い channel にする",
            FEED,
            "let (job_tx, job_rx) = sync_channel::<String>(0);",
            "let (job_tx, job_rx) = std::sync::mpsc::channel::<String>();",
        ),
        (
            "引き当てたソケットへ期限を当てずに書く",
            FEED,
            "Some(sock) if arm_socket(&sock, cfg) => forward_inline(stream, Some(sock), rx, cfg),",
            "Some(sock) => forward_inline(stream, Some(sock), rx, cfg),",
        ),
        (
            "引き当てられない接続も期限なしで書く",
            FEED,
            "_ => forward_detached(stream, rx, cfg),",
            "_ => forward_inline(stream, None, rx, cfg),",
        ),
        (
            "期限を当てない（set_write_timeout を外す）",
            FEED,
            "sock.set_write_timeout(Some(cfg.write_stall)).is_ok()\n        && ",
            "",
        ),
        (
            "書き手の書き終わりを期限なしで待つ",
            FEED,
            "|| !wait_written(&done_rx, &written, cfg.write_stall)",
            "|| done_rx.recv() != Ok(true)",
        ),
        (
            "進みが止まっても見切らない",
            FEED,
            "} else if since.elapsed() >= stall {",
            "} else if false {",
        ),
    ];
    for &(what, rel, from, to) in cases {
        let (r, f) = if rel == REMOTE {
            assert!(
                remote_raw.contains(from),
                "注入の起点が {REMOTE} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
            );
            (remote_raw.replacen(from, to, 1), feed_raw.clone())
        } else {
            assert!(
                feed_raw.contains(from),
                "注入の起点が {FEED} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
            );
            (remote_raw.clone(), feed_raw.replacen(from, to, 1))
        };
        let mut hits = feed_offenders(&r, &f);
        if rel == REMOTE {
            hits.extend(ws_write_offenders(&[(REMOTE.to_string(), r.clone())]));
        }
        assert!(
            hits.iter()
                .any(|h| h.starts_with(&format!("{rel}:")) && h.contains("#3047")),
            "注入（{what}）を {rel} の file:line で名指せない: {hits:?}"
        );
    }
    // remote_ws_feed.rs の外で WebSocket へ直に書く形（別のファイル）
    let injected = vec![(
        "crates/tako-control/src/dispatch.rs".to_string(),
        "fn f(s: std::net::TcpStream) {\n    let mut ws = tungstenite::protocol::WebSocket::from_raw_socket(s, tungstenite::protocol::Role::Server, None);\n}\n".to_string(),
    )];
    assert_eq!(
        ws_write_offenders(&injected)
            .iter()
            .filter(|h| h.starts_with("crates/tako-control/src/dispatch.rs:2:"))
            .count(),
        1,
        "remote_ws_feed.rs の外で WebSocket へ直に書く注入を file:line で名指せない"
    );
}
