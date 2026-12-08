//! **#3100 の番犬**: tako mod の skills の置く先（`claude_mod_install::target_inputs`）が、テストのビルドで
//! 走らせた人の `CLAUDE_CONFIG_DIR`（本物の設定 dir）を対象に足す形へ戻らないようにする。
//!
//! ## 何が起きていたのか
//!
//! `target_inputs` は `process_env: std::env::var(CLAUDE_CONFIG_DIR_ENV).ok()` をそのまま `collect_targets` へ渡し、
//! `Source::Env` の対象として足していた。worker / master のペインのシェルは本物の設定 dir を
//! `CLAUDE_CONFIG_DIR` に持つので、そこから回した `cargo test` の `tako mod`（status）・install / uninstall・
//! setup の段・setup undo・#916 の移行の走査が、その設定 dir の `skills/tako` を覗いていた（書き込みは
//! `write_guard` が止めるが、対象の数や中身が走らせた人の env で変わる = #2391 の型）。既定の設定 dir は
//! 検証プロセスで一時の置き場へ倒してあったのに、env の経路だけ本物を向いていた。
//!
//! #3100 で env の読みを 1 関数 `process_env_for_targets` へ寄せた: 本番はそのまま・テストのビルドは足さない・
//! ほかの検証プロセス（隔離 GUI / CLI）は一時 dir の中だけ（検証スクリプトが一時の設定 dir を渡す経路は残す）。
//!
//! ## ここで止めるもの
//!
//! 1. [`対象の組み立てはenvの読みを1関数へ通す`] — `target_inputs` の `process_env:` が
//!    `process_env_for_targets(` を通り、製品のコードで `TargetInputs {` を組むのは `target_inputs` だけ
//! 2. [`倒し方の本体はテストで足さず検証で一時dirに限る`] — `process_env_for_targets` の本体に
//!    `ProcessKind::Test => None`・本番の素通し・検証の `write_guard(` がある
//! 3. [`種類の判定と門は検証プロセスの内側`] — `ProcessKind::current` は `is_verification_process()` を
//!    `is_test_process()` より先に見る。A/B の門は本番か確かめてから env を読み、綴りは製品のコードで 1 か所
//! 4. [`テストのビルドは走らせた人のclaude_config_dirを対象に足さない`] — 実物: 一時 dir を `CLAUDE_CONFIG_DIR`
//!    に入れた子で `target_inputs` を引き、env の対象が出ない（A/B の腕では出る）
//! 5. [`修正前の形を名指しできる`] — 注入（修正前の素の env の読み・各腕の戻し・門の順・綴りの重複・
//!    別の所で `TargetInputs` を組む）を 1〜3 が file:line で名指す
//!
//! ## 相方
//!
//! 倒し方の 4 通り（本番 / テスト / 検証 / A/B）と status の両方の腕は
//! `crates/tako-control/src/claude_mod_install.rs` の単体テスト（`issue3100_` で始まるもの）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tako_control::claude_mod_install::{
    collect_targets, target_inputs, ProcessKind, Source, ISSUE3100_LEGACY_ENV,
};

#[path = "common/production_range.rs"]
mod production_range;

const CONTROL: &str = "crates/tako-control/src/claude_mod_install.rs";
const LEGACY_SPELLING: &str = "\"TAKO_3100_LEGACY\"";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

/// 原文（注入の元）
fn original(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める: {e}"))
}

