//! **#3139 の番犬**: git を起こす口が、出力の形を変える利用者の設定の固定を外す形へ戻らないようにする。
//!
//! ## 何が起きていたのか
//!
//! tako は git の出力を「git の既定の形」と決めて読む（差分の見出しの `a/` `b/`・無色・1 行 1 ブランチ・
//! `log --format` の行だけ・UTF-8）。#3119 で固定したのは `core.quotepath` だけで、利用者の
//! `~/.gitconfig` の `diff.noprefix` / `diff.mnemonicPrefix` / `diff.srcPrefix`・`dstPrefix` は差分の
//! 名前を空にし、`color.ui` / `color.diff=always` と `diff.external` は差分を 0 ファイルにし、
//! `column.ui=always` はブランチを 1 本に潰し、`log.showSignature` は `tako git show` の hash に署名の
//! 検証結果を混ぜ、`i18n.logOutputEncoding` は件名を化けさせていた（砂場で実測）。#3139 で
//! `git_command` が固定の `-c`（`PINNED_OUTPUT_CONFIG`）を前置し、`git diff` には起動の口
//! `git_invocation` が `--no-ext-diff` を付ける（`-c diff.external=` では消せない）ようにした。
//!
//! ## ここで止めるもの
//!
//! 1. [`固定の設定がそろっている`] — `PINNED_OUTPUT_CONFIG` に [`REQUIRED_PINS`] の 1 本ずつがあり、
//!    `git_command` の本体がそれを `-c` で付ける
//! 2. [`diffは外部diffを起こさない`] — `pin_subcommand` が `"--no-ext-diff"` を付け、`EXT_DIFF_SUBCOMMAND`
//!    が `"diff"`、`git_invocation` が `git_command(` と `pin_subcommand(` を通す
//! 3. [`git_rsのgitの起動は口を通る`] — `git.rs` の製品のコードで `git_command(` を呼ぶのは
//!    `git_invocation` だけ・`Command::new(git_bin())` は `git_command` だけ（口を迂回すると
//!    `--no-ext-diff` が付かない。迂回した関数を名指す）
//! 4. [`門は1か所`] — A/B の env の綴り（`TAKO_3139_LEGACY`）は製品のコードで 1 か所だけ
//! 5. [`修正前の形を名指せる`] — 注入（固定を 1 本消す・`git_command` の付け足しを消す・
//!    `--no-ext-diff` を消す・`bounded_git` が `git_command` を直に呼ぶ・`Command::new(git_bin())` を
//!    足す・綴りを 2 か所に書く）を 1〜4 が file:line で名指す
//!
//! git.rs の外で git を直に起こす所（設定共有・セルフテストの準備）は #3119 の番犬の台帳
//! （`DIRECT_GIT`）が件数と「出力をパスとして読まない」理由で押さえている。どちらも差分・ログ・
//! ブランチの形を読まない（空かどうか・ref 名・URL だけ）ので、この固定の範囲外。
//!
//! ## 相方
//!
//! 固定の効き目そのもの（利用者のグローバルな設定 = `GIT_CONFIG_GLOBAL` の一時のファイルで
//! 設定ごとに、修正後は既定と同じに読み、修正前の腕 `TAKO_3139_LEGACY=1` は読み違える）は
//! `crates/tako-core/src/git.rs` の `issue3139_tests`。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

const GIT: &str = "crates/tako-core/src/git.rs";
const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";

