//! **#3042 の番犬**: 会話ログ（claude の transcript `.jsonl`）の末尾を返す読みが、すべて末尾読みの 1 実装
//! （`transcript_tail::read_tail`）を通るようにする。
//!
//! ## 何が起きていたのか
//!
//! MCP `tako_remote_messages`・スマホの `/api/sessions/<id>/messages`・CLI `tako remote messages`・
//! GUI モードのチャットは、会話ファイルを**先頭から全行読み、全行を JSON として解析してから**末尾 `tail` 件を
//! 残していた（`normalize_lines`）。100 MB の会話で 1 回 約 2.4 秒（debug）かかり、本番の手元の会話は
//! 最大 263 MB ある。#3042 で、応答が全行の読みとバイト一致する形のまま末尾の窓だけを畳む
//! `transcript_tail::read_tail` を足し、入口をすべてそこへ寄せた。
//!
//! ## ここで止めるもの
//!
//! 1. [`入口はすべて末尾読みの1実装を通る`] — 入口（[`ENTRIES`]）の範囲に寄せ先の呼び出しがあり、その場で
//!    全行を読む形（[`FULL_READ`]）が無いこと。無ければ入口の頭の行を file:line で名指す
//! 2. [`全行の読みを組めるのは1実装の中だけ`] — 製品のコードで `normalize_lines(` / `Fold::new(` /
//!    `line_event(` を呼ぶのは `transcript.rs` の `normalize_lines` の本体と `transcript_tail.rs` だけ。
//!    ほかで組めば、その呼び出しの行を file:line で名指す
//! 3. [`末尾読みの門は1か所`] — `read_tail_with` が A/B の門 `issue3042_legacy()` の外で窓の読み
//!    （`read_open(`）へ進み、env の綴り（`TAKO_3042_LEGACY`）は製品のコードで定数の 1 か所だけ
//! 4. [`修正前の形を名指しできる`] — 注入（入口を全行の読みへ戻す・別の関数で答える・門を常に立てる・
//!    綴りを 2 か所に書く）を 1〜3 が file:line で名指す
//!
//! ## 相方
//!
//! 応答の一致（境界の 4 つの形・UTF-8 でない行・ランダム化・A/B）は `transcript_tail.rs` の単体テスト、
//! 実経路（隔離 GUI・100 MB の架空の会話で MCP の応答までの時間を修正前 / A/B / 修正後で並べる・
//! 応答のバイト一致）は `scripts/test-transcript-tail-3042.sh`。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

const TRANSCRIPT: &str = "crates/tako-control/src/transcript.rs";
const TAIL: &str = "crates/tako-control/src/transcript_tail.rs";
const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";
const REMOTE: &str = "crates/tako-control/src/remote.rs";
const CLI: &str = "crates/tako-cli/src/main.rs";
const CHAT: &str = "crates/tako-app/src/chat_view.rs";

/// 製品のコードの範囲
const ROOTS: &[&str] = &[
    "crates/tako-control/src",
    "crates/tako-core/src",
    "crates/tako-app/src",
    "crates/tako-cli/src",
];

/// 会話ログの末尾を返す入口
struct Entry {
    file: &'static str,
    /// 範囲の頭（原文で探す。ちょうど 1 か所）。範囲はその後ろの最初の `{` の対応まで
    anchor: &'static str,
    /// 範囲の中に要る呼び出し（コードの眺めで探す。どれか 1 つ）
    needs: &'static [&'static str],
    what: &'static str,
}

const ENTRIES: &[Entry] = &[
    Entry {
        file: DISPATCH,
        anchor: "fn remote_messages_reply(",
        needs: &["transcript::read_messages_typed("],
        what: "MCP `tako_remote_messages`（同期の腕と background の腕の 1 実装）",
    },
    Entry {
        file: REMOTE,
        anchor: "p.ends_with(\"/messages\") =>",
        needs: &["transcript::read_messages_typed("],
        what: "スマホの `/api/sessions/<id>/messages`（remote daemon）",
    },
    Entry {
        file: CLI,
        anchor: "fn remote_messages(",
        needs: &["transcript::read_messages_typed("],
        what: "CLI `tako remote messages`",
    },
    Entry {
        file: CHAT,
        anchor: "fn load_chat_refresh(",
        needs: &["transcript::read_messages_at("],
        what: "GUI モードのチャット（2 秒ごとの読み直し）",
    },
    Entry {
        file: TRANSCRIPT,
        anchor: "pub fn read_messages_typed(",
        needs: &["transcript_tail::read_tail("],
        what: "`read_messages_typed`（MCP / スマホ / CLI の読み）",
    },
    Entry {
        file: TRANSCRIPT,
        anchor: "pub fn read_messages_at(",
        needs: &["transcript_tail::read_tail("],
        what: "`read_messages_at`（チャットの読み）",
    },
];

