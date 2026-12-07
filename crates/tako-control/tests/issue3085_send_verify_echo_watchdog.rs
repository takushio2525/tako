//! **#3085 の番犬**: 送信の Enter の後の残りの確認が、画面で最も下のプロンプト記号の行をそのまま
//! 入力欄の残りと読む形へ戻らないようにする。
//!
//! ## 何が起きていたのか
//!
//! 改行つきの `tako_send_input` / `tako send` で Claude Code のスラッシュコマンド（`/resume`・`/effort`・
//! `/permissions`・`/login` ほか）を送ると、コマンドがローカルの窓を開く。送達確認（GUI の
//! `VerifySubmitted`・器越しの `deliver_via_tmux` の ⑤）は `claude_tui::input_residual` =
//! `input_line`（画面で最も下のプロンプト記号の行）を見ていたので、窓の上に残った打った行のエコー
//! `❯ /resume` を「入力欄に本文が残っている」と読み、開いた窓へ Enter を最大 4 回打ち込んでいた
//! （Enter は窓のカーソル行の確定 = 別の会話へ切り替わる・effort が確定する・Paste code へ空の Enter）。
//! #3085 で、Enter の**前**に入力欄の形（罫線に挟まれた行か）を控え、Enter の後はその形の入力欄でだけ
//! 残りを見る 1 実装（`claude_tui::residual_after_enter`）へ寄せた。
//!
//! ## ここで止めるもの
//!
//! 1. [`guiの送達フローはenterの前の形で残りを見る`] — tako-app の `VerifySubmitted` が
//!    `residual_after_enter(` を `flow.input_shape` とともに呼び、修正前の形（[`LEGACY_FORMS`]）を使わない。
//!    `WaitTextInInput` は送信の Enter（`session.write(`）より**前**に `input_box_shape(` で形を控える
//! 2. [`器越しの送達も同じ1実装で残りを見る`] — `deliver_via_tmux` の貼り付けの後が `residual_after_enter(` を
//!    通り、送信の Enter（`send_key(`）より前に `input_box_shape(` で形を控える。Enter の後に修正前の形を使わない
//! 3. [`判定の本体は罫線に挟まれた入力欄を見る`] — `residual_after_enter_with` が A/B の外では
//!    `framed_input_content(`（罫線に挟まれた入力欄）だけを見て、`residual_after_enter` が門を通る
//! 4. [`門は1か所`] — env の綴り（`TAKO_3085_LEGACY`）は製品のコードで定数の 1 か所だけ。門の本体は
//!    検証プロセスでなければ env を読まない
//! 5. [`修正前の形を名指しできる`] — 注入（1〜4 を修正前へ戻す）を file:line で名指す
//!
//! ## 相方
//!
//! 判定そのもの（Claude Code 2.1.323 の窓の写しで残りと読まない・ふつうの入力欄の残りは送り直す・A/B）は
//! `claude_tui.rs` の `issue3085_tests`、器越しの実キーの A/B は `issue3085_send_verify_echo_e2e.rs`、
//! 隔離 GUI の実経路は `scripts/test-send-verify-echo-3085.sh`。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

const APP: &str = "crates/tako-app/src/main.rs";
const TUI: &str = "crates/tako-control/src/claude_tui.rs";

/// 製品のコードの範囲（env の綴りを数える）
const ROOTS: &[&str] = &[
    "crates/tako-control/src",
    "crates/tako-core/src",
    "crates/tako-app/src",
    "crates/tako-cli/src",
];

/// Enter の後の確認に使ってはいけない、最も下のプロンプト記号の行をそのまま読む形
const LEGACY_FORMS: &[&str] = &[
    "input_residual(",
    "text_in_input(",
    "input_line(",
    "bottom_prompt_content(",
];

const LEGACY_SPELLING: &str = "\"TAKO_3085_LEGACY\"";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

