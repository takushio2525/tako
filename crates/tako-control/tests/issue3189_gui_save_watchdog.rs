//! **#3189 の番犬**: GUI の明示の保存（⌘S・見出しの「保存」ボタン・競合の帯の「上書き保存」）が 1 つの関数を通り、
//! 手元の写しへ書いただけで終わる保存が無い。
//!
//! ## なぜ縛るのか
//!
//! SSH 先のファイルの保存は「手元の写しへ書く → SSH 先へ書き戻す」の 2 段で、写しへ書く口（`save_preview_local`）は
//! 「保存しました」を出して未保存の印も消す。修正前の「保存」ボタンはこの口だけを呼んでいたので、SSH 先へ何も
//! 送っていないのに保存できたように見えた（退避にも載らない）。保存時整形（#1683）もボタンだけ抜けていた。
//! 口は `Result` を返すだけで、続きの書き戻しを呼び忘れても型では気づけない。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. `save_preview_local(` を呼ぶのは表（[`LOCAL_SAVE_CALLERS`]）の関数だけで、どれも**同じ関数の中で続けて** SSH 先への
//!    書き戻しへ渡す。GUI のハンドラ（描画のコード）からは呼ばない
//! 2. 編集バッファを直接保存する（`buffer.save()` / `buffer.save_overwrite()`）のは `save_preview_local` だけ
//! 3. ⌘S・見出しのボタン・帯の「上書き保存」は `save_preview_from_gui(` を通る。ボタンは**押したペイン**を渡す
//!    （フォーカスのあるペインではない）
//! 4. その 1 実装は、整形 → 写しへの保存 → 書き戻しの順。整形は上書き保存では挟まない
//!
//! 動きそのものは `scripts/test-remote-save-button-3189.sh`（隔離 GUI・偽の ssh / sftp・実マウス）が見る

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MAIN: &str = "crates/tako-app/src/main.rs";
const RENDER: &str = "crates/tako-app/src/preview_render.rs";
const APP_DIR: &str = "crates/tako-app/src";

/// `save_preview_local(` を呼んでよい関数と、その後に続かなければならない字面（どれも [`MAIN`] に居る）
const LOCAL_SAVE_CALLERS: &[(&str, &str)] = &[
    // ⌘S・見出しの「保存」ボタン・競合の帯の「上書き保存」
    (
        "save_preview_from_gui",
        "push_preview_remote_async(pane_id, force, cx)",
    ),
    // 自動保存（整形を挟まない = #1683）
    ("run_autosave", "push_preview_remote_async("),
    // CLI / MCP の保存（同期の腕と、背景で書き戻す腕 = #3026）
    ("save_preview", "push_preview_remote_sync("),
    ("save_preview_place", "preview_remote_push_place("),
];

/// #3189 の A/B（修正前のボタン）。検証プロセスの門の内側でだけ写しの保存で終わる
const LEGACY_ARM: &str = "save_button_legacy_arm";

// 本番コードの範囲取りは 1 実装（#1420）。切らずにテスト領域だけを潰すので行番号はずれない
#[path = "common/production_range.rs"]
mod production_range;

// 関数の本体を探す幅。main.rs の残り全部を毎回眺め直さない（#3129 / #3130 と同じ理由）
#[path = "common/byte_window.rs"]
mod byte_window;
const BODY_WINDOW: usize = 40_000;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

#[derive(Clone)]
struct Source {
    rel: String,
    code: String,
}

/// tako-app の製品コード（保存に触るファイルだけ）。1 回だけ読む
fn app_sources() -> &'static [Source] {
    static S: OnceLock<Vec<Source>> = OnceLock::new();
    S.get_or_init(|| {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        let root = repo_root();
        let mut files = Vec::new();
        walk(&root.join(APP_DIR), &mut files);
        files.sort();
        files
            .iter()
            .filter_map(|p| {
                let src = std::fs::read_to_string(p).unwrap();
                // 触る名前がどれも無いファイルは、コメントを潰す前に外す
                [
                    "save_preview_local",
                    "save_preview_from_gui",
                    "buffer.save",
                    "\"preview-save\"",
                ]
                .iter()
                .any(|n| src.contains(n))
                .then(|| {
                    let rel = p
                        .strip_prefix(&root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    Source {
                        code: production_range::code_view::without_comments(
                            &production_range::production(&src, &rel),
                        ),
                        rel,
                    }
                })
            })
            .collect()
    })
}

