//! **#3050 の番犬**: 会話ログ（claude の transcript・codex の rollout・agy の会話ログ）を読む所が、
//! UTF-8 でない行で読みを打ち切る形へ戻らないようにする。
//!
//! ## 何が起きていたのか
//!
//! 会話ログの読みは `BufReader::lines().map_while(Result::ok)` で行を回していた。`lines()` は UTF-8 でない行で
//! `Err` を返し、`map_while` はそこで**読み全体を止める**。claude が多バイト文字の途中で落ちて書きかけの行が
//! 残り、次の起動がその後ろへ追記すると、MCP `tako_remote_messages`・スマホ・GUI のチャット・会話カタログの
//! 見出し・ctx の分子・report の本文が壊れた行より後ろを 1 行も見なくなる。公式リンクの走査（`read_line`）は
//! 読み位置が壊れた行の頭に止まり続け、送達の確認と codex / agy の会話ログ（`std::fs::read_to_string`）は
//! 1 バイトでも UTF-8 でなければファイル全体を読めなかった。#3050 で、行の読み方を 1 実装
//! （`transcript_lines`。改行のバイトで区切り、UTF-8 でないバイトは U+FFFD へ直す）へ寄せた。
//!
//! ## ここで止めるもの
//!
//! 1. [`読み手はすべて行の読みの1実装を通る`] — 読み手（[`READERS`]）の本体に 1 実装の呼び出しがあり、
//!    打ち切る形（[`TRUNCATING`]・`BufReader` を作って `.lines()` で回す形）が無いこと。無ければ file:line で名指す
//! 2. [`読み手のファイルに打ち切る形を書かない`] — 読み手のファイル（[`READER_FILES`]）の製品のコードに
//!    `lines().map_while(` / `.read_line(` が無いこと
//! 3. [`末尾読みは窓より前をutf8として検査しない`] — `transcript_tail.rs` の製品のコードに `from_utf8(` が無い
//!    （#3042 が入れた窓より前の検査を戻さない）。`read_tail_with` は #3050 の A/B の門を窓の読みより前に持つ
//! 4. [`門は1か所`] — env の綴り（`TAKO_3050_LEGACY`）は製品のコードで定数の 1 か所だけ。門の本体は検証プロセスで
//!    なければ env を読まない
//! 5. [`修正前の形を名指しできる`] — 注入（読み手を修正前の形へ戻す・窓より前の検査を戻す・綴りを 2 か所に書く）を
//!    1〜4 が file:line で名指す
//!
//! ## 相方
//!
//! 読み方そのもの（打ち切らない・JSON として読める壊れた行は U+FFFD で出る・読めない行はその行だけ飛ぶ・
//! A/B で修正前へ戻る）は `transcript_lines.rs` と各読み手の単体テスト、末尾読みの応答の一致は
//! `transcript_tail.rs` のランダム化（UTF-8 でない行を含む会話も作る）、実経路と計測は
//! `scripts/test-transcript-nonutf8-3050.sh`。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

const LINES: &str = "crates/tako-control/src/transcript_lines.rs";
const TRANSCRIPT: &str = "crates/tako-control/src/transcript.rs";
const TAIL: &str = "crates/tako-control/src/transcript_tail.rs";
const PEER: &str = "crates/tako-control/src/peer_messaging.rs";
const LINK: &str = "crates/tako-control/src/claude_remote_link.rs";
const CODEX: &str = "crates/tako-control/src/codex_session.rs";
const AGY: &str = "crates/tako-control/src/agy_session.rs";

/// 製品のコードの範囲
const ROOTS: &[&str] = &[
    "crates/tako-control/src",
    "crates/tako-core/src",
    "crates/tako-app/src",
    "crates/tako-cli/src",
];

/// 会話ログを読む所
struct Reader {
    file: &'static str,
    /// 範囲の頭（原文で探す。ちょうど 1 か所）。範囲はその後ろの最初の `{` の対応まで
    anchor: &'static str,
    what: &'static str,
}

