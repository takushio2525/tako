//! 番犬: `tako remote stop` が「起動していた」の記録を消せなくても成功と答えない（Issue #3112）
//!
//! 修正前（コードの読みと、このテストの A/B）: `remote::clear_desired()` は記録
//! （`<data_dir>/remote/tako-remote.desired`）の削除の結果を `let _ =` で捨て、呼び手の `forget_if_stopped` は
//! 消せたかを見ずに stop の結果を返していた。記録が残ると、次に GUI を起こしたとき自動復帰
//! （`remote_autostart::autostart_decision`）が daemon を起こし直す = 利用者が止めたリモートが戻る。
//!
//! いまの扱い（FR-6.37）: `clear_desired` は消せたかを返し（もともと無い `NotFound` は成功）、消せなければ
//! stop は `RemoteRefusal::StopIntentNotCleared` で断る（CLI は非 0・MCP はエラー・設定画面は停止の失敗の表示）。
//! 直近の結果（`autostart`）と降りた理由（`exit`）はベストエフォートのまま（`desired` が無ければ何も起こさない）。
//!
//! 4 本立て:
//!
//! 1. [`記録を消せなければ_stop_は断り旧アームは黙る`]（unix）— 書けない state の置き場（読めるが書けない）で
//!    `daemon_stop` / `daemon_force_stop` / MCP `tako_remote_stop`（日英）が断ること、記録が残ると
//!    `remote_autostart::probe` が「起こす」と判定すること、A/B の旧アーム（`TAKO_3112_LEGACY=1`）が記録に
//!    触れない修正前の答えを返すことを見る
//! 2. [`記録が無い_または消せる_stop_は今までどおり`] — 境界（記録が無い = `NotFound`・在って消せる）で
//!    `clear_desired` が成功し、stop の答えが修正前と同じであることを見る（全 OS）
//! 3. [`記録の削除の結果を捨てない`] — ソースの形。`clear_desired` が消せたかを返し、`forget_if_stopped` が
//!    その結果を捨てずに断りへつなぐこと、A/B の門が検証プロセスの内側にあることを見る
//! 4. [`逆戻りを名指しできる`] — 修正前の形へ戻した注入を file:line で名指しできる
//!
//! env（data dir・state の置き場・A/B）はプロセス全体の状態なので、1 と 2 は `run_alone!` の子の中で回す（#2400）。
//! `I3112_FORCE_LEGACY=1` を付けると 1 と 2 を A/B の旧アームで走らせる（修正前の腕で 1 が落ちることを手元で見る。
//! CI では付けない）。
//! 本物の daemon を起こして「修正前は成功（終了コード 0）」を見る実経路は
//! `crates/tako-cli/tests/issue3112_remote_stop_intent_cli.rs` と `scripts/test-remote-stop-intent-3112.sh`。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tako_control::remote_autostart::AutostartSkip;
use tako_control::{
    PreviewHost, RemoteHost, RemoteRefusal, SessionHost, SystemHost, TmuxHost, UiStateHost,
    WebViewHost, WorkspaceHost,
};
use tako_core::i18n::{set_lang, Lang};
use tako_core::test_residue::ScratchDir;
use tako_core::{Pane, PaneId, PaneOrigin, SpawnOptions, TerminalSession, Workspace};

#[path = "common/production_range.rs"]
mod production_range;

const LEGACY_ENV: &str = "TAKO_3112_LEGACY";
/// 立てると挙動のテスト全体を A/B の旧アームで走らせる（修正前の腕で落ちることを手元で見る。CI では立てない）
const FORCE_LEGACY: &str = "I3112_FORCE_LEGACY";
const REMOTE: &str = "crates/tako-control/src/remote.rs";

/// 画面の代わり。stop は GUI（`tako-app` の `remote_stop_from_dispatch`）と同じく本物の停止を呼び、
/// 断りは表示言語の文にする
struct Host {
    workspace: Workspace,
}

impl Host {
    fn new() -> Self {
        Self {
            workspace: Workspace::new("1", Pane::new(PaneOrigin::User)),
        }
    }

    fn root(&self) -> u64 {
        self.workspace.active_tab().tree().focused().as_u64()
    }
}

impl WorkspaceHost for Host {
    fn workspace(&self) -> &Workspace {
        &self.workspace
    }
    fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspace
    }
}

