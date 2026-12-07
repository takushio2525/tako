//! **#2986 の番犬**: 偽の Messages API（`scripts/lib/fake-messages-api.mjs`）の「Show this card」を、
//! claude の MCP ツールの遅延読み込み（tool search）の既定のまま正しく判定させる。
//!
//! ## なぜ止めるのか
//!
//! 実物の claude を偽 API へ向けて「tako の MCP が使えるか」を測る実経路スクリプト（#2912 / #2412 /
//! #1963 / #2159 ほか）は、偽 API が要求の `tools` から `…tako_show_command` を探して呼び、結果が来たら
//! `CARD-DONE` と答える形で判定する。ところが claude 2.1 系（2.1.323 で実測）は既定で MCP のツールを
//! `tools` に載せない。tako の MCP が繋がっていても偽 API は見つけられず「呼べない」と判定するので、
//! 修正後の腕の「呼べる」は偽の赤、修正前の腕の「呼べない」は偽の緑になっていた（#2912 で踏んだ）。
//!
//! ## 採った直し方（Issue の案 ①）
//!
//! 偽 API の側で吸収する: `tools` に無く遅延読み込みの一覧にだけ在るなら、先に `ToolSearch` を
//! `select:<名前>` で呼んで載せてから呼ぶ。本番の既定（遅延読み込み）の経路のまま測れる
//! （案 ② の `ENABLE_TOOL_SEARCH=false` は本番と違う経路 = 一覧に載るか・ToolSearch で読み込めるか・
//! 読み込んだツールに権限の許可が効くかを測れない）。claude の内部の形に依存するので、形を読めなかった
//! 要求は `card_route: shape_unknown` + `CARD-SHAPE-UNKNOWN` の答えで「呼べない」と分け、スクリプトは
//! `scripts/lib/fake-messages-api.sh` の `fake_api_card_shape_ok` で FAIL にする。
//!
//! ## 実測した形（claude 2.1.323・`claude -p`・tako を名乗る偽 MCP 1 本）
//!
//! | 要求 | tools | 本文 | 偽 API の答え |
//! |---|---|---|---|
//! | 1 | `ToolSearch` と `DeferredToolPlaceholder`（`defer_loading: true`）。MCP のツールは無い | role `system` の発話に [`DEFERRED_HEADER`] の行 + 1 行 1 名の一覧（`mcp__tako__tako_show_command` を含む） | `ToolSearch`（`select:mcp__tako__tako_show_command`） |
//! | 2 | 1 + `mcp__tako__tako_show_command`（`defer_loading: true`） | user の `tool_result` = `[{type: tool_reference, tool_name}]` + 「Tool loaded.」 | `mcp__tako__tako_show_command` |
//! | 3 | 2 と同じ | `tool_result` | `CARD-DONE` |
//!
//! `ENABLE_TOOL_SEARCH=false` の claude は 1 回目から `tools` に載せる（`ToolSearch`・`defer_loading`・見出しは無い）。
//! 実物の claude での確かめは `bash scripts/test-fake-api-tool-search-2986.sh`（claude を上げたら回す）。
//!
//! ## 何を固定するか
//!
//! 1. [`既定の遅延読み込みでは一覧にだけ在るツールをtoolsearchで載せてから呼ぶ`]
//! 2. [`遅延読み込みを切ったclaudeはtoolsに在るツールを直に呼ぶ`]
//! 3. [`takoのmcpが無ければ呼ばずに呼べないと答える`] — 一覧の外（本文の地の文）に名前があっても呼ばない
//! 4. [`claudeの形が変わったら呼べないと分けて名指す`] — 見出し / ToolSearch の改名・読み込み後も載らない
//! 5. [`共通の口はshape_unknownの記録でfailにする`] — `fake_api_card_shape_ok` の振る舞い（unix）
//! 6. [`カードの判定を使うスクリプトは形の確かめを通す`] — 偽 API のカードを判定に使う `.sh` は
//!    共通の口を source して `fake_api_card_shape_ok` を呼ぶ（file:line で名指す）
//! 7. [`遅延読み込みを個別に切るスクリプトを置かない`] — `ENABLE_TOOL_SEARCH` を `.sh` に書かない
//!    （#2912 の個別の回避を共通の 1 か所へ寄せた。本番の既定の経路から外れる）
//! 8. [`走査は実際の取りこぼしと個別の回避を名指す`] — 6 / 7 の検出力

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{json, Value};
use tako_core::test_residue::ScratchDir;

