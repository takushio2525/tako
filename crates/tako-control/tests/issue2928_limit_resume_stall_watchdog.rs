//! 利用上限の自動復帰が「リセット後も黙って止まる」形へ戻らないための番犬（#2928）
//!
//! # なぜ要るか
//!
//! 11/16 に上限で止まった 4 ペインが、自動復帰を ON にしていたのにリセット後の 10 時間
//! 再開されず、supervisor.log にも何も残らなかった。原因は駆動の 3 か所で、どれも
//! 「1 行で戻せるのに、戻しても普段の操作では気づけない」形をしている:
//!
//! 1. **1 ペインの判断を駆動に直書きする** — 2 秒 tick の駆動（`drive_limit_autoresume`）が
//!    単体テストの通る 1 実装（`step_pane`）を通らずに、告知が見えない tick で追跡を捨てる・
//!    判断を自前で呼ぶ形へ戻ると、テストは緑のまま本番だけが修正前に戻る
//! 2. **見送りを記録しない** — 判断の結論（`settle`）が再開予定の後の見送りを記録へ渡さないと、
//!    なぜ撃たなかったかがまた残らない
//! 3. **見回りの生死を応答から落とす** — `supervisor status` と `limit-resume` の応答から
//!    見回りの生死が消えると、「`mode: auto` と出るのに動いていない」にまた気付けない
//!
//! 判断そのもの（静止の待ちの上限・告知が消えたエピソードの扱い・試行の上限の記録）は
//! `tako-core::limit_resume` と `tako-app::limit_autoresume` の単体テストが時計を回して固定する。
//! ここはその 1 実装へ駆動と応答が繋がっていることだけを縛る。
//!
//! # 見逃す側へ倒れないための作り
//!
//! [`逆戻りを名指しできる`] で、**現行ソースから作り直した注入**が file:line で名指しされることを確かめる。

#[path = "common/code_view.rs"]
mod code_view;

use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

const DRIVER: &str = "crates/tako-app/src/limit_autoresume.rs";
const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";

fn read(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める: {e}"))
}

/// コードだけの眺めで `fn <name>(` の頭の行（1 始まり）と本体（波括弧の中）のバイト範囲を返す
fn fn_range(code: &str, name: &str) -> Option<(usize, usize, usize)> {
    let head = format!("fn {name}(");
    let start = code.find(&head)?;
    let line = code[..start].matches('\n').count() + 1;
    let open = start + code[start..].find('{')?;
    let mut depth = 0usize;
    for (i, c) in code[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((line, open, open + i));
                }
            }
            _ => {}
        }
    }
    None
}

/// 本体の中の `needle` の行（1 始まり。ファイル全体の行番号）
fn line_of(view: &str, start: usize, end: usize, needle: &str) -> Option<usize> {
    let at = view[start..end].find(needle)?;
    Some(view[..start + at].matches('\n').count() + 1)
}

/// ① 駆動は 1 ペインの判断を `step_pane` に任せ、自前で判断・破棄しない。
/// ② 見回りの生死は有効なペインが無くても残す（空で抜ける前に `mark_run`）
fn check_driver(file: &str, src: &str) -> Vec<String> {
    let code = code_view::code_view(src);
    let mut out = Vec::new();
    let Some((line, start, end)) = fn_range(&code, "drive_limit_autoresume") else {
        return vec![format!(
            "{file}:1 — fn drive_limit_autoresume が見つからない（改名したら番犬も直す）"
        )];
    };
    let body = &code[start..end];
    if !body.contains("step_pane(") {
        out.push(format!(
            "{file}:{line} — 駆動が 1 ペインの判断 `step_pane` を通っていない（#2928: 単体テストの通る \
             1 実装を外すと、告知が消えた tick の破棄・上限の無い静止待ちへ本番だけ戻る）"
        ));
    }
    for (needle, why) in [
        (
            "limit_resume::decide(",
            "駆動が判断を自前で呼んでいる（`step_pane` の 1 実装と食い違う）",
        ),
        (
            ".limit_resume.remove(",
            "駆動が追跡を自前で捨てている（#2928: 告知が見えない tick で試行 0 回のエピソードを記録なしに捨てた形）",
        ),
    ] {
        if let Some(at) = line_of(&code, start, end, needle) {
            out.push(format!("{file}:{at} — {why}"));
        }
    }
    let mark = body.find("limit_patrol.mark_run(");
    let empty = body.find("targets.is_empty()");
    match (mark, empty) {
        (Some(m), Some(e)) if m < e => {}
        _ => out.push(format!(
            "{file}:{line} — 見回りの生死（`limit_patrol.mark_run`）を有効なペインの有無より前に残していない \
             （#2928: 状態照会で見回りが止まっているかを読めなくなる）"
        )),
    }
    // ③ 判断の結論は再開予定の後の見送りを記録へ渡す
    match fn_range(&code, "settle") {
        Some((line, start, end)) if !code[start..end].contains("hold_record(") => out.push(format!(
            "{file}:{line} — 判断の結論 `settle` が見送りを記録へ渡していない（#2928: なぜ撃たなかったかが残らない）"
        )),
        Some(_) => {}
        None => out.push(format!(
            "{file}:1 — fn settle が見つからない（改名したら番犬も直す）"
        )),
    }
    out
}

