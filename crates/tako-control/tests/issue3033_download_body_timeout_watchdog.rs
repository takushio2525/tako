//! 番犬: 大きな取得物のダウンロードを ureq の段の上限で縛らない（#3033）
//!
//! # なぜ要るか
//!
//! ureq 3.3.0 の `CallTimings::next_timeout` は、いま待っている段の期限と、それより前の段の期限
//! （その段を終えた時刻 + 上限）を比べて早いほうを使う。そのため応答の頭の上限
//! （`timeout_recv_response`）を付けると、本文の受け取りも**頭を受け取った時刻からその秒数で**切られる。
//! #3033 の前は、Windows のインストーラーの取得（`installer_update::download`）と言語サーバの取得
//! （`lsp::fetch::download`）がこの形で、30 秒を超える取得は届き続けていても途中で切られうった。
//! 遅い回線でしか起きないので、普段は動いて見える。
//!
//! # 縛ること
//!
//! 1. `timeout_recv_response(` / `timeout_recv_body(`（段の上限）は、共有モジュール
//!    `tako_control::download_limits` の A/B の腕（`fn legacy_agent(`）の外に書かない
//!    （接続は `timeout_connect`、受け取りは `IdleCap` = 無通信の上限で縛る）
//! 2. 無通信の上限の transport（`struct IdleCap` / `fn cap_idle(`）は共有モジュールの 1 実装だけ
//! 3. インストーラーと言語サーバの取得は共有の上限の組（`Plan::for_download(` → `.agent(`）を通り、
//!    自前で agent を組まない・全体の時間（`timeout_global(` / `timeout_per_call(`）で切らない
//! 4. 共有の agent（`DownloadLimits::agent`）は接続の上限と `IdleCap` を持ち、段の上限・全体の時間を持たない
//! 5. A/B の門（`TAKO_3033_LEGACY`）は共有モジュールの 1 か所で、検証プロセスの内側で読む
//!
//! # 見逃す側へ倒れないための作り
//!
//! 走査はテスト領域（`production_range`）・コメント・文字列（`code_view`）を空白へ潰した眺めで行い、
//! 行番号は原文のまま数える。[`走査が空振りしていない`] で窓が採れていることを固定し、
//! [`逆戻りを名指しできる`] で**現行ソースから作った注入**が file:line で名指されることを確かめる。

#[path = "common/production_range.rs"]
mod production_range;

use production_range::code_view::{code_view, without_comments};
use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

const SHARED: &str = "crates/tako-control/src/download_limits.rs";
const INSTALLER: &str = "crates/tako-app/src/platform/installer_update.rs";
const LSP_FETCH: &str = "crates/tako-control/src/lsp/fetch.rs";
const CHECKER: &str = "crates/tako-app/src/update_checker.rs";

/// 段の上限を書いてよい唯一の場所（#3033 の A/B の腕 = 修正前の形の再現）
const LEGACY_ARM: &str = "fn legacy_agent(";

/// 段の上限（本文の受け取りを頭から・1 回の待ちで切る形）
const STAGE_LIMITS: &[&str] = &["timeout_recv_response(", "timeout_recv_body("];

/// 1 つのソースと、その走査用の眺め
#[derive(Clone)]
struct Src {
    rel: String,
    /// テスト領域とコメントと文字列を空白へ潰した眺め（原文とバイト長・行番号が同じ）
    code: String,
    /// テスト領域とコメントを空白へ潰した眺め（文字列は残す = env の名前を見る）
    literals: String,
}

impl Src {
    fn new(rel: &str, text: &str) -> Self {
        let production = production_range::scan(text).text;
        Self {
            rel: rel.to_string(),
            code: code_view(&production),
            literals: without_comments(&production),
        }
    }
}

