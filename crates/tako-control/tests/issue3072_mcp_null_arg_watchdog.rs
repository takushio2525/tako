//! **#3072 の番犬**: MCP の引数の読みが、`null` の欄を「渡した」扱いにする形へ戻らないようにする。
//!
//! ## 何が起きていたのか
//!
//! MCP の引数は **`null` = 渡していない** が契約（型つきの小道具 `u64_arg` / `str_arg` / `bool_arg` は
//! `null` を `None` に読み、#2743 のテストは `keys: null` を「渡していない」と固定している）。ところが
//! `tako_send_input` の click の腕と `tako_settings` の paste_guard 専用欄の判定は欄の有無を
//! `args.get(k).is_some()` で見ていたので、省略可の欄を `null` で埋めて送るクライアント（スキーマの全欄を
//! 出して未使用を `null` にする形）の呼び出しが「click と text は一緒に使えない」「pane は paste_guard の
//! ときだけ」という関係のない断りで落ちた。CLI は `null` を作れないので MCP の経路だけで落ちる = 1:1 の
//! 食い違い。同じ根で `tako_remote_setup` の `answers`・`tako_task_gate` の `criteria`・引数のまとまりを
//! 型へ写す `tako_setup` / `tako_mod`（action=ui）も `null` を値として運んでいた。
//!
//! #3072 で、引数の欄の読みを小道具 `arg`（`null` は `None`）の 1 か所へ寄せた。欄の有無は `given`、
//! まとまりは `given_fields`（`null` の欄を落とす）、型つきの `*_arg` もすべて `arg` を通る。
//!
//! ## ここで止めるもの
//!
//! 1. [`引数の欄を直に読まない`] — `crates/tako-control/src/mcp/` の製品のコードで、`args` の直の読み
//!    （[`DIRECT`]: `args.get(` / `args.contains_key(` / `args.as_object(` / `args.clone()` / `args[` ほか）が
//!    許した 3 か所（[`ALLOWED`]）の外に無いこと。あれば file:line で名指す。rustfmt が `args` と
//!    `.get(` を行で分けた形も同じに見る
//! 2. [`修正前の形を名指しできる`] — 注入（click の腕・paste_guard の判定・`contains_key` の形・
//!    改行を挟んだ形・special_tool の読み・まとまりの丸写し・小道具の素の読み）を 1 が file:line で名指す
//!
//! ## この番犬が見ないもの（相方）
//!
//! 変数名が `args` でない読み（`let a = args; a.get(..)`）は字面では捉えられない。振る舞いの側は
//! `src/mcp/tests.rs` の `issue3072_全ツールでnull埋めは省略と同じ`（カタログの全ツールで、省略可の欄を
//! 全部 `null` で埋めた呼び出しが省いた呼び出しと同じ Request / 同じ断りになる）が見張る。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

/// 走査する範囲（MCP の引数を読むモジュール）
const MCP_DIR: &str = "crates/tako-control/src/mcp";
const REQUEST: &str = "crates/tako-control/src/mcp/request.rs";
const MOD: &str = "crates/tako-control/src/mcp/mod.rs";

/// `args` の直の読み（`args` の直後に空白・改行を挟んで続く形）
const DIRECT: &[&str] = &[
    ".get(",
    ".get_mut(",
    ".contains_key(",
    ".as_object(",
    ".as_object_mut(",
    ".pointer(",
    ".clone()",
    ".take()",
    "[",
];

/// 直に読んでよい所（本体の中だけ）
struct Allowed {
    file: &'static str,
    /// 範囲の頭（原文で探す。ちょうど 1 か所）。範囲はその後ろの最初の `{` の対応まで
    anchor: &'static str,
    why: &'static str,
}