/// ④ `supervisor status` と `limit-resume` の応答が見回りの生死を載せる
fn check_dispatch(file: &str, src: &str) -> Vec<String> {
    // 本体の範囲はコードだけの眺めで決め（文字列の中の波括弧に惑わされない）、
    // 応答のキー（文字列）はコメントだけを潰した眺めの同じ範囲で探す（バイト長は同じ）
    let code = code_view::code_view(src);
    let with_literals = code_view::without_comments(src);
    let mut out = Vec::new();
    for (name, needle) in [
        (
            "dispatch_orchestrator_supervisor",
            "\"limit_resume_patrol\"",
        ),
        ("limit_resume_list", "limit_resume_patrol()"),
    ] {
        match fn_range(&code, name) {
            Some((line, start, end)) if !with_literals[start..end].contains(needle) => {
                out.push(format!(
                    "{file}:{line} — fn {name} の応答に見回りの生死（{needle}）が無い \
                     （#2928: `mode: auto` と出るのに動いていないことに気付けない）"
                ))
            }
            Some(_) => {}
            None => out.push(format!(
                "{file}:1 — fn {name} が見つからない（改名したら番犬も直す）"
            )),
        }
    }
    out
}

#[test]
fn 駆動は1ペインの判断の1実装を通り見送りを記録する() {
    let v = check_driver(DRIVER, &read(DRIVER));
    assert!(v.is_empty(), "{}", v.join("\n"));
}

#[test]
fn 状態照会は見回りの生死を載せる() {
    let v = check_dispatch(DISPATCH, &read(DISPATCH));
    assert!(v.is_empty(), "{}", v.join("\n"));
}

/// 現行ソースから作り直した注入が、それぞれ file:line で名指しされる
#[test]
fn 逆戻りを名指しできる() {
    let named = |v: &[String], file: &str| v.iter().any(|m| m.starts_with(&format!("{file}:")));
    let driver = read(DRIVER);
    let injections: [(&str, &str, &str); 4] = [
        // ① 1 実装を外す
        (
            "let step = step_pane(&mut self.limit_resume, pane, now, &obs, &mut input, legacy);",
            "let step = PaneStep::default(); let _ = (&obs, &mut input, legacy);",
            "① step_pane を外す",
        ),
        // ① 駆動が自前で捨てる
        (
            "let Some(action) = step.action else {",
            "if obs.observed.is_none() { self.limit_resume.remove(&pane); }\n            let Some(action) = step.action else {",
            "① 駆動が追跡を捨てる",
        ),
        // ② 生死を空で抜けた後に残す
        (
            "if let Some(gap) = self.limit_patrol.mark_run(patrol_now) {",
            "if let Some(gap) = None::<i64> {",
            "② mark_run を外す",
        ),
        // ③ 見送りを記録しない
        (
            "tracker.hold_record(decision, now).into_iter().collect()",
            "{ let _ = now; Vec::new() }",
            "③ hold_record を外す",
        ),
    ];
    for (from, to, label) in injections {
        assert!(driver.contains(from), "{label}: 注入元が現行ソースに無い");
        let injected = driver.replacen(from, to, 1);
        let v = check_driver(DRIVER, &injected);
        assert!(named(&v, DRIVER), "{label} の注入を名指せない: {v:?}");
    }
    // ④ 応答から落とす
    let dispatch = read(DISPATCH);
    for (from, label) in [
        (
            "                \"limit_resume_patrol\": patrol,\n",
            "④ supervisor status",
        ),
        (
            "    v[\"patrol\"] = json!(host.limit_resume_patrol());\n    v\n}",
            "④ limit-resume の一覧",
        ),
    ] {
        assert!(dispatch.contains(from), "{label}: 注入元が現行ソースに無い");
        let to = if from.ends_with("v\n}") {
            "    v\n}"
        } else {
            ""
        };
        let injected = dispatch.replacen(from, to, 1);
        let v = check_dispatch(DISPATCH, &injected);
        assert!(named(&v, DISPATCH), "{label} の注入を名指せない: {v:?}");
    }
}
