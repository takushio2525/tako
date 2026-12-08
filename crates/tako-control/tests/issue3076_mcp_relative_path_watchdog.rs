//! **#3076 の番犬**: MCP の相対パスが GUI のプロセスの cwd で解かれる形へ戻らないようにする。
//!
//! ## 何が起きていたのか
//!
//! CLI はパスの引数を**呼び手の cwd で絶対にしてから**送る（`absolutize` / `resolve_cli_path`）。MCP の写し
//! （`crates/tako-control/src/mcp/request.rs`）は相対パスを解く処理を 1 つも持たず、`tako_file_op` の
//! `path` / `paths` / `dest`・`tako_open_dir` の `path`・`tako_create_tab` の `cwd`・`tako_todo` の
//! `attachments` は相対のまま dispatch（GUI のプロセス）へ届き、**GUI のプロセスの cwd**（Finder / Dock
//! から起こした .app なら `/`）で解かれていた。`tako_open_dir {path: "."}` が `/` を開き、`rename` / `trash`
//! が呼び手とは別のリポジトリの同名のファイルに当たりうる = CLI と MCP の 1:1 の破れ。
//!
//! #3076 で、相対パスは**基準のペイン（MCP は `pane` の引数、無ければ呼び出し元）の cwd** で解く小道具
//! （dispatch の `path_in_pane_cwd` / `path_in_request_pane`）の 1 実装へ寄せた。基準が無い・cwd が分からない
//! ときは日英の理由で断る。写しはパス系の欄を `pane_path_arg` / `pane_paths_arg` で読み、基準のペイン
//! （`path_base(args, caller)` / `target_pane(args, caller)` / `pane: caller`）を要求へ載せる。
//!
//! #3084 で、CLI も相対を素通ししていた欄（split / links の `cwd`・send の `attachments`・projects / task gate /
//! context budget の `cwd`・config share の `path`）も同じ小道具へ寄せた。`pane` が対象（分割元・送り先・
//! 読むペイン）を指すツールと `pane` を持たないツールは、基準（呼び出し元）を `base_pane: caller` で運ぶ。
//! 表 [`DECLARED`] に残るのは、別の機械のパス・ファイルのパスでない欄・dispatch が相対を断る欄だけ。
//!
//! ## ここで止めるもの
//!
//! 1. [`パス系の引数は解く小道具か宣言を通る`] — `build_request` の各ツールの腕で、パス系の欄
//!    （[`PATH_KEYS`]）の値の読み（`*_arg(args, "<欄>")`）が、解く小道具（[`RESOLVE`]）を通るか、表
//!    [`DECLARED`] に (ツール, 欄, 扱い) の宣言があること。解く小道具を通る腕は基準のペイン（[`BASES`]）を
//!    渡していること。表の行が実際の読みに 1 つも当たらなければ（古い宣言）それも名指す。名指しは file:line
//! 2. [`dispatchはプロセスのcwdで相対パスを解かない`] — `dispatch.rs` の製品のコードに `current_dir()` が
//!    無く、`.is_relative()` は小道具の本体（[`HELPERS`]）の中だけにあること（#3076 より前の手書きの形 =
//!    `if p.is_relative() { if let Some(cwd) = … { p = cwd.join(p) } }` と `current_dir().join(p)`）
//! 3. [`修正前の形を名指しできる`] — 注入（小道具を素の `str_arg` へ戻す・基準を外す・dispatch の手書き・
//!    `current_dir()`・古い宣言）を 1 と 2 が file:line で名指す
//!
//! ## この番犬が見ないもの（相方）
//!
//! dispatch の受け口が小道具を通るかは振る舞いで見る: `dispatch.rs` のテスト
//! `issue3076_相対パスは呼び出し元ペインのcwdで解く`（ペインの cwd = A・プロセスの cwd = B で 5 つの引数が
//! A 基準に解かれ、A/B の旧アーム `TAKO_3076_LEGACY=1` では B 基準・断り・相対のまま保存になる）と
//! `issue3076_基準の無い相対パスは断り絶対パスは変わらない`。写しが基準を運ぶことは `src/mcp/tests.rs` の
//! `issue3076_パス系の引数は呼び出し元を基準として運ぶ`。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

const REQUEST: &str = "crates/tako-control/src/mcp/request.rs";
const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";

/// パス系の欄（ローカルのファイル・フォルダを指しうる名前）
const PATH_KEYS: &[&str] = &["path", "paths", "dest", "cwd", "attachments"];

/// 解く小道具（相対のまま写し、dispatch が基準のペインの cwd で解く）
const RESOLVE: &[&str] = &["pane_path_arg", "pane_paths_arg"];

