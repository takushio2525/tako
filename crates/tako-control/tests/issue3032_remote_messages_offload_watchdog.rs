//! **#3032 の番犬**: MCP `tako_remote_messages`（会話ログの末尾の正規化）が、GUI の UI スレッドで会話ファイル
//! （claude の transcript `.jsonl`）を読まないようにする。
//!
//! ## 何が起きていたのか
//!
//! `Request::RemoteMessages` は `prepare_offload` に腕が無く、GUI の IPC の受け口は UI スレッドの同期の
//! `dispatch` で答えていた。その腕は `transcript::read_messages_typed` で会話の所在を設定 dir ごとに走査し
//! （`read_dir`）、ファイルを先頭から全行読み、**全行を JSON として解析してから**末尾 `tail` 件を残す
//! （`normalize_lines`）。隔離 GUI に 100 MB の架空の会話を置くと `dispatch:RemoteMessages が 1617ms`、
//! 最中の `tako list` が最大 1.6 秒待たされた（基準 9ms。本番の手元の会話は最大 263 MB）。
//!
//! #2956 の番犬（`issue2956_setup_dispatch_offload_watchdog.rs`）は同期の腕から**外部プロセス**の葉へ届く形を
//! 名指すが、ファイルの読みは葉ではない（全体の葉にすると同期の腕の小さな設定の読みまで名指してしまう）ので、
//! この腕は緑のままだった。ここはこの要求に絞ってファイルの読みを葉として見る。
//!
//! ## ここで止めるもの
//!
//! 1. [`uiスレッドの段は会話ファイルを読まない`] — `Request::RemoteMessages` を UI スレッドで扱う段
//!    （`prepare_offload` に出す腕があればその腕・無ければ `dispatch_inner` の同期の腕）を入口に呼び出しを辿り
//!    （`common/call_graph.rs`）、ファイルの読みの葉（[`READ_LEAVES`]）へ届けば、腕の中で次の段を呼んだ行を
//!    file:line で名指す
//! 2. [`backgroundの腕と同期の腕は同じ関数で答える`] — 寄せ先を縛る: `prepare_offload` の腕が A/B の門
//!    `remote_messages_offload_legacy()` つきで `OffloadJob::RemoteMessages` を作り、`run_reply` と同期の腕が
//!    同じ `remote_messages_reply` で答え、読みはその関数の中にある。門の env の綴り（`TAKO_3032_LEGACY`）は
//!    製品のコードで定数の 1 か所だけ
//! 3. [`修正前の形を名指しできる`] — 注入（`prepare_offload` の腕を消す・準備の腕で読む・門を外す・
//!    background の腕が別の関数で答える・env の綴りを 2 か所に書く）を 1 / 2 が file:line で名指す
//!
//! ## 相方
//!
//! 実経路（隔離 GUI・100 MB の架空の会話で、MCP の最中の `tako list` の待ちと perf.log の
//! `dispatch:RemoteMessages` を修正前のバイナリ / A/B と並べる・応答のバイト一致）は
//! `scripts/test-remote-messages-offload-3032.sh`。background と同期の腕の応答の同値と A/B は dispatch.rs の
//! 単体テスト `issue3032_*`。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[path = "common/production_range.rs"]
mod production_range;

#[path = "common/call_graph.rs"]
mod call_graph;

const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";

/// 呼び出しを辿る範囲（#2956 の番犬と同じ）
const ROOTS: &[&str] = &["crates/tako-control/src", "crates/tako-core/src"];

/// env の綴りが 1 か所だけかを見る範囲（製品のコード全部）
const GATE_ROOTS: &[&str] = &[
    "crates/tako-control/src",
    "crates/tako-core/src",
    "crates/tako-app/src",
    "crates/tako-cli/src",
];

/// 辿らない集約点（要求ごとに UI スレッドか background かが分かれる）
const STOPS: &[&str] = &["dispatch", "dispatch_inner"];

/// 見る要求
const VARIANT: &str = "RemoteMessages";

