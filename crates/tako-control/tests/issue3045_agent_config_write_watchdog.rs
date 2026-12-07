//! **#3045 / #3061 の番犬**: 利用者のエージェントの設定ファイル（claude の `.claude.json`・codex の
//! `config.toml`・agy の `settings.json`・claude の `.mcp.json` / 旧 `~/.claude/settings.json`）の書き手が、
//! 共通の書き手 `config_io::update_agent_config` の外で自分で書く形（固定の一時ファイル名へ書いて rename する・
//! `std::fs::write` でその場を切り詰めて直に書く）へ戻っていない。
//!
//! ## なぜ止めるのか
//!
//! worker / master の起動前の事前信頼（と Bypass Permissions の事前承認）は、claude / codex / agy の
//! 設定ファイルを `std::fs::write(<名前>.tako-tmp)` → `rename` で書き換えていた。一時ファイルの名前が固定で、
//! 錠も fsync も無く、mode は umask の 0644 だった。spawn の記録の段は GPUI の背景スレッドプールで
//! 並んで走るので、master が worker を並べて spawn すると 2 本が同じ tmp を `O_TRUNC` で開き合い、
//! 「どちらでもない中身」が `.claude.json` として置かれるか、後から rename する方が ENOENT で落ちる。
//! 読んでから置き換えるまでの間に claude 本体が書いた設定は消え（lost update）、0600 の codex の
//! `config.toml` は 0644 へ広がった。#3045 で 3 系統を `config_io::update_agent_config` の 1 実装
//! （書き込みごとに固有の tmp 名・`sync_all`・元の permissions の引き継ぎ・パスごとの錠・
//! 置き換える直前の読み直し）へ寄せた。
//!
//! #3061 で、同じファイルを **MCP の登録**で書く 3 か所（codex の `config.toml` へ `env_vars` を足す
//! `agent_mcp::apply_env_allowlist_at`・claude の CLI が無いときの `.claude.json` / `.mcp.json` の直書き
//! `dispatch::setup_mcp_direct_with`・旧 `~/.claude/settings.json` の掃除 `dispatch::clean_legacy_settings_json_at`）も
//! 共通の書き手へ寄せた。3 か所は `std::fs::write` でその場を切り詰めて直に書いていて（錠・tmp・fsync・読み直し
//! なし）、`rename(` しか見ない縛り 2 の網を抜けていた。
//!
//! ## 縛ること
//!
//! 1. [`既知の書き手が共通の書き手を通る`] — 6 つの書き手（[`WRITERS`]）の本文が共通の書き手
//!    （`update_agent_config` / `update_mcp_config_with`）を呼び、素の書き込み（`fs::write(` / `fs::rename(` /
//!    `File::create(` / `OpenOptions` / `with_extension(`）を持たない
//! 2. [`設定の書き手が共通の書き手の外で素で書かない`] — **これから足される書き手**も広く見る。本番コード
//!    （全 crate の `src/`。共通の書き手の `config_io.rs` は除く）で、利用者のエージェントの設定の印
//!    （文字列の [`MARKERS`]・書き先を引く呼び出しの [`PATH_CALLS`]）を持つ関数の本文に素の書き込み
//!    （[`RAW_OUTSIDE`] = `rename(` / `fs::write(` / `File::create(` / `OpenOptions`。#3061 で `rename(` から広げた）が
//!    あれば、その行を `file:line` で名指す。理由つきで外す関数は [`ALLOWED`]。
//!    修正前の固定の一時ファイル名（`tako-tmp`）は、どの関数にあっても名指す
//! 3. [`固定のtmp名の書き手を足すと名指す`] / [`直書きの書き手を足すと名指す`] — 番犬自身の検査。実ソースへ
//!    修正前の形（#3045 の固定の tmp 名 + rename・#3061 の `fs::write` の直書き）を注入して名指すこと
//! 4. [`設定の書き先を受け取る書き手も素で書かない`]（縛り 2b・#3065） — 書き先を**パスの引数で受け取る**汎用の
//!    書き手も見る。#3065 の `setup_undo::rewrite` は `std::fs::write` でその場を切り詰めて書いていたが、本文に
//!    設定の印を持たない（印は呼び手 `run` の `Targets` のフィールドにあった）ので縛り 2 の網を抜けた。
//!    設定の印（[`MARKERS`]・[`PATH_CALLS`]・[`TARGET_FIELDS`]）を持つ関数を入口に、**引数の並びに `Path` を持つ
//!    関数へだけ**呼び出しを辿り（`common/call_graph.rs`）、辿った先の素の書き込み（[`RAW_OUTSIDE`]）を
//!    `file:line` と呼ばれ方で名指す。共通の書き手（`config_io.rs`）の中へは辿らない。
//!    [`パスを受け取る書き手を足すと名指す`] が修正前の `rewrite` を実ソースへ戻して名指すことを確かめる
//!
//! **対象外にしたもの**（[`ALLOWED`] に理由つきで載せる）: 利用者のシェルの rc（`.zprofile` ほか）の PATH の
//! ブロックを書く `shell_profile` と、シェル統合のスクリプト・`$PROFILE` を書く `shell_integration`。どちらも
//! claude / codex / agy の本体のように並んで同じファイルを読み書きする常駐の書き手が居ないので、#3045 の守り
//! （本体と並ぶ読み直し・パスごとの錠）の対象にしない（#3065 の Issue の「横展開」の判断）。
//!
//! 書き込みの中身（同時の書き込み・lost update・mode・symlink）は単体テスト
//! （`config_io::tests::issue3045_*` / `issue3061_*`・`claude_tui::tests::issue3045_*`・
//! `orchestrator::agent::tests::issue3045_*`・`agent_mcp::tests::issue3061_*`・`dispatch::tests::issue3061_*`・
//! `setup_undo::tests::issue3065_*`）が修正前の腕（`TAKO_3045_LEGACY=1` / `TAKO_3061_LEGACY=1` /
//! `TAKO_3065_LEGACY=1`）と並べて確かめる。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

