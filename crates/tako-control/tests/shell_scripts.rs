//! シェルスクリプトの静的検査（番犬）
//!
//! `bash -n` では見つからず、その行が実行されるまで潜伏する種類の欠陥を
//! **CI で落とす**ための検査。`.agent/conventions.md` の
//! 「シェルスクリプトで日本語を出すときの変数展開（Issue #837）」と
//! 「シェルスクリプトは macOS 同梱の bash 3.2 で通す（Issue #1499 / #1518）」に
//! 書いてある規約の機械化（同じ節の「`set -e` と EXIT trap を併用するなら番人を通す」= #1864 と
//! 「`"$( … )"` の中のダブルクォートに `{…,…}` を置かない」= #1924・
//! 「pipefail の下で早く抜ける読み手（`grep -q` / `head`）へパイプしない」= #1633 / #2272・
//! 「`set -e` の下に待たずに走らせる子を置かない」= #2690 も）と
//! 「変数を使う rm は空で止める（Issue #2306）」と「検証スクリプトの器はソケットファイルまで消す（Issue #2399）」。

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

/// 走査対象の .sh を集める（リポジトリ全体を再帰）
///
/// `scripts/` 以外にも `.sh` は居る（`distribution/build-pkg.sh`）ので置き場では絞らない。
/// 生成物・依存物だけディレクトリ名で外す（中身はリポジトリの規約の対象外）。
fn shell_scripts() -> Vec<PathBuf> {
    const SKIP_DIRS: &[&str] = &["target", ".git", "node_modules", "dist", ".wrangler"];
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let skip = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| SKIP_DIRS.contains(&n));
                if !skip {
                    walk(&path, out);
                }
            } else if path.extension().is_some_and(|e| e == "sh") {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&repo_root(), &mut out);
    out.sort();
    assert!(!out.is_empty(), "リポジトリに .sh が 1 つも見つからない");
    out
}

/// リポジトリルートからの相対パスで file:line を作る
fn located(path: &Path, line_no: usize) -> String {
    let rel = path
        .strip_prefix(repo_root())
        .unwrap_or(path)
        .display()
        .to_string();
    format!("{rel}:{line_no}")
}

/// `$var` の直後に非 ASCII が続く箇所を探す（`${var}` は対象外）。
///
/// UTF-8 ロケールの bash は全角 `（` などのバイトを**変数名の一部として取り込む**ので、
/// `$var（` は `var\xef…` という名前の参照になり `set -u` の下で即死する。
/// `bash -n` では検出できず、日本語を出すその行が実行されるまで潜伏する
/// （`build-app.sh` の「不明な引数」案内は #837 まで壊れたままだった）。
fn unbraced_before_multibyte(line: &str) -> bool {
    let bytes: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != '$' {
            i += 1;
            continue;
        }
        // `${...}` / `$(...)` は対象外。素の名前だけを見る。
        // **先頭が英字か `_` のときだけ**が対象: `$1（` のような位置パラメータは
        // 1 文字で確定するので全角を取り込まない（bash が数字を 1 桁しか読まない）
        let mut j = i + 1;
        let starts_name = bytes
            .get(j)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == '_');
        if starts_name {
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == '_') {
                j += 1;
            }
            if j < bytes.len() && !bytes[j].is_ascii() {
                return true;
            }
        }
        i = j.max(i + 1);
    }
    false
}

