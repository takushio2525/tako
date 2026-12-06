//! **#3045 の番犬**: 利用者のエージェントの設定ファイル（claude の `.claude.json`・codex の
//! `config.toml`・agy の `settings.json`）の書き手が、共通の書き手
//! `config_io::update_agent_config` の外で「固定の一時ファイル名へ書いて rename する」形へ戻っていない。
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
//! ## 縛ること
//!
//! 1. [`既知の書き手が共通の書き手を通る`] — 3 系統の書き手の本文が `update_agent_config` を呼び、
//!    素の書き込み（`fs::write(` / `fs::rename(` / `File::create(` / `OpenOptions` / `with_extension(`）を持たない
//! 2. [`設定の書き手が共通の書き手の外でrenameしない`] — **これから足される書き手**も広く見る。本番コード
//!    （全 crate の `src/`。共通の書き手の `config_io.rs` は除く）で、利用者のエージェントの設定の印
//!    （[`MARKERS`]）を文字列に持つ関数の本文に `rename(` があれば、その行を `file:line` で名指す。
//!    修正前の固定の一時ファイル名（`tako-tmp`）は、どの関数にあっても名指す
//! 3. [`固定のtmp名の書き手を足すと名指す`] — 番犬自身の検査。実ソースへ修正前の形を注入して名指すこと
//!
//! 書き込みの中身（同時の書き込み・lost update・mode）は単体テスト
//! （`config_io::tests::issue3045_*`・`claude_tui::tests::issue3045_*`・`orchestrator::agent::tests::issue3045_*`）が
//! 修正前の腕（`TAKO_3045_LEGACY=1`）と並べて確かめる。

use std::path::{Path, PathBuf};

// 本番コードの範囲取りは 1 実装（#1420）
#[path = "common/production_range.rs"]
mod production_range;

use production_range::code_view;

/// 共通の書き手の置き場（ここだけは修正前の形を A/B の旧アームとして持ってよい）
const COMMON_WRITER: &str = "crates/tako-control/src/config_io.rs";

/// 3 系統の書き手（path, 関数の頭）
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
];

/// 書き手の本文が通るべき共通の書き手の口（どちらか）
const COMMON_CALLS: &[&str] = &["update_agent_config_with(", "update_agent_config("];

/// 書き手の本文に在ってはいけない素の書き込み（コードの眺めで見る）
const RAW_WRITES: &[&str] = &[
    "fs::write(",
    "fs::rename(",
    "File::create(",
    "OpenOptions",
    "with_extension(",
];

/// 利用者のエージェントの設定ファイルの印（文字列リテラルの中身で見る）。
/// claude の `.claude.json` とその鍵・codex の信頼の鍵・agy の置き場と鍵
const MARKERS: &[&str] = &[
    ".claude.json",
    "hasTrustDialogAccepted",
    "bypassPermissionsModeAccepted",
    "trust_level",
    "antigravity-cli",
    "trustedWorkspaces",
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
            "{rel}:{} `{head}` が共通の書き手（`config_io::update_agent_config`）を通っていない（#3045）",
            line_of(src, start)
        ));
    }
    for raw in RAW_WRITES {
        for (i, _) in body.match_indices(raw) {
            out.push(format!(
                "{rel}:{} `{head}` が `{raw}` で自分で書いている。利用者の設定ファイルは共通の書き手\
                 （固有の tmp 名・sync_all・mode の引き継ぎ・錠・読み直し）だけで書く（#3045）",
                line_of(src, start + i)
            ));
        }
    }
    out
}

/// 縛り 2: 共通の書き手の外で、設定の印を持つ関数が rename する / 固定の tmp 名を持つ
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
    if !v.code.contains("rename(") {
        return out;
    }
    let spans = fn_spans(&v.code);
    for (i, _) in v.code.match_indices("rename(") {
        let Some((start, end)) = innermost(&spans, i) else {
            continue;
        };
        let literals = &v.literals[start..end];
        if let Some(marker) = MARKERS.iter().find(|m| literals.contains(*m)) {
            out.push(format!(
                "{rel}:{} `fn {}` が利用者のエージェントの設定（印 `{marker}`）を `rename(` で自分で置き換えている。\
                 固定の tmp 名・錠なし・fsync なし・mode の広がりへ戻る形（#3045）。\
                 `config_io::update_agent_config` を通す",
                line_of(src, i),
                fn_name(&v.code, start)
            ));
        }
    }
    out
}

/// 全 crate の `src/` の `.rs`（リポジトリからの相対パス。並びは固定）
fn product_sources() -> Vec<String> {
    production_range::product_sources()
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
fn 設定の書き手が共通の書き手の外でrenameしない() {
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
    // 足した関数の頭（`base`）から 2 行下（固定の tmp 名）と 4 行下（rename）を名指す
    let want = [
        format!("{AGENT}:{}", base + 2),
        format!("{AGENT}:{}", base + 4),
    ];
    for w in &want {
        assert!(
            found.iter().any(|f| f.starts_with(&format!("{w} "))),
            "注入した修正前の形を {w} として名指すはず: {found:#?}"
        );
    }
    assert_eq!(found.len(), 2, "注入の 2 行だけを名指す: {found:#?}");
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
