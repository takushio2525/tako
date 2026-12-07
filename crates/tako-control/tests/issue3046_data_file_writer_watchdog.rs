//! #3046 の番犬: tako 自身のデータファイル（settings.json / layout.json / recent.json /
//! remote/shortcuts.json）の書き手が共通の書き手 `config_io::write_data_file` を通り、
//! 読んで変えて書く口が錠（`config_io::lock_data_file`）の内側で読むことを機械で固定する。
//!
//! #3046 より前は、各モジュールが固定の `<名前>.json.tmp` へ書いて fsync せずに rename するか
//! （settings.json / layout.json）、本体へ直に `std::fs::write` していた（recent.json / shortcuts.json）。
//! settings.json は GUI・CLI・remote daemon の約 60 か所が錠なしで `load()` → 1 欄を変える → `save()` を
//! していたので、保存が重なると片方の変更が黙って消え、同じ tmp を奪い合うと片方の rename が ENOENT に
//! なった。電源断の直後は 0 バイトの layout.json / settings.json が残りえた。
//!
//! 1. [`書き手は共通の書き手を通る`] — 4 つのファイルの書き出しの本体が `config_io::write_data_file(` を
//!    呼び、素の書き込み（`std::fs::write(` / `fs::rename(` / `File::create(` / `OpenOptions`）と
//!    固定の tmp 名（`"json.tmp"`）を持たない。core（recent.rs / remote_shortcuts.rs）の本番コードには
//!    書き手そのものを置かない（core は `config_io` を呼べない）
//! 2. [`読んで変えて書く口は錠を取ってから読む`] — `settings::try_mutate_at_with` と `data_files` の
//!    `try_mutate_*_at_with` が、読む前に `config_io::lock_data_file(` を取る。共通の書き手は
//!    `atomic_write` と同じ本体（`atomic_write_in_window`）を通り、修正前の形は A/B の旧アームの 1 か所だけ
//! 3. [`錠の外で読んでから丸ごと書かない`] — 全 crate の本番コードで、`settings::load()` の後に同じ関数の中で
//!    `settings::save(` を呼ぶ形（recent / shortcuts の同じ形も）を `file:line` で名指す。読んで変えて書くなら
//!    `settings::mutate` / `try_mutate`（`data_files::mutate_recent` / `try_mutate_remote_shortcuts`）を通す
//! 4. [`植えた回帰を名指せる`] — 上の 3 つの走査が、修正前の形を植えた写しを `file:line` で名指す
//!
//! 走査の範囲取りは `common/production_range.rs` の 1 実装（テスト領域とコメント・文字列は見ない）。
//! 振る舞いの A/B（2 本の書き手の同時保存・lost update）は `settings.rs` / `data_files.rs` の単体テスト
//! `issue3046_*` と、プロセスをまたぐ確かめは PR #3046 の本文。

#[path = "common/production_range.rs"]
mod production_range;

use production_range::code_view::{code_view, literals_only};
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|e| panic!("{rel} が読める: {e}"))
}

fn line_of(text: &str, byte: usize) -> usize {
    text[..byte].bytes().filter(|&b| b == b'\n').count() + 1
}

/// 関数の頭の行（頭の綴りが改行から始まるときは、その改行の次の行）
fn head_line(text: &str, start: usize) -> usize {
    line_of(text, start + 1)
}

/// 本番コードだけ（テスト領域を空白へ潰す。バイト長と行番号は原文のまま）
fn production(src: &str) -> String {
    production_range::scan(src).text
}

const CONFIG_IO: &str = "crates/tako-control/src/config_io.rs";
const SETTINGS: &str = "crates/tako-control/src/settings.rs";
const LAYOUT: &str = "crates/tako-control/src/layout.rs";
const DATA_FILES: &str = "crates/tako-control/src/data_files.rs";
const CORE_RECENT: &str = "crates/tako-core/src/recent.rs";
const CORE_SHORTCUTS: &str = "crates/tako-core/src/remote_shortcuts.rs";