/// 解く小道具を使う腕が渡すべき基準のペイン（どれか 1 つ）
const BASES: &[&str] = &[
    "path_base(args, caller)",
    "target_pane(args, caller)",
    "pane: caller",
    // #3084: `pane` が対象（分割元・送り先・読むペイン）を指すツールと、`pane` を持たないツールの基準の欄
    "base_pane: caller",
];

/// 解く小道具を通らないパス系の欄の扱いの宣言（ツール, 欄, 扱い）。足すときは扱いを 1 行で書く
const DECLARED: &[(&str, &str, &str)] = &[
    (
        "tako_menu",
        "path",
        "メニューの道（`ファイル > 開く` の形。ファイルのパスではない）",
    ),
    (
        "tako_git_stage",
        "paths",
        "git が対象ペインの cwd のリポジトリで解く（git の引数そのもの）",
    ),
    (
        "tako_git_unstage",
        "paths",
        "git が対象ペインの cwd のリポジトリで解く（git の引数そのもの）",
    ),
    (
        "tako_orchestrator_profiles",
        "cwd",
        "dispatch が相対を断る（`CwdNotAbsolute`。#1056。CLI も同じ関数を通る = 1:1。#3084 で確かめた）",
    ),
    (
        "tako_remote_shortcuts",
        "path",
        "add も remove も相対を断る（`ShortcutError::NotAbsolute`。remove は #3084。CLI も同じ関数を通る = 1:1）",
    ),
    (
        "tako_tree_folder",
        "path",
        "dispatch が相対を断る（`NotAbsolutePath`。CLI は絶対にしてから送る）",
    ),
    (
        "tako_remote_folder",
        "path",
        "SSH 先のパス（この機械のパスではない）",
    ),
    (
        "tako_task_checkpoint",
        "cwd",
        "チェックポイントに記録する値（ファイルを開かない）",
    ),
    (
        "tako_run_defaults",
        "cwd",
        "相対はファイルのフォルダ基準（FR-3.18 / #1732。ペインの cwd ではない）",
    ),
];

/// `.is_relative()` を書いてよい本体（dispatch の相対パスの解き方の 1 実装）
const HELPERS: &[&str] = &["fn path_in_pane_cwd(", "fn path_in_request_pane("];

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

/// 製品のコード（テスト領域を空白へ潰した本文。行番号は保たれる = #1420）
fn production(src: &str) -> String {
    production_range::scan(src).text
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

/// `anchor` の後ろの最初の `{` から対応する `}` までの範囲（ちょうど 1 か所でなければ Err）
fn body_of(text: &str, anchor: &str) -> Result<(usize, usize), String> {
    let code = production_range::code_view::code_view(text);
    let hits: Vec<usize> = code.match_indices(anchor).map(|(i, _)| i).collect();
    match hits.as_slice() {
        [at] => {
            let open = code[*at..]
                .find('{')
                .map(|o| at + o)
                .ok_or_else(|| format!("`{anchor}` の本体が無い"))?;
            Ok((open, matching(code.as_bytes(), open)))
        }
        [] => Err(format!("`{anchor}` が無い（改名したなら番犬も追うこと）")),
        many => Err(format!("`{anchor}` が {} か所ある", many.len())),
    }
}

/// 識別子の 1 文字か
fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `build_request` の本体を腕（ツール）ごとに区切る: (ツール名, 腕の頭の位置, 腕の終わり)
fn arms(text: &str, body: (usize, usize)) -> Vec<(String, usize, usize)> {
    let mut heads: Vec<(String, usize)> = Vec::new();
    let mut at = 0usize;
    for line in text.split_inclusive('\n') {
        if at >= body.0 && at < body.1 {
            // 腕の頭 = 字下げ 8 の `"tako_…"`（入れ子の match の腕は字下げが深い）
            if let Some(rest) = line.strip_prefix("        \"tako_") {
                let name: String = rest.chars().take_while(|c| *c != '"').collect();
                heads.push((format!("tako_{name}"), at));
            }
        }
        at += line.len();
    }
    let mut out = Vec::new();
    for (i, (name, start)) in heads.iter().enumerate() {
        let end = heads.get(i + 1).map_or(body.1, |(_, s)| *s);
        out.push((name.clone(), *start, end));
    }
    out
}

/// 読み 1 つ: (位置, 小道具の名前, 欄)
fn path_reads(code: &str, from: usize, to: usize) -> Vec<(usize, String, String)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    for (at, _) in code[from..to].match_indices("args") {
        let pos = from + at;
        let end = pos + "args".len();
        if (pos > 0 && is_ident(bytes[pos - 1])) || bytes.get(end).copied().is_some_and(is_ident) {
            continue;
        }
        // `args` の手前は空白を飛ばして `(`（rustfmt が `str_vec_arg(\n    args,` と割った形も同じに見る）
        let mut p = pos;
        while p > 0 && bytes[p - 1].is_ascii_whitespace() {
            p -= 1;
        }
        if p == 0 || bytes[p - 1] != b'(' {
            continue;
        }
        let open = p - 1;
        // 直前の識別子（小道具の名前）
        let mut s = open;
        while s > 0 && is_ident(bytes[s - 1]) {
            s -= 1;
        }
        let name = &code[s..open];
        if !name.ends_with("arg") {
            continue;
        }
        // `args` の後ろ: 空白・`,`・空白・`"欄"`
        let rest = code[end..].trim_start();
        let Some(rest) = rest.strip_prefix(',') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('"') else {
            continue;
        };
        let key: String = rest.chars().take_while(|c| *c != '"').collect();
        if PATH_KEYS.contains(&key.as_str()) {
            out.push((s, name.to_string(), key));
        }
    }
    out
}

