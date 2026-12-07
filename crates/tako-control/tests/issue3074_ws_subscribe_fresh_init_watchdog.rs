//! **#3074 の番犬**: remote daemon のターミナル配信（`/ws`）で、動いている broadcaster へ後から来た購読へ
//! **最後に作った init**（何十分も前でありうる）を渡す形を戻さない。
//!
//! ## 何が起きていたのか
//!
//! `PaneBroadcaster` は最後に作った init を `last_init` に覚え、`subscribe` で新しい購読へそのまま積んでいた。
//! `last_init` を書くのは init を作ったとき（初回・履歴の減少・大きさの変化・差分の溢れ・溢れた購読の resync）
//! だけで、差分の配信では書かない。採取のループは新しい購読が来ても init を作らない。そのため 2 台目の端末・
//! 別のタブ・つなぎ直しの購読は、最後の init より後に履歴へ押し出された行が永久に抜け、ペインが静かな間は
//! 古い画面のままだった。
//!
//! いまは init を 1 度でも配った broadcaster へ来た購読を「init 待ち」（`FeedTx::await_init`）で始め、
//! 採取のループが次の回に同じ採取からその購読へだけ新しい init を作る（溢れた購読の resync = #3047 と同じ
//! 1 実装）。最後の init の本文を覚えるのは A/B の旧アーム（`TAKO_3074_LEGACY=1`）だけ。
//!
//! ## ここで止めるもの（file:line で名指す）
//!
//! 1. `PaneBroadcaster::subscribe` は旧アームの枝（`if self.legacy {`）の外で `push_init(` も init の覚え
//!    （`last_init`）も使わない。外では `remote_ws_feed::feed(` の後で `.await_init()` を呼ぶ
//! 2. `struct PaneBroadcaster` に旧アーム以外の init の覚え（`last_init:`）を持たせない。
//!    `PaneBroadcaster` のメソッドが init の本文を覚える（`last_init = `）のは旧アームの枝の中だけ
//! 3. init を配る 2 つの口（`broadcast_init` / `resync`）は `self.note_init(` を通る（= 「配った」の印が立つ。
//!    印が立たないと後から来た購読が init を待たず、init の無いまま差分を受け取る）
//! 4. 採取のループ（`broadcaster_loop`）は init を待つ購読を見て（`.needs_resync()`）、その購読へ
//!    `.resync(&` で新しい init を積む
//! 5. `FeedTx::await_init` は `st.awaiting_init = true` にする
//! 6. `PaneBroadcaster::new` は腕を A/B の門（`issue3074_legacy()`）から決め、`get_or_create_broadcaster` は
//!    `PaneBroadcaster::new()` で作る
//! 7. A/B のゲート（`TAKO_3074_LEGACY`）は製品コードに 1 か所で、検証プロセスの門の内側で読む
//!
//! ## 相方
//!
//! 振る舞いの単体テスト: `remote::ws_subscribe_tests::issue3074_*`（購読キューの単位・偽のペインで本物の
//! 採取のループを回す単位・実の tmux（隔離ソケット）で回す単位。腕は `PaneBroadcaster::for_arm` で両方を
//! 同じテストの中で走らせる）。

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
/// 旧アームの枝の頭
const LEGACY_ARM: &str = "if self.legacy {";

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

/// `code[open]` が `{` のとき、対応する `}` の位置（コメント・文字列は潰してあるので括弧を数えればよい）
fn block_end(code: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (i, b) in code.bytes().enumerate().skip(open) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    code.len()
}

/// `s..e` の中の旧アームの枝（`if self.legacy {` の `{` から対応する `}` まで）の範囲
fn legacy_arms(code: &str, s: usize, e: usize) -> Vec<(usize, usize)> {
    code[s..e]
        .match_indices(LEGACY_ARM)
        .map(|(i, _)| {
            let open = s + i + LEGACY_ARM.len() - 1;
            (open, block_end(code, open))
        })
        .collect()
}

fn inside(arms: &[(usize, usize)], at: usize) -> bool {
    arms.iter().any(|&(o, c)| o < at && at < c)
}

/// 識別子として `word` が現れる位置（前後が識別子の文字でない）
fn word_at(code: &str, s: usize, e: usize, word: &str) -> Vec<usize> {
    let ident = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    code[s..e]
        .match_indices(word)
        .map(|(i, _)| s + i)
        .filter(|&at| {
            !ident(code[..at].chars().next_back()) && !ident(code[at + word.len()..].chars().next())
        })
        .collect()
}