/// 共通の書き手の呼び出し
const COMMON_WRITER: &str = "config_io::write_data_file(";

/// 書き出しの本体（`(ファイル, 関数の頭, 何のファイルか)`）。本体が [`COMMON_WRITER`] を呼ぶ
const WRITERS: &[(&str, &str, &str)] = &[
    (SETTINGS, "pub fn save_to_with(", "settings.json"),
    (LAYOUT, "\nfn save_to(", "layout.json"),
    (
        DATA_FILES,
        "\nfn write_json<",
        "recent.json / remote/shortcuts.json",
    ),
];

/// 書き出しの本体に置かない素の書き込み（コードの眺めで見る）
const RAW_WRITES: &[&str] = &[
    "std::fs::write(",
    "fs::rename(",
    "File::create(",
    "OpenOptions",
];

/// 修正前の固定の tmp 名（文字列の眺めで見る）
const FIXED_TMP: &str = "json.tmp";

/// 読んで変えて書く口（`(ファイル, 関数の頭, 読む呼び出し)`）。読む前に錠を取る
const RMW_ENTRIES: &[(&str, &str, &str)] = &[
    (SETTINGS, "pub fn try_mutate_at_with<", "load_from("),
    (
        DATA_FILES,
        "pub fn try_mutate_recent_at_with<",
        "load_from_checked(",
    ),
    (
        DATA_FILES,
        "pub fn try_mutate_remote_shortcuts_at_with<",
        "load_remote_shortcuts_at(",
    ),
];

/// 錠の呼び出し
const LOCK_CALL: &str = "config_io::lock_data_file(";

/// 錠の外の read-modify-write の組（`(読む, 丸ごと書く, 寄せ先)`）
const RMW_PAIRS: &[(&str, &str, &str)] = &[
    (
        "settings::load()",
        "settings::save(",
        "settings::mutate / try_mutate",
    ),
    (
        "load_recent()",
        "save_recent_to(",
        "data_files::mutate_recent",
    ),
    (
        "load_remote_shortcuts()",
        "save_remote_shortcuts_to(",
        "data_files::try_mutate_remote_shortcuts",
    ),
];