/// `dirs` の `.rs` の相対パス（並びは固定）
fn rs_files(dirs: &[&str]) -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{dir:?} が読める: {e}"));
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push(path);
            }
        }
    }
    let root = workspace_root();
    let mut paths = Vec::new();
    for dir in dirs {
        walk(&root.join(dir), &mut paths);
    }
    paths.sort();
    paths
        .iter()
        .map(|p| {
            p.strip_prefix(&root)
                .expect("ワークスペースの中")
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

/// 製品のコード（テスト領域を空白へ潰した本文。行番号は保たれる = #1420）。`injected` で 1 ファイルだけ差し替える
fn production(injected: &[(&str, &str)]) -> BTreeMap<String, String> {
    rs_files(ROOTS)
        .into_iter()
        .map(|rel| {
            let src = match injected.iter().find(|(file, _)| *file == rel) {
                Some((_, text)) => text.to_string(),
                None => std::fs::read_to_string(workspace_root().join(&rel))
                    .unwrap_or_else(|e| panic!("{rel} が読める: {e}")),
            };
            (rel, production_range::scan(&src).text)
        })
        .collect()
}

/// 原文（注入の元）
fn original(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める: {e}"))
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

/// `anchor`（原文でちょうど 1 か所）の後ろの最初の `{` から、対応する `}` までの範囲
/// （`(頭の位置, 本体の開き, 本体の閉じの次)`）。ちょうど 1 か所でなければ名指しの文
fn body_of(
    file: &str,
    text: &str,
    code: &str,
    anchor: &str,
    what: &str,
) -> Result<(usize, usize, usize), String> {
    let hits: Vec<usize> = text.match_indices(anchor).map(|(i, _)| i).collect();
    let at = match hits.as_slice() {
        [at] => *at,
        [] => {
            return Err(format!(
                "{file}:1 に `{anchor}` が無い（{what}。改名したなら番犬も追うこと）"
            ))
        }
        many => {
            return Err(format!(
                "{file}:{} `{anchor}` が {} か所ある（{what}）",
                line_of(text, many[0]),
                many.len()
            ))
        }
    };
    let Some(open) = code[at..].find('{').map(|o| at + o) else {
        return Err(format!(
            "{file}:{} `{anchor}` の本体が無い",
            line_of(text, at)
        ));
    };
    Ok((at, open, matching(code.as_bytes(), open)))
}

/// `body`（コードの眺めの `base` から始まる範囲）の中の修正前の形を、原文の行で名指す
fn legacy_forms_in(file: &str, text: &str, body: &str, base: usize, what: &str) -> Vec<String> {
    let mut out = Vec::new();
    for form in LEGACY_FORMS {
        for (i, _) in body.match_indices(form) {
            // `input_residual(` は `residual_after_enter(` の一部ではないが、念のため識別子の頭で当てる
            let before = body[..i].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            out.push(format!(
                "{file}:{} {what}が `{form}` で残りを読んでいる（画面で最も下のプロンプト記号の行 = 窓の上の\
                 打った行のエコー `❯ /resume` を入力欄の残りと読み、開いた窓へ Enter を打ち込む形。\
                 `claude_tui::residual_after_enter` を通す。#3085）",
                line_of(text, base + i)
            ));
        }
    }
    out
}

/// 1. GUI の送達フロー
fn gui_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(text) = texts.get(APP) else {
        return vec![format!("{APP}:1 が走査の範囲に無い")];
    };
    let code = production_range::code_view::code_view(text);

    match body_of(
        APP,
        text,
        &code,
        "PromptFlowState::VerifySubmitted => {",
        "送達フローの Enter の後の確認",
    ) {
        Err(problem) => out.push(problem),
        Ok((at, open, end)) => {
            let body = &code[open..end];
            let flat: String = body.chars().filter(|c| !c.is_whitespace()).collect();
            if !flat
                .contains("claude_tui::residual_after_enter(&lines,&flow.prompt,flow.input_shape,")
                && !flat.contains(
                    "claude_tui::residual_after_enter(&lines,&flow.prompt,flow.input_shape)",
                )
            {
                out.push(format!(
                    "{APP}:{} `VerifySubmitted` が `claude_tui::residual_after_enter(&lines, &flow.prompt, \
                     flow.input_shape)` を通らない（Enter の前に入力欄だった形でだけ残りを見る 1 実装。#3085）",
                    line_of(text, at)
                ));
            }
            out.extend(legacy_forms_in(
                APP,
                text,
                body,
                open,
                "`VerifySubmitted`（送信の Enter の後の確認）",
            ));
        }
    }

    match body_of(
        APP,
        text,
        &code,
        "PromptFlowState::WaitTextInInput => {",
        "送達フローの貼り付けの反映待ち",
    ) {
        Err(problem) => out.push(problem),
        Ok((at, open, end)) => {
            let body = &code[open..end];
            let shape = body.find("flow.input_shape = claude_tui::input_box_shape(");
            let enter = body.find("session.write(");
            if !matches!((shape, enter), (Some(s), Some(e)) if s < e) {
                out.push(format!(
                    "{APP}:{} `WaitTextInInput` が送信の Enter（`session.write(`）より前に \
                     `flow.input_shape = claude_tui::input_box_shape(` で入力欄の形を控えていない \
                     （Enter の後の確認が形を知らず、修正前の判定へ落ちる。#3085）",
                    line_of(text, at)
                ));
            }
        }
    }
    out
}

/// 2. 器越しの送達
fn tmux_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(text) = texts.get(TUI) else {
        return vec![format!("{TUI}:1 が走査の範囲に無い")];
    };
    let code = production_range::code_view::code_view(text);
    let (at, open, end) =
        match body_of(TUI, text, &code, "pub fn deliver_via_tmux(", "器越しの送達") {
            Ok(range) => range,
            Err(problem) => return vec![problem],
        };
    let body = &code[open..end];
    // 貼り付けから後ろ（Enter 単独送達 #95 の枝は貼り付けの前で返るので含まない）
    let Some(paste) = body.find("tako_core::tmux::paste_text(") else {
        return vec![format!(
            "{TUI}:{} `deliver_via_tmux` に貼り付け（`tako_core::tmux::paste_text(`）が無い（番犬も追うこと）",
            line_of(text, at)
        )];
    };
    let after_paste = &body[paste..];
    let shape = after_paste.find("input_box_shape(");
    let enter = after_paste.find("send_key(");
    if !matches!((shape, enter), (Some(s), Some(e)) if s < e) {
        out.push(format!(
            "{TUI}:{} `deliver_via_tmux` が送信の Enter（`send_key(`）より前に `input_box_shape(` で入力欄の形を\
             控えていない（#3085）",
            line_of(text, open + paste)
        ));
    }
    let Some(enter) = enter else {
        return out;
    };
    let after_enter = &after_paste[enter..];
    if !after_enter.contains("residual_after_enter(&lines, text, shape_before_enter)") {
        out.push(format!(
            "{TUI}:{} `deliver_via_tmux` の Enter の後の確認が `residual_after_enter(&lines, text, \
             shape_before_enter)` を通らない（GUI の送達フローと同じ 1 実装。#3085）",
            line_of(text, open + paste + enter)
        ));
    }
    out.extend(legacy_forms_in(
        TUI,
        text,
        after_enter,
        open + paste + enter,
        "`deliver_via_tmux` の送信の Enter の後の確認",
    ));
    out
}

/// 3. 判定の本体
fn judge_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(text) = texts.get(TUI) else {
        return vec![format!("{TUI}:1 が走査の範囲に無い")];
    };
    let code = production_range::code_view::code_view(text);
    let checks: &[(&str, &str, &str)] = &[
        (
            "pub fn residual_after_enter(",
            "issue3085_legacy()",
            "A/B の門（`issue3085_legacy()`）を通らない",
        ),
        (
            "pub fn residual_after_enter_with(",
            "framed_input_content(",
            "罫線に挟まれた入力欄（`framed_input_content(`）を見ない",
        ),
        (
            "fn framed_input_content(",
            "framed_prompt_at(",
            "入力欄の枠の判定（`framed_prompt_at(`）を通らない",
        ),
        (
            "pub fn input_box_shape(",
            "framed_prompt_at(",
            "入力欄の枠の判定（`framed_prompt_at(`）を通らない",
        ),
    ];
    for (anchor, needle, problem) in checks {
        match body_of(TUI, text, &code, anchor, "残りの判定") {
            Err(p) => out.push(p),
            Ok((at, open, end)) => {
                if !code[open..end].contains(needle) {
                    out.push(format!(
                        "{TUI}:{} `{}` が{problem}（#3085）",
                        line_of(text, at),
                        anchor.trim_end_matches('(')
                    ));
                }
            }
        }
    }
    out
}

