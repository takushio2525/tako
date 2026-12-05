//! **#3000 の番犬**: 検証スクリプトが `tako orchestrator projects mcp` を本物の env のまま呼ばない。
//!
//! ## なぜ止めるのか
//!
//! `orchestrator projects mcp` は GUI を通さず CLI がその場で worker の MCP の計画を組み、
//! claude の user scope（`CLAUDE_CONFIG_DIR` → `$HOME/.claude` / `$HOME/.claude.json`）と codex の
//! `$CODEX_HOME/config.toml`（未設定なら `$HOME/.codex`）を読む。検証スクリプトのシェルの env は
//! 本物のホームのままなので、そのまま呼ぶと利用者の MCP の名前を読み、ログへ出し、砂場の答えの
//! 代わりに使う（`scripts/test-worker-mcp-scope-2412.sh` の GUI を立てる前 / headless の腕で踏んだ。
//! headless の腕は「止める名前」を本物の設定から決めていた）。
//!
//! ## 何を固定するか
//!
//! `scripts/**/*.sh` のコード行（コメントを除く・`\` で続く行は 1 行にまとめる）で
//! `orchestrator projects mcp` を呼ぶところは、次のどれかを満たす:
//!
//! 1. 同じ行に `HOME=`・`CLAUDE_CONFIG_DIR=`・`CODEX_HOME=` の 3 つを並べる
//! 2. 3 つを並べたシェル関数を通して呼ぶ（2412 の `sandbox_cli`）
//! 3. 行・関数・スクリプトのどこかで `TAKO_ISOLATED=1` にしている（CLI が検証プロセスになり、claude /
//!    codex の設定は検証用のホームかプロファイルの env だけを読む = 2418 / 2447 の形）
//!
//! 既知の残りは [`KNOWN`] に理由と Issue を書く（直したら外す。外し忘れは
//! [`凍結表は今も違反しているものだけ`] が落とす）。
//!
//! 1. [`projects_mcpを本物のenvのまま呼ぶスクリプトを置かない`]
//! 2. [`凍結表は今も違反しているものだけ`]
//! 3. [`issue2412のスクリプトはすべて砂場の関数を通す`] — 走査の錨（0 件なら走査の型が壊れた）
//! 4. [`走査は素の呼び出しと欠けた関数を名指す`] — 検出力

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tako_core::test_residue::ScratchDir;

/// 対象の CLI の呼び出し（GUI を通さずその場で agent の設定を読む）
const CALL: &str = "orchestrator projects mcp";

/// 砂場へ向けるべき env（claude の user scope と codex の config.toml の置き場を決めるもの）
const SANDBOX_VARS: &[&str] = &["HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME"];

/// 既知の残り（scripts からの相対パス, 理由）。**増やすときは Issue を立てて理由を書く**
const KNOWN: &[(&str, &str)] = &[(
    "scripts/test-account-mcp-2912.sh",
    "#3005: cli() は HOME と CLAUDE_CONFIG_DIR を砂場へ向けるが CODEX_HOME を付けない。\
     HOME が砂場なので既定の ~/.codex も砂場だが、呼び出し元が CODEX_HOME を export していると\
     本物の config.toml を読む",
)];

/// 2412 のスクリプト（錨）と、そこで使う砂場の関数
const ANCHOR: &str = "scripts/test-worker-mcp-scope-2412.sh";
const ANCHOR_WRAPPER: &str = "sandbox_cli";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("リポジトリルート")
        .to_path_buf()
}

fn shell_scripts(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n == "node_modules") {
                    continue;
                }
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "sh") {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("scripts"), &mut out);
    out.sort();
    out
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// コメント行を除き、`\` で続く行を 1 つにまとめた行（先頭の行番号つき）
fn logical_lines(body: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut pending: Option<(usize, String)> = None;
    for (i, line) in body.lines().enumerate() {
        if pending.is_none() && line.trim_start().starts_with('#') {
            continue;
        }
        let (start, mut acc) = pending.take().unwrap_or((i + 1, String::new()));
        let trimmed = line.trim_end();
        if let Some(head) = trimmed.strip_suffix('\\') {
            acc.push_str(head);
            acc.push(' ');
            pending = Some((start, acc));
        } else {
            acc.push_str(trimmed);
            out.push((start, acc));
        }
    }
    if let Some(last) = pending {
        out.push(last);
    }
    out
}

/// `assignment`（`NAME=…`）を変数の代入として含むか（`GHOME=` / `CODEX_HOME=` を `HOME=` と数えない）
fn assigns(text: &str, assignment: &str) -> bool {
    text.match_indices(assignment).any(|(at, _)| {
        text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'))
    })
}

fn sets_sandbox(text: &str) -> bool {
    SANDBOX_VARS.iter().all(|v| assigns(text, &format!("{v}=")))
}