/// その場で全行を読む形（入口の範囲に出たら名指す）
const FULL_READ: &[&str] = &[
    "normalize_lines(",
    "BufReader::new(",
    "File::open(",
    "Fold::new(",
    "line_event(",
    ".lines()",
];

/// 全行の読みを組む部品（1 実装の外で呼んだら名指す）
const PARTS: &[&str] = &["normalize_lines(", "Fold::new(", "line_event("];

const LEGACY_SPELLING: &str = "\"TAKO_3042_LEGACY\"";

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

/// 1. 入口の検査（名指しの文の頭は `file:line`）
fn entry_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for entry in ENTRIES {
        let Some(text) = texts.get(entry.file) else {
            out.push(format!(
                "{}:1 が走査の範囲に無い（{}）",
                entry.file, entry.what
            ));
            continue;
        };
        let code = production_range::code_view::code_view(text);
        let hits: Vec<usize> = text.match_indices(entry.anchor).map(|(i, _)| i).collect();
        let at = match hits.as_slice() {
            [at] => *at,
            [] => {
                out.push(format!(
                    "{}:1 に `{}` が無い（{}。改名したなら番犬も追うこと）",
                    entry.file, entry.anchor, entry.what
                ));
                continue;
            }
            many => {
                out.push(format!(
                    "{}:{} `{}` が {} か所ある（{}）",
                    entry.file,
                    line_of(text, many[0]),
                    entry.anchor,
                    many.len(),
                    entry.what
                ));
                continue;
            }
        };
        let line = line_of(text, at);
        let Some(open) = code[at..].find('{').map(|o| at + o) else {
            out.push(format!(
                "{}:{line} `{}` の本体が無い",
                entry.file, entry.anchor
            ));
            continue;
        };
        let end = matching(code.as_bytes(), open);
        let body = &code[open..end];
        if !entry.needs.iter().any(|need| body.contains(need)) {
            out.push(format!(
                "{}:{line} {} が末尾読みの 1 実装（`{}`）を通らない。会話ファイルを先頭から全行読む形へ戻ると、\
                 100 MB の会話で 1 回 約 2.4 秒かかる（#3042）",
                entry.file,
                entry.what,
                entry.needs.join("` / `")
            ));
        }
        for bad in FULL_READ {
            for (i, _) in body.match_indices(bad) {
                out.push(format!(
                    "{}:{} {} の中で `{bad}` を使っている（その場で全行を読む形。末尾読みの 1 実装へ寄せる。#3042）",
                    entry.file,
                    line_of(text, open + i),
                    entry.what
                ));
            }
        }
    }
    out
}

/// 2. 全行の読みの部品を呼んでよい範囲（`(ファイル, 範囲の頭)`。頭が `None` ならファイル全体）
const PART_OWNERS: &[(&str, Option<&str>)] =
    &[(TRANSCRIPT, Some("pub fn normalize_lines(")), (TAIL, None)];

/// 1 実装の外でも呼んでよい呼び出し（`(ファイル, 呼び出しの引数に含まれる字面, 理由)`）。
/// 会話ファイルを読まない（メモリの行を正規化に通すだけ）ものに限る。足すときは理由を書く
const PART_EXCEPTIONS: &[(&str, &str, &str)] = &[(
    "crates/tako-app/src/main.rs",
    "raw_lines.into_iter()",
    "visual-test のチャット（#715）が架空の行をメモリで正規化に通して描画を確かめる。ファイルは読まない",
)];