impl SessionHost for Host {
    fn session(&self, _pane: PaneId) -> Option<&TerminalSession> {
        None
    }
    fn attach_session(&mut self, _pane: PaneId, _options: SpawnOptions) {}
    fn detach_session(
        &mut self,
        _pane: PaneId,
        _origin: tako_core::pane_log::CloseOrigin,
        _caller: Option<&str>,
    ) {
    }
}

impl RemoteHost for Host {
    fn remote_stop(&mut self) -> Result<Value, String> {
        tako_control::remote::daemon_stop().map_err(|refusal| refusal.to_string())
    }
}

impl PreviewHost for Host {}
impl SystemHost for Host {}
impl TmuxHost for Host {}
impl UiStateHost for Host {}
impl WebViewHost for Host {}

/// MCP の `tools/call` を 1 件通す（`mcp::handle_message` → `build_request` → dispatch）。
/// ツールの断りは Err（`isError` の本文）
fn mcp_call(host: &mut Host, tool: &str, arguments: Value) -> Result<Value, String> {
    let caller_pane = Some(host.root());
    let mut exec = |req| {
        tako_control::dispatch::dispatch(host, req, PaneOrigin::User).map_err(|e| e.to_string())
    };
    let mut session = tako_control::mcp::McpSession {
        caller_pane,
        caller_role: None,
        connected: true,
        exec: &mut exec,
    };
    let msg = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    });
    let reply = tako_control::mcp::handle_message(&msg, &mut session).expect("応答がある");
    if let Some(err) = reply.get("error") {
        return Err(err.to_string());
    }
    let result = &reply["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    if result["isError"] == true {
        return Err(text.to_string());
    }
    serde_json::from_str(text).map_err(|e| format!("応答が JSON でない（{e}）: {text}"))
}

/// 砂場の data / state の置き場を env へ向け、本番を指す env を外す。state の置き場を返す。
/// env を書き換えるので `run_alone!` の子の中でだけ呼ぶ（#2400）
fn sandbox(scratch: &ScratchDir) -> PathBuf {
    tako_core::test_child::assert_alone("sandbox");
    assert!(
        scratch.path().starts_with(std::env::temp_dir()),
        "砂場が一時 dir の外: {}",
        scratch.path().display()
    );
    for key in [
        "TAKO_SOCKET",
        "TAKO_PANE_ID",
        "TAKO_TOKEN",
        LEGACY_ENV,
        "TAKO_1485_LEGACY",
        "TAKO_2929_LEGACY",
    ] {
        std::env::remove_var(key);
    }
    let data = scratch.path().join("data");
    let state = scratch.path().join("state");
    for d in [&data, &state] {
        std::fs::create_dir_all(d).unwrap_or_else(|e| panic!("{} を作れる: {e}", d.display()));
    }
    std::env::set_var("TAKO_DATA_DIR", &data);
    std::env::set_var("TAKO_REMOTE_STATE_DIR", &state);
    // 修正前の腕で落ちることを見るつまみ: 全体を A/B の旧アームで走らせる（修正後の検査が落ちれば正しい）
    if std::env::var_os(FORCE_LEGACY).is_some() {
        std::env::set_var(LEGACY_ENV, "1");
    }
    // 本物の tailscale を呼ばない（この経路は呼ばないはずだが、呼んでも砂場の偽物で終わる）
    let fake = scratch.path().join("tailscale-absent");
    std::env::set_var("TAKO_TAILSCALE_BIN", &fake);
    state
}

