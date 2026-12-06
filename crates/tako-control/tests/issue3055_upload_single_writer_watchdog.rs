//! **#3055 の番犬**: スマホの添付（remote daemon の `POST /api/upload`）が、CLI / MCP の添付と同じ
//! 書き手の 1 実装（`tako_core::uploads`）を通らない形へ戻さない。
//!
//! ## 何が起きていたのか
//!
//! スマホの受け口 `handle_upload` は `tako_core::uploads` から定数 2 つ（`MAX_BYTES` / `DIR_NAME`）だけを
//! 借り、置き場を素の `create_dir_all` で作って `save_received_file`（`private_file::create` = 切り詰め）で
//! 書いていた。そのため同じ名前の添付を続けて送ると前の 1 件が黙って消え（入力欄へ同じパスが 2 行入る）、
//! スマホが先に作った置き場には中身を git へ載せない `.gitignore` が置かれず、以後も置かれなかった
//! （`uploads::ensure_dir` は「初めて作ったときだけ」置いていた）。
//!
//! いまは `handle_upload` → `store_upload` → `tako_core::uploads::stage_bytes` を通り、ファイルの添付
//! （`stage_all`）と置き場の用意（`ensure_dir` = `.gitignore` を無ければ置く）と書き手（`write_new` =
//! `create_new` で上書きせず `名前-2.拡張子` へずらす）を共有する。
//!
//! ## ここで止めるもの
//!
//! 1. [`受け口は添付の1実装を通る`] — `crates/tako-control/src/remote.rs` の形を file:line で拘束する:
//!    - `fn handle_upload` は `store_upload(` を呼び、置き場や添付を自分で作らない・書かない
//!    - `fn store_upload` は A/B の腕（`if …issue3055_legacy() {`）の外で `uploads::stage_bytes(` を通し、
//!      自分で作らない・書かない。修正前の書き方 `store_upload_legacy(` を呼ぶのはその腕の中だけ
//!    - 修正前の書き手 `save_received_file(` を呼ぶのは `store_upload_legacy` だけ
//! 2. [`添付の1実装は上書きせずgitignoreを無ければ置く`] — `crates/tako-core/src/uploads.rs` の形:
//!    - `stage_bytes` / `stage_all` は `ensure_dir(` を通し、`write_new(`（`copy_new(` 経由）で書く
//!    - `write_new` は `private_file::create_new(` で作る（切り詰める `private_file::create(` へ戻さない）
//!    - `ensure_dir` は A/B の腕の外で `ensure_gitignore(` を呼び、「在るか」を自分で見て分けない
//!    - `ensure_gitignore` は `create_new(true)` で置く（在るもの・リンクに書かない）
//! 3. [`ab_のゲートは検証プロセスの内側の1か所`] — `TAKO_3055_LEGACY` を読むのは製品コードに 1 か所で、
//!    `is_verification_process()` の門の内側
//! 4. [`修正前の形の注入を名指す`] — 1 と 2 の検査が、上の形を外した注入を file:line で名指すこと
//!
//! ## 相方
//!
//! 単体テスト `remote::upload_tests`（`TAKO_3055_LEGACY=1` を付けると `issue3055_` のテストが落ちる）と
//! `uploads::tests`、実経路 `bash scripts/test-remote-upload-3055.sh`（隔離 daemon へ同じ名前を 2 回送る）。

use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

#[path = "common/call_graph.rs"]
mod call_graph;

const REMOTE: &str = "crates/tako-control/src/remote.rs";
const UPLOADS: &str = "crates/tako-core/src/uploads.rs";
/// 製品コードを持つ 4 クレート
const ROOTS: &[&str] = &[
    "crates/tako-core/src",
    "crates/tako-control/src",
    "crates/tako-cli/src",
    "crates/tako-app/src",
];

/// 受け口が自分で使ってはいけない書き方（置き場を作る・ファイルを書く・修正前の書き手）
const RECEIVER_FORBIDDEN: &[&str] = &[
    "create_dir_all(",
    "save_received_file(",
    "private_file::",
    "std::fs::write(",
    "File::create(",
    "OpenOptions",
    "store_upload_legacy(",
];