// 本番コードの範囲取りは 1 実装（#1420）
#[path = "common/production_range.rs"]
mod production_range;

// 呼び出しの辿りは 1 実装（#2042）
#[path = "common/call_graph.rs"]
mod call_graph;

use production_range::code_view;

/// 共通の書き手の置き場（ここだけは修正前の形を A/B の旧アームとして持ってよい）
const COMMON_WRITER: &str = "crates/tako-control/src/config_io.rs";

/// 既知の書き手（path, 関数の頭）。上の 3 つは事前信頼（#3045）、下の 3 つは MCP の登録（#3061）
const WRITERS: &[(&str, &str)] = &[
    (
        "crates/tako-control/src/claude_tui.rs",
        "fn write_claude_json(",
    ),
    (
        "crates/tako-control/src/orchestrator/agent.rs",
        "fn ensure_codex_trusted_at(",
    ),
    (
        "crates/tako-control/src/orchestrator/agent.rs",
        "fn ensure_agy_trusted_at(",
    ),
    (
        "crates/tako-control/src/agent_mcp.rs",
        "fn apply_env_allowlist_at(",
    ),
    (
        "crates/tako-control/src/dispatch.rs",
        "fn setup_mcp_direct_with(",
    ),
    (
        "crates/tako-control/src/dispatch.rs",
        "fn clean_legacy_settings_json_at(",
    ),
    // #3065: `tako setup undo` が MCP 登録・指示ファイルの同期ブロックを外す書き手
    ("crates/tako-control/src/setup_undo.rs", "fn rewrite("),
];

/// 書き手の本文が通るべき共通の書き手の口（どれか）
const COMMON_CALLS: &[&str] = &[
    "update_agent_config_with(",
    "update_agent_config(",
    "update_mcp_config_with(",
];

/// 書き手の本文に在ってはいけない素の書き込み（コードの眺めで見る）
const RAW_WRITES: &[&str] = &[
    "fs::write(",
    "fs::rename(",
    "File::create(",
    "OpenOptions",
    "with_extension(",
];

/// 利用者のエージェントの設定ファイルの印（文字列リテラルの中身で見る）。
/// claude の `.claude.json` とその鍵・codex の信頼の鍵・agy の置き場と鍵・MCP の登録の鍵
/// （claude の `mcpServers` = `.claude.json` / `.mcp.json` / 旧 `settings.json`、codex の `mcp_servers` =
/// `config.toml`。#3061）
const MARKERS: &[&str] = &[
    ".claude.json",
    "hasTrustDialogAccepted",
    "bypassPermissionsModeAccepted",
    "trust_level",
    "antigravity-cli",
    "trustedWorkspaces",
    "mcpServers",
    "mcp_servers",
];

/// 利用者のエージェントの設定ファイルの書き先を引く呼び出し（コードの眺めで見る。#3061）。
/// 修正前の `apply_env_allowlist` のように、鍵を文字列で持たず書き先だけを引いて直に書く形を拾う
const PATH_CALLS: &[&str] = &[
    "mcp_target_path(",
    "claude_user_config_json(",
    "agent_mcp::config_path(",
    "config_path(agent",
];