/// 1〜6 の本体（`remote.rs` と `remote_ws_feed.rs` の形）
fn offenders(remote_raw: &str, feed_raw: &str) -> Vec<String> {
    let remote = source(REMOTE, remote_raw);
    let feed = source(FEED, feed_raw);
    let code = &remote.code;
    let mut out = Vec::new();
    let missing =
        |rel: &str, what: &str| format!("{rel}: `{what}` が無い（改名したなら番犬も追うこと）");

    // 1. subscribe は旧アームの外で最後の init を積まず、init 待ちで始める
    match fn_body(&remote, Some("PaneBroadcaster"), "subscribe") {
        None => out.push(missing(REMOTE, "fn PaneBroadcaster::subscribe")),
        Some((s, e, line)) => {
            let arms = legacy_arms(code, s, e);
            for (i, _) in code[s..e].match_indices("push_init(") {
                let at = s + i;
                if !inside(&arms, at) {
                    out.push(format!(
                        "{REMOTE}:{}（fn subscribe）: 後から来た購読へ init を積んでいる（旧アームの枝 `{LEGACY_ARM}` の外）= \
                         最後に作った init（何十分も前でありうる）を渡し、その後に押し出された行が抜けて古い画面のままになる（#3074）。\
                         init を配った broadcaster へ来た購読は `tx.await_init()` で init 待ちにすること",
                        remote.line_of(at)
                    ));
                }
            }
            for word in ["last_init", "legacy_last_init"] {
                for at in word_at(code, s, e, word) {
                    if !inside(&arms, at) {
                        out.push(format!(
                            "{REMOTE}:{}（fn subscribe）: 旧アームの枝の外で覚えた init（`{word}`）を使っている（#3074）",
                            remote.line_of(at)
                        ));
                    }
                }
            }
            let feed_at = code[s..e].find("remote_ws_feed::feed(").map(|i| s + i);
            let awaits = code[s..e]
                .match_indices(".await_init()")
                .map(|(i, _)| s + i)
                .any(|at| !inside(&arms, at) && feed_at.is_some_and(|f| f < at));
            if !awaits {
                out.push(format!(
                    "{REMOTE}:{line}（fn subscribe）: 新しいキュー（`remote_ws_feed::feed(`）の後で、旧アームの外で \
                     `.await_init()` を呼んでいない = 動いている broadcaster へ後から来た購読が新しい init を待たない（#3074）"
                ));
            }
        }
    }

    // 2. struct に旧アーム以外の init の覚えを持たせない・本文を覚えるのは旧アームの枝の中だけ
    match code.find("struct PaneBroadcaster {") {
        None => out.push(missing(REMOTE, "struct PaneBroadcaster {")),
        Some(s) => {
            let e = block_end(code, s + "struct PaneBroadcaster ".len());
            for at in word_at(code, s, e, "last_init") {
                out.push(format!(
                    "{REMOTE}:{}（struct PaneBroadcaster）: 最後の init を覚える欄（`last_init`）を戻している = \
                     後から来た購読へ古い init を渡す形が戻る（#3074。覚えてよいのは旧アームの `legacy_last_init` だけ）",
                    remote.line_of(at)
                ));
            }
        }
    }
    for f in remote
        .fns()
        .iter()
        .filter(|f| matches!(&f.owner, call_graph::Owner::Type(t) if t == "PaneBroadcaster"))
    {
        let (s, e) = (f.body.0, f.body.1 + 1);
        let arms = legacy_arms(code, s, e);
        for (i, _) in code[s..e].match_indices("last_init = ") {
            let at = s + i;
            if !inside(&arms, at) {
                out.push(format!(
                    "{REMOTE}:{}（fn {}）: init の本文を旧アームの枝の外で覚えている = 新しい形がペインごとに履歴 2000 行ぶんの \
                     init を抱え続ける（#3074）",
                    remote.line_of(at),
                    f.name
                ));
            }
        }
    }

    // 3. init を配る 2 つの口は「配った」の印を立てる
    for name in ["broadcast_init", "resync"] {
        match fn_body(&remote, Some("PaneBroadcaster"), name) {
            None => out.push(missing(REMOTE, &format!("fn PaneBroadcaster::{name}"))),
            Some((s, e, line)) => {
                if !code[s..e].contains("self.note_init(") {
                    out.push(format!(
                        "{REMOTE}:{line}（fn {name}）: init を配ったのに `self.note_init(` を通らない = 「配った」の印が立たず、\
                         後から来た購読が init を待たないまま差分だけを受け取る（#3074）"
                    ));
                }
            }
        }
    }
    match fn_body(&remote, Some("PaneBroadcaster"), "note_init") {
        None => out.push(missing(REMOTE, "fn PaneBroadcaster::note_init")),
        Some((s, e, line)) => {
            if !code[s..e].contains("self.init_made = true") {
                out.push(format!(
                    "{REMOTE}:{line}（fn note_init）: 「配った」の印（`self.init_made = true`）を立てていない（#3074）"
                ));
            }
        }
    }

    // 4. 採取のループは init を待つ購読を見て、その購読へ新しい init を積む
    match fn_body(&remote, None, "broadcaster_loop") {
        None => out.push(missing(REMOTE, "fn broadcaster_loop")),
        Some((s, e, line)) => {
            for want in [".needs_resync()", ".resync(&"] {
                if !code[s..e].contains(want) {
                    out.push(format!(
                        "{REMOTE}:{line}（fn broadcaster_loop）: `{want}` が無い = init を待つ購読（溢れた購読 #3047・\
                         後から来た購読 #3074）へ新しい init が届かない"
                    ));
                }
            }
        }
    }

    // 5. await_init は init 待ちにする
    match fn_body(&feed, Some("FeedTx"), "await_init") {
        None => out.push(missing(FEED, "fn FeedTx::await_init")),
        Some((s, e, line)) => {
            if !feed.code[s..e].contains("st.awaiting_init = true") {
                out.push(format!(
                    "{FEED}:{line}（fn await_init）: `st.awaiting_init = true` にしていない = 後から来た購読へ新しい init が作られない（#3074）"
                ));
            }
        }
    }

    // 6. 腕は A/B の門から決め、本番の組み立ては new() を通る
    match fn_body(&remote, Some("PaneBroadcaster"), "new") {
        None => out.push(missing(REMOTE, "fn PaneBroadcaster::new")),
        Some((s, e, line)) => {
            if !code[s..e].contains("Self::for_arm(crate::remote_ws_feed::issue3074_legacy())") {
                out.push(format!(
                    "{REMOTE}:{line}（fn PaneBroadcaster::new）: 腕を A/B の門（`issue3074_legacy()`）から決めていない（#3074）"
                ));
            }
        }
    }
    match fn_body(&remote, None, "get_or_create_broadcaster") {
        None => out.push(missing(REMOTE, "fn get_or_create_broadcaster")),
        Some((s, e, line)) => {
            if !code[s..e].contains("PaneBroadcaster::new()") {
                out.push(format!(
                    "{REMOTE}:{line}（fn get_or_create_broadcaster）: broadcaster を `PaneBroadcaster::new()` で作っていない（#3074）"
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
    // `#[cfg(test)] mod x;` で読むテスト専用のファイル（`remote/ws_subscribe_tests.rs` 等）は製品コードではない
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
fn 後から来た購読へ最後のinitを渡さない() {
    let hits = offenders(&read_rel(REMOTE), &read_rel(FEED));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn ab_のゲートは1か所で検証プロセスの門の内側() {
    let mut found = Vec::new();
    for (rel, raw) in product_files() {
        let text = product_text(&raw);
        for (i, line) in text.lines().enumerate() {
            if line.contains("std::env::var(ISSUE3074_LEGACY_ENV)")
                || line.contains("std::env::var(\"TAKO_3074_LEGACY\")")
            {
                found.push(format!("{rel}:{}", i + 1));
            }
        }
    }
    assert_eq!(
        found.len(),
        1,
        "A/B のゲート `TAKO_3074_LEGACY` を読むのは製品コードに 1 か所（remote_ws_feed::issue3074_legacy）: {found:?}"
    );
    assert!(found[0].starts_with(FEED), "{found:?}");
    let feed = source(FEED, &read_rel(FEED));
    let (s, e, line) = fn_body(&feed, None, "issue3074_legacy").expect("fn issue3074_legacy");
    let body = &feed.code[s..e];
    let gate = body.find("is_verification_process()");
    let read = body.find("std::env::var(");
    assert!(
        matches!((gate, read), (Some(g), Some(r)) if g < r && body[g..r].contains("&&")),
        "{FEED}:{line}（fn issue3074_legacy）: env を検証プロセスの門（`is_verification_process() &&`）の内側で読んでいない = 本番で A/B が効く"
    );
}

/// 注入 1 件の差し替え（元, 先）
type Edit = (&'static str, &'static str);
/// 注入 1 件（説明, 差し替えるファイル, 差し替え）
type Injection = (&'static str, &'static str, &'static [Edit]);

#[test]
fn 修正前の形の注入を名指す() {
    let remote_raw = read_rel(REMOTE);
    let feed_raw = read_rel(FEED);
    assert!(
        offenders(&remote_raw, &feed_raw).is_empty(),
        "今の形を名指している（番犬の誤検知）"
    );
    // 新しい形の subscribe の init の扱い（注入の起点）
    const SUBSCRIBE_INIT: &str = "        if self.legacy {
            if let Some(ref init) = self.legacy_last_init {
                tx.push_init(init);
            }
        } else if self.init_made {
            tx.await_init();
        }
";
    let cases: &[Injection] = &[
        (
            "修正前の形（struct に last_init を戻し、subscribe で積む）",
            REMOTE,
            &[
                (
                    "    legacy_last_init: Option<String>,\n}",
                    "    legacy_last_init: Option<String>,\n    last_init: Option<String>,\n}",
                ),
                (
                    SUBSCRIBE_INIT,
                    "        if let Some(ref init) = self.last_init {\n            tx.push_init(init);\n        }\n",
                ),
            ],
        ),
        (
            "新しい形でも覚えた init を積む",
            REMOTE,
            &[(
                SUBSCRIBE_INIT,
                "        if let Some(ref init) = self.legacy_last_init {\n            tx.push_init(init);\n        }\n",
            )],
        ),
        (
            "init 待ちにしない（何も積まずに始める）",
            REMOTE,
            &[(
                "        } else if self.init_made {\n            tx.await_init();\n        }\n",
                "        }\n",
            )],
        ),
        (
            "新しい形も init の本文を覚える",
            REMOTE,
            &[(
                "        if self.legacy {\n            self.legacy_last_init = Some(msg.to_string());\n        }\n",
                "        self.legacy_last_init = Some(msg.to_string());\n",
            )],
        ),
        (
            "broadcast_init が「配った」の印を立てない",
            REMOTE,
            &[(
                "        self.note_init(msg);\n        self.subscribers\n            .retain(",
                "        self.subscribers\n            .retain(",
            )],
        ),
        (
            "resync が「配った」の印を立てない",
            REMOTE,
            &[(
                "        self.note_init(msg);\n        self.subscribers.retain(|s| {",
                "        self.subscribers.retain(|s| {",
            )],
        ),
        (
            "note_init が印を立てない",
            REMOTE,
            &[("        self.init_made = true;\n", "")],
        ),
        (
            "採取のループが init を待つ購読を見ない",
            REMOTE,
            &[(
                "let resync = !need_init && broadcaster.lock().unwrap().needs_resync();",
                "let resync = false;",
            )],
        ),
        (
            "本番の broadcaster が常に旧アーム",
            REMOTE,
            &[(
                "Self::for_arm(crate::remote_ws_feed::issue3074_legacy())",
                "Self::for_arm(true)",
            )],
        ),
        (
            "await_init が init 待ちにしない",
            FEED,
            &[(
                "        st.items.clear();\n        st.awaiting_init = true;\n    }",
                "        st.items.clear();\n    }",
            )],
        ),
    ];
    for &(what, rel, edits) in cases {
        let (mut r, mut f) = (remote_raw.clone(), feed_raw.clone());
        let target = if rel == REMOTE { &mut r } else { &mut f };
        for &(from, to) in edits {
            assert!(
                target.contains(from),
                "注入の起点が {rel} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
            );
            *target = target.replacen(from, to, 1);
        }
        let hits = offenders(&r, &f);
        assert!(
            hits.iter().any(|h| {
                h.starts_with(&format!("{rel}:"))
                    && h[rel.len() + 1..].starts_with(|c: char| c.is_ascii_digit())
                    && h.contains("#3074")
            }),
            "注入（{what}）を {rel} の file:line で名指せない: {hits:?}"
        );
    }
}