/// 会話ファイルの読みの葉（`(綴り, 名指しの理由)`）
const READ_LEAVES: &[(&str, &str)] = &[
    ("File::open(", "ファイルを開く"),
    (
        "read_dir(",
        "ディレクトリを読む（会話の所在の走査 = 設定 dir ごとの `projects/` ほか）",
    ),
    ("read_to_string(", "ファイルを丸ごと読む"),
    ("fs::read(", "ファイルを丸ごと読む"),
    ("BufReader::new(", "ファイルを行ごとに読む"),
    (
        "normalize_lines(",
        "全行を JSON として解析してから末尾を残す（100 MB で 1.6 秒）",
    ),
];

/// 寄せ先の字面（2 で見る。注入の元にも使う）
const PREPARE_ARM: &str =
    "Request::RemoteMessages { session_id, tail } if !remote_messages_offload_legacy() =>";
const PREPARE_WHOLE: &str =
    "        // #3032: 会話ファイルの全行の読みと解析を UI スレッドで行わない";
const JOB: &str = "OffloadJob::RemoteMessages {";
const RUN_ARM: &str = "OffloadJob::RemoteMessages { session_id, tail } =>";
const RUN_CALL: &str = "remote_messages_reply(&session_id, tail)";
const SYNC_ARM: &str = "Request::RemoteMessages { session_id, tail } =>";
const SYNC_CALL: &str = "remote_messages_reply(&session_id, tail)";
const REPLY_FN: &str = "fn remote_messages_reply(";
const REPLY_READ: &str = "read_messages_typed(";
const GATE_FN: &str = "pub fn remote_messages_offload_legacy(";
const GATE_ENV_CONST: &str = "REMOTE_MESSAGES_OFFLOAD_LEGACY_ENV";
const GATE_SPELLING: &str = "\"TAKO_3032_LEGACY\"";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