/// 利用者のエージェントの設定ファイルの書き先を集めた置き場のフィールド（コードの眺めで見る。#3065）。
/// `setup_undo::Targets` の `claude_json` / `claude_settings` / `codex_config` / `agy_config` / `instructions`
/// （`.claude.json`・旧 `settings.json`・codex の `config.toml`・agy の `mcp_config.json`・指示ファイル）
const TARGET_FIELDS: &[&str] = &[
    ".claude_json",
    ".claude_settings",
    ".codex_config",
    ".agy_config",
    ".instructions",
];

/// 縛り 2 が設定の印を持つ関数の中で名指す素の書き込み（#3061 で `rename(` から広げた）
const RAW_OUTSIDE: &[&str] = &["rename(", "fs::write(", "File::create(", "OpenOptions"];

/// 縛り 2 / 2b の対象から理由つきで外す関数（path, 関数名, 理由）。空でない理由が要る
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "crates/tako-core/src/shell_profile.rs",
        "write_bytes",
        "#3065 の横展開の判断: 書くのは利用者のシェルの rc（`.zprofile` ほか）の PATH のブロックで、claude / codex / \
         agy の本体のように同じファイルを並んで読み書きする常駐の書き手が居ない（`tako setup undo` の \
         `undo_path_block` から辿って当たる）",
    ),
    (
        "crates/tako-core/src/shell_integration.rs",
        "strip_legacy_block_typed",
        "#3065 の横展開の判断: 書くのは以前の版のシェル統合が残した Windows の `$PROFILE` の印のブロックで、\
         並んで読み書きする常駐の書き手が居ない（`tako setup undo` の `undo_ps_profile` から辿って当たる）",
    ),
];

/// 修正前の固定の一時ファイル名
const LEGACY_TMP: &str = "tako-tmp";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} を読めない: {e}"))
}

fn line_of(source: &str, offset: usize) -> usize {
    source[..offset.min(source.len())].matches('\n').count() + 1
}

/// 1 ファイルの眺め（テスト領域を潰した上で、コードだけ / 文字列だけ）
#[derive(Clone)]
struct Views {
    code: String,
    literals: String,
}

fn views(src: &str) -> Views {
    let kept = production_range::scan(src).text;
    Views {
        code: code_view::code_view(&kept),
        literals: code_view::literals_only(&kept),
    }
}

/// 関数の本文の範囲（`fn` の位置 〜 対応する `}` の直後）を全部集める。宣言だけ（`;` で終わる）は外す。
/// コードの眺め（文字列・コメントを潰したもの）で数えるので、文字列の中の `{` に引きずられない
fn fn_spans(code: &str) -> Vec<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut spans = Vec::new();
    for (at, _) in code.match_indices("fn ") {
        // 識別子の途中（`cfn ` など）は外す
        if at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_') {
            continue;
        }
        let rest = &code[at..];
        let Some(open) = rest.find(['{', ';']) else {
            continue;
        };
        if rest.as_bytes()[open] == b';' {
            continue;
        }
        let mut depth = 0usize;
        let mut end = None;
        for (i, b) in rest.bytes().enumerate().skip(open) {
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(at + i + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(end) = end {
            spans.push((at, end));
        }
    }
    spans
}

/// 位置 `at` を囲む一番内側の関数の範囲
fn innermost(spans: &[(usize, usize)], at: usize) -> Option<(usize, usize)> {
    spans
        .iter()
        .copied()
        .filter(|&(s, e)| s <= at && at < e)
        .min_by_key(|&(s, e)| e - s)
}

/// 関数の名前（`fn <名前>`）
fn fn_name(code: &str, start: usize) -> &str {
    let rest = code[start + 3..].trim_start();
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    &rest[..end]
}

/// 縛り 1: 既知の書き手の本文（`src` は `rel` の原文）
fn check_writer(rel: &str, src: &str, head: &str) -> Vec<String> {
    let v = views(src);
    let Some(at) = v.code.find(head) else {
        return vec![format!(
            "{rel}: 書き手 `{head}` が見つからない（改名で番犬が空振りする。WRITERS を直す）"
        )];
    };
    let Some((start, end)) = innermost(&fn_spans(&v.code), at) else {
        return vec![format!(
            "{rel}:{} `{head}` の本文を切り出せない",
            line_of(src, at)
        )];
    };
    let body = &v.code[start..end];
    let mut out = Vec::new();
    if !COMMON_CALLS.iter().any(|c| body.contains(c)) {
        out.push(format!(
            "{rel}:{} `{head}` が共通の書き手（`config_io::update_agent_config`）を通っていない（#3045 / #3061）",
            line_of(src, start)
        ));
    }
    for raw in RAW_WRITES {
        for (i, _) in body.match_indices(raw) {
            out.push(format!(
                "{rel}:{} `{head}` が `{raw}` で自分で書いている。利用者の設定ファイルは共通の書き手\
                 （固有の tmp 名・sync_all・mode の引き継ぎ・錠・読み直し）だけで書く（#3045 / #3061）",
                line_of(src, start + i)
            ));
        }
    }
    out
}