/// 4. 門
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
             `claude_tui::ISSUE3085_LEGACY_ENV` の 1 か所だけにする。#3085）: {}",
            spelled.len(),
            spelled.join(" / ")
        ));
    }
    let Some(text) = texts.get(TUI) else {
        out.push(format!("{TUI}:1 が無い"));
        return out;
    };
    let code = production_range::code_view::code_view(text);
    match body_of(TUI, text, &code, "fn issue3085_legacy_in(", "門の本体") {
        Err(problem) => out.push(problem),
        Ok((at, open, end)) => {
            let body = &code[open..end];
            let guard = body.find("if !verification");
            let read = body.find("env::var(");
            if !matches!((guard, read), (Some(g), Some(r)) if g < r) {
                out.push(format!(
                    "{TUI}:{} 門の本体が検証プロセスかを確かめる前に env を読む（本番の GUI・daemon・CLI で \
                     A/B が効いてしまう。#3085）",
                    line_of(text, at)
                ));
            }
        }
    }
    match body_of(TUI, text, &code, "pub fn issue3085_legacy(", "門") {
        Err(problem) => out.push(problem),
        Ok((at, open, end)) => {
            if !code[open..end].contains("is_verification_process()") {
                out.push(format!(
                    "{TUI}:{} 門が検証プロセスの判定（`is_verification_process()`）を通らない（#3085）",
                    line_of(text, at)
                ));
            }
        }
    }
    out
}