const API_REL: &str = "scripts/lib/fake-messages-api.mjs";
/// 共通の口（bash で走らせる 5 だけが使う = unix 限定）
#[cfg(unix)]
const LIB_REL: &str = "scripts/lib/fake-messages-api.sh";

/// claude 2.1.323 の遅延読み込みの一覧の見出し（実測の全文。偽 API が探すのは先頭の 1 文）
const DEFERRED_HEADER: &str = "The following deferred tools are now available via ToolSearch. \
Their schemas are NOT loaded — calling them directly will fail with InputValidationError. \
Use ToolSearch with query \"select:<name>[,<name>...]\" to load tool schemas before calling them:";

const CARD_JSON: &str = r#"{"commands":["echo 2986"],"label":"t2986"}"#;
const SHOW: &str = "mcp__tako__tako_show_command";

/// 走査から外すもの。**増やすときは理由を書く**（ここが緩むと番犬が形だけになる）
const EXEMPT: &[(&str, &str)] = &[(
    "test-fake-api-tool-search-2986.sh",
    "偽 API が claude の両方の形（遅延読み込みの既定 / ENABLE_TOOL_SEARCH=false）を読めるかを、\
     実物の claude で測る腕そのもの。切る腕を持つのが目的",
)];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("リポジトリルート")
        .to_path_buf()
}

// ---------------------------------------------------------------------------------------------
// 偽 API を node で起こして要求を直に送る
// ---------------------------------------------------------------------------------------------

/// 起こした偽 API（Drop で落とす）。FAKE_LOG は使い捨ての置き場に書く
struct FakeApi {
    child: Child,
    port: u16,
    log: PathBuf,
    _dir: ScratchDir,
}

impl FakeApi {
    fn start(tag: &str) -> Self {
        let dir = ScratchDir::new(tag);
        let log = dir.path().join("fake.log");
        let mut child = Command::new("node")
            .arg(repo_root().join(API_REL))
            .arg("0")
            .env("FAKE_LOG", &log)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|e| {
                panic!("node が起きない（この番犬は偽 API を node で起こす。CI の各ジョブは setup-node 済み）: {e}")
            });
        let stdout = child.stdout.take().expect("偽 API の標準出力");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = tx.send(line);
        });
        let line = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(line) => line,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("偽 API が 30 秒で待ち受けの番号を出さない");
            }
        };
        let port = line
            .trim()
            .strip_prefix("FAKE_API_PORT=")
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(|| {
                panic!("偽 API の最初の行が FAKE_API_PORT=<番号> ではない: {line:?}")
            });
        FakeApi {
            child,
            port,
            log,
            _dir: dir,
        }
    }

    /// `/v1/messages` へ 1 回送り、答えの JSON を返す（stream: false の形）
    fn post(&self, body: &Value) -> Value {
        let text = body.to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("偽 API へ繋ぐ");
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .expect("読みの上限");
        // HTTP/1.0 = 答えの本文を chunked にせず、送り終えたら閉じる
        write!(
            stream,
            "POST /v1/messages HTTP/1.0\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            text.len(),
            text
        )
        .expect("要求を書く");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("答えを読む");
        let raw = String::from_utf8_lossy(&raw).to_string();
        let (_, payload) = raw
            .split_once("\r\n\r\n")
            .unwrap_or_else(|| panic!("HTTP の答えの形ではない: {raw:?}"));
        serde_json::from_str(payload)
            .unwrap_or_else(|e| panic!("答えが JSON ではない（{e}）: {payload:?}"))
    }

    /// FAKE_LOG の行ごとの card_route（カードの要求でない行は None）
    fn routes(&self) -> Vec<Option<String>> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(|line| {
                let v: Value = serde_json::from_str(line).expect("FAKE_LOG の 1 行は JSON");
                v["card_route"].as_str().map(str::to_string)
            })
            .collect()
    }
}