/// 1. request.rs のパス系の欄の読みの検査
fn request_problems(src: &str) -> Vec<String> {
    let production = production(src);
    let body = match body_of(&production, "pub(super) fn build_request(") {
        Ok(body) => body,
        Err(e) => return vec![format!("{REQUEST}:1 {e}")],
    };
    // コメントだけを潰した眺め（欄の名前の文字列は残す。説明文の中の `pane: caller` などを拾わない）。
    // バイト長は変わらないので位置・行番号はそのまま使える
    let text = production_range::code_view::without_comments(&production);
    let mut problems = Vec::new();
    let mut used: BTreeSet<(&str, &str)> = BTreeSet::new();
    let all_arms = arms(&text, body);
    if all_arms.len() < 50 {
        problems.push(format!(
            "{REQUEST}:1 build_request の腕が {} 本しか見つからない（区切り方が字下げの変化に追従していない）",
            all_arms.len()
        ));
    }
    for (tool, start, end) in &all_arms {
        let arm = &text[*start..*end];
        let has_base = BASES.iter().any(|b| arm.contains(b));
        for (at, helper, key) in path_reads(&text, *start, *end) {
            let line = line_of(&text, at);
            if RESOLVE.contains(&helper.as_str()) {
                if !has_base {
                    problems.push(format!(
                        "{REQUEST}:{line} {tool} の `{key}` を解く小道具 `{helper}` で読んでいるが、腕が基準の\
                         ペインを渡していない（{}）。相対パスは dispatch が要求の `pane` の cwd で解くので、\
                         無いと必ず断られる（#3076）",
                        BASES.join(" / ")
                    ));
                }
                continue;
            }
            match DECLARED
                .iter()
                .find(|(t, k, _)| t == tool && *k == key.as_str())
            {
                Some((t, k, _)) => {
                    used.insert((t, k));
                }
                None => problems.push(format!(
                    "{REQUEST}:{line} {tool} の `{key}` を `{helper}` で読んでいる。相対パスの扱いが決まっていない: \
                     ローカルのパスなら `pane_path_arg` / `pane_paths_arg` で読み、基準のペイン（`path_base(args, \
                     caller)`）を要求へ載せて dispatch の `path_in_request_pane` で解く。リモートのパス・dispatch が\
                     断る等なら番犬の表 DECLARED に扱いを書く（#3076。相対のまま GUI へ送ると GUI のプロセスの cwd = \
                     .app なら `/` で解かれる）"
                )),
            }
        }
    }
    for (tool, key, why) in DECLARED {
        if !used.contains(&(*tool, *key)) {
            problems.push(format!(
                "{REQUEST}:1 番犬の表 DECLARED の ({tool}, {key}) に当たる読みが無い（{why}）。\
                 小道具へ寄せたか欄を外したなら表の行も消すこと"
            ));
        }
    }
    problems
}