/// 製品のコード（テスト領域を空白へ潰した本文。行番号は保たれる = #1420）。`injected` で 1 ファイルだけ差し替える
fn production(injected: &[(&str, &str)]) -> BTreeMap<String, String> {
    production_range::product_sources()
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

/// `anchor` の本体（`(頭の位置, 本体の開き, 本体の閉じの次)`）。ちょうど 1 か所でなければ名指しの文
fn body_of(text: &str, code: &str, anchor: &str) -> Result<(usize, usize, usize), String> {
    let hits: Vec<usize> = code.match_indices(anchor).map(|(i, _)| i).collect();
    let at = match hits.as_slice() {
        [at] => *at,
        [] => {
            return Err(format!(
                "{CONTROL}:1 に `{anchor}` が無い（改名したなら番犬も追うこと。#3100）"
            ))
        }
        many => {
            return Err(format!(
                "{CONTROL}:{} `{anchor}` が {} か所ある（#3100）",
                line_of(text, many[0]),
                many.len()
            ))
        }
    };
    let Some(open) = code[at..].find('{').map(|o| at + o) else {
        return Err(format!(
            "{CONTROL}:{} `{anchor}` の本体が無い",
            line_of(text, at)
        ));
    };
    Ok((at, open, matching(code.as_bytes(), open)))
}

/// 本体の中の `needle` の位置（ファイルの頭から）
fn find_in(code: &str, open: usize, end: usize, needle: &str) -> Option<usize> {
    code[open..end].find(needle).map(|i| open + i)
}

/// 1. 対象の組み立て
fn assembly_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(text) = texts.get(CONTROL) else {
        return vec![format!("{CONTROL}:1 が無い（tako mod の置く先の組み立て）")];
    };
    let code = production_range::code_view::code_view(text);
    match body_of(text, &code, "pub fn target_inputs(") {
        Err(problem) => out.push(problem),
        Ok((at, open, end)) => match find_in(&code, open, end, "process_env:") {
            None => out.push(format!(
                "{CONTROL}:{} `target_inputs` が `process_env:` を組まない（#3100）",
                line_of(text, at)
            )),
            Some(field) => {
                let value = code[field + "process_env:".len()..end].trim_start();
                if !value.starts_with("process_env_for_targets(") {
                    out.push(format!(
                        "{CONTROL}:{} `process_env:` が `process_env_for_targets(` を通らない（走らせた人の \
                         CLAUDE_CONFIG_DIR をテストのビルドでも置く先に足す = #3100 の修正前の形）",
                        line_of(text, field)
                    ));
                }
            }
        },
    }
    // `TargetInputs` を組むのは `target_inputs` の 1 か所だけ（別の所で env を素で読んで組まない）
    for (rel, text) in texts {
        let code = production_range::code_view::code_view(text);
        let inside = (rel == CONTROL)
            .then(|| body_of(text, &code, "pub fn target_inputs(").ok())
            .flatten();
        for (i, _) in code.match_indices("TargetInputs {") {
            let before = code[..i].trim_end();
            if before.ends_with("struct") || before.ends_with("->") {
                continue; // 型の宣言・戻り値の型
            }
            if inside.is_some_and(|(at, _, end)| at <= i && i < end) {
                continue;
            }
            out.push(format!(
                "{rel}:{} `TargetInputs` を `target_inputs` の外で組んでいる（置く先の材料は `target_inputs` の \
                 1 実装から取る = env の倒し方 #3100 を素通りしない）",
                line_of(text, i)
            ));
        }
    }
    out
}

/// 2. 倒し方の本体
fn fold_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let Some(text) = texts.get(CONTROL) else {
        return vec![format!("{CONTROL}:1 が無い")];
    };
    let code = production_range::code_view::code_view(text);
    let (at, open, end) = match body_of(text, &code, "pub fn process_env_for_targets(") {
        Ok(span) => span,
        Err(problem) => return vec![problem],
    };
    let mut out = Vec::new();
    let body = &code[open..end];
    let squeezed: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if !squeezed.contains("ProcessKind::Test => None,") {
        out.push(format!(
            "{CONTROL}:{} テストのビルドが `CLAUDE_CONFIG_DIR` を置く先に足す（`ProcessKind::Test => None` が無い。\
             走らせた人の env で status の対象が変わる = #3100）",
            line_of(text, at)
        ));
    }
    if !squeezed.contains("ProcessKind::Product => raw,") {
        out.push(format!(
            "{CONTROL}:{} 本番の `CLAUDE_CONFIG_DIR` を素通ししない（本番の挙動は変えない = #3100）",
            line_of(text, at)
        ));
    }
    match find_in(&code, open, end, "ProcessKind::Verification =>") {
        None => out.push(format!(
            "{CONTROL}:{} 検証プロセスの腕（`ProcessKind::Verification =>`）が無い（#3100）",
            line_of(text, at)
        )),
        Some(arm) => {
            if find_in(&code, arm, end, "write_guard(").is_none() {
                out.push(format!(
                    "{CONTROL}:{} 検証プロセスが一時 dir の外の `CLAUDE_CONFIG_DIR` を置く先に足す（番人 \
                     `write_guard(` を通さない。#3100）",
                    line_of(text, arm)
                ));
            }
        }
    }
    out
}

