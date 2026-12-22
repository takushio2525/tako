//! **#3099 の番犬**: tako-control の lib のテストが、プロセス共有の `profiles/` / `solo-profiles/`
//! （`orchestrator::config_dir()` = `tako-test-orchestrator-<pid>` の中）へ**親のプロセスから生の
//! ファイル操作で**書かない。
//!
//! ## なぜ止めるのか
//!
//! テストの `config_dir()` はプロセスに 1 つで、プロファイルの一覧と中身はロックを取らずに読む口が多い
//! （`tako check-health` の profiles の項目・role からの既定の配布・master の起動コマンド）。実物:
//! `issue1140_…` のテストがロックも後始末も無しに `fs::write(dir.join("profiles")…)` で一時の
//! プロファイルを置き、`issue1453_…` のテストが作って消したプロファイルを、ロックを取らない
//! `diagnostics::tests::重ねても重ねなくても答えは同じ` の片方の腕だけが読んで落ちた。
//!
//! 型の書き口（`write_profile_file` / `create_profile_at` / `mutate_profile_at` / `delete_profile_at`・
//! 移行の書き手）は `cfg(test)` の番 `orchestrator::assert_shared_profiles_write_alone` が実行時に
//! 名指す。**生の `fs::write` / `remove_file` はその番を通らない**ので、ここで静的に見る。
//!
//! ## 何を固定するか
//!
//! `crates/tako-control/src` のテストのコード（`#[cfg(test)]` の領域とテスト専用のファイル）の
//! ファイル操作（[`MUTATIONS`]）のうち、**いちばん外側の囲む関数**（テスト関数・ヘルパ）が共有の
//! プロファイルの置き場のパスを作っているもの（[`SOURCES`]）を、操作より前に子の入口（[`GUARDS`]）を
//! 通していなければ `file:line` で落とす。直し方は、テストの頭で `run_alone!` を通す（子は自分の pid の
//! 置き場を使う）か、ヘルパの頭で `assert_shared_profiles_write_alone` を呼ぶ（呼び手の通し忘れを
//! 実行時に名指す）。コメントの中は数えない。
//!
//! ## 見逃す側へ倒れないための作り
//!
//! [`走査が空振りしていない`] で、子の入口を通した操作が実ファイルで数えられていること（判定が生きて
//! いること）を、[`注入した生の書き込みを名指しする`] で実ファイルへの注入（入口を外す・入口より前の
//! 操作・ヘルパの番を外す）が `file:line` で名指されることを確かめる。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

use production_range::code_view;

/// 見る範囲（テストの `config_dir()` が隔離先へ倒れるのはこの crate の lib のテストだけ）
const SCOPE: &str = "crates/tako-control/src/";

/// 書き込み・削除のファイル操作（コードの眺めで探す）
const MUTATIONS: &[&str] = &[
    "fs::write(",
    "remove_file(",
    "remove_dir_all(",
    "File::create(",
    "fs::rename(",
    "fs::copy(",
    "OpenOptions::new(",
];

/// 共有のプロファイルの置き場のパスの出どころ（関数の本文からコメントと空白を除いた眺めで探す。
/// rustfmt が `ProfileKind::Master\n    .path(…)` と折り返すので空白を詰めてから見る）
const SOURCES: &[&str] = &[
    "profiles_dir()",
    "solo_profiles_dir()",
    "join(\"profiles\")",
    "join(\"solo-profiles\")",
    "ProfileKind::Master.path(",
    "ProfileKind::Solo.path(",
    "ProfileKind::Master.dir(",
    "ProfileKind::Solo.dir(",
    "kind.path(",
    "kind.dir(",
];

/// 子の入口・番（囲む関数がこれを操作より前に通していれば、親では書かない）
const GUARDS: &[&str] = &[
    "run_alone!(",
    "rerun_alone(",
    "assert_shared_profiles_write_alone(",
];