/// 固定しなければならない `-c`（鍵=値, 利用者の値で何が起きるか）。値は git の既定
const REQUIRED_PINS: &[(&str, &str)] = &[
    (
        "diff.noprefix=false",
        "`diff --git f f` になり差分の名前が空になる",
    ),
    (
        "diff.mnemonicPrefix=false",
        "作業ツリーは `i/` `w/`・`--cached` は `c/` `i/` になり差分の名前が空になる",
    ),
    (
        "diff.srcPrefix=a/",
        "任意の接頭辞になり差分の名前が空になる（noprefix の固定では戻らない）",
    ),
    (
        "diff.dstPrefix=b/",
        "任意の接頭辞になり差分の名前が空になる（noprefix の固定では戻らない）",
    ),
    (
        "color.ui=never",
        "差分・merge の結果文・push の拒否文（`remote: error`）に ESC が載る",
    ),
    (
        "color.diff=never",
        "`color.diff=always` は `color.ui=never` より強く、差分が 0 ファイルになる",
    ),
    (
        "column.ui=never",
        "`git branch --format` の行が段組みで 1 行に詰まりブランチが 1 本になる",
    ),
    (
        "log.showSignature=false",
        "署名の検証結果の行が `log --format` の頭に入り `tako git show` の hash へ混ざる",
    ),
    (
        "i18n.logOutputEncoding=UTF-8",
        "件名・作者名が指定の文字コードで出て U+FFFD に化ける",
    ),
];

const LEGACY_SPELLING: &str = "\"TAKO_3139_LEGACY\"";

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

/// `const NAME: … = <値><end>` の値の範囲（原文）。`end` は配列なら `];`・1 つの値なら `;`。
/// ちょうど 1 か所でなければ名指しの文
fn const_value<'a>(text: &'a str, decl: &str, end: &str) -> Result<(usize, &'a str), String> {
    let hits: Vec<usize> = text.match_indices(decl).map(|(i, _)| i).collect();
    let [at] = hits.as_slice() else {
        return Err(format!(
            "{GIT}:{} `{decl}` が {} か所（ちょうど 1 か所のはず。改名したなら番犬も追うこと）",
            hits.first().map_or(1, |&i| line_of(text, i)),
            hits.len()
        ));
    };
    let Some(end) = text[*at..].find(end) else {
        return Err(format!(
            "{GIT}:{} `{decl}` の終わりが無い",
            line_of(text, *at)
        ));
    };
    Ok((*at, &text[*at..*at + end]))
}

/// 1. 固定の `-c` がそろい、`git_command` が付ける
fn pin_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let text = &texts[GIT];
    let code = production_range::code_view::code_view(text);
    let mut out = Vec::new();
    match const_value(text, "const PINNED_OUTPUT_CONFIG: &[&str] = &[", "];") {
        Ok((at, value)) => {
            for (pin, why) in REQUIRED_PINS {
                if !value.contains(&format!("\"{pin}\"")) {
                    out.push(format!(
                        "{GIT}:{} `PINNED_OUTPUT_CONFIG` に `\"{pin}\"` が無い。利用者の設定がそのまま効き、\
                         {why}（#3139）",
                        line_of(text, at)
                    ));
                }
            }
        }
        Err(problem) => out.push(problem),
    }
    match body_of(text, &code, "fn git_command(repo: &Path) -> Command {") {
        Ok((_, body)) if body.contains("PINNED_OUTPUT_CONFIG") && body.contains("\"-c\"") => {}
        Ok((at, _)) => out.push(format!(
            "{GIT}:{} `git_command` が `PINNED_OUTPUT_CONFIG` を `-c` で付けていない。差分の名前が空・\
             差分が 0 ファイル・ブランチが 1 本・show の hash に署名の行、の形へ戻る（#3139）",
            line_of(text, at)
        )),
        Err(problem) => out.push(problem),
    }
    out
}

