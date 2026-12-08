//! **#3119 の番犬**: git の出力のパスを C 形式の引用（`core.quotepath` の 8 進・タブ・`"`・`\`）の
//! まま使う形へ戻らないようにする。
//!
//! ## 何が起きていたのか
//!
//! git は既定（`core.quotepath=true`）で、日本語などの非 ASCII・タブ・改行・`"`・`\` を含むパスを
//! `"\346\227\245\346\234\254\350\252\236.txt"` の形で出す。tako の git の読み手（status / diff /
//! コミット詳細 / merge-tree の予測 / `--name-only`）はこれを外さずにパスとして使っていたので、
//! 日本語名のファイルが git パネル・`tako git stage` でステージできず（pathspec のエラー）、
//! ファイルツリーで色が付かず、差分の名前が空になっていた。#3119 で `git_command` に
//! `-c core.quotepath=off` を前置し、それでも引用される形はパスを読む所がすべて `unquote_path` の
//! 1 実装で外すようにした。
//!
//! ## ここで止めるもの
//!
//! 1. [`git_commandはquotepathを切る`] — `git_command` の本体に `"core.quotepath=off"` がある
//! 2. [`パスを読む所は引用を外す`] — 読み手（[`READERS`]）の本体に引用を外す呼び出しがある
//!    （`parse_status` は 4 種の行のすべて・コミット詳細は 4 欄のすべて）
//! 3. [`パスを出すgitの呼び出しは読み手を通る`] — `git.rs` の製品のコードで、パスを出す引数
//!    （[`PATH_ARGS`]）を git へ渡す関数は読み手（[`READ_CALLS`]）のどれかを呼ぶ
//! 4. [`gitを直に起こす所は台帳どおり`] — `git.rs` の外の製品のコードで git を直に起こす所
//!    （`git_bin()` / `Command::new("git")`）はファイルごとの件数が台帳（[`DIRECT_GIT`]）どおり。
//!    増えたら「`tako_core::git` の読み手を通すか、出力をパスとして読まない理由を台帳へ書く」と名指す
//! 5. [`門は1か所`] — A/B の env の綴り（`TAKO_3119_LEGACY`）は製品のコードで 1 か所だけ
//! 6. [`修正前の形を名指せる`] — 注入（quotepath を消す・status の 1 行の引用を外さない・
//!    `--name-only` を素の行で読む関数を足す・git を直に起こす行を足す・綴りを 2 か所に書く）を
//!    1〜5 が file:line で名指す
//!
//! ## 相方
//!
//! 読み方そのもの（8 進・エスケープ・quotepath=off の形・リネームの 2 本のパス・一時リポジトリでの
//! stage / unstage / diff / show / merge の予測 / ファイルツリーの色・A/B で修正前へ戻る）は
//! `crates/tako-core/src/git.rs` の `issue3119_tests` と `git_tree.rs` の単体テスト。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

const GIT: &str = "crates/tako-core/src/git.rs";
const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";

/// パスを読む所と、本体に要る呼び出し（最低の回数）
struct Reader {
    anchor: &'static str,
    via: &'static str,
    min: usize,
    what: &'static str,
}

const READERS: &[Reader] = &[
    Reader {
        anchor: "pub fn unquote_path(",
        via: "parse_c_quoted(",
        min: 1,
        what: "引用を外す 1 実装",
    },
    Reader {
        anchor: "pub(crate) fn parse_status(",
        via: "unquote_path",
        min: 4,
        what: "status の 1 / 2・u・?・! の 4 種の行",
    },
    Reader {
        anchor: "fn parse_diff(",
        via: "diff_header_new_path(",
        min: 1,
        what: "差分の `diff --git` の見出し",
    },
    Reader {
        anchor: "fn diff_header_new_path(",
        via: "quoted_diff_header_new_path(",
        min: 1,
        what: "差分の見出しの新しい側",
    },
    Reader {
        anchor: "fn quoted_diff_header_new_path(",
        via: "parse_c_quoted(",
        min: 2,
        what: "引用つきの差分の見出し（a 側と b 側）",
    },
    Reader {
        anchor: "fn parse_commit_files(",
        via: "unquote_path",
        min: 4,
        what: "コミット詳細の name-status（新・元・その他）と numstat",
    },
    Reader {
        anchor: "fn parse_merge_tree_conflicts(",
        via: "unquote_path",
        min: 1,
        what: "マージ前のコンフリクト予測",
    },
    Reader {
        anchor: "fn parse_name_only(",
        via: "unquote_path",
        min: 1,
        what: "`git diff --name-only`",
    },
];