const READERS: &[Reader] = &[
    Reader {
        file: TRANSCRIPT,
        anchor: "pub fn last_context_usage_at(",
        what: "ctx の分子（末尾に usage が無いときの全走査。#1021）",
    },
    Reader {
        file: TRANSCRIPT,
        anchor: "pub fn first_assistant_model_at(",
        what: "実際に使われたモデル（#1638）",
    },
    Reader {
        file: TRANSCRIPT,
        anchor: "pub fn first_user_text_at(",
        what: "会話カタログの見出し（#112）",
    },
    Reader {
        file: TRANSCRIPT,
        anchor: "pub fn last_assistant_texts_at(",
        what: "worker の report の本文",
    },
    Reader {
        file: TAIL,
        anchor: "fn full_read(",
        what: "会話の末尾の全行の読み（#3042）",
    },
    Reader {
        file: TAIL,
        anchor: "fn parse_lines(",
        what: "会話の末尾の窓の行（#3042）",
    },
    Reader {
        file: TAIL,
        anchor: "fn fold_prefix_then_events(",
        what: "会話の末尾の窓より前の流し読み（#3042）",
    },
    Reader {
        file: PEER,
        anchor: "fn poll(&mut self) -> Verification {",
        what: "peer 送達の確認（#790）",
    },
    Reader {
        file: LINK,
        anchor: "fn scan_source<",
        what: "公式リンクの走査（#1069）",
    },
    Reader {
        file: CODEX,
        anchor: "pub fn last_assistant_texts(",
        what: "codex の report の本文",
    },
    Reader {
        file: AGY,
        anchor: "pub fn last_agent_texts(",
        what: "agy の report の本文",
    },
    Reader {
        file: AGY,
        anchor: "fn read_tail(",
        what: "agy の会話ログの末尾（巨大なステップの全文読み）",
    },
];

/// 読み手の本体に要る呼び出し（どれか 1 つ）
const VIA: &[&str] = &[
    "transcript_lines::lines(",
    "transcript_lines::read_to_string(",
    "transcript_lines::read_bytes(",
    "transcript_lines::decode_line(",
];

/// UTF-8 でない行で読みを打ち切る（ファイル全体を読めない）形
const TRUNCATING: &[&str] = &[
    "map_while(",
    ".read_line(",
    "fs::read_to_string(",
    "BufRead::lines(",
    "String::from_utf8(",
    "str::from_utf8(",
];

/// 会話ログを読むファイル（製品のコードに打ち切る形を置かない）
const READER_FILES: &[&str] = &[TRANSCRIPT, TAIL, PEER, LINK, CODEX, AGY];

const LEGACY_SPELLING: &str = "\"TAKO_3050_LEGACY\"";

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
            let text = production_range::scan(&src).text;
            (rel, text)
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

/// `anchor` の本体の範囲（`(頭の位置, 本体の開き, 本体の閉じの次)`）。ちょうど 1 か所でなければ名指しの文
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

/// 1. 読み手の検査
fn reader_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for reader in READERS {
        let Some(text) = texts.get(reader.file) else {
            out.push(format!(
                "{}:1 が走査の範囲に無い（{}）",
                reader.file, reader.what
            ));
            continue;
        };
        let code = production_range::code_view::code_view(text);
        let (at, open, end) = match body_of(reader.file, text, &code, reader.anchor, reader.what) {
            Ok(range) => range,
            Err(problem) => {
                out.push(problem);
                continue;
            }
        };
        let body = &code[open..end];
        if !VIA.iter().any(|via| body.contains(via)) {
            out.push(format!(
                "{}:{} {} が行の読みの 1 実装（`{}`）を通らない。UTF-8 でない行で読みを打ち切る形へ戻ると、\
                 壊れた行より後ろの会話を見なくなる（#3050）",
                reader.file,
                line_of(text, at),
                reader.what,
                VIA.join("` / `")
            ));
        }
        let mut bad: Vec<(usize, String)> = Vec::new();
        for form in TRUNCATING {
            for (i, _) in body.match_indices(form) {
                bad.push((open + i, format!("`{form}`")));
            }
        }
        // `BufReader` を作って `.lines()` で回す形（`BufRead::lines` は UTF-8 でない行で `Err` を返す）
        if body.contains("BufReader::new(") {
            for (i, _) in body.match_indices(".lines()") {
                bad.push((open + i, "`BufReader` の `.lines()`".to_string()));
            }
        }
        for (pos, form) in bad {
            out.push(format!(
                "{}:{} {} の中で {form} を使っている（UTF-8 でない行で読みを打ち切る・ファイル全体を読めない形。\
                 `transcript_lines` の 1 実装へ寄せる。#3050）",
                reader.file,
                line_of(text, pos),
                reader.what
            ));
        }
    }
    out
}

/// 2. 読み手のファイル全体の検査
fn file_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for file in READER_FILES {
        let Some(text) = texts.get(*file) else {
            out.push(format!("{file}:1 が走査の範囲に無い"));
            continue;
        };
        let code = production_range::code_view::code_view(text);
        for form in ["lines().map_while(", ".read_line("] {
            for (i, _) in code.match_indices(form) {
                out.push(format!(
                    "{file}:{} 会話ログを読むファイルで `{form}` を使っている（UTF-8 でない行で読みを打ち切る。\
                     `transcript_lines` の 1 実装へ寄せる。#3050）",
                    line_of(text, i)
                ));
            }
        }
    }
    out
}

