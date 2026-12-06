//! 「Finder で表示」の AppKit の呼び出しを gpui の App の借用の外で行う番犬（#3014）
//!
//! 本番で 10/28〜12/01 に 8 回、「Finder で表示」を押すと GUI ごと落ちていた（.ips 4 本で確定）:
//! クリックのハンドラ / IPC の dispatch が gpui の App を借用したまま同期で
//! `-[NSWorkspace activateFileViewerSelectingURLs:]` を呼ぶ → AppKit が Services の処理の中で
//! `nextEventMatchingMask:` の入れ子のイベントループを回す → 積まれていた gpui の前景タスクが走る →
//! `AsyncApp::update_entity` の `borrow_mut()` が二重借用（`RefCell already borrowed`）→ `extern "C"` を
//! 跨ぐので巻き戻せず abort。#2441（#2247 の修正）で実体を子の `open -R` から NSWorkspace の直呼びへ
//! 替えた後から出ていた。#2247 の検証の口（`TAKO_REVEAL_RECORD`）は AppKit の手前で返るので見えなかった。
//!
//! 直し方（`platform::finder_reveal`）: 失敗しうる準備は同期で済ませて呼び手へ返し、AppKit の呼び出し
//! （`perform`）だけを main dispatch queue へ後送りする（`dispatch_async_f`）。後送りの段は gpui の
//! 前景タスクと同じ main queue の callout = App は借用されていない。
//!
//! この番犬はソースを走査して、
//! ① `activateFileViewerSelectingURLs:` を AppKit へ送るのは `finder_reveal.rs` の `perform` の 1 か所だけ
//!    （他のファイル・他の関数から送らない）
//! ② `perform(…)` を呼ぶのは main queue の callout（`perform_on_main_queue`）と、`reveal` の
//!    後送りの分岐（`if defer_decision(…) { post_to_main_queue(job); return Ok(()); }`）の**後**だけ
//!    （後送りの分岐の前・中で呼ぶ = 呼び手 = App の借用の内側で同期に AppKit を呼ぶ形）
//! ③ `post_to_main_queue` は main queue（`_dispatch_main_q`）へ `dispatch_async_f` で
//!    `perform_on_main_queue` を積む（その場で呼ばない・global queue へ積まない = AppKit は main スレッド）
//! ④ 後送りの判断は A/B（`reveal_legacy_3014()`）を通す
//! ⑤ 検証の注入（`TAKO_3014_INJECT_NESTED_LOOP`）の env は `os_integration::reveal_inject_nested_loop`
//!    の中で、検証プロセスの門（`is_verification_process()`）の**後**にしか読まない（本番の GUI では効かない）。
//!    GUI の受け口（`install_reveal_reentry_probe`）も同じ門で先に戻る
//! を縛る。①〜③ は違反を `file:line` で名指す（注入で同期の形に戻すと落ちることを下のテストで確かめる）。
//! 実経路（注入で本番の落ち方を作り、修正前は落ち・修正後は落ちない）は
//! `scripts/test-reveal-nested-3014.sh` と visual-test `reveal-nested-3014`、判断の表は
//! `finder_reveal` / `os_integration` の単体テスト。

use std::path::{Path, PathBuf};

const FINDER_REVEAL: &str = "crates/tako-control/src/platform/finder_reveal.rs";
const OS_INTEGRATION: &str = "crates/tako-control/src/platform/os_integration.rs";
const APP_MAIN: &str = "crates/tako-app/src/main.rs";
/// AppKit へ送るセレクタ（C 文字列のリテラルの形）
const SELECTOR: &str = "c\"activateFileViewerSelectingURLs:\"";
const INJECT_ENV: &str = "\"TAKO_3014_INJECT_NESTED_LOOP\"";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} を読めない: {e}"))
}

/// 単体テストのモジュールより前（製品のコード）
fn product_part(src: &str) -> &str {
    &src[..src.find("#[cfg(test)]\nmod tests").unwrap_or(src.len())]
}