/// git がパスを出す引数（この字面を git へ渡す関数は読み手を通る）
const PATH_ARGS: &[&str] = &[
    "\"--porcelain=v2\"",
    "\"--name-only\"",
    "\"--name-status\"",
    "\"--numstat\"",
    "\"merge-tree\"",
    "\"-p\"",
    "\"ls-files\"",
    "\"--raw\"",
    "\"diff\"",
];

/// パスを出す引数でも、この相方と並ぶと出力にパスが無い組（`"diff"` + `"--shortstat"` = 行数だけ・
/// `"--name-only"` + `"name-rev"` = ref の名前）
const PATHLESS: &[(&str, &str)] = &[
    ("\"diff\"", "\"--shortstat\""),
    ("\"--name-only\"", "\"name-rev\""),
];

/// パスの読み手（パスを出す git の出力はこのどれかで読む）
const READ_CALLS: &[&str] = &[
    "parse_status(",
    "parse_diff(",
    "parse_commit_files(",
    "parse_merge_tree_conflicts(",
    "parse_name_only(",
];

/// git.rs の外で git を直に起こす所（ファイル, 件数, 出力をパスとして読まない理由）
const DIRECT_GIT: &[(&str, usize, &str)] = &[
    (
        "crates/tako-control/src/config_share/mod.rs",
        1,
        "設定共有のリポジトリの git。出力は空かどうか・ref 名・URL だけを読み、パスとして読まない",
    ),
    (
        "crates/tako-app/src/main.rs",
        3,
        "セルフテスト / visual-test の使い捨てリポジトリの準備（init / add / commit）。出力を読まない",
    ),
];

/// git を直に起こす字面
const DIRECT_FORMS: &[&str] = &["git_bin()", "Command::new(\"git\")"];

const LEGACY_SPELLING: &str = "\"TAKO_3119_LEGACY\"";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

fn original(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める: {e}"))
}

/// 製品のコード（テスト領域とコメントを空白へ潰し、文字列は残した本文。行番号は保たれる）。
/// `injected` で差し替える
fn production(injected: &[(&str, String)]) -> BTreeMap<String, String> {
    production_range::product_sources()
        .into_iter()
        .map(|rel| {
            let src = match injected.iter().find(|(file, _)| *file == rel) {
                Some((_, text)) => text.clone(),
                None => original(&rel),
            };
            let text =
                production_range::code_view::without_comments(&production_range::scan(&src).text);
            (rel, text)
        })
        .collect()
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// `open` の `{` に対応する `}` の次の位置（コードの眺めで数える）
fn matching(code: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, &b) in code.iter().enumerate().skip(open) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    code.len()
}

/// 関数の一覧（名前, 頭の位置, 本体の開き, 本体の閉じの次）。本体の無い宣言は飛ばす
fn functions(code: &str) -> Vec<(String, usize, usize, usize)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    for (at, _) in code.match_indices("fn ") {
        if at > 0 && !bytes[at - 1].is_ascii_whitespace() {
            continue;
        }
        let name: String = code[at + 3..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        let after = at + 3 + name.len();
        let (Some(brace), semi) = (
            code[after..].find('{').map(|o| after + o),
            code[after..].find(';').map(|o| after + o),
        ) else {
            continue;
        };
        if semi.is_some_and(|s| s < brace) {
            continue;
        }
        out.push((name, at, brace, matching(bytes, brace)));
    }
    out
}

/// `anchor` の本体（原文の範囲）。ちょうど 1 か所でなければ名指しの文
fn body_of<'a>(text: &'a str, code: &str, anchor: &str) -> Result<(usize, &'a str), String> {
    let hits: Vec<usize> = text.match_indices(anchor).map(|(i, _)| i).collect();
    let at = match hits.as_slice() {
        [at] => *at,
        [] => {
            return Err(format!(
                "{GIT}:1 に `{anchor}` が無い（改名したなら番犬も追うこと）"
            ))
        }
        many => {
            return Err(format!(
                "{GIT}:{} `{anchor}` が {} か所ある",
                line_of(text, many[0]),
                many.len()
            ))
        }
    };
    let Some(open) = code[at..].find('{').map(|o| at + o) else {
        return Err(format!(
            "{GIT}:{} `{anchor}` の本体が無い",
            line_of(text, at)
        ));
    };
    Ok((at, &text[open..matching(code.as_bytes(), open)]))
}

/// 1. `git_command` が quotepath を切る
fn quotepath_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let text = &texts[GIT];
    let code = production_range::code_view::code_view(text);
    match body_of(text, &code, "fn git_command(repo: &Path) -> Command {") {
        Ok((_, body)) if body.contains("\"core.quotepath=off\"") => Vec::new(),
        Ok((at, _)) => vec![format!(
            "{GIT}:{} `git_command` が `-c core.quotepath=off` を前置していない。git の既定では日本語の\
             パスが 8 進の引用（`\"\\346…\"`）で出て、人が読む出力（reset / pull の結果）も読めなくなる（#3119）",
            line_of(text, at)
        )],
        Err(problem) => vec![problem],
    }
}

