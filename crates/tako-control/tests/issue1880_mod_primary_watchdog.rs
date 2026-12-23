//! tako mod S2（#1880。FR-2.42.9〜）の番犬: mod の報告を一次ソースにする配線の構造
//!
//! # なぜ要るか
//!
//! ctx% は 4 経路（`orchestrator self` / `worker_status` / #749 の自動ハンドオフの tick /
//! チャットヘッダの残量バー）が読む。どれか 1 経路だけ mod の段を通らなくなっても、その経路の
//! 応答は今までどおり画面の値で埋まるので、**単体テストも見た目も壊れない**（#1021 が
//! 「4 経路のうち 1 本だけ黙って全滅していた」で踏んだのと同じ形）。また、使用制限の値は
//! mod から取るが**停止の判定は画面のまま**という #813 の安全条件は、判定関数の順序 1 つで
//! 崩れる。ここは**構造**を縛って file:line で名指す。
//!
//! # 何を縛るか
//!
//! 1. 4 経路が同じ 1 実装を通る: mod の引き当て（`claude_mod::lookup` / `lookup_pane` /
//!    `ModSnapshot::capture`）と、解決（`ctx_usage::resolve_full` か、それを呼ぶ
//!    `claude_ctx::resolve`）が各経路の関数にある
//! 2. 引き当ては `lookup` の 1 本: tako-control / tako-app が `fresh_report(` を直に呼ばない
//!    （直に呼ぶと A/B の `TAKO_1877_S2_LEGACY` と落ちた理由の語彙を素通りする）
//! 3. A/B の env の名前を文字列で読むのは `tako_core::claude_mod` の 1 か所だけ
//! 4. 上限での停止は画面でしか判定しない: `detect_limit_stop_with` は画面の判定
//!    （`detect_limit_stop_from_screen(…)?`）を先に通し、mod / codex の手がかりは時刻にだけ効く
//! 5. 閾値と比べるのは `judged`（#3144。自動圧縮の窓に対する割合を含む値）: 比べる 5 か所
//!    （[`JUDGED`]）がそれを使う。1 か所だけ `ctx_percent` へ戻っても、窓が 100 万のセッションでは
//!    同じ答えになるので、窓の狭いセッションが圧縮されるまで気づけない
//! 6. 画面の値の突き合わせは `compare_screen` の 1 本（#3164。モデルの窓と圧縮の窓の近いほうと比べる）:
//!    差を出す 2 か所（[`COMPARED`]）がそれを通る。直に引き算へ戻すと、窓の狭いセッションだけ
//!    「ずれています」の誤報が毎回載る
//! 7. 圧縮前の値を今の値に使わない（#3168）。単体テストの届かない 3 点だけを縛る:
//!    - 会話記録の usage を読む関数は、圧縮の行（`compaction_from_line`）も見る。見ない読み手を足すと、
//!      圧縮した後に応答が無いセッションだけ圧縮前の値を返す
//!    - #749 の知らせは、読み直す時期を過ぎた控え（`transcript_ctx_scan.stale`）では送らない
//!    - A/B の `TAKO_3168_LEGACY` は検証プロセスの中でだけ読む
//!
//! # 見逃す側へ倒れないための作り
//!
//! [`走査が空振りしていない`] で窓が採れていることを固定し、[`逆戻りを名指しできる`] で
//! **現行ソースから作り直した注入**が file:line で名指しされることを確かめる。

use std::path::{Path, PathBuf};

use tako_core::source_scan::is_top_level_fn_head;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";
const CLAUDE_CTX: &str = "crates/tako-control/src/claude_ctx.rs";
const LIMIT_STOP: &str = "crates/tako-control/src/limit_stop.rs";
const CTX_USAGE: &str = "crates/tako-core/src/ctx_usage.rs";
const TRANSCRIPT: &str = "crates/tako-control/src/transcript.rs";
const MAIN: &str = "crates/tako-app/src/main.rs";
const CHAT_VIEW: &str = "crates/tako-app/src/chat_view.rs";
const CORE_MOD: &str = "crates/tako-core/src/claude_mod.rs";
/// `fresh_report(` を直に呼んではいけない側（[`CORE_MOD`] の外のソース）
const SOURCE_DIRS: &[&str] = &[
    "crates/tako-control/src",
    "crates/tako-app/src",
    "crates/tako-cli/src",
];
const S2_ENV: &str = "\"TAKO_1877_S2_LEGACY\"";