/// `sig` で始まる関数の `(本体の始まり, 終わり)`（コードの眺めで波括弧を数える）
fn fn_span(code: &str, raw: &str, sig: &str) -> Option<(usize, usize)> {
    let start = raw.find(sig)?;
    let open = start + code[start..].find('{')?;
    let mut depth = 0usize;
    for (i, b) in code[open..].bytes().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((start, open + i + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// 規則 1 の走査（1 ファイルの 1 関数）。違反を `file:line` で返す
fn writer_violations(rel: &str, src: &str, sig: &str, what: &str) -> Vec<String> {
    let raw = production(src);
    let code = code_view(&raw);
    let lits = literals_only(&raw);
    let Some((start, end)) = fn_span(&code, &raw, sig) else {
        return vec![format!(
            "{rel}: {what} の書き出しの本体 `{}` が見つからない（改名したならこの番犬も直す）",
            sig.trim()
        )];
    };
    let head = head_line(&raw, start);
    let mut out = Vec::new();
    if !code[start..end].contains(COMMON_WRITER) {
        out.push(format!(
            "{rel}:{head}: {what} の書き出しが共通の書き手 `{COMMON_WRITER}` を通っていない \
             = 固有の tmp 名・sync_all が外れる（#3046）"
        ));
    }
    for needle in RAW_WRITES {
        for (at, _) in code[start..end].match_indices(needle) {
            out.push(format!(
                "{rel}:{}: {what} の書き出しの中に素の書き込み `{needle}`（共通の書き手を通す。#3046）",
                line_of(&code, start + at)
            ));
        }
    }
    for (at, _) in lits[start..end].match_indices(FIXED_TMP) {
        out.push(format!(
            "{rel}:{}: {what} の書き出しの中に固定の tmp 名 `{FIXED_TMP}` \
             = 2 本の書き手が同じ tmp を奪い合う（#3046）",
            line_of(&lits, start + at)
        ));
    }
    out
}

/// 規則 1 の core 側: core の本番コードに書き手（素の書き込み）を置かない
fn core_writer_violations(rel: &str, src: &str) -> Vec<String> {
    let code = code_view(&production(src));
    let mut out = Vec::new();
    for needle in RAW_WRITES {
        for (at, _) in code.match_indices(needle) {
            out.push(format!(
                "{rel}:{}: core に書き手 `{needle}` が戻った = 共通の書き手と錠を通らない \
                 （書く口は tako-control の data_files。#3046）",
                line_of(&code, at)
            ));
        }
    }
    out
}

/// 規則 2 の走査（1 関数）: 読む前に錠を取る
fn rmw_entry_violations(rel: &str, src: &str, sig: &str, read_call: &str) -> Vec<String> {
    let raw = production(src);
    let code = code_view(&raw);
    let Some((start, end)) = fn_span(&code, &raw, sig) else {
        return vec![format!(
            "{rel}: 読んで変えて書く口 `{}` が見つからない（改名したならこの番犬も直す）",
            sig.trim()
        )];
    };
    let body = &code[start..end];
    let head = head_line(&raw, start);
    match (body.find(LOCK_CALL), body.find(read_call)) {
        (Some(lock), Some(read)) if lock < read => Vec::new(),
        (Some(_), Some(read)) => vec![format!(
            "{rel}:{}: `{read_call}` で読んでから錠 `{LOCK_CALL}` を取っている \
             = 読んだ後の別の書き手の変更を消す（#3046）",
            line_of(&code, start + read)
        )],
        (None, _) => vec![format!(
            "{rel}:{head}: 読んで変えて書く口 `{}` が錠 `{LOCK_CALL}` を取らない \
             = GUI と CLI・remote daemon の保存が重なると片方が消える（#3046）",
            sig.trim()
        )],
        (Some(_), None) => vec![format!(
            "{rel}:{head}: 読んで変えて書く口 `{}` が `{read_call}` で読んでいない（改名したならこの番犬も直す）",
            sig.trim()
        )],
    }
}

/// 関数の頭の行か（判定は共有ヘルパの 1 実装 = `pub(crate) fn` / `async fn` も頭と見なす。#1496）
fn is_fn_head(line: &str) -> bool {
    tako_core::source_scan::fn_head_name(line).is_some()
}

/// 規則 3 の走査: 読む呼び出しの後に、同じ関数の中で錠の外の丸ごとの書き出しを呼ぶ所を `file:line` で
fn rmw_outside_lock(rel: &str, src: &str) -> Vec<String> {
    let code = code_view(&production(src));
    let lines: Vec<&str> = code.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        for (load, save, home) in RMW_PAIRS {
            if !line.contains(save) {
                continue;
            }
            // 同じ行（`save(&settings::load())` の形）と、関数の頭までの前の行を見る
            let mut found = line.contains(load);
            let mut j = i;
            while !found && j > 0 {
                j -= 1;
                if lines[j].contains(load) {
                    found = true;
                    break;
                }
                if is_fn_head(lines[j]) {
                    break;
                }
            }
            if found {
                out.push(format!(
                    "{rel}:{}: `{load}` で読んだ後に錠の外で `{save}` している = 間に入った GUI・CLI・\
                     remote daemon の保存を黙って消す（`{home}` で錠の内側で読み・変え・書く。#3046）",
                    i + 1
                ));
            }
        }
    }
    out
}

fn report(found: Vec<String>) {
    assert!(found.is_empty(), "#3046 の番犬:\n{}", found.join("\n"));
}

#[test]
fn 書き手は共通の書き手を通る() {
    let mut found = Vec::new();
    for (rel, sig, what) in WRITERS {
        found.extend(writer_violations(rel, &read(rel), sig, what));
    }
    for rel in [CORE_RECENT, CORE_SHORTCUTS] {
        found.extend(core_writer_violations(rel, &read(rel)));
    }
    report(found);
}

#[test]
fn 読んで変えて書く口は錠を取ってから読む() {
    let mut found = Vec::new();
    for (rel, sig, read_call) in RMW_ENTRIES {
        found.extend(rmw_entry_violations(rel, &read(rel), sig, read_call));
    }
    // 共通の書き手の中身: 修正後の腕は atomic_write と同じ本体を通り（2 つ目の実装を作らない）、
    // 固定の tmp 名は A/B の旧アームの 1 か所だけ
    let raw = production(&read(CONFIG_IO));
    let code = code_view(&raw);
    let lits = literals_only(&raw);
    for (sig, must) in [
        ("pub fn write_data_file(", "atomic_write_in_window("),
        ("pub fn atomic_write_typed(", "atomic_write_in_window("),
        ("pub fn lock_data_file(", "lock_exclusive_within("),
    ] {
        match fn_span(&code, &raw, sig) {
            Some((s, e)) if code[s..e].contains(must) => {}
            Some((s, _)) => found.push(format!(
                "{CONFIG_IO}:{}: `{}` が `{must}` を通っていない（#3046）",
                head_line(&raw, s),
                sig.trim()
            )),
            None => found.push(format!(
                "{CONFIG_IO}: `{}` が見つからない（改名したならこの番犬も直す）",
                sig.trim()
            )),
        }
    }
    let legacy = fn_span(&code, &raw, "fn write_data_file_legacy(");
    for (at, _) in lits.match_indices(FIXED_TMP) {
        if !legacy.is_some_and(|(s, e)| (s..e).contains(&at)) {
            found.push(format!(
                "{CONFIG_IO}:{}: 固定の tmp 名 `{FIXED_TMP}` が A/B の旧アーム（`write_data_file_legacy`）の外にある",
                line_of(&lits, at)
            ));
        }
    }
    report(found);
}

#[test]
fn 錠の外で読んでから丸ごと書かない() {
    let files = production_range::product_sources();
    assert!(
        files.len() > 100,
        "走査が壊れている（*.rs が {} 件しか見つからない）",
        files.len()
    );
    for must in [SETTINGS, DATA_FILES, "crates/tako-app/src/main.rs"] {
        assert!(
            files.iter().any(|f| f == must),
            "{must} が見つからない（改名したならこの番犬も直す）"
        );
    }
    let mut found = Vec::new();
    for rel in &files {
        found.extend(rmw_outside_lock(rel, &read(rel)));
    }
    report(found);
}

/// 番犬自身の検査: 修正前の形を植えた写しを `file:line` で名指す
#[test]
fn 植えた回帰を名指せる() {
    // 規則 1: 修正前の settings.json の書き出し（固定の tmp 名へ std::fs::write → rename）
    let planted_writer = "pub fn save_to_with(path: &Path, s: &Settings) -> io::Result<()> {\n    \
        let json = serde_json::to_string_pretty(s).unwrap();\n    \
        let tmp = path.with_extension(\"json.tmp\");\n    \
        std::fs::write(&tmp, json)?;\n    \
        std::fs::rename(&tmp, path)\n}\n";
    let hits = writer_violations(
        "x.rs",
        planted_writer,
        "pub fn save_to_with(",
        "settings.json",
    );
    assert_eq!(hits.len(), 4, "{hits:#?}");
    assert!(hits[0].starts_with("x.rs:1: "), "{hits:#?}");
    assert!(hits.iter().any(|h| h.starts_with("x.rs:4: ")), "{hits:#?}");
    assert!(hits.iter().any(|h| h.starts_with("x.rs:5: ")), "{hits:#?}");
    assert!(hits.iter().any(|h| h.starts_with("x.rs:3: ")), "{hits:#?}");
    // 共通の書き手を通る形は名指さない
    let fixed = "pub fn save_to_with(path: &Path, s: &Settings) -> io::Result<()> {\n    \
        crate::config_io::write_data_file(path, &json, LegacyShape::FixedTmp, w)\n}\n";
    assert!(writer_violations("x.rs", fixed, "pub fn save_to_with(", "settings.json").is_empty());
    // core に書き手が戻る
    let core = "impl RecentList {\n    pub fn save_to(&self, path: &Path) {\n        \
        let _ = std::fs::write(path, json);\n    }\n}\n#[cfg(test)]\nmod tests {\n    \
        fn t() { std::fs::write(p, \"x\").unwrap(); }\n}\n";
    assert_eq!(
        core_writer_violations("y.rs", core),
        vec![
            "y.rs:3: core に書き手 `std::fs::write(` が戻った = 共通の書き手と錠を通らない \
              （書く口は tako-control の data_files。#3046）"
                .to_string()
        ]
    );

    // 規則 2: 錠を取らない・読んでから錠を取る
    let no_lock = "pub fn try_mutate_at_with<R, E>(path: &Path) -> R {\n    \
        let mut s = load_from(path).unwrap_or_default();\n    f(&mut s)\n}\n";
    let hits = rmw_entry_violations("z.rs", no_lock, "pub fn try_mutate_at_with<", "load_from(");
    assert_eq!(hits.len(), 1, "{hits:#?}");
    assert!(hits[0].starts_with("z.rs:1: "), "{hits:#?}");
    let late = "pub fn try_mutate_at_with<R, E>(path: &Path) -> R {\n    \
        let mut s = load_from(path).unwrap_or_default();\n    \
        let _lock = crate::config_io::lock_data_file(path, w);\n    f(&mut s)\n}\n";
    let hits = rmw_entry_violations("z.rs", late, "pub fn try_mutate_at_with<", "load_from(");
    assert_eq!(hits.len(), 1, "{hits:#?}");
    assert!(hits[0].starts_with("z.rs:2: "), "{hits:#?}");
    let ok = "pub fn try_mutate_at_with<R, E>(path: &Path) -> R {\n    \
        let _lock = crate::config_io::lock_data_file(path, w);\n    \
        let mut s = load_from(path).unwrap_or_default();\n    f(&mut s)\n}\n";
    assert!(
        rmw_entry_violations("z.rs", ok, "pub fn try_mutate_at_with<", "load_from(").is_empty()
    );

    // 規則 3: 修正前の形（読む → 1 欄を変える → 丸ごと書く）。同じ行の形・離れた行の形・recent の形
    let planted = "fn set_theme(&mut self) {\n    \
        let mut settings = tako_control::settings::load();\n    \
        settings.theme = \"light\".into();\n    \
        if let Err(e) = tako_control::settings::save(&settings) {\n        eprintln!(\"{e}\");\n    }\n}\n\
        fn reveal() {\n    tako_control::settings::save(&tako_control::settings::load()).ok();\n}\n\
        fn whole(parsed: &Settings) {\n    let _ = settings::save(parsed);\n    \
        let now = settings::load();\n}\n\
        fn other() {\n    let s = settings::load();\n}\n\
        fn unrelated() {\n    let _ = settings::save(&s);\n}\n\
        fn recent(path: &Path) {\n    let mut r = crate::data_files::load_recent();\n    \
        r.clear();\n    crate::data_files::save_recent_to(path, &r).ok();\n}\n";
    let hits = rmw_outside_lock("w.rs", planted);
    let lines: Vec<&str> = hits
        .iter()
        .map(|h| h.split(": ").next().unwrap_or(""))
        .collect();
    assert_eq!(lines, vec!["w.rs:4", "w.rs:9", "w.rs:24"], "{hits:#?}");
    // コメントと文字列の中の形は名指さない
    let quiet = "fn f() {\n    // settings::load() → settings::save(&s)\n    \
        let _ = \"settings::load() settings::save(\";\n}\n";
    assert!(rmw_outside_lock("q.rs", quiet).is_empty());
}