/// `at` の行番号（1 始まり）
fn line_of(src: &str, at: usize) -> usize {
    src[..at].matches('\n').count() + 1
}

/// `at` を含む行がコメント行か
fn in_comment(src: &str, at: usize) -> bool {
    let start = src[..at].rfind('\n').map_or(0, |i| i + 1);
    src[start..].trim_start().starts_with("//")
}

/// `at` を含む最上位（桁 0）の関数の名前。桁 0 の `impl` / `struct` 等の中なら None。
/// 関数の頭の判定は共有ヘルパ（`tako_core::source_scan`。#1496）を通す
fn enclosing_fn(src: &str, at: usize) -> Option<&str> {
    let mut current = None;
    let mut pos = 0;
    for line in src[..at].split_inclusive('\n') {
        pos += line.len();
        if pos > at {
            break;
        }
        if tako_core::source_scan::is_top_level_fn_head(line) {
            current = tako_core::source_scan::fn_head_name(line);
        } else if line.starts_with(|c: char| c.is_ascii_alphabetic()) {
            // 桁 0 の impl / struct / thread_local! 等で関数の外へ出た
            current = None;
        }
    }
    current
}

/// 最上位の関数の本体（シグネチャの `marker` から次の桁 0 の `}` まで）と、その先頭の位置
fn top_fn<'a>(src: &'a str, marker: &str) -> Option<(usize, &'a str)> {
    let start = src.find(marker)?;
    let rest = &src[start..];
    let end = rest.find("\n}\n").map_or(rest.len(), |e| e + 2);
    Some((start, &rest[..end]))
}

/// `name(` の呼び出しの位置（`fn name(` の定義・`.name(` のメソッド・`xname(` の別名は数えない）
fn calls_of(src: &str, name: &str) -> Vec<usize> {
    let needle = format!("{name}(");
    src.match_indices(&needle)
        .map(|(at, _)| at)
        .filter(|&at| {
            let before = &src[..at];
            let prev = before.chars().next_back();
            !before.ends_with("fn ")
                && !prev.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.')
                && !in_comment(src, at)
        })
        .collect()
}