fn read(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める: {e}"))
}

fn report(file: &str, line: usize, why: &str) -> String {
    format!("{file}:{line}: {why}")
}

/// `needle` で始まる行から、`close` と一致する最初の行までの窓（1 始まりの行番号つき）
fn window(src: &str, needle: &str, close: &str) -> Option<(usize, String)> {
    let lines: Vec<&str> = src.lines().collect();
    let start = lines.iter().position(|l| l.contains(needle))?;
    let end = lines[start..]
        .iter()
        .position(|l| *l == close)
        .map(|i| start + i)?;
    Some((start + 1, lines[start..=end].join("\n")))
}

/// 1 経路ぶんの縛り: 窓（関数）の中に、引き当てと解決の両方がある
struct Route {
    file: &'static str,
    name: &'static str,
    open: &'static str,
    close: &'static str,
    /// どれか 1 つがあればよい（引き当て）
    lookup: &'static [&'static str],
    /// どれか 1 つがあればよい（解決）
    resolve: &'static [&'static str],
}

const ROUTES: &[Route] = &[
    Route {
        file: DISPATCH,
        name: "orchestrator self（UI スレッドの写し。#3017 で材料の写し `self_seed` へ移った）",
        open: "fn self_seed(",
        close: "}",
        lookup: &["ModSnapshot::capture("],
        resolve: &["ModSnapshot::capture("],
    },
    Route {
        file: DISPATCH,
        name: "orchestrator self（応答を組む段 `SelfSeed::finish`。#3017）",
        open: "impl SelfSeed {",
        close: "}",
        lookup: &["mod_state.view()"],
        resolve: &["claude_ctx::resolve("],
    },
    Route {
        file: DISPATCH,
        name:
            "worker_status（UI スレッドの写し。#2646 で材料の写し `worker_status_seed` へ移った）",
        open: "fn worker_status_seed(",
        close: "}",
        lookup: &["ModSnapshot::capture("],
        resolve: &["ModSnapshot::capture("],
    },
    Route {
        file: DISPATCH,
        name: "worker_status",
        open: "fn finish_worker_status(",
        close: "}",
        lookup: &["mod_state.view()"],
        resolve: &["claude_ctx::resolve("],
    },
    Route {
        file: MAIN,
        name: "#749 の自動ハンドオフの tick",
        open: "    fn drive_handoff_nudge(",
        close: "    }",
        lookup: &["claude_mod::lookup("],
        resolve: &["ctx_usage::resolve_full("],
    },
    Route {
        file: CHAT_VIEW,
        name: "チャットヘッダ（材料の収集）",
        open: "    pub(crate) fn collect_chat_targets(",
        close: "    }",
        lookup: &["claude_mod::lookup("],
        resolve: &["claude_mod::ctx_input("],
    },
    Route {
        file: CHAT_VIEW,
        name: "チャットヘッダ（解決）",
        open: "pub(crate) fn load_chat_refresh(",
        close: "}",
        lookup: &["target.mod_ctx"],
        resolve: &["ctx_usage::resolve_full("],
    },
    Route {
        file: CLAUDE_CTX,
        name: "claude_ctx::resolve（self / worker_status の共通口）",
        open: "pub fn resolve_with(",
        close: "}",
        lookup: &["mod_ctx"],
        resolve: &["ctx_usage::resolve_full("],
    },
];