/// 3. 種類の判定と A/B の門
fn gate_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut spelled = Vec::new();
    for (rel, text) in texts {
        for (i, _) in text.match_indices(LEGACY_SPELLING) {
            spelled.push(format!("{rel}:{}", line_of(text, i)));
        }
    }
    if spelled.len() != 1 {
        out.push(format!(
            "A/B の env の綴り {LEGACY_SPELLING} が製品のコードに {} か所ある（定数 \
             `claude_mod_install::ISSUE3100_LEGACY_ENV` の 1 か所だけにする。#3100）: {}",
            spelled.len(),
            spelled.join(" / ")
        ));
    }
    let Some(text) = texts.get(CONTROL) else {
        return out;
    };
    let code = production_range::code_view::code_view(text);
    match body_of(text, &code, "pub fn current() -> Self") {
        Err(problem) => out.push(problem),
        Ok((at, open, end)) => {
            let gate = find_in(&code, open, end, "is_verification_process()");
            let test = find_in(&code, open, end, "is_test_process()");
            if !matches!((gate, test), (Some(g), Some(t)) if g < t) {
                out.push(format!(
                    "{CONTROL}:{} プロセスの種類を検証プロセスの門（`is_verification_process()`）より先に分けている\
                     （本番の挙動を変えるのは門の内側だけ。#3100）",
                    line_of(text, at)
                ));
            }
        }
    }
    match body_of(text, &code, "pub fn issue3100_legacy(") {
        Err(problem) => out.push(problem),
        Ok((at, open, end)) => {
            let guard = find_in(&code, open, end, "ProcessKind::Product");
            let read = find_in(&code, open, end, "env::var(");
            if !matches!((guard, read), (Some(g), Some(r)) if g < r) {
                out.push(format!(
                    "{CONTROL}:{} A/B の門が本番かを確かめる前に env を読む（本番で A/B が効く。#3100）",
                    line_of(text, at)
                ));
            }
        }
    }
    out
}

fn all_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = assembly_problems(texts);
    out.extend(fold_problems(texts));
    out.extend(gate_problems(texts));
    out
}

#[test]
fn 対象の組み立てはenvの読みを1関数へ通す() {
    let problems = assembly_problems(&production(&[]));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn 倒し方の本体はテストで足さず検証で一時dirに限る() {
    let problems = fold_problems(&production(&[]));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn 種類の判定と門は検証プロセスの内側() {
    let problems = gate_problems(&production(&[]));
    assert!(problems.is_empty(), "{problems:#?}");
}

/// 子で一時 dir を `CLAUDE_CONFIG_DIR` に入れ、`target_inputs` の env の対象を見る（A/B の腕も）
#[test]
fn テストのビルドは走らせた人のclaude_config_dirを対象に足さない() {
    if tako_core::run_alone!(テストのビルドは走らせた人のclaude_config_dirを対象に足さない)
    {
        return;
    }
    // 子の中だけ（他のテストは居ない）。差し替え（TAKO_1959_CONFIG_DIRS）があると env をもともと見ないので外す
    std::env::remove_var(tako_core::claude_mod_install::CONFIG_DIRS_ENV);
    std::env::remove_var(ISSUE3100_LEGACY_ENV);
    let cfg = tako_core::test_residue::ScratchDir::new("issue3100-runner-cfg");
    std::env::set_var("CLAUDE_CONFIG_DIR", cfg.as_os_str());
    assert_eq!(ProcessKind::current(), ProcessKind::Test);
    let env_targets = || -> Vec<PathBuf> {
        collect_targets(&target_inputs(&[]))
            .into_iter()
            .filter(|t| t.sources.contains(&Source::Env))
            .map(|t| t.dir)
            .collect()
    };

    let inputs = target_inputs(&[]);
    assert_eq!(
        inputs.process_env, None,
        "テストのビルドが走らせた人の CLAUDE_CONFIG_DIR を材料に入れた"
    );
    let fixed = env_targets();
    println!("issue3100 修正後: env の対象 = {fixed:?}");
    assert!(fixed.is_empty(), "env の対象が出た: {fixed:?}");

    // A/B の腕（修正前と同じ道）では env の対象として出る = この子の検査が空振りしていない
    std::env::set_var(ISSUE3100_LEGACY_ENV, "1");
    let legacy = env_targets();
    println!("issue3100 修正前（TAKO_3100_LEGACY=1）: env の対象 = {legacy:?}");
    assert_eq!(
        legacy,
        vec![cfg.components().collect::<PathBuf>()],
        "A/B の腕で env の対象に一時 dir が出ない"
    );
}

/// `text` の `from` をちょうど 1 か所 `to` へ差し替える
fn inject(text: &str, from: &str, to: &str) -> String {
    assert_eq!(
        text.matches(from).count(),
        1,
        "注入の元 `{from}` がちょうど 1 か所ある（無ければ番犬の注入を追うこと）"
    );
    text.replacen(from, to, 1)
}

/// 注入した本文で、`needle` を含む名指しが `file:line` で出るか（`marker` = 名指される行に含まれる字面）
fn assert_names(injected: &str, marker: &str, needle: &str) {
    let at = injected.find(marker).expect("注入した行がある");
    let line = line_of(injected, at);
    let problems = all_problems(&production(&[(CONTROL, injected)]));
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with(&format!("{CONTROL}:{line} ")) && p.contains(needle)),
        "注入（{CONTROL}:{line} `{marker}`）が `{needle}` で名指しされない: {problems:#?}"
    );
}