/// 2. `git diff` は外部 diff を起こさない
fn ext_diff_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let text = &texts[GIT];
    let code = production_range::code_view::code_view(text);
    let mut out = Vec::new();
    match const_value(text, "const EXT_DIFF_SUBCOMMAND: &str =", ";") {
        Ok((_, value)) if value.contains("\"diff\"") => {}
        Ok((at, _)) => out.push(format!(
            "{GIT}:{} `EXT_DIFF_SUBCOMMAND` が `\"diff\"` でない。`git diff` が利用者の `diff.external` を\
             起こし、差分が 0 ファイルになる（#3139）",
            line_of(text, at)
        )),
        Err(problem) => out.push(problem),
    }
    match body_of(text, &code, "fn pin_subcommand<") {
        Ok((_, body))
            if body.contains("\"--no-ext-diff\"") && body.contains("EXT_DIFF_SUBCOMMAND") => {}
        Ok((at, _)) => out.push(format!(
            "{GIT}:{} `pin_subcommand` が `git diff` に `--no-ext-diff` を付けていない。利用者の \
             `diff.external` がパッチ全体を外部コマンドの出力に置き換え、差分が 0 ファイルになる\
             （`-c diff.external=` では消せない。#3139）",
            line_of(text, at)
        )),
        Err(problem) => out.push(problem),
    }
    match body_of(
        text,
        &code,
        "fn git_invocation(repo: &Path, args: &[&str]) -> Command {",
    ) {
        Ok((_, body)) if body.contains("git_command(") && body.contains("pin_subcommand(") => {}
        Ok((at, _)) => out.push(format!(
            "{GIT}:{} `git_invocation` が `git_command(` と `pin_subcommand(` の両方を通していない\
             （固定の `-c` か `--no-ext-diff` が抜ける。#3139）",
            line_of(text, at)
        )),
        Err(problem) => out.push(problem),
    }
    out
}

/// 3. git.rs の git の起動は口を通る
fn bypass_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let text = &texts[GIT];
    let code = production_range::code_view::code_view(text);
    let fns = functions(&code);
    let enclosing = |at: usize| -> Option<&str> {
        fns.iter()
            .filter(|(_, start, _, end)| *start <= at && at < *end)
            .min_by_key(|(_, start, _, end)| end - start)
            .map(|(name, ..)| name.as_str())
    };
    let mut out = Vec::new();
    for (form, allowed, what) in [
        (
            "git_command(",
            "git_invocation",
            "`git_command(` を直に呼ぶ（`git_invocation` を迂回すると `git diff` に `--no-ext-diff` が付かない）",
        ),
        (
            "Command::new(git_bin())",
            "git_command",
            "git を直に起こす（固定の `-c` も `--no-ext-diff` も付かない）",
        ),
    ] {
        for (at, _) in text.match_indices(form) {
            // 定義そのもの（`fn git_command(`）は呼び出しではない
            if text[..at].ends_with("fn ") {
                continue;
            }
            let owner = enclosing(at);
            if owner != Some(allowed) {
                out.push(format!(
                    "{GIT}:{} `fn {}` が {what}。git.rs の git の起動は `git_invocation` を通すこと（#3139）",
                    line_of(text, at),
                    owner.unwrap_or("（関数の外）")
                ));
            }
        }
    }
    out
}

/// 4. 門の綴りは 1 か所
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
             `issue3139_legacy` の 1 か所で、検証プロセスの外では env を読まない（#3139）",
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
    let mut out = pin_problems(texts);
    out.extend(ext_diff_problems(texts));
    out.extend(bypass_problems(texts));
    out.extend(gate_problems(texts));
    out
}