/// 「起動していた」の記録を置く（中身は `DesiredState` の形）
fn put_desired(state: &Path) -> PathBuf {
    let desired = state.join("tako-remote.desired");
    std::fs::write(&desired, r#"{"since":1}"#).expect("記録を書ける");
    desired
}

/// drop で置き場の権限を書ける形（0755）へ戻す番。検査が途中で落ちても砂場（`ScratchDir`）が中身を消せる
#[cfg(unix)]
struct WritableAgain(PathBuf);

#[cfg(unix)]
impl Drop for WritableAgain {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// 日本語（かな・漢字・全角の記号）の最初の 1 字
#[cfg(unix)]
fn has_japanese(s: &str) -> Option<char> {
    s.chars()
        .find(|c| matches!(*c as u32, 0x3000..=0x30FF | 0x4E00..=0x9FFF | 0xFF00..=0xFFEF))
}

/// 記録を消せなかった断りの文が表示言語で、記録のパスと次の一手を言う
#[cfg(unix)]
fn assert_intent_refusal(text: &str, lang: Lang, desired: &Path, what: &str) {
    let path = desired.display().to_string();
    assert!(text.contains(&path), "{what}: 記録のパスが無い: {text}");
    assert!(
        text.contains("tako remote stop"),
        "{what}: 次の一手（もう一度止める）が無い: {text}"
    );
    match lang {
        Lang::Ja => {
            assert!(
                text.contains("「起動していた」の記録") && text.contains("消せませんでした"),
                "{what}: 日本語表示の断りが「記録を消せませんでした」でない: {text}"
            );
            assert!(
                text.contains("自動で起動し直します"),
                "{what}: 次の起動で戻ることを言っていない: {text}"
            );
        }
        Lang::En => {
            assert!(
                text.contains("\"was running\" record") && text.contains("could not be removed"),
                "{what}: 英語表示の断りが \"record could not be removed\" でない: {text}"
            );
            assert!(
                text.contains("start again automatically"),
                "{what}: 次の起動で戻ることを言っていない: {text}"
            );
            if let Some(c) = has_japanese(text) {
                panic!("{what}: 英語表示の断りに日本語（{c}）が混ざる: {text}");
            }
        }
    }
}

/// 書けない state の置き場で stop が断り、旧アームは記録に触れない修正前の答えを返す。
/// unix の権限で作る（root は権限を越えて消せるので確かめずに抜ける）
#[cfg(unix)]
#[test]
fn 記録を消せなければ_stop_は断り旧アームは黙る() {
    use std::os::unix::fs::PermissionsExt as _;

    if tako_core::run_alone!(記録を消せなければ_stop_は断り旧アームは黙る) {
        return;
    }
    let scratch = ScratchDir::new("tako-3112");
    let state = sandbox(&scratch);
    let desired = put_desired(&state);
    assert!(
        tako_control::remote::read_desired().is_some(),
        "記録を置けた"
    );

    // 読めるが書けない置き場にする（記録のファイルは消せない）。途中で落ちても砂場を消せるよう、
    // 権限は番が戻す（砂場より後に作るので、砂場より先に drop される）
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let _writable = WritableAgain(state.clone());
    let restore = |p: &Path| {
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755));
    };
    if std::fs::write(state.join("probe"), "x").is_ok() {
        restore(&state);
        eprintln!("権限を越えて書ける（root）ので確かめずに抜ける");
        return;
    }

    // 1 実装の口: 消せなければ Err（`NotFound` ではない誤り）を返し、記録は残る
    let err = tako_control::remote::clear_desired().expect_err("修正後: 消せなければ Err");
    assert_ne!(err.kind(), std::io::ErrorKind::NotFound, "誤り: {err}");
    assert!(desired.exists(), "記録は残っている");

    // stop: もともと止まっている（PID ファイルが無い）ので stop 自体の断りが先に載り、記録の断りが続く
    for (lang, force) in [
        (Lang::Ja, false),
        (Lang::En, false),
        (Lang::Ja, true),
        (Lang::En, true),
    ] {
        set_lang(lang);
        let what = format!("daemon_stop（{lang:?}・force={force}）");
        let refusal = if force {
            tako_control::remote::daemon_force_stop()
        } else {
            tako_control::remote::daemon_stop()
        }
        .expect_err("修正後: 記録を消せないので断る");
        match &refusal {
            RemoteRefusal::StopIntentNotCleared {
                path, prior, error, ..
            } => {
                assert_eq!(path, &desired.display().to_string(), "{what}: 記録のパス");
                assert_eq!(
                    prior.as_deref(),
                    Some(&RemoteRefusal::StopNoPidFile),
                    "{what}: stop 自体の断り（もともと止まっていた）を先に載せる"
                );
                assert!(!error.is_empty(), "{what}: OS の誤りの文がある");
            }
            other => panic!("{what}: 記録を消せなかった断りでない: {other:?}"),
        }
        let text = refusal.text_in(lang);
        assert_intent_refusal(&text, lang, &desired, &what);
        assert!(
            text.starts_with(&RemoteRefusal::StopNoPidFile.text_in(lang)),
            "{what}: stop 自体の断りが先頭に無い: {text}"
        );
        assert!(desired.exists(), "{what}: 記録は残っている");
    }

    // MCP `tako_remote_stop`（GUI の dispatch と同じ口）も同じ断りを表示言語で返す
    let mut host = Host::new();
    for lang in [Lang::Ja, Lang::En] {
        set_lang(lang);
        for args in [json!({}), json!({ "force": true })] {
            let what = format!("MCP tako_remote_stop {args}（{lang:?}）");
            let err = mcp_call(&mut host, "tako_remote_stop", args.clone())
                .expect_err("修正後: MCP もエラーで返す");
            assert_intent_refusal(&err, lang, &desired, &what);
        }
    }

    // 記録が残っている = 次の GUI の起動で自動復帰が daemon を起こす（だから成功と答えてはいけない）
    let decision = tako_control::remote_autostart::probe();
    if tako_control::remote_autostart::platform_supported() {
        assert_eq!(
            decision,
            Ok(()),
            "記録が残ると次の GUI の起動で daemon を起こす判定になる"
        );
    } else {
        assert_eq!(decision, Err(AutostartSkip::Unsupported));
    }

    // A/B の旧アーム: 記録を消せなくても stop 自体の答えをそのまま返す（記録のことは何も言わない）
    set_lang(Lang::Ja);
    std::env::set_var(LEGACY_ENV, "1");
    let legacy = tako_control::remote::daemon_stop();
    let legacy_mcp = mcp_call(&mut host, "tako_remote_stop", json!({}));
    std::env::remove_var(LEGACY_ENV);
    assert_eq!(
        legacy,
        Err(RemoteRefusal::StopNoPidFile),
        "旧アーム: 修正前と同じく記録の断りを載せない"
    );
    let legacy_mcp = legacy_mcp.expect_err("旧アーム（MCP）: stop 自体の断りはそのまま");
    assert!(
        legacy_mcp.contains(&RemoteRefusal::StopNoPidFile.text_in(Lang::Ja))
            && !legacy_mcp.contains("「起動していた」の記録"),
        "旧アーム（MCP）: 修正前と同じく記録の断りを載せない: {legacy_mcp}"
    );
    assert!(
        desired.exists(),
        "旧アームでも記録は残っている（黙って残す）"
    );

    // 置き場を戻してもう一度止めると記録が消え、自動復帰は起こさない判定になる
    restore(&state);
    assert_eq!(
        tako_control::remote::daemon_stop(),
        Err(RemoteRefusal::StopNoPidFile),
        "書けるようになれば記録の断りは消える（stop 自体の答えは修正前と同じ）"
    );
    assert!(!desired.exists(), "記録が消えた");
    assert_eq!(
        tako_control::remote_autostart::probe(),
        Err(AutostartSkip::NotDesired),
        "記録が消えれば起こさない"
    );
}