/// 2. 読み手が引用を外す
fn reader_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let text = &texts[GIT];
    let code = production_range::code_view::code_view(text);
    let mut out = Vec::new();
    for reader in READERS {
        match body_of(text, &code, reader.anchor) {
            Ok((at, body)) => {
                let count = body.matches(reader.via).count();
                if count < reader.min {
                    out.push(format!(
                        "{GIT}:{} {}（`{}`）が `{}` を {count} 回しか通らない（要 {} 回）。引用つきのパス\
                         （`\"\\346…\"` / `\"tab\\tx\"`）をそのまま使う形へ戻ると、日本語名のファイルが\
                         ステージできず・色が付かず・差分の名前が空になる（#3119）",
                        line_of(text, at),
                        reader.what,
                        reader.anchor,
                        reader.via,
                        reader.min
                    ));
                }
            }
            Err(problem) => out.push(problem),
        }
    }
    out
}

/// 3. パスを出す git の呼び出しは読み手を通る
fn call_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let text = &texts[GIT];
    let code = production_range::code_view::code_view(text);
    let mut out = Vec::new();
    for (name, at, open, end) in functions(&code) {
        if READERS
            .iter()
            .any(|r| r.anchor.contains(&format!("fn {name}(")))
        {
            continue;
        }
        let body = &text[open..end];
        let emits = PATH_ARGS.iter().any(|arg| {
            body.contains(arg)
                && !PATHLESS
                    .iter()
                    .any(|(a, partner)| a == arg && body.contains(partner))
        });
        if emits && !READ_CALLS.iter().any(|call| body.contains(call)) {
            out.push(format!(
                "{GIT}:{} `fn {name}` はパスを出す git の引数（{}）を渡すのに、パスの読み手（`{}`）を\
                 通らない。引用つきのパスを素のまま使う形になる（#3119）",
                line_of(text, at),
                PATH_ARGS
                    .iter()
                    .filter(|arg| body.contains(*arg))
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" / "),
                READ_CALLS.join("` / `")
            ));
        }
    }
    out
}

/// 4. git.rs の外で git を直に起こす所
fn direct_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (rel, text) in texts {
        if rel == GIT {
            continue;
        }
        let mut hits: Vec<usize> = DIRECT_FORMS
            .iter()
            .flat_map(|form| text.match_indices(form).map(|(i, _)| i))
            .collect();
        hits.sort_unstable();
        if hits.is_empty() {
            continue;
        }
        let expected = DIRECT_GIT
            .iter()
            .find(|(file, _, _)| *file == rel)
            .map(|(_, n, _)| *n);
        if expected != Some(hits.len()) {
            let lines: Vec<String> = hits
                .iter()
                .map(|&i| format!("{rel}:{}", line_of(text, i)))
                .collect();
            out.push(format!(
                "{} git.rs の外で git を直に起こす所が {} か所（台帳は {} か所）。git の出力のパスを読むなら \
                 `tako_core::git` の読み手（`git_command` + `unquote_path`）を通すこと。出力をパスとして\
                 読まないなら、その理由と件数を番犬の `DIRECT_GIT` へ書く（#3119）",
                lines.join(" / "),
                hits.len(),
                expected.unwrap_or(0)
            ));
        }
        if let Some((file, _, _)) = DIRECT_GIT.iter().find(|(file, _, _)| *file == rel) {
            seen.insert(file, (hits.len(), hits[0]));
        }
    }
    for (file, n, _) in DIRECT_GIT {
        if !seen.contains_key(file) {
            out.push(format!(
                "{file}:1 台帳では git を直に起こす所が {n} か所あるはずが 0 か所（消したなら台帳も消す）"
            ));
        }
    }
    out
}

/// 5. 門の綴りは 1 か所
fn gate_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let hits: Vec<String> = texts
        .iter()
        .flat_map(|(rel, text)| {
            text.match_indices(LEGACY_SPELLING)
                .map(move |(i, _)| format!("{rel}:{}", line_of(text, i)))
        })
        .collect();
    if hits.len() == 1 {
        Vec::new()
    } else {
        vec![format!(
            "{} A/B の env の綴り {LEGACY_SPELLING} は製品のコードで 1 か所だけ（{} か所ある）。門は \
             `issue3119_legacy` の 1 か所で、検証プロセスの外では env を読まない（#3119）",
            if hits.is_empty() {
                format!("{GIT}:1")
            } else {
                hits.join(" / ")
            },
            hits.len()
        )]
    }
}

fn all_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = quotepath_problems(texts);
    out.extend(reader_problems(texts));
    out.extend(call_problems(texts));
    out.extend(direct_problems(texts));
    out.extend(gate_problems(texts));
    out
}