/// 関数の本文が利用者のエージェントの設定を扱う印（文字列の鍵か、書き先を引く呼び出しか、書き先を集めた
/// 置き場のフィールド）
fn config_mark(v: &Views, start: usize, end: usize) -> Option<String> {
    let literals = &v.literals[start..end];
    let code = &v.code[start..end];
    MARKERS
        .iter()
        .find(|m| literals.contains(*m))
        .map(|m| format!("印 `{m}`"))
        .or_else(|| {
            PATH_CALLS
                .iter()
                .find(|c| code.contains(*c))
                .map(|c| format!("書き先を引く `{c}`"))
        })
        .or_else(|| {
            TARGET_FIELDS
                .iter()
                .find(|f| field_access(code, f))
                .map(|f| format!("書き先の置き場 `{f}`"))
        })
}

/// `field`（`.名前`）がフィールドとして現れるか（`.claude_json_paths` のような長い名前の頭は外す）
fn field_access(code: &str, field: &str) -> bool {
    code.match_indices(field).any(|(i, _)| {
        !code[i + field.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// 縛り 2: 共通の書き手の外で、設定の印を持つ関数が素で書く / 固定の tmp 名を持つ
fn check_outside_common(rel: &str, src: &str) -> Vec<String> {
    if rel == COMMON_WRITER {
        return Vec::new();
    }
    let v = views(src);
    let mut out = Vec::new();
    for (i, _) in v.literals.match_indices(LEGACY_TMP) {
        out.push(format!(
            "{rel}:{} 修正前の固定の一時ファイル名 `{LEGACY_TMP}` がある。同じファイルへ並んで書くと同じ tmp を\
             奪い合う（#3045）。利用者の設定は `config_io::update_agent_config` で書く",
            line_of(src, i)
        ));
    }
    let mut hits: Vec<(usize, &str)> = RAW_OUTSIDE
        .iter()
        .flat_map(|raw| v.code.match_indices(raw).map(|(i, _)| (i, *raw)))
        .collect();
    if hits.is_empty() {
        return out;
    }
    hits.sort_unstable();
    let spans = fn_spans(&v.code);
    for (i, raw) in hits {
        let Some((start, end)) = innermost(&spans, i) else {
            continue;
        };
        let name = fn_name(&v.code, start);
        if ALLOWED.iter().any(|&(p, f, _)| p == rel && f == name) {
            continue;
        }
        if let Some(mark) = config_mark(&v, start, end) {
            out.push(format!(
                "{rel}:{} `fn {name}` が利用者のエージェントの設定（{mark}）を `{raw}` で自分で書いている。\
                 固定の tmp 名・錠なし・fsync なし・mode の広がり・切り詰めの直書きへ戻る形（#3045 / #3061）。\
                 `config_io::update_agent_config`（MCP の登録は `update_mcp_config_with`）を通す",
                line_of(src, i),
            ));
        }
    }
    out
}

/// 全 crate の `src/` の `.rs`（リポジトリからの相対パス。並びは固定）
fn product_sources() -> Vec<String> {
    production_range::product_sources()
}

/// 関数の頭（`fn` 〜 本体の `{` の手前）から引数の並び（最初の `(` 〜 対応する `)`）を切り出す。
/// ジェネリクスの `<…>` は飛ばし、引数の中の `impl Fn(&Path)` のような括弧は深さで数える
fn params_of(head: &str) -> &str {
    let Some(open) = head.find('(') else {
        return "";
    };
    let mut depth = 0usize;
    for (i, b) in head.bytes().enumerate().skip(open) {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return &head[open..=i];
                }
            }
            _ => {}
        }
    }
    &head[open..]
}

/// 縛り 2b の材料の 1 ファイル（相対パス・眺め・呼び出しグラフの部品）
#[derive(Clone)]
struct Scanned {
    rel: String,
    views: Views,
    source: call_graph::Source,
}

impl Scanned {
    fn new(rel: &str, src: &str) -> Self {
        Self {
            rel: rel.to_string(),
            views: views(src),
            source: call_graph::Source::new(rel, &production_range::scan(src).text),
        }
    }
}

/// 全 crate の `src/` を読んだ材料（読むのは 1 回だけ）
fn base_scan() -> &'static [Scanned] {
    static CACHE: OnceLock<Vec<Scanned>> = OnceLock::new();
    CACHE.get_or_init(|| {
        product_sources()
            .iter()
            .map(|rel| Scanned::new(rel, &read(rel)))
            .collect()
    })
}