/// 境界: 記録が無い（`NotFound`）・在って消せる。どちらも `clear_desired` は成功し、stop の答えは修正前と同じ
#[test]
fn 記録が無い_または消せる_stop_は今までどおり() {
    if tako_core::run_alone!(記録が無い_または消せる_stop_は今までどおり) {
        return;
    }
    let scratch = ScratchDir::new("tako-3112-ok");
    let state = sandbox(&scratch);
    set_lang(Lang::Ja);
    let desired = state.join("tako-remote.desired");

    // 記録が無い = 消えているのと同じ（`NotFound` は成功）
    assert!(!desired.exists());
    tako_control::remote::clear_desired().expect("記録が無ければ成功");
    assert_eq!(
        tako_control::remote::daemon_stop(),
        Err(RemoteRefusal::StopNoPidFile),
        "記録が無い stop は修正前と同じ答え"
    );
    // MCP `tako_remote_stop` も修正前と同じ断り（記録の断りを足さない）
    let mut host = Host::new();
    let err = mcp_call(&mut host, "tako_remote_stop", json!({}))
        .expect_err("止める daemon が居ないので断る（修正前と同じ）");
    assert!(
        err.contains(&RemoteRefusal::StopNoPidFile.text_in(Lang::Ja))
            && !err.contains("「起動していた」の記録"),
        "記録が無い MCP の stop は修正前と同じ答え: {err}"
    );

    // 在って消せる: 消える・stop の答えは修正前と同じ
    put_desired(&state);
    std::fs::write(state.join("tako-remote.autostart"), "{}").expect("直近の結果");
    std::fs::write(state.join("tako-remote.exit"), "{}").expect("降りた理由");
    tako_control::remote::clear_desired().expect("消せれば成功");
    for name in [
        "tako-remote.desired",
        "tako-remote.autostart",
        "tako-remote.exit",
    ] {
        assert!(!state.join(name).exists(), "{name} が消えた");
    }
    put_desired(&state);
    assert_eq!(
        tako_control::remote::daemon_stop(),
        Err(RemoteRefusal::StopNoPidFile),
        "記録が消せる stop は修正前と同じ答え"
    );
    assert!(!desired.exists(), "stop で記録が消えた");
    assert_eq!(
        tako_control::remote_autostart::probe(),
        Err(AutostartSkip::NotDesired),
        "記録が消えれば起こさない"
    );
}