/// 添付の 1 実装の口が使ってはいけない書き方（置き場を素で作る・切り詰めて書く）
const STAGE_FORBIDDEN: &[&str] = &[
    "create_dir_all(",
    "private_file::create(",
    "std::fs::write(",
    "File::create(",
    "OpenOptions",
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

fn read_rel(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める（消した / 改名したなら番犬も追うこと）: {e}"))
}

/// テスト領域を空白へ潰した本文（行番号・バイト位置は原文と同じ）
fn product_text(raw: &str) -> String {
    production_range::scan(raw).text
}

/// 1 ファイルの関数の眺め
struct View {
    graph: call_graph::Graph,
    rel: &'static str,
}

impl View {
    fn new(rel: &'static str, raw: &str) -> Self {
        Self {
            graph: call_graph::Graph::build(vec![call_graph::Source::new(rel, &product_text(raw))]),
            rel,
        }
    }

    fn code(&self) -> &str {
        &self.graph.sources[0].code
    }

    fn line_of(&self, at: usize) -> usize {
        self.graph.sources[0].line_of(at)
    }

    /// 関数 `name`（同名が複数なら最初の 1 本）
    fn fn_of(&self, name: &str) -> Option<usize> {
        self.graph
            .find(self.rel, name)
            .into_iter()
            .min_by_key(|&f| self.graph.fns[f].line)
    }

    /// 関数 `name` の製品の経路（入れ子の関数と A/B の旧経路の腕を除く）で `needle` が現れる位置
    fn hits_in(&self, f: usize, needle: &str) -> Vec<usize> {
        let code = self.code();
        let mut out = Vec::new();
        for (s, e) in self.graph.product_ranges(f) {
            out.extend(code[s..e].match_indices(needle).map(|(i, _)| s + i));
        }
        out
    }

    /// 位置 `at` を直に囲む関数
    fn enclosing(&self, at: usize) -> Option<usize> {
        (0..self.graph.fns.len())
            .filter(|&f| {
                let (s, e) = self.graph.fns[f].body;
                s <= at && at <= e
            })
            .max_by_key(|&f| self.graph.fns[f].body.0)
    }

    /// 関数 `name` が製品の経路で `calls` を全部呼び、`forbidden` を使っていないか。違反を file:line で積む
    fn require(
        &self,
        out: &mut Vec<String>,
        name: &str,
        calls: &[&str],
        forbidden: &[&str],
        why: &str,
    ) {
        let Some(f) = self.fn_of(name) else {
            out.push(format!(
                "{}: `fn {name}` が無い（改名したなら番犬も追うこと。#3055）",
                self.rel
            ));
            return;
        };
        let line = self.graph.fns[f].line;
        for call in calls {
            if self.hits_in(f, call).is_empty() {
                out.push(format!(
                    "{}:{line}（fn {name}）が A/B の腕の外で `{call}` を通っていない = {why}（#3055）",
                    self.rel
                ));
            }
        }
        for raw in forbidden {
            for at in self.hits_in(f, raw) {
                out.push(format!(
                    "{}:{}（fn {name}）が `{raw}` を使っている = {why}（#3055）",
                    self.rel,
                    self.line_of(at)
                ));
            }
        }
    }

    /// `needle`（関数の呼び出し）を使ってよいのは `allowed` の中だけ（定義の `fn 名前(` は数えない）。
    /// `legacy_arm_only` なら、その関数の中でも A/B の旧経路の腕の中だけ
    fn callers_only_in(
        &self,
        out: &mut Vec<String>,
        needle: &str,
        allowed: &str,
        legacy_arm_only: bool,
    ) {
        let code = self.code();
        let allowed_fn = self.fn_of(allowed);
        let live: Vec<usize> = allowed_fn
            .map(|f| self.hits_in(f, needle))
            .unwrap_or_default();
        for (at, _) in code.match_indices(needle) {
            if code[..at].ends_with("fn ") {
                continue;
            }
            let inside = self.enclosing(at);
            let ok = inside.is_some()
                && inside == allowed_fn
                && !(legacy_arm_only && live.contains(&at));
            if !ok {
                let name = inside
                    .map(|f| self.graph.fns[f].name.clone())
                    .unwrap_or_else(|| "?".into());
                out.push(format!(
                    "{}:{}（fn {name}）が `{needle}` を呼ぶ = 修正前の書き方へ戻る経路（使ってよいのは fn {allowed}{}。#3055）",
                    self.rel,
                    self.line_of(at),
                    if legacy_arm_only {
                        " の A/B の腕の中だけ"
                    } else {
                        " だけ"
                    }
                ));
            }
        }
    }
}

/// 1 の本体（remote.rs の形）
fn remote_offenders(raw: &str) -> Vec<String> {
    let v = View::new(REMOTE, raw);
    let mut out = Vec::new();
    v.require(
        &mut out,
        "handle_upload",
        &["store_upload("],
        RECEIVER_FORBIDDEN,
        "スマホの受け口が添付の 1 実装（uploads）を通らずに置き場を作る・書く（同じ名前を上書きし .gitignore を置かない）",
    );
    v.require(
        &mut out,
        "store_upload",
        &["tako_core::uploads::stage_bytes("],
        RECEIVER_FORBIDDEN,
        "スマホの添付の書き手が uploads::stage_bytes を通らない（同じ名前を上書きし .gitignore を置かない）",
    );
    v.callers_only_in(&mut out, "store_upload_legacy(", "store_upload", true);
    v.callers_only_in(
        &mut out,
        "save_received_file(",
        "store_upload_legacy",
        false,
    );
    out
}

/// 2 の本体（uploads.rs の形）
fn uploads_offenders(raw: &str) -> Vec<String> {
    let v = View::new(UPLOADS, raw);
    let mut out = Vec::new();
    v.require(
        &mut out,
        "stage_bytes",
        &["ensure_dir(", "write_new("],
        STAGE_FORBIDDEN,
        "スマホの添付が置き場の用意と書き手の 1 実装を通らない",
    );
    v.require(
        &mut out,
        "stage_all",
        &["ensure_dir(", "copy_new("],
        STAGE_FORBIDDEN,
        "ファイルの添付が置き場の用意と書き手の 1 実装を通らない",
    );
    v.require(
        &mut out,
        "copy_new",
        &["write_new("],
        STAGE_FORBIDDEN,
        "ファイルの添付が上書きしない書き手を通らない",
    );
    v.require(
        &mut out,
        "write_new",
        &["private_file::create_new("],
        STAGE_FORBIDDEN,
        "在る名前を切り詰めて上書きする（先に送った添付が消える）",
    );
    v.require(
        &mut out,
        "ensure_dir",
        &["ensure_gitignore("],
        &["exists()", "std::fs::write(", "OpenOptions"],
        "置き場の .gitignore を「初めて作ったときだけ」置く形へ戻る（既に在る置き場が git に載ったまま）",
    );
    v.require(
        &mut out,
        "ensure_gitignore",
        &[".create_new(true)"],
        &["exists()", "std::fs::write("],
        "在る .gitignore（利用者のもの・リンク）へ書く",
    );
    out
}

fn product_files() -> Vec<(String, String)> {
    production_range::product_sources()
        .into_iter()
        .filter(|rel| ROOTS.iter().any(|r| rel.starts_with(r)))
        .map(|rel| {
            let raw = read_rel(&rel);
            (rel, raw)
        })
        .collect()
}

#[test]
fn 受け口は添付の1実装を通る() {
    let hits = remote_offenders(&read_rel(REMOTE));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn 添付の1実装は上書きせずgitignoreを無ければ置く() {
    let hits = uploads_offenders(&read_rel(UPLOADS));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn ab_のゲートは検証プロセスの内側の1か所() {
    let mut found = Vec::new();
    for (rel, raw) in product_files() {
        for (i, line) in product_text(&raw).lines().enumerate() {
            if line.contains("\"TAKO_3055_LEGACY\"")
                || line.contains("std::env::var(ISSUE3055_LEGACY_ENV)")
            {
                found.push(format!("{rel}:{}", i + 1));
            }
        }
    }
    assert_eq!(
        found.len(),
        2,
        "A/B のゲート `TAKO_3055_LEGACY` は uploads.rs の定数 1 つと、それを読む 1 か所だけ: {found:?}"
    );
    assert!(found.iter().all(|f| f.starts_with(UPLOADS)), "{found:?}");
    let raw = read_rel(UPLOADS);
    let v = View::new(UPLOADS, &raw);
    let f = v.fn_of("issue3055_legacy").expect("fn issue3055_legacy");
    let (s, e) = v.graph.fns[f].body;
    let body = &v.code()[s..=e];
    let gate = body.find("is_verification_process()");
    let read = body.find("std::env::var(ISSUE3055_LEGACY_ENV)");
    assert!(
        matches!((gate, read), (Some(g), Some(r)) if g < r && body[g..r].contains("&&")),
        "{UPLOADS}:{}（fn issue3055_legacy）が `is_verification_process() &&` の門の内側で env を読んでいない = 本番の GUI・daemon でも A/B が効く（#3055）",
        v.graph.fns[f].line
    );
}

/// 注入の 1 件: `from` を `to` へ差し替えたとき、`expect_at` を含む行が file:line で名指される
struct Injection {
    what: &'static str,
    from: &'static str,
    to: &'static str,
    expect_at: &'static str,
}

fn assert_named(rel: &str, raw: &str, inj: &Injection, check: fn(&str) -> Vec<String>) {
    assert!(
        raw.contains(inj.from),
        "注入の起点が {rel} に無い（{}。形を変えたなら注入も追うこと）: {}",
        inj.what,
        inj.from
    );
    let injected = raw.replacen(inj.from, inj.to, 1);
    let at = injected
        .find(inj.expect_at)
        .unwrap_or_else(|| panic!("名指す先 `{}` が注入後の本文に無い", inj.expect_at));
    let line = injected[..at].matches('\n').count() + 1;
    let hits = check(&injected);
    let want = format!("{rel}:{line}");
    assert!(
        hits.iter().any(|h| h.starts_with(&want)),
        "注入（{}）を {want} で名指さない: {hits:#?}",
        inj.what
    );
}

#[test]
fn 修正前の形の注入を名指す() {
    let remote = read_rel(REMOTE);
    let remote_cases = [
        Injection {
            what: "受け口が修正前の書き方を直に呼ぶ",
            from: "match store_upload(std::path::Path::new(&cwd), &file_name, &file_data)",
            to: "match store_upload_legacy(std::path::Path::new(&cwd), &file_name, &file_data)",
            expect_at: "match store_upload_legacy(std::path::Path::new(&cwd)",
        },
        Injection {
            what: "受け口が自分で書く",
            from: "    let stored_name = match store_upload(",
            to: "    let _ = save_received_file(&std::path::Path::new(&cwd).join(&file_name), &file_data);\n    let stored_name = match store_upload(",
            expect_at: "    let _ = save_received_file(&std::path::Path::new(&cwd)",
        },
        Injection {
            what: "書き手の A/B の門を外す",
            from: "    if tako_core::uploads::issue3055_legacy() {\n        return store_upload_legacy(cwd, file_name, data);\n    }",
            to: "    return store_upload_legacy(cwd, file_name, data);",
            expect_at: "    return store_upload_legacy(cwd, file_name, data);",
        },
        Injection {
            what: "書き手が uploads::stage_bytes を通らない",
            from: "tako_core::uploads::stage_bytes(cwd, file_name, data)",
            to: "write_upload_raw(cwd, file_name, data)",
            expect_at: "fn store_upload(",
        },
    ];
    for inj in &remote_cases {
        assert_named(REMOTE, &remote, inj, remote_offenders);
    }

    let uploads = read_rel(UPLOADS);
    let uploads_cases = [
        Injection {
            what: "置き場の .gitignore を初めて作ったときだけ置く形へ戻す",
            from: "    std::fs::create_dir_all(&dir).map_err(|e| StageRefusal::Io {\n        path: dir.clone(),\n        error: e.to_string(),\n    })?;\n    ensure_gitignore(&dir);",
            to: "    let created = !dir.exists();\n    std::fs::create_dir_all(&dir).map_err(|e| StageRefusal::Io {\n        path: dir.clone(),\n        error: e.to_string(),\n    })?;\n    if created {\n        ensure_gitignore(&dir);\n    }",
            expect_at: "    let created = !dir.exists();\n    std::fs::create_dir_all(&dir).map_err(|e| StageRefusal::Io {\n        path: dir.clone(),\n        error: e.to_string(),\n    })?;\n    if created",
        },
        Injection {
            what: "書き手が在る名前を切り詰めて上書きする",
            from: "crate::platform::private_file::create_new(&target)",
            to: "crate::platform::private_file::create(&target)",
            expect_at: "crate::platform::private_file::create(&target)",
        },
        Injection {
            what: "スマホの添付が置き場を素で作る",
            from: "    let dir = ensure_dir(cwd)?;\n    let origin = PathBuf::from(name);",
            to: "    let dir = dir_in(cwd);\n    let _ = std::fs::create_dir_all(&dir);\n    let origin = PathBuf::from(name);",
            expect_at: "    let _ = std::fs::create_dir_all(&dir);\n    let origin",
        },
    ];
    for inj in &uploads_cases {
        assert_named(UPLOADS, &uploads, inj, uploads_offenders);
    }
}