/// 閾値と比べる所（ファイル・名前・窓の始まり・終わり・窓にあるべき字面。#3144）
const JUDGED: &[(&str, &str, &str, &str, &str)] = &[
    (
        DISPATCH,
        "orchestrator self の ctx_over_threshold",
        "impl SelfSeed {",
        "}",
        "\"ctx_over_threshold\": ctx.over_threshold(",
    ),
    (
        DISPATCH,
        "worker_status の context_high",
        "fn apply_worker_status_corrections(",
        "}",
        "        judged_percent,",
    ),
    (
        MAIN,
        "#749 の知らせ",
        "    fn drive_handoff_nudge(",
        "    }",
        "let pct = judged.percent;",
    ),
    (
        CHAT_VIEW,
        "チャットヘッダの警告",
        "    pub(crate) fn ctx_gauge(",
        "    }",
        "judged >= CTX_WARN_PERCENT",
    ),
    (
        CORE_MOD,
        "mod の帯の警告",
        "pub fn band_view(",
        "}",
        "ModContext::judged_percent",
    ),
];

/// 画面の値の突き合わせをする所（名前・関数の始まり。#3164）
const COMPARED: &[(&str, &str)] = &[
    ("画面と mod の報告", "fn resolve_source("),
    ("画面と会話記録", "fn resolve_with_window("),
];

struct Sources {
    files: Vec<(&'static str, String)>,
    /// `fresh_report(` / A/B の env を探す対象（パス, 中身）
    tree: Vec<(String, String)>,
}

impl Sources {
    fn get(&self, file: &str) -> &str {
        self.files
            .iter()
            .find(|(f, _)| *f == file)
            .map(|(_, s)| s.as_str())
            .unwrap_or_else(|| panic!("{file} を読んでいない"))
    }