/// 縛り 2b（#3065）: `overrides`（`(相対パス, 原文)` = 注入）で差し替えた全 crate を走査し、設定の印を持つ
/// 関数から**引数の並びに `Path` を持つ関数へだけ**呼び出しを辿って、辿った先の素の書き込みを名指す。
/// 入口そのもの（印を持つ関数）の素の書き込みは縛り 2 が名指すので、ここは印を持たない辿った先だけを見る
fn check_path_writers(overrides: &[(&str, &str)]) -> Vec<String> {
    let scanned: Vec<Scanned> = base_scan()
        .iter()
        .map(|s| match overrides.iter().find(|(rel, _)| *rel == s.rel) {
            Some((rel, text)) => Scanned::new(rel, text),
            None => s.clone(),
        })
        .collect();
    let views: Vec<&Views> = scanned.iter().map(|s| &s.views).collect();
    let graph = call_graph::Graph::build(scanned.iter().map(|s| s.source.clone()).collect());
    let rel_of = |f: usize| graph.sources[graph.fns[f].file].rel.as_str();
    // 関数の頭（`fn`）から本体の終わりまでの印
    let mark_of = |f: usize| {
        let def = &graph.fns[f];
        config_mark(views[def.file], def.head, def.body.1 + 1)
    };
    // 引数の並び（`fn 名前(` 〜 対応する `)`。戻り値の型は見ない）に `Path` を持つ = 書き先をパスで受け取る
    let takes_path = |f: usize| {
        let def = &graph.fns[f];
        params_of(&graph.sources[def.file].code[def.head..def.body.0]).contains("Path")
    };
    let entries: Vec<usize> = (0..graph.fns.len())
        .filter(|&f| rel_of(f) != COMMON_WRITER && mark_of(f).is_some())
        .collect();
    let reach = graph.reach(&entries, &|_, g| {
        rel_of(g) == COMMON_WRITER || !takes_path(g)
    });
    let mut reached: Vec<usize> = reach
        .iter()
        .filter(|(f, r)| r.from.is_some() && mark_of(**f).is_none())
        .map(|(f, _)| *f)
        .collect();
    reached.sort_unstable();
    let mut out = Vec::new();
    for f in reached {
        let def = &graph.fns[f];
        let rel = rel_of(f);
        if ALLOWED.iter().any(|&(p, n, _)| p == rel && n == def.name) {
            continue;
        }
        let steps = graph.path_to(&reach, f);
        let chain = steps
            .iter()
            .map(|(g, _)| {
                format!(
                    "{}:{} `{}`",
                    rel_of(*g),
                    graph.fns[*g].line,
                    graph.fns[*g].name
                )
            })
            .collect::<Vec<_>>()
            .join(" → ");
        let entry_mark = mark_of(steps[0].0).unwrap_or_default();
        for raw in RAW_OUTSIDE {
            for line in graph.hits(f, raw) {
                out.push(format!(
                    "{rel}:{line} `fn {}` が書き先のパスを引数で受け取り、`{raw}` で自分で書いている（呼ばれ方: {chain}。\
                     入口は利用者のエージェントの設定（{entry_mark}）を扱う）。その場の切り詰め・錠なし・fsync なし・\
                     読み直しなしへ戻る形（#3065）。`config_io::update_agent_config`（入口 `update_mcp_config_with`）を通す",
                    def.name
                ));
            }
        }
    }
    out
}