fn isolated(text: &str) -> bool {
    assigns(text, "TAKO_ISOLATED=1")
}

/// スクリプトのシェル関数（名前 → 本文のコード行をつないだもの）
fn functions(body: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let lines = logical_lines(body);
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].1.trim();
        let name = line
            .strip_prefix("function ")
            .unwrap_or(line)
            .split(|c: char| c == '(' || c.is_whitespace())
            .next()
            .unwrap_or("");
        let is_def = !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && line[line.find(name).unwrap_or(0) + name.len()..]
                .trim_start()
                .starts_with("()");
        if !is_def {
            i += 1;
            continue;
        }
        // 1 行で閉じる定義（`f() { …; }`）
        if line.ends_with('}') && line.contains('{') {
            out.insert(name.to_string(), line.to_string());
            i += 1;
            continue;
        }
        let mut text = String::new();
        i += 1;
        while i < lines.len() && lines[i].1.trim_end() != "}" {
            text.push_str(&lines[i].1);
            text.push('\n');
            i += 1;
        }
        out.insert(name.to_string(), text);
        i += 1;
    }
    out
}

/// 呼び出しの直前の語（`resp="$(sandbox_cli orchestrator …` → `sandbox_cli`・`"$TAKO_BIN" …` → `$TAKO_BIN`）
fn invoker(line: &str, at: usize) -> String {
    let token = line[..at].split_whitespace().last().unwrap_or("");
    let token = token.trim_matches(|c| c == '"' || c == '\'');
    token
        .rsplit(['(', '"', '\'', ';', '|', '&', '`', '{', '='])
        .next()
        .unwrap_or("")
        .to_string()
}

/// 1 か所の呼び出し
struct Site {
    file: String,
    line: usize,
    invoker: String,
    ok: bool,
}

fn scan(root: &Path) -> Vec<Site> {
    let mut sites = Vec::new();
    for path in shell_scripts(root) {
        let body = std::fs::read_to_string(&path).unwrap_or_default();
        if !body.contains(CALL) {
            continue;
        }
        let funcs = functions(&body);
        let script_isolated = logical_lines(&body)
            .iter()
            .any(|(_, l)| l.contains("export") && isolated(l));
        for (no, line) in logical_lines(&body) {
            let Some(at) = line.find(CALL) else {
                continue;
            };
            let who = invoker(&line, at);
            let via_func = funcs
                .get(&who)
                .is_some_and(|f| sets_sandbox(f) || isolated(f));
            let ok = sets_sandbox(&line) || isolated(&line) || via_func || script_isolated;
            sites.push(Site {
                file: rel(root, &path),
                line: no,
                invoker: who,
                ok,
            });
        }
    }
    sites
}

fn violations(root: &Path) -> Vec<String> {
    scan(root)
        .into_iter()
        .filter(|s| !s.ok)
        .map(|s| format!("{}:{}（呼び手: `{}`）", s.file, s.line, s.invoker))
        .collect()
}

const RECIPE: &str = "\n  砂場の env を付けて呼ぶ関数を通す（2412 の形）:\n\
    sandbox_cli() {\n\
      env HOME=\"$GHOME\" CLAUDE_CONFIG_DIR=\"$CCD\" CODEX_HOME=\"$CXH\" \"$TAKO_BIN\" \"$@\"\n\
    }\n\
    sandbox_cli orchestrator projects mcp p1\n\
  または CLI を検証プロセスにする（export TAKO_ISOLATED=1。2418 / 2447 の形。claude の user scope は\n\
  空の env 計画では検証用のホームを読む = 砂場の .claude.json を読ませたいなら前者）";

#[test]
fn projects_mcpを本物のenvのまま呼ぶスクリプトを置かない() {
    let root = repo_root();
    let found: Vec<String> = violations(&root)
        .into_iter()
        .filter(|v| {
            !KNOWN
                .iter()
                .any(|(file, _)| v.starts_with(&format!("{file}:")))
        })
        .collect();
    assert!(
        found.is_empty(),
        "`tako orchestrator projects mcp` をスクリプトのシェルの env（本物の HOME / CLAUDE_CONFIG_DIR / \
         CODEX_HOME）のまま呼んでいる（#3000。CLI がその場で利用者の ~/.claude.json と \
         ~/.codex/config.toml を読み、MCP の名前がログに出て砂場の答えを測らない）:\n  {}\n書き方:{RECIPE}",
        found.join("\n  ")
    );
}

#[test]
fn 凍結表は今も違反しているものだけ() {
    let root = repo_root();
    let found = violations(&root);
    for (file, why) in KNOWN {
        assert!(
            root.join(file).is_file(),
            "凍結表の {file} が無い（消したなら表からも外す）: {why}"
        );
        assert!(
            found.iter().any(|v| v.starts_with(&format!("{file}:"))),
            "凍結表の {file} はもう違反していない = 直したなら表から外す（{why}）"
        );
    }
}