// ---- 番犬（ソースの形） ------------------------------------------------------------------------

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

fn remote_src() -> String {
    let raw = std::fs::read_to_string(workspace_root().join(REMOTE))
        .unwrap_or_else(|e| panic!("{REMOTE} が読める: {e}"));
    production_range::production(&raw, REMOTE)
}

/// `needle` を含む行から、同じ字下げの `}` までの窓（開始の 1-based 行番号と本文）
fn fn_window(src: &str, needle: &str) -> Option<(usize, String)> {
    let lines: Vec<&str> = src.lines().collect();
    let start = lines.iter().position(|l| l.contains(needle))?;
    let indent = lines[start].len() - lines[start].trim_start().len();
    let close = format!("{}}}", " ".repeat(indent));
    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, l)| **l == close)
        .map(|(i, _)| i)
        .unwrap_or(lines.len() - 1);
    Some((start + 1, lines[start..=end].join("\n")))
}

/// 窓のコードの行（注釈の行を除く）を (1-based の行番号, 字下げを外した行) で
fn code_lines(at: usize, window: &str) -> Vec<(usize, String)> {
    window
        .lines()
        .enumerate()
        .map(|(i, l)| (at + i, l.trim_start().to_string()))
        .filter(|(_, l)| !l.starts_with("//"))
        .collect()
}

/// 結果を捨てる形（`let _ =` / `.ok()` / `drop(` / 結果を受けない式文）
fn discards(line: &str, call: &str) -> bool {
    line.starts_with("let _")
        || line.contains(".ok()")
        || line.contains("drop(")
        || line.starts_with(&format!("{call};"))
}

/// 修正の形が崩れている箇所（`file:line — 理由`）
fn offenders(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |line: usize, why: &str| out.push(format!("{REMOTE}:{line} — {why}"));

    // 1. `clear_desired` は消せたかを返し、記録の削除の結果を捨てない
    match fn_window(src, "pub fn clear_desired(") {
        None => push(0, "`clear_desired` が無い（走査の空振り）"),
        Some((at, window)) => {
            let head = window.lines().next().unwrap_or_default();
            if !head.contains("Result<") {
                push(
                    at,
                    "`clear_desired` が消せたかを返さない（`io::Result` でない）。記録が残っても呼び手は気づけず、\
                     次の GUI の起動で daemon が戻る（#3112）",
                );
            }
            let lines = code_lines(at, &window);
            let removals: Vec<&(usize, String)> = lines
                .iter()
                .filter(|(_, l)| l.contains("desired_path()"))
                .collect();
            if removals.is_empty() {
                push(
                    at,
                    "`clear_desired` が「起動していた」の記録を消していない（#1485）",
                );
            }
            for (line, text) in removals {
                if discards(text, "std::fs::remove_file(desired_path())")
                    || !text.contains("remove_record(")
                {
                    push(
                        *line,
                        "「起動していた」の記録の削除の結果を捨てている（`remove_record` で受けて返す。\
                         `NotFound` だけを成功にする口。#3112）",
                    );
                }
            }
        }
    }

    // 2. `forget_if_stopped` は消せなかったら断る
    match fn_window(src, "fn forget_if_stopped(") {
        None => push(0, "`forget_if_stopped` が無い（走査の空振り）"),
        Some((at, window)) => {
            let lines = code_lines(at, &window);
            for (line, text) in lines.iter().filter(|(_, l)| l.contains("clear_desired()")) {
                if discards(text, "clear_desired()") {
                    push(
                        *line,
                        "`clear_desired` の結果を捨てている = 記録を消せなくても stop が成功と答える（#3112）",
                    );
                }
            }
            if !lines.iter().any(|(_, l)| l.contains("intent_not_cleared(")) {
                push(
                    at,
                    "記録を消せなかったときに断っていない（`intent_not_cleared` = \
                     `RemoteRefusal::StopIntentNotCleared` を返す。#3112）",
                );
            }
        }
    }

    // 3. A/B の門は検証プロセスの内側（本番の GUI では効かない）・env を読むのはそこ 1 か所
    match fn_window(src, "fn issue3112_legacy()") {
        None => push(0, "`issue3112_legacy` が無い（走査の空振り）"),
        Some((at, window)) => {
            let lines = code_lines(at, &window);
            if !lines
                .iter()
                .any(|(_, l)| l.contains("is_verification_process()"))
            {
                push(
                    at,
                    "A/B（`TAKO_3112_LEGACY`）が検証プロセスの門の外で読まれる = 本番の GUI で旧挙動に戻せる",
                );
            }
        }
    }
    let reads: Vec<usize> = src
        .lines()
        .enumerate()
        .filter(|(_, l)| {
            !l.trim_start().starts_with("//") && l.contains("std::env::var(ISSUE3112_LEGACY_ENV)")
        })
        .map(|(i, _)| i + 1)
        .collect();
    if reads.len() != 1 {
        push(
            reads.first().copied().unwrap_or(0),
            "`TAKO_3112_LEGACY` を読む場所が 1 か所でない（門を通らない読みができる）",
        );
    }
    out
}