/// 3. 末尾読み（#3042）の検査
fn tail_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(text) = texts.get(TAIL) else {
        return vec![format!("{TAIL}:1 が無い（末尾読みの 1 実装）")];
    };
    let code = production_range::code_view::code_view(text);
    for (i, _) in code.match_indices("from_utf8(") {
        out.push(format!(
            "{TAIL}:{} 末尾読みが UTF-8 の検査（`from_utf8(`）をしている。#3050 から全行の読みも UTF-8 でない行で\
             打ち切らないので、窓より前を検査する理由が無い（大きな会話で費用の大半だった）",
            line_of(text, i)
        ));
    }
    match body_of(
        TAIL,
        text,
        &code,
        "pub fn read_tail_with(",
        "末尾読みの入口",
    ) {
        Err(problem) => out.push(problem),
        Ok((at, open, end)) => {
            let body = &code[open..end];
            let gate = body.find("issue3050_legacy()");
            let window = body.find("read_open(");
            if !matches!((gate, window), (Some(g), Some(w)) if g < w) {
                out.push(format!(
                    "{TAIL}:{} `read_tail_with` が #3050 の A/B の門（`issue3050_legacy()`）を窓の読み（`read_open(`）より\
                     前に持たない（A/B で応答を修正前へ戻せない。窓の読みは打ち切りを再現しない）",
                    line_of(text, at)
                ));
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
            "A/B の env の綴り {LEGACY_SPELLING} が製品のコードに {} か所ある（定数 `transcript_lines::LEGACY_ENV` の \
             1 か所だけにする。#3050）: {}",
            spelled.len(),
            spelled.join(" / ")
        ));
    }
    match texts.get(LINES) {
        None => out.push(format!("{LINES}:1 が無い（行の読みの 1 実装）")),
        Some(text) => {
            let code = production_range::code_view::code_view(text);
            match body_of(LINES, text, &code, "fn legacy_in(", "門の本体") {
                Err(problem) => out.push(problem),
                Ok((at, open, end)) => {
                    let body = &code[open..end];
                    let guard = body.find("if !verification");
                    let read = body.find("env::var(");
                    if !matches!((guard, read), (Some(g), Some(r)) if g < r) {
                        out.push(format!(
                            "{LINES}:{} 門の本体が検証プロセスかを確かめる前に env を読む（本番の GUI・daemon・CLI で \
                             A/B が効いてしまう。#3050）",
                            line_of(text, at)
                        ));
                    }
                }
            }
            match body_of(LINES, text, &code, "pub fn issue3050_legacy(", "門") {
                Err(problem) => out.push(problem),
                Ok((at, open, end)) => {
                    if !code[open..end].contains("is_verification_process()") {
                        out.push(format!(
                            "{LINES}:{} 門が検証プロセスの判定（`is_verification_process()`）を通らない（#3050）",
                            line_of(text, at)
                        ));
                    }
                }
            }
        }
    }
    out
}

fn all_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = reader_problems(texts);
    out.extend(file_problems(texts));
    out.extend(tail_problems(texts));
    out.extend(gate_problems(texts));
    out
}