#[test]
fn 修正前の形を名指しできる() {
    let src = original(CONTROL);

    // (a) 修正前: `process_env:` が走らせた人の env を素で読む
    let injected = inject(
        &src,
        "        process_env: process_env_for_targets(\n            std::env::var(crate::orchestrator::CLAUDE_CONFIG_DIR_ENV).ok(),\n            kind,\n            issue3100_legacy(kind),\n        ),",
        "        process_env: std::env::var(crate::orchestrator::CLAUDE_CONFIG_DIR_ENV).ok(),",
    );
    assert_names(
        &injected,
        "        process_env: std::env::var(",
        "process_env_for_targets(",
    );

    // (b) テストのビルドで素通しへ戻す
    let injected = inject(
        &src,
        "        ProcessKind::Test => None,",
        "        ProcessKind::Test => raw,",
    );
    assert_names(
        &injected,
        "pub fn process_env_for_targets(",
        "ProcessKind::Test => None",
    );

    // (c) 検証プロセスの番人を外す
    let injected = inject(
        &src,
        "            raw.filter(|dir| core::write_guard(Path::new(dir), true).is_ok())",
        "            raw",
    );
    assert_names(
        &injected,
        "        ProcessKind::Verification => {",
        "write_guard(",
    );

    // (d) 本番の素通しを外す（本番の挙動を変える）
    let injected = inject(
        &src,
        "        ProcessKind::Product => raw,",
        "        ProcessKind::Product => None,",
    );
    assert_names(&injected, "pub fn process_env_for_targets(", "本番");

    // (e) 種類を門の外で分ける（テストのビルドの判定を検証プロセスの門より先に見る）
    let injected = inject(
        &src,
        "        if !tako_core::paths::is_verification_process() {\n            ProcessKind::Product\n        } else if tako_core::paths::is_test_process() {\n            ProcessKind::Test\n        } else {",
        "        if tako_core::paths::is_test_process() {\n            ProcessKind::Test\n        } else if !tako_core::paths::is_verification_process() {\n            ProcessKind::Product\n        } else {",
    );
    assert_names(&injected, "pub fn current() -> Self", "門");

    // (f) A/B の門が本番かを確かめる前に env を読む
    let injected = inject(
        &src,
        "    kind != ProcessKind::Product\n        && matches!(\n            std::env::var(ISSUE3100_LEGACY_ENV).ok().as_deref(),\n            Some(\"1\" | \"true\" | \"on\")\n        )",
        "    matches!(\n            std::env::var(ISSUE3100_LEGACY_ENV).ok().as_deref(),\n            Some(\"1\" | \"true\" | \"on\")\n        ) && kind != ProcessKind::Product",
    );
    assert_names(&injected, "pub fn issue3100_legacy(", "本番かを確かめる前");

    // (g) 綴りを 2 か所に書く
    let injected = inject(
        &src,
        "pub fn issue3100_legacy(kind: ProcessKind) -> bool {",
        "const AGAIN: &str = \"TAKO_3100_LEGACY\";\npub fn issue3100_legacy(kind: ProcessKind) -> bool {",
    );
    let problems = all_problems(&production(&[(CONTROL, &injected)]));
    assert!(
        problems.iter().any(|p| p.contains("2 か所ある")),
        "綴りの重複が名指しされない: {problems:#?}"
    );

    // (h) 別の所で env を素で読んで `TargetInputs` を組む
    let injected = inject(
        &src,
        "/// tako 側の事情（設定・A/B・claude の版・検証プロセスか）",
        "pub fn sneaky() -> TargetInputs {\n    TargetInputs {\n        process_env: std::env::var(\"CLAUDE_CONFIG_DIR\").ok(),\n        ..TargetInputs::default()\n    }\n}\n\n/// tako 側の事情（設定・A/B・claude の版・検証プロセスか）",
    );
    assert_names(
        &injected,
        "    TargetInputs {\n        process_env: std::env::var(\"CLAUDE",
        "外で組んでいる",
    );
}