#[test]
fn 固定の設定がそろっている() {
    let problems = pin_problems(&production(&[]));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn diffは外部diffを起こさない() {
    let problems = ext_diff_problems(&production(&[]));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn git_rsのgitの起動は口を通る() {
    let texts = production(&[]);
    let problems = bypass_problems(&texts);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // 走査が空振りしていない: 製品の起動 3 か所（run_git_raw_typed / repo_root / bounded_git）が口を通る
    let text = &texts[GIT];
    let code = production_range::code_view::code_view(text);
    let callers: Vec<String> = functions(&code)
        .into_iter()
        .filter(|(name, _, open, end)| {
            name != "git_invocation" && text[*open..*end].contains("git_invocation(")
        })
        .map(|(name, ..)| name)
        .collect();
    for name in ["run_git_raw_typed", "repo_root", "bounded_git"] {
        assert!(
            callers.iter().any(|n| n == name),
            "`fn {name}` が `git_invocation` の呼び手として見えていない: {callers:?}"
        );
    }
}

#[test]
fn 門は1か所() {
    let problems = gate_problems(&production(&[]));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// 注入した 1 件を、期待する file:line と語で名指すこと
fn assert_named(injected: &[(&str, String)], needle_file_line: &str, word: &str) {
    let problems = all_problems(&production(injected));
    let Some(hit) = problems
        .iter()
        .find(|p| p.contains(needle_file_line) && p.contains(word))
    else {
        panic!(
            "注入を `{needle_file_line}`（{word}）で名指していない:\n{}",
            problems.join("\n")
        );
    };
    // 注入の証拠（`--nocapture` で読む）
    eprintln!("注入 → {hit}");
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

fn line_in(src: &str, needle: &str) -> usize {
    line_of(
        src,
        src.find(needle)
            .unwrap_or_else(|| panic!("`{needle}` が無い")),
    )
}

#[test]
fn 修正前の形を名指せる() {
    // a. 固定を 1 本ずつ消す（どの 1 本も名指す）
    for (pin, _) in REQUIRED_PINS {
        let (file, _) = inject(GIT, &format!("    \"{pin}\",\n"), "");
        let line = line_in(&file.1, "const PINNED_OUTPUT_CONFIG");
        assert_named(&[file], &format!("{GIT}:{line}"), pin);
    }

    // b. git_command が固定を付けない（修正前の git_command）
    let (file, _) = inject(
        GIT,
        "for pin in PINNED_OUTPUT_CONFIG {\n            cmd.args([\"-c\", pin]);\n        }",
        "",
    );
    let line = line_in(&file.1, "fn git_command(");
    assert_named(&[file], &format!("{GIT}:{line}"), "PINNED_OUTPUT_CONFIG");

    // c. `--no-ext-diff` を消す（修正前 = 利用者の diff.external を起こす）
    let (file, _) = inject(GIT, "pinned.push(\"--no-ext-diff\");", "");
    let line = line_in(&file.1, "fn pin_subcommand<");
    assert_named(&[file], &format!("{GIT}:{line}"), "--no-ext-diff");

    // d. bounded_git が口を迂回して git_command を直に呼ぶ（修正前の形）
    let (file, at) = inject(
        GIT,
        "let mut cmd = git_invocation(dir, args);",
        "let mut cmd = git_command(dir);\n    cmd.args(args);",
    );
    assert_named(&[file], &at, "fn bounded_git");

    // e. git.rs に git を直に起こす関数を足す
    let marker = "/// `git diff --name-only` の出力（1 行 1 パス）を読む";
    let (file, at) = inject(
        GIT,
        marker,
        &format!(
            "fn injected_raw(repo: &Path) -> Command {{\n    let mut cmd = Command::new(git_bin());\n    cmd.current_dir(repo);\n    cmd\n}}\n\n{marker}"
        ),
    );
    let at_line: usize = at
        .rsplit(':')
        .next()
        .and_then(|n| n.parse().ok())
        .expect("行");
    assert_named(
        &[file],
        &format!("{GIT}:{}", at_line + 1),
        "fn injected_raw",
    );

    // g. 口がサブコマンドの固定を通さない（`--no-ext-diff` が全部の呼び手から抜ける）
    let (file, _) = inject(GIT, "cmd.args(pin_subcommand(args));", "cmd.args(args);");
    let line = line_in(&file.1, "fn git_invocation(");
    assert_named(&[file], &format!("{GIT}:{line}"), "pin_subcommand(");

    // f. 綴りを 2 か所に書く
    let mut src = original(DISPATCH);
    src.push_str("\nconst INJECTED_3139: &str = \"TAKO_3139_LEGACY\";\n");
    let line = line_of(
        &src,
        src.rfind("\"TAKO_3139_LEGACY\"").expect("注入した綴り"),
    );
    assert_named(
        &[(DISPATCH, src)],
        &format!("{DISPATCH}:{line}"),
        "1 か所だけ",
    );
}