/// テスト領域を空白へ潰した本文（行番号は保たれる。#1420）
fn read(rel: &str) -> String {
    let path = workspace_root().join(rel);
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{rel} が読める: {e}"));
    production_range::scan(&src).text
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
        .map(|path| {
            path.strip_prefix(&root)
                .expect("ワークスペースの中")
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

/// [`ROOTS`] の `.rs` 全部（テスト領域を潰した本文と、その眺め）。読むのは 1 回だけ
fn graph_sources() -> &'static [(String, call_graph::Source)] {
    static CACHE: OnceLock<Vec<(String, call_graph::Source)>> = OnceLock::new();
    CACHE.get_or_init(|| {
        rs_files(ROOTS)
            .iter()
            .map(|rel| {
                let text = read(rel);
                let source = call_graph::Source::new(rel, &text);
                (text, source)
            })
            .collect()
    })
}

/// 本番の dispatch.rs の本文（テスト領域を潰したもの = 注入の元）
fn dispatch_text() -> &'static str {
    graph_sources()
        .iter()
        .find(|(_, source)| source.rel == DISPATCH)
        .map(|(text, _)| text.as_str())
        .expect("dispatch.rs が走査の範囲にある")
}

/// dispatch.rs だけ `injected` へ差し替えたグラフ
fn graph_with(injected: Option<&str>) -> call_graph::Graph {
    let sources = graph_sources()
        .iter()
        .map(|(text, source)| match injected {
            Some(new) if source.rel == DISPATCH && new != text => {
                call_graph::Source::new(DISPATCH, new)
            }
            _ => source.clone(),
        })
        .collect();
    call_graph::Graph::build(sources)
}

/// dispatch.rs の関数 `name`（ちょうど 1 つでなければ理由つきで落ちる）
fn one_fn(graph: &call_graph::Graph, name: &str) -> usize {
    match graph.find(DISPATCH, name).as_slice() {
        [f] => *f,
        [] => {
            panic!("{DISPATCH} に `fn {name}` が無い（走査が空振り。改名したなら番犬も追うこと）")
        }
        many => panic!("{DISPATCH} に `fn {name}` が {} 個ある", many.len()),
    }
}

// ===== `match request` の腕を読む（#2956 の番犬と同じ読み方） =====

/// 1 つの腕（バイト位置はコードの眺め = 原文と同じ）
#[derive(Debug, Clone)]
struct Arm {
    start: usize,
    end: usize,
    variants: Vec<String>,
    body_start: usize,
}

/// 対応する閉じ括弧の位置（`open` は開き括弧）
fn matching(code: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, &b) in code.iter().enumerate().skip(open) {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    panic!("{open} の括弧が閉じていない");
}

fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// 関数 `f` の本体の最初の `match request {` の腕（入れ子の match の腕は数えない）
fn arms_of(graph: &call_graph::Graph, f: usize) -> Vec<Arm> {
    let def = &graph.fns[f];
    let code = &graph.sources[def.file].code;
    let bytes = code.as_bytes();
    let body = &code[def.body.0..=def.body.1];
    let at = def.body.0
        + body
            .find("match request {")
            .unwrap_or_else(|| panic!("`fn {}` に `match request {{` が無い", def.name));
    let open = at + "match request ".len();
    let close = matching(bytes, open);
    let mut arms = Vec::new();
    let mut p = open + 1;
    loop {
        while p < close && (bytes[p].is_ascii_whitespace() || bytes[p] == b',') {
            p += 1;
        }
        if p >= close {
            break;
        }
        let start = p;
        let mut q = p;
        let mut depth = 0usize;
        while q < close {
            match bytes[q] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b'=' if depth == 0 && bytes.get(q + 1) == Some(&b'>') => break,
                _ => {}
            }
            q += 1;
        }
        let pattern = &code[start..q];
        let mut r = q + 2;
        while r < close && bytes[r].is_ascii_whitespace() {
            r += 1;
        }
        let body_start = r;
        let end = if bytes[r] == b'{' {
            matching(bytes, r) + 1
        } else {
            let mut s = r;
            let mut depth = 0usize;
            while s < close {
                match bytes[s] {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    b',' if depth == 0 => break,
                    _ => {}
                }
                s += 1;
            }
            s
        };
        let variants = pattern
            .match_indices("Request::")
            .map(|(i, _)| {
                pattern[i + "Request::".len()..]
                    .bytes()
                    .take_while(|b| ident_byte(*b))
                    .map(char::from)
                    .collect::<String>()
            })
            .collect();
        // ガード（A/B の門）は 2 の字面の検査（[`PREPARE_ARM`]）で見る
        arms.push(Arm {
            start,
            end,
            variants,
            body_start,
        });
        p = end;
    }
    arms
}

/// 関数 `f` の `match request` のうち [`VARIANT`] の腕（本体が `None` の腕 = 出さない腕は除く）
fn variant_arm(graph: &call_graph::Graph, f: usize) -> Option<Arm> {
    let code = &graph.sources[graph.fns[f].file].code;
    arms_of(graph, f).into_iter().find(|arm| {
        arm.variants.iter().any(|v| v == VARIANT) && code[arm.body_start..arm.end].trim() != "None"
    })
}

// ===== 1. UI スレッドの段から会話ファイルの読みへ届く形 =====

/// UI スレッドで [`VARIANT`] を扱う段（`(関数, 腕, 段の名前)`）。`prepare_offload` に出す腕があればその腕
/// （IPC の受け口が UI スレッドで呼ぶ準備の段）、無ければ `dispatch_inner` の同期の腕（UI スレッドで答える）
fn ui_stage(graph: &call_graph::Graph) -> (usize, Arm, &'static str) {
    let prepare = one_fn(graph, "prepare_offload");
    if let Some(arm) = variant_arm(graph, prepare) {
        return (prepare, arm, "`prepare_offload` の腕（準備の段）");
    }
    let inner = one_fn(graph, "dispatch_inner");
    let arm = variant_arm(graph, inner).unwrap_or_else(|| {
        panic!("`dispatch_inner` に `Request::{VARIANT}` の腕が読めない（走査が空振り）")
    });
    (
        inner,
        arm,
        "`dispatch_inner` の同期の腕（`prepare_offload` が background へ出さない = UI スレッドで答える）",
    )
}

