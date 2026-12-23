//! ci.yml の Windows のジョブの切り出し（Issue #3134。テスト専用）
//!
//! Windows の CI は、名指しの実行検査を持つ `windows` と、全数のテストを持つ `windows-tests` が並走する。
//! #1282 からの「名指しの段は全数より手前に置く」は、全数が赤いと後ろの段が skip されて何が通ったのか
//! 読めなくなるための決まりだった。別のジョブに分かれたので、見るのは段の前後ではなく
//! **名指しの段のジョブに全数が無いこと**（[`parallel_full_run`]）になる。
//! 契約の全部（段の並び・`needs`・警告ゲート・キャッシュ）は `ci_windows_test_compile.rs` が見る

#![allow(dead_code)]

/// ビルド + setup + 名指しの実行検査 + 外部から取る実走のジョブ
pub const CHECKS_JOB: &str = "windows";

/// 全数のテストのジョブ（Windows の最長の列）
pub const TESTS_JOB: &str = "windows-tests";

/// job id（字下げ 2）を指定してその本文だけを切り出す（コメント行は除く）。
/// 見出しの行まで一致させるので、`windows:` と `windows-tests:` を取り違えない
pub fn job_body(ci: &str, id: &str) -> Result<String, String> {
    let (_, rest) = ci
        .split_once(&format!("\n  {id}:\n"))
        .ok_or_else(|| format!("ci.yml に {id} ジョブが無い（#3134）"))?;
    Ok(rest
        .lines()
        .take_while(|line| line.trim().is_empty() || line.starts_with("    ") || is_comment(line))
        .filter(|line| !is_comment(line))
        .collect::<Vec<_>>()
        .join("\n"))
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// ステップ（`      - ` で始まる行）ごとに割る。先頭のジョブの見出し（`name:` / `needs:` など）は含めない
pub fn job_steps(ci: &str, id: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for line in job_body(ci, id)?.lines() {
        if line.starts_with("      - ") {
            out.push(String::new());
        }
        if let Some(step) = out.last_mut() {
            step.push_str(line);
            step.push('\n');
        }
    }
    Ok(out)
}

/// 全数を**実際に走らせる**段か（`--no-run` のコンパイル検査と警告ゲートは数えない）
pub fn is_full_run(step: &str) -> bool {
    step.contains("cargo test --workspace") && !step.contains("--no-run")
}

/// 全数の段を返す。全数が [`TESTS_JOB`] に 1 本だけあり、名指しの段のジョブ（[`CHECKS_JOB`]）には無いこと
pub fn parallel_full_run(ci: &str) -> Result<String, String> {
    if let Some(step) = job_steps(ci, CHECKS_JOB)?.iter().find(|s| is_full_run(s)) {
        return Err(format!(
            "{CHECKS_JOB} ジョブに全数のテストの段がある（#3134。名指しの段が 1 つ赤いと全数が走らず、所要も\
             上限 90 分の手前まで伸びる。並走する {TESTS_JOB} ジョブに置く）\n{step}"
        ));
    }
    let mut full: Vec<String> = job_steps(ci, TESTS_JOB)?
        .into_iter()
        .filter(|s| is_full_run(s))
        .collect();
    if full.len() != 1 {
        return Err(format!(
            "{TESTS_JOB} ジョブの全数のテストの段（cargo test --workspace --no-fail-fast）が 1 本でない: {} 本\
             （#1278 / #3134）",
            full.len()
        ));
    }
    Ok(full.remove(0))
}