#[test]
fn 読み手はすべて行の読みの1実装を通る() {
    let problems = reader_problems(&production(&[]));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn 読み手のファイルに打ち切る形を書かない() {
    let problems = file_problems(&production(&[]));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn 末尾読みは窓より前をutf8として検査しない() {
    let problems = tail_problems(&production(&[]));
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
    // (a) 見出しの読みを修正前の `lines().map_while(Result::ok)` へ戻す
    let transcript = original(TRANSCRIPT);
    let injected = inject(
        &transcript,
        "    for line in crate::transcript_lines::lines(std::io::BufReader::new(file)) {\n        let Ok(obj) = serde_json::from_str::<Value>(&line) else {",
        "    for line in std::io::BufRead::lines(std::io::BufReader::new(file)).map_while(Result::ok) {\n        let Ok(obj) = serde_json::from_str::<Value>(&line) else {",
    );
    assert_names(
        TRANSCRIPT,
        &injected,
        "pub fn first_user_text_at(",
        "行の読みの 1 実装",
    );
    assert_names(
        TRANSCRIPT,
        &injected,
        "    for line in std::io::BufRead::lines(",
        "`map_while(`",
    );

    // (b) 末尾読みの全行の読みを修正前へ戻す（`BufReader` の `.lines()` + `map_while`）
    let tail = original(TAIL);
    let injected = inject(
        &tail,
        "    normalize_lines(crate::transcript_lines::lines(BufReader::new(file)), tail)\n",
        "    normalize_lines(BufReader::new(file).lines().map_while(Result::ok), tail)\n",
    );
    assert_names(TAIL, &injected, "fn full_read(", "行の読みの 1 実装");
    assert_names(
        TAIL,
        &injected,
        "    normalize_lines(BufReader::new(file).lines()",
        "会話ログを読むファイルで `lines().map_while(`",
    );
    assert_names(
        TAIL,
        &injected,
        "    normalize_lines(BufReader::new(file).lines()",
        "`BufReader` の `.lines()`",
    );

    // (c) 窓より前の流し読みを `prefix.lines()` で回す形へ戻す
    let injected = inject(
        &tail,
        "    let mut lines = crate::transcript_lines::lines(prefix);\n    for line in lines.by_ref() {\n        fold.apply(line_event(&line));\n    }\n    if lines.stopped().is_some() {\n        return fold.finish();\n    }\n",
        "    for line in std::io::BufRead::lines(prefix) {\n        let Ok(line) = line else {\n            return fold.finish();\n        };\n        fold.apply(line_event(&line));\n    }\n",
    );
    assert_names(
        TAIL,
        &injected,
        "fn fold_prefix_then_events(",
        "行の読みの 1 実装",
    );

    // (d) 窓より前の UTF-8 の検査を戻す
    let injected = inject(
        &tail,
        "        if let Some(messages) = settle(&window.events, tail) {\n",
        "        if let Some(messages) = settle(&window.events, tail).filter(|_| std::str::from_utf8(&window.head).is_ok()) {\n",
    );
    assert_names(
        TAIL,
        &injected,
        "if let Some(messages) = settle(&window.events, tail).filter(",
        "UTF-8 の検査",
    );

    // (e) #3050 の A/B の門を外す（窓の読みが打ち切りを再現しないので A/B が効かない）
    let injected = inject(
        &tail,
        "    if issue3042_legacy() || crate::transcript_lines::issue3050_legacy() {\n",
        "    if issue3042_legacy() {\n",
    );
    assert_names(TAIL, &injected, "pub fn read_tail_with(", "A/B の門");

    // (f) 公式リンクの走査を `read_line` へ戻す
    let link = original(LINK);
    let injected = inject(
        &link,
        "        let read = match reader.read_until(b'\\n', &mut raw) {\n",
        "        let read = match reader.read_line(&mut String::new()) {\n",
    );
    assert_names(
        LINK,
        &injected,
        "        let read = match reader.read_line(",
        "`.read_line(`",
    );

    // (g) 送達の確認・codex / agy の会話ログを `std::fs::read_to_string` へ戻す
    let peer = original(PEER);
    let injected = inject(
        &peer,
        "        let Ok(raw) = crate::transcript_lines::read_bytes(path) else {\n",
        "        let Ok(raw) = std::fs::read_to_string(path).map(String::into_bytes) else {\n",
    );
    assert_names(
        PEER,
        &injected,
        "fn poll(&mut self) -> Verification {",
        "行の読みの 1 実装",
    );
    assert_names(
        PEER,
        &injected,
        // 同じファイルの会話ログでない読み（peer の鍵ファイル）にも `let Ok(raw) = std::fs::read_to_string(` が
        // あるので、注入した行だけに当たる字面で探す
        "        let Ok(raw) = std::fs::read_to_string(path).map(String::into_bytes)",
        "`fs::read_to_string(`",
    );
    let codex = original(CODEX);
    let injected = inject(
        &codex,
        "    let text = crate::transcript_lines::read_to_string(&path)\n        .map_err(|e| format!(\"codex",
        "    let text = std::fs::read_to_string(&path)\n        .map_err(|e| format!(\"codex",
    );
    assert_names(
        CODEX,
        &injected,
        "    let text = std::fs::read_to_string(&path)\n        .map_err(|e| format!(\"codex",
        "`fs::read_to_string(`",
    );
    let agy = original(AGY);
    let injected = inject(
        &agy,
        "        return crate::transcript_lines::read_to_string(path).ok();\n",
        "        return std::fs::read_to_string(path).ok();\n",
    );
    assert_names(
        AGY,
        &injected,
        "        return std::fs::read_to_string(path).ok();",
        "`fs::read_to_string(`",
    );

    // (h) env の綴りを門の外にもう 1 か所書く・門が検証プロセスの判定の前に env を読む
    let lines = original(LINES);
    let injected = inject(
        &lines,
        "fn legacy_in(verification: bool) -> bool {\n",
        "fn legacy_in(verification: bool) -> bool {\n    let _ = std::env::var(\"TAKO_3050_LEGACY\");\n",
    );
    let problems = gate_problems(&production(&[(LINES, &injected)]));
    assert!(
        problems
            .iter()
            .any(|p| p.contains(LEGACY_SPELLING) && p.contains("2 か所")),
        "env の綴りを 2 か所に書いた注入を名指ししない: {problems:#?}"
    );
    assert_names(LINES, &injected, "fn legacy_in(", "env を読む");
}