/// 段 `f` の腕 `arm` から会話ファイルの読みの葉へ届く形の名指し（`(腕の中で次の段を呼んだ行, 文)`。腕の中に直に書いた葉は
/// その行）。`stage` は名指しの文に出す段の名前
fn scan_stage(graph: &call_graph::Graph, f: usize, arm: &Arm, stage: &str) -> Vec<(usize, String)> {
    let stops: Vec<usize> = STOPS.iter().map(|name| one_fn(graph, name)).collect();
    let src = &graph.sources[graph.fns[f].file];
    let (arm_first, arm_last) = (src.line_of(arm.start), src.line_of(arm.end));
    let mut hits: Vec<(usize, usize, String)> = Vec::new();
    // 腕の中に直に書いた葉
    for (needle, why) in READ_LEAVES {
        for line in graph.hits(f, needle) {
            if (arm_first..=arm_last).contains(&line) {
                hits.push((
                    0,
                    line,
                    format!("腕の中の {DISPATCH}:{line} `{needle}`（{why}）"),
                ));
            }
        }
    }
    // 腕から呼んだ関数を入口に辿る
    let calls = graph.callees_in(f, arm.start, arm.end);
    let entries: Vec<usize> = calls
        .iter()
        .map(|(g, _)| *g)
        .filter(|g| !stops.contains(g))
        .collect();
    let reach = graph.reach(&entries, &|_, to| stops.contains(&to));
    let mut reached: Vec<usize> = reach.keys().copied().collect();
    reached.sort();
    for g in reached {
        let rel = &graph.sources[graph.fns[g].file].rel;
        let mut found: Vec<(usize, String)> = Vec::new();
        for (needle, why) in READ_LEAVES {
            for line in graph.hits(g, needle) {
                found.push((line, format!("{rel}:{line} `{needle}`（{why}）")));
            }
        }
        if found.is_empty() {
            continue;
        }
        found.sort();
        let leaves_text = found
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        let path = graph.path_to(&reach, g);
        let entry = path[0].0;
        let call_line = calls
            .iter()
            .find(|(h, _)| *h == entry)
            .map(|(_, line)| *line)
            .unwrap_or(arm_first);
        let route: String = path
            .iter()
            .map(|(h, _)| format!(" → `{}`", graph.fns[*h].name))
            .collect();
        hits.push((
            path.len(),
            call_line,
            format!("{leaves_text}。道筋: 腕{route}"),
        ));
    }
    hits.sort();
    hits.into_iter()
        .map(|(_, line, text)| {
            (
                line,
                format!(
                    "{DISPATCH}:{line}（`Request::{VARIANT}` の{stage}）が会話ファイルを UI スレッドで読む: {text}。\
                     `prepare_offload` の腕で `OffloadJob::{VARIANT}` へ包み、読みは background の \
                     `remote_messages_reply` で行うこと（#3032）"
                ),
            )
        })
        .collect()
}

/// 1 の検査（`injected` = dispatch.rs の注入。`None` は今の本文）
fn ui_stage_findings(injected: Option<&str>) -> Vec<(usize, String)> {
    let graph = graph_with(injected);
    let (f, arm, stage) = ui_stage(&graph);
    scan_stage(&graph, f, &arm, stage)
}