    fn get_mut(&mut self, file: &str) -> &mut String {
        &mut self
            .files
            .iter_mut()
            .find(|(f, _)| *f == file)
            .unwrap_or_else(|| panic!("{file} を読んでいない"))
            .1
    }
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn current() -> Sources {
    let files = [
        DISPATCH, CLAUDE_CTX, LIMIT_STOP, MAIN, CHAT_VIEW, CORE_MOD, CTX_USAGE, TRANSCRIPT,
    ]
    .into_iter()
    .map(|f| (f, read(f)))
    .collect();
    let root = workspace_root();
    let mut paths = Vec::new();
    for dir in SOURCE_DIRS {
        rust_files(&root.join(dir), &mut paths);
    }
    let mut tree: Vec<(String, String)> = paths
        .into_iter()
        .map(|p| {
            let rel = p
                .strip_prefix(&root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            let body = std::fs::read_to_string(&p).unwrap_or_default();
            (rel, body)
        })
        .collect();
    tree.sort();
    Sources { files, tree }
}

fn scan_routes(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();
    for r in ROUTES {
        let Some((line, body)) = window(s.get(r.file), r.open, r.close) else {
            out.push(report(
                r.file,
                0,
                &format!("{} の関数（{}）が見つからない", r.name, r.open),
            ));
            continue;
        };
        if !r.lookup.iter().any(|n| body.contains(n)) {
            out.push(report(
                r.file,
                line,
                &format!(
                    "{} が mod の報告を引き当てていない（{} のどれも無い）。この経路だけ mod の段を通らなくなる",
                    r.name,
                    r.lookup.join(" / ")
                ),
            ));
        }
        if !r.resolve.iter().any(|n| body.contains(n)) {
            out.push(report(
                r.file,
                line,
                &format!(
                    "{} が ctx% を共通の 1 実装で解いていない（{} のどれも無い）",
                    r.name,
                    r.resolve.join(" / ")
                ),
            ));
        }
    }
    out
}

/// 行がコメントか（`//` で始まる）
fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with("//")
}

fn scan_tree(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();
    for (file, body) in &s.tree {
        for (i, line) in body.lines().enumerate() {
            if is_comment(line) {
                continue;
            }
            if line.contains(".fresh_report(") {
                out.push(report(
                    file,
                    i + 1,
                    "`fresh_report(` を直に呼んでいる（一次ソースの引き当ては `claude_mod::lookup` の 1 本。\
                     直に呼ぶと A/B と落ちた理由を素通りする）",
                ));
            }
            if line.contains(S2_ENV) {
                out.push(report(
                    file,
                    i + 1,
                    "A/B の env（TAKO_1877_S2_LEGACY）を文字列で読んでいる（`claude_mod::s2_legacy()` の 1 か所を通す）",
                ));
            }
        }
    }
    // tako-core の中では定義の 1 か所だけ
    let core_hits: Vec<usize> = s
        .get(CORE_MOD)
        .lines()
        .enumerate()
        .filter(|(_, l)| !is_comment(l) && l.contains(S2_ENV))
        .map(|(i, _)| i + 1)
        .collect();
    if core_hits.len() != 1 {
        out.push(report(
            CORE_MOD,
            core_hits.first().copied().unwrap_or(0),
            &format!(
                "A/B の env の名前が {} か所に書かれている（定数 1 か所だけにする）",
                core_hits.len()
            ),
        ));
    }
    out
}

fn scan_limit_stop(s: &Sources) -> Vec<String> {
    let Some((line, body)) = window(s.get(LIMIT_STOP), "pub fn detect_limit_stop_with(", "}")
    else {
        return vec![report(
            LIMIT_STOP,
            0,
            "detect_limit_stop_with が見つからない",
        )];
    };
    let screen = body.find("detect_limit_stop_from_screen(lines, observed_at, tz_offset)?");
    let hint = body.find("hint.and_then(");
    match (screen, hint) {
        (Some(a), Some(b)) if a < b => Vec::new(),
        _ => vec![report(
            LIMIT_STOP,
            line,
            "停止の判定が画面より先に手がかり（mod / codex）を見ている、または画面の判定を素通りできる\
             （#813 の安全条件: 停止は画面でしか判定しない）",
        )],
    }
}

fn scan_judged(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();
    for (file, name, open, close, needle) in JUDGED {
        match window(s.get(file), open, close) {
            None => out.push(report(
                file,
                0,
                &format!("{name} の関数（{open}）が見つからない"),
            )),
            Some((_, body)) if body.contains(needle) => {}
            Some((line, _)) => out.push(report(
                file,
                line,
                &format!(
                    "{name} が閾値と比べる値に `judged` を使っていない（`{}` が無い）。\
                     自動圧縮の窓が狭いセッションは閾値に届く前に圧縮される（#3144）",
                    needle.trim()
                ),
            )),
        }
    }
    out
}

fn scan_compared(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();
    for (name, open) in COMPARED {
        match window(s.get(CTX_USAGE), open, "}") {
            None => out.push(report(
                CTX_USAGE,
                0,
                &format!("{name}を比べる関数（{open}）が見つからない"),
            )),
            Some((_, body)) if body.contains("compare_screen(") => {}
            Some((line, _)) => out.push(report(
                CTX_USAGE,
                line,
                &format!(
                    "{name}の差が `compare_screen` を通っていない。圧縮の窓が狭いセッションで\
                     「ずれています」の誤報が毎回載る（#3164）"
                ),
            )),
        }
    }
    out
}

/// 圧縮前の値を今の値に使わない（#3168）
fn scan_post_compact(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();
    // 会話記録の usage を読む関数（字下げの無い `fn` から `}` まで）は圧縮の行も見る
    let src = s.get(TRANSCRIPT);
    let lines: Vec<&str> = src.lines().collect();
    let mut readers = 0;
    for (i, line) in lines.iter().enumerate() {
        if is_comment(line) || is_top_level_fn_head(line) || !line.contains("usage_from_line(") {
            continue;
        }
        readers += 1;
        let open = lines[..i]
            .iter()
            .rposition(|l| is_top_level_fn_head(l))
            .unwrap_or(0);
        let close = lines[i..].iter().position(|l| *l == "}").unwrap_or(0);
        let body = &lines[open..=i + close];
        if !body
            .iter()
            .any(|l| !is_comment(l) && l.contains("compaction_from_line("))
        {
            out.push(report(
                TRANSCRIPT,
                i + 1,
                "会話記録の usage を読む関数が圧縮の行（`compaction_from_line`）を見ていない。\
                 圧縮した後に応答が無いセッションで圧縮前の値を返す（#3168）",
            ));
        }
    }
    if readers == 0 {
        out.push(report(
            TRANSCRIPT,
            0,
            "会話記録の usage の読み手が見つからない",
        ));
    }
    // 古い控えで知らせを送らない
    match window(s.get(MAIN), "    fn drive_handoff_nudge(", "    }") {
        None => out.push(report(MAIN, 0, "#749 の知らせの関数が見つからない")),
        Some((line, body)) => {
            let guard = body.find("self.transcript_ctx_scan.stale(now)");
            let send = body.find("self.queue_prompt_flow(pane_id, prompt)");
            if !matches!((guard, send), (Some(g), Some(q)) if g < q) {
                out.push(report(
                    MAIN,
                    line,
                    "#749 の知らせが、読み直す時期を過ぎた控え（`transcript_ctx_scan.stale`）でも送られる。\
                     圧縮した直後に圧縮前の値で引き継ぎを始める（#3168）",
                ));
            }
        }
    }
    // A/B は検証プロセスの中でだけ効く
    match window(s.get(CTX_USAGE), "pub fn issue3168_legacy(", "}") {
        Some((_, body)) if body.contains("crate::paths::is_verification_process()") => {}
        found => out.push(report(
            CTX_USAGE,
            found.map_or(0, |(line, _)| line),
            "`TAKO_3168_LEGACY` を検証プロセスかどうかを確かめずに読んでいる（本番の GUI で効いてしまう）",
        )),
    }
    out
}

fn all(s: &Sources) -> Vec<String> {
    let mut out = scan_routes(s);
    out.extend(scan_judged(s));
    out.extend(scan_compared(s));
    out.extend(scan_post_compact(s));
    out.extend(scan_tree(s));
    out.extend(scan_limit_stop(s));
    out
}

#[test]
fn mod_の一次ソース化の構造が契約どおり() {
    let found = all(&current());
    assert!(found.is_empty(), "\n{}", found.join("\n"));
}

#[test]
fn 走査が空振りしていない() {
    let s = current();
    for r in ROUTES {
        let (_, body) = window(s.get(r.file), r.open, r.close)
            .unwrap_or_else(|| panic!("{} の窓が採れない（{}）", r.name, r.open));
        assert!(body.lines().count() >= 5, "{} の窓が短すぎる", r.name);
    }
    assert!(
        s.tree.len() > 50,
        "走査対象のソースが少なすぎる（{} 本）",
        s.tree.len()
    );
    assert!(
        s.tree
            .iter()
            .any(|(f, _)| f.ends_with("tako-app/src/main.rs")),
        "tako-app を走査していない"
    );
}

fn assert_named(found: &[String], file: &str, why: &str) {
    assert!(
        found.iter().any(|f| f.starts_with(file) && f.contains(why)),
        "注入を名指しできない（{file} / {why}）:\n{}",
        found.join("\n")
    );
}

#[test]
fn 逆戻りを名指しできる() {
    let base = current();
    let mutate = |f: &dyn Fn(&mut Sources)| {
        let mut s = current();
        f(&mut s);
        all(&s)
    };
    // 1. 4 経路のうち 1 本だけ mod の段を外す（tick を画面だけに戻す）
    let found = mutate(&|s| {
        let main = s.get_mut(MAIN);
        *main = main.replacen(
            "tako_core::ctx_usage::resolve_full(&mod_ctx, screen.as_ref(), None)",
            "tako_core::ctx_usage::resolve(screen.as_ref(), None)",
            1,
        );
        *main = main.replacen(
            "tako_core::claude_mod::lookup(",
            "tako_core::claude_mod::peek(",
            1,
        );
    });
    assert_named(&found, MAIN, "#749");
    // self の引き当てを外す
    let found = mutate(&|s| {
        let d = s.get_mut(DISPATCH);
        *d = d.replacen(
            "let mod_state = crate::claude_mod::ModSnapshot::capture(host, pane_id);",
            "let mod_state = crate::claude_mod::ModSnapshot::empty();",
            1,
        );
    });
    assert_named(&found, DISPATCH, "orchestrator self");
    // チャットヘッダの解決を旧式へ
    let found = mutate(&|s| {
        let c = s.get_mut(CHAT_VIEW);
        *c = c.replacen(
            "tako_core::ctx_usage::resolve_full(",
            "tako_core::ctx_usage::resolve_old(",
            1,
        );
    });
    assert_named(&found, CHAT_VIEW, "チャットヘッダ（解決）");
    // 2. fresh_report を直に呼ぶ
    let found = mutate(&|s| {
        let (_, body) = s
            .tree
            .iter_mut()
            .find(|(f, _)| f.ends_with("tako-app/src/limit_autoresume.rs"))
            .expect("limit_autoresume.rs を走査している");
        body.push_str("\nfn leak(h: &ModHub) { let _ = h.fresh_report(1, now); }\n");
    });
    assert_named(
        &found,
        "crates/tako-app/src/limit_autoresume.rs",
        "fresh_report",
    );
    // 3. A/B の env を別の場所で読む
    let found = mutate(&|s| {
        let (_, body) = s
            .tree
            .iter_mut()
            .find(|(f, _)| f.ends_with("tako-control/src/dispatch.rs"))
            .expect("dispatch.rs を走査している");
        body.push_str(
            "\nfn legacy() -> bool { std::env::var_os(\"TAKO_1877_S2_LEGACY\").is_some() }\n",
        );
    });
    assert_named(&found, DISPATCH, "TAKO_1877_S2_LEGACY");
    // 4. 停止の判定で手がかりを先に見る
    let found = mutate(&|s| {
        let l = s.get_mut(LIMIT_STOP);
        *l = l.replacen(
            "let mut stop = detect_limit_stop_from_screen(lines, observed_at, tz_offset)?;",
            "let mut stop = detect_limit_stop_from_hint(hint)?;",
            1,
        );
    });
    assert_named(&found, LIMIT_STOP, "#813");
    // 5. 閾値と比べる 5 か所を 1 つずつ `ctx_percent` へ戻す
    for (file, name, open, close, needle) in JUDGED {
        let found = mutate(&|s| {
            let src = s.get_mut(file);
            let (_, body) = window(src, open, close).expect("比べる所の窓が採れる");
            *src = src.replacen(&body, &body.replace(needle, "ctx_percent"), 1);
        });
        assert_named(&found, file, name);
    }
    // 6. 画面の値の突き合わせを 1 つずつ引き算へ戻す
    for (name, open) in COMPARED {
        let found = mutate(&|s| {
            let src = s.get_mut(CTX_USAGE);
            let (_, body) = window(src, open, "}").expect("比べる関数の窓が採れる");
            *src = src.replacen(&body, &body.replace("compare_screen(", "subtract("), 1);
        });
        assert_named(&found, CTX_USAGE, name);
    }
    // 7. 圧縮前の値を今の値に使う形へ戻す（読み手 2 つを 1 つずつ・控えの見送り・A/B の門）
    for open in ["pub fn last_context_usage_at(", "fn scan_tail_for_usage("] {
        let found = mutate(&|s| {
            let src = s.get_mut(TRANSCRIPT);
            let (_, body) = window(src, open, "}").expect("読み手の窓が採れる");
            *src = src.replacen(&body, &body.replace("compaction_from_line(", "ignore("), 1);
        });
        let (line, body) = window(base.get(TRANSCRIPT), open, "}").unwrap();
        let at = body.lines().position(|l| l.contains("usage_from_line("));
        let named = format!("{TRANSCRIPT}:{}: ", line + at.unwrap());
        assert_named(&found, &named, "#3168");
    }
    let found = mutate(&|s| {
        let main = s.get_mut(MAIN);
        *main = main.replacen("self.transcript_ctx_scan.stale(now)", "false", 1);
    });
    assert_named(&found, MAIN, "#3168");
    let found = mutate(&|s| {
        let src = s.get_mut(CTX_USAGE);
        let (_, body) = window(src, "pub fn issue3168_legacy(", "}").expect("門の窓が採れる");
        let open = body.replace("crate::paths::is_verification_process()", "true");
        *src = src.replacen(&body, &open, 1);
    });
    assert_named(&found, CTX_USAGE, "TAKO_3168_LEGACY");
    // 注入の前の状態は綺麗（上の名指しは注入が原因）
    assert!(all(&base).is_empty());
}