fn all_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = gui_problems(texts);
    out.extend(tmux_problems(texts));
    out.extend(judge_problems(texts));
    out.extend(gate_problems(texts));
    out
}

#[test]
fn guiの送達フローはenterの前の形で残りを見る() {
    let problems = gui_problems(&production(&[]));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn 器越しの送達も同じ1実装で残りを見る() {
    let problems = tmux_problems(&production(&[]));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn 判定の本体は罫線に挟まれた入力欄を見る() {
    let problems = judge_problems(&production(&[]));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn 門は1か所() {
    let problems = gate_problems(&production(&[]));
    assert!(problems.is_empty(), "{problems:#?}");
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
fn assert_names(file: &str, injected: &str, marker: &str, needle: &str) {
    let at = injected.find(marker).expect("注入した行がある");
    let line = line_of(injected, at);
    let problems = all_problems(&production(&[(file, injected)]));
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with(&format!("{file}:{line} ")) && p.contains(needle)),
        "注入（{file}:{line} `{marker}`）が `{needle}` で名指しされない: {problems:#?}"
    );
}

#[test]
fn 修正前の形を名指しできる() {
    // (a) GUI の VerifySubmitted を修正前の `input_residual`（最も下のプロンプト記号の行）へ戻す
    let app = original(APP);
    let injected = inject(
        &app,
        "                            claude_tui::residual_after_enter(&lines, &flow.prompt, flow.input_shape)\n",
        "                            claude_tui::input_residual(&lines, &flow.prompt)\n",
    );
    assert_names(
        APP,
        &injected,
        "claude_tui::input_residual(&lines, &flow.prompt)",
        "`input_residual(`",
    );
    assert_names(
        APP,
        &injected,
        "PromptFlowState::VerifySubmitted => {",
        "residual_after_enter",
    );

    // (b) `input_line` の最下行をそのまま残りの判定に使う（修正前の中身を直書き）
    let injected = inject(
        &app,
        "                            claude_tui::residual_after_enter(&lines, &flow.prompt, flow.input_shape)\n",
        "                            claude_tui::input_line(&lines).is_some_and(|c| c.contains(claude_tui::prompt_head(&flow.prompt).as_str()))\n",
    );
    assert_names(
        APP,
        &injected,
        "claude_tui::input_line(&lines).is_some_and(|c| c.contains(",
        "`input_line(`",
    );

    // (c) Enter の前に形を控えない
    let injected = inject(
        &app,
        "                    if reflected || timed_out {\n                        flow.input_shape = claude_tui::input_box_shape(&lines);\n                    }\n",
        "",
    );
    assert_names(
        APP,
        &injected,
        "PromptFlowState::WaitTextInInput => {",
        "入力欄の形を控えていない",
    );

    // (d) 器越しの ⑤ を修正前の `input_residual` へ戻す
    let tui = original(TUI);
    let injected = inject(
        &tui,
        "        if !residual_after_enter(&lines, text, shape_before_enter) {\n",
        "        if !input_residual(&lines, text) {\n",
    );
    assert_names(
        TUI,
        &injected,
        "        if !input_residual(&lines, text) {",
        "`input_residual(`",
    );
    assert_names(
        TUI,
        &injected,
        "    tako_core::tmux::send_key(socket, session, \"Enter\")?;\n\n    // ⑤",
        "residual_after_enter",
    );

    // (e) 判定の本体が罫線に挟まれた入力欄を見ず、最も下のプロンプト記号の行へ戻る
    let injected = inject(
        &tui,
        "    framed_input_content(lines).is_some_and(|content| content_holds_prompt(content, prompt))\n",
        "    input_line(lines).is_some_and(|content| content_holds_prompt(content, prompt))\n",
    );
    assert_names(
        TUI,
        &injected,
        "pub fn residual_after_enter_with(",
        "`framed_input_content(`",
    );

    // (f) env の綴りを門の外にもう 1 か所書く・門が検証プロセスの判定の前に env を読む
    let injected = inject(
        &tui,
        "fn issue3085_legacy_in(verification: bool) -> bool {\n",
        "fn issue3085_legacy_in(verification: bool) -> bool {\n    let _ = std::env::var(\"TAKO_3085_LEGACY\");\n",
    );
    let problems = gate_problems(&production(&[(TUI, &injected)]));
    assert!(
        problems
            .iter()
            .any(|p| p.contains(LEGACY_SPELLING) && p.contains("2 か所")),
        "env の綴りを 2 か所に書いた注入を名指ししない: {problems:#?}"
    );
    assert_names(TUI, &injected, "fn issue3085_legacy_in(", "env を読む");
}