/// 2. dispatch.rs の手書きの相対パスの解き方の検査
fn dispatch_problems(src: &str) -> Vec<String> {
    let text = production(src);
    let code = production_range::code_view::code_view(&text);
    let mut problems = Vec::new();
    let mut ranges = Vec::new();
    for anchor in HELPERS {
        match body_of(&text, anchor) {
            Ok(range) => ranges.push(range),
            Err(e) => problems.push(format!("{DISPATCH}:1 {e}")),
        }
    }
    for (at, _) in code.match_indices("current_dir()") {
        problems.push(format!(
            "{DISPATCH}:{} `current_dir()` を使っている。dispatch は GUI のプロセスで走り、そのプロセスの cwd は\
             呼び手と関係が無い（.app は `/`）。相対パスは `path_in_request_pane` / `path_in_pane_cwd` で基準の\
             ペインの cwd に解く（#3076）",
            line_of(&text, at)
        ));
    }
    for (at, _) in code.match_indices(".is_relative()") {
        if ranges
            .iter()
            .any(|(open, close)| (*open..*close).contains(&at))
        {
            continue;
        }
        problems.push(format!(
            "{DISPATCH}:{} 相対パスを手書きで解いている（`.is_relative()`）。解き方は `path_in_pane_cwd` / \
             `path_in_request_pane` の 1 実装へ寄せる（cwd が分からないときに黙って GUI のプロセスの cwd で\
             解かず、日英の理由で断る。#3076）",
            line_of(&text, at)
        ));
    }
    problems
}