/// ①〜④ の違反（`file:line 理由`）。`src` は `finder_reveal.rs` の全文
fn finder_reveal_violations(src: &str, file: &str) -> Vec<String> {
    let code = product_part(src);
    let mut bad = Vec::new();
    // ① AppKit へ送るのは perform の 1 か所だけ
    let sends: Vec<usize> = code
        .match_indices(SELECTOR)
        .map(|(at, _)| at)
        .filter(|&at| !in_comment(code, at))
        .collect();
    if sends.is_empty() {
        bad.push(format!(
            "{file}: {SELECTOR} を送る箇所が見つからない（名前を変えたらこの番犬も直す）"
        ));
    }
    for &at in &sends {
        let f = enclosing_fn(code, at);
        if f != Some("perform") {
            bad.push(format!(
                "{file}:{} {SELECTOR} を {} から送っている（送ってよいのは main queue へ後送りされる \
                 `perform` だけ。呼び手 = App の借用の内側で AppKit の入れ子のループを回すと \
                 RefCell already borrowed で落ちる = #3014）",
                line_of(code, at),
                f.unwrap_or("?")
            ));
        }
    }
    if sends.len() > 1 {
        bad.push(format!(
            "{file}: {SELECTOR} を {} か所で送っている（perform の 1 か所だけ = #3014）",
            sends.len()
        ));
    }
    // ② perform(…) の呼び手
    let reveal = top_fn(code, "pub(crate) fn reveal(");
    let defer_return = reveal.and_then(|(start, body)| {
        let gate = body.find("if defer_decision(")?;
        let ret = body[gate..].find("return Ok(());")? + gate;
        Some((start + gate, start + ret))
    });
    match (reveal, defer_return) {
        (None, _) => bad.push(format!(
            "{file}: `pub(crate) fn reveal(` が見つからない（名前を変えたらこの番犬も直す）"
        )),
        (Some((start, _)), None) => bad.push(format!(
            "{file}:{} reveal に後送りの分岐（`if defer_decision(…) {{ … return Ok(()); }}`）が無い \
             = 呼び手（App の借用の内側）で同期に AppKit を呼ぶ形（#3014）",
            line_of(code, start)
        )),
        (Some(_), Some((gate, ret))) => {
            let branch = &code[gate..ret];
            if !branch.contains("post_to_main_queue(job)") {
                bad.push(format!(
                    "{file}:{} 後送りの分岐が `post_to_main_queue(job)` を通っていない（#3014）",
                    line_of(code, gate)
                ));
            }
            // ④ 後送りの判断は A/B を通す
            let cond_end = code[gate..].find('{').map_or(gate, |e| gate + e);
            if !code[gate..cond_end].contains("reveal_legacy_3014()") {
                bad.push(format!(
                    "{file}:{} 後送りの判断が A/B（`reveal_legacy_3014()`）を通っていない（#3014）",
                    line_of(code, gate)
                ));
            }
        }
    }
    for at in calls_of(code, "perform") {
        match enclosing_fn(code, at) {
            Some("perform_on_main_queue") => {}
            Some("reveal") => {
                if defer_return.is_none_or(|(_, ret)| at <= ret) {
                    bad.push(format!(
                        "{file}:{} perform(…) が後送りの分岐（`if defer_decision(…) {{ \
                         post_to_main_queue(job); return Ok(()); }}`）より前・中にある = 呼び手 \
                         （クリックのハンドラ・IPC の dispatch = App の借用の内側）で同期に AppKit を呼ぶ（#3014）",
                        line_of(code, at)
                    ));
                }
            }
            other => bad.push(format!(
                "{file}:{} perform(…) を {} から呼んでいる（呼んでよいのは main queue の callout \
                 `perform_on_main_queue` と、reveal の後送りの分岐の後だけ = #3014）",
                line_of(code, at),
                other.unwrap_or("?")
            )),
        }
    }
    // ③ main queue へ積む
    match top_fn(code, "fn post_to_main_queue(") {
        None => bad.push(format!(
            "{file}: `fn post_to_main_queue(` が見つからない（名前を変えたらこの番犬も直す）"
        )),
        Some((start, body)) => {
            let ok = body.contains("dispatch_async_f(")
                && body.contains("_dispatch_main_q")
                && body.contains("perform_on_main_queue,");
            if !ok {
                bad.push(format!(
                    "{file}:{} post_to_main_queue が main queue（`_dispatch_main_q`）へ \
                     `dispatch_async_f` で `perform_on_main_queue` を積んでいない（#3014）",
                    line_of(code, start)
                ));
            }
            for at in calls_of(body, "perform_on_main_queue") {
                bad.push(format!(
                    "{file}:{} post_to_main_queue が perform_on_main_queue をその場で呼んでいる \
                     = 呼び手の借用の内側で同期に AppKit を呼ぶ（#3014）",
                    line_of(code, start + at)
                ));
            }
        }
    }
    if !code.contains("extern \"C\" fn perform_on_main_queue(") {
        bad.push(format!(
            "{file}: perform_on_main_queue が main queue の callout（`extern \"C\" fn`）ではない（#3014）"
        ));
    }
    bad
}

/// 製品のソース（`crates/*/src/**/*.rs`）
fn product_sources() -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let root = workspace_root();
    let mut files = Vec::new();
    for krate in std::fs::read_dir(root.join("crates"))
        .expect("crates/")
        .flatten()
    {
        walk(&krate.path().join("src"), &mut files);
    }
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let rel = p
                .strip_prefix(&root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            let src = std::fs::read_to_string(&p).unwrap_or_default();
            (rel, src)
        })
        .collect()
}