#[test]
fn 既知の書き手が共通の書き手を通る() {
    let mut failures = Vec::new();
    for (rel, head) in WRITERS {
        failures.extend(check_writer(rel, &read(rel), head));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn 設定の書き手が共通の書き手の外で素で書かない() {
    let files = product_sources();
    assert!(
        files.iter().any(|f| f == COMMON_WRITER),
        "走査の対象に共通の書き手（{COMMON_WRITER}）が無い = 列挙が空振りしている: {} 本",
        files.len()
    );
    let mut failures = Vec::new();
    for rel in &files {
        failures.extend(check_outside_common(rel, &read(rel)));
    }
    // 外す関数の表は理由つきで、今も在る関数だけ（消えた関数を残すと黙って広い穴になる）
    for (rel, name, why) in ALLOWED {
        if why.trim().is_empty() {
            failures.push(format!("ALLOWED の {rel} `fn {name}` に理由が無い"));
        }
        let v = views(&read(rel));
        if !v.code.contains(&format!("fn {name}(")) && !v.code.contains(&format!("fn {name}<")) {
            failures.push(format!(
                "ALLOWED の {rel} `fn {name}` がもう無い（表から外す）"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// 番犬自身の検査（本物のソースへ注入）: 修正前の形を足すと、その行を `file:line` で名指す
/// （注入しない元のソースは上の 2 本が 0 件で通る）
#[test]
fn 固定のtmp名の書き手を足すと名指す() {
    const AGENT: &str = "crates/tako-control/src/orchestrator/agent.rs";
    const CLAUDE: &str = "crates/tako-control/src/claude_tui.rs";

    // (a) これから足される書き手: agy の事前信頼の直後へ、修正前と同じ形の関数を足す
    let src = read(AGENT);
    let anchor = "\nfn ensure_agy_trusted_at(";
    let at = src.find(anchor).expect("agy の書き手の頭");
    let injected_fn = "\nfn ensure_agy_trusted_raw(path: &Path, root: &serde_json::Value) -> std::io::Result<()> {\n    let _ = root.get(\"trustedWorkspaces\");\n    let tmp = path.with_extension(\"json.tako-tmp\");\n    std::fs::write(&tmp, root.to_string())?;\n    std::fs::rename(&tmp, path)\n}\n";
    let injected = format!("{}{injected_fn}{}", &src[..at], &src[at..]);
    let base = line_of(&injected, at + 1);
    let found = check_outside_common(AGENT, &injected);
    // 足した関数の頭（`base`）から 2 行下（固定の tmp 名）・3 行下（#3061 で広げた `fs::write(`）・
    // 4 行下（rename）を名指す
    let want = [
        format!("{AGENT}:{}", base + 2),
        format!("{AGENT}:{}", base + 3),
        format!("{AGENT}:{}", base + 4),
    ];
    for w in &want {
        assert!(
            found.iter().any(|f| f.starts_with(&format!("{w} "))),
            "注入した修正前の形を {w} として名指すはず: {found:#?}"
        );
    }
    assert_eq!(found.len(), 3, "注入の 3 行だけを名指す: {found:#?}");
    assert!(
        check_outside_common(AGENT, &src).is_empty(),
        "注入しない元のソースは名指さない"
    );

    // (b) 既知の書き手: codex の書き手の本文へ素の rename を戻す
    let head = "fn ensure_codex_trusted_at(";
    let from = "    Ok(true)\n}\n\n/// TOML の basic string";
    let at = src
        .find(head)
        .and_then(|h| src[h..].find(from).map(|i| h + i))
        .expect("codex の書き手の末尾");
    let raw = "    std::fs::rename(path, path).ok();\n";
    let injected = format!("{}{raw}{}", &src[..at], &src[at..]);
    let found = check_writer(AGENT, &injected, head);
    let want = format!("{AGENT}:{}", line_of(&injected, at + 1));
    assert!(
        found.len() == 1 && found[0].starts_with(&format!("{want} ")),
        "既知の書き手へ戻した素の rename を {want} として 1 件だけ名指すはず: {found:#?}"
    );

    // (c) 既知の書き手が共通の書き手を呼ばなくなった形（呼び出しを素の write へ置き換える）
    let src = read(CLAUDE);
    let call = "crate::config_io::update_agent_config_with(path, w, |text| {";
    assert!(src.contains(call), "{CLAUDE}: 注入元が無い: {call}");
    let injected = src.replacen(
        call,
        "std::fs::write(path, \"{}\").map(|_| true).map_err(|_: std::io::Error| ()).or_else(|()| (|text: Option<&str>| {",
        1,
    );
    let found = check_writer(CLAUDE, &injected, "fn write_claude_json(");
    assert!(
        found
            .iter()
            .any(|f| f.contains("共通の書き手（`config_io::update_agent_config`）を通っていない"))
            && found.iter().any(|f| f.contains("`fs::write(`")),
        "共通の書き手を外した claude の書き手を名指すはず: {found:#?}"
    );
}

/// 番犬自身の検査（#3061）: MCP の登録の書き手の修正前の形（`std::fs::write` でその場を切り詰めて直に書く）を
/// 本物のソースへ注入すると、縛り 2（新しく足された書き手）と縛り 1（既知の書き手）がその行を `file:line` で名指す
#[test]
fn 直書きの書き手を足すと名指す() {
    const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";
    const AGENT_MCP: &str = "crates/tako-control/src/agent_mcp.rs";

    // 1 行だけ名指すことを確かめる（`base` は足した関数の頭の行、`offset` はそこからの行数）
    let expect_one = |rel: &str, found: &[String], line: usize, what: &str| {
        let want = format!("{rel}:{line} ");
        assert!(
            found.len() == 1 && found[0].starts_with(&want),
            "{what}: {want}として 1 件だけ名指すはず: {found:#?}"
        );
    };

    // (d) 修正前の旧 settings.json の掃除と同じ形（鍵 `mcpServers` を持ち `fs::write` で直に書く）を足す
    let src = read(DISPATCH);
    let anchor = "\nfn clean_legacy_settings_json_at(";
    let at = src.find(anchor).expect("掃除の書き手の頭");
    let injected_fn = "\nfn clean_legacy_settings_json_raw(path: &std::path::Path) -> bool {\n    let mut settings: serde_json::Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_default()).unwrap_or_default();\n    let removed = settings.remove(\"mcpServers\").is_some();\n    let _ = std::fs::write(path, serde_json::to_string_pretty(&settings).unwrap_or_default());\n    removed\n}\n";
    let injected = format!("{}{injected_fn}{}", &src[..at], &src[at..]);
    let base = line_of(&injected, at + 1);
    expect_one(
        DISPATCH,
        &check_outside_common(DISPATCH, &injected),
        base + 3,
        "旧 settings.json の掃除の直書き",
    );
    assert!(
        check_outside_common(DISPATCH, &src).is_empty(),
        "注入しない元のソースは名指さない"
    );

    // (e) 修正前の codex の env_vars の書き込みと同じ形（鍵を文字列で持たず、書き先を `config_path(agent)` で
    //     引いて `fs::write` で直に書く）を足す
    let src = read(AGENT_MCP);
    let anchor = "\nfn apply_env_allowlist_at(";
    let at = src.find(anchor).expect("codex の env_vars の書き手の頭");
    let injected_fn = "\nfn apply_env_allowlist_raw(agent: WorkerAgent) -> Result<(), AgentMcpError> {\n    let path = config_path(agent).ok_or(AgentMcpError::NotReflected { agent })?;\n    let text = std::fs::read_to_string(&path).unwrap_or_default();\n    std::fs::write(&path, text).map_err(|e| AgentMcpError::Spawn { agent, detail: e.to_string() })\n}\n";
    let injected = format!("{}{injected_fn}{}", &src[..at], &src[at..]);
    let base = line_of(&injected, at + 1);
    expect_one(
        AGENT_MCP,
        &check_outside_common(AGENT_MCP, &injected),
        base + 3,
        "codex の env_vars の直書き",
    );
    assert!(
        check_outside_common(AGENT_MCP, &src).is_empty(),
        "注入しない元のソースは名指さない"
    );

    // (f) 既知の書き手（claude の直書き）が共通の書き手を呼ばなくなり、`fs::write` で直に書く形へ戻す
    let src = read(DISPATCH);
    let head = "fn setup_mcp_direct_with(";
    let call = "crate::config_io::update_mcp_config_with(&path, w, legacy, |text| {";
    let h = src.find(head).expect("claude の直書きの頭");
    let at = h + src[h..]
        .find(call)
        .expect("claude の直書きの共通の書き手の呼び出し");
    let raw = "std::fs::write(&path, \"{}\").map(|()| true).map_err(|e| crate::config_io::AgentConfigError::Read(e.to_string())).or_else(|_: crate::config_io::AgentConfigError<SetupRefusal>| (|text: Option<&str>| {";
    let injected = format!("{}{raw}{}", &src[..at], &src[at + call.len()..]);
    let found = check_writer(DISPATCH, &injected, head);
    let line = line_of(&injected, at);
    assert!(
        found
            .iter()
            .any(|f| f.contains("共通の書き手（`config_io::update_agent_config`）を通っていない"))
            && found.iter().any(
                |f| f.starts_with(&format!("{DISPATCH}:{line} ")) && f.contains("`fs::write(`")
            ),
        "共通の書き手を外した claude の直書きを {DISPATCH}:{line} として名指すはず: {found:#?}"
    );
    assert!(
        check_writer(DISPATCH, &src, head).is_empty(),
        "注入しない元のソースは名指さない"
    );
}

#[test]
fn 設定の書き先を受け取る書き手も素で書かない() {
    let found = check_path_writers(&[]);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// 番犬自身の検査（#3065）: 書き先をパスの引数で受け取る汎用の書き手の修正前の形を本物のソースへ注入すると、
/// 縛り 2b がその行を `file:line` と呼ばれ方で名指す（本文に設定の印を持たないので縛り 2 は素通りする形）
#[test]
fn パスを受け取る書き手を足すと名指す() {
    const SETUP_UNDO: &str = "crates/tako-control/src/setup_undo.rs";
    const AGENT_MCP: &str = "crates/tako-control/src/agent_mcp.rs";

    // (g) `setup_undo::rewrite` を #3065 より前の形（`std::fs::write` でその場を切り詰めて書く）へ戻す
    let src = read(SETUP_UNDO);
    let code = views(&src).code;
    let head = code.find("fn rewrite(").expect("setup_undo の rewrite");
    let (start, end) = innermost(&fn_spans(&code), head).expect("rewrite の本文");
    let old = "fn rewrite(t: &Targets, path: &Path, body: &str, dry_run: bool) -> Outcome {\n    if let Some(reason) = guard(t, path) {\n        return Outcome::Kept(reason);\n    }\n    if dry_run {\n        return Outcome::WouldRemove;\n    }\n    match std::fs::write(path, body) {\n        Ok(()) => Outcome::Removed,\n        Err(e) => Outcome::Failed(e.to_string()),\n    }\n}";
    let injected = format!("{}{old}{}", &src[..start], &src[end..]);
    let write_line = line_of(&injected, start) + 7;
    let want = format!("{SETUP_UNDO}:{write_line} ");
    // 縛り 2 は素通りする（`rewrite` の本文に設定の印が無い = #3065 の網の穴）
    assert!(
        check_outside_common(SETUP_UNDO, &injected).is_empty(),
        "縛り 2 は印の無い汎用の書き手を見ない（この検査の前提）"
    );
    // 縛り 2b が呼ばれ方つきで名指す
    let found = check_path_writers(&[(SETUP_UNDO, &injected)]);
    assert!(
        found.len() == 1
            && found[0].starts_with(&want)
            && found[0].contains("`fs::write(`")
            && found[0].contains("`run_with` →")
            && found[0].contains("`rewrite`"),
        "修正前の rewrite を {want}として 1 件だけ名指すはず: {found:#?}"
    );
    // 縛り 1（既知の書き手）も名指す
    let found = check_writer(SETUP_UNDO, &injected, "fn rewrite(");
    assert!(
        found
            .iter()
            .any(|f| f.contains("共通の書き手（`config_io::update_agent_config`）を通っていない"))
            && found
                .iter()
                .any(|f| f.starts_with(&want) && f.contains("`fs::write(`")),
        "修正前の rewrite を既知の書き手として {want}で名指すはず: {found:#?}"
    );
    assert!(
        check_writer(SETUP_UNDO, &src, "fn rewrite(").is_empty(),
        "注入しない元のソースは名指さない"
    );

    // (h) 別のファイルに、書き先を引く関数 → パスを受け取る中継 → パスを受け取って直に書く関数 の 2 段を足す
    let src = read(AGENT_MCP);
    let anchor = "\nfn apply_env_allowlist_at(";
    let at = src.find(anchor).expect("codex の env_vars の書き手の頭");
    let injected_fn = "\nfn unregister_codex_raw(agent: WorkerAgent) -> bool {\n    let Some(path) = config_path(agent) else { return false };\n    strip_tako_entry(&path)\n}\nfn strip_tako_entry(path: &std::path::Path) -> bool {\n    let text = std::fs::read_to_string(path).unwrap_or_default();\n    put_whole_file(path, &text)\n}\nfn put_whole_file(path: &std::path::Path, body: &str) -> bool {\n    std::fs::write(path, body).is_ok()\n}\n";
    let injected = format!("{}{injected_fn}{}", &src[..at], &src[at..]);
    let base = line_of(&injected, at + 1);
    assert!(
        check_outside_common(AGENT_MCP, &injected).is_empty(),
        "縛り 2 は印の無い 2 段先の書き手を見ない（この検査の前提）"
    );
    let found = check_path_writers(&[(AGENT_MCP, &injected)]);
    let want = format!("{AGENT_MCP}:{} ", base + 9);
    assert!(
        found.len() == 1
            && found[0].starts_with(&want)
            && found[0].contains("`unregister_codex_raw` →")
            && found[0].contains("`strip_tako_entry` →")
            && found[0].contains("`put_whole_file`"),
        "2 段先の直書きを {want}として呼ばれ方つきで 1 件だけ名指すはず: {found:#?}"
    );
}