#[test]
fn パス系の引数は解く小道具か宣言を通る() {
    let problems = request_problems(&original(REQUEST));
    assert!(
        problems.is_empty(),
        "MCP の写しのパス系の欄に相対パスの扱いが決まっていない読みがある（{} 件）:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn dispatchはプロセスのcwdで相対パスを解かない() {
    let problems = dispatch_problems(&original(DISPATCH));
    assert!(
        problems.is_empty(),
        "dispatch に相対パスの手書きの解き方がある（{} 件）:\n{}",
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

/// 注入した本文で、`marker` の行が `file:line` で名指されるか
fn assert_names(problems: &[String], file: &str, injected: &str, marker: &str, needle: &str) {
    let at = injected.find(marker).expect("注入した行がある");
    let line = line_of(injected, at);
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

    // (a) tako_open_dir の path を修正前の素の読みへ戻す
    let injected = inject(
        &request,
        "            path: pane_path_arg(args, \"path\")?.ok_or_else(|| missing(\"path\"))?,\n            focus: bool_arg(args, \"focus\")?,\n            pane: path_base(args, caller)?,\n",
        "            path: str_arg(args, \"path\")?.ok_or_else(|| missing(\"path\"))?,\n            focus: bool_arg(args, \"focus\")?,\n            pane: path_base(args, caller)?,\n",
    );
    assert_names(
        &request_problems(&injected),
        REQUEST,
        &injected,
        "            path: str_arg(args, \"path\")?.ok_or_else(|| missing(\"path\"))?,\n            focus",
        "tako_open_dir の `path` を `str_arg`",
    );

    // (b) tako_create_tab の cwd
    let injected = inject(
        &request,
        "            cwd: pane_path_arg(args, \"cwd\")?,\n            pane: path_base(args, caller)?,\n",
        "            cwd: str_arg(args, \"cwd\")?,\n            pane: path_base(args, caller)?,\n",
    );
    assert_names(
        &request_problems(&injected),
        REQUEST,
        &injected,
        "            cwd: str_arg(args, \"cwd\")?,\n            pane: path_base",
        "tako_create_tab の `cwd`",
    );

    // (c) tako_todo の attachments（配列の素の読み）
    let injected = inject(
        &request,
        "            attachments: pane_paths_arg(args, \"attachments\")?,\n",
        "            attachments: str_vec_arg(args, \"attachments\")?,\n",
    );
    assert_names(
        &request_problems(&injected),
        REQUEST,
        &injected,
        "            attachments: str_vec_arg(args, \"attachments\")?,\n",
        "tako_todo の `attachments` を `str_vec_arg`",
    );

    // (d) tako_file_op の paths（rustfmt が改行で割った形でも同じに見る）
    let injected = inject(
        &request,
        "            if let Some(paths) = pane_paths_arg(args, \"paths\")? {\n",
        "            if let Some(paths) = str_vec_arg(\n                args,\n                \"paths\",\n            )? {\n",
    );
    assert_names(
        &request_problems(&injected),
        REQUEST,
        &injected,
        "            if let Some(paths) = str_vec_arg(\n",
        "tako_file_op の `paths`",
    );

    // (e) 解く小道具を使ったまま基準のペインを外す（dispatch で必ず断られる形）
    let injected = inject(
        &request,
        "            focus: bool_arg(args, \"focus\")?,\n            pane: path_base(args, caller)?,\n        },\n        \"tako_open_remote\"",
        "            focus: bool_arg(args, \"focus\")?,\n            pane: None,\n        },\n        \"tako_open_remote\"",
    );
    assert_names(
        &request_problems(&injected),
        REQUEST,
        &injected,
        "            path: pane_path_arg(args, \"path\")?.ok_or_else(|| missing(\"path\"))?,\n            focus",
        "基準の\
         ペインを渡していない",
    );

    // (f) 表の古い宣言（欄を外したのに行が残った）
    let injected = inject(
        &request,
        "            cwd: str_arg(args, \"cwd\")?,\n            before:",
        "            before:",
    );
    let problems = request_problems(&injected);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("(tako_run_defaults, cwd)") && p.contains("当たる読みが無い")),
        "古い宣言を名指ししない: {problems:#?}"
    );

    // (j) #3084: split の cwd を修正前の素の読みへ戻す（表から外したので扱いの無い読みとして名指す）
    let injected = inject(
        &request,
        "                cwd: pane_path_arg(args, \"cwd\")?,\n                focus: bool_arg(args, \"focus\")?,\n",
        "                cwd: str_arg(args, \"cwd\")?,\n                focus: bool_arg(args, \"focus\")?,\n",
    );
    assert_names(
        &request_problems(&injected),
        REQUEST,
        &injected,
        "                cwd: str_arg(args, \"cwd\")?,\n                focus",
        "tako_split_pane の `cwd` を `str_arg`",
    );

    // (k) #3084: `pane` を持たないツールで基準（呼び出し元）を外す
    let injected = inject(
        &request,
        "            no_push: bool_arg(args, \"no_push\")?.unwrap_or(false),\n            // #3084: 相対の path / target（ローカルのとき）の基準は呼び出し元\n            base_pane: caller,\n",
        "            no_push: bool_arg(args, \"no_push\")?.unwrap_or(false),\n            base_pane: None,\n",
    );
    assert_names(
        &request_problems(&injected),
        REQUEST,
        &injected,
        "            path: pane_path_arg(args, \"path\")?,\n            remote:",
        "基準の\
         ペインを渡していない",
    );

    // (l) #3084: send の添付を修正前の素の読みへ戻す
    let injected = inject(
        &request,
        "            let attachments = pane_paths_arg(args, \"attachments\")?.unwrap_or_default();\n",
        "            let attachments = str_vec_arg(args, \"attachments\")?.unwrap_or_default();\n",
    );
    assert_names(
        &request_problems(&injected),
        REQUEST,
        &injected,
        "            let attachments = str_vec_arg(args, \"attachments\")?",
        "tako_send_input の `attachments` を `str_vec_arg`",
    );

    let dispatch = original(DISPATCH);

    // (g) open_file の手書き（#3076 より前の形）
    let injected = inject(
        &dispatch,
        "    let resolved = path_in_pane_cwd(host, &path, Some(target))?;\n    // 解決は境界（B26）を通す（保存・応答・子プロセスへ渡る値。#970）\n    let resolved = tako_core::platform::path::canonicalize(&resolved).map_err(|e| {\n        Reason::CannotOpenFile {\n            path: path.clone(),",
        "    let mut resolved = std::path::PathBuf::from(&path);\n    if resolved.is_relative() {\n        if let Some(cwd) = host.session(target).and_then(|s| s.cwd()) {\n            resolved = cwd.join(resolved);\n        }\n    }\n    // 解決は境界（B26）を通す（保存・応答・子プロセスへ渡る値。#970）\n    let resolved = tako_core::platform::path::canonicalize(&resolved).map_err(|e| {\n        Reason::CannotOpenFile {\n            path: path.clone(),",
    );
    assert_names(
        &dispatch_problems(&injected),
        DISPATCH,
        &injected,
        "    if resolved.is_relative() {\n        if let Some(cwd) = host.session(target)",
        "手書きで解いている",
    );

    // (h) copy_absolute_path の GUI の cwd の join（#3076 より前の形）
    let injected = inject(
        &dispatch,
        "                FileOpKind::CopyAbsolutePath => Ok(json!({ \"path\": path.display().to_string() })),\n",
        "                FileOpKind::CopyAbsolutePath => {\n                    let abs = std::env::current_dir().unwrap_or_default().join(&path);\n                    Ok(json!({ \"path\": abs.display().to_string() }))\n                }\n",
    );
    assert_names(
        &dispatch_problems(&injected),
        DISPATCH,
        &injected,
        "                    let abs = std::env::current_dir()",
        "`current_dir()`",
    );

    // (i) 小道具の名前を変えたら（本体の範囲を見失う）黙って緑にならない
    let injected = inject(&dispatch, "fn path_in_pane_cwd(", "fn path_in_cwd_of(");
    let problems = dispatch_problems(&injected);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("`fn path_in_pane_cwd(` が無い")),
        "小道具の名前を変えた注入を名指ししない: {problems:#?}"
    );
}