fn line_at(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

fn all_at(text: &str, needle: &str) -> Vec<usize> {
    text.match_indices(needle).map(|(at, _)| at).collect()
}

/// `decl`（`from` 以降で最初）から本体の閉じ括弧までの範囲（コードの眺めの上で数える）
fn fn_span_from(code: &str, decl: &str, from: usize) -> Option<(usize, usize)> {
    let start = from + code[from..].find(decl)?;
    let open = start + code[start..].find('{')?;
    let mut depth = 0usize;
    for (i, b) in code.as_bytes()[open..].iter().enumerate() {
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

fn fn_span(code: &str, decl: &str) -> Option<(usize, usize)> {
    fn_span_from(code, decl, 0)
}

/// `crates/*/src/**/*.rs` をすべて読む（テストごとに読み直さない = 1 回だけ眺めを作る）
fn all_sources() -> &'static [Src] {
    static SOURCES: std::sync::OnceLock<Vec<Src>> = std::sync::OnceLock::new();
    SOURCES.get_or_init(read_sources)
}

fn read_sources() -> Vec<Src> {
    let root = workspace_root();
    let mut files = Vec::new();
    let crates = std::fs::read_dir(root.join("crates")).expect("crates/ を読む");
    for krate in crates.flatten() {
        walk(&krate.path().join("src"), &mut files);
    }
    files.sort();
    files
        .iter()
        .map(|path| {
            let rel = path
                .strip_prefix(&root)
                .expect("ワークスペースの中")
                .to_string_lossy()
                .replace('\\', "/");
            let text = std::fs::read_to_string(path).expect("ソースを読む");
            Src::new(&rel, &text)
        })
        .collect()
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn find<'a>(sources: &'a [Src], rel: &str) -> Option<&'a Src> {
    sources.iter().find(|s| s.rel == rel)
}

/// 違反を `file:line 理由` の並びで返す
fn check(sources: &[Src]) -> Vec<String> {
    let mut out = Vec::new();

    // 1. 段の上限は A/B の腕の外に書かない
    let legacy_arm = find(sources, SHARED).and_then(|s| fn_span(&s.code, LEGACY_ARM));
    for src in sources {
        for needle in STAGE_LIMITS {
            for at in all_at(&src.code, needle) {
                let in_arm = src.rel == SHARED
                    && legacy_arm.is_some_and(|(start, end)| start <= at && at < end);
                if !in_arm {
                    out.push(format!(
                        "{}:{} `{needle}` で取得を縛っている。ureq 3.3.0 の段の上限は前の段の終わりから数えるので、\
                         応答の頭の上限は本文の受け取りも頭から切り（届き続けていても途中で切る）、本文の上限は \
                         1 回の待ちの上限にしかならない。接続は `timeout_connect`、受け取りは無通信の上限 \
                         `IdleCap`（`tako_control::download_limits::Plan` / `DownloadLimits`）で縛る（#3033）",
                        src.rel,
                        line_at(&src.code, at)
                    ));
                }
            }
        }
    }

    // 2. 無通信の上限の transport は共有モジュールの 1 実装だけ
    for src in sources.iter().filter(|s| s.rel != SHARED) {
        for needle in ["struct IdleCap", "fn cap_idle("] {
            for at in all_at(&src.code, needle) {
                out.push(format!(
                    "{}:{} `{needle}` を共有モジュールの外で定義している。無通信の上限は \
                     `tako_control::download_limits` の 1 実装を使う（#3023 / #3033）",
                    src.rel,
                    line_at(&src.code, at)
                ));
            }
        }
    }

    // 3. インストーラーと言語サーバの取得は共有の上限の組を通る
    for rel in [INSTALLER, LSP_FETCH] {
        let Some(src) = find(sources, rel) else {
            out.push(format!(
                "{rel}:1 ファイルが無い（取得の上限の走査先。#3033）"
            ));
            continue;
        };
        let Some((start, end)) = fn_span(&src.code, "fn download(") else {
            out.push(format!(
                "{rel}:1 `fn download(` が無い（取得の上限の走査先。#3033）"
            ));
            continue;
        };
        let body = &src.code[start..end];
        for needle in ["Plan::for_download(", ".agent("] {
            if !body.contains(needle) {
                out.push(format!(
                    "{rel}:{} `download` に `{needle}` が無い。取得の上限は共有の組 \
                     `tako_control::download_limits::Plan` を通す（接続 + 無通信。#3033）",
                    line_at(&src.code, start)
                ));
            }
        }
        for needle in [
            ".new_agent()",
            "ureq::get(",
            "Agent::new_with_",
            "timeout_global(",
            "timeout_per_call(",
        ] {
            for at in all_at(body, needle) {
                out.push(format!(
                    "{rel}:{} `download` が `{needle}` で自前の上限を組んでいる。届き続ける取得を全体の時間・\
                     段の期限で切らないよう、共有の組 `Plan::for_download(…).agent(…)` を通す（#3033）",
                    line_at(&src.code, start + at)
                ));
            }
        }
    }

    // 4. 共有の agent は接続の上限と IdleCap だけを持つ
    match find(sources, SHARED).and_then(|s| {
        let impl_at = s.code.find("impl DownloadLimits")?;
        fn_span_from(&s.code, "fn agent(", impl_at).map(|span| (s, span))
    }) {
        None => out.push(format!(
            "{SHARED}:1 `impl DownloadLimits` の `fn agent(` が無い（共有の agent。#3033）"
        )),
        Some((src, (start, end))) => {
            let body = &src.code[start..end];
            for needle in ["timeout_connect(", "IdleCap"] {
                if !body.contains(needle) {
                    out.push(format!(
                        "{SHARED}:{} `DownloadLimits::agent` に `{needle}` が無い（接続と無通信の上限。止まった \
                         取得が返らない。#3023 / #3033）",
                        line_at(&src.code, start)
                    ));
                }
            }
            for needle in ["timeout_global(", "timeout_per_call("] {
                for at in all_at(body, needle) {
                    out.push(format!(
                        "{SHARED}:{} `DownloadLimits::agent` が全体の時間（`{needle}`）で切っている（届き続ける\
                         取得を途中で切る。#3033）",
                        line_at(&src.code, start + at)
                    ));
                }
            }
        }
    }

    // 5. A/B の門は共有モジュールの 1 か所で、検証プロセスの内側で読む
    for src in sources.iter().filter(|s| s.rel != SHARED) {
        for at in all_at(&src.literals, "TAKO_3033_LEGACY") {
            out.push(format!(
                "{}:{} `TAKO_3033_LEGACY` を共有モジュールの外で読んでいる（門は \
                 `download_limits::issue3033_legacy` の 1 か所。#3033）",
                src.rel,
                line_at(&src.literals, at)
            ));
        }
    }
    match find(sources, SHARED)
        .and_then(|s| fn_span(&s.code, "fn issue3033_legacy(").map(|span| (s, span)))
    {
        None => out.push(format!(
            "{SHARED}:1 `fn issue3033_legacy(` が無い（#3033 の A/B の門）"
        )),
        Some((src, (start, end))) => {
            if !src.code[start..end].contains("verification_env(") {
                out.push(format!(
                    "{SHARED}:{} `issue3033_legacy` が検証プロセスの門（`verification_env(`）を通らずに env を\
                     読んでいる（本番の GUI・CLI で修正前の上限へ戻せてしまう。#3033）",
                    line_at(&src.code, start)
                ));
            }
        }
    }

    out
}

#[test]
fn 取得を段の上限で縛っていない() {
    let found = check(all_sources());
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn 走査が空振りしていない() {
    let sources = all_sources();
    assert!(
        sources.len() > 100,
        "走査したソースが少なすぎる（{} 本）",
        sources.len()
    );
    for rel in [SHARED, INSTALLER, LSP_FETCH, CHECKER] {
        let src = find(sources, rel).unwrap_or_else(|| panic!("{rel} が無い"));
        assert!(
            src.code.contains("fn "),
            "{rel}: コードの眺めが空（読み先の取り違え / 眺めの破損）"
        );
    }
    let shared = find(sources, SHARED).unwrap();
    let (start, end) = fn_span(&shared.code, LEGACY_ARM).expect("A/B の腕");
    assert!(
        shared.code[start..end].contains("timeout_recv_response("),
        "A/B の腕が段の上限を持たない = 修正前の形を再現していない（1 の除外が空振りしている）"
    );
}

/// 現行ソースへ注入した逆戻りが、その行で名指されること
fn assert_named(label: &str, rel: &str, (from, to): (&str, &str), expect_line_of: &str) {
    let root = workspace_root();
    let mut sources = all_sources().to_vec();
    let original = std::fs::read_to_string(root.join(rel)).expect("ソースを読む");
    assert!(
        original.contains(from),
        "{label}: 注入の足場 `{from}` が {rel} に無い（ソースが変わったら注入を作り直す）"
    );
    let injected = original.replacen(from, to, 1);
    let at = injected
        .find(expect_line_of)
        .unwrap_or_else(|| panic!("{label}: 注入の後に `{expect_line_of}` が無い"));
    let line = line_at(&injected, at);
    let index = sources
        .iter()
        .position(|s| s.rel == rel)
        .expect("注入先を走査している");
    sources[index] = Src::new(rel, &injected);
    let found = check(&sources);
    let want = format!("{rel}:{line} ");
    assert!(
        found.iter().any(|m| m.starts_with(&want)),
        "{label}: {want} で名指されない:\n{}",
        found.join("\n")
    );
}

#[test]
fn 逆戻りを名指しできる() {
    // A. 言語サーバの取得に応答の頭の上限を戻す（#3033 の前の形）
    assert_named(
        "A 言語サーバの応答の頭の上限",
        LSP_FETCH,
        (
            "    let agent = plan.agent(\n",
            "    let _old = ureq::Agent::config_builder().timeout_recv_response(Some(LEGACY_RESPONSE_TIMEOUT));\n    let agent = plan.agent(\n",
        ),
        "timeout_recv_response(Some(LEGACY_RESPONSE_TIMEOUT))",
    );
    // B. インストーラーの取得が自前の agent を組む
    assert_named(
        "B インストーラーの自前の agent",
        INSTALLER,
        (
            "    let response = agent.get(expected.url)",
            "    let agent = ureq::Agent::config_builder().build().new_agent();\n    let response = agent.get(expected.url)",
        ),
        "ureq::Agent::config_builder().build().new_agent();",
    );
    // C. 共有の agent に本文の上限を足す
    assert_named(
        "C 共有の agent の本文の上限",
        SHARED,
        (
            "            .timeout_connect(Some(self.connect))\n            .build();",
            "            .timeout_connect(Some(self.connect))\n            .timeout_recv_body(Some(self.idle))\n            .build();",
        ),
        ".timeout_recv_body(Some(self.idle))",
    );
    // D. 配布物の取得が無通信の上限の transport を自前で持つ（2 実装目）
    assert_named(
        "D IdleCap の 2 実装目",
        CHECKER,
        (
            "/// 配布物を `dest` へ取る",
            "struct IdleCap {\n    idle: Duration,\n}\n\n/// 配布物を `dest` へ取る",
        ),
        "struct IdleCap {",
    );
    // E. A/B の門が検証プロセスの門を通らない
    assert_named(
        "E 門の外の env",
        SHARED,
        (
            "        verification_env(LEGACY_ENV).as_deref().map(str::trim),",
            "        std::env::var(LEGACY_ENV).ok().as_deref().map(str::trim),",
        ),
        "pub fn issue3033_legacy(",
    );
    // F. 共有モジュールの外で A/B の env を読む
    assert_named(
        "F 門の 2 か所目",
        LSP_FETCH,
        (
            "    let agent = plan.agent(\n",
            "    let _legacy = std::env::var(\"TAKO_3033_LEGACY\").is_ok();\n    let agent = plan.agent(\n",
        ),
        "std::env::var(\"TAKO_3033_LEGACY\")",
    );
}