impl Drop for FakeApi {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn tool(name: &str) -> Value {
    json!({ "name": name, "description": "d", "input_schema": { "type": "object", "properties": {} } })
}

fn deferred(name: &str) -> Value {
    let mut t = tool(name);
    t["defer_loading"] = json!(true);
    t
}

/// 遅延読み込みの一覧の発話（実測では role `system` の 1 発話。後ろに別の節が続く）
fn listing(header: &str, names: &[&str]) -> Value {
    let text = format!(
        "You are powered by the model named Haiku.\n\n{header}\n{}\n\nAvailable agent types for the Agent tool:\n- claude: Catch-all",
        names.join("\n")
    );
    json!({ "role": "system", "content": [{ "type": "text", "text": text }] })
}

/// 1 回目の要求（最初の user の発話 = 前置きの system-reminder + カードの依頼）
fn first_request(tools: Vec<Value>, extra: Option<Value>) -> Value {
    let mut messages = vec![json!({
        "role": "user",
        "content": [
            { "type": "text", "text": "<system-reminder>\nAttribution\n</system-reminder>" },
            { "type": "text", "text": format!("Show this card: {CARD_JSON}\n") }
        ]
    })];
    messages.extend(extra);
    json!({ "model": "claude-haiku-fake", "stream": false, "max_tokens": 32, "tools": tools, "messages": messages })
}

/// 既定（遅延読み込み）の claude の 1 回目の tools
fn lazy_tools() -> Vec<Value> {
    vec![
        tool("Bash"),
        tool("ToolSearch"),
        deferred("DeferredToolPlaceholder"),
    ]
}

/// 直前の答えの tool_use を会話へ足し、その tool_result を返した次の要求を組む
fn follow_up(prev: &Value, answer: &Value, tools: Vec<Value>, result: Value) -> Value {
    let used = &answer["content"][0];
    let mut next = prev.clone();
    let messages = next["messages"].as_array_mut().expect("messages");
    messages.push(json!({ "role": "assistant", "content": [used.clone()] }));
    messages.push(json!({
        "role": "user",
        "content": [{ "type": "tool_result", "tool_use_id": used["id"], "content": result }]
    }));
    messages.push(
        json!({ "role": "system", "content": "<total_tokens>1000 tokens left</total_tokens>" }),
    );
    next["tools"] = json!(tools);
    next
}

fn tool_use(answer: &Value) -> (String, Value) {
    let block = &answer["content"][0];
    assert_eq!(block["type"], "tool_use", "tool_use を返すはず: {answer}");
    assert_eq!(answer["stop_reason"], "tool_use", "{answer}");
    (
        block["name"].as_str().unwrap_or_default().to_string(),
        block["input"].clone(),
    )
}

fn text(answer: &Value) -> String {
    let block = &answer["content"][0];
    assert_eq!(block["type"], "text", "テキストを返すはず: {answer}");
    block["text"].as_str().unwrap_or_default().to_string()
}

fn card() -> Value {
    serde_json::from_str(CARD_JSON).expect("カードの JSON")
}

fn route(r: &str) -> Option<String> {
    Some(r.to_string())
}

// ---------------------------------------------------------------------------------------------
// 1〜4: 偽 API の判定
// ---------------------------------------------------------------------------------------------

#[test]
fn 既定の遅延読み込みでは一覧にだけ在るツールをtoolsearchで載せてから呼ぶ() {
    let api = FakeApi::start("t2986-lazy");
    let names = [
        "CronCreate",
        "WebSearch",
        "mcp__tako__tako_list_panes",
        SHOW,
    ];
    let req1 = first_request(lazy_tools(), Some(listing(DEFERRED_HEADER, &names)));
    let ans1 = api.post(&req1);
    let (name, input) = tool_use(&ans1);
    assert_eq!(
        name, "ToolSearch",
        "一覧にだけ在るなら先に ToolSearch: {ans1}"
    );
    assert_eq!(input["query"], format!("select:{SHOW}"), "{ans1}");

    // ToolSearch の結果（tool_reference）が返り、次の要求から tools に載る
    let mut tools2 = lazy_tools();
    tools2.push(deferred(SHOW));
    let req2 = follow_up(
        &req1,
        &ans1,
        tools2.clone(),
        json!([{ "type": "tool_reference", "tool_name": SHOW }]),
    );
    let ans2 = api.post(&req2);
    let (name, input) = tool_use(&ans2);
    assert_eq!(name, SHOW, "載ったら tako_show_command を呼ぶ: {ans2}");
    assert_eq!(input, card(), "カードの JSON をそのまま渡す");

    let req3 = follow_up(
        &req2,
        &ans2,
        tools2,
        json!([{ "type": "text", "text": "shown" }]),
    );
    assert_eq!(text(&api.post(&req3)), "CARD-DONE");
    assert_eq!(
        api.routes(),
        vec![route("search"), route("tool_search"), None],
        "FAKE_LOG の経路"
    );
}

#[test]
fn 遅延読み込みを切ったclaudeはtoolsに在るツールを直に呼ぶ() {
    let api = FakeApi::start("t2986-eager");
    let tools = vec![tool("Bash"), tool("mcp__tako__tako_list_panes"), tool(SHOW)];
    let req1 = first_request(tools.clone(), None);
    let ans1 = api.post(&req1);
    let (name, input) = tool_use(&ans1);
    assert_eq!(name, SHOW, "{ans1}");
    assert_eq!(input, card());
    let req2 = follow_up(
        &req1,
        &ans1,
        tools,
        json!([{ "type": "text", "text": "shown" }]),
    );
    assert_eq!(text(&api.post(&req2)), "CARD-DONE");
    assert_eq!(api.routes(), vec![route("direct"), None]);
}

#[test]
fn takoのmcpが無ければ呼ばずに呼べないと答える() {
    let api = FakeApi::start("t2986-none");
    // 既定の形・一覧に tako が無い（別の MCP だけ）。地の文（CLAUDE.md の類）に名前があっても一覧の外なら呼ばない
    let prose = json!({
        "role": "system",
        "content": [{ "type": "text", "text": format!("Use `{SHOW}` to show a card.") }]
    });
    let mut lazy = first_request(
        lazy_tools(),
        Some(listing(
            DEFERRED_HEADER,
            &["CronCreate", "mcp__keepme__ping"],
        )),
    );
    lazy["messages"]
        .as_array_mut()
        .expect("messages")
        .push(prose);
    assert_eq!(text(&api.post(&lazy)), "ok");
    // 遅延読み込みを切った形・MCP なし
    let eager = first_request(vec![tool("Bash")], None);
    assert_eq!(text(&api.post(&eager)), "ok");
    assert_eq!(
        api.routes(),
        vec![route("unavailable"), route("unavailable")]
    );
}

#[test]
fn claudeの形が変わったら呼べないと分けて名指す() {
    let api = FakeApi::start("t2986-shape");
    let changed = [
        // (a) ToolSearch は在るのに一覧の見出しの書き方が変わった
        first_request(
            lazy_tools(),
            Some(listing("Deferred tools (load with ToolSearch):", &[SHOW])),
        ),
        // (b) 一覧には在るのに ToolSearch の名前が変わった
        first_request(
            vec![
                tool("Bash"),
                tool("tool_search"),
                deferred("DeferredToolPlaceholder"),
            ],
            Some(listing(DEFERRED_HEADER, &[SHOW])),
        ),
        // (c) 見出しも ToolSearch も変わり、遅延読み込みの印（defer_loading）だけが残る
        first_request(
            vec![tool("Bash"), deferred("DeferredToolPlaceholder")],
            Some(listing("Deferred tools:", &[SHOW])),
        ),
    ];
    for (i, req) in changed.iter().enumerate() {
        let answer = api.post(req);
        assert!(
            text(&answer).starts_with("CARD-SHAPE-UNKNOWN"),
            "({i}) 形を読めないときは「呼べない」（ok）と分けて答える: {answer}"
        );
    }
    // (d) ToolSearch で読み込ませたのに、次の要求の tools に載らない
    let req1 = first_request(lazy_tools(), Some(listing(DEFERRED_HEADER, &[SHOW])));
    let ans1 = api.post(&req1);
    assert_eq!(tool_use(&ans1).0, "ToolSearch");
    let req2 = follow_up(
        &req1,
        &ans1,
        lazy_tools(),
        json!([{ "type": "text", "text": "No matching" }]),
    );
    let ans2 = api.post(&req2);
    assert!(text(&ans2).starts_with("CARD-SHAPE-UNKNOWN"), "{ans2}");
    assert_eq!(
        api.routes(),
        vec![
            route("shape_unknown"),
            route("shape_unknown"),
            route("shape_unknown"),
            route("search"),
            route("shape_unknown"),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// 5: 共通の口（scripts/lib/fake-messages-api.sh）
// ---------------------------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn 共通の口はshape_unknownの記録でfailにする() {
    let dir = ScratchDir::new("t2986-lib");
    let lib = repo_root().join(LIB_REL);
    let run = |log: &Path| {
        let script = r#". "$1"; fake_api_card_shape_ok "$2""#;
        let out = tako_core::probe::output_with_timeout(
            "/bin/bash",
            &[
                "-c",
                script,
                "t2986",
                &lib.to_string_lossy(),
                &log.to_string_lossy(),
            ],
            Duration::from_secs(20),
        );
        match out {
            tako_core::probe::Outcome::Done { status, stdout, .. } => (
                status.success(),
                String::from_utf8_lossy(&stdout).to_string(),
            ),
            other => panic!("bash が上限内に終わらない: {other:?}"),
        }
    };
    let line = |r: &str| {
        format!(
            r#"{{"path":"/v1/messages","stream":true,"summarize":false,"tool":null,"marked":null,"card_route":"{r}"}}"#
        )
    };
    let ok = dir.path().join("ok.log");
    std::fs::write(
        &ok,
        [line("search"), line("tool_search"), line("unavailable")].join("\n") + "\n",
    )
    .expect("記録を書く");
    let (passed, msg) = run(&ok);
    assert!(passed, "読めた記録は 0: {msg}");
    assert!(
        msg.contains("direct=0 search=1 tool_search=1 unavailable=1 shape_unknown=0"),
        "経路の内訳を出す: {msg}"
    );
    let bad = dir.path().join("bad.log");
    std::fs::write(
        &bad,
        [line("search"), line("shape_unknown")].join("\n") + "\n",
    )
    .expect("記録を書く");
    let (passed, msg) = run(&bad);
    assert!(!passed, "shape_unknown が 1 件でもあれば 1: {msg}");
    assert!(
        msg.contains("1 件") && msg.contains("#2986"),
        "理由を名指す: {msg}"
    );
    let (passed, msg) = run(&dir.path().join("missing.log"));
    assert!(!passed, "記録が無ければ 1（判定の前提が無い）: {msg}");
}

// ---------------------------------------------------------------------------------------------
// 6〜8: スクリプトの走査
// ---------------------------------------------------------------------------------------------

/// `root/scripts` の下の `.sh`（node_modules は除く）
fn shell_scripts(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n == "node_modules") {
                    continue;
                }
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "sh") {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("scripts"), &mut out);
    out.sort();
    out
}

/// コメント行（先頭が `#`）を除いた行（1 始まりの行番号つき）
fn code_lines(body: &str) -> Vec<(usize, &str)> {
    body.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim_start().starts_with('#'))
        .map(|(i, l)| (i + 1, l))
        .collect()
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn exempt(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    EXEMPT.iter().any(|(file, _)| *file == name)
}

/// 6: 偽 API のカードを判定に使うのに、共通の口を通らないスクリプト（file:line = カードの依頼の行）
fn card_users_without_guard(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for path in shell_scripts(root) {
        let body = std::fs::read_to_string(&path).unwrap_or_default();
        let lines = code_lines(&body);
        let starts_api = lines
            .iter()
            .any(|(_, l)| l.contains("fake-messages-api.mjs"));
        let Some((at, _)) = lines.iter().find(|(_, l)| l.contains("Show this card")) else {
            continue;
        };
        if !starts_api {
            continue;
        }
        let sources = lines
            .iter()
            .any(|(_, l)| l.contains("lib/fake-messages-api.sh"));
        let calls = lines
            .iter()
            .any(|(_, l)| l.contains("fake_api_card_shape_ok \""));
        if !(sources && calls) {
            found.push(format!(
                "{}:{at}（共通の口を{}）",
                rel(root, &path),
                if sources {
                    "source しているが fake_api_card_shape_ok を呼んでいない"
                } else {
                    "source していない"
                }
            ));
        }
    }
    found
}

/// 7: 遅延読み込みを個別に切るスクリプト（file:line）
fn tool_search_overrides(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for path in shell_scripts(root) {
        if exempt(&path) {
            continue;
        }
        let body = std::fs::read_to_string(&path).unwrap_or_default();
        for (at, line) in code_lines(&body) {
            if line.contains("ENABLE_TOOL_SEARCH") {
                found.push(format!("{}:{at}: {}", rel(root, &path), line.trim()));
            }
        }
    }
    found
}

const RECIPE: &str = concat!(
    "\n    . \"$REPO_ROOT/scripts/lib/fake-messages-api.sh\"",
    "\n    …（カードの判定）…",
    "\n    if msg=\"$(fake_api_card_shape_ok \"$FAKE_LOG\")\"; then pass \"$msg\"; else fail \"$msg\"; fi",
);

#[test]
fn カードの判定を使うスクリプトは形の確かめを通す() {
    let root = repo_root();
    let found = card_users_without_guard(&root);
    assert!(
        found.is_empty(),
        "偽 API の「Show this card」を判定に使うのに、claude の形を読めたかを確かめていない（#2986。\
         形を読めなかった要求は画面では「呼べない」と見分けがつかず、修正前の腕が偽の緑になる）:\n  {}\n\
         書き方:{RECIPE}",
        found.join("\n  ")
    );
    // 錨: 走査が実際のスクリプトを拾えている（0 本なら走査の型が壊れた）
    let users: Vec<String> = shell_scripts(&root)
        .into_iter()
        .filter(|p| {
            let body = std::fs::read_to_string(p).unwrap_or_default();
            let lines = code_lines(&body);
            lines.iter().any(|(_, l)| l.contains("Show this card"))
                && lines
                    .iter()
                    .any(|(_, l)| l.contains("fake-messages-api.mjs"))
        })
        .map(|p| rel(&root, &p))
        .collect();
    for anchor in [
        "scripts/test-account-mcp-2912.sh",
        "scripts/test-worker-mcp-scope-2412.sh",
        "scripts/test-mod-command-cards-1963.sh",
        "scripts/test-mod-card-click-2159.sh",
    ] {
        assert!(
            users.iter().any(|u| u == anchor),
            "走査が {anchor} を拾わない: {users:?}"
        );
    }
}

#[test]
fn 遅延読み込みを個別に切るスクリプトを置かない() {
    let found = tool_search_overrides(&repo_root());
    assert!(
        found.is_empty(),
        "検証スクリプトが claude の MCP ツールの遅延読み込みを個別に切っている（#2986。偽 API が既定の形を\
         吸収するので要らない。切ると本番の既定の経路を測れない）:\n  {}",
        found.join("\n  ")
    );
}

#[test]
fn 走査は実際の取りこぼしと個別の回避を名指す() {
    let dir = ScratchDir::new("t2986-scan");
    let root = dir.path();
    let scripts = root.join("scripts");
    std::fs::create_dir_all(scripts.join("lib")).expect("置き場を作る");
    let api =
        "FAKE_LOG=\"$TMP/fake.log\" node \"$REPO_ROOT/scripts/lib/fake-messages-api.mjs\" 0 &\n";
    let ask = "tako send --pane 1 'Show this card: {\"commands\":[\"echo x\"]}'\n";
    let source =
        ". \"$REPO_ROOT/scripts/lib/fake-messages-api.sh\" # fake_api_card_shape_ok = 前提\n";
    let call = "if msg=\"$(fake_api_card_shape_ok \"$TMP/fake.log\")\"; then pass \"$msg\"; else fail \"$msg\"; fi\n";
    let write = |name: &str, body: String| std::fs::write(scripts.join(name), body).expect("書く");
    write("test-bare.sh", format!("#!/usr/bin/env bash\n{api}{ask}"));
    write(
        "test-sourced-only.sh",
        format!("#!/usr/bin/env bash\n{source}{api}{ask}"),
    );
    write(
        "test-comment-call.sh",
        format!("#!/usr/bin/env bash\n{source}{api}{ask}# {call}"),
    );
    write(
        "test-guarded.sh",
        format!("#!/usr/bin/env bash\n{source}{api}{ask}{call}"),
    );
    // codex 用の偽 API（別の形）・カードを使わない偽 API の利用者は対象外
    write(
        "test-codex.sh",
        format!("#!/usr/bin/env bash\nnode scripts/lib/fake-responses-api.mjs 0 &\n{ask}"),
    );
    write(
        "test-no-card.sh",
        format!("#!/usr/bin/env bash\n{api}tako send --pane 1 'Reply with 3 numbered lines'\n"),
    );
    // 7: 個別に切る形（コメントだけの言及は対象外・例外の表の名前は対象外）
    write(
        "test-eager.sh",
        "#!/usr/bin/env bash\n# ENABLE_TOOL_SEARCH を書かない（#2986）\nlaunch \"ENABLE_TOOL_SEARCH=false\" x\n".to_string(),
    );
    write(
        "test-fake-api-tool-search-2986.sh",
        "#!/usr/bin/env bash\nenv ENABLE_TOOL_SEARCH=false claude -p\n".to_string(),
    );

    let found = card_users_without_guard(root);
    assert_eq!(
        found,
        vec![
            "scripts/test-bare.sh:3（共通の口をsource していない）".to_string(),
            "scripts/test-comment-call.sh:4（共通の口をsource しているが fake_api_card_shape_ok を呼んでいない）"
                .to_string(),
            "scripts/test-sourced-only.sh:4（共通の口をsource しているが fake_api_card_shape_ok を呼んでいない）"
                .to_string(),
        ],
        "取りこぼしを file:line で名指す"
    );
    assert_eq!(
        tool_search_overrides(root),
        vec!["scripts/test-eager.sh:3: launch \"ENABLE_TOOL_SEARCH=false\" x".to_string()],
        "個別の回避を file:line で名指す"
    );
}