const ALLOWED: &[Allowed] = &[
    Allowed {
        file: REQUEST,
        anchor: "pub(super) fn arg<'a>(",
        why: "欄の読みの 1 か所（null を None にする）",
    },
    Allowed {
        file: REQUEST,
        anchor: "fn given_fields(",
        why: "まとまりの読み（null の欄を落とす）",
    },
    Allowed {
        file: REQUEST,
        anchor: "pub(super) fn validate_known_params(",
        why: "未知の鍵の検査（鍵の名前だけを見る。値は読まない）",
    },
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

/// `MCP_DIR` の `.rs` の相対パス（並びは固定）
fn mcp_files() -> Vec<String> {
    let root = workspace_root();
    let mut out: Vec<String> = std::fs::read_dir(root.join(MCP_DIR))
        .unwrap_or_else(|e| panic!("{MCP_DIR} が読める: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .map(|p| {
            p.strip_prefix(&root)
                .expect("ワークスペースの中")
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    out.sort();
    out
}

/// 原文（注入の元）
fn original(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める: {e}"))
}

/// 製品のコード（テスト領域を空白へ潰した本文。行番号は保たれる = #1420）。`injected` で 1 ファイルだけ差し替える
fn production(injected: &[(&str, &str)]) -> BTreeMap<String, String> {
    mcp_files()
        .into_iter()
        .map(|rel| {
            let src = match injected.iter().find(|(file, _)| *file == rel) {
                Some((_, text)) => text.to_string(),
                None => original(&rel),
            };
            let text = production_range::scan(&src).text;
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

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// 許した所の本体の範囲（`(開き, 閉じの次)`）。ちょうど 1 か所でなければ名指しの文
fn allowed_ranges(
    texts: &BTreeMap<String, String>,
) -> Result<Vec<(String, usize, usize)>, Vec<String>> {
    let mut ranges = Vec::new();
    let mut problems = Vec::new();
    for allowed in ALLOWED {
        let Some(text) = texts.get(allowed.file) else {
            problems.push(format!(
                "{}:1 が走査の範囲に無い（{}）",
                allowed.file, allowed.why
            ));
            continue;
        };
        let code = production_range::code_view::code_view(text);
        let hits: Vec<usize> = code.match_indices(allowed.anchor).map(|(i, _)| i).collect();
        match hits.as_slice() {
            [at] => {
                let Some(open) = code[*at..].find('{').map(|o| at + o) else {
                    problems.push(format!(
                        "{}:{} `{}` の本体が無い",
                        allowed.file,
                        line_of(text, *at),
                        allowed.anchor
                    ));
                    continue;
                };
                ranges.push((
                    allowed.file.to_string(),
                    open,
                    matching(code.as_bytes(), open),
                ));
            }
            [] => problems.push(format!(
                "{}:1 に `{}` が無い（{}。改名したなら番犬の ALLOWED も追うこと）",
                allowed.file, allowed.anchor, allowed.why
            )),
            many => problems.push(format!(
                "{}:{} `{}` が {} か所ある（{}）",
                allowed.file,
                line_of(text, many[0]),
                allowed.anchor,
                many.len(),
                allowed.why
            )),
        }
    }
    if problems.is_empty() {
        Ok(ranges)
    } else {
        Err(problems)
    }
}

/// 1. `args` の直の読みの検査
fn direct_read_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let ranges = match allowed_ranges(texts) {
        Ok(ranges) => ranges,
        Err(problems) => return problems,
    };
    let mut out = Vec::new();
    for (file, text) in texts {
        let code = production_range::code_view::code_view(text);
        let bytes = code.as_bytes();
        for (at, _) in code.match_indices("args") {
            let end = at + "args".len();
            if (at > 0 && is_ident(bytes[at - 1])) || bytes.get(end).copied().is_some_and(is_ident)
            {
                continue;
            }
            // rustfmt は長い連鎖を `args\n    .get(..)` へ折る
            let rest = code[end..].trim_start();
            let Some(form) = DIRECT.iter().find(|form| rest.starts_with(**form)) else {
                continue;
            };
            if ranges
                .iter()
                .any(|(f, open, close)| f == file && (*open..*close).contains(&at))
            {
                continue;
            }
            out.push(format!(
                "{file}:{} 引数の欄を `args{form}` で直に読んでいる。MCP の引数は null = 渡していないが契約で、\
                 直の読みは null を「渡した」扱いにしやすい（`is_some()` で欄の有無を見ると、省略可の欄を null で\
                 埋めて送るクライアントの呼び出しが関係のない断りで落ちる）。`arg` / `given` / `given_fields` / \
                 型つきの `*_arg` を通す（#3072）",
                line_of(text, at)
            ));
        }
    }
    out
}

#[test]
fn 引数の欄を直に読まない() {
    let texts = production(&[]);
    for must in [REQUEST, MOD] {
        assert!(
            texts.contains_key(must),
            "{must} が走査の範囲に無い: {:?}",
            texts.keys()
        );
    }
    let problems = direct_read_problems(&texts);
    assert!(
        problems.is_empty(),
        "MCP の引数の欄を直に読んでいる所がある（{} 件）:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

fn inject(text: &str, from: &str, to: &str) -> String {
    assert_eq!(
        text.matches(from).count(),
        1,
        "注入の元 `{from}` がちょうど 1 か所ある（無ければ番犬の注入を追うこと）"
    );
    text.replacen(from, to, 1)
}

/// 注入した本文で、`marker` の行が `file:line` で名指されるか（`needle` = 名指しの文に含まれる字面）
fn assert_names(file: &str, injected: &str, marker: &str, needle: &str) {
    let at = injected.find(marker).expect("注入した行がある");
    let line = line_of(injected, at);
    let problems = direct_read_problems(&production(&[(file, injected)]));
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with(&format!("{file}:{line} ")) && p.contains(needle)),
        "注入（{file}:{line} `{marker}`）が `{needle}` で名指しされない: {problems:#?}"
    );
}

#[test]
fn 修正前の形を名指しできる() {
    let request = original(REQUEST);

    // (a) click の腕を修正前の `args.get(..).is_some()` へ戻す
    let injected = inject(
        &request,
        "        \"tako_send_input\" if given(args, \"click\") => {\n            if given(args, \"text\") {\n",
        "        \"tako_send_input\" if args.get(\"click\").is_some() => {\n            if args.get(\"text\").is_some() {\n",
    );
    assert_names(
        REQUEST,
        &injected,
        "args.get(\"click\").is_some()",
        "`args.get(`",
    );
    assert_names(
        REQUEST,
        &injected,
        "args.get(\"text\").is_some()",
        "`args.get(`",
    );

    // (b) tako_settings の paste_guard 専用欄の判定を修正前へ戻す
    let injected = inject(
        &request,
        "            .find(|k| given(args, k))\n",
        "            .find(|k| args.get(*k).is_some())\n",
    );
    assert_names(
        REQUEST,
        &injected,
        ".find(|k| args.get(*k).is_some())",
        "`args.get(`",
    );

    // (c) `contains_key` で欄の有無を見る形
    let injected = inject(
        &request,
        "            .find(|k| given(args, k))\n",
        "            .find(|k| args.as_object().is_some_and(|o| o.contains_key(*k)))\n",
    );
    assert_names(
        REQUEST,
        &injected,
        ".find(|k| args.as_object()",
        "`args.as_object(`",
    );

    // (d) rustfmt が行で分けた形（`args` と `.get(` のあいだに改行）
    let injected = inject(
        &request,
        "            let click = arg(args, \"click\")\n                .and_then(Value::as_object)\n",
        "            let click = args\n                .get(\"click\")\n                .and_then(Value::as_object)\n",
    );
    assert_names(
        REQUEST,
        &injected,
        "            let click = args\n",
        "`args.get(`",
    );

    // (e) 引数のまとまりを丸写しする形（tako_setup の答え・修正前は null の欄が残った）
    let injected = inject(
        &request,
        "            let mut answers = given_fields(args);\n",
        "            let mut answers = args.as_object().cloned().unwrap_or_default();\n",
    );
    assert_names(
        REQUEST,
        &injected,
        "            let mut answers = args.as_object()",
        "`args.as_object(`",
    );
    let injected = inject(
        &request,
        "            answers: arg(args, \"answers\").cloned(),\n",
        "            answers: args.get(\"answers\").cloned(),\n",
    );
    assert_names(
        REQUEST,
        &injected,
        "            answers: args.get(",
        "`args.get(`",
    );

    // (f) 型つきの小道具を素の読みへ戻す（null を None に読んでいても、1 か所の外で読む形は名指す）
    let injected = inject(
        &request,
        "pub(super) fn str_arg(args: &Value, key: &str) -> Result<Option<String>, String> {\n    match arg(args, key) {\n        None => Ok(None),\n",
        "pub(super) fn str_arg(args: &Value, key: &str) -> Result<Option<String>, String> {\n    match args.get(key) {\n        None | Some(Value::Null) => Ok(None),\n",
    );
    assert_names(
        REQUEST,
        &injected,
        "    match args.get(key) {\n        None | Some(Value::Null) => Ok(None),",
        "`args.get(`",
    );

    // (g) 添え字の読み
    let injected = inject(
        &request,
        "            let criteria_val = arg(args, \"criteria\")",
        "            let criteria_val = Some(&args[\"criteria\"])",
    );
    assert_names(
        REQUEST,
        &injected,
        "            let criteria_val = Some(&args[",
        "`args[`",
    );

    // (h) special_tool（build_request を通らない）の読みを素の形へ戻す
    let module = original(MOD);
    let injected = inject(
        &module,
        "        let task_id = arg(&args, \"task_id\")\n",
        "        let task_id = args\n            .get(\"task_id\")\n",
    );
    assert_names(
        MOD,
        &injected,
        "        let task_id = args\n",
        "`args.get(`",
    );

    // (i) 許した所の名前を変えたら（本体の範囲を見失う）黙って緑にならない
    let injected = inject(
        &request,
        "pub(super) fn arg<'a>(",
        "pub(super) fn field<'a>(",
    );
    let problems = direct_read_problems(&production(&[(REQUEST, &injected)]));
    assert!(
        problems
            .iter()
            .any(|p| p.contains("pub(super) fn arg<'a>(") && p.contains("ALLOWED")),
        "許した所の名前を変えた注入を名指ししない: {problems:#?}"
    );
}