#[test]
fn git_commandはquotepathを切る() {
    let problems = quotepath_problems(&production(&[]));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn パスを読む所は引用を外す() {
    let problems = reader_problems(&production(&[]));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn パスを出すgitの呼び出しは読み手を通る() {
    let texts = production(&[]);
    let problems = call_problems(&texts);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // 走査が空振りしていない（パスを出す引数を渡す関数を実際に見ている）
    let code = production_range::code_view::code_view(&texts[GIT]);
    let emitting: Vec<String> = functions(&code)
        .into_iter()
        .filter(|(_, _, open, end)| {
            let body = &texts[GIT][*open..*end];
            PATH_ARGS.iter().any(|arg| body.contains(arg))
        })
        .map(|(name, ..)| name)
        .collect();
    for name in [
        "status",
        "status_tree",
        "diff",
        "show_commit_typed",
        "checkout_preview_typed",
    ] {
        assert!(
            emitting.iter().any(|n| n == name),
            "`fn {name}` がパスを出す関数として見えていない: {emitting:?}"
        );
    }
}

#[test]
fn gitを直に起こす所は台帳どおり() {
    let problems = direct_problems(&production(&[]));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn 門は1か所() {
    let problems = gate_problems(&production(&[]));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// 注入した 1 件を、期待する file:line と語で名指すこと
fn assert_named(injected: &[(&str, String)], needle_file_line: &str, word: &str) {
    let problems = all_problems(&production(injected));
    assert!(
        problems
            .iter()
            .any(|p| p.contains(needle_file_line) && p.contains(word)),
        "注入を `{needle_file_line}`（{word}）で名指していない:\n{}",
        problems.join("\n")
    );
}

/// 原文の `from` を `to` へ 1 か所だけ置き換え、置き換えた行の `file:line` を返す
fn inject(rel: &'static str, from: &str, to: &str) -> ((&'static str, String), String) {
    let src = original(rel);
    let at = src
        .find(from)
        .unwrap_or_else(|| panic!("{rel} に注入の元 `{from}` が無い（番犬の注入を追うこと）"));
    let line = line_of(&src, at);
    ((rel, src.replacen(from, to, 1)), format!("{rel}:{line}"))
}

#[test]
fn 修正前の形を名指せる() {
    // a. quotepath を消す（修正前の git_command）
    let (file, _) = inject(GIT, "cmd.args([\"-c\", \"core.quotepath=off\"]);", "");
    let src = &file.1;
    let line = line_of(src, src.find("fn git_command(").expect("git_command"));
    assert_named(&[file], &format!("{GIT}:{line}"), "core.quotepath=off");

    // b. status の `?` の行の引用を外さない（修正前の `rest.to_string()`）
    let (file, _) = inject(
        GIT,
        "let path = unquote_path(rest);",
        "let path = rest.to_string();",
    );
    let src = &file.1;
    let line = line_of(
        src,
        src.find("pub(crate) fn parse_status(")
            .expect("parse_status"),
    );
    assert_named(&[file], &format!("{GIT}:{line}"), "4 種の行");

    // c. `--name-only` を素の行で読む関数を足す（修正前の checkout_preview の形）
    let marker = "/// `git diff --name-only` の出力（1 行 1 パス）を読む";
    let (file, at) = inject(
        GIT,
        marker,
        &format!(
            "fn injected_changed(repo: &Path) -> Vec<String> {{\n    run_git(repo, &[\"diff\", \"--name-only\", \"HEAD\"])\n        .unwrap_or_default()\n        .lines()\n        .map(|l| l.trim().to_string())\n        .collect()\n}}\n\n{marker}"
        ),
    );
    assert_named(&[file], &at, "fn injected_changed");

    // d. git.rs の外（dispatch.rs）に git を直に起こす行を足す
    let mut src = original(DISPATCH);
    src.push_str(
        "\nfn injected_git() -> std::process::Command {\n    std::process::Command::new(tako_core::git::git_bin())\n}\n",
    );
    let line = line_of(&src, src.rfind("git_bin()").expect("注入した行"));
    assert_named(
        &[(DISPATCH, src)],
        &format!("{DISPATCH}:{line}"),
        "DIRECT_GIT",
    );

    // e. 綴りを 2 か所に書く
    let mut src = original(DISPATCH);
    src.push_str("\nconst INJECTED_3119: &str = \"TAKO_3119_LEGACY\";\n");
    let line = line_of(
        &src,
        src.rfind("\"TAKO_3119_LEGACY\"").expect("注入した綴り"),
    );
    assert_named(
        &[(DISPATCH, src)],
        &format!("{DISPATCH}:{line}"),
        "1 か所だけ",
    );
}