#[derive(Default, Debug)]
struct Scan {
    violations: Vec<String>,
    /// 置き場のパスを作る関数の中で、子の入口を通してから行う操作の数
    guarded: usize,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("リポジトリルート")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|e| panic!("{rel} が読める: {e}"))
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// 関数の本体の範囲（`fn` の行頭, 本体を閉じる `}`）。`view` はコメントと文字列を潰した眺め
/// （#2400 の番犬と同じ数え方。関数ポインタ型と宣言だけの `fn x();` は数えない）
fn fn_ranges(view: &str) -> Vec<(usize, usize)> {
    let b = view.as_bytes();
    let mut out = Vec::new();
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut pending: Option<usize> = None;
    let mut depth = 0i32;
    let mut i = 0;
    while i < b.len() {
        if b[i..].starts_with(b"fn") && (i == 0 || !is_ident_byte(b[i - 1])) {
            let mut j = i + 2;
            while j < b.len() && (b[j] == b' ' || b[j] == b'\n' || b[j] == b'\t') {
                j += 1;
            }
            if j > i + 2
                && j < b.len()
                && (b[j].is_ascii_alphabetic() || b[j] == b'_' || b[j] >= 0x80)
            {
                pending = Some(view[..i].rfind('\n').map_or(0, |n| n + 1));
                depth = 0;
                i = j;
                continue;
            }
        }
        match b[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b';' if depth <= 0 => pending = None,
            b'{' => stack.push(pending.take()),
            b'}' => {
                if let Some(Some(head)) = stack.pop() {
                    out.push((head, i));
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// 1 ファイルを見る。`whole_file_test` はファイル丸ごとがテスト専用（`#[cfg(test)] mod x;` で読む）か
fn scan_file(rel: &str, raw: &str, whole_file_test: bool, scan: &mut Scan) {
    let region = if whole_file_test {
        raw.to_string()
    } else {
        production_range::tests_only(raw)
    };
    let code = code_view::code_view(&region);
    // コメントだけを潰した眺め（`join("profiles")` の文字列は残す）
    let no_comments = code_view::without_comments(&region);
    let ranges = fn_ranges(&code);
    let mut seen = BTreeSet::new();
    for needle in MUTATIONS {
        for (at, _) in code.match_indices(needle) {
            if at > 0 && is_ident_byte(code.as_bytes()[at - 1]) {
                continue;
            }
            if !seen.insert(at) {
                continue;
            }
            // 囲む関数のうちいちばん外側（テスト関数・ヘルパ。中の閉包ではなく）
            let Some((head, end)) = ranges
                .iter()
                .filter(|(h, e)| *h <= at && at <= *e)
                .min_by_key(|(h, _)| *h)
                .copied()
            else {
                continue;
            };
            let body: String = no_comments[head..=end]
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let Some(source) = SOURCES.iter().find(|s| body.contains(*s)) else {
                continue;
            };
            if GUARDS.iter().any(|g| code[head..at].contains(g)) {
                scan.guarded += 1;
                continue;
            }
            scan.violations.push(format!(
                "{rel}:{}: テストが共有のプロファイルの置き場（`{source}` で作るパス）を生のファイル操作\
                 （{needle}…）で書いている。テストの `config_dir()` はプロセスに 1 つで、ロックを取らずに\
                 プロファイルを読む並走のテスト（tako check-health の profiles の項目ほか）が一時の\
                 プロファイルを読んで間欠的に落ちる（#3099）。\
                 → テストの頭で `if tako_core::run_alone!(<テスト名>) {{ return; }}` を通して子の中で書く\
                 （子は自分の pid の置き場を使う）。ヘルパなら頭で\
                 `crate::orchestrator::assert_shared_profiles_write_alone(<パス>)` を呼ぶ",
                line_of(raw, at)
            ));
        }
    }
}

fn scan_repo() -> (Scan, usize) {
    let lib: Vec<String> = production_range::product_sources()
        .into_iter()
        .filter(|rel| rel.starts_with(SCOPE))
        .collect();
    let test_files = production_range::test_only_files(&lib);
    let mut scan = Scan::default();
    for rel in &lib {
        scan_file(rel, &read(rel), test_files.contains(rel), &mut scan);
    }
    (scan, lib.len())
}

#[test]
fn テストは共有のprofilesを子の外から生のファイル操作で書かない() {
    let (scan, _) = scan_repo();
    assert!(scan.violations.is_empty(), "{}", scan.violations.join("\n"));
}

#[test]
fn 走査が空振りしていない() {
    let (scan, files) = scan_repo();
    println!(
        "見たファイル {files} 個・子の入口を通した操作 {} 個",
        scan.guarded
    );
    // tako-control の src は 2026-12 時点で 188 個
    assert!(files >= 150, "列挙が縮んでいる（{files} 個）");
    // #1140 / #1453 / #1466 / #1967 / #3029 のテストとヘルパが子の入口・番を通してから書いている。
    // 判定（関数の範囲・出どころ・入口の位置）のどれかが空振りすると 0 へ落ちる
    assert!(
        scan.guarded >= 10,
        "子の入口を通した操作が少なすぎる（判定が空振りしている？）: {}",
        scan.guarded
    );
}

/// 注入: 実ファイルの本文を書き換えて渡し、`file:line` で名指しされることを確かめる
/// （リポジトリのファイルは触らない）
#[test]
fn 注入した生の書き込みを名指しする() {
    let violations = |rel: &str, text: &str| {
        let mut scan = Scan::default();
        scan_file(rel, text, false, &mut scan);
        scan.violations
    };
    let named = |v: &[String], rel: &str, line: usize| {
        v.iter().any(|m| m.starts_with(&format!("{rel}:{line}:")))
    };

    // (1) 子の入口を外す（#3099 の前の `issue1140_…` の形 = 親から生で書く）
    let rel = "crates/tako-control/src/dispatch.rs";
    let src = read(rel);
    assert!(violations(rel, &src).is_empty(), "現行が通らない");
    let anchor = "        if tako_core::run_alone!(issue1140_masterとsoloのroleでプロファイル既定が配られる)\n        {\n            return;\n        }\n";
    assert!(src.contains(anchor), "注入 (1) の足場が無い");
    let injected = src.replacen(anchor, "", 1);
    let write = "        std::fs::write(\n            dir.join(\"profiles\").join(\"_tako_1140_on_.yaml\"),";
    let at = injected.find(write).expect("注入 (1) の書き込みの行");
    let want = line_of(&injected, at);
    let v = violations(rel, &injected);
    assert!(
        named(&v, rel, want),
        "注入 (1) を {rel}:{want} で名指せない: {v:?}"
    );

    // (2) 入口より**前**の書き込みは子の外（親）で走るので名指す
    let at = src.find(anchor).expect("注入 (2) の足場");
    let injected = format!(
        "{}        std::fs::write(crate::orchestrator::profiles_dir().unwrap().join(\"x.yaml\"), \"\").unwrap();\n{}",
        &src[..at],
        &src[at..]
    );
    let want = line_of(&injected, at);
    let v = violations(rel, &injected);
    assert!(
        named(&v, rel, want),
        "注入 (2) を {rel}:{want} で名指せない: {v:?}"
    );

    // (3) ヘルパの番を外す（`t1453_cleanup` の `remove_file`。パスは `ProfileKind::Master` を
    // 折り返して作る = 空白を詰めて出どころを見る）
    let guard = "            crate::orchestrator::assert_shared_profiles_write_alone(&path);\n";
    let helper = src
        .find("    fn t1453_cleanup(")
        .expect("注入 (3) のヘルパ");
    let at = helper + src[helper..].find(guard).expect("注入 (3) の番の行");
    let injected = format!("{}{}", &src[..at], &src[at + guard.len()..]);
    let want = line_of(&injected, at);
    let v = violations(rel, &injected);
    assert!(
        named(&v, rel, want),
        "注入 (3) を {rel}:{want} で名指せない: {v:?}"
    );

    // (4) 出どころの無い関数の操作・コメントの中の言及は数えない（一時の置き場へ書く単体テストは今のまま）
    let synthetic = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn scratch() {\n        // profiles_dir() のことではない\n        let dir = std::env::temp_dir().join(\"x\");\n        std::fs::write(dir.join(\"profiles.yaml\"), \"\").unwrap();\n    }\n}\n";
    assert!(
        violations("crates/tako-control/src/synthetic.rs", synthetic).is_empty(),
        "出どころの無い操作を名指した"
    );
    let injected = synthetic.replace(
        "std::env::temp_dir().join(\"x\")",
        "crate::orchestrator::config_dir().unwrap().join(\"solo-profiles\")",
    );
    let v = violations("crates/tako-control/src/synthetic.rs", &injected);
    assert!(
        named(&v, "crates/tako-control/src/synthetic.rs", 7),
        "注入 (4) を名指せない: {v:?}"
    );
}