#[test]
fn 日本語の直前の変数展開は波括弧で括られている() {
    let mut violations: Vec<String> = Vec::new();
    for path in shell_scripts() {
        let src = std::fs::read_to_string(&path).expect("読める .sh");
        for (i, line) in src.lines().enumerate() {
            // 行コメントは展開されないので対象外（規約の説明文そのものが引っかかる）
            if line.trim_start().starts_with('#') {
                continue;
            }
            if unbraced_before_multibyte(line) {
                violations.push(format!("{}: {}", located(&path, i + 1), line.trim()));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "変数の直後に全角文字が続いている（bash が変数名へ取り込み set -u で落ちる。\n\
         `${{var}}` で括ること。.agent/conventions.md の Issue #837 節を参照）:\n{}",
        violations.join("\n")
    );
}

/// 検査そのものの検出力。実際に踏んだ形（`$tag）`）を見逃さないこと
#[test]
fn 検査は実際に踏んだ形を検出する() {
    // #965 の実装中に踏んだ行そのもの（`$tag）` で `tag\xef\xbc\x89` を参照して即死した）
    assert!(unbraced_before_multibyte(
        r#"  echo "警告: 片肺リリース（$tag）— 配布物が無い OS: x" >&2"#
    ));
    assert!(unbraced_before_multibyte(
        r#"echo "        $registered（$note）""#
    ));
    // 波括弧で括ってあれば問題なし
    assert!(!unbraced_before_multibyte(
        r#"  echo "警告: 片肺リリース（${tag}）— 配布物が無い OS: x" >&2"#
    ));
    assert!(!unbraced_before_multibyte(
        r#"echo "        ${registered}（${note}）""#
    ));
    // ASCII が続くだけなら境界は曖昧にならない
    assert!(!unbraced_before_multibyte(r#"echo "tag=$tag ok""#));
    // コマンド置換・数値引数は名前を取り込まない
    assert!(!unbraced_before_multibyte(r#"echo "$(date)（now）""#));
    assert!(!unbraced_before_multibyte(r#"echo "${1}（引数）""#));
    // 位置パラメータは 1 桁で確定するので全角を取り込まない（誤検出しないこと）
    assert!(!unbraced_before_multibyte(
        r#"echo "不明な引数: $1（--publish）" >&2"#
    ));
}

// ---------------------------------------------------------------------------
// bash 3.2 の空配列展開（Issue #1499 → #1518）
// ---------------------------------------------------------------------------

/// 監査済みの例外宣言。違反行そのものか**直前の行**に
/// `# tako:bash32-ok <理由>` があれば見逃す。
///
/// **理由の無い宣言は無効**（黙って口をふさげる印にはしない）。
fn audited_exception(line: &str) -> bool {
    line.split("tako:bash32-ok")
        .nth(1)
        .is_some_and(|reason| !reason.trim().is_empty())
}

/// `set -u`（`set -euo pipefail` や `set -o nounset` を含む）を宣言しているか。
///
/// **宣言していないライブラリも対象にする**（`scripts/lib/*.sh` は `set -u` を
/// 宣言した側から source されるので同じ条件で動く）。この関数は診断メッセージで
/// 「自前で宣言しているか / 呼ばれて継ぐか」を言い分けるためだけに使う。
fn declares_set_u(src: &str) -> bool {
    src.lines().any(|line| {
        let t = line.trim_start();
        let Some(rest) = t.strip_prefix("set ") else {
            return false;
        };
        let rest = rest.trim_start();
        if let Some(opts) = rest.strip_prefix('-') {
            if !opts.starts_with('o') {
                let flags = opts.split_whitespace().next().unwrap_or("");
                return flags.contains('u');
            }
        }
        rest.strip_prefix("-o ")
            .is_some_and(|w| w.trim_start().starts_with("nounset"))
    })
}

/// bash 3.2 の `set -u` で落ちる**素の配列展開**を列挙する（見つけた綴りを返す）。
///
/// 実測（`/bin/bash` 3.2.57・空配列・`set -u`）で落ちるのは**演算子の無い**
/// `${a[@]}` / `${a[*]}` だけ:
///
/// | 書き方 | 空配列のとき |
/// |---|---|
/// | `"${a[@]}"` / `"${a[*]}"` | **`a[@]: unbound variable` で即死** |
/// | `${a[@]+"${a[@]}"}` | 何も渡さない（= 望みの挙動） |
/// | `${#a[@]}`（長さ）/ `${!a[@]}`（添字） | 通る |
/// | 演算子つき（`:-` `:+` `:1` `#pat` `/pat/rep`） | 通る |
///
/// だから検査も「演算子の無い展開」1 点に絞る（過大にも過小にも申告しない）。
/// 防御済みの `${a[@]+…}` は**中身ごと飛ばす**ので、慣用句の内側にある
/// `"${a[@]}"` を二重に数えない。
fn bare_array_expansions(line: &str) -> Vec<String> {
    // 名前・記号はすべて ASCII なので、バイト走査で多バイト文字を誤って拾うことはない
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        if !(b[i] == b'$' && b.get(i + 1) == Some(&b'{')) {
            i += 1;
            continue;
        }
        // 名前の先頭は英字か `_`。`${#a[@]}`（長さ）と `${!a[@]}`（添字）はここで外れる
        let mut j = i + 2;
        if !b
            .get(j)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        {
            i += 1;
            continue;
        }
        while b
            .get(j)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
        {
            j += 1;
        }
        // 添字が `[@]` / `[*]` のときだけが対象（`${a[0]}` は「空配列」とは別の話）
        let sigil = match (b.get(j), b.get(j + 1), b.get(j + 2)) {
            (Some(b'['), Some(s @ (b'@' | b'*')), Some(b']')) => *s as char,
            _ => {
                i += 1;
                continue;
            }
        };
        let name = &line[i + 2..j];
        let after = j + 3;
        if b.get(after) == Some(&b'}') {
            out.push(format!("${{{name}[{sigil}]}}"));
            i = after + 1;
        } else {
            // 演算子つき = 防御済み。`}` の対応を取って中身ごと飛ばす
            let mut depth = 1usize;
            let mut k = after;
            while k < b.len() && depth > 0 {
                match b[k] {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                k += 1;
            }
            i = k;
        }
    }
    out
}

/// ヒアドキュメントの 1 本。`expanded` が false ならその本文は囲む側で展開されない
#[derive(Clone, Debug, PartialEq, Eq)]
struct Heredoc {
    delimiter: String,
    expanded: bool,
    strip_tabs: bool,
}

/// この行が開くヒアドキュメントを、bash が処理する順に返す。
///
/// **クォートされた語（`<<'X'` / `<<"X"` / `<<\X`）の本文は囲む側で 1 文字も
/// 展開されない**ので、そこに `"${a[@]}"` が在っても囲む側の `set -u` では落ちない
/// （いまリポジトリに在る 3 箇所は `scripts/promo/lib.sh` が書き出すデモ用スクリプトの
/// 本文で、書き出された側は `set -u` を宣言していない）。素の `<<X` は展開されるので
/// 本文も検査する。
fn heredocs_opened(line: &str) -> Vec<Heredoc> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 1 < b.len() {
        if !(b[i] == b'<' && b[i + 1] == b'<') {
            i += 1;
            continue;
        }
        // `<<<` はヒアストリング（ヒアドキュメントではない）
        if b.get(i + 2) == Some(&b'<') {
            i += 3;
            continue;
        }
        let mut j = i + 2;
        let strip_tabs = b.get(j) == Some(&b'-');
        if strip_tabs {
            j += 1;
        }
        while b.get(j) == Some(&b' ') || b.get(j) == Some(&b'\t') {
            j += 1;
        }
        let (quote, expanded) = match b.get(j) {
            Some(b'\'') => (Some(b'\''), false),
            Some(b'"') => (Some(b'"'), false),
            Some(b'\\') => (None, false),
            _ => (None, true),
        };
        if quote.is_some() || !expanded {
            j += 1; // 開きクォート、または `\`
        }
        let start = j;
        while b
            .get(j)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
        {
            j += 1;
        }
        if j == start {
            i += 2;
            continue;
        }
        out.push(Heredoc {
            delimiter: line[start..j].to_string(),
            expanded,
            strip_tabs,
        });
        i = if quote.is_some() { j + 1 } else { j };
    }
    out
}

#[test]
fn 空配列の展開はbash32の慣用句で守られている() {
    let mut violations: Vec<String> = Vec::new();
    for path in shell_scripts() {
        let src = std::fs::read_to_string(&path).expect("読める .sh");
        let own_set_u = declares_set_u(&src);
        let lines: Vec<&str> = src.lines().collect();
        // ヒアドキュメントの本文は「囲む側が展開するか」で扱いを変える
        let mut active: Option<Heredoc> = None;
        let mut queued: Vec<Heredoc> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            if let Some(hd) = active.clone() {
                let probe = if hd.strip_tabs {
                    line.trim_start_matches('\t')
                } else {
                    line
                };
                if probe == hd.delimiter {
                    active = if queued.is_empty() {
                        None
                    } else {
                        Some(queued.remove(0))
                    };
                    continue;
                }
                if !hd.expanded {
                    continue; // 囲む側は展開しない = 落ちない
                }
            } else {
                // 行コメントは展開されないので対象外（規約の説明文そのものが引っかかる）
                if line.trim_start().starts_with('#') {
                    continue;
                }
            }
            let hits = bare_array_expansions(line);
            if !hits.is_empty() {
                let exempt = audited_exception(line)
                    || i.checked_sub(1)
                        .and_then(|p| lines.get(p))
                        .is_some_and(|prev| audited_exception(prev));
                if !exempt {
                    let how = if own_set_u {
                        "set -u を宣言"
                    } else {
                        "set -u を宣言した側から source される"
                    };
                    for spelling in hits {
                        violations.push(format!(
                            "{}: {spelling} （{how}） {}",
                            located(&path, i + 1),
                            line.trim()
                        ));
                    }
                }
            }
            if active.is_none() {
                let mut opened = heredocs_opened(line);
                if !opened.is_empty() {
                    active = Some(opened.remove(0));
                    queued.extend(opened);
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "空配列のまま展開されると macOS 同梱の bash 3.2（`/bin/bash` 3.2.57）が\n\
         `set -u` の下で `名前[@]: unbound variable` で即死する。\n\
         `${{arr[@]+\"${{arr[@]}}\"}}` の慣用句で書くこと\n\
         （`.agent/conventions.md`「シェルスクリプトは macOS 同梱の bash 3.2 で通す」節。\n\
         配列が絶対に空にならないと**監査して確かめた**箇所だけ、その行か直前の行に\n\
         `# tako:bash32-ok <理由>` を書いて外せる）:\n{}",
        violations.join("\n")
    );
}

#[test]
fn 検査は素の配列展開だけを違反とする() {
    let bare = |s: &str| !bare_array_expansions(s).is_empty();

    // #1518 で直した実物そのもの
    assert!(bare(
        r#"  cargo xwin check --workspace --target "$TARGET" "${ALL_TARGETS[@]}" "$@""#
    ));
    assert!(bare(
        r#"          echo "  未登録のまま: $(join_names "${MISSING[@]}")" >&2"#
    ));
    assert!(bare(r#"    env "${PROMO_ENV_CLEAN[@]}" \"#));
    // `[*]`（IFS で 1 語に繋ぐ形）も同じく落ちる
    assert!(bare(r#"    echo "!! 素材が無いシーン: ${missing[*]}" >&2"#));

    // 直したあとの慣用句は違反ではない（**内側の `"${a[@]}"` を二重に数えない**）
    assert_eq!(
        bare_array_expansions(
            r#"  cargo xwin check --target "$TARGET" ${ALL_TARGETS[@]+"${ALL_TARGETS[@]}"} "$@""#
        ),
        Vec::<String>::new()
    );
    assert!(!bare(
        r#"env ${PROMO_ENV_CLEAN[@]+"${PROMO_ENV_CLEAN[@]}"} \"#
    ));
    assert!(!bare(r#"echo ": ${missing[*]+${missing[*]}}" >&2"#));
    // release.sh が以前から使っている「外側もクォートする」変種も防御済み
    assert!(!bare(
        r#"  table=$(build_download_table "${names[@]+"${names[@]}"}")"#
    ));

    // 実測で落ちない形（過大申告しない）
    assert!(!bare(r#"if [ ${#missing[@]} -gt 0 ]; then"#)); // 長さ
    assert!(!bare(r#"for i in "${!parts[@]}"; do"#)); // 添字
    assert!(!bare(r#"  for d in "${HELD_LOCKS[@]:-}"; do"#)); // `:-`
    assert!(!bare(r#"echo "${a[@]:+ある}""#)); // `:+`
    assert!(!bare(r#"f "${a[@]:1}""#)); // 部分列
    assert!(!bare(r#"f "${a[@]/x/y}""#)); // 置換
    assert!(!bare(r#"echo "${a[0]}""#)); // 要素参照は別の話
    assert!(!bare(r#"echo "$@" "$*" "${var}""#)); // 配列ではない

    // 1 行に 2 つあれば 2 件返す（片方だけ直して緑にならないこと）
    assert_eq!(
        bare_array_expansions(r#"cp "${srcs[@]}" "${dsts[@]}""#),
        vec!["${srcs[@]}".to_string(), "${dsts[@]}".to_string()]
    );
}

#[test]
fn ヒアドキュメントはクォートの有無で扱いを分ける() {
    // クォートされた語 = 囲む側では展開されない（本文は別スクリプトのソース）
    assert_eq!(
        heredocs_opened(r#"    cat > "$DEMO/scripts/build.sh" <<'BLD'"#),
        vec![Heredoc {
            delimiter: "BLD".to_string(),
            expanded: false,
            strip_tabs: false,
        }]
    );
    assert!(!heredocs_opened(r#"cat <<"EOF""#)[0].expanded);
    assert!(!heredocs_opened(r#"cat <<\EOF"#)[0].expanded);
    // 素の語 = 囲む側が展開する = 本文も検査の対象
    assert_eq!(
        heredocs_opened(r#"cat > "$APP/Contents/Info.plist" <<PLIST"#),
        vec![Heredoc {
            delimiter: "PLIST".to_string(),
            expanded: true,
            strip_tabs: false,
        }]
    );
    assert!(heredocs_opened(r#"  cat <<-EOF"#)[0].strip_tabs);
    // ヒアストリングはヒアドキュメントではない
    assert!(heredocs_opened(r#"IFS='|' read -r a b <<< "$spec""#).is_empty());
    // 1 行で 2 本開くときは bash が処理する順
    assert_eq!(
        heredocs_opened("diff <<'A' <<B")
            .iter()
            .map(|h| (h.delimiter.as_str(), h.expanded))
            .collect::<Vec<_>>(),
        vec![("A", false), ("B", true)]
    );
    assert!(heredocs_opened("echo done").is_empty());
}

#[test]
fn 例外宣言は理由つきのときだけ効く() {
    assert!(audited_exception(
        r#"  f "${a[@]}"  # tako:bash32-ok 直前で空でないことを確かめている"#
    ));
    assert!(audited_exception("# tako:bash32-ok 固定の非空リテラル"));
    // 理由が無い宣言は無効（黙って口をふさげる印にはしない）
    assert!(!audited_exception("# tako:bash32-ok"));
    assert!(!audited_exception("# tako:bash32-ok   "));
    assert!(!audited_exception("# ふつうのコメント"));
}

#[test]
fn set_uの宣言を読み分ける() {
    assert!(declares_set_u("#!/bin/bash\nset -euo pipefail\n"));
    assert!(declares_set_u("set -uo pipefail\n"));
    assert!(declares_set_u("  set -u\n"));
    assert!(declares_set_u("set -o nounset\n"));
    // `set -e` だけ・`set -o pipefail` だけでは nounset は入らない
    assert!(!declares_set_u("set -e\n"));
    assert!(!declares_set_u("set -o pipefail\n"));
    assert!(!declares_set_u("echo 'set -u'\nsettings=1\n"));
}

// ---------------------------------------------------------------------------
// set -e と EXIT trap の併用（Issue #1864）
// ---------------------------------------------------------------------------

/// 番人の 1 実装。ここだけは素の `trap … EXIT` を張ってよい（中身そのものなので）
const EXIT_GUARD_LIB: &str = "scripts/lib/exit-guard.sh";

/// ファイルの中の 1 つの単純コマンド（クォートは外した語の並び）
#[derive(Clone, Debug, PartialEq, Eq)]
struct ShellCommand {
    /// 先頭の語がある行（1 始まり）
    line: usize,
    /// `if` / `then` / `{` などの予約語を先頭から外した語
    words: Vec<String>,
    /// `( … )` / `$( … )` の中（= サブシェル。親の EXIT trap は走らない）
    in_subshell: bool,
}

/// 単純コマンドの先頭に来ても「コマンド名」ではない予約語
const LEADING_KEYWORDS: &[&str] = &[
    "{", "}", "!", "if", "then", "else", "elif", "do", "while", "until", "time",
];

/// `.sh` 全体を単純コマンドへ分ける（`set -e` / `trap` / `exit` を見つけるための粗い字句解析）。
///
/// 行単位では読み違える形があるので**ファイル全体をクォートの状態ごと追う**:
/// 複数行にまたがる文字列（`NOTES="…` が次の行へ続く）の中身・ヒアドキュメントの本文
/// （テストが書き出す偽の CLI の `exit 0`）・コメントは命令として数えない。
/// `;` `&` `|` `(` `)` と改行で区切る。`( … )` と `$( … )` の中はサブシェルとして印を付ける。
fn shell_commands(src: &str) -> Vec<ShellCommand> {
    #[derive(PartialEq)]
    enum Quote {
        None,
        Single,
        Double,
    }
    let mut out = Vec::new();
    let mut quote = Quote::None;
    let mut depth = 0usize;
    let mut word = String::new();
    let mut word_started = false;
    let mut words: Vec<String> = Vec::new();
    let mut start_line = 0usize;
    let mut cmd_in_subshell = false;
    let mut active: Option<Heredoc> = None;
    let mut queued: Vec<Heredoc> = Vec::new();

    fn end_word(word: &mut String, started: &mut bool, words: &mut Vec<String>) {
        if *started {
            words.push(std::mem::take(word));
            *started = false;
        }
    }
    let end_command =
        |words: &mut Vec<String>, out: &mut Vec<ShellCommand>, line: usize, in_subshell: bool| {
            let skip = words
                .iter()
                .take_while(|w| LEADING_KEYWORDS.contains(&w.as_str()))
                .count();
            let rest: Vec<String> = words.drain(..).skip(skip).collect();
            if !rest.is_empty() {
                out.push(ShellCommand {
                    line,
                    words: rest,
                    in_subshell,
                });
            }
        };

    for (idx, line) in src.lines().enumerate() {
        let line_no = idx + 1;
        if let Some(hd) = active.clone() {
            let probe = if hd.strip_tabs {
                line.trim_start_matches('\t')
            } else {
                line
            };
            if probe == hd.delimiter {
                active = if queued.is_empty() {
                    None
                } else {
                    Some(queued.remove(0))
                };
            }
            continue; // 本文は別のスクリプト（またはデータ）。この .sh の命令ではない
        }
        let starts_in_quote = quote != Quote::None;
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0usize;
        let mut continued = false;
        while i < chars.len() {
            let c = chars[i];
            match quote {
                Quote::Single => {
                    if c == '\'' {
                        quote = Quote::None;
                    } else {
                        word.push(c);
                    }
                }
                Quote::Double => {
                    if c == '\\' && i + 1 < chars.len() {
                        word.push(chars[i + 1]);
                        i += 1;
                    } else if c == '"' {
                        quote = Quote::None;
                    } else {
                        word.push(c);
                    }
                }
                Quote::None => {
                    if words.is_empty() && !word_started {
                        start_line = line_no;
                        cmd_in_subshell = depth > 0;
                    }
                    match c {
                        '#' if !word_started => break, // 行コメント
                        '\\' if i + 1 == chars.len() => continued = true,
                        '\\' => {
                            word.push(chars[i + 1]);
                            word_started = true;
                            i += 1;
                        }
                        '\'' => {
                            quote = Quote::Single;
                            word_started = true;
                        }
                        '"' => {
                            quote = Quote::Double;
                            word_started = true;
                        }
                        ' ' | '\t' => end_word(&mut word, &mut word_started, &mut words),
                        ';' | '&' | '|' | '(' | ')' => {
                            end_word(&mut word, &mut word_started, &mut words);
                            end_command(&mut words, &mut out, start_line, cmd_in_subshell);
                            match c {
                                '(' => depth += 1,
                                ')' => depth = depth.saturating_sub(1),
                                _ => {}
                            }
                        }
                        _ => {
                            word.push(c);
                            word_started = true;
                        }
                    }
                }
            }
            i += 1;
        }
        if quote != Quote::None {
            word.push('\n'); // 文字列が次の行へ続く
            continue;
        }
        if continued {
            continue; // 行末の `\` = 同じコマンドが次の行へ続く
        }
        end_word(&mut word, &mut word_started, &mut words);
        end_command(&mut words, &mut out, start_line, cmd_in_subshell);
        // 文字列の途中から始まった行の `<<` は文字列の中身なので数えない
        if !starts_in_quote {
            let mut opened = heredocs_opened(line);
            if !opened.is_empty() {
                active = Some(opened.remove(0));
                queued.extend(opened);
            }
        }
    }
    out
}

/// `set` の 1 コマンドがオプション（短い名前 `short` / 長い名前 `long`）を**入れる**か
fn set_command_enables(words: &[String], short: char, long: &str) -> bool {
    if words.first().map(String::as_str) != Some("set") {
        return false;
    }
    let mut args = words[1..].iter();
    while let Some(a) = args.next() {
        if a == "-o" {
            if args.next().is_some_and(|n| n == long) {
                return true;
            }
        } else if let Some(flags) = a.strip_prefix('-') {
            if !flags.starts_with('-') && flags.contains(short) {
                return true;
            }
        }
    }
    false
}

/// `set -e`（`set -euo pipefail` / `set -o errexit` / shebang の `-e` を含む）を宣言しているか
fn declares_errexit(src: &str, commands: &[ShellCommand]) -> bool {
    let shebang_e = src.lines().next().is_some_and(|first| {
        first.starts_with("#!")
            && first
                .split_whitespace()
                .skip(1)
                .any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('e'))
    });
    shebang_e
        || commands
            .iter()
            .any(|c| set_command_enables(&c.words, 'e', "errexit"))
}

/// この単純コマンドが EXIT の trap を**張る**か（`trap - EXIT` は外す方なので false）
fn installs_exit_trap(words: &[String]) -> bool {
    if words.first().map(String::as_str) != Some("trap") {
        return false;
    }
    let mut args: &[String] = &words[1..];
    if args.first().is_some_and(|a| a == "--") {
        args = &args[1..];
    }
    let Some((action, sigspecs)) = args.split_first() else {
        return false; // 素の `trap` = 一覧の表示
    };
    // `trap - EXIT`（外す）/ `trap -p` / `trap -l`（表示）
    if action.starts_with('-') {
        return false;
    }
    sigspecs.iter().any(|s| {
        let s = s.to_ascii_uppercase();
        s == "EXIT" || s == "SIGEXIT" || s == "0"
    })
}

/// 印を立てずに 0 で抜ける `exit`（`exit 0` / 引数なしの `exit`）か
fn exits_zero_unmarked(words: &[String]) -> bool {
    words.first().map(String::as_str) == Some("exit")
        && matches!(words.get(1).map(String::as_str), None | Some("0"))
}

/// 監査済みの例外宣言 `# tako:exit-guard-ok <理由>`（違反行か直前の行。理由の無い宣言は無効）
fn exit_guard_exception(lines: &[&str], line_no: usize) -> bool {
    let has = |l: &str| {
        l.split("tako:exit-guard-ok")
            .nth(1)
            .is_some_and(|reason| !reason.trim().is_empty())
    };
    let at = |n: usize| n.checked_sub(1).and_then(|i| lines.get(i)).copied();
    at(line_no).is_some_and(has) || at(line_no.wrapping_sub(1)).is_some_and(has)
}

/// 呼び手の `set -e` を継ぐライブラリ（自分では宣言しなくても、宣言した側から source される）
fn is_sourced_library(rel: &str) -> bool {
    rel.starts_with("scripts/lib/") || rel.ends_with("/lib.sh")
}

/// 1 ファイルぶんの違反（file:line で名指しする文言）
fn exit_guard_violations(rel: &str, src: &str) -> Vec<String> {
    if rel == EXIT_GUARD_LIB {
        return Vec::new();
    }
    let commands = shell_commands(src);
    let lines: Vec<&str> = src.lines().collect();
    let text = |c: &ShellCommand| {
        lines
            .get(c.line - 1)
            .map(|l| l.trim().to_string())
            .unwrap_or_default()
    };
    let mut out = Vec::new();

    // 規則 1: set -e の下で素の EXIT trap を張っている（印の共通実装を通っていない）
    let errexit = declares_errexit(src, &commands);
    if errexit || is_sourced_library(rel) {
        let how = if errexit {
            "set -e を宣言"
        } else {
            "set -e を宣言した側から source される"
        };
        for c in commands.iter().filter(|c| installs_exit_trap(&c.words)) {
            if !exit_guard_exception(&lines, c.line) {
                out.push(format!(
                    "{rel}:{}: 素の EXIT trap（{how}）→ tako_exit_trap で張る: {}",
                    c.line,
                    text(c)
                ));
            }
        }
    }

    let first_guard = commands
        .iter()
        .find(|c| c.words.first().is_some_and(|w| w == "tako_exit_trap"));
    if let Some(guard) = first_guard {
        // 規則 2: tako_exit_trap を呼ぶのに番人の 1 実装を source していない
        let sourced = commands.iter().any(|c| {
            matches!(c.words.first().map(String::as_str), Some("source" | "."))
                && c.words.get(1).is_some_and(|p| p.ends_with("exit-guard.sh"))
        });
        if !sourced {
            out.push(format!(
                "{rel}:{}: tako_exit_trap を呼ぶのに {EXIT_GUARD_LIB} を source していない: {}",
                guard.line,
                text(guard)
            ));
        }
        // 規則 3: trap を張った後の素の `exit 0` は印が立たないので 1 に化ける
        for c in commands
            .iter()
            .filter(|c| c.line > guard.line && !c.in_subshell && exits_zero_unmarked(&c.words))
        {
            if !exit_guard_exception(&lines, c.line) {
                out.push(format!(
                    "{rel}:{}: tako_exit_trap の後の素の exit（印が立たず 1 になる）→ tako_exit 0: {}",
                    c.line,
                    text(c)
                ));
            }
        }
    }
    out
}

#[test]
fn set_eとexit_trapの併用は番人の共通実装を通す() {
    let root = repo_root();
    let mut violations: Vec<String> = Vec::new();
    for path in shell_scripts() {
        let src = std::fs::read_to_string(&path).expect("読める .sh");
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        violations.extend(exit_guard_violations(&rel, &src));
    }
    assert!(
        violations.is_empty(),
        "macOS 同梱の bash 3.2（`/bin/bash` と `/bin/sh`）は、set -e の下で未定義の変数などを\n\
         踏んで死ぬと EXIT trap の中の $? が 0 になり、途中で死んだスクリプトが exit 0 で終わる\n\
         （夜間リリースが黙って成功扱いになる型）。{EXIT_GUARD_LIB} を source して\n\
         `tako_exit_trap <後始末>` で張り、成功で抜ける所は `tako_exit 0` にすること\n\
         （.agent/conventions.md「シェルスクリプトは macOS 同梱の bash 3.2 で通す」節。\n\
         監査して確かめた箇所だけ、その行か直前の行に `# tako:exit-guard-ok <理由>` で外せる）:\n{}",
        violations.join("\n")
    );
}

#[test]
fn 字句解析はクォートとヒアドキュメントとサブシェルを読み分ける() {
    let words_of = |src: &str| -> Vec<Vec<String>> {
        shell_commands(src).into_iter().map(|c| c.words).collect()
    };
    let w = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();

    // 区切りと予約語。クォートは外して 1 語にする（混ぜ書きも 1 語）
    assert_eq!(
        words_of("if true; then exit 0; fi"),
        vec![w(&["true"]), w(&["exit", "0"]), w(&["fi"])]
    );
    assert_eq!(
        words_of(r#"trap 'promo_stop_isolated '"$socket" EXIT"#),
        vec![w(&["trap", "promo_stop_isolated $socket", "EXIT"])]
    );
    assert_eq!(
        words_of(r#"acquire_lock "$D" "x" || exit 0 # 説明"#),
        vec![w(&["acquire_lock", "$D", "x"]), w(&["exit", "0"])]
    );
    // 複数行の文字列の中身は命令ではない（先頭の行で 1 語になる）
    let multi = shell_commands("NOTES=\"a\nexit 0\ntrap c EXIT\"\necho done\n");
    assert_eq!(multi.len(), 2);
    assert_eq!(multi[0].line, 1);
    assert_eq!(multi[1].words, w(&["echo", "done"]));
    assert_eq!(multi[1].line, 4);
    // ヒアドキュメントの本文（偽の CLI）は数えない。終わりの行の後は数える
    let hd = shell_commands("cat > f <<'FAKE'\nset -e\ntrap c EXIT\nexit 0\nFAKE\nexit 0\n");
    assert_eq!(
        hd.iter()
            .map(|c| (c.line, c.words.clone()))
            .collect::<Vec<_>>(),
        vec![(1, w(&["cat", ">", "f", "<<FAKE"])), (6, w(&["exit", "0"]))]
    );
    // サブシェル・コマンド置換の中の exit は親の trap を走らせない
    let sub = shell_commands("( exit 0 )\nx=$(exit 0)\nexit 0\n");
    assert_eq!(
        sub.iter()
            .filter(|c| exits_zero_unmarked(&c.words))
            .map(|c| (c.line, c.in_subshell))
            .collect::<Vec<_>>(),
        vec![(1, true), (2, true), (3, false)]
    );
    // case の腕の `)` で深さが崩れない
    let arm = shell_commands("case $1 in\n  --x) install; exit 0 ;;\nesac\nexit 0\n");
    assert!(arm.iter().all(|c| !c.in_subshell));
    // 行末の `\` は同じコマンドの続き
    assert_eq!(
        words_of("trap 'rm -rf x' \\\n  EXIT\n"),
        vec![w(&["trap", "rm -rf x", "EXIT"])]
    );
}

#[test]
fn exit_trapとset_eとexitを読み分ける() {
    let cmd = |s: &str| shell_commands(s).remove(0).words;
    // 張る形（どの書き方でも EXIT を名指したら対象）
    assert!(installs_exit_trap(&cmd("trap cleanup EXIT")));
    assert!(installs_exit_trap(&cmd(
        r#"trap 'rm -rf "$TMP"' EXIT HUP INT TERM"#
    )));
    assert!(installs_exit_trap(&cmd("trap 'x' 0")));
    assert!(installs_exit_trap(&cmd("trap -- c exit")));
    // 外す・表示する・EXIT 以外は対象外
    assert!(!installs_exit_trap(&cmd("trap - EXIT")));
    assert!(!installs_exit_trap(&cmd("trap -p EXIT")));
    assert!(!installs_exit_trap(&cmd("trap 'exit 130' INT TERM")));
    assert!(!installs_exit_trap(&cmd(r#"echo "trap c EXIT""#)));
    assert!(shell_commands("# trap c EXIT").is_empty());

    let errexit = |s: &str| declares_errexit(s, &shell_commands(s));
    assert!(errexit("set -euo pipefail\n"));
    assert!(errexit("set -eu\n"));
    assert!(errexit("  set -e\n"));
    assert!(errexit("set -o errexit\n"));
    assert!(errexit("#!/bin/bash -e\necho x\n"));
    // set -u だけ・外す側・文字列の中は宣言ではない（set -u だけなら死ねば 1 で化けない）
    assert!(!errexit("set -uo pipefail\n"));
    assert!(!errexit("set +e\n"));
    assert!(!errexit("set -o pipefail\n"));
    assert!(!errexit("echo 'set -e'\n"));
    assert!(!errexit("cat <<'X'\nset -e\nX\n"));

    assert!(exits_zero_unmarked(&cmd("exit 0")));
    assert!(exits_zero_unmarked(&cmd("exit")));
    assert!(!exits_zero_unmarked(&cmd("exit 1")));
    assert!(!exits_zero_unmarked(&cmd(r#"exit "$rc""#)));
    assert!(!exits_zero_unmarked(&cmd("tako_exit 0")));
}

#[test]
fn 番犬は併用の3つの崩れ方をfile_lineで名指しする() {
    let guard = "set -euo pipefail\n. \"$R/scripts/lib/exit-guard.sh\"\n";
    // 直したあとの形は通る（trap の後でも、サブシェルの exit 0 と tako_exit 0 は良い）
    let ok = format!(
        "{guard}tako_exit_trap cleanup\nx=$(exit 0)\n[ \"$F\" -eq 0 ] || exit 1\ntako_exit 0\n"
    );
    assert_eq!(
        exit_guard_violations("scripts/x.sh", &ok),
        Vec::<String>::new()
    );

    // 規則 1: 素の EXIT trap（#1864 の前の nightly-release.sh の形）
    let v = exit_guard_violations(
        "scripts/x.sh",
        "set -euo pipefail\n\ntrap 'cleanup_all' EXIT\n",
    );
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(
        v[0].starts_with("scripts/x.sh:3: 素の EXIT trap（set -e を宣言）"),
        "{v:?}"
    );
    // set -u だけなら化けない（死ねば 1）ので名指さない = 過大申告しない
    assert!(exit_guard_violations("scripts/y.sh", "set -uo pipefail\ntrap c EXIT\n").is_empty());
    // ライブラリは自分で宣言しなくても対象（呼び手の set -e を継ぐ）
    let lib = exit_guard_violations("scripts/lib/z.sh", "f() {\n  trap c EXIT\n}\n");
    assert_eq!(lib.len(), 1, "{lib:?}");
    assert!(lib[0].starts_with(
        "scripts/lib/z.sh:2: 素の EXIT trap（set -e を宣言した側から source される）"
    ));
    // 番人の 1 実装そのものは対象外
    assert!(exit_guard_violations(EXIT_GUARD_LIB, "trap '_x' EXIT\n").is_empty());

    // 規則 2: source を忘れた
    let v = exit_guard_violations("scripts/x.sh", "set -eu\ntako_exit_trap c\ntako_exit 0\n");
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(
        v[0].starts_with("scripts/x.sh:2: tako_exit_trap を呼ぶのに"),
        "{v:?}"
    );

    // 規則 3: trap の後の素の exit 0 / 引数なしの exit（印が立たず 1 に化ける）
    let v = exit_guard_violations(
        "scripts/x.sh",
        &format!("{guard}exit 0\ntako_exit_trap c\nlock || exit 0\nexit\ntako_exit 0\n"),
    );
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(
        v[0].starts_with("scripts/x.sh:5: tako_exit_trap の後の素の exit"),
        "{v:?}"
    );
    assert!(v[1].starts_with("scripts/x.sh:6: "), "{v:?}");

    // 例外宣言は理由つきのときだけ効く
    let src =
        "set -e\n# tako:exit-guard-ok trap の中で exit 1 固定にしてある\ntrap 'exit 1' EXIT\n";
    assert!(exit_guard_violations("scripts/x.sh", src).is_empty());
    let src = "set -e\n# tako:exit-guard-ok\ntrap 'exit 1' EXIT\n";
    assert_eq!(exit_guard_violations("scripts/x.sh", src).len(), 1);
}

// ---------------------------------------------------------------------------
// bash 3.2 の波括弧展開がクォートを取り違える（Issue #1924）
// ---------------------------------------------------------------------------

/// 1 つの語（クォート込みの原文）
#[derive(Clone, Debug, PartialEq, Eq)]
struct RawWord {
    /// ファイル先頭からの文字位置（`chars()` の添字）
    start: usize,
    text: String,
    /// bash が波括弧展開をかける語か（素の代入・`[[ ]]`・case の対象と腕のパターン・
    /// ヒアストリングは false。`/bin/bash` 3.2.57 で 1 つずつ確かめた）
    brace_expanded: bool,
}

/// case 文の中のどこに居るか（腕の `)` をサブシェルの閉じと取り違えないため）
#[derive(Clone, Copy, PartialEq, Eq)]
enum CaseState {
    Subject,
    ExpectIn,
    Pattern,
    Body,
}

/// `.sh` を**語**へ分ける字句解析（クォートは外さず原文のまま）。
///
/// `$( … )` の中のコマンドも 1 つずつ語へ分ける（入れ子の深さを問わない）。
/// クォートされた語のヒアドキュメント（`<<'X'`）の本文は読まない。素の `<<X` の本文は
/// 語ではない（展開されるが波括弧展開はかからない）が、中の `$( … )` は読む。
///
/// ついでに**パイプライン**（`|` / `|&` で繋がった単純コマンドの並び）も深さごとに集め、
/// その終了コードの行き先（条件・`&&` / `||`・素の文・`x=$( … )` の代入・引数の中の `$( … )`）を
/// 添える（#1633 / #2272 の「早く抜ける読み手」の検査が使う）。
struct WordLexer {
    c: Vec<char>,
    i: usize,
    words: Vec<RawWord>,
    pending: Vec<Heredoc>,
    /// 読んでいる最中の `list` の深さごとのパイプライン（`$( … )` / `( … )` で 1 段積む）
    levels: Vec<PipeLevel>,
    /// 読み終えた、2 段以上のパイプライン
    pipelines: Vec<LexPipeline>,
    /// 読み終えた**すべての**単純コマンド（1 段のものも。#2306 の rm の検査が使う）
    commands: Vec<LexCommand>,
    /// 読んでいる最中の語の始まりと、それがコマンドの先頭（代入を置ける位置）か。
    /// `x=$( … )` の置換が素の代入の値かを `cmdsub` が判じるのに使う（`list` の間は None）
    word_ctx: Option<(usize, bool)>,
    /// 読んだ中で 3.2 が取り除く行継続（`\` + 改行）の `\` の位置と、取り除いても後ろの読みが
    /// 変わらないか（`join_continuations32` が使う。#2352）
    joins: Vec<(usize, bool)>,
    /// 読んだ中の、シェルが待たずに走らせる子（`<( … )` / `>( … )` の `<` / `>`、背景の `&`）の位置
    /// （#2690 の「書き込みの最中に子の SIGCHLD が届く」検査が使う）
    asyncs: Vec<(usize, AsyncChild)>,
    /// 読んだ中の、`$( … )` / `<( … )` / `>( … )` の中の case の腕のうち、パターンを `(` で開いていない
    /// ものの先頭の位置（3.2 は腕の `)` を置換の閉じと読み違える。#2996 の検査が使う）
    bare_arms_in_subst: Vec<usize>,
}

/// シェルが待たずに走らせる子の種類（終わった時点でシェルへ SIGCHLD が届く）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AsyncChild {
    /// `<( … )` / `>( … )`
    ProcSub,
    /// `… &`
    Background,
}

/// パイプラインの終わり方（終了コードを誰が見るか）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PipeEnd {
    /// `;` / 改行 / `)` / 終端（素の文。`set -e` ならその非 0 でスクリプトが止まる）
    #[default]
    Plain,
    /// `&&` の左辺
    And,
    /// `||` の左辺。`discard` は右辺が `true` / `:` だけ（= 終了コードを捨てる）
    Or { discard: bool },
    /// `&`（終了コードは誰も見ない）
    Background,
}

/// パイプラインが置かれた list の種類
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ListKind {
    /// ファイル直下・関数の本体・`( … )`
    #[default]
    Statement,
    /// `$( … )`。`assign` はその置換が素の代入（`x=$( … )` / `x="$( … )"`）の値か。
    /// `local x=$( … )` や引数の中の置換は false（終了コードは捨てられる）
    CmdSub { assign: bool },
    /// `<( … )` / `>( … )`（終了コードは誰も見ない）
    ProcSub,
}

/// 読み終えたパイプライン（2 段以上）と、その終了コードの行き先
#[derive(Clone, Debug, PartialEq, Eq)]
struct LexPipeline {
    stages: Vec<LexCommand>,
    kind: ListKind,
    /// 先頭に `if` / `elif` / `while` / `until` / `!` がある（= 条件・否定）
    cond: bool,
    end: PipeEnd,
    /// `kind` が `CmdSub { assign: true }` のとき、その代入のコマンドの (cond, end)
    outer: Option<(bool, PipeEnd)>,
}

/// パイプラインの 1 段 = 単純コマンド 1 つ（語は原文のまま）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct LexCommand {
    /// 先頭の語のファイル先頭からの文字位置
    start: usize,
    words: Vec<String>,
    /// `words` と同じ並びで、その語がリダイレクトの行き先（`> "$f"` / `2>/dev/null` の右）か
    redirects: Vec<bool>,
}

/// 1 つの深さで組み立て中のパイプライン
#[derive(Default)]
struct PipeLevel {
    cur: Option<LexCommand>,
    stages: Vec<LexCommand>,
    /// 直前が `|`（その後の改行は同じパイプラインの続き）
    after_pipe: bool,
    kind: ListKind,
    /// いまのコマンドの `x=$( … )` の中で読み終えたパイプライン（`pipelines` の添字）。
    /// このコマンドの終わり方が決まったら `outer` へ写す
    assign_inner: Vec<usize>,
}

const WORD_END: &[char] = &[' ', '\t', '\n', ';', '&', '|', '(', ')', '<', '>'];

/// `${ … }` が置かれた文脈（中の `'` / `$'…'` の読みが変わる。#2378）
#[derive(Clone, Copy, PartialEq, Eq)]
enum ParamCtx {
    /// 語の地: `'…'` / `$'…'` は引用符（実行時も）
    Bare,
    /// `"…"` の中: 3.2 の構文解析は `'…'` / `$'…'` も引用符として読み、中の `}` / `"` / 空白で
    /// `${ … }` も語も閉じない（`f "${U:-a'}" x "'b}"` は 1 語。5.3 も同じ）。実行時の展開では `'` は
    /// ただの文字（出力に残り、中の `$( … )` は走る）
    Dquote,
    /// クォートされていないヒアドキュメントの本文: 区切りの行で先に切られ、構文解析を通らない
    /// （対にならない `'` があっても区切りを越えない）。`'` は行継続を取り除くかの判定にだけ使う
    Heredoc,
}

impl WordLexer {
    fn new(text: &str) -> Self {
        WordLexer {
            c: text.chars().collect(),
            i: 0,
            words: Vec::new(),
            pending: Vec::new(),
            levels: Vec::new(),
            pipelines: Vec::new(),
            commands: Vec::new(),
            word_ctx: None,
            joins: Vec::new(),
            asyncs: Vec::new(),
            bare_arms_in_subst: Vec::new(),
        }
    }

    /// いま `$( … )` / `<( … )` / `>( … )` の中か（入れ子の深さ・間の `( … )` を問わない）。3.2 の構文解析は
    /// その中を、閉じの `)` を数えるだけで切り出す（中のコメントの行継続 = #2352・case の腕の `)` = #2996）
    fn in_subst(&self) -> bool {
        self.levels
            .iter()
            .any(|lv| matches!(lv.kind, ListKind::CmdSub { .. } | ListKind::ProcSub))
    }

    /// `self.i` が行継続（`\` + 改行）なら、3.2 が取り除くものとして控える。`safe` = 取り除いても
    /// 後ろの読みが変わらない（変わるなら `join_continuations32` が取り除いてから読み直す）
    fn note_join(&mut self, safe: bool) {
        if self.peek(0) == Some('\\') && self.peek(1) == Some('\n') {
            self.joins.push((self.i, safe));
        }
    }

    /// クォートや `${ … }` の中の行継続は、直前が `$` でなければ取り除いても読みが変わらない
    /// （`"$\⏎(…)"` は取り除くと `$(` になる）
    fn note_join_in_quote(&mut self) {
        let safe = self.i == 0 || self.c[self.i - 1] != '$';
        self.note_join(safe);
    }

    /// 組み立て中の単純コマンドへ語を足す（`redirect` = リダイレクトの行き先の語）
    fn pipe_word(&mut self, start: usize, text: &str, redirect: bool) {
        if let Some(lv) = self.levels.last_mut() {
            lv.after_pipe = false;
            let cmd = lv.cur.get_or_insert_with(|| LexCommand {
                start,
                ..LexCommand::default()
            });
            cmd.words.push(text.to_string());
            cmd.redirects.push(redirect);
        }
    }

    /// `|` / `|&`: いまの単純コマンドを段として積み、次の段を待つ
    fn pipe_stage(&mut self) {
        let at = self.i;
        if let Some(lv) = self.levels.last_mut() {
            let cmd = lv.cur.take().unwrap_or(LexCommand {
                start: at,
                ..LexCommand::default()
            });
            lv.stages.push(cmd);
            lv.after_pipe = true;
        }
    }

    /// `;` / `&` / `&&` / `||` / `)` / 改行 / 終端: パイプラインを閉じる
    fn pipe_end(&mut self, end: PipeEnd) {
        let Some(lv) = self.levels.last_mut() else {
            return;
        };
        if let Some(cmd) = lv.cur.take() {
            lv.stages.push(cmd);
        }
        lv.after_pipe = false;
        let stages = std::mem::take(&mut lv.stages);
        let kind = lv.kind;
        let cond = stages.first().is_some_and(|s| {
            s.words
                .iter()
                .take_while(|w| LEADING_KEYWORDS.contains(&w.as_str()))
                .any(|w| matches!(w.as_str(), "if" | "elif" | "while" | "until" | "!"))
        });
        // このコマンドの `x=$( … )` の中のパイプラインは、このコマンドの終わり方に従う
        for k in std::mem::take(&mut lv.assign_inner) {
            if let Some(p) = self.pipelines.get_mut(k) {
                p.outer = Some((cond, end));
            }
        }
        self.commands
            .extend(stages.iter().filter(|s| !s.words.is_empty()).cloned());
        if stages.len() >= 2 {
            let k = self.pipelines.len();
            self.pipelines.push(LexPipeline {
                stages,
                kind,
                cond,
                end,
                outer: None,
            });
            if kind == (ListKind::CmdSub { assign: true }) {
                let parent = self.levels.len().checked_sub(2);
                if let Some(parent) = parent.and_then(|d| self.levels.get_mut(d)) {
                    parent.assign_inner.push(k);
                }
            }
        }
    }

    /// 改行。`|` の直後（行末の `|`・`|` の後のコメント）なら同じパイプラインが次の行へ続く
    fn pipe_newline(&mut self) {
        let continues = self
            .levels
            .last()
            .is_some_and(|lv| lv.cur.is_none() && lv.after_pipe);
        if !continues {
            self.pipe_end(PipeEnd::Plain);
        }
    }

    /// `||` の直後（空白を飛ばした次の語）が `true` / `:` だけか = 左辺の終了コードを捨てる
    fn or_discards_status(&self) -> bool {
        let mut k = 0;
        while matches!(self.peek(k), Some(' ' | '\t')) {
            k += 1;
        }
        let mut w = String::new();
        while let Some(c) = self.peek(k).filter(|c| !WORD_END.contains(c)) {
            w.push(c);
            k += 1;
        }
        w == "true" || w == ":"
    }

    fn peek(&self, k: usize) -> Option<char> {
        self.c.get(self.i + k).copied()
    }

    fn at(&self, s: &str) -> bool {
        s.chars()
            .enumerate()
            .all(|(k, ch)| self.peek(k) == Some(ch))
    }

    /// コマンドの並び。`until_close` なら対応する `)` を食べて戻る（`$( … )` / `( … )`）
    fn list(&mut self, until_close: bool) {
        self.list_of(until_close, ListKind::Statement);
    }

    fn list_of(&mut self, until_close: bool, kind: ListKind) {
        self.levels.push(PipeLevel {
            kind,
            ..PipeLevel::default()
        });
        // list の中は語の外（ヒアドキュメントの本文の `$( … )` を外の語の代入と取り違えない）
        let saved = self.word_ctx.take();
        self.list_body(until_close);
        self.pipe_end(PipeEnd::Plain);
        self.word_ctx = saved;
        self.levels.pop();
    }

    fn list_body(&mut self, until_close: bool) {
        let mut cmd_start = true;
        let mut dbl_bracket = false;
        let mut dbl_paren = 0usize; // `[[ … ]]` の中の `( … )`（サブシェルではない）
        let mut next_exempt = false;
        let mut next_redirect = false; // 直前がリダイレクトの演算子（次の語はその行き先）
        let mut case: Vec<CaseState> = Vec::new();
        // 次の語（か `(`）が case の腕のパターンの先頭か（`in` / `;;` の直後。#2996）
        let mut arm_head = false;
        while let Some(ch) = self.peek(0) {
            match ch {
                '\n' => {
                    self.i += 1;
                    cmd_start = true;
                    self.pipe_newline();
                    self.heredoc_bodies();
                }
                ' ' | '\t' => self.i += 1,
                // 行末の `\` = 続き。演算子の直後のものは取り除くと読みが変わる（`;\⏎;` は `;;`）
                '\\' if self.peek(1) == Some('\n') => {
                    let safe = self.i == 0
                        || !matches!(self.c[self.i - 1], ';' | '&' | '|' | '<' | '>' | '(');
                    self.note_join(safe);
                    self.i += 2;
                }
                '#' => {
                    // `$( … )` / `<( … )` の中のコメントは、3.2 の構文解析が行継続を取り除くので
                    // 次の行まで続く。それ以外（`( … )` の中も）は行末で終わる（#2352）
                    let joined = self.in_subst();
                    while let Some(c) = self.peek(0).filter(|&c| c != '\n') {
                        if joined && c == '\\' && self.peek(1) == Some('\n') {
                            self.note_join(true);
                            self.i += 2;
                        } else {
                            self.i += 1;
                        }
                    }
                }
                ';' => {
                    // `;;` / `;&` / `;;&` は case の腕の終わり
                    if self.at(";;") || self.at(";&") {
                        self.i += 2;
                        if self.peek(0) == Some('&') {
                            self.i += 1;
                        }
                        if let Some(s) = case.last_mut() {
                            *s = CaseState::Pattern;
                            arm_head = true;
                        }
                    } else {
                        self.i += 1;
                    }
                    cmd_start = true;
                    self.pipe_end(PipeEnd::Plain);
                }
                // `&>` / `&>>` は stdout と stderr をまとめた行き先（背景の `&` ではない）
                '&' if self.peek(1) == Some('>') => {
                    self.i += 2;
                    if self.peek(0) == Some('>') {
                        self.i += 1;
                    }
                    next_redirect = true;
                }
                '&' | '|' => {
                    // `|` / `|&` は段の区切り。`||` / `&&` / `&` はパイプラインを閉じる
                    if self.at("|&") {
                        self.i += 2;
                        self.pipe_stage();
                    } else if self.at("||") {
                        self.i += 2;
                        let discard = self.or_discards_status();
                        self.pipe_end(PipeEnd::Or { discard });
                    } else if self.at("&&") {
                        self.i += 2;
                        self.pipe_end(PipeEnd::And);
                    } else {
                        self.i += 1;
                        if ch == '|' {
                            self.pipe_stage();
                        } else {
                            self.asyncs.push((self.i - 1, AsyncChild::Background));
                            self.pipe_end(PipeEnd::Background);
                        }
                    }
                    cmd_start = true;
                }
                ')' => {
                    self.i += 1;
                    if dbl_bracket && dbl_paren > 0 {
                        dbl_paren -= 1;
                    } else if case.last() == Some(&CaseState::Pattern) {
                        *case.last_mut().expect("case") = CaseState::Body;
                        cmd_start = true;
                        self.pipe_end(PipeEnd::Plain);
                    } else if until_close {
                        return;
                    }
                }
                '(' => {
                    if self.at("((") {
                        self.arith();
                    } else if dbl_bracket {
                        self.i += 1;
                        dbl_paren += 1;
                    } else if case.last() == Some(&CaseState::Pattern) {
                        self.i += 1; // 腕のパターンの先頭の `(`
                        arm_head = false;
                    } else {
                        // `name() {` の `()` の後ろは本体 = 別の単純コマンド（空の `( )` は構文エラー）
                        let fn_def = self.at("()");
                        self.i += 1;
                        self.list(true);
                        if fn_def {
                            self.pipe_end(PipeEnd::Plain);
                            // 本体の `{` の後ろもコマンドの先頭（同じ行の `f() { case …` の case を読む。#2996）
                            cmd_start = true;
                            continue;
                        }
                    }
                    cmd_start = false;
                }
                '<' | '>' => {
                    if self.at("<<<") {
                        self.i += 3;
                        next_exempt = true; // ヒアストリングは波括弧展開されない
                        next_redirect = true;
                    } else if self.at("<<") {
                        self.heredoc_op();
                    } else if self.at("<(") || self.at(">(") {
                        self.asyncs.push((self.i, AsyncChild::ProcSub));
                        self.i += 2;
                        next_redirect = false;
                        self.list_of(true, ListKind::ProcSub);
                    } else {
                        self.i += 1;
                        while matches!(self.peek(0), Some('>' | '&' | '|')) {
                            self.i += 1;
                        }
                        next_redirect = true;
                    }
                }
                _ => {
                    let start = self.i;
                    let array = self.word(cmd_start);
                    let text: String = self.c[start..self.i].iter().collect();
                    let redirect = std::mem::take(&mut next_redirect);
                    // 腕のパターン・配列代入はパイプラインの段の語ではない
                    if !array && case.last() != Some(&CaseState::Pattern) {
                        self.pipe_word(start, &text, redirect);
                    }
                    let mut expanded = true;
                    if next_exempt {
                        next_exempt = false;
                        expanded = false;
                        if case.last() == Some(&CaseState::Subject) {
                            *case.last_mut().expect("case") = CaseState::ExpectIn;
                        }
                    } else if case.last() == Some(&CaseState::ExpectIn) && text == "in" {
                        *case.last_mut().expect("case") = CaseState::Pattern;
                        expanded = false;
                        arm_head = true;
                    } else if case.last() == Some(&CaseState::Pattern) {
                        // 腕のパターン（`esac` で閉じる）。`(` で開かずに始まる腕は、置換の中なら
                        // 3.2 がその `)` で置換を閉じる（#2996）
                        expanded = false;
                        if std::mem::take(&mut arm_head) && text != "esac" && self.in_subst() {
                            self.bare_arms_in_subst.push(start);
                        }
                        if text == "esac" {
                            case.pop();
                        }
                    } else if dbl_bracket {
                        expanded = false;
                        if text == "]]" {
                            dbl_bracket = false;
                        }
                    } else if cmd_start {
                        match text.as_str() {
                            "[[" => {
                                dbl_bracket = true;
                                expanded = false;
                                cmd_start = false;
                            }
                            "case" => {
                                case.push(CaseState::Subject);
                                next_exempt = true;
                                cmd_start = false;
                            }
                            "esac" if case.last() == Some(&CaseState::Body) => {
                                case.pop();
                            }
                            "if" | "then" | "elif" | "else" | "do" | "while" | "until" | "!"
                            | "{" | "}" | "time" | "fi" | "done" | "esac" => {}
                            _ if is_assignment_word(&text) => expanded = array,
                            _ => cmd_start = false,
                        }
                    } else {
                        cmd_start = false;
                    }
                    if !array {
                        self.words.push(RawWord {
                            start,
                            text,
                            brace_expanded: expanded,
                        });
                    }
                }
            }
        }
    }

    /// 1 語を読む。`NAME=( … )` の配列代入なら要素を 1 語ずつ積んで true を返す
    /// （要素は波括弧展開される = 代入の右辺でも素通りしない）
    fn word(&mut self, cmd_start: bool) -> bool {
        let start = self.i;
        let mut array = false;
        let saved = self.word_ctx.replace((start, cmd_start));
        while let Some(ch) = self.peek(0) {
            match ch {
                // 語の途中の行継続は、取り除くと予約語・代入・`$` の先読みが変わりうる（`i\⏎f` は `if`）
                '\\' => {
                    self.note_join(false);
                    self.i += 2;
                }
                '\'' => self.single(),
                '$' if self.peek(1) == Some('\'') => {
                    self.i += 1;
                    self.ansi_c();
                }
                '"' => self.dquote(),
                '`' => self.backtick(),
                '$' if self.peek(1) == Some('(') => self.cmdsub(),
                '$' if self.peek(1) == Some('{') => self.param(ParamCtx::Bare),
                '(' if cmd_start && {
                    let so_far: String = self.c[start..self.i].iter().collect();
                    so_far.ends_with('=') && is_assignment_word(&so_far)
                } =>
                {
                    self.i += 1;
                    self.array_elements();
                    array = true;
                }
                c if WORD_END.contains(&c) => break,
                _ => self.i += 1,
            }
        }
        // 末尾の `\` や閉じていないクォートで読み過ぎても、語の切り出しで落ちない
        self.i = self.i.min(self.c.len());
        self.word_ctx = saved;
        array
    }

    /// `NAME=(` の後ろ、対応する `)` まで
    fn array_elements(&mut self) {
        while let Some(ch) = self.peek(0) {
            match ch {
                ')' => {
                    self.i += 1;
                    return;
                }
                ' ' | '\t' | '\n' => self.i += 1,
                '\\' if self.peek(1) == Some('\n') => {
                    self.note_join(true);
                    self.i += 2;
                }
                '#' => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                _ => {
                    let start = self.i;
                    self.word(false);
                    if self.i == start {
                        self.i += 1; // 区切り文字の取りこぼし（無限ループにしない）
                        continue;
                    }
                    let text: String = self.c[start..self.i].iter().collect();
                    self.words.push(RawWord {
                        start,
                        text,
                        brace_expanded: true,
                    });
                }
            }
        }
    }

    fn single(&mut self) {
        self.i += 1;
        while self.peek(0).is_some_and(|c| c != '\'') {
            self.i += 1;
        }
        self.i += 1;
    }

    /// `$'…'`（`\'` で閉じない）。`$` は呼び手が食べてある
    fn ansi_c(&mut self) {
        self.i += 1;
        while let Some(ch) = self.peek(0) {
            self.i += 1;
            match ch {
                '\\' => self.i += 1,
                '\'' => return,
                _ => {}
            }
        }
    }

    fn dquote(&mut self) {
        self.i += 1;
        while let Some(ch) = self.peek(0) {
            match ch {
                '\\' => {
                    self.note_join_in_quote();
                    self.i += 2;
                }
                '"' => {
                    self.i += 1;
                    return;
                }
                '`' => self.backtick(),
                '$' if self.peek(1) == Some('(') => self.cmdsub(),
                '$' if self.peek(1) == Some('{') => self.param(ParamCtx::Dquote),
                _ => self.i += 1,
            }
        }
    }

    /// `` `…` ``。中の行継続は `'…'` の中のものも取り除く（3.2 はバッククォートの中の `'` を数えない）
    fn backtick(&mut self) {
        self.i += 1;
        while let Some(ch) = self.peek(0) {
            match ch {
                '\\' => {
                    self.note_join(true);
                    self.i += 2;
                }
                '`' => {
                    self.i += 1;
                    return;
                }
                _ => self.i += 1,
            }
        }
    }

    /// `$( … )`（中のコマンドも語へ分ける）か `$(( … ))`
    fn cmdsub(&mut self) {
        if self.at("$((") {
            self.i += 1;
            self.arith();
        } else {
            // コマンドの先頭の `x=` / `x="` に続く置換 = 素の代入の値（終了コードが代入の結果になる）
            let assign = self.word_ctx.is_some_and(|(ws, cmd_start)| {
                cmd_start && is_assignment_word(&self.c[ws..self.i].iter().collect::<String>())
            });
            self.i += 2;
            self.list_of(true, ListKind::CmdSub { assign });
        }
    }

    /// `(( … ))`（入れ子の括弧を数えるだけ）
    fn arith(&mut self) {
        let mut depth = 0usize;
        while let Some(ch) = self.peek(0) {
            self.note_join(true);
            self.i += 1;
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    /// `${ … }`（中のクォート・コマンド置換も読む）。`ctx` = 置かれた文脈（中の `'` の読みが変わる。#2378）
    fn param(&mut self, ctx: ParamCtx) {
        self.i += 2;
        let mut depth = 1usize;
        // `'…'` の中か（`"${ … }"` とヒアドキュメントの本文。語の地の `'…'` は `single` が読み切る）
        let mut sq = false;
        while let Some(ch) = self.peek(0) {
            if sq && ctx == ParamCtx::Dquote {
                // 構文解析では次の `'` まで何も効かない（`}` / `"` で閉じない・`\` はエスケープしない・
                // 行継続も残る = `"${U:+'a\⏎b'}"`。#2352）。実行時の展開では `'` はただの文字なので、
                // 中の `$( … )` / バッククォートは走る（その中の語は読む）
                match ch {
                    '\'' => {
                        sq = false;
                        self.i += 1;
                    }
                    '`' => self.backtick(),
                    '$' if self.peek(1) == Some('(') => self.cmdsub(),
                    _ => self.i += 1,
                }
                continue;
            }
            match ch {
                '\\' => {
                    if !sq {
                        self.note_join_in_quote();
                    }
                    self.i += 2;
                }
                // `${U:-$'it\'s'}` の `\'` で閉じない（#2304）。`"${ … }"` の中も同じ（#2378）
                '$' if ctx != ParamCtx::Heredoc && self.peek(1) == Some('\'') => {
                    self.i += 1;
                    self.ansi_c();
                }
                '\'' if ctx == ParamCtx::Bare => self.single(),
                '\'' => {
                    sq = !sq;
                    self.i += 1;
                }
                '"' => self.dquote(),
                '`' => self.backtick(),
                '$' if self.peek(1) == Some('(') => self.cmdsub(),
                '$' if self.peek(1) == Some('{') => {
                    self.i += 2;
                    depth += 1;
                }
                '}' => {
                    self.i += 1;
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                _ => self.i += 1,
            }
        }
    }

    /// `<<` / `<<-` の区切りの語を読み、次の改行で本文を読む予約をする
    fn heredoc_op(&mut self) {
        self.i += 2;
        let strip_tabs = self.peek(0) == Some('-');
        if strip_tabs {
            self.i += 1;
        }
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.i += 1;
        }
        let start = self.i;
        while let Some(c) = self.peek(0).filter(|c| !WORD_END.contains(c)) {
            // `<<E\⏎OF` の区切りは `EOF`（取り除いてから読み直す）
            if c == '\\' && self.peek(1) == Some('\n') {
                self.note_join(false);
                self.i += 1;
            }
            self.i += 1;
        }
        let raw: String = self.c[start..self.i].iter().collect();
        let expanded = !raw.contains(['\'', '"', '\\']);
        let delimiter: String = raw.chars().filter(|c| !"'\"\\".contains(*c)).collect();
        if !delimiter.is_empty() {
            self.pending.push(Heredoc {
                delimiter,
                expanded,
                strip_tabs,
            });
        }
    }

    /// 改行の直後に、予約されたヒアドキュメントの本文を順に読む
    fn heredoc_bodies(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        for hd in pending {
            while self.i < self.c.len() {
                let end = self.c[self.i..]
                    .iter()
                    .position(|&c| c == '\n')
                    .map_or(self.c.len(), |p| self.i + p);
                let line: String = self.c[self.i..end].iter().collect();
                let probe = if hd.strip_tabs {
                    line.trim_start_matches('\t')
                } else {
                    line.as_str()
                };
                if probe == hd.delimiter {
                    self.i = (end + 1).min(self.c.len());
                    break;
                }
                if !hd.expanded {
                    self.i = (end + 1).min(self.c.len());
                    continue;
                }
                // 本文は語ではない（`"` もただの文字）が、中の `$( … )` は語へ分ける。行継続は取り除く
                // （次の行と 1 行になるので、その行は区切りと比べない）
                while let Some(ch) = self.peek(0) {
                    match ch {
                        '\n' => break,
                        '\\' => {
                            self.note_join_in_quote();
                            self.i += 2;
                        }
                        '`' => self.backtick(),
                        '$' if self.peek(1) == Some('(') => self.cmdsub(),
                        '$' if self.peek(1) == Some('{') => self.param(ParamCtx::Heredoc),
                        _ => self.i += 1,
                    }
                }
                self.i += 1;
            }
        }
    }
}

/// `NAME=…` / `NAME+=…` / `NAME[…]=…`（コマンドの先頭に並ぶ代入の語）か
fn is_assignment_word(text: &str) -> bool {
    let name_end = text
        .char_indices()
        .find(|&(k, c)| !(c == '_' || c.is_ascii_alphabetic() || (k > 0 && c.is_ascii_digit())))
        .map_or(text.len(), |(k, _)| k);
    if name_end == 0 {
        return false;
    }
    let mut rest = &text[name_end..];
    if rest.starts_with('[') {
        match rest.find(']') {
            Some(close) => rest = &rest[close + 1..],
            None => return false,
        }
    }
    rest.starts_with('=') || rest.starts_with("+=")
}

/// ファイル全体を語へ分ける
fn raw_words(src: &str) -> Vec<RawWord> {
    let mut lx = WordLexer::new(src);
    lx.list(false);
    lx.words
}

/// bash 3.2 が語を読む前に取り除く行継続（`\` + 改行）を除いた原文と、その各文字の原文の位置（Issue #2352）。
///
/// 3.2 の `shell_getc` は文字を読む段で `\` + 改行を読み飛ばすので、語の途中の継続は語を割らず
/// （`x\⏎{ a,b }` の `{` の前は空白ではない・`{1..\⏎3}` は `{1..3}`）、構文も継続を除いてから決まる
/// （`$\⏎(` は `$(`・`$\⏎'` は `$'`・`<\⏎<` は `<<`）。どこで取り除くかは `/bin/bash` 3.2.57 の
/// `declare -f`（保存された語）と実行結果で 1 つずつ確かめた:
/// - 取り除く: 語の地・`"…"` / `${ … }` / `$( … )` / バッククォートの中（バッククォートの中は `'…'` の中も）・
///   クォートされていないヒアドキュメントの本文・`$( … )` / `<( … )` の中のコメント（次の行までコメントになる）
/// - 残す: `'…'`（`"${ … }"` の中のものも）と `$'…'` の中（`$'a\⏎b'` は `\` と改行のまま解かれる）・
///   それ以外のコメント（`( … )` の中も行末で終わる）・クォートされたヒアドキュメントの本文・`\\` の直後の改行
///
/// 文脈は字句（`WordLexer`）が読む。取り除くと後ろの読みが変わる継続（語の途中・`$` や演算子の直後）は、
/// そこまでを取り除いてから読み直す（変わらないものはまとめて取り除く）。
fn join_continuations32(src: &str) -> (String, Vec<usize>) {
    let mut c: Vec<char> = src.chars().collect();
    let mut origin: Vec<usize> = (0..c.len()).collect();
    if !src.contains("\\\n") {
        return (src.to_string(), origin);
    }
    loop {
        let mut lx = WordLexer {
            c: c.clone(),
            ..WordLexer::new("")
        };
        lx.list(false);
        let mut joins = lx.joins;
        joins.sort_unstable();
        joins.dedup_by_key(|j| j.0);
        if joins.is_empty() {
            break;
        }
        let upto = joins
            .iter()
            .position(|&(_, safe)| !safe)
            .map_or(joins.len(), |k| k + 1);
        let drop: std::collections::BTreeSet<usize> = joins[..upto]
            .iter()
            .flat_map(|&(p, _)| [p, p + 1])
            .collect();
        (c, origin) = c
            .into_iter()
            .zip(origin)
            .enumerate()
            .filter(|(k, _)| !drop.contains(k))
            .map(|(_, kept)| kept)
            .unzip();
    }
    (c.into_iter().collect(), origin)
}

/// 正しい構文で読んだとき、語の中のその位置が**どのクォートにもコマンド置換にも入っていない**か
fn top_level_unquoted(word: &[char]) -> Vec<bool> {
    let mut top = vec![false; word.len()];
    let mut lx = WordLexer {
        c: word.to_vec(),
        ..WordLexer::new("")
    };
    while let Some(ch) = lx.peek(0) {
        let before = lx.i;
        match ch {
            '\\' => lx.i += 2,
            '\'' => lx.single(),
            '$' if lx.peek(1) == Some('\'') => {
                lx.i += 1;
                lx.ansi_c();
            }
            '"' => lx.dquote(),
            '`' => lx.backtick(),
            '$' if lx.peek(1) == Some('(') => lx.cmdsub(),
            '$' if lx.peek(1) == Some('{') => lx.param(ParamCtx::Bare),
            _ => {
                top[lx.i] = true;
                lx.i += 1;
            }
        }
        if lx.i == before {
            lx.i += 1;
        }
    }
    top
}

/// bash 3.2 の構文解析が語へかける `$'…'`（ANSI-C クォート）の置き換え（Issue #2304）。
///
/// 3.2 は `$'…'` を**波括弧展開より前に**、エスケープを解いた中身へ置き換える。波括弧展開
/// （`gobble32`）が見るのは置き換えた後の語なので、写しもそれを読む。どの文脈で置き換わり、
/// どう包まれるかは `/bin/bash` 3.2.57 の `declare -f`（保存された語）で 1 つずつ確かめた:
/// - 語の地・`${ … }` / `$( … )` の中: 単一引用符で包む（中の `'` は `'\''`。`$'\\{'` は `'\{'`）
/// - `"…"` の中の `${ … }`（その中の `$( … )` も）: 包まずに中身だけ（`"${U:-$'\"'}"` は `"${U:-"}"`）。
///   その中でも `"…"` に入ってからの `$( … )` は包む側へ戻る
/// - `"…"` の地・バッククォートの中・単一引用符の中: 置き換えない
///
/// 語は行継続（`\` + 改行）を取り除いた後のもの（`join_continuations32`。#2352）。残っている継続は
/// `'…'` / `$'…'` の中のもので、`'…'` はそのまま、`$'…'` は `\` と改行のまま解く（3.2 と同じ）。
///
/// 3.2 の読み方の癖も写す（`parse_matched_pair` の数え方）: 語の地の `$$` は 2 文字で読み飛ばす
/// （`$$'x'` は置き換えない）。`$( … )` は中の `${` を、`${ … }` は中の `$(` と `$` の付かない `{` を
/// 知らない（閉じの `)` / `}` を最初に見たところで閉じる）。`#` からのコメントは語の地の
/// `$( … )` の中でだけ読む。`$"…"` は 3.2 が `$` を落とすだけで、波括弧の読みは変わらないので写さない。
struct ParsedWord32 {
    c: Vec<char>,
    i: usize,
    out: Vec<char>,
    /// `out` の各文字の、原文の語の中での位置（名指しを原文の file:line へ戻す）
    origin: Vec<usize>,
}

impl ParsedWord32 {
    /// 語の原文を、3.2 の波括弧展開が見る文字列と各文字の原文の位置へ
    fn parse(word: &str) -> (String, Vec<usize>) {
        let mut p = ParsedWord32 {
            c: word.chars().collect(),
            i: 0,
            out: Vec::new(),
            origin: Vec::new(),
        };
        p.word();
        (p.out.into_iter().collect(), p.origin)
    }

    fn peek(&self, k: usize) -> Option<char> {
        self.c.get(self.i + k).copied()
    }

    /// 原文の `n` 文字をそのまま写す
    fn copy(&mut self, n: usize) {
        for _ in 0..n {
            if let Some(&ch) = self.c.get(self.i) {
                self.out.push(ch);
                self.origin.push(self.i);
                self.i += 1;
            }
        }
    }

    /// 語の地（`read_token_word`）
    fn word(&mut self) {
        while let Some(ch) = self.peek(0) {
            match (ch, self.peek(1)) {
                ('\\', _) | ('$', Some('$')) => self.copy(2),
                ('\'', _) => self.single(),
                ('"', _) => self.dquote(),
                ('`', _) => self.backtick(),
                ('$', Some('\'')) => self.ansi_c(true),
                ('$', Some(open @ ('(' | '{' | '['))) => {
                    self.copy(2);
                    self.group(open, false, open == '(');
                }
                _ => self.copy(1),
            }
        }
    }

    /// `'…'`（中の `\` はただの文字）
    fn single(&mut self) {
        self.copy(1);
        while let Some(ch) = self.peek(0) {
            self.copy(1);
            if ch == '\'' {
                return;
            }
        }
    }

    /// `"…"`。`$'` はただの文字。`$( … )` は包む側、`${ … }` / `$[ … ]` は包まない側
    fn dquote(&mut self) {
        self.copy(1);
        while let Some(ch) = self.peek(0) {
            match (ch, self.peek(1)) {
                ('\\', _) => self.copy(2),
                ('"', _) => {
                    self.copy(1);
                    return;
                }
                ('`', _) => self.backtick(),
                ('$', Some(open @ ('(' | '{' | '['))) => {
                    self.copy(2);
                    self.group(open, open != '(', false);
                }
                _ => self.copy(1),
            }
        }
    }

    /// `` `…` ``（中は置き換えない）
    fn backtick(&mut self) {
        self.copy(1);
        while let Some(ch) = self.peek(0) {
            match ch {
                '\\' => self.copy(2),
                '`' => {
                    self.copy(1);
                    return;
                }
                _ => self.copy(1),
            }
        }
    }

    /// `$(` / `${` / `$[` の中（開きは写してある）。`raw` = `$'…'` を包まずに置き換える。
    /// `comments` = 空白・改行の直後（と先頭）の `#` から行末までをコメントとして読む
    fn group(&mut self, open: char, raw: bool, comments: bool) {
        let close = match open {
            '(' => ')',
            '{' => '}',
            _ => ']',
        };
        let body = self.out.len();
        let mut depth = 1usize;
        let mut comment = false;
        while let Some(ch) = self.peek(0) {
            if comment {
                comment = ch != '\n';
                self.copy(1);
                continue;
            }
            match (ch, self.peek(1)) {
                ('#', _)
                    if comments
                        && (self.out.len() == body
                            || matches!(self.out.last(), Some(' ' | '\t' | '\n'))) =>
                {
                    comment = true;
                    self.copy(1);
                }
                ('\\', _) => self.copy(2),
                (c, _) if c == close => {
                    self.copy(1);
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                // `${ … }` は `$` の付かない `{` を数えない（3.2 の P_FIRSTCLOSE）
                (c, _) if c == open && open != '{' => {
                    self.copy(1);
                    depth += 1;
                }
                ('$', Some('{')) if open == '{' => {
                    self.copy(2);
                    depth += 1;
                }
                ('\'', _) => self.single(),
                ('"', _) => self.dquote(),
                ('`', _) => self.backtick(),
                ('$', Some('\'')) => self.ansi_c(!raw),
                _ => self.copy(1),
            }
        }
    }

    /// `$'…'`（`self.i` が `$`）。中身のエスケープを解き、`quote` なら単一引用符で包む。
    /// 閉じていなければ（3.2 では構文エラー）原文のまま写す
    fn ansi_c(&mut self, quote: bool) {
        let dollar = self.i;
        let mut end = dollar + 2;
        loop {
            match self.c.get(end) {
                None => {
                    self.copy(self.c.len() - self.i);
                    return;
                }
                // `\` はどの文字も 1 つ連れる（`\'` で閉じない）
                Some('\\') => end += 2,
                Some('\'') => break,
                Some(_) => end += 1,
            }
        }
        let body = ansi_c_decode32(&self.c[dollar + 2..end], dollar + 2);
        if quote {
            self.out.push('\'');
            self.origin.push(dollar);
        }
        for (ch, at) in body {
            if quote && ch == '\'' {
                self.out.extend(['\'', '\\', '\'', '\'']);
                self.origin.extend([at; 4]);
            } else {
                self.out.push(ch);
                self.origin.push(at);
            }
        }
        if quote {
            self.out.push('\'');
            self.origin.push(end);
        }
        self.i = end + 1;
    }
}

/// bash 3.2 の `ansicstr`（strtrans.c）の写し: `$'…'` の中身のエスケープを解く。各文字に原文の
/// 位置（エスケープなら `\` の位置）を添える。`/bin/bash` 3.2.57 で 1 つずつ確かめた: 3.2 に `\u` は
/// 無く、知らない `\X`（`\{` / `\$` / `\u` / `\8`）と数字の無い `\x` は `\` ごと残る。`\xHH` は 2 桁まで・
/// 8 進は 3 桁まで（下 8 ビット）。`\cX` は次の 1 文字を生で取る（`\c` で終われば `\` だけ）。
/// NUL（`\0` / `\x00` / `\400` / `\c@`）で残りが切れる
fn ansi_c_decode32(body: &[char], base: usize) -> Vec<(char, usize)> {
    let digits = |k: &mut usize, radix: u32, max: usize| -> Option<u32> {
        let mut v: Option<u32> = None;
        for _ in 0..max {
            let Some(d) = body.get(*k).and_then(|c| c.to_digit(radix)) else {
                break;
            };
            v = Some(v.unwrap_or(0) * radix + d);
            *k += 1;
        }
        v
    };
    let mut out = Vec::new();
    let mut k = 0;
    while k < body.len() {
        let at = base + k;
        let ch = body[k];
        k += 1;
        let Some(&e) = body.get(k).filter(|_| ch == '\\') else {
            out.push((ch, at));
            continue;
        };
        k += 1;
        let code = match e {
            'a' => 0x07,
            'b' => 0x08,
            'e' | 'E' => 0x1b,
            'f' => 0x0c,
            'n' => 0x0a,
            'r' => 0x0d,
            't' => 0x09,
            'v' => 0x0b,
            '\\' | '\'' | '"' | '?' => u32::from(e),
            '0'..='7' => {
                k -= 1;
                digits(&mut k, 8, 3).unwrap_or(0) & 0xff
            }
            'x' => match digits(&mut k, 16, 2) {
                Some(v) => v,
                None => {
                    out.extend([('\\', at), ('x', at + 1)]);
                    continue;
                }
            },
            'c' => match body.get(k) {
                Some(&x) => {
                    k += 1;
                    u32::from(x.to_ascii_uppercase()) & 0x1f
                }
                None => {
                    out.push(('\\', at));
                    continue;
                }
            },
            _ => {
                out.extend([('\\', at), (e, at + 1)]);
                continue;
            }
        };
        if code == 0 {
            break;
        }
        out.push((char::from_u32(code).unwrap_or('\u{fffd}'), at));
    }
    out
}

/// bash 3.2 の `brace_gobbler`（braces.c）の写し: `from` から `satisfy` を探す。
/// `start` = いま展開している文字列の先頭（3.2 の `brace_expand` は対の後ろを新しい文字列として
/// 再帰するので、「空白で囲まれた `{`」の判定の先頭（`!i`）はそこ。読み直しの位置ではない）。
///
/// **3.2 は `"…"` の中を「次の `"` まで」としか見ず、`$( … )` の入れ子を知らない**。
/// だから `"$(f "{a,b}")"` は内側の `"` で外側のクォートが閉じたと読み、`{a,b}` を
/// クォートの外と取り違える（4.0 以降は `"` の中の `$(` を読み飛ばすので起きない）。
///
/// 閉じの `}` を探すときは、深さ 0 の区切り（`,` か、直後が `}` でない `..`）を見るまで `}` を
/// 閉じにしない（braces.c の `commas`。#2301）。だから 3.2 は `{x}` の `}` を読み飛ばし、
/// 後ろの `,` と `}` まで 1 つの対にする（`"$(g "{\"a\":1}" "x,y}")"` が割れる）
fn gobble32(t: &[char], start: usize, from: usize, satisfy: char) -> Option<usize> {
    // braces.c の `brace_whitespace`（文字列の終わりも空白に数える）
    let ws = |c: Option<&char>| matches!(c, None | Some(' ' | '\t' | '\n'));
    let mut level = 0usize;
    let mut quoted: Option<char> = None;
    let mut commas = usize::from(satisfy != '}');
    let mut i = from;
    while i < t.len() {
        let c = t[i];
        if c == '\\' && matches!(quoted, None | Some('"') | Some('`')) {
            i += 2;
            continue;
        }
        if c == '$' && t.get(i + 1) == Some(&'{') && quoted != Some('\'') {
            // `${` は `\{` と同じく 2 文字を読み飛ばし、クォートの外なら深さを上げる
            i += 2;
            if quoted.is_none() {
                level += 1;
            }
            continue;
        }
        if let Some(q) = quoted {
            if c == q {
                quoted = None;
            }
            i += 1;
            continue;
        }
        if matches!(c, '"' | '\'' | '`') {
            quoted = Some(c);
            i += 1;
            continue;
        }
        if c == '$' && t.get(i + 1) == Some(&'(') {
            // クォートの外の `$( … )` は 3.2 も正しく読み飛ばす
            let mut lx = WordLexer {
                c: t.to_vec(),
                i,
                ..WordLexer::new("")
            };
            lx.cmdsub();
            i = lx.i;
            continue;
        }
        if c == satisfy && level == 0 && commas > 0 {
            // 空白で囲まれた `{`（と `{}`）は波括弧展開の始まりと見ない
            let lone = c == '{'
                && (i == start || ws(t.get(i - 1)))
                && (ws(t.get(i + 1)) || t.get(i + 1) == Some(&'}'));
            if !lone {
                return Some(i);
            }
        } else if c == '{' {
            level += 1;
        } else if c == '}' && level > 0 {
            level -= 1;
        } else if satisfy == '}'
            && level == 0
            && (c == ',' || (c == '.' && t.get(i + 1) == Some(&'.') && t.get(i + 2) != Some(&'}')))
        {
            commas += 1;
        }
        i += 1;
    }
    None
}

/// 3.2 の `legal_number`（general.c）: `strtoimax` が読める整数（先頭の空白・符号を許す）の後ろに
/// 空白（` ` / タブ）しか無い。何も読めなくても空白だけなら通る（3.2 の実装どおり）
fn legal_number32(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while b
        .get(i)
        .is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
    {
        i += 1;
    }
    let mut j = i;
    if b.get(j).is_some_and(|c| matches!(c, b'+' | b'-')) {
        j += 1;
    }
    let digits = j;
    while b.get(j).is_some_and(u8::is_ascii_digit) {
        j += 1;
    }
    if j > digits && s[i..j].parse::<i64>().is_err() {
        return false; // 桁あふれ（errno）
    }
    // 数字が 1 つも無ければ strtoimax は何も読まない（読み終わりの位置 = 先頭）
    let mut end = if j > digits { j } else { 0 };
    while b.get(end).is_some_and(|c| matches!(c, b' ' | b'\t')) {
        end += 1;
    }
    !s.is_empty() && end == b.len()
}

/// 3.2 がこの中身（`{` と `}` の間）を展開するか（braces.c の `brace_expand`）: エスケープされて
/// いない `,` があるか、連番（最初の `..` で左右に分け、左右とも整数か英字 1 文字。3.2 は刻み
/// `1..5..2` を知らない）
fn amble_expands32(amble: &[char]) -> bool {
    let mut i = 0;
    while i < amble.len() {
        match amble[i] {
            '\\' => i += 2,
            ',' => return true,
            _ => i += 1,
        }
    }
    let s: String = amble.iter().collect();
    let Some((a, b)) = s.split_once("..") else {
        return false;
    };
    let letter = |x: &str| x.len() == 1 && x.bytes().all(|c| c.is_ascii_alphabetic());
    !a.is_empty()
        && !b.is_empty()
        && ((legal_number32(a) && legal_number32(b)) || (letter(a) && letter(b)))
}

/// 語の中で bash 3.2 が波括弧展開する対（`{` と `}` の語の中の文字位置。いちばん外側の対だけ）。
/// クォートの外の意図した `{a,b}` も含む（実の `/bin/bash` との突き合わせ = #1931 が全体を見る）。
///
/// braces.c の `brace_expand` の写し: 閉じの見つかる最初の `{` を対とし、展開できる対なら
/// その後ろを新しい文字列として続きを探す。**展開できない対（`,` も正しい連番も無い）に
/// 当たったら、3.2 は語の残りを一切展開しない**（#2301。`"S{1..5..2}" "{a,b}"` の `{a,b}` は割れない）
fn brace32_pairs(word: &str) -> Vec<(usize, usize)> {
    let t: Vec<char> = word.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    'text: loop {
        // 閉じの無い `{` は読み飛ばして次の `{` を探す（3.2 の do-while）
        let mut i = start;
        let (open, close) = loop {
            let Some(open) = gobble32(&t, start, i, '{') else {
                break 'text;
            };
            match gobble32(&t, start, open + 1, '}') {
                Some(close) => break (open, close),
                None => i = open + 1,
            }
        };
        if !amble_expands32(&t[open + 1..close]) {
            break;
        }
        out.push((open, close));
        start = close + 1;
    }
    out
}

/// ファイルの中で、波括弧展開を受ける語（コマンド置換の中の語も）に bash 3.2 が展開する対
/// （ファイル先頭からの文字位置）。`misread_only` なら **3.2 だけが**展開するもの = 番犬が名指すもの:
/// 3.2 が展開する対のうち、正しく読めば `{` か `}` がクォートかコマンド置換の中に在るもの
/// （クォートの外の `{a,b}` は意図した展開なので返さない = 過大申告しない。`{x}"…,…}"` のように
/// クォートの外の `{` からクォートの中の `}` までを対にするものは返す）
fn brace32_file_pairs(src: &str, misread_only: bool) -> std::collections::BTreeSet<(usize, usize)> {
    // 語は行継続を取り除いてから読む（#2352）。位置はすべて原文の位置で持つ
    let (text, origin) = join_continuations32(src);
    let words = raw_words(&text);
    // 原文の各文字が、それを含むいちばん内側の語の中でクォートの外に在るか（正しく読んだとき）
    let top = misread_only.then(|| {
        let mut top = vec![false; src.chars().count()];
        let mut by_span = words.clone();
        by_span.sort_by_key(|w| std::cmp::Reverse(w.text.chars().count()));
        for w in &by_span {
            let chars: Vec<char> = w.text.chars().collect();
            for (k, t) in top_level_unquoted(&chars).into_iter().enumerate() {
                top[origin[w.start + k]] = t;
            }
        }
        top
    });
    let mut out = std::collections::BTreeSet::new();
    for w in outermost_words(words) {
        let at: Vec<usize> = origin[w.start..w.start + w.text.chars().count()].to_vec();
        brace32_word_pairs(&w, &at, top.as_deref(), &mut out);
    }
    out
}

/// 語の並びのうち、他の語の中（コマンド置換の中の語）に無いもの
fn outermost_words(mut words: Vec<RawWord>) -> Vec<RawWord> {
    words.sort_by_key(|w| (w.start, std::cmp::Reverse(w.text.chars().count())));
    let mut end = 0;
    words.retain(|w| {
        let outer = w.start >= end;
        if outer {
            end = w.start + w.text.chars().count();
        }
        outer
    });
    words
}

/// 1 語を 3.2 と同じ順に読む（#2304）: 構文解析が `$'…'` を置き換えた語（`ParsedWord32`）で対を探し、
/// 中のコマンド置換の語は、実行時と同じく**置き換えた後の**文字列から読み直して、同じことをする
/// （読み直しでもまた置き換わる）。`"${U:-$(show $'{a,b}')}"` は包まずに置き換わるので、実行時に
/// `show {a,b}` と読まれて割れる（`/bin/bash` 3.2.57 で確かめた。bash 5 は割らない）。
/// `at` = 語の各文字のファイル先頭からの位置（対の位置を原文へ戻す）。`misread_top` を渡すと
/// 3.2 だけが展開する対に絞る: 置き換えた語の中か、原文（`misread_top` = いちばん内側の語の中で
/// クォートの外か）のどちらかで `{` か `}` がクォートの外に無いもの（`$'{a,b}'` の中身が読み直しで
/// 語の地に出ても、原文ではクォートの中）
fn brace32_word_pairs(
    w: &RawWord,
    at: &[usize],
    misread_top: Option<&[bool]>,
    out: &mut std::collections::BTreeSet<(usize, usize)>,
) {
    let (text, origin) = ParsedWord32::parse(&w.text);
    let at: Vec<usize> = origin.iter().map(|&k| at[k]).collect();
    if w.brace_expanded {
        let mut found = brace32_pairs(&text);
        if let Some(top) = misread_top {
            let here = top_level_unquoted(&text.chars().collect::<Vec<char>>());
            found.retain(|&(o, c)| !here[o] || !here[c] || !top[at[o]] || !top[at[c]]);
        }
        out.extend(found.into_iter().map(|(open, close)| (at[open], at[close])));
    }
    // 中の語 = 置き換えた語を読み直した語のうち、この語そのもの（外側の語）を除いたもの。
    // 実行時の読み直しも行継続を取り除く（`"${U:-$(show $'{1..\⏎3}')}"` は包まずに置き換わった
    // `\` + 改行が `show {1..3}` と読まれる。#2352）
    let (text, joined) = join_continuations32(&text);
    let at: Vec<usize> = joined.iter().map(|&k| at[k]).collect();
    let words = raw_words(&text);
    let outer: Vec<(usize, String)> = outermost_words(words.clone())
        .into_iter()
        .map(|w| (w.start, w.text))
        .collect();
    let nested = words
        .into_iter()
        .filter(|w| !outer.iter().any(|(s, t)| *s == w.start && *t == w.text))
        .collect();
    for iw in outermost_words(nested) {
        let span = iw.start..iw.start + iw.text.chars().count();
        brace32_word_pairs(&iw, &at[span], misread_top, out);
    }
}

/// 1 ファイルぶんの違反（file:line で名指しする文言）
fn brace32_violations(rel: &str, src: &str) -> Vec<String> {
    let chars: Vec<char> = src.chars().collect();
    let lines: Vec<&str> = src.lines().collect();
    let line_of = |pos: usize| chars[..pos].iter().filter(|&&c| c == '\n').count() + 1;
    let mut out = Vec::new();
    let opens: std::collections::BTreeSet<usize> = brace32_file_pairs(src, true)
        .into_iter()
        .map(|(open, _)| open)
        .collect();
    for pos in opens {
        let line_no = line_of(pos);
        let exempt = lines.get(line_no - 1).is_some_and(|l| audited_exception(l))
            || line_no
                .checked_sub(2)
                .and_then(|k| lines.get(k))
                .is_some_and(|l| audited_exception(l));
        if !exempt {
            out.push(format!(
                "{rel}:{line_no}: \"$( … \"{{…,…}}\" … )\" の波括弧（`{{…,…}}` / `{{a..c}}`）を 3.2 が展開する: {}",
                lines.get(line_no - 1).map_or("", |l| l.trim())
            ));
        }
    }
    out
}

#[test]
fn コマンド置換の中のダブルクォートの波括弧はbash32で割れない() {
    let root = repo_root();
    let mut violations: Vec<String> = Vec::new();
    for path in shell_scripts() {
        let src = std::fs::read_to_string(&path).expect("読める .sh");
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        violations.extend(brace32_violations(&rel, &src));
    }
    assert!(
        violations.is_empty(),
        "macOS 同梱の bash 3.2（`/bin/bash` 3.2.57）は `\"$( … )\"` の中のダブルクォートの文字列を\n\
         クォートの外と取り違え、`{{…,…}}` / `{{a..c}}` を波括弧展開して語を割る\n\
         （`f \"$(g \"{{\\\"op\\\":\\\"x\\\",\\\"y\\\":1}}\")\"` の g は `\"op\":\"x\"` だけを受け取る）。\n\
         JSON は `jq -n --arg …` で組むこと（単一引用符でも、値の中の `{{…,…}}` は割れる）\n\
         （.agent/conventions.md「シェルスクリプトは macOS 同梱の bash 3.2 で通す」節。\n\
         監査して確かめた箇所だけ、その行か直前の行に `# tako:bash32-ok <理由>` で外せる）:\n{}",
        violations.join("\n")
    );
}

#[test]
fn 検査はbash32が割る形だけを違反とする() {
    let hits = |s: &str| brace32_violations("scripts/x.sh", &format!("{s}\n")).len();

    // #1924 で直した実物そのもの（3.2 では mcp_call が `"op":"copy_cancel"` だけを受け取った）
    assert_eq!(
        hits(
            r#"CANCEL="$(mcp_text "$(mcp_call "{\"op\":\"copy_cancel\",\"name\":\"${ID:-0}\"}")")""#
        ),
        1
    );
    assert_eq!(
        hits(r#"OUT="$(mcp_text "$(mcp_call "{\"op\":\"copy\",\"paths\":[\"$E/src/a.txt\"]}")")""#),
        1
    );
    // 直したあとの形（jq で組む）は割れない
    assert_eq!(
        hits(
            r#"CANCEL="$(mcp_text "$(mcp_call "$(jq -n -c --arg id "${ID:-0}" '{op:"copy_cancel",name:$id}')")")""#
        ),
        0
    );

    // 3.2 で割れる形（`/bin/bash` 3.2.57 で 1 つずつ確かめた。bash 5 ではどれも割れない）
    assert_eq!(hits(r#"echo "$(show "{a,b}")""#), 1);
    assert_eq!(hits(r#"x=$(wrap "$(show "{a,b}")")"#), 1); // 外側が代入でも内側の語は割れる
    assert_eq!(hits(r#"local x="$(show "{a,b}")""#), 1); // local / export の引数は代入ではない
    assert_eq!(hits(r#"export X="$(show "{a,b}")""#), 1);
    assert_eq!(hits(r#"arr=("$(show "{a,b}")")"#), 1); // 配列の要素は展開される
    assert_eq!(hits(r#"for i in "$(show "{a,b}")"; do :; done"#), 1);
    assert_eq!(hits(r#"[ "$(show "{a,b}")" = x ]"#), 1);
    assert_eq!(hits(r#"show > "$(echo "/dev/null{a,b}")""#), 1); // リダイレクト先も
    assert_eq!(hits(r#"echo "${U:-$(show "{a,b}")}""#), 1);
    assert_eq!(hits(r#"echo "$(show $(echo "{a,b}"))""#), 1); // 3.2 は `"` を数えるだけ
    assert_eq!(hits(r#"echo "$(show "x" "{a,b}")""#), 1);
    assert_eq!(hits(r#"echo "$(show "{1..3}")""#), 1); // 連番も
    assert_eq!(hits(r#"echo "$(show "{a..c}")""#), 1);
    assert_eq!(hits(r#"echo "$(show "{ a,b }")""#), 1);
    assert_eq!(hits("cat <<X\n$(printf '%s' \"$(show \"{a,b}\")\")\nX"), 1);
    // 3.2 は区切り（`,` / `..`）を見るまで `}` を閉じにしないので、`{x}` の `}` を読み飛ばして
    // 後ろの `,` と `}` まで 1 つの対にする（#2301。bash 5 はどちらも割れない）
    assert_eq!(hits(r#"f "$(show "{x}" ",}")""#), 1);
    assert_eq!(hits(r#"f "$(show "{\"a\":1}" "x,y}")""#), 1);
    // 3.2 は `$'…'` を波括弧展開より前に解いて `'…'` へ置き換える（#2304 の 4 行。`it's` の `'` で
    // 単一引用符へ入り、`$'` の `'` で閉じる = 置き換えた中身をクォートの外として読む）
    assert_eq!(hits(r#"f "$(show "it's")"$'\\{ Q3,R3 }'"#), 0); // `'\{ Q3,R3 }'` の `\{` で割れない
    assert_eq!(hits(r#"f "$(show "it's")"$'{Q3,R3}'"#), 1);
    assert_eq!(hits(r#"f "$(show "it's")"$'\"{Q3,}y'"#), 0); // `'"{Q3,}y'` の `"` で割れない
    assert_eq!(hits(r#"f "$(show "it's")"$'{Q3,}y'"#), 1);
    // `"…"` の中の `${ … }` では包まずに置き換わる。`$( … )` の中身は実行時に読み直されて割れる
    // （`show {a,b}`。bash 5 は割らない）・置き換えた `"` で外側の語が割れる（bash 5 も割る）
    assert_eq!(hits(r#"f "${U:-$(show $'{a,b}')}""#), 1);
    assert_eq!(hits(r#"f "${U:-$'\"{a,b}\"'}""#), 1);
    assert_eq!(hits(r#"f "${U:-$'{a,b}'}""#), 0);
    assert_eq!(hits(r#"f "$(show $'{a,b}')""#), 0); // `$( … )` の中は包まれる

    // 3.2 でも割れない形（過大申告しない）
    assert_eq!(hits(r#"x="$(show "{a,b}")""#), 0); // 素の代入は波括弧展開されない
    assert_eq!(hits(r#"x+="$(show "{a,b}")""#), 0);
    assert_eq!(hits(r#"V="$(show "{a,b}")" cmd"#), 0); // 前置の代入も
    assert_eq!(hits(r#"[[ "$(show "{a,b}")" == x ]]"#), 0);
    // `[[ ]]` の中の `( … )` はサブシェルではない（中の語も展開されず、`)` で閉じを取り違えない）
    assert_eq!(hits(r#"[[ ( "$(show "{a,b}")" == x ) ]]"#), 0);
    assert_eq!(
        hits(r#"x=$( [[ ( a == a ) ]] && echo "$(show "{a,b}")" )"#),
        1
    );
    assert_eq!(hits(r#"case "$(show "{a,b}")" in x) : ;; esac"#), 0);
    assert_eq!(hits(r#"cat <<< "$(show "{a,b}")""#), 0); // ヒアストリング
    assert_eq!(
        hits("cat <<X\n$(show \"{a,b}\")\n\"$(show \"{a,b}\")\"\nX"),
        0
    ); // 本文は語ではない
    assert_eq!(hits("cat <<'X'\necho \"$(show \"{a,b}\")\"\nX"), 0); // 別スクリプトの本文
    assert_eq!(hits(r#"echo $(show "{a,b}")"#), 0); // 外側がクォートされていない
    assert_eq!(hits(r#"echo "$(show '{a,b}')""#), 0); // 単一引用符
    assert_eq!(hits(r#"show "$(show '{"op":"x","y":1}')""#), 0); // 単一引用符の JSON
                                                                 // …ただし値の中の `{…,…}` は 3.2 が `"` を数えた結果クォートの外になって割れる
    assert_eq!(hits(r#"show "$(show '{"q":"{a,b}"}')""#), 1);
    assert_eq!(hits(r#"echo "$(show "{a}")""#), 0); // `,` も連番も無い
    assert_eq!(hits(r#"echo "$(show "{\"a\":1}")""#), 0);
    assert_eq!(hits(r#"echo "$(show "[{\"a\":1},{\"b\":2}]")""#), 0); // `,` が波括弧の外
    assert_eq!(hits(r#"echo "$(show "{1..5..2}")""#), 0); // 刻みつきの連番は 3.2 が知らない
    assert_eq!(hits(r#"f "$(show "S{1..5..2}" "{a,b}")""#), 0); // その対で語の残りも止まる（#2301）
    assert_eq!(hits(r#"echo "$(show "\{a,b}")""#), 0);
    assert_eq!(hits(r#"echo "$(show "{a\,b}")""#), 0);
    assert_eq!(hits(r#"echo "$(show "${U:-{a,b}}")""#), 0);
    assert_eq!(hits(r#"echo "$(show "it's {a,b}")""#), 0);
    assert_eq!(hits(r#"mkdir -p "$D"/{a,b}"#), 0); // クォートの外の展開は意図したもの
    assert_eq!(hits(r#"show {a,b}"$(show x)""#), 0);
    assert_eq!(hits(r#"# echo "$(show "{a,b}")""#), 0); // コメント
}

#[test]
fn 番犬は波括弧の取り違えをfile_lineで名指しする() {
    // 複数行のコマンドでも `{` の在る行を名指しする
    let src = "set -u\nOUT=\"$(mcp_text \\\n  \"$(mcp_call \"{\\\"op\\\":\\\"x\\\",\\\"y\\\":1}\")\")\"\n";
    let v = brace32_violations("scripts/x.sh", src);
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].starts_with("scripts/x.sh:3: "), "{v:?}");
    // 閉じていないクォート・末尾の `\` でも panic しない（構文エラーの .sh で番犬が落ちない）
    for broken in ["echo \"$(show \"{a,b}", "echo x\\", "a=(x 'y", "x=${a"] {
        let _ = brace32_violations("scripts/x.sh", broken);
    }
    // `$'…'` の置き換えで文字数と改行が変わっても、原文の位置を名指す（#2304。置き換えた後の
    // 位置で数えると、`$'\n…\n'` が `'…'` へ 7 文字縮んだぶん 2 行目へずれる）
    let src = "set -u\necho \"$(show $'\\n\\n\\n\\n\\n\\n'x\n\"{a,b}\")\"\n";
    let v = brace32_violations("scripts/x.sh", src);
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].starts_with("scripts/x.sh:3: "), "{v:?}");
    let src = "f $'\\x41\\n'\"$(show \"{a,b}\")\"\n";
    let open = src.chars().position(|c| c == '{').expect("{");
    let close = src.chars().position(|c| c == '}').expect("}");
    assert_eq!(
        brace32_file_pairs(src, true)
            .into_iter()
            .collect::<Vec<_>>(),
        vec![(open, close)]
    );
    // 1 行に 2 つあれば 2 件
    let v = brace32_violations(
        "scripts/x.sh",
        "echo \"$(show \"{a,b}\")\" \"$(show \"{c,d}\")\"\n",
    );
    assert_eq!(v.len(), 2, "{v:?}");
    // case の腕の `)` をコマンド置換の閉じと取り違えない（後ろの語も読める）
    let v = brace32_violations(
        "scripts/x.sh",
        "x=$(case \"$1\" in a) echo 1 ;; esac)\necho \"$(show \"{a,b}\")\"\n",
    );
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].starts_with("scripts/x.sh:2: "), "{v:?}");
    // 例外宣言は理由つきのときだけ効く
    let bad = "echo \"$(show \"{a,b}\")\"\n";
    assert!(brace32_violations(
        "scripts/x.sh",
        &format!("# tako:bash32-ok show は 1 語目しか見ない\n{bad}")
    )
    .is_empty());
    assert_eq!(
        brace32_violations("scripts/x.sh", &format!("# tako:bash32-ok\n{bad}")).len(),
        1
    );
}

#[test]
fn 語の字句解析は代入と展開されない文脈を読み分ける() {
    let words = |s: &str| -> Vec<(String, bool)> {
        raw_words(s)
            .into_iter()
            .map(|w| (w.text, w.brace_expanded))
            .collect()
    };
    let w = |t: &str, e: bool| (t.to_string(), e);
    // 代入はコマンドの先頭に並ぶ間だけ。コマンド名の後ろは引数
    assert_eq!(
        words(r#"A=1 B+="x y" cmd C=2"#),
        vec![
            w("A=1", false),
            w(r#"B+="x y""#, false),
            w("cmd", true),
            w("C=2", true)
        ]
    );
    // コマンド置換の中のコマンドも語へ分ける（外側の語は原文のまま 1 語）
    assert_eq!(
        words(r#"x="$(f "a b")""#),
        vec![
            w("f", true),
            w(r#""a b""#, true),
            w(r#"x="$(f "a b")""#, false)
        ]
    );
    // 配列代入は要素が語
    assert_eq!(
        words("a=(x \"y z\")"),
        vec![w("x", true), w("\"y z\"", true)]
    );
    // [[ ]] と case の対象・腕のパターンとヒアストリングは展開されない
    assert!(words(r#"[[ "$a" == b ]]"#).iter().all(|(_, e)| !e));
    assert_eq!(
        words("case \"$x\" in a|b) run ;; esac"),
        vec![
            w("case", true),
            w("\"$x\"", false),
            w("in", false),
            w("a", false),
            w("b", false),
            w("run", true),
            w("esac", false)
        ]
    );
    assert_eq!(
        words("cat <<< \"$x\" y"),
        vec![w("cat", true), w("\"$x\"", false), w("y", true)]
    );
    // $'…' の `\'` で閉じない・ヒアドキュメントの本文は語にならない
    assert_eq!(
        words(r"echo $'it\'s' x"),
        vec![w("echo", true), w(r"$'it\'s'", true), w("x", true)]
    );
    // `${ … }` の中の $'…' も（#2304）
    assert_eq!(
        words(r#"echo ${U:-$'it\'s'}"$(f "a b")" x"#),
        vec![
            w("echo", true),
            w("f", true),
            w(r#""a b""#, true),
            w(r#"${U:-$'it\'s'}"$(f "a b")""#, true),
            w("x", true)
        ]
    );
    assert_eq!(
        words("cat <<X\n\"q\" $(f)\nX\necho y\n"),
        vec![w("cat", true), w("f", true), w("echo", true), w("y", true)]
    );
}

#[test]
fn ansi_cクォートの置き換えはbash32の構文解析を写す() {
    // (語の原文, 3.2 が保存する語)。`/bin/bash` 3.2.57 の `g() { f <語>; }; declare -f g` で 1 つずつ採った
    let cases: &[(&str, &str)] = &[
        // 語の地: 解いて単一引用符で包む（中の `'` は `'\''`）
        (r"$'a\'b'", r"'a'\''b'"),
        (r"$'\\{'", r"'\{'"),
        (r#"$'\"'"#, r#"'"'"#),
        ("$''", "''"),
        ("$'\\n'x", "'\n'x"),
        (r"$'a\0b{c,d}'", "'a'"), // NUL で切れる
        (r"$'z\x7b,\x7d'", "'z{,}'"),
        (r"$'\c\''", "'\u{1c}'\\'''"),
        (r"$'\q\u\x\8\cI\101\x41g'", "'\\q\\u\\x\\8\tAAg'"), // 知らないエスケープは `\` ごと残る
        // 語の地の `$$` は 2 文字で読み飛ばす・`\$` は置き換えない
        (r#"$$'\"'"#, r#"$$'\"'"#),
        (r#"$$$'\"'"#, r#"$$'"'"#),
        (r#"\$'\"'"#, r#"\$'\"'"#),
        // `${ … }` / `$( … )` の中も包む（`$( … )` の中の `$$` は読み飛ばさない）
        (r#"${U:-$'\"'}"#, r#"${U:-'"'}"#),
        (r#""$(show $'a\'b' $'\"')""#, r#""$(show 'a'\''b' '"')""#),
        (r#""$(show $$'\"' \$'\"')""#, r#""$(show $'"' \$'\"')""#),
        (r"$(( $'1' + 1 ))", "$(( '1' + 1 ))"),
        (r"$[1+$'\x32']", "$[1+'2']"),
        (r#""$(show $[1+$'\x32'])""#, r#""$(show $[1+'2'])""#),
        (r#""$( (show $'\"') )""#, r#""$( (show '"') )""#),
        (
            r#""$(show 'it'"'"'s' $'\"')""#,
            r#""$(show 'it'"'"'s' '"')""#,
        ),
        // `"…"` の地・バッククォートの中は置き換えない
        (r#""x$'\"'y""#, r#""x$'\"'y""#),
        (r#""$(show "$'\"'")""#, r#""$(show "$'\"'")""#),
        (r#"`show $'\"'`"#, r#"`show $'\"'`"#),
        (r#""${U:-"$'\"'"}""#, r#""${U:-"$'\"'"}""#),
        // `"…"` の中の `${ … }`（その中の `$( … )` も）は包まない。`"…"` に入ってからの `$(` は包む
        (r#""${U:-$'\"'}""#, r#""${U:-"}""#),
        (r#""$[1+$'\x32']""#, r#""$[1+2]""#),
        (r#""${U:-$'\''}""#, r#""${U:-'}""#),
        (r#""${U:-$'\"'$'\"'}""#, r#""${U:-""}""#),
        (r#""$(show "${U:-$'\"'}")""#, r#""$(show "${U:-"}")""#),
        (r#""${U:-$(show $'\"')}""#, r#""${U:-$(show ")}""#),
        (r#""${U:-${V:-x}$'\"'}""#, r#""${U:-${V:-x}"}""#),
        (r#""${U:-"$(show $'\"')"}""#, r#""${U:-"$(show '"')"}""#),
        // `${ … }` は `$` の付かない `{` と `$(` を、`$( … )` は `${` を知らない（最初の閉じで閉じる）
        (r#""${U:-{a}$'\"'}""#, r#""${U:-{a}$'\"'}""#),
        (r#""${U:-$(echo })$'\"'}""#, r#""${U:-$(echo })$'\"'}""#),
        (r#""$(echo ${U:-)}$'\"')""#, r#""$(echo ${U:-)}$'\"')""#),
        // コメントは語の地の `$( … )` の中で、先頭か空白・改行の直後の `#` から
        (
            "$(show x\n  # it's $'\\\"' (x\n  $'\\\"')",
            "$(show x\n  # it's $'\\\"' (x\n  '\"')",
        ),
        ("$(# $'\\\"'\nshow $'\\\"')", "$(# $'\\\"'\nshow '\"')"),
        (r#"$(show x#y $'\"')"#, r#"$(show x#y '"')"#),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|&(word, want)| {
            let (got, origin) = ParsedWord32::parse(word);
            assert_eq!(origin.len(), got.chars().count(), "{word}");
            (got != want).then(|| format!("{word:?}\n  3.2: {want:?}\n  写し: {got:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    // 各文字の原文の位置（解いた文字はエスケープの `\`・包む `'` は `$` と閉じの `'`）
    let (got, origin) = ParsedWord32::parse(r"$'a\'b'{x}");
    assert_eq!(got, r"'a'\''b'{x}");
    assert_eq!(origin, vec![0, 2, 3, 3, 3, 3, 5, 6, 7, 8, 9]);
    // 閉じていない `$'…'`（3.2 では構文エラー）は原文のまま・panic しない
    for broken in [r"$'abc", r"$'a\'", "\"${U:-$'x", "$(show $'"] {
        assert_eq!(ParsedWord32::parse(broken).0, broken);
    }
}

/// 実の bash でその本文を関数にして `declare -f` で保存された形（構文の誤りなら None）
fn bash_declare(bash: &str, body: &str) -> Option<String> {
    let out = clean_bash(bash)
        .args(["-c", &format!("g() {{\n{body}\n}}\ndeclare -f g")])
        .output()
        .ok()?;
    let saved = String::from_utf8_lossy(&out.stdout).into_owned();
    (out.status.success() && !saved.is_empty()).then_some(saved)
}

#[test]
fn 行継続はbash32が語を読む前に取り除く() {
    // (原文, 3.2 が行継続を取り除いた後)。`/bin/bash` 3.2.57 の `declare -f` と実行結果で 1 つずつ確かめた
    let cases: &[(&str, &str)] = &[
        // 取り除く: 語の地・`"…"`・`$( … )`・`${ … }`・バッククォートの中（その中の `'…'` も）
        ("f a\\\nb", "f ab"),
        ("f \"a\\\nb\"", "f \"ab\""),
        ("f $(echo a\\\nb)", "f $(echo ab)"),
        ("f \"$(echo a\\\nb)\"", "f \"$(echo ab)\""),
        ("f ${U:-a\\\nb}", "f ${U:-ab}"),
        ("f \"${U:+a\\\nb}\"", "f \"${U:+ab}\""),
        ("f `echo a\\\nb`", "f `echo ab`"),
        ("f `echo 'a\\\nb'`", "f `echo 'ab'`"),
        ("f \"$(f \"it's \\\nx\")\"", "f \"$(f \"it's x\")\""),
        ("x=a\\\nb", "x=ab"),
        ("a=(x\\\ny \"p\\\nq\")", "a=(xy \"pq\")"),
        ("f $(( 1 +\\\n2 ))", "f $(( 1 +2 ))"),
        // 残す: `'…'`（`$( … )` / `${ … }` / `"${ … }"` の中も）と `$'…'` の中・`\\` の直後の改行
        ("f 'a\\\nb'", "f 'a\\\nb'"),
        ("f $'a\\\nb'", "f $'a\\\nb'"),
        ("f $(echo 'a\\\nb')", "f $(echo 'a\\\nb')"),
        ("f \"$(echo 'a\\\nb')\"", "f \"$(echo 'a\\\nb')\""),
        ("f $(echo $'a\\\nb')", "f $(echo $'a\\\nb')"),
        ("f ${U:+'a\\\nb'}", "f ${U:+'a\\\nb'}"),
        ("f \"${U:+'a\\\nb'}\"", "f \"${U:+'a\\\nb'}\""),
        ("f \"${U:+$'a\\\nb'}\"", "f \"${U:+$'a\\\nb'}\""),
        ("f a\\\\\nf b", "f a\\\\\nf b"),
        // 取り除くと構文が変わる: `$\⏎(` は `$(`・`$\⏎{` は `${`・`$\⏎'` は `$'`・演算子・予約語
        ("f $\\\n(echo x)", "f $(echo x)"),
        ("f $\\\n{U}", "f ${U}"),
        ("f $\\\n'a\\tb'", "f $'a\\tb'"),
        ("case a in a) f A ;\\\n; esac", "case a in a) f A ;; esac"),
        ("true &\\\n& f and", "true && f and"),
        ("i\\\nf true; then f kw; fi", "if true; then f kw; fi"),
        ("f x\\\n#y", "f x#y"), // 語の途中の `#` はコメントではない
        // …取り除いた後の文脈で残りを読む（素朴にすべて取り除くと `'…'` の中のものまで消える）
        ("f $\\\n'a\\\nb'", "f $'a\\\nb'"),
        ("f \"$\\\n(echo 'a\\\nb')\"", "f \"$(echo 'a\\\nb')\""),
        // コメント: `$( … )` / `<( … )` の中は次の行まで続く・それ以外は行末で終わる
        ("f $(echo a # c \\\necho b)", "f $(echo a # c echo b)"),
        ("f <(echo a # c \\\necho b)", "f <(echo a # c echo b)"),
        ("f a # c \\\nf b", "f a # c \\\nf b"),
        ("( echo a # c \\\necho b )", "( echo a # c \\\necho b )"),
        ("{ echo a # c \\\necho b; }", "{ echo a # c \\\necho b; }"),
        ("f x \\\n#y\nf z", "f x #y\nf z"),
        // ヒアドキュメント: クォートされていない本文は取り除く（次の行は区切りと比べない）
        ("cat <<X\nab\\\ncd\nX", "cat <<X\nabcd\nX"),
        ("cat <<X\nab\\\nX\nX", "cat <<X\nabX\nX"),
        ("cat <<'X'\nab\\\ncd\nX", "cat <<'X'\nab\\\ncd\nX"),
        ("cat <\\\n<X\nab\\\ncd\nX", "cat <<X\nabcd\nX"),
        ("cat <\\\n<'X'\nab\\\ncd\nX", "cat <<'X'\nab\\\ncd\nX"),
        ("cat <<E\\\nOF\nab\\\ncd\nEOF", "cat <<EOF\nabcd\nEOF"),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|&(src, want)| {
            let (got, origin) = join_continuations32(src);
            // 各文字の原文の位置は、原文のその文字を指す
            let chars: Vec<char> = src.chars().collect();
            assert_eq!(origin.len(), got.chars().count(), "{src:?}");
            assert!(
                got.chars().zip(&origin).all(|(ch, &k)| chars[k] == ch),
                "{src:?} → {origin:?}"
            );
            (got != want).then(|| format!("{src:?}\n  3.2: {want:?}\n  写し: {got:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // 継続が無ければ原文のまま・閉じていないクォートや末尾の `\` でも panic しない
    assert_eq!(
        join_continuations32("echo \"$(show \"{a,b}\")\"\n").0,
        "echo \"$(show \"{a,b}\")\"\n"
    );
    for broken in ["echo \"a\\\n", "echo 'a\\\n", "echo $(a\\\n", "x\\", "\\\n"] {
        let _ = join_continuations32(broken);
    }

    // 実の 3.2 で、表の「取り除いた後」が原文と同じ形で保存されることを確かめる。残す継続は、
    // 素朴にすべて取り除いたものとは保存の形が変わる（= 3.2 が本当に残している）ことも確かめる
    let bash = std::env::var(BASH32_ENV)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/bin/bash".to_string());
    match bash32_gate(cfg!(target_os = "macos"), &bash, bash_version(&bash)) {
        Bash32Gate::Run => {}
        Bash32Gate::Skip(reason) => {
            eprintln!("skip: {reason}");
            return;
        }
        Bash32Gate::Fail(reason) => panic!("{reason}"),
    }
    let mut differ = Vec::new();
    for &(src, want) in cases {
        let saved = bash_declare(&bash, src);
        if saved != bash_declare(&bash, want) {
            differ.push(format!("{src:?}: 取り除いた後 {want:?} と保存の形が違う"));
        }
        let naive = src.replace("\\\n", "");
        if naive != want && saved == bash_declare(&bash, &naive) {
            differ.push(format!(
                "{src:?}: 残すはずの継続を取り除いた {naive:?} と保存の形が同じ"
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "表が実の bash 3.2（{bash}）と食い違う:\n{}",
        differ.join("\n")
    );
}

#[test]
fn 番犬は行継続を取り除いた語をfile_lineで名指しする() {
    // (番犬, 本文, 名指しの先頭 = 無ければ None)。3.2 は行継続を取り除いてから読む（`/bin/bash` 3.2.57 で
    // 確かめた）ので、番犬も取り除いた語で判じ、名指すのは原文の行
    type Check = fn(&str, &str) -> Vec<String>;
    let brace: Check = brace32_violations;
    let pipe: Check = pipefail_early_quit_violations;
    let rm: Check = rm_var_violations;
    let cases: &[(Check, &str, Option<&str>)] = &[
        // 波括弧（#1924）: `{` の前は `x`（空白ではない）・連番・`$\⏎(` は `$(`
        (
            brace,
            "echo \"$(show \"x\\\n{ a,b }\")\"\n",
            Some("scripts/x.sh:2: "),
        ),
        (
            brace,
            "echo \"$(show \"\\\n{ a,b }\")\"\n",
            Some("scripts/x.sh:2: "),
        ),
        (
            brace,
            "echo \"$(show \"{1..\\\n3}\")\"\n",
            Some("scripts/x.sh:1: "),
        ),
        (
            brace,
            "echo \"$\\\n(show \"{a,b}\")\"\n",
            Some("scripts/x.sh:2: "),
        ),
        // 包まずに置き換わった `$'…'` の中の継続は、実行時の読み直しで取り除かれる（`show {1..3}`）
        (
            brace,
            "f \"${U:-$(show $'{1..\\\n3}')}\"\n",
            Some("scripts/x.sh:1: "),
        ),
        (
            brace,
            "set -u\necho \\\n  \"$(show \\\n  \"x\\\n{ a,b }\")\"\n",
            Some("scripts/x.sh:5: "),
        ),
        // `'…'` / `$'…'` の中の継続は残る（`{` の前は改行 = 空白なので展開の始まりにならない）
        (brace, "f \"$(show \"it's\")\"'x\\\n{ a,b }'\n", None),
        (brace, "f \"$(show \"it's\")\"$'x\\\n{ a,b }'\n", None),
        // pipefail（#1633 / #2272）: 段のコマンド名（`head\⏎  -1` は head）
        (
            pipe,
            "set -euo pipefail\n# c\nx=$(cmd \\\n  | head\\\n  -1)\n",
            Some("scripts/x.sh:3: cmd … | head・set -e の下の x=$( … )"),
        ),
        (
            pipe,
            "set -o pipefail\nif cmd | grep\\\n  -q x; then :; fi\n",
            Some("scripts/x.sh:2: cmd … | grep -q"),
        ),
        // rm（#2306）: コマンド名と引数。後始末の文字列（`'…'` の中で残った継続）は trap が走るときの
        // 読み直しで取り除かれる
        (
            rm,
            "set -u\nrm\\\n  -rf \"$d/x\"\n",
            Some("scripts/x.sh:2: rm の \"$d/x\" は $d が空だと /x を指す"),
        ),
        (
            rm,
            "set -u\n\nrm -rf \"$d\\\n/x\"\n",
            Some("scripts/x.sh:3: rm の \"$d/x\" は $d が空だと /x を指す"),
        ),
        (
            rm,
            "trap 'rm -rf \"$D\\\n/x\"' EXIT\n",
            Some("scripts/x.sh:1: rm の \"$D/x\" は $D が空だと /x を指す"),
        ),
        (rm, "rm -rf '$d\\\n/x'\n", None),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|&(check, body, want)| {
            let got = check("scripts/x.sh", body);
            let ok = match want {
                Some(head) => got.len() == 1 && got[0].starts_with(head),
                None => got.is_empty(),
            };
            (!ok).then(|| {
                format!(
                    "{body:?}\n  名指すべき: {}\n  名指した: {got:?}",
                    want.map_or("（なし）".to_string(), |h| format!("{h}…"))
                )
            })
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "行継続を取り除いて読んだ名指しと合わない（join_continuations32 を通す番犬。#2352）:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn 二重引用符の中の展開の単一引用符はbash32の構文解析を写す() {
    // (行, 写しの語 = いちばん外側の語, 3.2 の出力)。出力は `/bin/bash` 3.2.57 で `set -f +B`・
    // `f() { printf '<%s>' "$@"; }`・`N=xay` の下で 1 行ずつ採った（5.3.15 も同じ）。
    // `"…"` の中の `${ … }` の `'…'` / `$'…'` は、演算子（`:-` / `:+` / `#` / `%` / `/`）を問わず構文解析では
    // 引用符（中の `}` / `"` / 空白で `${ … }` も語も閉じない。`'…'` の中の `\` はエスケープしない）。
    // 実行時の展開では `'` はただの文字で、中の `$( … )` は走る。語の地の `${ … }` は前から同じ（#2304）。
    // ヒアドキュメントの本文は区切りの行で先に切られる（対にならない `'` があっても後ろのコマンドは走る）
    let cases: &[(&str, &[&str], &str)] = &[
        (
            "f \"${U:-it's}\" x \"it's}\"",
            &["f", "\"${U:-it's}\" x \"it's}\""],
            "<it's} x it's>",
        ),
        (
            "f \"${N:+it's}\" x \"it's}\"",
            &["f", "\"${N:+it's}\" x \"it's}\""],
            "<it's} x it's>",
        ),
        (
            "f \"${N#it's}\" x \"it's}\" y",
            &["f", "\"${N#it's}\" x \"it's}\"", "y"],
            "<xay><y>",
        ),
        (
            "f \"${N%it's}\" x \"it's}\" y",
            &["f", "\"${N%it's}\" x \"it's}\"", "y"],
            "<xay><y>",
        ),
        (
            "f \"${N/it's}\" x \"it'/b}\" y",
            &["f", "\"${N/it's}\" x \"it'/b}\"", "y"],
            "<xay><y>",
        ),
        // 割れない語の中の波括弧（`set +B` なのでそのまま。3.2 の `brace_gobbler` はクォートの外と読む）
        (
            "f \"${U:-a'}\" {Q1,R1} \"'b}\"",
            &["f", "\"${U:-a'}\" {Q1,R1} \"'b}\""],
            "<a'} {Q1,R1} 'b>",
        ),
        // `'…'` の中の `"` で外側の `"` を閉じない
        (
            "f \"${U:-'\"'}\" x",
            &["f", "\"${U:-'\"'}\"", "x"],
            "<''><x>",
        ),
        (
            "f \"${U:-'}'}\" x",
            &["f", "\"${U:-'}'}\"", "x"],
            "<'}'><x>",
        ),
        (
            "f \"${U:-'a\\'}\" x",
            &["f", "\"${U:-'a\\'}\"", "x"],
            "<'a\\'><x>",
        ),
        // `$'…'` も引用符（3.2 は解いた中身へ包まずに置き換える = `"${U:-}" x "}"`。#2304）
        (
            "f \"${U:-$'}\" x \"'}\"",
            &["f", "\"${U:-$'}\" x \"'}\""],
            "< x }>",
        ),
        // `"…"` は前から入れ子のクォート
        (
            "f \"${U:-\"}\"}\" x",
            &["f", "\"${U:-\"}\"}\"", "x"],
            "<}><x>",
        ),
        // `'…'` の中の `$( … )` は実行時に走る
        (
            "f \"${U:-'$(echo }\" x \")'}\"",
            &["f", "\"${U:-'$(echo }\" x \")'}\""],
            "<'} x '>",
        ),
        // 語の地の `${ … }` の `'…'` / `$'…'` / `"…"`
        (
            "f ${U:-'}\" x \"'} y",
            &["f", "${U:-'}\" x \"'}", "y"],
            "<}\" x \"><y>",
        ),
        (
            "f ${U:-$'a\\'}'} y",
            &["f", "${U:-$'a\\'}'}", "y"],
            "<a'}><y>",
        ),
        ("f ${U:-\"}\"} y", &["f", "${U:-\"}\"}", "y"], "<}><y>"),
        // ヒアドキュメントの本文の `'` は区切りを越えない
        (
            "f a <<X\n${U:-it's} z\nX\nf b",
            &["f", "a", "f", "b"],
            "<b>",
        ),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|&(line, want, _)| {
            let got: Vec<String> = outermost_words(raw_words(line))
                .into_iter()
                .map(|w| w.text)
                .collect();
            (got != want).then(|| format!("{line:?}\n  3.2: {want:?}\n  写し: {got:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // 閉じていない `'…'` / `$'…'` / その中の `$(` やバッククォートでも panic しない
    for broken in [
        "f \"${U:-'",
        "f \"${U:-'$(echo",
        "f \"${U:-'`x",
        "f \"${U:-$'a\\'",
        "f \"${U:-'\\",
    ] {
        let _ = raw_words(broken);
        let _ = brace32_file_pairs(broken, true);
    }
    // 表の出力が語の数と合う（1 行のものだけ。ヒアドキュメントの行は展開の誤りで `f a` が走らない）
    for &(line, want, out) in cases {
        if !line.contains('\n') {
            assert_eq!(
                out.matches('<').count(),
                want.iter().filter(|w| **w != "f").count(),
                "{line:?}"
            );
        }
    }

    // 実の 3.2 で、表の出力を確かめる
    let bash = std::env::var(BASH32_ENV)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/bin/bash".to_string());
    match bash32_gate(cfg!(target_os = "macos"), &bash, bash_version(&bash)) {
        Bash32Gate::Run => {}
        Bash32Gate::Skip(reason) => {
            eprintln!("skip: {reason}");
            return;
        }
        Bash32Gate::Fail(reason) => panic!("{reason}"),
    }
    let lines: Vec<String> = cases.iter().map(|c| c.0.to_string()).collect();
    let outputs = bash_eval_outputs(
        &bash,
        "set -f +B\nf() { printf '<%s>' \"$@\"; }\nN=xay\n",
        &lines,
    )
    .expect("3.2 の出力");
    let differ: Vec<String> = cases
        .iter()
        .zip(&outputs)
        .filter(|((_, _, want), got)| got != want)
        .map(|((line, _, want), got)| format!("{line:?}\n  表: {want:?}\n  3.2: {got:?}"))
        .collect();
    assert!(
        differ.is_empty(),
        "表が実の bash 3.2（{bash}）と食い違う:\n{}",
        differ.join("\n")
    );
}

#[test]
fn 番犬は二重引用符の中の展開の単一引用符をbash32と同じに読む() {
    // (番犬, 本文, 名指しの先頭 = 無ければ None)。`"${ … }"` の `'…'` / `$'…'` の中の `}" ` で語は割れない
    // （`二重引用符の中の展開の単一引用符はbash32の構文解析を写す` の表）。割れたと読むと、波括弧は見逃し、
    // パイプラインと rm の引数は在るものを見失うか無いものを名指す（#2378）
    type Check = fn(&str, &str) -> Vec<String>;
    let brace: Check = brace32_violations;
    let pipe: Check = pipefail_early_quit_violations;
    let rm: Check = rm_var_violations;
    let cases: &[(Check, &str, Option<&str>)] = &[
        // 波括弧（#1924）: 3.2 は 1 語のまま `{a,b}` をクォートの外と読んで展開する（5.3 も）
        (
            brace,
            "f \"${U:-'}\" {a,b} \"'}\"\n",
            Some("scripts/x.sh:1: "),
        ),
        (
            brace,
            "f \"${U:-$'}\" {a,b} \"'}\"\n",
            Some("scripts/x.sh:1: "),
        ),
        // 外側の `"` を閉じた後の語の地の `{a,b}` は意図した展開
        (brace, "f \"${U:-'\"'}\"{a,b}\n", None),
        // pipefail（#1633）: `'"'` の後ろのパイプラインは在る・`'}" | … "'` の中のものは無い
        (
            pipe,
            "set -o pipefail\nif f \"${U:-'\"'}\" | grep -q x; then :; fi\n",
            Some("scripts/x.sh:2: f … | grep -q"),
        ),
        (
            pipe,
            "set -o pipefail\nif f \"${U:-'}\" | grep -q x \"'}\"; then :; fi\n",
            None,
        ),
        // rm（#2306）: `'"'` の後ろの引数は別の語・`'}" "$d/'` の中のものは既定値の中
        (
            rm,
            "set -u\nrm -rf \"${D:-'\"'}\" \"$d/x\"\n",
            Some("scripts/x.sh:2: rm の \"$d/x\" は $d が空だと /x を指す"),
        ),
        (rm, "set -u\nrm -rf \"${D:-'}\" \"$d/'}\"\n", None),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|&(check, body, want)| {
            let got = check("scripts/x.sh", body);
            let ok = match want {
                Some(head) => got.len() == 1 && got[0].starts_with(head),
                None => got.is_empty(),
            };
            (!ok).then(|| {
                format!(
                    "{body:?}\n  名指すべき: {}\n  名指した: {got:?}",
                    want.map_or("（なし）".to_string(), |h| format!("{h}…"))
                )
            })
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "`\"${{ … }}\"` の中の `'…'` を 3.2 と同じに読んだ名指しと合わない（WordLexer::param。#2378）:\n{}",
        wrong.join("\n")
    );
}

// ---------------------------------------------------------------------------
// 波括弧の写しを実の bash 3.2 と突き合わせる（Issue #1931）
// ---------------------------------------------------------------------------
//
// 上の写し（`join_continuations32` / `raw_words` / `ParsedWord32` / `gobble32` / `amble_expands32` /
// `brace32_pairs` / `top_level_unquoted`）は 3.2 の `braces.c` を読んで書いたもので（`$'…'` の置き換え =
// `ParsedWord32` と行継続の取り除き = `join_continuations32` は実物の `declare -f` で確かめた。
// #2304 / #2352）、PR #1929 では乱数の語 48,000 通りを実の `/bin/bash` に通して確かめた。
// その差分試験の常設版: 固定の種で組んだ語を `/bin/bash`（3.2）へ `set +B`（波括弧展開
// なし）と `set -B` の 2 回通し、波括弧ごとの目印が出力から消えたか（= 3.2 が展開したか）を
// 写しの読みと 1 つずつ比べる。bash 5 は要らない（正しい読みは語を組むときに分かっている）。

/// 突き合わせに使う bash 3.2 の場所を差し替える env（既定 `/bin/bash`）。
/// 3.2 を自分で建てた環境で回す・「3.2 が無い」を注入して門を確かめるときに使う
const BASH32_ENV: &str = "TAKO_TEST_BASH32";

/// 突き合わせの門の判定
#[derive(Debug, PartialEq, Eq)]
enum Bash32Gate {
    Run,
    /// 3.2 の bash が無い OS（Linux / Windows）。理由を出して飛ばす
    Skip(String),
    /// macOS なのに 3.2 が使えない。黙って緑にせず落とす
    Fail(String),
}

/// 門（純関数）。`probe` = `bash` の `$BASH_VERSION`、または起動できなかった理由。
/// macOS は `/bin/bash` 3.2 を必ず同梱する（SIP の下で差し替えられない）ので、使えなければ
/// 飛ばさずに落とす。CI の macOS で突き合わせが黙って消えないため（#2106 の門と同じ考え）
fn bash32_gate(on_macos: bool, bash: &str, probe: Result<String, String>) -> Bash32Gate {
    let reason = match probe {
        Ok(v) if v.starts_with("3.2.") => return Bash32Gate::Run,
        Ok(v) => format!("{bash} は bash {v}（3.2 ではない）"),
        Err(e) => format!("{bash} を起動できない（{e}）"),
    };
    if on_macos {
        Bash32Gate::Fail(format!(
            "波括弧の写しを実の bash 3.2 と突き合わせられない: {reason}。macOS は /bin/bash 3.2 を\n\
             同梱するので飛ばさない（#1931）。別の 3.2 を使うなら {BASH32_ENV}=<path> で指す"
        ))
    } else {
        Bash32Gate::Skip(format!(
            "{reason}。3.2 の bash が無い OS なので波括弧の写しの突き合わせを飛ばす\n\
             （macOS の CI で回る。3.2 を建てたなら {BASH32_ENV}=<path> で指す。#1931）"
        ))
    }
}

/// 起動ファイル（`BASH_ENV`）・利用者のロケール・HOME を持ち込まない bash
fn clean_bash(bash: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(bash);
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null());
    cmd
}

fn bash_version(bash: &str) -> Result<String, String> {
    let out = clean_bash(bash)
        .args(["-c", "printf %s \"$BASH_VERSION\""])
        .output()
        .map_err(|e| e.to_string())?;
    let v = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        return Err(format!("終了コード {}", out.status));
    }
    if v.is_empty() {
        return Err("$BASH_VERSION が空（bash ではない）".to_string());
    }
    Ok(v)
}

/// 突き合わせる波括弧の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BraceKind {
    Comma,
    TrailingComma,
    LeadingComma,
    NoComma,
    EscapedComma,
    /// `{ a,b }`（空白で囲まれた `{` は展開の始まりにならない。クォートの中にだけ置く）
    Spaced,
    SeqNum,
    SeqAlpha,
    /// 刻みつき（3.2 は知らない）
    SeqStep,
    SeqNeg,
    /// 連番の中の行継続（`{1..\⏎3}`。3.2 は取り除いてから `{1..3}` と読む。#2352）
    SeqSplit,
}

const BRACE_KINDS: &[BraceKind] = &[
    BraceKind::Comma,
    BraceKind::TrailingComma,
    BraceKind::LeadingComma,
    BraceKind::NoComma,
    BraceKind::EscapedComma,
    BraceKind::Spaced,
    BraceKind::SeqNum,
    BraceKind::SeqAlpha,
    BraceKind::SeqStep,
    BraceKind::SeqNeg,
    BraceKind::SeqSplit,
];

impl BraceKind {
    /// (原文, 原文の中の `{` の位置, 目印)。`k` = 語の中の通し番号（1〜9。目印を語の中で一意に
    /// する）。目印は展開されなければ出力にそのまま残り、展開されれば消える部分文字列
    fn atom(self, k: usize) -> (String, usize, String) {
        use BraceKind::*;
        assert!((1..=9).contains(&k), "目印の番号は 1 桁（{k}）");
        let comma = |text: String, witness: String| (text, 0, witness);
        let seq = |amble: &str| (format!("S{k}{{{amble}}}"), 2, format!("S{k}{{"));
        match self {
            Comma => comma(format!("{{Q{k},R{k}}}"), format!("{{Q{k}")),
            TrailingComma => comma(format!("{{Q{k},}}"), format!("{{Q{k}")),
            LeadingComma => comma(format!("{{,Q{k}}}"), format!("{{,Q{k}")),
            NoComma => comma(format!("{{Q{k}}}"), format!("{{Q{k}")),
            EscapedComma => comma(format!("{{Q{k}\\,R{k}}}"), format!("{{Q{k}")),
            Spaced => comma(format!("{{ Q{k},R{k} }}"), format!("{{ Q{k}")),
            SeqNum => seq("1..3"),
            SeqAlpha => seq("a..c"),
            SeqStep => seq("1..5..2"),
            SeqNeg => seq("-1..1"),
            SeqSplit => seq("1..\\\n3"),
        }
    }
}

/// 語の中の差し込み口の文脈（正しく読んだとき）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// 外側の語のクォートの外（`f @`）。引数なら波括弧展開を受け、代入の値なら受けない
    Outer,
    /// コマンド置換の中のコマンドの語のクォートの外（`"$(show @)"`）。いつも受ける
    Inner,
    /// ダブルクォートの中（入れ子の深さを問わない）
    Dq,
    /// 単一引用符の中
    Sq,
    /// `$'…'` の中（語の地・`${ … }` / `$( … )` の中 = 3.2 は解いて単一引用符で包む。`$'\\{'` は
    /// `'\{'`）。`\` の飾りは 3.2 の置き換え（`ParsedWord32`）を確かめるために置く（#2304）
    AnsiC,
    /// `"${U:-$'@'}"` の `$'…'` の中（3.2 は解くが包まない。`$'\"'` は `"`）。解いた `"` / `'` /
    /// 末尾の `\`（`}` を食う）と、`$( … )` の中の改行（コマンドの区切り）は実行時の `${ … }` を
    /// 壊すので飾りに置かない
    AnsiCDq,
    /// `"${U:-$'\"@\"'}"` の対の `\"` の内側（3.2 は解いた `"` で外側の `"` を閉じたと読む）。
    /// `"…"` の中なので `'` と改行は置ける
    AnsiCDqPair,
    /// クォートの外の `${U:-@}`（`${` が波括弧展開を止める）
    Param,
    /// `"${U:-@}"`
    DqParam,
    /// `"${U:-'@'}"` の `'…'` の中（#2378）。3.2 の構文解析は `"…"` の中の `${ … }` の `'` も単一引用符として
    /// 読み、中の `}` / `"` / 空白で `${ … }` も語も閉じない（5.3 も同じ）。実行時の展開ではただの文字
    /// （`'` が出力に残り、中の `$( … )` / `${U}` は展開される）
    DqParamSq,
    /// バッククォートの中のダブルクォート（`` `show "@"` ``）。バッククォートの中は `\` を 1 段
    /// 外してから読むので、`\` の飾りは置かない（`\\"` が閉じのクォートを食う）
    BacktickDq,
}

impl Slot {
    /// 波括弧の前後に置く飾り（3.2 の読み違えの入口: クォート・`\`・`${`・`$(`・空白）。
    /// その文脈で構文を壊さないものだけ。末尾の `\` は閉じのクォートを食うので後ろには置かない。
    /// `\` + 改行（行継続）は 3.2 が語を読む前に取り除く（#2352）: `x\⏎{ a,b }` の `{` の前は空白ではなく、
    /// `$\⏎{U}` は `${U}`、`$\⏎(show z)` は `$(show z)`。`'…'` / `$'…'` の中では取り除かずに残る
    fn fillers(self, before: bool) -> &'static [&'static str] {
        use Slot::*;
        match (self, before) {
            (Outer | Inner, true) => &[
                "",
                "x",
                "\\\"",
                "${U}",
                "$(show z)",
                "\\\\",
                "\\",
                "\\ ",
                "\\\n",
                "x\\\n",
                "$\\\n{U}",
                "$\\\n(show z)",
            ],
            (Outer | Inner, false) => &[
                "",
                "y",
                "\\\"",
                "${U}",
                "$(show z)",
                "\\\\",
                "\\\n",
                "\\\ny",
            ],
            (Dq, true) => &[
                "",
                "x",
                " ",
                "it's ",
                "\\\"",
                "${U}",
                "$(show z)",
                "\\\\",
                "\\",
                "\\\n",
                "x\\\n",
                "$\\\n{U}",
                "$\\\n(show z)",
            ],
            (Dq, false) => &[
                "",
                "y",
                " ",
                " it's",
                "\\\"",
                "${U}",
                "$(show z)",
                "\\\\",
                "\\\n",
                "\\\ny",
            ],
            (Sq, true) => &["", "x", " ", "\\\"", "${U}", "\\\\", "\\", "\\\n", "x\\\n"],
            (Sq, false) => &["", "y", " ", "\\\"", "${U}", "\\\n"],
            (AnsiC, true) => &[
                "", "x", " ", "${U}", "\\\\", "\\\"", "\\'", "\\n", "\\t", "\\", "\\x22", "\\047",
                "\\\n", "x\\\n",
            ],
            (AnsiC, false) => &[
                "", "y", " ", "${U}", "\\\\", "\\\"", "\\'", "\\n", "\\x22", "\\\n",
            ],
            (AnsiCDq, true) => &["", "x", " ", "${U}", "\\\\", "\\t", "\\", "\\\n", "x\\\n"],
            (AnsiCDq, false) => &["", "y", " ", "${U}"],
            (AnsiCDqPair, true) => &[
                "", "x", " ", "${U}", "\\\\", "\\t", "\\", "\\'", "\\n", "\\\n", "x\\\n",
            ],
            (AnsiCDqPair, false) => &["", "y", " ", "${U}", "\\'", "\\n"],
            (Param, true) => &["", "x", "${U}", "$(show z)", "\\\n", "$\\\n{U}"],
            (Param, false) => &["", "y", "${U}", "\\\n"],
            (DqParam, true) => &[
                "",
                "x",
                " ",
                "${U}",
                "$(show z)",
                "\\\n",
                "x\\\n",
                "'x'",
                "'}'",
                "\"x\"",
            ],
            (DqParam, false) => &["", "y", " ", "\\\n", "'y'", "'}'", "\"y\""],
            // `'…'` の中の `\` は何もエスケープしない・行継続も残る（`"${U:+'a\⏎b'}"`。#2352）
            (DqParamSq, true) => &[
                "",
                "x",
                " ",
                "\"",
                "}",
                "${U}",
                "$(show z)",
                "\\\\",
                "\\",
                "\\\n",
                "}\" ",
            ],
            (DqParamSq, false) => &["", "y", " ", "\"", "}", "${U}", "$(show z)", "\\\n", " \""],
            (BacktickDq, true) => &["", "x", " ", "it's ", "${U}", "$(show z)", "\\\n", "x\\\n"],
            (BacktickDq, false) => &["", "y", " ", " it's", "${U}", "$(show z)", "\\\n"],
        }
    }

    /// 空白を含む波括弧（`{ a,b }`）を置けるか（クォートの外では空白で語が割れる）
    fn allows(self, kind: BraceKind) -> bool {
        kind != BraceKind::Spaced
            || matches!(
                self,
                Slot::Dq
                    | Slot::Sq
                    | Slot::AnsiC
                    | Slot::AnsiCDq
                    | Slot::AnsiCDqPair
                    | Slot::DqParam
                    | Slot::DqParamSq
                    | Slot::BacktickDq
            )
    }
}

/// 語の形（`@` が差し込み口。並び順に `Slot` が対応する）。#1924 の表の文脈と、3.2 の
/// `brace_gobbler` の分かれ道（`"` / `'` / `` ` `` / `\` / `${` / クォートの外の `$(`）を一通り
const BRACE_SHAPES: &[(&str, &[Slot])] = {
    use Slot::*;
    &[
        ("@", &[Outer]),
        ("@\"$(show \"x\")\"", &[Outer]),
        ("\"@\"", &[Dq]),
        ("'@'", &[Sq]),
        ("$'@'", &[AnsiC]),
        ("\"$(show \"@\")\"", &[Dq]),
        ("\"$(show '@')\"", &[Sq]),
        ("\"$(show @)\"", &[Inner]),
        ("$(show \"@\")", &[Dq]),
        ("$(show @)", &[Inner]),
        ("\"$(show $(show \"@\"))\"", &[Dq]),
        ("\"$(show \"x\" \"@\")\"", &[Dq]),
        ("\"$(show \"it's @\")\"", &[Dq]),
        ("\"$(show \"`show z`@\")\"", &[Dq]),
        ("\"${U:-@}\"", &[DqParam]),
        ("${U:-@}", &[Param]),
        ("`show \"@\"`", &[BacktickDq]),
        ("\"$(show \\\"@\\\")\"", &[Inner]),
        ("\"$(show \"$U\"@)\"", &[Inner]),
        ("\"${U:-$(show \"@\")}\"", &[Dq]),
        ("\"$(show \"$(show \"@\")\")\"", &[Dq]),
        ("\"$(show \"@\" \"@\")\"", &[Dq, Dq]),
        ("\"$(show \"@\" @)\"", &[Dq, Inner]),
        ("\"$(show \"@\")$(show \"@\")\"", &[Dq, Dq]),
        ("\"$(show \"@\"'@')\"", &[Dq, Sq]),
        // `$'…'` の置き換えの文脈（#2304）。1 つ目は Issue の形（`it's` の `'` で 3.2 が単一引用符へ
        // 入り、`$'` の `'` で閉じる = 置き換えた中身をクォートの外として読む）
        ("\"$(show \"it's\")\"$'@'", &[AnsiC]),
        ("\"$(show $'@')\"", &[AnsiC]),
        ("${U:-$'@'}", &[AnsiC]),
        // `${ … }` の中の `$'…'` を `\'` で閉じたと読むと、後ろの語の地の波括弧をクォートの中と取り違える
        ("${U:-$'\\'@'}x@", &[AnsiC, Outer]),
        ("\"$'@'\"", &[Dq]), // `"…"` の地の `$'` はただの文字
        ("\"${U:-$'@'}\"", &[AnsiCDq]),
        ("\"${U:-$'\\\"@\\\"'}\"", &[AnsiCDqPair]),
        ("\"$(show \"${U:-$'@'}\")\"", &[AnsiCDq]),
        // 包まずに置き換わった `$( … )` の中身は実行時に読み直される（`show {Q1,R1}` で割れる）
        ("\"${U:-$(show $'@')}\"", &[AnsiCDq]),
        // 行継続を取り除くと語の形が変わる（#2352）: `$\⏎(` は `$(`・`$\⏎'` は `$'`・`$\⏎{` は `${`。
        // `x\⏎#` の `#` は語の途中なのでコメントではない
        ("\"$\\\n(show \"@\")\"", &[Dq]),
        ("$\\\n'@'", &[AnsiC]),
        ("\"$(show \"it's\")\"$\\\n'@'", &[AnsiC]),
        ("\"$\\\n{U:-$'@'}\"", &[AnsiCDq]),
        ("$(show x\\\n#@)", &[Inner]),
        // `"${ … }"` の中の `'…'` / `$'…'` は 3.2 の構文解析で引用符（#2378）: 中の `}" ` で語が割れない
        // （3.2 の `brace_gobbler` は `"` しか見ないので、割れない語の中の波括弧をクォートの外と読む）。
        // 4 つ目は `'"'` の `"` で外側の `"` を閉じたと読むと、後ろの語の地の波括弧を見失う
        ("\"${U:-'@'}\"", &[DqParamSq]),
        ("\"${U:-'}\" @ \"'}\"", &[DqParamSq]),
        ("\"${U:-$'}\" @ \"'}\"", &[AnsiCDq]),
        ("\"${U:-'\"'}\"@", &[Outer]),
    ]
};

/// 突き合わせの 1 行に置いた波括弧
#[derive(Debug)]
struct OracleBrace {
    /// 行の中の `{` の位置（文字位置）
    pos: usize,
    witness: String,
    /// 正しく読んだとき波括弧展開を受ける位置か（クォート・`${…}`・代入の値の外）
    eligible: bool,
}

/// 突き合わせの 1 行（`f <語>` か `x=<語>; f "$x"`）
#[derive(Debug)]
struct OracleCase {
    line: String,
    braces: Vec<OracleBrace>,
}

/// 決定的な擬似乱数（xorshift64。種を固定して毎回同じ語を組む）
struct Xorshift(u64);

impl Xorshift {
    fn below(&mut self, n: usize) -> usize {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x % n as u64) as usize
    }

    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len())]
    }
}

/// 突き合わせる行の表。形 × 波括弧の種類の総当たり（1 つ目の差し込み口）に、形を 2〜3 個
/// つないだ語（3.2 がクォートの数え違いを次の形へ持ち越す読み）を固定の種で足す。
/// 4 行に 1 行は代入の値（`x=<語>`。外側の語は波括弧展開を受けない）にする
fn bash32_oracle_cases() -> Vec<OracleCase> {
    /// 語を組む途中
    struct Word {
        text: String,
        /// (語の中の `{` の位置, 目印, 文脈, 直前の飾りの `\` が `{` をエスケープしているか)
        braces: Vec<(usize, String, Slot, bool)>,
    }
    fn push_shape(
        w: &mut Word,
        rng: &mut Xorshift,
        (template, slots): (&str, &[Slot]),
        first: Option<BraceKind>,
    ) {
        let mut parts = template.split('@');
        w.text.push_str(parts.next().unwrap_or(""));
        for (n, (part, &slot)) in parts.zip(slots).enumerate() {
            let kind = match first {
                Some(kind) if n == 0 => kind,
                _ => loop {
                    let kind = rng.pick(BRACE_KINDS);
                    if slot.allows(kind) {
                        break kind;
                    }
                },
            };
            let (atom, open, witness) = kind.atom(w.braces.len() + 1);
            let before = rng.pick(slot.fillers(true));
            w.text.push_str(before);
            let at = w.text.chars().count() + open;
            w.text.push_str(&atom);
            w.text.push_str(rng.pick(slot.fillers(false)));
            w.text.push_str(part);
            w.braces
                .push((at, witness, slot, before == "\\" && open == 0));
        }
    }

    let mut rng = Xorshift(0x1931_2026_1018_0001);
    let mut words = Vec::new();
    for &shape in BRACE_SHAPES {
        for &kind in BRACE_KINDS.iter().filter(|&&k| shape.1[0].allows(k)) {
            let mut w = Word {
                text: String::new(),
                braces: Vec::new(),
            };
            push_shape(&mut w, &mut rng, shape, Some(kind));
            words.push(w);
        }
    }
    for _ in 0..240 {
        let mut w = Word {
            text: String::new(),
            braces: Vec::new(),
        };
        for _ in 0..2 + rng.below(2) {
            let shape = rng.pick(BRACE_SHAPES);
            if w.braces.len() + shape.1.len() > 9 {
                break;
            }
            push_shape(&mut w, &mut rng, shape, None);
        }
        words.push(w);
    }
    words
        .into_iter()
        .enumerate()
        .map(|(n, w)| {
            let assign = n % 4 == 3;
            let (head, tail) = if assign {
                ("x=", "; f \"$x\"")
            } else {
                ("f ", "")
            };
            let shift = head.chars().count();
            OracleCase {
                line: format!("{head}{}{tail}", w.text),
                braces: w
                    .braces
                    .into_iter()
                    .map(|(at, witness, slot, escaped)| OracleBrace {
                        pos: shift + at,
                        witness,
                        eligible: !escaped
                            && (slot == Slot::Inner || (slot == Slot::Outer && !assign)),
                    })
                    .collect(),
            }
        })
        .collect()
}

/// 行ごとの出力。`brace` = 波括弧展開をするか（`set -B` / `set +B`）。
/// `show` / `f` は引数を空白 1 つでつないで出す（クォートの外で割れた `{ Q1,R1 }` も目印
/// `{ Q1` の形に戻る）。`set -f` はクォートの外の展開結果をファイル名に当てないため
fn bash32_outputs(bash: &str, lines: &[String], brace: bool) -> Result<Vec<String>, String> {
    let prelude = format!(
        "set -f {}B\nshow() {{ printf '%s ' \"$@\"; }}\nf() {{ printf '%s ' \"$@\"; }}\n",
        if brace { '-' } else { '+' }
    );
    bash_eval_outputs(bash, &prelude, lines)
}

/// `prelude` の後で 1 つの bash に全行を `eval` させ（構文の誤りはその行だけで止まる）、行ごとの
/// 標準出力を返す。出力の区切りが揃わない（途中で bash が終わった）ときは Err
fn bash_eval_outputs(bash: &str, prelude: &str, lines: &[String]) -> Result<Vec<String>, String> {
    let mut script = prelude.to_string();
    for (i, line) in lines.iter().enumerate() {
        script.push_str(&format!(
            "printf '\\n@@{i}@@\\n'; eval '{}'\n",
            line.replace('\'', "'\\''")
        ));
    }
    script.push_str(&format!("printf '\\n@@{}@@\\n'\n", lines.len()));
    let out = clean_bash(bash)
        .args(["-c", &script])
        .output()
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut outputs = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let (start, end) = (format!("\n@@{i}@@\n"), format!("\n@@{}@@\n", i + 1));
        let body = stdout
            .split_once(&start)
            .and_then(|(_, rest)| rest.split_once(&end))
            .map(|(body, _)| body.to_string())
            .ok_or_else(|| {
                format!(
                    "{}行目（{line}）の出力の区切りが無い（bash が途中で終わった？ 終了コード {}）",
                    i + 1,
                    out.status
                )
            })?;
        outputs.push(body);
    }
    Ok(outputs)
}

#[test]
fn 波括弧の写しは実のbash32と食い違わない() {
    let bash = std::env::var(BASH32_ENV)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/bin/bash".to_string());
    match bash32_gate(cfg!(target_os = "macos"), &bash, bash_version(&bash)) {
        Bash32Gate::Run => {}
        Bash32Gate::Skip(reason) => {
            eprintln!("skip: {reason}");
            return;
        }
        Bash32Gate::Fail(reason) => panic!("{reason}"),
    }

    let cases = bash32_oracle_cases();
    let lines: Vec<String> = cases.iter().map(|c| c.line.clone()).collect();
    // 展開なし（目印がそのまま出ることの確かめ）と展開ありを並べて回す
    let (plain, braced) = std::thread::scope(|s| {
        let plain = s.spawn(|| bash32_outputs(&bash, &lines, false));
        let braced = bash32_outputs(&bash, &lines, true);
        (plain.join().expect("set +B の bash"), braced)
    });
    let (plain, braced) = (
        plain.expect("set +B の出力"),
        braced.expect("set -B の出力"),
    );

    let says = |b: bool| if b { "展開する" } else { "展開しない" };
    let mut problems = Vec::new();
    // 波括弧展開なし（set +B）でも目印が出ない = 表の組み方の誤り（その語は突き合わせに使えない）
    let mut table_errors = Vec::new();
    // [3.2 だけが展開した, 意図どおり展開した, 展開しなかった]（表の検出力の自己検査）
    let mut tally = [0usize; 3];
    // 写しが「クォートや別の波括弧をまたぐ対」を読んだ行の数
    let mut tangled_lines = 0usize;
    for (i, case) in cases.iter().enumerate() {
        let chars: Vec<char> = case.line.chars().collect();
        let pairs = brace32_file_pairs(&case.line, false);
        let opens: std::collections::BTreeSet<usize> = pairs.iter().map(|&(o, _)| o).collect();
        let misread: std::collections::BTreeSet<usize> = brace32_file_pairs(&case.line, true)
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        // 対の中身にクォート・`$`・括弧・波括弧が入る = 3.2 がクォートや別の波括弧をまたいで組んだ対
        // （`{x}` の `}` を読み飛ばす = #2301）。展開後の語は構文が崩れ、行の出力がどう壊れるか
        // （行ごと失敗することもある）は写しの外なので、その行は「開きの目印が消える」ことだけを見る
        let tangled = pairs.iter().any(|&(o, c)| {
            chars[o + 1..c]
                .iter()
                .any(|ch| matches!(ch, '"' | '\'' | '`' | '$' | '(' | ')' | '{' | '}'))
        });
        tangled_lines += usize::from(tangled);
        for &p in &opens {
            if !case.braces.iter().any(|b| b.pos == p) {
                problems.push(format!(
                    "{}\n  写しが目印の無い `{{`（{p} 文字目）を 3.2 が展開すると読んだ",
                    case.line
                ));
            }
        }
        for b in &case.braces {
            if !plain[i].contains(&b.witness) {
                table_errors.push(format!(
                    "{}\n  目印 `{}` / set +B の出力: {:?}",
                    case.line, b.witness, plain[i]
                ));
                continue;
            }
            let real = !braced[i].contains(&b.witness);
            let real_misread = real && !b.eligible;
            let copy = opens.contains(&b.pos);
            let copy_misread = misread.contains(&b.pos);
            if tangled {
                if copy && !real {
                    problems.push(format!(
                        "{}\n  目印 `{}`（{} 文字目）: 写しは 3.2 がここから対を組んで展開すると読んだが、\n  \
                         実の 3.2 の出力に目印が残った\n  set -B の出力: {:?}",
                        case.line, b.witness, b.pos, braced[i]
                    ));
                }
                continue;
            }
            if real != copy || real_misread != copy_misread {
                problems.push(format!(
                    "{}\n  目印 `{}`（{} 文字目）: 実の 3.2 は{}・写しは{}（3.2 だけが展開する = 番犬が\n  \
                     名指すべき: 実 {real_misread} / 写し {copy_misread}）\n  set -B の出力: {:?}",
                    case.line,
                    b.witness,
                    b.pos,
                    says(real),
                    says(copy),
                    braced[i]
                ));
            }
            tally[if real_misread {
                0
            } else if real {
                1
            } else {
                2
            }] += 1;
        }
    }
    assert!(
        table_errors.is_empty(),
        "表の誤り: 波括弧展開なし（set +B）でも目印が出ない語が {} 個（飾りがその文脈の構文を\n\
         壊している。BRACE_SHAPES / Slot::fillers を直す）:\n{}",
        table_errors.len(),
        table_errors.join("\n")
    );
    eprintln!(
        "突き合わせ（{bash}）: {} 行・波括弧 {} 個（3.2 だけが展開 {} / 意図どおり展開 {} / 展開しない {}）・\
         またぐ対の行 {tangled_lines}",
        cases.len(),
        tally.iter().sum::<usize>(),
        tally[0],
        tally[1],
        tally[2]
    );
    assert!(
        tally.iter().all(|&n| n > 0),
        "表の検出力が無い（3.2 だけが展開 / 意図どおり展開 / 展開しない = {tally:?}）。\n\
         どれかが 0 なら語の組み方か show / f の定義が壊れている"
    );
    // またぐ対の行は開きしか見ないので、写しが壊れてそれを乱発すると突き合わせが空になる
    assert!(
        tangled_lines * 10 <= cases.len(),
        "写しがクォートや別の波括弧をまたぐ対を {tangled_lines} 行（全 {} 行）で読んだ。多すぎる\n\
         （その行は開きの目印しか確かめないので、突き合わせが空洞になる）",
        cases.len()
    );
    assert!(
        problems.is_empty(),
        "波括弧の写し（shell_scripts.rs の gobble32 / amble_expands32 / brace32_pairs /\n\
         top_level_unquoted / raw_words / ParsedWord32 / join_continuations32）が実の bash 3.2（{bash}）と {} 箇所で食い違う（{} 行・波括弧 {} 個のうち）。\n\
         写しを直して #1924 の番犬の読みを実物へ合わせること（.agent/conventions.md の #1924 / #1931）:\n{}",
        problems.len(),
        cases.len(),
        tally.iter().sum::<usize>(),
        problems
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn bash32の突き合わせはmacosでは飛ばさない() {
    let v32 = || Ok("3.2.57(1)-release".to_string());
    assert_eq!(bash32_gate(true, "/bin/bash", v32()), Bash32Gate::Run);
    assert_eq!(bash32_gate(false, "/bin/bash", v32()), Bash32Gate::Run);
    // macOS で 3.2 が使えなければ落とす（飛ばさない）
    let missing = || Err("No such file or directory (os error 2)".to_string());
    let v5 = || Ok("5.3.15(1)-release".to_string());
    for probe in [missing(), v5()] {
        match bash32_gate(true, "/bin/bash", probe) {
            Bash32Gate::Fail(reason) => assert!(reason.contains("飛ばさない"), "{reason}"),
            other => panic!("macOS で 3.2 が無いのに {other:?}"),
        }
    }
    // macOS 以外は理由を出して飛ばす
    match bash32_gate(false, "/bin/bash", missing()) {
        Bash32Gate::Skip(reason) => {
            assert!(reason.contains("起動できない"), "{reason}");
            assert!(reason.contains(BASH32_ENV), "{reason}");
        }
        other => panic!("macOS 以外で {other:?}"),
    }
    match bash32_gate(false, "/bin/bash", v5()) {
        Bash32Gate::Skip(reason) => assert!(reason.contains("3.2 ではない"), "{reason}"),
        other => panic!("macOS 以外で {other:?}"),
    }
}

#[test]
fn 突き合わせの表は決定的で波括弧の位置が原文と合う() {
    let a = bash32_oracle_cases();
    let b = bash32_oracle_cases();
    assert_eq!(
        a.iter().map(|c| &c.line).collect::<Vec<_>>(),
        b.iter().map(|c| &c.line).collect::<Vec<_>>(),
        "種が固定なので毎回同じ表"
    );
    for case in &a {
        let chars: Vec<char> = case.line.chars().collect();
        for br in &case.braces {
            assert_eq!(chars.get(br.pos), Some(&'{'), "{}: {br:?}", case.line);
            // 目印は `{` から始まる（`{Q1`）か `{` で終わる（`S1{`）
            let from: String = chars[br.pos..].iter().collect();
            let upto: String = chars[..=br.pos].iter().collect();
            assert!(
                from.starts_with(&br.witness) || upto.ends_with(&br.witness),
                "目印は `{{` にかかる: {}: {br:?}",
                case.line
            );
        }
    }
}

// ---------------------------------------------------------------------------
// pipefail の下の `X | grep -q` / 終了コードを見る `X | head`（Issue #1633 / #2272）
// ---------------------------------------------------------------------------

/// `set` の 1 コマンドが `-o <name>`（`set -euo pipefail` のように短い名前の束の末尾の `o` を含む）を入れるか
fn set_command_enables_long(words: &[String], name: &str) -> bool {
    if words.first().map(String::as_str) != Some("set") {
        return false;
    }
    let mut args = words[1..].iter();
    while let Some(a) = args.next() {
        let takes_name =
            a == "-o" || (a.starts_with('-') && !a.starts_with("--") && a.ends_with('o'));
        if takes_name && args.next().is_some_and(|n| n == name) {
            return true;
        }
    }
    false
}

/// `set -o pipefail`（`set -euo pipefail` / `set -o errexit -o pipefail` を含む）を宣言しているか
fn declares_pipefail(src: &str) -> bool {
    shell_commands(src)
        .iter()
        .any(|c| set_command_enables_long(&c.words, "pipefail"))
}

/// 段の語から、予約語・前置の代入・`builtin` / `command` を外したコマンド名（パスは basename）と、その添字。
/// `function name {` の形は本体の始まりまで飛ばす（`name() {` は字句解析が `()` で区切ってある）
fn stage_command_name(words: &[String]) -> Option<(usize, &str)> {
    let skip = if words.first().is_some_and(|w| w == "function") {
        2
    } else {
        0
    };
    let k = skip
        + words.iter().skip(skip).position(|w| {
            !(LEADING_KEYWORDS.contains(&w.as_str())
                || is_assignment_word(w)
                || w == "builtin"
                || w == "command")
        })?;
    let w = words[k].as_str();
    Some((k, w.rsplit('/').next().unwrap_or(w)))
}

/// grep の引数に**最初の一致で読むのをやめる**指定（`-q` / `--quiet` / `--silent`）があるか。
///
/// 引数を取る短い名前（`-e PAT` / `-f FILE` / `-m N` / `-A N` など）の値は名前として読まない
/// （`grep -e q` の `q` はパターン）。`--` の後ろはすべてオペランド。
fn grep_quits_early(args: &[String]) -> bool {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--" {
            break;
        }
        if a == "--quiet" || a == "--silent" {
            return true;
        }
        if a.starts_with("--") {
            continue;
        }
        let Some(flags) = a.strip_prefix('-') else {
            continue;
        };
        for (k, c) in flags.char_indices() {
            if c == 'q' {
                return true;
            }
            if "efmABCDd".contains(c) {
                if k + c.len_utf8() == flags.len() {
                    it.next(); // 値は次の語
                }
                break; // 値は同じ語の残り
            }
        }
    }
    false
}

/// 監査済みの例外宣言 `# tako:pipefail-ok <理由>`（違反行か直前の行。理由の無い宣言は無効）
fn pipefail_exception(lines: &[&str], line_no: usize) -> bool {
    let has = |l: &str| {
        l.split("tako:pipefail-ok")
            .nth(1)
            .is_some_and(|reason| !reason.trim().is_empty())
    };
    let at = |n: usize| n.checked_sub(1).and_then(|i| lines.get(i)).copied();
    at(line_no).is_some_and(has) || at(line_no.wrapping_sub(1)).is_some_and(has)
}

/// パイプラインの終了コードが判定に効くか（効くならその理由）。
///
/// `head` の出力は左辺が SIGPIPE で死んでも正しい（先頭の N 行は読めている）。壊れるのは
/// **終了コードだけ**なので、それを誰かが見る位置だけが問題になる:
/// 条件（`if` / `while` / `!`）・`&&` / `||` の左辺（右辺が `true` / `:` だけなら捨てる）・
/// `set -e` の下の素の文・`x=$( … )` の素の代入（代入の終了コード = 置換の終了コード）。
/// 引数の中の `$( … )`（`echo "…$(X | head -1)"`・`local x=$( … )`）と `<( … )`・`&` は誰も見ない。
fn status_matters(p: &LexPipeline, errexit: bool) -> Option<&'static str> {
    // (条件, &&・||, 素の文) のそれぞれの理由
    type Why = (&'static str, &'static str, Option<&'static str>);
    let by = |cond: bool, end: PipeEnd, why: Why| match end {
        PipeEnd::Or { discard: true } | PipeEnd::Background => None,
        _ if cond => Some(why.0),
        PipeEnd::And | PipeEnd::Or { .. } => Some(why.1),
        PipeEnd::Plain => why.2,
    };
    let own = ("条件", "&& / || の左辺", None);
    match p.kind {
        ListKind::Statement => by(
            p.cond,
            p.end,
            (own.0, own.1, errexit.then_some("set -e の下の文")),
        ),
        // 置換の中の判定（`$(X | grep -q y && echo 1)`）。置換の中は `set -e` を継がない（bash の既定）
        ListKind::CmdSub { .. } | ListKind::ProcSub if by(p.cond, p.end, own).is_some() => {
            by(p.cond, p.end, own)
        }
        // 素の文 = 置換の終了コード。素の代入の値なら、その代入のコマンドの終わり方に従う
        ListKind::CmdSub { assign: true } if p.end == PipeEnd::Plain => {
            let (cond, end) = p.outer?;
            by(
                cond,
                end,
                (
                    "x=$( … ) が条件",
                    "x=$( … ) が && / || の左辺",
                    errexit.then_some("set -e の下の x=$( … )"),
                ),
            )
        }
        _ => None,
    }
}

/// 読むのを途中でやめて抜ける読み手の種類
#[derive(Clone, Copy, PartialEq, Eq)]
enum EarlyQuit {
    /// `grep -q` / `--quiet` / `--silent`（終了コードそのものが目的 = いつも判定）
    GrepQ,
    /// `head`（出力は正しい。終了コードを誰かが見るときだけ判定に効く）
    Head,
}

/// 段が早く抜ける読み手か
fn early_quit(stage: &LexCommand) -> Option<EarlyQuit> {
    let (k, name) = stage_command_name(&stage.words)?;
    match name {
        "grep" | "egrep" | "fgrep" if grep_quits_early(&stage.words[k + 1..]) => {
            Some(EarlyQuit::GrepQ)
        }
        "head" => Some(EarlyQuit::Head),
        _ => None,
    }
}

/// 1 ファイルぶんの違反（file:line で名指しする文言）。
///
/// `grep -q` は最初の一致で、`head` は N 行（N バイト）で読むのをやめて抜ける。左辺が書き終わる前に
/// パイプが閉じると書き込みが EPIPE（または SIGPIPE 死 = 141）になり、`pipefail` がその非 0 を
/// パイプライン全体の結果にする。`grep -q` なら**含まれているのに「無い」**（`!` や
/// assert_not_contains では偽の合格）、`head` なら `set -e` の下の `x=$(X | head -1)` で
/// スクリプトが止まる・`if` の条件が偽になる。左辺の出力がパイプの容量（64 KB）を超えたとき・
/// 書き込みが割れたときだけ出るので、手元では緑・負荷下や大きい出力で赤になる（#1633 / #2272）。
fn pipefail_early_quit_violations(rel: &str, src: &str) -> Vec<String> {
    if !(declares_pipefail(src) || is_sourced_library(rel)) {
        return Vec::new();
    }
    let how = if declares_pipefail(src) {
        "pipefail を宣言"
    } else {
        "pipefail を宣言した側から source される"
    };
    // ライブラリは呼び手の `set -e` も継ぐ
    let errexit = is_sourced_library(rel) || declares_errexit(src, &shell_commands(src));
    let chars: Vec<char> = src.chars().collect();
    let lines: Vec<&str> = src.lines().collect();
    let line_of = |pos: usize| {
        chars[..pos.min(chars.len())]
            .iter()
            .filter(|&&c| c == '\n')
            .count()
            + 1
    };
    // 行継続を取り除いてから読む（`X | head\⏎  -1` の段は `head`。#2352）。名指す行は原文の行
    let (text, origin) = join_continuations32(src);
    let mut lx = WordLexer::new(&text);
    lx.list(false);
    let mut out = Vec::new();
    for p in &lx.pipelines {
        let quits: Vec<EarlyQuit> = p.stages[1..].iter().filter_map(early_quit).collect();
        let (what, hint) = if quits.contains(&EarlyQuit::GrepQ) {
            (
                "grep -q".to_string(),
                "out=$(X) && grep -q … <<<\"$out\" か [[ \"$out\" == *\"…\"* ]]",
            )
        } else if quits.contains(&EarlyQuit::Head) {
            let Some(why) = status_matters(p, errexit) else {
                continue;
            };
            (
                format!("head・{why}"),
                "最後まで読む sed -n '1,Np' か out=$(X) の後で切る",
            )
        } else {
            continue;
        };
        let line_no = line_of(
            origin
                .get(p.stages[0].start)
                .copied()
                .unwrap_or(chars.len()),
        );
        if pipefail_exception(&lines, line_no) {
            continue;
        }
        // `( … )` / `{ … }` / `while … done` が左辺のときは段の語にコマンド名が無い
        let producer = stage_command_name(&p.stages[0].words).map_or("複合コマンド", |(_, n)| n);
        out.push(format!(
            "{rel}:{line_no}: {producer} … | {what}（{how}）→ {hint}: {}",
            lines.get(line_no - 1).map_or("", |l| l.trim())
        ));
    }
    out
}

#[test]
fn pipefailの下で早く抜ける読み手へパイプしない() {
    let root = repo_root();
    let mut violations: Vec<String> = Vec::new();
    for path in shell_scripts() {
        let src = std::fs::read_to_string(&path).expect("読める .sh");
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        violations.extend(pipefail_early_quit_violations(&rel, &src));
    }
    assert!(
        violations.is_empty(),
        "`set -o pipefail` の下の `X | grep -q …` / 終了コードを見る `X | head …` は、読み手が途中で\n\
         抜けた後に左辺の書き込みが EPIPE（SIGPIPE = 141）で落ち、pipefail でパイプライン全体が非 0 になる\n\
         （含まれているのに「無い」・set -e の下の x=$(X | head -1) で止まる。左辺の出力がパイプの容量を\n\
         超えたときだけ出る間欠。#1633 / #2272）。grep -q は `out=$(X) && grep -q … <<<\"$out\"`\n\
         （固定文字列なら `[[ \"$out\" == *\"$needle\"* ]]`）、head は最後まで読む `sed -n '1,Np'` か\n\
         `out=$(X)` の後で切ること（どれも bash 3.2 で通る）\n\
         （.agent/conventions.md「シェルスクリプトは macOS 同梱の bash 3.2 で通す」節。\n\
         出力が小さいと監査して確かめた箇所だけ、その行か直前の行に `# tako:pipefail-ok <理由>` で外せる）:\n{}",
        violations.join("\n")
    );
}

#[test]
fn 番犬はpipefailの下のgrep_qを左辺を問わずfile_lineで名指しする() {
    let hits = |body: &str| {
        pipefail_early_quit_violations("scripts/x.sh", &format!("set -euo pipefail\n{body}\n"))
            .len()
    };

    // #1633 で CI を赤にした行そのもの（test-release-retry.sh の assert_contains）
    let v = pipefail_early_quit_violations(
        "scripts/x.sh",
        "set -euo pipefail\n\nf() {\n  if echo \"$haystack\" | grep -qF -- \"$needle\"; then\n    :\n  fi\n}\n",
    );
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(
        v[0].starts_with("scripts/x.sh:4: echo … | grep -q（pipefail を宣言）"),
        "{v:?}"
    );

    // 名指す形: printf・-q の位置と綴りの違い・`!`・コマンド置換の中・複数行
    assert_eq!(hits(r#"printf '%s' "$out" | grep -q 'x'"#), 1);
    assert_eq!(hits(r#"printf '%s\n' "$a" | grep -Eq '^x$'"#), 1);
    assert_eq!(hits(r#"echo "$a" | grep -q -E 'x|y'"#), 1);
    assert_eq!(hits(r#"echo "$a" | grep -qx 'x'"#), 1);
    assert_eq!(hits(r#"echo "$a" | grep --quiet x"#), 1);
    assert_eq!(hits(r#"echo "$a" | LC_ALL=C command grep -q x"#), 1);
    assert_eq!(hits(r#"echo "$a" |& grep -q x"#), 1);
    assert_eq!(hits(r#"! printf '%s' "$a" | grep -q x"#), 1);
    assert_eq!(
        hits(r#"[ "$rc" -ne 0 ] && printf '%s' "$e" | grep -q '読めない'"#),
        1
    );
    assert_eq!(
        hits(r#"check "$(printf '%s\n' "$S" | grep -qx '  2 行目' && echo 1)" "説明""#),
        1
    );
    assert_eq!(hits(r#"x=$(echo "$a" | grep -q y && echo 1)"#), 1);
    assert_eq!(hits(r#"printf '%s' "$a" | tr a b | grep -q x"#), 1); // 間の段も EPIPE で落ちる
    assert_eq!(hits("printf '%s' \"$a\" \\\n  | grep -q x"), 1);
    assert_eq!(hits("printf '%s' \"$a\" |\n  grep -q x"), 1);
    assert_eq!(hits("printf '%s' \"$a\" | # 説明\n  grep -q x"), 1);
    assert_eq!(hits("case $1 in\n  a) echo \"$x\" | grep -q y ;;\nesac"), 1);
    // 1 行の関数定義の本体（test-nightly-footprint-watch-2023.sh の assert_contains の形）
    assert_eq!(
        hits(r#"ac() { if printf '%s' "$2" | grep -qF -- "$3"; then ok; fi; }"#),
        1
    );
    assert_eq!(hits(r#"ac () { printf '%s' "$2" | grep -q x; }"#), 1);
    assert_eq!(hits(r#"function ac { printf '%s' "$2" | grep -q x; }"#), 1);
    assert_eq!(hits(r#"function ac() { echo "$2" | grep -q x; }"#), 1);
    assert_eq!(
        hits(r#"if printf '%s' "$a" | grep -q x && printf '%s' "$a" | grep -q y; then :; fi"#),
        2
    );
    // 素のヒアドキュメントの本文の `$( … )` は囲む側が展開する（= 囲む側の pipefail で動く）
    assert_eq!(hits("cat <<X\n$(echo \"$a\" | grep -q y && echo 1)\nX"), 1);

    // 左辺が echo / printf 以外でも同じ（#2272。#2272 の棚卸しで直した形そのもの）
    let v = pipefail_early_quit_violations(
        "scripts/x.sh",
        "set -euo pipefail\nif TAKO_SELF_TEST=1 \"$APP/tako-app\" | grep -q \"OK\"; then :; fi\n",
    );
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(
        v[0].starts_with("scripts/x.sh:2: tako-app\" … | grep -q（pipefail を宣言）"),
        "{v:?}"
    );
    assert_eq!(hits(r#"cat f | grep -q x"#), 1);
    assert_eq!(hits(r#"echo "$(cat f | grep -q x)""#), 1);
    assert_eq!(hits(r#""$TAKO" list | grep -q '"split"' || fail "x""#), 1);
    assert_eq!(hits(r#"screen_has() { cap "$1" | grep -q -- "$2"; }"#), 1);
    assert_eq!(
        hits(r#"ioreg -d1 | grep -A1 Locked | grep -q '<true/>'"#),
        1
    );
    assert_eq!(hits(r#"x | head -1 | grep -q y"#), 1); // head と grep -q で 1 件
    let group = pipefail_early_quit_violations(
        "scripts/x.sh",
        "set -euo pipefail\nok=\"$( (c a; c b) | grep -q true && echo 1)\"\n",
    );
    assert_eq!(group.len(), 1, "{group:?}");
    assert!(
        group[0].starts_with("scripts/x.sh:2: 複合コマンド … | grep -q"),
        "{group:?}"
    );
    assert_eq!(hits("{ a; b; } | grep -q x"), 1);
    assert_eq!(hits("while read -r l; do :; done < f | grep -q x"), 1);

    // 名指さない形（過大申告しない）
    assert_eq!(hits(r#"grep -qF -- "$n" <<<"$h""#), 0); // 直したあとの形
    assert_eq!(hits(r#"[[ "$h" == *"$n"* ]]"#), 0);
    assert_eq!(hits(r#"echo "$a" | grep -c x"#), 0); // 最後まで読む
    assert_eq!(hits(r#"echo "$a" | grep -e q"#), 0); // `q` は -e の値
    assert_eq!(hits(r#"echo "$a" | grep -eq"#), 0);
    assert_eq!(hits(r#"echo "$a" | grep -- -q"#), 0); // `--` の後ろはオペランド
    assert_eq!(hits(r#"echo "$a" | grep -m1q x"#), 0); // `1q` は -m の値
    assert_eq!(hits(r#"echo "$a" || grep -q x f"#), 0); // `||` はパイプではない
    assert_eq!(hits(r#"echo "$a" && grep -q x f"#), 0);
    assert_eq!(hits("echo \"$a\"\ngrep -q x f"), 0);
    assert_eq!(hits(r#"echo "$a | grep -q x""#), 0); // 文字列の中
    assert_eq!(hits(r#"# echo "$a" | grep -q x"#), 0); // コメント
    assert_eq!(
        hits("cat > stub <<X\nif printf '%s' \"\\$*\" | grep -q y; then :; fi\nX"),
        0
    ); // 別スクリプトの本文
    assert_eq!(hits("cat > stub <<'X'\necho \"$a\" | grep -q y\nX"), 0);
    // `x=(…)` の要素・腕のパターンは段の語ではない
    assert_eq!(hits("a=(echo x)\ncase $1 in echo) grep -q x f ;; esac"), 0);

    // pipefail を宣言しないファイルは対象外（終了コードは grep のものになる）
    assert!(
        pipefail_early_quit_violations("scripts/x.sh", "set -eu\necho \"$a\" | grep -q x\n")
            .is_empty()
    );
    // ライブラリは自分で宣言しなくても対象（呼び手の pipefail を継ぐ）
    let lib =
        pipefail_early_quit_violations("scripts/lib/z.sh", "f() {\n  echo \"$a\" | grep -q x\n}\n");
    assert_eq!(lib.len(), 1, "{lib:?}");
    assert!(lib[0].starts_with(
        "scripts/lib/z.sh:2: echo … | grep -q（pipefail を宣言した側から source される）"
    ));

    // 例外宣言は理由つきのときだけ効く
    let bad = "echo \"$a\" | grep -q x";
    assert_eq!(
        hits(&format!(
            "# tako:pipefail-ok 左辺は 1 バイトで割れない\n{bad}"
        )),
        0
    );
    assert_eq!(hits(&format!("# tako:pipefail-ok\n{bad}")), 1);

    // 閉じていないクォート・末尾の `\` でも panic しない
    for broken in [
        "echo \"$(printf x | grep -q",
        "echo x |",
        "printf x \\",
        "a=(x 'y",
    ] {
        let _ = pipefail_early_quit_violations("scripts/lib/x.sh", broken);
    }
}

#[test]
fn 番犬はpipefailの下で終了コードを見るheadだけを名指しする() {
    let with = |set: &str, body: &str| {
        pipefail_early_quit_violations("scripts/x.sh", &format!("{set}\n{body}\n"))
    };
    let e = |body: &str| with("set -euo pipefail", body).len();
    let no_e = |body: &str| with("set -uo pipefail", body).len();

    // #2272 で直した形そのもの（nightly-release.sh の最新タグ: タグが増えると git が書き終わる前に head が抜ける）
    let v = with(
        "set -euo pipefail",
        "LATEST_TAG=$(git tag --list 'v*' --sort=-v:refname | head -1)",
    );
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(
        v[0].starts_with("scripts/x.sh:2: git … | head・set -e の下の x=$( … )（pipefail を宣言）"),
        "{v:?}"
    );

    // 名指す形 = 終了コードを誰かが見る
    assert_eq!(e(r#"x="$(X | head -1)""#), 1);
    assert_eq!(e("a=1 b=$(X | head -1)"), 1);
    assert_eq!(e("local x; x=$(X | head -1)"), 1);
    assert_eq!(e("X | head -1"), 1); // set -e の下の素の文
    assert_eq!(e("f() { X | sed -n 's/a/b/p' | head -1; }"), 1); // 関数の終了コード
    assert_eq!(e("X | head -5 | while read -r l; do :; done"), 1);
    assert_eq!(no_e("if X | head -1; then :; fi"), 1);
    assert_eq!(no_e("while ! X | head -1; do :; done"), 1);
    assert_eq!(no_e("if x=$(X | head -1); then :; fi"), 1);
    assert_eq!(no_e("x=$(X | head -1) && y"), 1);
    assert_eq!(no_e("x=$(X | head -1) || return 1"), 1);
    assert_eq!(no_e("X | head -1 || fail x"), 1);
    assert_eq!(
        no_e(r#"echo "$([ -x c ] && c --version | head -1 || echo 無い)""#),
        1
    );
    let cond = with("set -uo pipefail", "if x=$(X | head -1); then :; fi");
    assert!(cond[0].contains("| head・x=$( … ) が条件"), "{cond:?}");

    // 名指さない形（過大申告しない）: 出力は正しく、終了コードを誰も見ない
    assert_eq!(e("x=$(X | sed -n 1p)"), 0); // 直したあとの形（最後まで読む）
    assert_eq!(no_e("x=$(X | head -1)"), 0); // set -e が無ければ代入の終了コードは捨てられる
    assert_eq!(no_e("X | head -1"), 0);
    assert_eq!(e("x=$(X | head -1) || true"), 0);
    assert_eq!(e("x=$(X | head -1) || :"), 0);
    assert_eq!(e("x=$(X | head -1 || true)"), 0);
    assert_eq!(e("X | head -1 || true"), 0);
    assert_eq!(e("X | head -1 &"), 0);
    assert_eq!(e("local x=$(X | head -1)"), 0); // local の終了コード
    assert_eq!(e(r#"echo "失敗: $(X | head -c 300)""#), 0); // 引数の中の置換
    assert_eq!(
        e(r#"fail "x: $(grep -o 'FAILED: .*' "$log" | head -1)""#),
        0
    );
    assert_eq!(e(r#"[ "$(X | head -1)" = y ]"#), 0);
    assert_eq!(e(r#"case "$(X | head -1)" in y) : ;; esac"#), 0);
    assert_eq!(e(r#"x="$(f "$(X | head -1)")""#), 0); // 置換の中の引数の置換
    assert_eq!(e("while read -r l; do :; done < <(X | head -5)"), 0);
    assert_eq!(e("head -1 f | grep x"), 0); // head が先頭の段（前に死ぬ段が無い）
    assert_eq!(e("y=$(cat <<X\n$(X | head -1)\nX\n)"), 0); // ヒアドキュメントの本文の置換は代入の値ではない
    assert_eq!(e("cat > stub <<'X'\nx=$(X | head -1)\nX"), 0); // 別スクリプトの本文

    // ライブラリは呼び手の set -e を継ぐ
    let lib = pipefail_early_quit_violations("scripts/lib/z.sh", "f() {\n  r=$(X | head -1)\n}\n");
    assert_eq!(lib.len(), 1, "{lib:?}");
    assert!(lib[0].starts_with(
        "scripts/lib/z.sh:2: X … | head・set -e の下の x=$( … )（pipefail を宣言した側から source される）"
    ));

    // 例外宣言は理由つきのときだけ効く
    assert_eq!(
        e("# tako:pipefail-ok 左辺は 1 行で 1 度に書く\nx=$(X | head -1)"),
        0
    );
    assert_eq!(e("# tako:pipefail-ok\nx=$(X | head -1)"), 1);
}

#[test]
fn pipefailの宣言を読み分ける() {
    assert!(declares_pipefail("set -euo pipefail\n"));
    assert!(declares_pipefail("set -o pipefail\n"));
    assert!(declares_pipefail("  set -eo pipefail\n"));
    assert!(declares_pipefail("set -Eeuo pipefail\n"));
    assert!(declares_pipefail("set -o errexit -o pipefail\n"));
    assert!(declares_pipefail("set -e -o pipefail\n"));
    assert!(!declares_pipefail("set -eu\n"));
    assert!(!declares_pipefail("set -o errexit\n"));
    assert!(!declares_pipefail("set +o pipefail\n"));
    assert!(!declares_pipefail("echo 'set -o pipefail'\n"));
    assert!(!declares_pipefail("# set -euo pipefail\n"));
    assert!(!declares_pipefail("cat <<'X'\nset -euo pipefail\nX\n"));
}

// ---------------------------------------------------------------------------
// 変数を使う rm（Issue #2306）
// ---------------------------------------------------------------------------

/// rm の引数（原文の 1 語）を展開の単位で切った 1 片
#[derive(Clone, Debug, PartialEq, Eq)]
enum RmPiece {
    /// 展開されない文字（クォートの中の文字も）
    Lit(char),
    /// クォートの外の `*` / `?` / `[`（パス名展開）
    Glob(char),
    /// `/`（クォートの中でもパスの区切り）
    Slash,
    /// 変数展開・コマンド置換の原文。`may_be_empty` = 空になりうる
    /// （`${v:?}` / `${v:-/tmp}` / `$$` / `$#` / `${#v}` / `$(( … ))` は false）
    Expansion { text: String, may_be_empty: bool },
}

/// `c[i]`（`$`）から始まる展開の終わり（含まない）と、空になりうるか。展開でなければ None
fn rm_expansion_at(c: &[char], i: usize) -> Option<(usize, bool)> {
    // 対応する閉じ（`open` の入れ子と、中のクォートを数える）
    let close = |from: usize, open: char, shut: char| -> usize {
        let (mut depth, mut k, mut q) = (1usize, from, None::<char>);
        while k < c.len() {
            let ch = c[k];
            match q {
                Some(qc) if ch == qc => q = None,
                Some(_) if ch == '\\' => k += 1,
                Some(_) => {}
                None if ch == '\\' => k += 1,
                None if ch == '\'' || ch == '"' => q = Some(ch),
                None if ch == open => depth += 1,
                None if ch == shut => {
                    depth -= 1;
                    if depth == 0 {
                        return k + 1;
                    }
                }
                None => {}
            }
            k += 1;
        }
        c.len()
    };
    match c.get(i + 1).copied()? {
        '(' if c.get(i + 2) == Some(&'(') => Some((close(i + 2, '(', ')'), false)),
        '(' => Some((close(i + 2, '(', ')'), true)),
        '{' => {
            let end = close(i + 2, '{', '}');
            let inner: String = c[i + 2..end.saturating_sub(1).max(i + 2)].iter().collect();
            Some((end, param_may_be_empty(&inner)))
        }
        n if n.is_ascii_alphabetic() || n == '_' => {
            let mut k = i + 1;
            while c
                .get(k)
                .is_some_and(|x| x.is_ascii_alphanumeric() || *x == '_')
            {
                k += 1;
            }
            Some((k, true))
        }
        '$' | '#' | '?' | '-' | '0' => Some((i + 2, false)),
        n if n.is_ascii_digit() || matches!(n, '!' | '@' | '*') => Some((i + 2, true)),
        _ => None, // ただの `$`
    }
}

/// `${ … }` の中身から、その展開が空になりうるか
fn param_may_be_empty(inner: &str) -> bool {
    // `${#v}`（長さ）/ `${#}`（引数の数）は数字
    if inner.starts_with('#') && !inner.starts_with("#:") {
        return false;
    }
    let name_end = inner
        .char_indices()
        .find(|&(k, ch)| {
            !(ch == '_' || ch.is_ascii_alphanumeric() || (k == 0 && "$#?-!@*".contains(ch)))
        })
        .map_or(inner.len(), |(k, _)| k);
    let name = &inner[..name_end];
    let mut rest = &inner[name_end..];
    if rest.starts_with('[') {
        rest = rest.find(']').map_or("", |e| &rest[e + 1..]);
    }
    if rest.is_empty() {
        return !matches!(name, "$" | "#" | "?" | "-" | "0");
    }
    if rest.starts_with(":?") {
        return false; // 空なら止まる
    }
    if let Some(word) = rest.strip_prefix(":-").or_else(|| rest.strip_prefix(":=")) {
        // 既定値が字面で空でない（`${TMUX_TMPDIR:-/tmp}`）。既定値も展開なら空になりうる
        let word = word.trim_start_matches(['"', '\'']);
        return word.is_empty() || word.starts_with('$') || word.starts_with('`');
    }
    true // `${v}` / `${v:+…}` / `${v-…}`（空の値は素通り）/ `${v#…}` などの加工
}

/// rm の引数の原文を片へ切る（クォートは外し、`/` は中でも区切りとして数える）
fn rm_pieces(word: &str) -> Vec<RmPiece> {
    let c: Vec<char> = word.chars().collect();
    let lit = |ch: char| {
        if ch == '/' {
            RmPiece::Slash
        } else {
            RmPiece::Lit(ch)
        }
    };
    let mut out = Vec::new();
    let mut dq = false;
    let mut i = 0usize;
    while i < c.len() {
        let ch = c[i];
        match ch {
            '\\' => {
                if let Some(&n) = c.get(i + 1) {
                    out.push(lit(n));
                }
                i += 2;
            }
            '\'' if !dq => {
                i += 1;
                while i < c.len() && c[i] != '\'' {
                    out.push(lit(c[i]));
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                dq = !dq;
                i += 1;
            }
            '`' => {
                let end = c[i + 1..]
                    .iter()
                    .position(|&x| x == '`')
                    .map_or(c.len(), |p| i + 1 + p + 1);
                out.push(RmPiece::Expansion {
                    text: c[i..end].iter().collect(),
                    may_be_empty: true,
                });
                i = end;
            }
            '$' => match rm_expansion_at(&c, i) {
                Some((end, may_be_empty)) => {
                    out.push(RmPiece::Expansion {
                        text: c[i..end].iter().collect(),
                        may_be_empty,
                    });
                    i = end;
                }
                None => {
                    out.push(RmPiece::Lit('$'));
                    i += 1;
                }
            },
            '*' | '?' | '[' if !dq => {
                out.push(RmPiece::Glob(ch));
                i += 1;
            }
            _ => {
                out.push(lit(ch));
                i += 1;
            }
        }
    }
    out
}

/// rm の 1 つの引数のうち、**空になると別の（広い）場所を指す**展開の原文と、そのときの行き先。
///
/// 空で危ないのは、展開だけでできたパスの 1 段（`"$d/x"` → `/x`・`"$HOME/.cache/$n"` →
/// `$HOME/.cache/`・`"$d/"` → `/`）と、展開の直後の glob（`"$p"*` → `*`）。展開だけの語
/// （`"$f"` / `"${files[@]}"`）は空なら `rm ""`（何も消さない）なので対象外。
/// 字の混じった段（`"$TMP/out-$i.txt"` の `$i`）も空で行き先が広がらないので対象外
fn rm_operand_risks(word: &str) -> (Vec<String>, String) {
    let pieces = rm_pieces(word);
    let multi = pieces
        .iter()
        .any(|p| matches!(p, RmPiece::Slash | RmPiece::Glob(_)));
    let mut risky = vec![false; pieces.len()];
    if multi {
        let mut seg_start = 0usize;
        for k in 0..=pieces.len() {
            if k < pieces.len() && pieces[k] != RmPiece::Slash {
                continue;
            }
            let seg = &pieces[seg_start..k];
            let solid = seg.iter().any(|p| {
                matches!(
                    p,
                    RmPiece::Lit(_)
                        | RmPiece::Expansion {
                            may_be_empty: false,
                            ..
                        }
                )
            });
            if !solid {
                for (j, p) in seg.iter().enumerate() {
                    if matches!(
                        p,
                        RmPiece::Expansion {
                            may_be_empty: true,
                            ..
                        }
                    ) {
                        risky[seg_start + j] = true;
                    }
                }
            }
            seg_start = k + 1;
        }
    }
    let mut risks = Vec::new();
    let mut emptied = String::new();
    for (p, r) in pieces.iter().zip(&risky) {
        match p {
            RmPiece::Lit(ch) | RmPiece::Glob(ch) => emptied.push(*ch),
            RmPiece::Slash => emptied.push('/'),
            RmPiece::Expansion { text, .. } if *r => risks.push(text.clone()),
            RmPiece::Expansion { text, .. } => emptied.push_str(text),
        }
    }
    (risks, emptied)
}

/// クォートを外した文字列（`trap '…' EXIT` の後始末を 1 本のスクリプトとして読み直すため）
fn shell_unquote(raw: &str) -> String {
    let c: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut dq = false;
    let mut i = 0usize;
    while i < c.len() {
        match c[i] {
            '\\' if !dq || matches!(c.get(i + 1), Some('"' | '\\' | '$' | '`')) => {
                if let Some(&n) = c.get(i + 1) {
                    out.push(n);
                }
                i += 2;
            }
            '\'' if !dq => {
                i += 1;
                while i < c.len() && c[i] != '\'' {
                    out.push(c[i]);
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                dq = !dq;
                i += 1;
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

/// rm の単純コマンドを（行, リダイレクトの行き先を除いた引数の原文）で集める。
/// `trap` / `tako_exit_trap` に渡した後始末の文字列の中の rm も読む（後始末は必ず走る）
fn rm_commands(src: &str) -> Vec<(usize, Vec<String>)> {
    let chars: Vec<char> = src.chars().collect();
    let line_of = |pos: usize| {
        chars[..pos.min(chars.len())]
            .iter()
            .filter(|&&c| c == '\n')
            .count()
            + 1
    };
    // 行継続を取り除いてから読む（`rm\⏎  -rf "$d/x"` も rm。#2352）。行は原文の行
    let (text, origin) = join_continuations32(src);
    let mut lx = WordLexer::new(&text);
    lx.list(false);
    let mut out = Vec::new();
    for cmd in &lx.commands {
        let Some((k, name)) = stage_command_name(&cmd.words) else {
            continue;
        };
        let line = line_of(origin.get(cmd.start).copied().unwrap_or(chars.len()));
        let mut args = cmd
            .words
            .iter()
            .zip(&cmd.redirects)
            .skip(k + 1)
            .filter(|(_, redirect)| !**redirect)
            .map(|(w, _)| w.clone())
            .peekable();
        match name {
            "rm" => out.push((line, args.collect())),
            "trap" | "tako_exit_trap" => {
                if name == "trap" && args.peek().is_some_and(|a| a == "--") {
                    args.next();
                }
                if let Some(action) = args.next() {
                    for (l, a) in rm_commands(&shell_unquote(&action)) {
                        out.push((line + l - 1, a));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// 監査済みの例外宣言 `# tako:rm-var-ok <理由>`（違反行か直前の行。理由の無い宣言は無効）
fn rm_var_exception(lines: &[&str], line_no: usize) -> bool {
    let has = |l: &str| {
        l.split("tako:rm-var-ok")
            .nth(1)
            .is_some_and(|reason| !reason.trim().is_empty())
    };
    let at = |n: usize| n.checked_sub(1).and_then(|i| lines.get(i)).copied();
    at(line_no).is_some_and(has) || at(line_no.wrapping_sub(1)).is_some_and(has)
}

/// 1 ファイルぶんの違反（file:line で名指しする文言）
fn rm_var_violations(rel: &str, src: &str) -> Vec<String> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    for (line_no, args) in rm_commands(src) {
        if rm_var_exception(&lines, line_no) {
            continue;
        }
        for w in &args {
            let (risks, emptied) = rm_operand_risks(w);
            if risks.is_empty() {
                continue;
            }
            out.push(format!(
                "{rel}:{line_no}: rm の {w} は {} が空だと {emptied} を指す → ${{var:?}} で書く: {}",
                risks.join(" と "),
                lines.get(line_no - 1).map_or("", |l| l.trim())
            ));
        }
    }
    out
}

#[test]
fn rmの引数で空になると広い場所を指す変数はvar_qで止める() {
    let root = repo_root();
    let mut violations: Vec<String> = Vec::new();
    for path in shell_scripts() {
        let src = std::fs::read_to_string(&path).expect("読める .sh");
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        violations.extend(rm_var_violations(&rel, &src));
    }
    assert!(
        violations.is_empty(),
        "rm の引数の変数が空のまま走ると、別の（広い）場所を消す（`rm -rf \"$dir/tmp\"` は $dir が空なら\n\
         /tmp を消す。`set -u` は未定義しか止めず、空の値は素通りする。#2306）。空で止まる\n\
         `${{var:?}}` で書くこと（`rm -rf \"${{dir:?}}/tmp\"`。値があるときの振る舞いは同じ。コマンド置換は\n\
         変数へ受けてから）。`\"$f\"` だけの引数は空なら何も消さないので対象外\n\
         （.agent/conventions.md「変数を使う rm は空で止める」節。\n\
         監査して確かめた箇所だけ、その行か直前の行に `# tako:rm-var-ok <理由>` で外せる）:\n{}",
        violations.join("\n")
    );
}

#[test]
fn 番犬は空で広い場所を指すrmの引数をfile_lineで名指しする() {
    let v = |body: &str| rm_var_violations("scripts/x.sh", body);
    let one = |body: &str| -> String {
        let got = v(body);
        assert_eq!(got.len(), 1, "{body:?} → {got:?}");
        got[0].clone()
    };
    // 文言: file:line・引数の原文・空になる展開・そのときの行き先
    assert!(one("set -u\nrm -rf \"$dir/tmp\"\n").starts_with(
        "scripts/x.sh:2: rm の \"$dir/tmp\" は $dir が空だと /tmp を指す → ${var:?} で書く"
    ));
    assert!(one("rm -rf \"$d/\"\n").contains("は $d が空だと / を指す"));
    assert!(one("rm -rf \"$HOME/.cache/$name\"\n")
        .contains("は $HOME と $name が空だと /.cache/ を指す"));
    assert!(one("rm -f \"$p\"*\n").contains("は $p が空だと * を指す"));
    assert!(one("rm -f \"$FAKE_DIR\"/hang-*\n").contains("は $FAKE_DIR が空だと /hang-* を指す"));
    assert!(one("rm -f \"/tmp/$n\"\n").contains("は $n が空だと /tmp/ を指す"));
    // 展開の書き方を問わない（素・波括弧・位置パラメータ・コマンド置換・加工・`-` の既定値）
    for body in [
        "rm -rf ${D}/x",
        "rm -rf $D/x",
        "f() { rm -rf \"$1/x\"; }",
        "rm -rf \"${1}/x\"",
        "rm -rf \"$(git rev-parse --show-toplevel)/target\"",
        "rm -rf \"`pwd`/target\"",
        "rm -rf \"${x:+$x}/y\"",
        "rm -rf \"${x-}/y\"",
        "rm -rf \"${x?}/y\"",
        "rm -rf \"${d:-$e}/x\"",
        "rm -rf \"${arr[0]}/x\"",
    ] {
        one(body);
    }
    // どこに書いても rm なら読む（前置・条件・`||` の右・関数・複数行・後始末の文字列）
    for body in [
        "command rm -f \"$d/x\"",
        "/bin/rm -f \"$d/x\"",
        "if rm -f \"$d/x\"; then :; fi",
        "cp a b || rm -f \"$d/x\"",
        "X=1 rm -f \"$d/x\"",
        "trap 'rm -rf \"$D/x\"' EXIT",
        "trap -- 'rm -rf \"$D/x\"; exit 0' TERM",
        "tako_exit_trap 'rm -rf \"$D/x\"' \"後始末\"",
        "x=\"$(rm -f \"$d/x\")\"",
    ] {
        one(body);
    }
    let multi = v("rm -f \"${T:?}/a\" \\\n  \"$T/b\"\n");
    assert_eq!(multi.len(), 1, "{multi:?}");
    assert!(
        multi[0].starts_with("scripts/x.sh:1: rm の \"$T/b\""),
        "{multi:?}"
    );
    // 1 つの rm に 2 つあれば 2 つとも
    assert_eq!(v("rm -rf \"$A/x\" \"$B/y\"\n").len(), 2);

    // 名指さない形: 空で止まる・空にならない・空でも何も消さない・字の混じった段
    for body in [
        "rm -rf \"${dir:?}/tmp\"",
        "rm -rf \"${dir:?dir が空}/tmp\"",
        "rm -rf \"${PAUSE_DIR:?}/${P_B:?}\"",
        "rm -f \"$f\"",
        "rm -f $f",
        "rm -rf \"${files[@]}\"",
        "rm -f \"$a$b\"",
        "rm -f \"${TMP:?}/out-$i.txt\"",
        "rm -f \"${TAKO_ORCHESTRATOR_DIR:?}/profiles/${GOV_PROFILE}b.yaml\"",
        "rm -f \"/tmp/tako-$$\"",
        "rm -f \"$$/x\"",
        "rm -f \"${TMUX_TMPDIR:-/tmp}/tmux-$(id -u)/${s:?}\"",
        "rm -rf \"${d:-/tmp}/x\"",
        "rm -rf \"$((n + 1))/x\"",
        "rm -rf \"${#a}/x\"",
        "rm -rf '$d/x'",
        "rm -rf \"\\$d/x\"",
        "rm -rf ./x \"$f\"",
    ] {
        assert_eq!(v(body), Vec::<String>::new(), "{body}");
    }
    // rm ではない・rm の引数ではない（リダイレクトの行き先・文字列・コメント・ヒアドキュメントの本文）
    for body in [
        "rm -f \"${x:?}\" 2>\"$d/err\"",
        "rm -f \"${x:?}\" >\"$d/out\" 2>&1",
        "echo rm -rf \"$d/x\"",
        "echo 'rm -rf \"$d/x\"'",
        "# rm -rf \"$d/x\"",
        "cat > f <<'X'\nrm -rf \"$d/x\"\nX",
        "cp \"$d/x\" \"$d/y\"",
        "trap - EXIT",
    ] {
        assert_eq!(v(body), Vec::<String>::new(), "{body}");
    }

    // 例外宣言は理由つきのときだけ効く（その行か直前の行）
    assert!(v("# tako:rm-var-ok d は直前の mktemp -d で必ず埋まる\nrm -rf \"$d/x\"\n").is_empty());
    assert!(v("rm -rf \"$d/x\" # tako:rm-var-ok d は直前の mktemp -d で必ず埋まる\n").is_empty());
    assert_eq!(v("# tako:rm-var-ok\nrm -rf \"$d/x\"\n").len(), 1);
}

#[test]
fn 字句解析は単純コマンドとリダイレクトの行き先を読み分ける() {
    let mut lx = WordLexer::new("rm -f \"$a\" 2>\"$b\" >&2\nx=$(rm \"$c\" < in)\n");
    lx.list(false);
    let got: Vec<(Vec<String>, Vec<bool>)> = lx
        .commands
        .iter()
        .map(|c| (c.words.clone(), c.redirects.clone()))
        .collect();
    let w = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        got,
        vec![
            (
                w(&["rm", "-f", "\"$a\"", "2", "\"$b\"", "2"]),
                vec![false, false, false, false, true, true]
            ),
            (w(&["rm", "\"$c\"", "in"]), vec![false, false, true]),
            (w(&["x=$(rm \"$c\" < in)"]), vec![false]),
        ]
    );
    // 展開の読み: 空になりうるか
    let risks = |w: &str| rm_operand_risks(w).0;
    assert_eq!(risks("\"$a/$b\""), vec!["$a", "$b"]);
    assert_eq!(risks("\"${a:?}/$b\""), vec!["$b"]);
    assert_eq!(risks("\"$a/x-$b\""), vec!["$a"]);
    assert!(risks("\"$a\"").is_empty());
    assert_eq!(rm_operand_risks("\"$a/x-$b\"").1, "/x-$b");
}

// ---------------------------------------------------------------------------
// 検証スクリプトの器はソケットファイルまで消す（Issue #2399）
// ---------------------------------------------------------------------------

/// 器を落としてソケットファイルまで消す 1 実装（中の `kill-server` は検査しない = 中身そのもの）
const TMUX_SOCKET_LIB: &str = "scripts/lib/tmux-socket.sh";

/// その 1 実装の関数
const TMUX_SOCKET_KILL: &str = "tmux_socket_kill";

/// `kill-server` の後ろでソケットファイルを消す rm を探す範囲（後ろへ数える単純コマンドの数）
const SOCKET_RM_WINDOW: usize = 3;

/// ファイルの単純コマンドを（行, 語の原文）で並びの順に集める。
/// `trap` / `tako_exit_trap` に渡した後始末の文字列は読み直して中のコマンドも並べる
fn script_commands(src: &str) -> Vec<(usize, Vec<String>)> {
    let chars: Vec<char> = src.chars().collect();
    let line_of = |pos: usize| {
        chars[..pos.min(chars.len())]
            .iter()
            .filter(|&&c| c == '\n')
            .count()
            + 1
    };
    let (text, origin) = join_continuations32(src);
    let mut lx = WordLexer::new(&text);
    lx.list(false);
    // `x=$( … )` の中のコマンドは外側より後に読み終わるので、始まりの位置で並べ直す
    let mut cmds: Vec<&LexCommand> = lx.commands.iter().collect();
    cmds.sort_by_key(|c| c.start);
    let mut out = Vec::new();
    for cmd in cmds {
        let line = line_of(origin.get(cmd.start).copied().unwrap_or(chars.len()));
        if let Some((k, name @ ("trap" | "tako_exit_trap"))) = stage_command_name(&cmd.words) {
            let mut args = cmd.words.iter().skip(k + 1).peekable();
            if name == "trap" && args.peek().is_some_and(|a| *a == "--") {
                args.next();
            }
            if let Some(action) = args.next() {
                for (l, words) in script_commands(&shell_unquote(action)) {
                    out.push((line + l - 1, words));
                }
            }
            continue;
        }
        out.push((line, cmd.words.clone()));
    }
    out
}

/// tmux を呼ぶ単純コマンドなら、コマンド名より後ろの語（`tmux` / `/opt/…/tmux` /
/// PATH を偽の tmux へ差し替えたスクリプトが本物を握る `"$REAL_TMUX"` / `"${REAL_TMUX:-tmux}"`）
fn tmux_args(words: &[String]) -> Option<&[String]> {
    let (k, name) = stage_command_name(words)?;
    let bare = shell_unquote(name);
    let is_tmux = bare == "tmux" || (bare.starts_with('$') && bare.contains("TMUX"));
    is_tmux.then(|| &words[k + 1..])
}

/// `-L` に渡した器の名前（原文）
fn tmux_socket_arg(args: &[String]) -> Option<&str> {
    let i = args.iter().position(|a| a == "-L")?;
    args.get(i + 1).map(String::as_str)
}

/// 語の中で展開している変数の名前（`$x` / `${x…}`。`$$` などの特殊変数は数えない）
fn expanded_var_names(word: &str) -> Vec<String> {
    let c: Vec<char> = word.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < c.len() {
        if c[i] == '$' {
            let start = if c.get(i + 1) == Some(&'{') {
                i + 2
            } else {
                i + 1
            };
            let mut end = start;
            while end < c.len()
                && (c[end] == '_'
                    || c[end].is_ascii_alphabetic()
                    || (end > start && c[end].is_ascii_digit()))
            {
                end += 1;
            }
            if end > start {
                out.push(c[start..end].iter().collect());
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

/// 器を起こす印の行（`TAKO_PERSIST=<真>` を渡して GUI を起こす / `tmux -L … new-session`）。
/// 隔離 GUI は `TAKO_PERSIST` を渡さなければ器を作らない（#1979 = `TAKO_ISOLATED` の既定 OFF）ので、
/// 印の無いスクリプトの `kill-server` は空振りの念押しで、ソケットファイルも生まれない
fn tmux_server_starts(cmds: &[(usize, Vec<String>)]) -> Vec<usize> {
    cmds.iter()
        .filter(|(_, words)| {
            let persist = words.iter().any(|w| {
                shell_unquote(w)
                    .strip_prefix("TAKO_PERSIST=")
                    .is_some_and(|v| !matches!(v, "" | "0" | "false" | "off"))
            });
            let new_session = tmux_args(words).is_some_and(|a| {
                tmux_socket_arg(a).is_some() && a.iter().any(|w| w == "new-session" || w == "new")
            });
            persist || new_session
        })
        .map(|(line, _)| *line)
        .collect()
}

/// その単純コマンドが `-L` に `sock` を渡した器のソケットファイルを消す rm か
/// （ソケットの置き場 `tmux-$(id -u)` を名指すか、器の名前の変数をすべて使っている）
fn removes_socket_file(words: &[String], sock: &str) -> bool {
    if stage_command_name(words).is_none_or(|(_, name)| name != "rm") {
        return false;
    }
    let sock_vars = expanded_var_names(sock);
    words.iter().skip(1).any(|w| {
        let vars = expanded_var_names(w);
        w.contains("tmux-") || (!sock_vars.is_empty() && sock_vars.iter().all(|v| vars.contains(v)))
    })
}

/// 監査済みの例外宣言 `# tako:tmux-socket-ok <理由>`（違反行か直前の行。理由の無い宣言は無効）
fn tmux_socket_exception(lines: &[&str], line_no: usize) -> bool {
    let has = |l: &str| {
        l.split("tako:tmux-socket-ok")
            .nth(1)
            .is_some_and(|reason| !reason.trim().is_empty())
    };
    let at = |n: usize| n.checked_sub(1).and_then(|i| lines.get(i)).copied();
    at(line_no).is_some_and(has) || at(line_no.wrapping_sub(1)).is_some_and(has)
}

/// 1 ファイルぶんの検査: 器を起こすか（印の数）と違反（file:line で名指しする文言）
fn tmux_socket_scan(rel: &str, src: &str) -> (usize, Vec<String>) {
    if rel == TMUX_SOCKET_LIB {
        return (0, Vec::new());
    }
    let cmds = script_commands(src);
    let starts = tmux_server_starts(&cmds);
    let Some(&first_start) = starts.first() else {
        return (0, Vec::new());
    };
    let lines: Vec<&str> = src.lines().collect();
    let text = |line: usize| lines.get(line - 1).map_or("", |l| l.trim());
    let mut out = Vec::new();
    let mut cleanups = 0usize;
    for (i, (line, words)) in cmds.iter().enumerate() {
        if stage_command_name(words).is_some_and(|(_, name)| name == TMUX_SOCKET_KILL) {
            cleanups += 1;
            continue;
        }
        let Some(args) = tmux_args(words) else {
            continue;
        };
        let Some(sock) = tmux_socket_arg(args) else {
            continue;
        };
        if !args.iter().any(|w| w == "kill-server") {
            continue;
        }
        cleanups += 1;
        if tmux_socket_exception(&lines, *line) {
            continue;
        }
        let removed = cmds[i + 1..]
            .iter()
            .take(SOCKET_RM_WINDOW)
            .any(|(_, w)| removes_socket_file(w, sock));
        if !removed {
            out.push(format!(
                "{rel}:{line}: 器 {sock} を kill-server で落としたがソケットファイルを消していない \
                 → {TMUX_SOCKET_KILL} {sock} で書く: {}",
                text(*line)
            ));
        }
    }
    if cleanups == 0 {
        out.push(format!(
            "{rel}:{first_start}: 器を起こしているのにどこでも落としていない \
             → 後片付け（EXIT の trap）で {TMUX_SOCKET_KILL} <器の名前> を呼ぶ: {}",
            text(first_start)
        ));
    }
    (starts.len(), out)
}

#[test]
fn 器を起こすスクリプトはソケットファイルまで消す() {
    let root = repo_root();
    let lib = std::fs::read_to_string(root.join(TMUX_SOCKET_LIB)).expect("1 実装が実在する");
    assert!(
        lib.contains(&format!("{TMUX_SOCKET_KILL}() {{")),
        "{TMUX_SOCKET_LIB} が {TMUX_SOCKET_KILL} を定義していない（番犬が案内する先が無い）"
    );
    let mut violations: Vec<String> = Vec::new();
    let mut starting = 0usize;
    for path in shell_scripts() {
        let src = std::fs::read_to_string(&path).expect("読める .sh");
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let (starts, v) = tmux_socket_scan(&rel, &src);
        starting += usize::from(starts > 0);
        violations.extend(v);
    }
    // 走査そのものが空振りしていない（#2399 の時点で器を起こすスクリプトは 40 本）
    assert!(
        starting >= 30,
        "器を起こすスクリプトを {starting} 本しか拾えない（走査の形が実装とずれている）"
    );
    assert!(
        violations.is_empty(),
        "検証スクリプトが起こした器を kill-server で落とした後、ソケットファイルを消していない（#2399。\n\
         tmux は kill-server の後も（最後のセッションが閉じて自分で抜けても）\n\
         $TMUX_TMPDIR/tmux-<uid>/<名前> を残すので、走るたびに 1 個ずつたまる。\n\
         `. \"$REPO_ROOT/{TMUX_SOCKET_LIB}\"` を読み、`{TMUX_SOCKET_KILL} <器の名前>` で落とす。\n\
         EXIT の trap の後片付けに置けば途中で落ちた経路でも片付く。\n\
         .agent/conventions.md「検証スクリプトの器はソケットファイルまで消す」節。\n\
         監査して確かめた箇所だけ、その行か直前の行に `# tako:tmux-socket-ok <理由>` で外せる）:\n{}",
        violations.join("\n")
    );
}

#[test]
fn 番犬は器を落としてソケットファイルを残す形をfile_lineで名指しする() {
    let v = |body: &str| tmux_socket_scan("scripts/x.sh", body).1;
    let one = |body: &str| -> String {
        let got = v(body);
        assert_eq!(got.len(), 1, "{body:?} → {got:?}");
        got[0].clone()
    };
    let gui = "launch_isolated_gui \"$TMP/app.log\" TAKO_PERSIST=1\n";
    // 文言: file:line・器の名前・直し方
    assert!(one(&format!(
        "cleanup() {{\n  tmux -L \"$SOCKET\" kill-server 2>/dev/null\n}}\ntrap cleanup EXIT\n{gui}"
    ))
    .starts_with(
        "scripts/x.sh:2: 器 \"$SOCKET\" を kill-server で落としたがソケットファイルを消していない \
         → tmux_socket_kill \"$SOCKET\" で書く"
    ));
    // 器を起こす印の書き方を問わない（引数・クォート・export・前置の代入・変数・tmux の new-session）
    for start in [
        "launch_isolated_gui \"$log\" TAKO_PERSIST=1",
        "launch_isolated_gui \"$log\" \"TAKO_PERSIST=1\"",
        "launch_isolated_gui \"$log\" TAKO_PERSIST=\"$persist\"",
        "export TAKO_PERSIST=1",
        "TAKO_PERSIST=1 \"$APP_BIN\" &",
        "env TAKO_PERSIST=on \"$APP_BIN\"",
        "tmux -L \"$S\" -f /dev/null new-session -d -s x",
        "\"$REAL_TMUX\" -L \"$S\" new -d",
    ] {
        one(&format!("{start}\ntmux -L \"$S\" kill-server\n"));
    }
    // 落とし方の書き方を問わない（本物を握る変数・条件・ループ・後始末の文字列・置換の中）
    for kill in [
        "\"${REAL_TMUX:-tmux}\" -L \"tako-1989-$$\" kill-server >/dev/null 2>&1 || true",
        "[ -n \"$S\" ] && tmux -L \"$S\" kill-server",
        "for s in $SOCKETS; do tmux -L \"$s\" kill-server; done",
        "trap 'tmux -L \"$S\" kill-server' EXIT",
        "out=\"$(tmux -L \"$S\" kill-server 2>&1)\"",
        "/opt/homebrew/bin/tmux -L x kill-server",
    ] {
        one(&format!("{gui}{kill}\n"));
    }
    // 起こすのに落とさない
    assert!(one(gui).starts_with(
        "scripts/x.sh:1: 器を起こしているのにどこでも落としていない → 後片付け（EXIT の trap）で tmux_socket_kill"
    ));

    // 名指さない形: 1 実装で落とす・直後に置き場のファイルを消す・器を起こさない
    for body in [
        format!("{gui}cleanup() {{ tmux_socket_kill \"$SOCKET\"; }}\n"),
        format!("{gui}tmux_socket_kill \"t2020-new-$$\" \"t2020-legacy-$$\"\n"),
        format!(
            "{gui}tmux -L \"$S\" kill-server >/dev/null 2>&1 || true\n\
             rm -f \"${{TMUX_TMPDIR:-/tmp}}/tmux-$(id -u)/${{S:?}}\"\n"
        ),
        format!(
            "{gui}for name in a b; do\n  tmux -L \"$name\" kill-server\n  rm -f \"$sockdir/$name\"\ndone\n"
        ),
        "launch_isolated_gui \"$log\" TAKO_PERSIST=0\ntmux -L \"$S\" kill-server\n".to_string(),
        "export TAKO_PERSIST=0\ntmux -L \"$S\" kill-server\n".to_string(),
        "tmux -L \"$S\" kill-server\n".to_string(),
        format!("{gui}echo \"TAKO_PERSIST=1\" ; tmux_socket_kill x\n"),
        format!("{gui}# tmux -L \"$S\" kill-server\ntmux_socket_kill \"$S\"\n"),
    ] {
        assert_eq!(v(&body), Vec::<String>::new(), "{body}");
    }
    // 別の器・別の物を消す rm は消したことにしない
    one(&format!(
        "{gui}tmux -L \"$S\" kill-server\nrm -rf \"$TMP\"\n"
    ));
    one(&format!(
        "{gui}tmux -L \"t2020-$arm-$$\" kill-server\nrm -rf \"$TMP/out-$x\"\n"
    ));
    // 例外宣言は理由つきのときだけ効く（その行か直前の行）
    assert!(v(&format!(
        "{gui}# tako:tmux-socket-ok 残骸の検出を確かめるためにわざと残す\ntmux -L \"$S\" kill-server\n"
    ))
    .is_empty());
    assert_eq!(
        v(&format!(
            "{gui}# tako:tmux-socket-ok\ntmux -L \"$S\" kill-server\n"
        ))
        .len(),
        1
    );
    // 1 実装そのものは数えない
    assert!(tmux_socket_scan(
        TMUX_SOCKET_LIB,
        &format!("{gui}out=\"$(tmux -L \"$name\" kill-server 2>&1)\"\n")
    )
    .1
    .is_empty());
}

// ---------------------------------------------------------------------------
// #2228: テストのスタブに素の chmod で実行権を付けない（空打ちの補助 `fake_exec_warm` を通す）
// ---------------------------------------------------------------------------

/// 空打ちの補助の 1 実装（中で `chmod +x` を使う = 数えない）
const FAKE_EXEC_LIB: &str = "scripts/lib/fake-exec.sh";
/// 監査済みの例外宣言 `# tako:chmod-ok <理由>`（その行か直前の行。理由の無い宣言は無効）
const CHMOD_OK_MARKER: &str = "tako:chmod-ok";

/// 素の chmod で実行権を付ける箇所の、#2228 の時点の数（テストのスクリプトごと）。
///
/// **増やさない**（減らすのは自由。0 になったら行ごと消す）。新しいスクリプト・既存のスクリプトに
/// 足すスタブは `fake_exec_warm`（`scripts/lib/fake-exec.sh`）で書く。ここに載っているのは
/// #2222 / #2228 の棚卸しで「上限の無い待ち・打ち切りだけを見る・ディレクトリの権限の戻し」と
/// 仕分けたものを含む既存分で、1 本ずつ直す義務は無い（`.agent/conventions.md` の #2222 の節）
const RAW_CHMOD_EXEC_FROZEN: &[(&str, usize)] = &[
    ("scripts/test-agent-scan-mod-2017.sh", 3),
    ("scripts/test-background-drawer-1946.sh", 1),
    ("scripts/test-bundle-install.sh", 1),
    ("scripts/test-bundle-privacy-1848.sh", 2),
    ("scripts/test-changelog-expand-2150.sh", 1),
    ("scripts/test-changelog-offload-2014.sh", 1),
    ("scripts/test-check-health-mod-1891.sh", 1),
    ("scripts/test-check-health-parallel-1622.sh", 2),
    ("scripts/test-ci-change-scope-2084.sh", 2),
    ("scripts/test-close-record-offload-2657.sh", 1),
    ("scripts/test-external-change-1833.sh", 1),
    ("scripts/test-first-run-1510.sh", 3),
    ("scripts/test-gen-docs-bin-1548.sh", 1),
    ("scripts/test-ipc-timeout-2123.sh", 1),
    ("scripts/test-isolated-gui-defaults-1970.sh", 1),
    ("scripts/test-isolated-gui-user-rc-2627.sh", 1),
    ("scripts/test-launch-gate-2413.sh", 1),
    ("scripts/test-launch-services.sh", 1),
    ("scripts/test-launch-wait-band-2425.sh", 1),
    ("scripts/test-ledger-primary-issue-2199.sh", 1),
    ("scripts/test-limit-resume-restart-1710.sh", 1),
    ("scripts/test-lsp-fetch-1944.sh", 2),
    ("scripts/test-lsp-followup-1769.sh", 1),
    ("scripts/test-lsp-servers-1956.sh", 1),
    ("scripts/test-master-tab-title-2120.sh", 2),
    ("scripts/test-measure-vd-sleep-2313.sh", 1),
    ("scripts/test-mod-band-buttons-1962.sh", 1),
    ("scripts/test-mod-card-click-2159.sh", 2),
    ("scripts/test-mod-chat-1964.sh", 2),
    ("scripts/test-mod-command-cards-1963.sh", 2),
    ("scripts/test-mod-skills-1959.sh", 4),
    ("scripts/test-mod-ui-1960.sh", 1),
    ("scripts/test-nightly-follow-main-2264.sh", 3),
    ("scripts/test-nightly-footprint-watch-2023.sh", 9),
    ("scripts/test-nightly-mod-check-1892.sh", 7),
    ("scripts/test-nightly-queue-path-2119.sh", 2),
    ("scripts/test-nightly-reserve.sh", 3),
    ("scripts/test-nightly-restore-main-2262.sh", 4),
    ("scripts/test-nightly-role-2252.sh", 3),
    ("scripts/test-nofile-limit-2359.sh", 1),
    ("scripts/test-orchestrator-offload-2646.sh", 1),
    ("scripts/test-orchestrator-run-stdio-1745.sh", 1),
    ("scripts/test-paste-guard-2050.sh", 1),
    ("scripts/test-preview-reveal-2247.sh", 1),
    ("scripts/test-queue-1992.sh", 2),
    ("scripts/test-queue-head-of-line-2243.sh", 1),
    ("scripts/test-queue-reservation-2254.sh", 1),
    ("scripts/test-release-promote-1853.sh", 4),
    ("scripts/test-release-retry.sh", 8),
    ("scripts/test-remote-attachment-preview-1472.sh", 2),
    ("scripts/test-remote-autostart-1485.sh", 4),
    ("scripts/test-remote-command-card-1724.sh", 1),
    ("scripts/test-remote-daemon-generation-2518.sh", 1),
    ("scripts/test-remote-fs-1451.sh", 2),
    ("scripts/test-remote-launch-1449.sh", 2),
    ("scripts/test-remote-master-launch.sh", 2),
    ("scripts/test-remote-resources-1999.sh", 1),
    ("scripts/test-remote-role-1452.sh", 1),
    ("scripts/test-remote-setup-deps-1509.sh", 1),
    ("scripts/test-remote-start-offload-1555.sh", 1),
    ("scripts/test-remote-start-while-starting-2613.sh", 1),
    ("scripts/test-remote-status-starting-2608.sh", 1),
    ("scripts/test-remote-stop-status-offload-2630.sh", 1),
    ("scripts/test-remote-tasks-1450b3.sh", 2),
    ("scripts/test-respond-offload-2639.sh", 1),
    ("scripts/test-resume-launch-args-2473.sh", 2),
    ("scripts/test-resume-worker-mcp-2447.sh", 1),
    ("scripts/test-run-board-1952.sh", 1),
    ("scripts/test-runner-runtime-1735.sh", 2),
    ("scripts/test-serve-watch.sh", 1),
    ("scripts/test-session-scan-mod-2041.sh", 1),
    ("scripts/test-sessions-write-2020.sh", 1),
    ("scripts/test-setup-check-profiles-1623.sh", 3),
    ("scripts/test-setup-check-single-source-1505.sh", 1),
    ("scripts/test-setup-continue-1501.sh", 5),
    ("scripts/test-setup-deps-prompt-1499.sh", 1),
    ("scripts/test-setup-mod-first-run-2292.sh", 1),
    ("scripts/test-setup-probe-timeout-1503.sh", 3),
    ("scripts/test-setup-shell-integration-1504.sh", 1),
    ("scripts/test-setup-sleep-guard-once-1621.sh", 1),
    ("scripts/test-solo-tab-title-2127.sh", 2),
    ("scripts/test-spawn-advice-1997.sh", 2),
    ("scripts/test-spawn-launch-1940.sh", 1),
    ("scripts/test-spawn-master-region-2133.sh", 1),
    ("scripts/test-support-snapshot-merge-2104.sh", 1),
    ("scripts/test-tailscale-detect-1816.sh", 3),
    ("scripts/test-tako-cli-path-1502.sh", 2),
    ("scripts/test-third-party-licenses-1851.sh", 1),
    ("scripts/test-tmux-server-nofile-2367.sh", 1),
    ("scripts/test-tree-clipboard-1860.sh", 4),
    ("scripts/test-tree-keyboard-copy-1895.sh", 3),
    ("scripts/test-tree-keys-1908.sh", 1),
    ("scripts/test-tree-multiselect-1867.sh", 3),
    ("scripts/test-ui-thread-offload-1984.sh", 2),
    ("scripts/test-ui-thread-offload-1989.sh", 3),
    ("scripts/test-ui-thread-offload-1991.sh", 2),
    ("scripts/test-ui-thread-wait-1979.sh", 2),
    ("scripts/test-user-task-delivery.sh", 1),
    ("scripts/test-user-task-offload-2086.sh", 1),
    ("scripts/test-user-task-origin-1466.sh", 1),
    ("scripts/test-wait-pr-checks.sh", 2),
    ("scripts/test-worker-min-width.sh", 1),
    ("scripts/test-workspace-search-1694.sh", 1),
];

/// chmod のモードの語が実行権を足すか（`+x` / `u+rwx` / `a=rx` / `755` / `0700`）。
/// `X`（ディレクトリと既に実行できる物だけ）・`-x`・変数を含む語は数えない
fn chmod_mode_grants_exec(mode: &str) -> bool {
    if mode.is_empty() || mode.contains('$') {
        return false;
    }
    if mode.chars().all(|c| c.is_ascii_digit()) {
        return u32::from_str_radix(mode, 8).is_ok_and(|m| m & 0o111 != 0);
    }
    mode.split(',').any(|clause| {
        let mut op = None;
        for ch in clause.chars() {
            match ch {
                '+' | '-' | '=' => op = Some(ch),
                'x' if matches!(op, Some('+' | '=')) => return true,
                _ => {}
            }
        }
        false
    })
}

/// 実行権を足す chmod の単純コマンドの行（行継続は取り除いて読む。行は原文の行）
fn chmod_exec_lines(src: &str) -> Vec<usize> {
    const OPTIONS: &str = "RfhvHLP";
    let chars: Vec<char> = src.chars().collect();
    let line_of = |pos: usize| {
        chars[..pos.min(chars.len())]
            .iter()
            .filter(|&&c| c == '\n')
            .count()
            + 1
    };
    let (text, origin) = join_continuations32(src);
    let mut lx = WordLexer::new(&text);
    lx.list(false);
    let mut out = Vec::new();
    for cmd in &lx.commands {
        let Some((k, "chmod")) = stage_command_name(&cmd.words) else {
            continue;
        };
        let mode = cmd
            .words
            .iter()
            .zip(&cmd.redirects)
            .skip(k + 1)
            .filter(|(_, redirect)| !**redirect)
            .map(|(w, _)| shell_unquote(w))
            .find(|w| {
                !(w == "--"
                    || w.strip_prefix('-').is_some_and(|flags| {
                        !flags.is_empty() && flags.chars().all(|c| OPTIONS.contains(c))
                    }))
            });
        if mode.is_some_and(|m| chmod_mode_grants_exec(&m)) {
            let line = line_of(origin.get(cmd.start).copied().unwrap_or(chars.len()));
            if !out.contains(&line) {
                out.push(line);
            }
        }
    }
    out
}

/// 例外宣言（[`CHMOD_OK_MARKER`]）で外したものを除いた、素の chmod で実行権を足す行
fn raw_chmod_exec_lines(src: &str) -> Vec<usize> {
    let lines: Vec<&str> = src.lines().collect();
    let has = |l: &str| {
        l.split(CHMOD_OK_MARKER)
            .nth(1)
            .is_some_and(|reason| !reason.trim().is_empty())
    };
    let at = |n: usize| n.checked_sub(1).and_then(|i| lines.get(i)).copied();
    chmod_exec_lines(src)
        .into_iter()
        .filter(|&n| !(at(n).is_some_and(has) || at(n.wrapping_sub(1)).is_some_and(has)))
        .collect()
}

/// 1 ファイルぶんの違反（凍結した数を超えたら、素の chmod の行をすべて file:line で並べる）
fn raw_chmod_violations(rel: &str, src: &str, frozen: usize) -> Vec<String> {
    let found = raw_chmod_exec_lines(src);
    if found.len() <= frozen {
        return Vec::new();
    }
    let lines: Vec<&str> = src.lines().collect();
    found
        .iter()
        .map(|&n| {
            format!(
                "{rel}:{n}: 素の chmod で実行権を付けている（{frozen} → {} 箇所）: {}",
                found.len(),
                lines.get(n - 1).map_or("", |l| l.trim())
            )
        })
        .collect()
}

/// 走査の対象（テストのスクリプト = ファイル名が `test-` で始まる `.sh`）を (相対パス, 中身) で
fn test_shell_scripts() -> Vec<(String, String)> {
    let root = repo_root();
    shell_scripts()
        .into_iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("test-"))
        })
        .map(|p| {
            let rel = p
                .strip_prefix(&root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            let src = std::fs::read_to_string(&p).expect("読める .sh");
            (rel, src)
        })
        .collect()
}

#[test]
fn テストのスタブは素のchmodではなく空打ちの補助で実行権を付ける() {
    let frozen = |rel: &str| {
        RAW_CHMOD_EXEC_FROZEN
            .iter()
            .find(|(f, _)| *f == rel)
            .map_or(0, |(_, n)| *n)
    };
    let mut violations = Vec::new();
    for (rel, src) in test_shell_scripts() {
        violations.extend(raw_chmod_violations(&rel, &src, frozen(&rel)));
    }
    assert!(
        violations.is_empty(),
        "テストのスクリプトが作ったスタブに素の chmod で実行権を付けている（#2222 / #2228）。\n\
         macOS は新しいファイルの初回の exec に検査を挟み（他のビルドと重なると数秒）、作りたてのスタブを\n\
         製品の短い上限（probe の 2〜15 秒・GUI の待ち）の中で初めて起こすと偽の赤になる。\n\
         `. \"$REPO_ROOT/scripts/lib/fake-exec.sh\"` を読み、`chmod +x <スタブ>` の代わりに\n\
         `fake_exec_warm <スタブ>...` で実行権を付けて空打ちする（コピーも新しいファイル = 置くたびに掛ける）。\n\
         スタブでない物（ディレクトリの権限の戻し等）は、その行か直前の行に `# {CHMOD_OK_MARKER} <理由>` で外せる\n\
         （.agent/conventions.md の #2222 の節。既存分は RAW_CHMOD_EXEC_FROZEN で数を凍結してある）:\n{}",
        violations.join("\n")
    );
}

#[test]
fn 凍結表は実在するテストのスクリプトだけを載せる() {
    let scripts: Vec<String> = test_shell_scripts()
        .into_iter()
        .map(|(rel, _)| rel)
        .collect();
    for (rel, n) in RAW_CHMOD_EXEC_FROZEN {
        assert!(
            scripts.iter().any(|s| s == rel),
            "RAW_CHMOD_EXEC_FROZEN の {rel} はテストのスクリプトに無い（消した / 改名したなら表の行も消す）"
        );
        assert!(*n > 0, "{rel}: 0 箇所の行は表から消す");
    }
    // 走査が空振りしていない（#2228 の時点で test-*.sh は 250 本超）
    assert!(
        scripts.len() >= 200,
        "テストのスクリプトが {} 本しか採れない",
        scripts.len()
    );
    // 空打ちの補助そのものは test- で始まらない = 走査の対象外
    assert!(!scripts.iter().any(|s| s == FAKE_EXEC_LIB));
}

#[test]
fn 番犬は素のchmodの増加をfile_lineで名指しする() {
    // モードの読み
    for m in [
        "+x", "u+x", "a+rx", "u+rwx", "ug=rwx", "u-w,u+x", "755", "0755", "700", "751", "1",
    ] {
        assert!(chmod_mode_grants_exec(m), "{m}");
    }
    for m in [
        "-x", "644", "000", "u+rw", "u+rwX", "a-x", "600", "$MODE", "",
    ] {
        assert!(!chmod_mode_grants_exec(m), "{m}");
    }
    let lines = |body: &str| raw_chmod_exec_lines(body);
    assert_eq!(
        lines("printf '#!/bin/sh\\n' > \"$B/x\"; chmod +x \"$B/x\"\n"),
        vec![1]
    );
    assert_eq!(lines("echo a\nchmod -R 755 \"$d\" && echo b\n"), vec![2]);
    assert_eq!(lines("command chmod u+x \"$f\"\n"), vec![1]);
    assert_eq!(lines("chmod -- +x \"$f\"\n"), vec![1]);
    assert_eq!(lines("chmod \\\n  +x \"$f\"\n"), vec![1]);
    // 実行権を足さない・chmod でない・文字列の中は数えない
    assert!(lines("chmod -x \"$f\"\nchmod 644 \"$f\"\nchmod -R u+rwX \"$d\"\n").is_empty());
    assert!(lines("echo 'chmod +x x'\n# chmod +x x\n").is_empty());
    assert!(lines("cat <<'EOF'\nchmod +x x\nEOF\n").is_empty());
    // 例外宣言は理由つきのときだけ効く（その行か直前の行）
    assert!(lines("chmod 755 \"$d\" # tako:chmod-ok ディレクトリの権限の戻し\n").is_empty());
    assert!(lines("# tako:chmod-ok ディレクトリの権限の戻し\nchmod 755 \"$d\"\n").is_empty());
    assert_eq!(lines("# tako:chmod-ok\nchmod 755 \"$d\"\n"), vec![2]);

    // 凍結した数までは通し、超えたら行を並べる
    let two = "chmod +x a\nchmod +x b\n";
    assert!(raw_chmod_violations("scripts/test-x.sh", two, 2).is_empty());
    let got = raw_chmod_violations("scripts/test-x.sh", two, 1);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].starts_with("scripts/test-x.sh:1: "), "{got:?}");
    assert!(got[1].starts_with("scripts/test-x.sh:2: "), "{got:?}");

    // 現行ソースから作り直した逆戻り: #2228 で空打ちへ寄せた 1730 のスタブを素の chmod へ戻すと名指す
    let rel = "scripts/test-runner-runtime-1730.sh";
    let src = std::fs::read_to_string(repo_root().join(rel)).expect("読める");
    assert!(raw_chmod_violations(rel, &src, 0).is_empty(), "現行は通る");
    let warm = "fake_exec_warm \"$STUBS/pipenv\"";
    assert!(
        src.contains(warm),
        "注入が空振りしている（空打ちの行が見つからない）"
    );
    let reverted = src.replacen(warm, "chmod +x \"$STUBS/pipenv\"", 1);
    let want = src.lines().position(|l| l.contains(warm)).unwrap() + 1;
    let got = raw_chmod_violations(rel, &reverted, 0);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].starts_with(&format!("{rel}:{want}: ")), "{got:?}");
}

/// 空打ちの補助（`scripts/lib/fake-exec.sh`）を実際の bash で走らせ、差し込んだ後のスタブを返す
#[cfg(unix)]
fn run_fake_exec_warm(stub_body: &str, env: &[(&str, &str)], times: usize) -> (String, bool) {
    let scratch = tako_core::test_residue::ScratchDir::new("t2228-fake-exec-sh");
    let stub = scratch.path().join("stub");
    std::fs::write(&stub, stub_body).expect("スタブを書ける");
    let calls = vec!["fake_exec_warm \"$2\""; times].join(" && ");
    let mut cmd = std::process::Command::new("/bin/bash");
    cmd.arg("-c")
        .arg(format!(". \"$1\" && {calls}"))
        .arg("_")
        .arg(repo_root().join(FAKE_EXEC_LIB))
        .arg(&stub)
        .env_remove("TAKO_2222_LEGACY")
        .env_remove("TAKO_2222_INJECT_FIRST_EXEC_MS");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("bash を起こせる");
    assert!(out.status.success(), "{out:?}");
    let text = std::fs::read_to_string(&stub).expect("スタブを読める");
    (text, scratch.path().join("body-ran").exists())
}

/// 空打ちの補助は「空打ちの行そのもの」があるときだけ差し込みを飛ばす（#2228）。空打ちの引数の字面を
/// 2〜3 行目に含むだけの書き出し口（`FAKE_EXEC_WARM_ARG='…'` を焼き込んだ write-ts）を、空打ちの行が
/// あると取り違えて差し込まず、空打ちが本文を走らせて作業ディレクトリへスタブを書いていた
#[cfg(unix)]
#[test]
fn 空打ちの補助は空打ちの字面を含む行を空打ちの行と取り違えない() {
    const WARM_LINE: &str = "[ \"${1:-}\" = tako-fake-exec-warm ] && exit 0";
    let body = "#!/bin/bash\nSANDBOX='x'\nFAKE_EXEC_WARM_ARG='tako-fake-exec-warm'\n\
                : > \"$(dirname \"$0\")/body-ran\"\n";
    // 2 回掛けても空打ちの行は 1 行だけ・空打ちは本文を走らせない
    let (text, ran) = run_fake_exec_warm(body, &[], 2);
    assert!(!ran, "空打ちが本文を走らせた:\n{text}");
    assert_eq!(text.lines().nth(1), Some(WARM_LINE), "{text}");
    assert_eq!(
        text.lines().filter(|l| *l == WARM_LINE).count(),
        1,
        "{text}"
    );
    // 注入の行があれば空打ちの行は 3 行目（2 回掛けても増えない）
    let (text, ran) = run_fake_exec_warm(body, &[("TAKO_2222_INJECT_FIRST_EXEC_MS", "1")], 2);
    assert!(!ran, "{text}");
    assert!(
        text.lines()
            .nth(1)
            .is_some_and(|l| l.contains(".first-exec")),
        "{text}"
    );
    assert_eq!(text.lines().nth(2), Some(WARM_LINE), "{text}");
    assert_eq!(
        text.lines().filter(|l| *l == WARM_LINE).count(),
        1,
        "{text}"
    );
    // 修正前の形（A/B）: 差し込むが起こさない
    let (text, ran) = run_fake_exec_warm(body, &[("TAKO_2222_LEGACY", "1")], 1);
    assert!(!ran, "{text}");
    assert_eq!(text.lines().nth(1), Some(WARM_LINE), "{text}");
}

// ---------------------------------------------------------------------------
// set -e の下で書き込みの最中に子の SIGCHLD が届く（bash 3.2 の EINTR。Issue #2690）
// ---------------------------------------------------------------------------

/// 監査済みの例外宣言 `# tako:sigchld-ok <理由>`（その行か直前の行。理由の無い宣言は無効）
const SIGCHLD_OK_MARKER: &str = "tako:sigchld-ok";

/// `set -e` の下（呼び手の `set -e` を継ぐライブラリを含む）で待たずに走らせる子の、#2690 の時点の数
/// （スクリプトごと。例外宣言のものは数えない）。
///
/// **増やさない**。減らしたら表も同じ数へ減らす（余りを残すと同じファイルの別の行で増やせる）。
/// 0 になったら行ごと消す。PR の CI 待ちと merge の 5 本（`PR_GATE_SCRIPTS`）は載せない。
/// ここに載っているのは「`find -print0` の NUL 区切り（置換は NUL を運べない）」「起こしたまま
/// 残す常駐（隔離 GUI・caffeinate・消し続けるループ）」を含む既存分で、1 本ずつ直す義務は無い
/// （`.agent/conventions.md` の #2690 / #2736 の節に、実害の条件ごとの棚卸しの表）
const ASYNC_CHILD_ERREXIT_FROZEN: &[(&str, usize)] = &[
    ("scripts/check-claude-mod.sh", 1),
    ("scripts/lib/bundle-privacy.sh", 1),
    ("scripts/lib/isolated-gui.sh", 1),
    ("scripts/lib/virtual-display.sh", 1),
    ("scripts/promo/build-explainer.sh", 2),
    ("scripts/promo/check-readings.sh", 1),
    ("scripts/promo/lib.sh", 3),
    ("scripts/promo/narrate.sh", 1),
    ("scripts/test-nightly-reserve.sh", 1),
    ("scripts/test-serve-watch.sh", 1),
];

/// 終了コードと結論の行を呼び手（master・CI・merge の判定）が読むので、待たずに走らせる子を
/// 1 つも持たない（凍結表にも載せない）スクリプト。#2690 はここで起きた
const PR_GATE_SCRIPTS: &[&str] = &[
    "scripts/wait-pr-checks.sh",
    "scripts/merge-pr.sh",
    "scripts/lib/gh-retry.sh",
    "scripts/lib/pr-conflict.sh",
    "scripts/lib/pr-workflow-gap.sh",
];

fn sigchld_exception(lines: &[&str], line_no: usize) -> bool {
    let has = |l: &str| {
        l.split(SIGCHLD_OK_MARKER)
            .nth(1)
            .is_some_and(|reason| !reason.trim().is_empty())
    };
    let at = |n: usize| n.checked_sub(1).and_then(|i| lines.get(i)).copied();
    at(line_no).is_some_and(has) || at(line_no.wrapping_sub(1)).is_some_and(has)
}

/// 1 ファイルの、`set -e` の下で待たずに走らせる子（例外宣言のものを除く）を (行, 種類) で返す。
///
/// macOS 同梱の bash 3.2 は SIGCHLD のハンドラを SA_RESTART なしで張る（4.2 から付く）。子が
/// 終わったとき、シェルが stdout / stderr への write の中で待っていると（パイプの読み手が同じ
/// パイプを読んでいる最中・満杯）、write は EINTR で返り、`echo` / `printf` は
/// `write error: Interrupted system call` で失敗し、`set -e` の下ではそこで 1 で抜けて後ろの行
/// （結論の行）が走らない（5 = 届かない・赤の 1 の区別が化ける。割り込まれた行の文字は libc が持って
/// いて終わるときに出る）。`$( … )` / パイプラインの子はシェルが待って刈り取るので、書き込みの最中には
/// 届かない。待たずに走らせる子 = `<( … )` / `>( … )` と背景の `&` だけが、いつ終わるか決まらない。
/// 実際に割り込まれるのは**子が生きている間に本体で書く行**で、本体で書かないループ・本体に前景の子が
/// あるループは、SIGCHLD をシェルが read や前景の子の待ちで受けるので落ちない（#2736 で実測）。
/// 規則はそこまで見分けず、待たずに走らせる子そのものを名指す（実害の形は字句解析では決めきれない）
fn errexit_async_children(rel: &str, src: &str) -> Vec<(usize, AsyncChild)> {
    if !(declares_errexit(src, &shell_commands(src)) || is_sourced_library(rel)) {
        return Vec::new();
    }
    let chars: Vec<char> = src.chars().collect();
    let lines: Vec<&str> = src.lines().collect();
    let line_of = |pos: usize| {
        chars[..pos.min(chars.len())]
            .iter()
            .filter(|&&c| c == '\n')
            .count()
            + 1
    };
    // 行継続を取り除いてから読む（`done \⏎ < <(X)`）。名指す行は原文の行
    let (text, origin) = join_continuations32(src);
    let mut lx = WordLexer::new(&text);
    lx.list(false);
    lx.asyncs
        .iter()
        .map(|&(pos, kind)| {
            let at = origin.get(pos).copied().unwrap_or(chars.len());
            (line_of(at), kind)
        })
        .filter(|&(n, _)| !sigchld_exception(&lines, n))
        .collect()
}

/// 1 ファイルぶんの違反（凍結した数を超えたら、待たずに走らせる子の行をすべて file:line で並べる）
fn errexit_async_violations(rel: &str, src: &str, frozen: usize) -> Vec<String> {
    let found = errexit_async_children(rel, src);
    if found.len() <= frozen {
        return Vec::new();
    }
    let how = if declares_errexit(src, &shell_commands(src)) {
        "set -e を宣言"
    } else {
        "set -e を宣言した側から source される"
    };
    let lines: Vec<&str> = src.lines().collect();
    found
        .iter()
        .map(|&(n, kind)| {
            let (what, hint) = match kind {
                AsyncChild::ProcSub => (
                    "プロセス置換",
                    "`done < <(X)` は `done <<<\"$(X)\"`（置換の子はシェルが待って刈り取る）",
                ),
                AsyncChild::Background => (
                    "背景の &",
                    "書き込む前に wait で刈り取る形にするか、前景で走らせる",
                ),
            };
            format!(
                "{rel}:{n}: {what}（{how}・{frozen} → {} 箇所）→ {hint}: {}",
                found.len(),
                lines.get(n - 1).map_or("", |l| l.trim())
            )
        })
        .collect()
}

fn frozen_async_children(rel: &str) -> usize {
    ASYNC_CHILD_ERREXIT_FROZEN
        .iter()
        .find(|(f, _)| *f == rel)
        .map_or(0, |(_, n)| *n)
}

/// 走査の対象（リポジトリ全体の `.sh`）を (相対パス, 中身) で
fn all_shell_scripts() -> Vec<(String, String)> {
    let root = repo_root();
    shell_scripts()
        .into_iter()
        .map(|p| {
            let rel = p
                .strip_prefix(&root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            let src = std::fs::read_to_string(&p).expect("読める .sh");
            (rel, src)
        })
        .collect()
}

#[test]
fn set_eの下で書き込みの最中に届く子のsigchldを増やさない() {
    let mut violations = Vec::new();
    for (rel, src) in all_shell_scripts() {
        violations.extend(errexit_async_violations(
            &rel,
            &src,
            frozen_async_children(&rel),
        ));
    }
    assert!(
        violations.is_empty(),
        "`set -e` の下（呼び手の set -e を継ぐ scripts/lib/ を含む）で、待たずに走らせる子\n\
         （`<( … )` / `>( … )`・背景の `&`）を増やしている（#2690）。CI の macOS の /bin/bash 3.2 は\n\
         SIGCHLD を SA_RESTART なしで受けるので、その子が終わった瞬間にシェルが stdout / stderr への\n\
         write の中で待っていると `echo: write error: Interrupted system call` になり、set -e で\n\
         そこから先が走らない（結論の行が出ず、終了コードの意味が化ける。5.x では起きない）。\n\
         `done < <(X)` は `done <<<\"$(X)\"` へ（置換の子はシェルが待って刈り取る = 書き込みの最中に\n\
         SIGCHLD が届かない）。背景の `&` は、終わるまでの間に何も書かない（wait で刈り取ってから書く）\n\
         と監査して確かめた箇所だけ、その行か直前の行に `# {SIGCHLD_OK_MARKER} <理由>` で外せる\n\
         （.agent/conventions.md「シェルスクリプトは macOS 同梱の bash 3.2 で通す」節。既存分は\n\
         ASYNC_CHILD_ERREXIT_FROZEN で数を凍結してある）:\n{}",
        violations.join("\n")
    );
}

#[test]
fn 凍結表は今の数と一致しprの待ちとmergeは子を持たない() {
    let scripts = all_shell_scripts();
    let count = |rel: &str| {
        scripts
            .iter()
            .find(|(r, _)| r == rel)
            .map(|(r, s)| errexit_async_children(r, s).len())
    };
    // 1 つ目で止めずに全部を並べる（直す人が 1 回で全体を見られるように）
    let mut problems: Vec<String> = Vec::new();
    for (rel, n) in ASYNC_CHILD_ERREXIT_FROZEN {
        match count(rel) {
            None => problems.push(format!(
                "ASYNC_CHILD_ERREXIT_FROZEN の {rel} は無い（消した / 改名したなら表の行も消す）"
            )),
            Some(_) if *n == 0 => problems.push(format!("{rel}: 0 箇所の行は表から消す")),
            Some(actual) if actual < *n => problems.push(format!(
                "{rel}: 待たずに走らせる子が {actual} 箇所に減った（表は {n}）→ 表も {actual} へ減らす\n  \
                 （余りを残すと同じファイルの別の行で増やせる。0 なら行ごと消す）"
            )),
            Some(actual) if actual > *n => problems.push(format!(
                "{rel}: 待たずに走らせる子が {n} → {actual} 箇所に増えた → 増やさない\n  \
                 （行は set_eの下で書き込みの最中に届く子のsigchldを増やさない が file:line で名指す）"
            )),
            Some(_) => {}
        }
    }
    // PR の CI 待ちと merge は、凍結表にも例外宣言にも逃がさない（#2690 はここで起きた）
    for rel in PR_GATE_SCRIPTS {
        if ASYNC_CHILD_ERREXIT_FROZEN.iter().any(|(f, _)| f == rel) {
            problems.push(format!("{rel} は凍結表に載せない（#2690）"));
        }
        let Some((_, src)) = scripts.iter().find(|(r, _)| r == rel) else {
            problems.push(format!(
                "{rel} が無い（改名したなら PR_GATE_SCRIPTS も直す）"
            ));
            continue;
        };
        if let Some(i) = src.lines().position(|l| l.contains(SIGCHLD_OK_MARKER)) {
            problems.push(format!(
                "{rel}:{}: PR の CI 待ちと merge は `# {SIGCHLD_OK_MARKER}` で外さない（#2690）",
                i + 1
            ));
        }
        for v in errexit_async_violations(rel, src, 0) {
            problems.push(format!(
                "{v}\n  （PR の CI 待ちと merge は 0 のまま。結論の行が出ず終了コードが化ける = #2690）"
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // 走査が空振りしていない（#2690 の時点で .sh は 300 本超）
    assert!(
        scripts.len() >= 200,
        ".sh が {} 本しか採れない",
        scripts.len()
    );
}

#[test]
fn 番犬は書き込みの最中に届く子の形をfile_lineで名指しする() {
    use AsyncChild::{Background, ProcSub};
    let e = |body: &str| {
        errexit_async_children("scripts/x.sh", &format!("set -euo pipefail\n{body}\n"))
    };

    // #2690 で踏んだ形: wait-pr-checks.sh の結果の一覧（並べ替えの子）と期待名の読み込み（パイプライン）
    assert_eq!(
        e("while IFS=$'\\t' read -r a b; do\n  echo \"[$a] $b\"\ndone < <(LC_ALL=C sort -t$'\\t' -k2 <<<\"$RAW\")\necho 結論"),
        vec![(4, ProcSub)]
    );
    assert_eq!(
        e("while IFS= read -r n; do\n  X+=(\"$n\")\ndone < <(expected | awk '!seen[$0]++')"),
        vec![(4, ProcSub)]
    );
    // 書き手側のプロセス置換・1 行に 2 つ・置換の中・行継続の後（名指す行は原文の行）
    assert_eq!(e("echo x > >(cat >&2)"), vec![(2, ProcSub)]);
    assert_eq!(e("diff <(a) <(b)"), vec![(2, ProcSub), (2, ProcSub)]);
    assert_eq!(e("x=\"$(cat <(echo a))\""), vec![(2, ProcSub)]);
    assert_eq!(
        e("while read -r l; do :; done \\\n  < <(sort f)"),
        vec![(3, ProcSub)]
    );
    // 背景の &（1 行・複数行のサブシェル・置換の中）
    assert_eq!(e("sleep 1 &"), vec![(2, Background)]);
    assert_eq!(e("(\n  sleep 1\n) &\necho x"), vec![(4, Background)]);
    assert_eq!(e("x=$(sleep 1 & echo y)"), vec![(2, Background)]);

    // 待って刈り取る子・& を含むだけの別の演算子・文字列やコメントの中は名指さない
    for body in [
        "while read -r l; do echo \"$l\"; done <<<\"$(sort f)\"",
        "x=\"$(sort f | awk '{print}')\"",
        "a && b",
        "cmd >&2",
        "cmd 2>&1 | tee f",
        "cmd |& tee f",
        "cmd &>/dev/null",
        "cmd &>>log",
        "(( a & b ))",
        "[[ -n a && -n b ]]",
        "echo '<(x) &'",
        "echo \"<(x) &\"",
        "# done < <(x) &",
        "cat <<'X'\ndone < <(x) &\nX",
    ] {
        assert_eq!(e(body), Vec::new(), "名指してはいけない: {body}");
    }

    // set -e の無いスクリプトは対象外（行は欠けうるが終了コードは化けない）。呼び手の set -e を継ぐ
    // ライブラリと shebang の -e は対象
    let p = "while read -r l; do :; done < <(sort f)\n";
    assert_eq!(errexit_async_children("scripts/x.sh", p), Vec::new());
    assert_eq!(
        errexit_async_children("scripts/lib/x.sh", p),
        vec![(1, ProcSub)]
    );
    assert_eq!(
        errexit_async_children("scripts/promo/lib.sh", p),
        vec![(1, ProcSub)]
    );
    assert_eq!(
        errexit_async_children("scripts/x.sh", "#!/bin/bash -e\ncmd &\n"),
        vec![(2, Background)]
    );

    // 例外宣言は理由つきのときだけ効く（その行か直前の行）
    assert_eq!(
        e("# tako:sigchld-ok 終わるまで何も書かず wait で刈り取る\ncmd &"),
        Vec::new()
    );
    assert_eq!(
        e("cmd & # tako:sigchld-ok 終わるまで何も書かない"),
        Vec::new()
    );
    assert_eq!(e("# tako:sigchld-ok\ncmd &"), vec![(3, Background)]);

    // 凍結した数までは通し、超えたら全部の行を file:line で並べる
    let src = "set -e\ndiff <(a) <(b)\n";
    assert!(errexit_async_violations("scripts/x.sh", src, 2).is_empty());
    let v = errexit_async_violations("scripts/x.sh", src, 1);
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(
        v[0].starts_with("scripts/x.sh:2: プロセス置換（set -e を宣言・1 → 2 箇所）"),
        "{v:?}"
    );
    let v = errexit_async_violations("scripts/lib/x.sh", "cmd &\n", 0);
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(
        v[0].starts_with(
            "scripts/lib/x.sh:1: 背景の &（set -e を宣言した側から source される・0 → 1 箇所）"
        ),
        "{v:?}"
    );
}

// ---------------------------------------------------------------------------
// bash 3.2 は置換の中の case の腕の `)` で置換を閉じる（Issue #2996）
// ---------------------------------------------------------------------------

/// 1 ファイルの、`$( … )` / `<( … )` / `>( … )` の中で**パターンを `(` で開いていない case の腕**が
/// 始まる行（例外宣言のものを除く・昇順・重複なし）。
///
/// macOS 同梱の bash 3.2 は置換の中身を、閉じの `)` を数えるだけで切り出す（case を知らない）。
/// `"$(case "$x" in a*) …;; esac)"` は `a*)` の `)` で置換が閉じ、中身の `case "$x" in a*` が実行時に
/// `syntax error near unexpected token` で落ちる（置換は空になり、続きは文字のまま残る）。
/// クォートの外の置換なら残りが構文エラーになってスクリプトごと読めない。`"…"` の中の置換は
/// **`bash -n` も bash 5 も通す**ので、3.2 でその行を走らせたときにだけ見つかる（#2986 で踏んだ）。
/// 腕を `(a*)` と開けば括弧の数が合うので 3.2 でも通る。バッククォートの中・素の `( … )` の中・
/// クォートされたヒアドキュメントの本文は括弧を数えないので通る（どの形が落ちるかの表は `CASE_SUBST_FORMS`。
/// `置換の中のcaseの読みは実のbash32と食い違わない` が実の 3.2 と突き合わせる）
fn bare_case_arm_lines(src: &str) -> Vec<usize> {
    let chars: Vec<char> = src.chars().collect();
    let lines: Vec<&str> = src.lines().collect();
    let line_of = |pos: usize| {
        chars[..pos.min(chars.len())]
            .iter()
            .filter(|&&c| c == '\n')
            .count()
            + 1
    };
    let exempt = |n: usize| {
        let at = |k: usize| k.checked_sub(1).and_then(|i| lines.get(i));
        at(n).is_some_and(|l| audited_exception(l))
            || at(n.wrapping_sub(1)).is_some_and(|l| audited_exception(l))
    };
    // 行継続を取り除いてから読む（3.2 も取り除いてから読む = #2352）。名指す行は原文の行
    let (text, origin) = join_continuations32(src);
    let mut lx = WordLexer::new(&text);
    lx.list(false);
    lx.bare_arms_in_subst
        .iter()
        .map(|&pos| line_of(origin.get(pos).copied().unwrap_or(chars.len())))
        .collect::<std::collections::BTreeSet<usize>>()
        .into_iter()
        .filter(|&n| !exempt(n))
        .collect()
}

/// 1 ファイルぶんの違反（file:line で名指しする文言）
fn bare_case_arm_violations(rel: &str, src: &str) -> Vec<String> {
    let lines: Vec<&str> = src.lines().collect();
    bare_case_arm_lines(src)
        .into_iter()
        .map(|n| {
            format!(
                "{rel}:{n}: `$( … )` / `<( … )` の中の case の腕のパターンが `(` で開いていない（3.2 は腕の `)` で置換を閉じる）: {}",
                lines.get(n - 1).map_or("", |l| l.trim())
            )
        })
        .collect()
}

/// 形の表: (スクリプト, 番犬が名指す行, 正しく読んだときの標準出力)。名指す行が空の形は 3.2 でも
/// 同じ出力になり、名指す形は 3.2 だと出力が化ける（`/bin/bash` 3.2.57 で 1 つずつ確かめた。
/// `置換の中のcaseの読みは実のbash32と食い違わない` が常設で突き合わせる）
const CASE_SUBST_FORMS: &[(&str, &[usize], &str)] = &[
    // 落ちる形（#2996 の残りの 3 本の形を含む）
    (
        r#"x=a; echo "$(case "$x" in a*) echo in ;; *) echo out ;; esac)""#,
        &[1],
        "in",
    ),
    (
        "x=a; y=$(\ncase \"$x\" in\n  a*) echo in ;;\n  (*) echo out ;;\nesac\n); echo \"$y\"",
        &[3],
        "in",
    ),
    (
        "x=a; y=\"$(case \"$x\" in\n  (b) echo b ;;\n  a) echo in ;;\nesac)\"; echo \"$y\"",
        &[3],
        "in",
    ),
    (r#"x=a; cat <(case "$x" in a) echo in ;; esac)"#, &[1], "in"),
    (
        r#"x=a; echo "$([ 1 = 1 ] && case "$x" in a*) true ;; *) false ;; esac && echo 1 || echo 0)""#,
        &[1],
        "1",
    ),
    (
        r#"x=a; echo "$(printf 'a\nb\n' | while read -r p; do case "$p" in a) echo A ;; esac; done)""#,
        &[1],
        "A",
    ),
    (
        r#"x=a; echo "$(f() { case "$1" in a) echo F ;; esac; }; f a)""#,
        &[1],
        "F",
    ),
    (
        r#"x=a; echo "${u:-$(case "$x" in a) echo D ;; esac)}""#,
        &[1],
        "D",
    ),
    (
        r#"x=a; echo "$(case "$x" in (a) echo in ;; b) echo b ;; esac)""#,
        &[1],
        "in",
    ),
    (
        r#"x=a; echo "$(case "$x" in a|b) echo in ;; esac)""#,
        &[1],
        "in",
    ),
    (
        r#"x=a; echo "$(echo "$(case "$x" in a) echo in ;; esac)")""#,
        &[1],
        "in",
    ),
    (
        r#"x=a; echo "$( ( case "$x" in a) echo in ;; esac ) )""#,
        &[1],
        "in",
    ),
    (
        r#"x=a; echo "$(case "$x" in (a) case b in b) echo nest ;; esac ;; esac)""#,
        &[1],
        "nest",
    ),
    (
        "x=a; cat <<EOF\nv=$(case \"$x\" in a) echo in ;; *) echo out ;; esac)\nEOF",
        &[2],
        "v=in",
    ),
    (
        r#"x=a; arr=( $(case "$x" in a) echo in ;; esac) ); echo "${arr[0]}""#,
        &[1],
        "in",
    ),
    (
        "x=a; echo \"$(case \"$x\" in \\\na) echo in ;; esac)\"",
        &[2],
        "in",
    ),
    // 通る形
    (
        r#"x=a; echo "$(case "$x" in (a*) echo in ;; (*) echo out ;; esac)""#,
        &[],
        "in",
    ),
    (r#"x=a; cat <(case "$x" in (a) echo in ;; esac)"#, &[], "in"),
    (
        r#"x=a; echo "$(f() { case "$1" in (a) echo F ;; esac; }; f a)""#,
        &[],
        "F",
    ),
    (
        "x=a; echo `case \"$x\" in a*) echo in ;; *) echo out ;; esac`",
        &[],
        "in",
    ),
    (r#"x=a; ( case "$x" in a) echo SUB ;; esac )"#, &[], "SUB"),
    (r#"x=a; echo "[$(case "$x" in esac)]""#, &[], "[]"),
    (r#"x=a; case "$x" in a) echo top ;; esac"#, &[], "top"),
    (
        r#"x=a; case "$(echo "$x")" in *"$(echo a)"*) echo pat ;; esac"#,
        &[],
        "pat",
    ),
    (
        r#"x=a; f() { case "$1" in a) echo F ;; esac; }; f a"#,
        &[],
        "F",
    ),
    (
        "x=a; cat <<'EOF'\nv=$(case \"$x\" in a) echo in ;; esac)\nEOF",
        &[],
        "v=$(case \"$x\" in a) echo in ;; esac)",
    ),
    (
        r#"echo 'v=$(case a in b) c;; esac)'"#,
        &[],
        "v=$(case a in b) c;; esac)",
    ),
    (
        r#"x=a; echo in # $(case "$x" in a) echo in ;; esac)"#,
        &[],
        "in",
    ),
    (r#"echo "$(echo case x in a)""#, &[], "case x in a"),
];

#[test]
fn 置換の中のcaseの腕はパターンを括弧で開く() {
    let mut violations = Vec::new();
    for (rel, src) in all_shell_scripts() {
        violations.extend(bare_case_arm_violations(&rel, &src));
    }
    assert!(
        violations.is_empty(),
        "`$( … )` / `<( … )` の中の case で、腕のパターンを `(` で開いていない（#2996）。CI の macOS の\n\
         /bin/bash 3.2 は置換の中身を閉じの `)` の数だけで切り出すので、`a*)` の `)` で置換が閉じ、\n\
         実行時に構文エラーになる（`bash -n` と bash 5 は通す）。腕を `(a*)` / `(*)` と開くか、置換の外\n\
         （関数・if）で判定する。監査して確かめた箇所だけ、その行か直前の行に `# tako:bash32-ok <理由>` で外せる）:\n{}",
        violations.join("\n")
    );
}

#[test]
fn 検査は置換の中で括弧で開かない腕だけを名指す() {
    for (src, lines, _) in CASE_SUBST_FORMS {
        assert_eq!(
            bare_case_arm_lines(src),
            lines.to_vec(),
            "名指す行が違う: {src}"
        );
    }
    // 表は落ちる形と通る形の両方を持つ（片方だけだと過大・過小の片側しか見ない）
    assert!(CASE_SUBST_FORMS.iter().any(|(_, l, _)| l.is_empty()));
    assert!(CASE_SUBST_FORMS.iter().any(|(_, l, _)| !l.is_empty()));
}

#[test]
fn 番犬は置換の中のcaseの腕をfile_lineで名指しする() {
    let bad = r#"check "$(case "$out" in *IDLE*) echo 1 ;; *) echo 0 ;; esac)" "idle""#;
    let src = format!("#!/bin/bash\nset -euo pipefail\n{bad}\n");
    let v = bare_case_arm_violations("scripts/x.sh", &src);
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(
        v[0].starts_with(
            "scripts/x.sh:3: `$( … )` / `<( … )` の中の case の腕のパターンが `(` で開いていない"
        ),
        "{v:?}"
    );
    assert!(v[0].ends_with(bad), "{v:?}");
    // 1 行に腕が 2 つあっても 1 件。直した形は名指さない
    let fixed = r#"check "$(case "$out" in (*IDLE*) echo 1 ;; (*) echo 0 ;; esac)" "idle""#;
    assert!(bare_case_arm_violations("scripts/x.sh", fixed).is_empty());

    // 例外宣言は理由つきのときだけ効く（その行か直前の行）
    let lib = "scripts/lib/x.sh";
    assert!(bare_case_arm_violations(
        lib,
        &format!("# tako:bash32-ok bash 5 だけで走る（Windows の Git Bash）\n{bad}")
    )
    .is_empty());
    assert!(
        bare_case_arm_violations(lib, &format!("{bad}  # tako:bash32-ok bash 5 だけで走る"))
            .is_empty()
    );
    assert_eq!(
        bare_case_arm_violations(lib, &format!("# tako:bash32-ok\n{bad}")).len(),
        1
    );
    // 2 行前の宣言は効かない
    assert_eq!(
        bare_case_arm_violations(lib, &format!("# tako:bash32-ok 理由\n:\n{bad}")).len(),
        1
    );
}

#[test]
fn 置換の中のcaseの読みは実のbash32と食い違わない() {
    let bash = std::env::var(BASH32_ENV)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/bin/bash".to_string());
    match bash32_gate(cfg!(target_os = "macos"), &bash, bash_version(&bash)) {
        Bash32Gate::Run => {}
        Bash32Gate::Skip(reason) => {
            eprintln!("skip（置換の中の case の突き合わせ。#2996）: {reason}");
            return;
        }
        Bash32Gate::Fail(reason) => panic!("置換の中の case の突き合わせ（#2996）: {reason}"),
    }
    let mut problems = Vec::new();
    for (src, lines, want) in CASE_SUBST_FORMS {
        let out = clean_bash(&bash)
            .args(["-c", src])
            .output()
            .expect("bash 3.2 を起こす");
        let got = String::from_utf8_lossy(&out.stdout);
        let reads_right = got.trim_end_matches('\n') == *want;
        // 番犬が名指さない形 = 3.2 でも正しく読める・名指す形 = 3.2 では出力が化ける
        if reads_right != lines.is_empty() {
            problems.push(format!(
                "{src}\n  番犬: {}・3.2: {}（出力 {got:?}・stderr {:?}）",
                if lines.is_empty() {
                    "名指さない"
                } else {
                    "名指す"
                },
                if reads_right {
                    "正しく読む"
                } else {
                    "読み違える"
                },
                String::from_utf8_lossy(&out.stderr)
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "置換の中の case の表が実の bash 3.2（{bash}）と食い違う:\n{}",
        problems.join("\n")
    );
}