#[test]
fn 記録の削除の結果を捨てない() {
    let found = offenders(&remote_src());
    assert!(
        found.is_empty(),
        "#3112 の不変条件が壊れている:\n  {}",
        found.join("\n  ")
    );
}

/// 注入した行の 1-based の行番号
fn line_of(src: &str, needle: &str) -> usize {
    src.lines()
        .position(|l| l.contains(needle))
        .map(|i| i + 1)
        .unwrap_or_else(|| panic!("注入した行 `{needle}` が見つからない"))
}

/// 修正前の形へ戻した注入を file:line で名指しできる
#[test]
fn 逆戻りを名指しできる() {
    let base = remote_src();
    let inject = |from: &str, to: &str| -> String {
        let s = base.replace(from, to);
        assert!(s != base, "注入の対象が見つからない: {from}");
        s
    };
    let named = |s: &str, at: usize, what: &str| {
        let found = offenders(s);
        let want = format!("{REMOTE}:{at} ");
        assert!(
            found.iter().any(|o| o.starts_with(&want)),
            "{what} を {want} で名指しできていない: {found:?}"
        );
    };

    // 注入 1: 記録の削除の結果を `let _ =` で捨てる（修正前の `clear_desired` の形）
    let s = inject(
        "    let desired = remove_record(&desired_path());\n",
        "    let _ = std::fs::remove_file(desired_path());\n    let desired = Ok(());\n",
    );
    named(
        &s,
        line_of(&s, "let _ = std::fs::remove_file(desired_path());"),
        "削除の結果を捨てる形",
    );

    // 注入 2: `clear_desired` が消せたかを返さない（修正前のシグネチャ）
    let s = inject(
        "pub fn clear_desired() -> io::Result<()> {",
        "pub fn clear_desired() {",
    );
    named(
        &s,
        line_of(&s, "pub fn clear_desired() {"),
        "消せたかを返さない形",
    );

    // 注入 3: 呼び手が結果を `let _ =` で捨てる（修正前の `forget_if_stopped` の形）
    let s = inject(
        "if let Err(error) = clear_desired() {",
        "let _ = clear_desired();\n        if let Err(error) = Ok::<(), io::Error>(()) {",
    );
    named(
        &s,
        line_of(&s, "let _ = clear_desired();"),
        "呼び手が結果を捨てる形",
    );

    // 注入 4: 呼び手が結果を `.ok()` で捨てる
    let s = inject(
        "if let Err(error) = clear_desired() {",
        "clear_desired().ok();\n        if let Err(error) = Ok::<(), io::Error>(()) {",
    );
    named(
        &s,
        line_of(&s, "clear_desired().ok();"),
        "呼び手が `.ok()` で捨てる形",
    );

    // 注入 5: 消せなかったのに断らない（stop の結果をそのまま返す）
    let s = inject(
        "                return Err(intent_not_cleared(result.err(), &error));\n",
        "                let _ = &error;\n",
    );
    named(
        &s,
        line_of(&s, "fn forget_if_stopped("),
        "消せなかったのに断らない形",
    );

    // 注入 6: A/B の門を外す（本番の GUI で旧挙動に戻せる）
    let s = inject(
        "fn issue3112_legacy() -> bool {\n    tako_core::paths::is_verification_process()\n        && matches!(",
        "fn issue3112_legacy() -> bool {\n    true\n        && matches!(",
    );
    named(
        &s,
        line_of(&s, "fn issue3112_legacy()"),
        "A/B の門の外で env を読む形",
    );
}