#[test]
fn uiスレッドの段は会話ファイルを読まない() {
    let findings = ui_stage_findings(None);
    assert!(
        findings.is_empty(),
        "{}",
        findings
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn 走査が空振りしていない() {
    let graph = graph_with(None);
    let inner = one_fn(&graph, "dispatch_inner");
    assert!(
        arms_of(&graph, inner).len() > 100,
        "`dispatch_inner` の腕が少なすぎる（読み方が空振り）"
    );
    // 同期の腕（A/B・`TAKO_OFFLOAD=0`・直呼びの経路）は読みに届く = 葉と辿り方が生きている
    let arm = variant_arm(&graph, inner).expect("`dispatch_inner` に RemoteMessages の腕がある");
    let found = scan_stage(&graph, inner, &arm, "同期の腕");
    for needle in ["read_dir(", "File::open(", "normalize_lines("] {
        assert!(
            found
                .iter()
                .any(|(_, t)| t.contains(&format!("`{needle}`"))),
            "同期の腕から `{needle}` へ届かない（辿り方か葉が空振り）: {found:#?}"
        );
    }
    // 今の UI スレッドの段は準備の腕
    let (f, _, stage) = ui_stage(&graph);
    assert_eq!(f, one_fn(&graph, "prepare_offload"), "{stage}");
}

// ===== 2. 寄せ先 =====

/// 本文 `code` の `sig` の関数の範囲（`fn` の位置から閉じ括弧まで）
fn fn_span(code: &str, sig: &str) -> Option<(usize, usize)> {
    let at = code.find(sig)?;
    let open = at + code[at..].find('{')?;
    Some((at, matching(code.as_bytes(), open)))
}

/// 2 の検査（本文の字面で見る。`text` は dispatch.rs のテスト領域を潰した本文、`gate_texts` は門の綴りを数える本文）
fn target_problems(text: &str, gate_texts: &[(String, String)]) -> Vec<String> {
    let code = production_range::code_view::code_view(text);
    let line_of = |at: usize| code[..at].matches('\n').count() + 1;
    let mut out = Vec::new();
    // `prepare_offload` の腕: A/B の門つきで `OffloadJob::RemoteMessages` を作る
    match fn_span(&code, "pub fn prepare_offload(") {
        None => out.push(format!("{DISPATCH}:1 `prepare_offload` が無い（走査の空振り）")),
        Some((start, end)) => match code[start..end].find(PREPARE_ARM) {
            None => out.push(format!(
                "{DISPATCH}:{} `prepare_offload` に `{PREPARE_ARM}` の腕が無い。会話ファイルを UI スレッドで読む（#3032）。\
                 `{JOB}` へ包み、A/B の門 `remote_messages_offload_legacy()` を置く",
                line_of(start)
            )),
            Some(i) => {
                let from = start + i + PREPARE_ARM.len();
                let arm_end = code[from..end]
                    .find("Request::")
                    .map_or(end, |j| from + j);
                if !code[from..arm_end].contains(JOB) {
                    out.push(format!(
                        "{DISPATCH}:{} `{PREPARE_ARM}` の腕が `{JOB}` を作らない（#3032）",
                        line_of(start + i)
                    ));
                }
            }
        },
    }
    // `run_reply` と同期の腕が同じ関数で答える（腕の本体 = 頭の後ろから次の腕の頭 `next` まで）
    for (sig, arm, call, next, what) in [
        (
            "fn run_reply(self)",
            RUN_ARM,
            RUN_CALL,
            "OffloadJob::",
            "`run_reply`（background の腕）",
        ),
        (
            "fn dispatch_inner(",
            SYNC_ARM,
            SYNC_CALL,
            "Request::",
            "`dispatch_inner`（同期の腕）",
        ),
    ] {
        let Some((start, end)) = fn_span(&code, sig) else {
            out.push(format!("{DISPATCH}:1 `{sig}` が無い（走査の空振り）"));
            continue;
        };
        let Some(i) = code[start..end].find(arm) else {
            out.push(format!(
                "{DISPATCH}:{} {what} に `{arm}` の腕が無い（#3032）",
                line_of(start)
            ));
            continue;
        };
        let from = start + i + arm.len();
        let arm_end = code[from..end].find(next).map_or(end, |j| from + j);
        if !code[from..arm_end].contains(call) {
            out.push(format!(
                "{DISPATCH}:{} {what} の `{arm}` が `{call}` で答えていない。同期の腕と background の腕は同じ \
                 `remote_messages_reply` を通す（応答の 1 実装。#3032）",
                line_of(start + i)
            ));
        }
    }
    // 読みは応答の関数の中（準備の段では読まない）
    match fn_span(&code, REPLY_FN) {
        None => out.push(format!(
            "{DISPATCH}:1 `{REPLY_FN}` が無い（同期の腕と background の腕が通る応答の 1 実装。#3032）"
        )),
        Some((start, end)) => {
            if !code[start..end].contains(REPLY_READ) {
                out.push(format!(
                    "{DISPATCH}:{} `{REPLY_FN}` が `{REPLY_READ}` を呼ばない（読みを別の段へ移した？ #3032）",
                    line_of(start)
                ));
            }
        }
    }
    // 門は 1 か所: 関数が定数を読み、env の綴りは製品のコードに 1 つだけ
    match fn_span(&code, GATE_FN) {
        None => out.push(format!("{DISPATCH}:1 A/B の門 `{GATE_FN}` が無い（#3032）")),
        Some((start, end)) => {
            if !code[start..end].contains(GATE_ENV_CONST) {
                out.push(format!(
                    "{DISPATCH}:{} 門 `{GATE_FN}` が定数 `{GATE_ENV_CONST}` を読まない（綴りを直書きしない。#3032）",
                    line_of(start)
                ));
            }
        }
    }
    let mut spelled: Vec<String> = Vec::new();
    for (rel, body) in gate_texts {
        for (i, _) in body.match_indices(GATE_SPELLING) {
            spelled.push(format!("{rel}:{}", body[..i].matches('\n').count() + 1));
        }
    }
    if spelled.len() != 1 {
        out.push(format!(
            "A/B の env の綴り {GATE_SPELLING} が製品のコードに {} か所ある（定数 `{GATE_ENV_CONST}` の 1 か所だけにする。#3032）: {}",
            spelled.len(),
            spelled.join(" / ")
        ));
    }
    out
}

/// 製品のコード（テスト領域を潰した本文）。dispatch.rs だけ `dispatch` で差し替える
fn gate_texts(dispatch: &str) -> Vec<(String, String)> {
    rs_files(GATE_ROOTS)
        .into_iter()
        .map(|rel| {
            let body = if rel == DISPATCH {
                dispatch.to_string()
            } else {
                read(&rel)
            };
            (rel, body)
        })
        .collect()
}

#[test]
fn backgroundの腕と同期の腕は同じ関数で答える() {
    let text = dispatch_text();
    let problems = target_problems(text, &gate_texts(text));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

// ===== 3. 修正前の形を名指しできる =====

/// `text` の `from` を `to` へ 1 回だけ置き換える（`from` がちょうど 1 つ無ければ理由つきで落ちる）
fn inject(text: &str, from: &str, to: &str) -> String {
    assert_eq!(
        text.matches(from).count(),
        1,
        "注入の元 `{from}` が本文にちょうど 1 つ無い（形を変えたなら注入も追うこと）"
    );
    text.replacen(from, to, 1)
}

/// `prepare_offload` の腕の全文（注釈の行から腕の本体の閉じ括弧まで）
fn prepare_arm_whole(text: &str) -> String {
    let code = production_range::code_view::code_view(text);
    let at = text
        .find(PREPARE_WHOLE)
        .expect("注入の元（`prepare_offload` の #3032 の腕の注釈）が本文にある");
    // 頭（パターン + ガード + `=>`）の後ろの `{` が本体（パターンの `{ .. }` は頭の中）
    let after = at + code[at..].find(PREPARE_ARM).expect("腕の頭がある") + PREPARE_ARM.len();
    let open = after + code[after..].find('{').expect("腕の本体がある");
    let close = matching(code.as_bytes(), open);
    text[at..=close].to_string()
}

#[test]
fn 修正前の形を名指しできる() {
    let text = dispatch_text();

    // (a) 修正前の形: `prepare_offload` の腕を消す = 同期の腕で UI スレッドが読む
    let whole = prepare_arm_whole(text);
    let injected = inject(text, &whole, "");
    let findings = ui_stage_findings(Some(&injected));
    let code = production_range::code_view::code_view(&injected);
    let (start, end) = fn_span(&code, "fn dispatch_inner(").expect("dispatch_inner がある");
    let sync_at = start + code[start..end].find(SYNC_ARM).expect("同期の腕がある");
    let call_at = sync_at + code[sync_at..].find(SYNC_CALL).expect("同期の腕の呼び出し");
    let line = code[..call_at].matches('\n').count() + 1;
    assert!(
        findings
            .iter()
            .any(|(l, t)| *l == line && t.starts_with(&format!("{DISPATCH}:{line}（`Request::RemoteMessages` の`dispatch_inner` の同期の腕"))),
        "`prepare_offload` の腕を消した注入で、同期の腕（{DISPATCH}:{line}）が名指しされない: {findings:#?}"
    );
    let problems = target_problems(&injected, &gate_texts(&injected));
    assert!(
        problems
            .iter()
            .any(|p| p.contains(PREPARE_ARM) && p.contains("腕が無い")),
        "`prepare_offload` の腕を消した注入を 2 が名指ししない: {problems:#?}"
    );

    // (b) 準備の腕（UI スレッド）で読む: 応答の関数を呼ぶ形と、直にファイルを開く形
    for (extra, needle) in [
        (
            "            let _ = remote_messages_reply(session_id, *tail);\n",
            "normalize_lines(",
        ),
        (
            "            let _ = std::fs::File::open(session_id);\n",
            "File::open(",
        ),
    ] {
        let anchor = format!("{PREPARE_ARM} {{\n");
        let injected = inject(text, &anchor, &format!("{anchor}{extra}"));
        let at = injected.find(extra).expect("注入した行がある");
        let line = injected[..at].matches('\n').count() + 1;
        let findings = ui_stage_findings(Some(&injected));
        assert!(
            findings.iter().any(|(l, t)| *l == line
                && t.starts_with(&format!("{DISPATCH}:{line}"))
                && t.contains(&format!("`{needle}`"))),
            "準備の腕で読む注入（{DISPATCH}:{line} `{}`）が名指しされない: {findings:#?}",
            extra.trim()
        );
    }

    // (c) 門を外す（常に出す = A/B で修正前へ戻れない）
    let injected = inject(
        text,
        PREPARE_ARM,
        "Request::RemoteMessages { session_id, tail } =>",
    );
    let problems = target_problems(&injected, &gate_texts(&injected));
    assert!(
        problems.iter().any(|p| p.contains("腕が無い")),
        "門を外した注入を 2 が名指ししない: {problems:#?}"
    );

    // (d) background の腕が別の関数で答える（同期の腕と応答が分かれる）
    let run_whole = "OffloadJob::RemoteMessages { session_id, tail } => {\n                remote_messages_reply(&session_id, tail)\n            }";
    let injected = inject(
        text,
        run_whole,
        "OffloadJob::RemoteMessages { session_id, tail } => {\n                crate::transcript::read_messages_typed(&session_id, tail.unwrap_or(30))\n                    .map_err(crate::RemoteRefusal::operation)\n            }",
    );
    let problems = target_problems(&injected, &gate_texts(&injected));
    assert!(
        problems
            .iter()
            .any(|p| p.contains("`run_reply`（background の腕）") && p.contains(RUN_CALL)),
        "background の腕が別の関数で答える注入を 2 が名指ししない: {problems:#?}"
    );

    // (e) env の綴りを門の外にもう 1 か所書く
    let injected = inject(
        text,
        "pub fn remote_messages_offload_legacy() -> bool {\n",
        "pub fn remote_messages_offload_legacy() -> bool {\n    let _ = std::env::var(\"TAKO_3032_LEGACY\");\n",
    );
    let problems = target_problems(&injected, &gate_texts(&injected));
    assert!(
        problems
            .iter()
            .any(|p| p.contains(GATE_SPELLING) && p.contains("2 か所")),
        "env の綴りを 2 か所に書いた注入を 2 が名指ししない: {problems:#?}"
    );
}