#[test]
fn issue2412のスクリプトはすべて砂場の関数を通す() {
    let root = repo_root();
    let sites: Vec<Site> = scan(&root)
        .into_iter()
        .filter(|s| s.file == ANCHOR)
        .collect();
    // 錨: GUI を立てる前の new 系の腕（5 か所）+ headless-new（1 か所）
    assert!(
        sites.len() >= 6,
        "走査が {ANCHOR} の `{CALL}` を拾わない（{} か所）= 走査の型が壊れた",
        sites.len()
    );
    let stray: Vec<String> = sites
        .iter()
        .filter(|s| s.invoker != ANCHOR_WRAPPER || !s.ok)
        .map(|s| format!("{}:{}（呼び手: `{}`）", s.file, s.line, s.invoker))
        .collect();
    assert!(
        stray.is_empty(),
        "{ANCHOR} の `{CALL}` が、HOME / CLAUDE_CONFIG_DIR / CODEX_HOME を砂場へ向ける関数 \
         `{ANCHOR_WRAPPER}` を通っていない（呼び手が別の名前か、`{ANCHOR_WRAPPER}` が 3 つを並べていない。#3000）:\n  {}",
        stray.join("\n  ")
    );
}

#[test]
fn 走査は素の呼び出しと欠けた関数を名指す() {
    let dir = ScratchDir::new("t3000-scan");
    let root = dir.path();
    let scripts = root.join("scripts");
    std::fs::create_dir_all(scripts.join("lib")).expect("置き場を作る");
    let write = |name: &str, body: &str| std::fs::write(scripts.join(name), body).expect("書く");
    let full = "sb() {\n  env HOME=\"$GHOME\" CLAUDE_CONFIG_DIR=\"$CCD\" CODEX_HOME=\"$CXH\" \"$TAKO_BIN\" \"$@\"\n}\n";
    // 名指すもの
    write(
        "test-bare.sh",
        "#!/usr/bin/env bash\nout=\"$(\"$TAKO_BIN\" orchestrator projects mcp p1 2>&1)\"\n",
    );
    write(
        "test-no-codex.sh",
        "#!/usr/bin/env bash\ncli() {\n  env HOME=\"$GHOME\" CLAUDE_CONFIG_DIR=\"$CCD\" \"$TAKO_BIN\" \"$@\"\n}\ncli orchestrator projects mcp p1 add x\n",
    );
    // `GHOME=` / `CODEX_HOME=` を `HOME=` と数えない
    write(
        "test-ghome-only.sh",
        "#!/usr/bin/env bash\nGHOME=/tmp/h CODEX_HOME=/tmp/c CLAUDE_CONFIG_DIR=/tmp/d \"$TAKO_BIN\" orchestrator projects mcp p1\n",
    );
    // 通すもの
    write(
        "test-wrapped.sh",
        &format!("#!/usr/bin/env bash\n{full}resp=\"$(sb orchestrator projects mcp p1 2>&1)\"\n"),
    );
    write(
        "test-inline.sh",
        "#!/usr/bin/env bash\nenv HOME=\"$H\" CLAUDE_CONFIG_DIR=\"$C\" \\\n  CODEX_HOME=\"$X\" \\\n  \"$TAKO_BIN\" orchestrator projects mcp p1\n",
    );
    write(
        "test-isolated.sh",
        "#!/usr/bin/env bash\nexport TAKO_ISOLATED=1\n\"$TAKO_BIN\" orchestrator projects mcp p1\n",
    );
    write(
        "test-comment.sh",
        "#!/usr/bin/env bash\n# \"$TAKO_BIN\" orchestrator projects mcp p1 はコメント\n",
    );
    let found = violations(root);
    let named = |file: &str| {
        found
            .iter()
            .any(|v| v.starts_with(&format!("scripts/{file}:")))
    };
    for file in ["test-bare.sh", "test-no-codex.sh", "test-ghome-only.sh"] {
        assert!(named(file), "{file} を名指さない: {found:?}");
    }
    for file in [
        "test-wrapped.sh",
        "test-inline.sh",
        "test-isolated.sh",
        "test-comment.sh",
    ] {
        assert!(!named(file), "{file} を名指した（誤検出）: {found:?}");
    }
    // 名指しは file:line（呼び手）
    assert!(
        found
            .iter()
            .any(|v| v == "scripts/test-bare.sh:2（呼び手: `$TAKO_BIN`）"),
        "素の呼び出しの名指しの形: {found:?}"
    );
    assert!(
        found
            .iter()
            .any(|v| v == "scripts/test-no-codex.sh:5（呼び手: `cli`）"),
        "関数経由の名指しの形: {found:?}"
    );
}