fn line_at(src: &str, at: usize) -> usize {
    src[..at].matches('\n').count() + 1
}

/// 位置 `at` を囲む関数の名前
fn enclosing_fn(src: &str, at: usize) -> String {
    src[..at]
        .lines()
        .filter_map(tako_core::source_scan::fn_head_name)
        .next_back()
        .unwrap_or("(ファイル先頭)")
        .to_string()
}

/// `name(` の呼び出し（`fn name(` の宣言と、`_name(` のような別の名前の尻尾は除く）
fn calls(src: &str, name: &str) -> Vec<usize> {
    src.match_indices(&format!("{name}("))
        .map(|(i, _)| i)
        .filter(|i| {
            let before = &src[..*i];
            !before.ends_with("fn ")
                && !before
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
        .collect()
}

/// `from` より後ろで最初の `open` から、対の閉じまで（文字列の中の括弧は数えない。[`BODY_WINDOW`] の中だけ）
fn balanced(src: &str, from: usize, open: u8, close: u8) -> Option<(usize, usize)> {
    let view = production_range::code_view_of(byte_window::after(src, from, BODY_WINDOW));
    let mut depth = 0usize;
    let mut start = None;
    for (i, b) in view.bytes().enumerate() {
        if b == open {
            start.get_or_insert(from + i);
            depth += 1;
        } else if b == close && start.is_some() {
            depth -= 1;
            if depth == 0 {
                return start.map(|s| (s, from + i));
            }
        }
    }
    None
}

/// 関数 `name` の本体の範囲
fn body_of(src: &Source, name: &str) -> Result<(usize, usize), String> {
    src.code
        .find(&format!("fn {name}("))
        .and_then(|at| balanced(&src.code, at, b'{', b'}'))
        .ok_or_else(|| {
            format!(
                "{}:1 `fn {name}(` が無い（走査の空振り。改名したら番犬も直す）",
                src.rel
            )
        })
}

/// 描いた部品 `id` の `on_click` の中身
fn click_of(src: &Source, id: &str) -> Result<(usize, usize), String> {
    src.code
        .find(id)
        .and_then(|at| src.code[at..].find(".on_click(").map(|i| at + i))
        .and_then(|at| balanced(&src.code, at, b'(', b')'))
        .ok_or_else(|| {
            format!(
                "{}:1 部品 `{id}` の `.on_click(` が無い（走査の空振り。改名したら番犬も直す）",
                src.rel
            )
        })
}

/// `span` の中で `needles` がこの順に出る
fn require_order(
    out: &mut Vec<String>,
    src: &Source,
    what: &str,
    span: Result<(usize, usize), String>,
    needles: &[&str],
    why: &str,
) {
    let (start, end) = match span {
        Ok(span) => span,
        Err(e) => return out.push(e),
    };
    let mut from = start;
    for needle in needles {
        match src.code[from..end].find(needle) {
            Some(i) => from += i + needle.len(),
            None => {
                return out.push(format!(
                    "{}:{} {what} に `{needle}` が（この順で）無い。{why}（#3189）",
                    src.rel,
                    line_at(&src.code, start)
                ))
            }
        }
    }
}

fn scan(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();

    for src in sources {
        // 1. 写しへ書く口を呼ぶのは表の関数だけで、続けて SSH 先への書き戻しへ渡す
        for at in calls(&src.code, "save_preview_local") {
            let func = enclosing_fn(&src.code, at);
            let line = line_at(&src.code, at);
            if src.rel == MAIN && func == LEGACY_ARM {
                continue;
            }
            let follow = LOCAL_SAVE_CALLERS
                .iter()
                .find(|(name, _)| src.rel == MAIN && *name == func)
                .map(|(_, follow)| *follow);
            let Some(follow) = follow else {
                out.push(format!(
                    "{}:{line} `{func}` が `save_preview_local(` を直接呼んでいる。手元の写しへ書くだけの口で、SSH 先の\
                     ファイルは「保存しました」と出るのに書かれない。GUI のハンドラは \
                     `save_preview_from_gui(<ペイン>, <上書きか>, cx)` を呼ぶ（#3189）",
                    src.rel
                ));
                continue;
            };
            let end = body_of(src, &func).map_or(src.code.len(), |(_, end)| end);
            if !src.code[at..end.max(at)].contains(follow) {
                out.push(format!(
                    "{}:{line} `{func}` が写しへ書いた後に `{follow}` を呼んでいない = SSH 先へ書かずに保存を終える（#3189）",
                    src.rel
                ));
            }
        }
        // 2. 編集バッファの保存は 1 か所
        for name in ["buffer.save", "buffer.save_overwrite"] {
            for at in calls_of_method(&src.code, name) {
                let func = enclosing_fn(&src.code, at);
                if !(src.rel == MAIN && func == "save_preview_local") {
                    out.push(format!(
                        "{}:{} `{func}` が編集バッファを直接保存している（`{name}(`）。競合の記録・見出しの文面・SSH 先への\
                         書き戻しのどれも通らない。GUI からは `save_preview_from_gui(` を呼ぶ（#3189）",
                        src.rel,
                        line_at(&src.code, at)
                    ));
                }
            }
        }
    }

    // 3・4. 明示の保存の入口は 1 実装を通る
    let find = |rel: &str| sources.iter().find(|s| s.rel == rel);
    let (Some(main), Some(render)) = (find(MAIN), find(RENDER)) else {
        out.push(format!("{MAIN}:1 / {RENDER}:1 が読めない（走査の空振り）"));
        return out;
    };
    require_order(
        &mut out,
        main,
        "`save_focused_preview`（⌘S）",
        body_of(main, "save_focused_preview"),
        &["save_preview_from_gui("],
        "⌘S が見出しのボタンと別の実装になる = 片方だけ直る",
    );
    require_order(
        &mut out,
        main,
        "`save_preview_from_gui`",
        body_of(main, "save_preview_from_gui"),
        &[
            "!force && self.save_with_format(pane_id, cx)",
            "save_preview_local(pane_id, force)",
            "push_preview_remote_async(pane_id, force, cx)",
        ],
        "保存時整形 → 写しへの保存 → SSH 先への書き戻しの順が崩れている",
    );
    require_order(
        &mut out,
        main,
        &format!("`{LEGACY_ARM}`（修正前の腕）"),
        body_of(main, LEGACY_ARM),
        &["preview::save_button_legacy()", "save_preview_local("],
        "修正前の動きが検証プロセスの門の外で効く",
    );
    for (id, call, what) in [
        (
            "(\"preview-save\", pane_id.as_u64())",
            "save_preview_from_gui(pane_id, false, cx)",
            "見出しの「保存」ボタン",
        ),
        (
            "\"preview-conflict-overwrite\"",
            "save_preview_from_gui(pane_id, true, cx)",
            "競合の帯の「上書き保存」",
        ),
    ] {
        require_order(
            &mut out,
            render,
            what,
            click_of(render, id),
            &[call],
            "⌘S と同じ 1 実装へ、押したペインを渡していない",
        );
    }
    out
}

/// `edit.buffer.save(` のようなメソッドの呼び出し（`save_overwrite(` を `save(` と数えない）
fn calls_of_method(src: &str, name: &str) -> Vec<usize> {
    src.match_indices(&format!("{name}("))
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn issue3189_guiの保存は1つの実装を通る() {
    let found = scan(app_sources());
    assert!(
        found.is_empty(),
        "#3189 の配線が欠けている（{} 件）:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn issue3189_走査が空振りしていない() {
    let main = app_sources().iter().find(|s| s.rel == MAIN).unwrap();
    let callers: Vec<String> = calls(&main.code, "save_preview_local")
        .into_iter()
        .map(|at| enclosing_fn(&main.code, at))
        .collect();
    for (name, _) in LOCAL_SAVE_CALLERS {
        assert!(
            callers.iter().any(|c| c == name),
            "表の `{name}` が `save_preview_local(` を呼んでいない（消えたなら表からも外す）: {callers:?}"
        );
    }
    // 宣言と、名前の尻尾が同じ別の関数は数えない
    assert!(calls("fn save_preview_local(x) {}", "save_preview_local").is_empty());
    assert!(calls("re_save_preview_local(x)", "save_preview_local").is_empty());
    assert_eq!(
        calls("this.save_preview_local(x)", "save_preview_local"),
        vec![5]
    );
    assert_eq!(calls_of_method("e.buffer.save()", "buffer.save"), vec![2]);
    assert!(calls_of_method("e.buffer.save_overwrite()", "buffer.save").is_empty());
}

/// 注入を当てた源で走査し、`want_in` の行を名指す指摘が出ることを確かめる
fn assert_named(rel: &str, from: &str, to: &str, want_in: &str) {
    let mut sources = app_sources().to_vec();
    let src = sources.iter_mut().find(|s| s.rel == rel).unwrap();
    assert!(src.code.contains(from), "注入の当て先が無い: {from}");
    let at = src.code.find(from).unwrap();
    src.code = src.code.replacen(from, to, 1);
    // 名指す行 = 注入した所から後ろで最初の `want_in`
    let line = line_at(
        &src.code,
        at + src.code[at..].find(want_in).expect("名指す行がある"),
    );
    let want = format!("{rel}:{line} ");
    let found = scan(&sources);
    assert!(
        found.iter().any(|f| f.starts_with(&want)),
        "注入を名指しできていない（期待 {want}）: {found:#?}"
    );
}

#[test]
fn issue3189_注入_ボタンが写しだけを保存する修正前の形を名指す() {
    let before = "let _ = this.save_preview_local(pane_id, false);";
    assert_named(
        RENDER,
        "this.save_preview_from_gui(pane_id, false, cx);",
        before,
        "save_preview_local(",
    );
    // 帯の「上書き保存」と、別のファイルに足した口も同じ
    assert_named(
        RENDER,
        "this.save_preview_from_gui(pane_id, true, cx);",
        "let _ = this.save_preview_local(pane_id, true);",
        "save_preview_local(",
    );
}

#[test]
fn issue3189_注入_写しへ書いた後の書き戻しを外すと名指す() {
    assert_named(
        MAIN,
        "if self.save_preview_local(pane_id, force).is_ok() {\n            self.push_preview_remote_async(pane_id, force, cx);\n        }",
        "let _ = self.save_preview_local(pane_id, force);",
        "save_preview_local(",
    );
}

#[test]
fn issue3189_注入_編集バッファを直接保存すると名指す() {
    let direct = "let _ = this.preview_edits.get_mut(&pane_id).map(|e| e.buffer.save());";
    assert_named(
        RENDER,
        "this.save_preview_from_gui(pane_id, false, cx);",
        direct,
        "buffer.save(",
    );
}

#[test]
fn issue3189_注入_ボタンがフォーカスのあるペインを保存すると名指す() {
    // ⌘S の関数をそのまま呼ぶ形（押したペインと違うファイルを保存する）
    let mut sources = app_sources().to_vec();
    let render = sources.iter_mut().find(|s| s.rel == RENDER).unwrap();
    let from = "this.save_preview_from_gui(pane_id, false, cx);";
    assert!(render.code.contains(from), "注入の当て先が無い");
    render.code = render
        .code
        .replacen(from, "this.save_focused_preview(cx);", 1);
    let (start, _) = click_of(render, "(\"preview-save\", pane_id.as_u64())").unwrap();
    let want = format!("{RENDER}:{} ", line_at(&render.code, start));
    let found = scan(&sources);
    assert!(
        found.iter().any(|f| f.starts_with(&want)),
        "注入を名指しできていない（期待 {want}）: {found:#?}"
    );
}

#[test]
fn issue3189_注入_整形を外すと名指す() {
    let mut sources = app_sources().to_vec();
    let main = sources.iter_mut().find(|s| s.rel == MAIN).unwrap();
    let from = "!force && self.save_with_format(pane_id, cx)";
    assert!(main.code.contains(from), "注入の当て先が無い");
    main.code = main.code.replacen(from, "false", 1);
    let (start, _) = body_of(main, "save_preview_from_gui").unwrap();
    let want = format!("{MAIN}:{} ", line_at(&main.code, start));
    let found = scan(&sources);
    assert!(
        found.iter().any(|f| f.starts_with(&want)),
        "注入を名指しできていない（期待 {want}）: {found:#?}"
    );
}