/// `open`（`(` の位置）に対応する `)` の次の位置（コードの眺めで数える）
fn matching_paren(code: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, &b) in code.iter().enumerate().skip(open) {
        match b {
            b'(' => depth += 1,
            b')' => {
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

fn part_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for (rel, text) in texts {
        let code = production_range::code_view::code_view(text);
        // 呼んでよい範囲
        let mut allowed: Vec<(usize, usize)> = Vec::new();
        for (file, head) in PART_OWNERS {
            if file != rel {
                continue;
            }
            match head {
                None => allowed.push((0, code.len())),
                Some(head) => {
                    if let Some(at) = text.find(head) {
                        if let Some(open) = code[at..].find('{').map(|o| at + o) {
                            allowed.push((at, matching(code.as_bytes(), open)));
                        }
                    }
                }
            }
        }
        for part in PARTS {
            for (i, _) in code.match_indices(part) {
                // 定義（`fn normalize_lines(`）は呼び出しではない
                if code[..i].ends_with("fn ") {
                    continue;
                }
                // 識別子の途中（`my_normalize_lines(` 等）は別物
                if code[..i]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
                {
                    continue;
                }
                if allowed.iter().any(|(s, e)| (*s..*e).contains(&i)) {
                    continue;
                }
                let open = i + part.len() - 1;
                let args = &code[open..matching_paren(code.as_bytes(), open)];
                if PART_EXCEPTIONS
                    .iter()
                    .any(|(file, needle, _)| file == rel && args.contains(needle))
                {
                    continue;
                }
                out.push(format!(
                    "{rel}:{} `{part}` を末尾読みの 1 実装（`{TAIL}`）の外で呼んでいる。会話の末尾は \
                     `transcript::read_messages_typed` / `read_messages_at`（= `transcript_tail::read_tail`）で読む（#3042）",
                    line_of(text, i)
                ));
            }
        }
    }
    out
}

/// 3. 門と寄せ先
fn gate_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    match texts.get(TAIL) {
        None => out.push(format!("{TAIL}:1 が無い（末尾読みの 1 実装）")),
        Some(text) => {
            let code = production_range::code_view::code_view(text);
            match text.find("pub fn read_tail_with(") {
                None => out.push(format!("{TAIL}:1 に `pub fn read_tail_with(` が無い")),
                Some(at) => {
                    let open = at + code[at..].find('{').expect("本体がある");
                    let end = matching(code.as_bytes(), open);
                    let body = &code[open..end];
                    let line = line_of(text, at);
                    // 門の then 側は A/B（全行の読み）。窓の読みは門の外にある
                    // （#3050 の A/B `issue3050_legacy()` も同じ門の条件に並ぶ）
                    match body.find("if issue3042_legacy()") {
                        None => out.push(format!(
                            "{TAIL}:{line} `read_tail_with` に A/B の門 `if issue3042_legacy()` が無い（#3042）"
                        )),
                        Some(gate) => {
                            let gate_open = open + gate + body[gate..].find('{').expect("門の本体");
                            let gate_end = matching(code.as_bytes(), gate_open);
                            let after = &code[gate_end..end];
                            if !after.contains("read_open(") {
                                out.push(format!(
                                    "{TAIL}:{line} `read_tail_with` が門の外で窓の読み（`read_open(`）へ進まない = 常に全行を読む（#3042）"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    let mut spelled = Vec::new();
    for (rel, text) in texts {
        for (i, _) in text.match_indices(LEGACY_SPELLING) {
            spelled.push(format!("{rel}:{}", line_of(text, i)));
        }
    }
    if spelled.len() != 1 {
        out.push(format!(
            "A/B の env の綴り {LEGACY_SPELLING} が製品のコードに {} か所ある（定数 `transcript_tail::LEGACY_ENV` の \
             1 か所だけにする。#3042）: {}",
            spelled.len(),
            spelled.join(" / ")
        ));
    }
    out
}

fn all_problems(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = entry_problems(texts);
    out.extend(part_problems(texts));
    out.extend(gate_problems(texts));
    out
}

#[test]
fn 入口はすべて末尾読みの1実装を通る() {
    let problems = entry_problems(&production(&[]));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn 全行の読みを組めるのは1実装の中だけ() {
    let texts = production(&[]);
    // 空振りしていない: 1 実装の中には部品の呼び出しがある
    let tail = production_range::code_view::code_view(&texts[TAIL]);
    for part in PARTS {
        assert!(
            tail.contains(part),
            "{TAIL} に `{part}` が無い（走査が空振り）"
        );
    }
    let problems = part_problems(&texts);
    assert!(problems.is_empty(), "{problems:#?}");
    // 例外が空振りしていない（その呼び出しが消えたら例外も消す）
    for (file, needle, why) in PART_EXCEPTIONS {
        let code = production_range::code_view::code_view(&texts[*file]);
        assert!(
            code.contains("normalize_lines(") && code.contains(needle),
            "{file} の例外 `{needle}`（{why}）に当たる呼び出しが無い。消えたなら例外も消すこと"
        );
    }
}

#[test]
fn 末尾読みの門は1か所() {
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

/// 注入した本文で、`needle` を含む名指しが `file:line` で出るか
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
    const FULL: &str = "normalize_lines(std::io::BufRead::lines(std::io::BufReader::new(std::fs::File::open(\"x\").unwrap())).map_while(Result::ok), 30)";

    // (a) スマホの入口を全行の読みへ戻す: 入口の頭（範囲の頭の行）と、部品の呼び出しの行の両方を名指す
    let remote = original(REMOTE);
    let injected = inject(
        &remote,
        "match crate::transcript::read_messages_typed(&session_id, tail) {",
        &format!("match Ok::<_, crate::RemoteRefusal>(serde_json::json!({{ \"messages\": crate::transcript::{FULL} }})) {{"),
    );
    assert_names(
        REMOTE,
        &injected,
        "p.ends_with(\"/messages\") =>",
        "末尾読みの 1 実装",
    );
    assert_names(
        REMOTE,
        &injected,
        "crate::transcript::normalize_lines(",
        "）の外で呼んでいる",
    );

    // (b) MCP の入口が別の関数で答える（寄せ先を通らない）
    let dispatch = original(DISPATCH);
    let injected = inject(
        &dispatch,
        "    crate::transcript::read_messages_typed(session_id, tail.unwrap_or(30))\n        .map_err(crate::RemoteRefusal::operation)\n}",
        "    crate::transcript::read_messages_everything(session_id, tail.unwrap_or(30))\n        .map_err(crate::RemoteRefusal::operation)\n}",
    );
    assert_names(
        DISPATCH,
        &injected,
        "fn remote_messages_reply(",
        "末尾読みの 1 実装",
    );

    // (c) チャットの入口を全行の読みへ戻す
    let chat = original(CHAT);
    let injected = inject(
        &chat,
        "match tako_control::transcript::read_messages_at(path.as_path(), CHAT_TAIL) {",
        &format!("match Ok::<_, String>(tako_control::transcript::{FULL}) {{"),
    );
    assert_names(
        CHAT,
        &injected,
        "fn load_chat_refresh(",
        "末尾読みの 1 実装",
    );
    assert_names(
        CHAT,
        &injected,
        "tako_control::transcript::normalize_lines(",
        "）の外で呼んでいる",
    );

    // (d) CLI の入口
    let cli = original(CLI);
    let injected = inject(
        &cli,
        "    let result = tako_control::transcript::read_messages_typed(session_id, tail)\n",
        "    let result = tako_control::transcript::read_messages_everything(session_id, tail)\n",
    );
    assert_names(CLI, &injected, "fn remote_messages(", "末尾読みの 1 実装");

    // (e) `read_messages_at` の本体を #3042 より前の形へ戻す
    let transcript = original(TRANSCRIPT);
    let injected = inject(
        &transcript,
        "    crate::transcript_tail::read_tail(path, tail).map_err(|e| format!(\"transcript を開けない: {e}\"))\n",
        "    let file = std::fs::File::open(path).map_err(|e| format!(\"transcript を開けない: {e}\"))?;\n    let reader = std::io::BufReader::new(file);\n    Ok(normalize_lines(reader.lines().map_while(Result::ok), tail))\n",
    );
    assert_names(
        TRANSCRIPT,
        &injected,
        "pub fn read_messages_at(",
        "末尾読みの 1 実装",
    );
    assert_names(
        TRANSCRIPT,
        &injected,
        "    Ok(normalize_lines(reader",
        "`normalize_lines(` を使っている",
    );

    // (f) 門を常に立てる（窓の読みへ進まない）
    let tail = original(TAIL);
    let injected = inject(
        &tail,
        "    Ok(read_open(&mut file, tail, window))\n",
        "    Ok((full_read(&mut file, tail), TailPath::Legacy))\n",
    );
    assert_names(TAIL, &injected, "pub fn read_tail_with(", "窓の読み");

    // (g) env の綴りを門の外にもう 1 か所書く
    let injected = inject(
        &tail,
        "fn legacy_in(verification: bool) -> bool {\n",
        "fn legacy_in(verification: bool) -> bool {\n    let _ = std::env::var(\"TAKO_3042_LEGACY\");\n",
    );
    let problems = gate_problems(&production(&[(TAIL, &injected)]));
    assert!(
        problems
            .iter()
            .any(|p| p.contains(LEGACY_SPELLING) && p.contains("2 か所")),
        "env の綴りを 2 か所に書いた注入を名指ししない: {problems:#?}"
    );
}