/// ①〜④: `activateFileViewerSelectingURLs:` は App の借用の外（main queue の callout）でだけ送る
#[test]
fn issue3014_appkitの呼び出しはappの借用の外で行う() {
    let mut bad = finder_reveal_violations(&read(FINDER_REVEAL), FINDER_REVEAL);
    // ① 他のファイルから AppKit へ送らない（記録の印の定数は文字列で、送ってはいない）
    for (rel, src) in product_sources() {
        if rel == FINDER_REVEAL {
            continue;
        }
        let code = product_part(&src);
        for (at, _) in code.match_indices("activateFileViewerSelectingURLs") {
            if in_comment(code, at) {
                continue;
            }
            let line_start = code[..at].rfind('\n').map_or(0, |i| i + 1);
            let line = &code[line_start..code[at..].find('\n').map_or(code.len(), |e| at + e)];
            if line.contains("pub const REVEAL_RECORD_MARK")
                || line.contains("pub const REVEAL_FAKE_MARK")
            {
                continue;
            }
            bad.push(format!(
                "{rel}:{} activateFileViewerSelectingURLs を finder_reveal.rs の外から送っている \
                 （`os_integration::reveal` = 後送りの 1 実装を通す。#3014）",
                line_of(code, at)
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "#3014（「Finder で表示」の AppKit の呼び出しを App の借用の外で行う）が崩れている:\n{}",
        bad.join("\n")
    );
}

/// ⑤ 検証の注入は門の内側だけ（本番の GUI では効かない）
#[test]
fn issue3014_注入のenvは検証プロセスの門の後でだけ読む() {
    let os = product_part(&read(OS_INTEGRATION)).to_string();
    let (start, body) = top_fn(&os, "pub fn reveal_inject_nested_loop(").expect(
        "`reveal_inject_nested_loop` が見つからない（#3014。名前を変えたらこの番犬も直す）",
    );
    let gate = body
        .find("is_verification_process()")
        .expect("reveal_inject_nested_loop が検証プロセスの門を通っていない（#3014）");
    let env = body
        .find(INJECT_ENV)
        .expect("reveal_inject_nested_loop が注入の env を読んでいない（#3014）");
    assert!(
        gate < env,
        "{OS_INTEGRATION}:{} 注入の env を検証プロセスの門より前に読んでいる（#3014）",
        line_of(&os, start + env)
    );
    // env の名前を読むのはここだけ（他の製品のソースから直に読まない = 門を迂回しない）
    let mut bad = Vec::new();
    for (rel, src) in product_sources() {
        let code = product_part(&src);
        for (at, _) in code.match_indices(INJECT_ENV) {
            if in_comment(code, at) {
                continue;
            }
            let inside = rel == OS_INTEGRATION
                && enclosing_fn(code, at) == Some("reveal_inject_nested_loop");
            if !inside {
                bad.push(format!(
                    "{rel}:{} 注入の env を門（reveal_inject_nested_loop）の外で読んでいる（#3014）",
                    line_of(code, at)
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // finder_reveal は門の答えだけを使う
    let fr = product_part(&read(FINDER_REVEAL)).to_string();
    assert!(
        fr.contains("os_integration::reveal_inject_nested_loop()"),
        "finder_reveal が注入の門（reveal_inject_nested_loop）を通っていない（#3014）"
    );
    // GUI の受け口も同じ門で先に戻る
    let app = read(APP_MAIN);
    let body = app
        .split_once("fn install_reveal_reentry_probe(")
        .map(|(_, rest)| &rest[..rest.find("\n    }\n").unwrap_or(rest.len())])
        .expect("tako-app の `install_reveal_reentry_probe` が見つからない（#3014）");
    let gate = body.find("reveal_inject_nested_loop().is_none()");
    let wire = body.find("set_reveal_reentry_probe(");
    assert!(
        matches!((gate, wire), (Some(g), Some(w)) if g < w)
            && body[gate.unwrap_or(0)..wire.unwrap_or(0)].contains("return;"),
        "install_reveal_reentry_probe が門（reveal_inject_nested_loop）で先に戻らずに受け口を繋いでいる（#3014）:\n{body}"
    );
    assert_eq!(
        app.matches("set_reveal_reentry_probe(").count(),
        1,
        "tako-app が注入の受け口を install_reveal_reentry_probe の外でも繋いでいる（#3014）"
    );
}

/// 番犬そのものに検出力がある（#3014）: 修正前の形（同期の呼び出し）を写しへ注入すると file:line で落ちる
#[test]
fn issue3014_番犬は同期の形を名指しする() {
    let src = read(FINDER_REVEAL);
    assert!(
        finder_reveal_violations(&src, FINDER_REVEAL).is_empty(),
        "今の木は通る前提"
    );
    let line_at = |s: &str, needle: &str| {
        line_of(
            s,
            s.find(needle)
                .unwrap_or_else(|| panic!("注入の目印 {needle} が無い")),
        )
    };
    let names = |bad: &[String], line: usize, what: &str| {
        let want = format!("{FINDER_REVEAL}:{line} ");
        assert!(
            bad.iter().any(|b| b.starts_with(&want)),
            "{what}: {want} を名指ししていない:\n{}",
            bad.join("\n")
        );
    };

    // (a) 後送りの分岐で積まずにその場で呼ぶ（= 修正前の同期の形）
    let a = src.replacen(
        "        post_to_main_queue(job);\n        return Ok(());",
        "        perform(job)?;\n        return Ok(());",
        1,
    );
    assert_ne!(a, src, "注入 (a) の目印が無い");
    names(
        &finder_reveal_violations(&a, FINDER_REVEAL),
        line_at(&a, "        perform(job)?;"),
        "(a) 分岐の中の同期の呼び出し",
    );

    // (b) 後送りの分岐を外し、reveal が無条件に同期で呼ぶ
    let gate_start = src.find("    if defer_decision(").expect("分岐");
    let gate_end = src[gate_start..].find("    }\n").expect("分岐の閉じ") + gate_start + 6;
    let b = format!("{}{}", &src[..gate_start], &src[gate_end..]);
    let bad = finder_reveal_violations(&b, FINDER_REVEAL);
    let reveal_line = line_at(&b, "pub(crate) fn reveal(");
    names(&bad, reveal_line, "(b) 後送りの分岐が無い");

    // (c) 準備の段（呼び手の借用の内側）で AppKit へ直に送る
    let c = src.replacen(
        "        send(urls, c\"retain\");",
        "        send1(workspace, c\"activateFileViewerSelectingURLs:\", urls);\n        send(urls, c\"retain\");",
        1,
    );
    assert_ne!(c, src, "注入 (c) の目印が無い");
    names(
        &finder_reveal_violations(&c, FINDER_REVEAL),
        line_at(
            &c,
            "        send1(workspace, c\"activateFileViewerSelectingURLs:\"",
        ),
        "(c) 準備の段の直の送信",
    );

    // (d) main queue へ積まずにその場で callout を呼ぶ
    let d = src.replacen(
        "    unsafe {\n        dispatch_async_f(",
        "    perform_on_main_queue(context);\n    unsafe {\n        dispatch_async_f(",
        1,
    );
    assert_ne!(d, src, "注入 (d) の目印が無い");
    names(
        &finder_reveal_violations(&d, FINDER_REVEAL),
        line_at(&d, "    perform_on_main_queue(context);"),
        "(d) callout のその場の呼び出し",
    );

    // 道具: コメントの中の名前・定義・メソッドは呼び出しと数えない
    let toy = "fn perform(x: u8) {}\n// perform(1)\nfn other() {\n    job.perform(2);\n    perform(3);\n}\n";
    let calls = calls_of(toy, "perform");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(enclosing_fn(toy, calls[0]), Some("other"));
    assert_eq!(line_of(toy, calls[0]), 5);
}
