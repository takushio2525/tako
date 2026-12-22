//! 実経路: `tako remote stop` が「起動していた」の記録（`tako-remote.desired`）を消せなくても成功と答えない
//! （Issue #3112）。
//!
//! 修正前（このテストの A/B の旧アーム `TAKO_3112_LEGACY=1` で再現）: 本物の daemon を止めた後、記録を消せない
//! （state の置き場が読めるが書けない）と、記録が残ったまま `{"stopped": true}` と終了コード 0 で答えた。
//! 残った記録で次の GUI の起動が daemon を起こし直す（`tako remote status` が `desired: true`・`running: false`）。
//!
//! いま（FR-6.37）: 同じ状態の stop は終了コード 1・stderr に記録のパスと消し方（日英）を出し、stdout には
//! 何も書かない。境界: 記録がもともと無い（`NotFound`）stop は今までどおり終了コード 0。
//!
//! **ビルドした `tako` をそのまま**叩く（どれも GUI の要らない手元の処理）。本物の daemon は
//! `TAKO_REMOTE_TEST_MODE=1`（serve を張らない）+ 偽の tailscale + 専用の tmux ソケットで起こし、必ず畳む。
//! tmux が無い環境では daemon が起動を拒むので走らせず、そのことを stderr に 1 行出す
//! （`I3112_REQUIRE_DAEMON=1` なら走らなかったことを失敗にする = 手元の受け入れで skip でないことを示す）。
//! 本番の data dir・GUI・tailscale へ届かないよう、`TAKO_*` を全部外して一時の置き場だけを渡す。
//!
//! A/B: `TAKO_3112_CLI_BIN=<修正前の tako>` で別のバイナリを叩ける（修正前は「修正後」の検査で落ちる）。
//! `I3112_FORCE_LEGACY=1` を付けると全ケースを同じバイナリの旧アーム（`TAKO_3112_LEGACY=1`）で叩く
//! （「修正後」の検査が終了コード 0 で落ちることを手元で見る。CI では付けない）。
//! `I3112_DUMP=<dir>` を付けると各ケースの出力を書き出す（修正前後の突き合わせ用）。
//!
//! unix だけで走らせる（権限で「読めるが書けない」置き場を作る・偽の tailscale が sh のスクリプト）。
//! 断りの文の日英の対は OS に依らない 1 か所（`RemoteRefusal::text_in`）で、両 OS の番犬
//! （`crates/tako-control/tests/issue1762_dispatch_error_lang.rs`）が表で見る
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use tako_core::test_residue::ScratchDir;

/// 叩くバイナリ（既定はこの木でビルドした `tako`。A/B は `TAKO_3112_CLI_BIN`）
fn tako() -> PathBuf {
    std::env::var_os("TAKO_3112_CLI_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_tako")))
}

/// 偽の tailscale（`status` はノード名だけ・serve の設定は空。`TAKO_REMOTE_TEST_MODE=1` は serve を張らない）
const FAKE_TAILSCALE: &str = "#!/bin/sh\n\
    case \"$1 $2\" in\n\
    \"--version \"*) echo 1.0.0-fake ;;\n\
    \"status \"*) echo '{\"BackendState\":\"Running\",\"Self\":{\"DNSName\":\"fake-3112.tailfake.ts.net.\"}}' ;;\n\
    \"serve status\") echo '{}' ;;\n\
    *) exit 1 ;;\n\
    esac\n";

/// 1 ケース分の砂場: data（表示言語）・発見の置き場・remote の state・ホーム `hm`・偽の tailscale・tmux のソケット名
struct Sandbox {
    dir: ScratchDir,
    tmux: String,
}

#[derive(Debug)]
struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Sandbox {
    fn new(lang: &str, name: &str) -> Self {
        let dir = ScratchDir::new("i3112c");
        for d in ["data", "disc", "state", "hm"] {
            let d = dir.path().join(d);
            std::fs::create_dir_all(&d).unwrap_or_else(|e| panic!("{} を作れる: {e}", d.display()));
        }
        // 書かないと system = 実行環境のロケールで決まり、CI と手元で答えが変わる
        std::fs::write(
            dir.path().join("data/settings.json"),
            format!("{{\"language\":\"{lang}\"}}"),
        )
        .expect("settings.json を書ける");
        let ts = dir.path().join("tailscale-fake");
        std::fs::write(&ts, FAKE_TAILSCALE).expect("偽 tailscale を書ける");
        std::fs::set_permissions(&ts, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let tmux = format!("t3112c-{}-{lang}-{name}", std::process::id());
        Self { dir, tmux }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn state(&self) -> PathBuf {
        self.path().join("state")
    }

    fn desired(&self) -> PathBuf {
        self.state().join("tako-remote.desired")
    }

    /// `TAKO_*` を外して隔離の置き場だけを渡した `tako <args>`（`legacy` = A/B の旧アーム）
    fn run(&self, args: &[&str], legacy: bool) -> Out {
        let mut command = Command::new(tako());
        command
            .args(args)
            .current_dir(self.path().join("hm"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy().to_string();
            if key.starts_with("TAKO_") || key.starts_with("CLAUDE") || key == "CODEX_HOME" {
                command.env_remove(key);
            }
        }
        command
            .env("TAKO_ISOLATED", "1")
            .env("TAKO_DATA_DIR", self.path().join("data"))
            .env("TAKO_DISCOVERY_DIR", self.path().join("disc"))
            .env("TAKO_REMOTE_STATE_DIR", self.state())
            .env("TAKO_REMOTE_TEST_MODE", "1")
            .env("TAKO_TAILSCALE_BIN", self.path().join("tailscale-fake"))
            .env("TAKO_TMUX_SOCKET", &self.tmux)
            .env("HOME", self.path().join("hm"));
        // `I3112_FORCE_LEGACY=1` = 全ケースを A/B の旧アームで叩く（修正前の腕で落ちることを手元で見る）
        if legacy || std::env::var_os("I3112_FORCE_LEGACY").is_some() {
            command.env("TAKO_3112_LEGACY", "1");
        }
        let out = command.output().expect("tako が終わる");
        Out {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    /// PID ファイルの pid（無ければ `None`）
    fn daemon_pid(&self) -> Option<u32> {
        std::fs::read_to_string(self.state().join("tako-remote.pid"))
            .ok()?
            .lines()
            .next()?
            .trim()
            .parse()
            .ok()
    }

    /// `tako remote status` の JSON
    fn status(&self) -> serde_json::Value {
        let out = self.run(&["remote", "status"], false);
        serde_json::from_str(&out.stdout)
            .unwrap_or_else(|e| panic!("status が JSON でない（{e}）: {out:?}"))
    }

    fn set_mode(&self, mode: u32) {
        std::fs::set_permissions(self.state(), std::fs::Permissions::from_mode(mode))
            .expect("state の置き場の権限を変えられる");
    }

    /// 読めるが書けない置き場が作れたか（root は権限を越えて書ける）
    fn read_only_holds(&self) -> bool {
        std::fs::write(self.state().join("probe"), "x").is_err()
    }
}

/// 起こした daemon を必ず畳む（置き場の権限を戻す → stop → 覚えた pid を SIGTERM → 残れば SIGKILL → 器を消す）
struct Daemon<'a> {
    sb: &'a Sandbox,
    pid: Option<u32>,
}

impl Drop for Daemon<'_> {
    fn drop(&mut self) {
        self.sb.set_mode(0o755);
        let _ = self.sb.run(&["remote", "stop"], false);
        if let Some(pid) = self.pid {
            let _ = Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .stderr(Stdio::null())
                .status();
            for _ in 0..50 {
                let alive = Command::new("kill")
                    .args(["-0", &pid.to_string()])
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success());
                if !alive {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .stderr(Stdio::null())
                .status();
        }
        // 器のソケットファイルまで消す 1 実装（tmux は kill-server の後もファイルを残す = #2393）
        tako_core::tmux_backend::kill_server(&self.sb.tmux);
    }
}

/// 本物の daemon を起こす（失敗は落とす）。記録が置かれたことまで確かめる
fn start<'a>(sb: &'a Sandbox) -> Daemon<'a> {
    let out = sb.run(&["remote", "start"], false);
    let daemon = Daemon {
        sb,
        pid: sb.daemon_pid(),
    };
    assert_eq!(out.code, 0, "daemon を起こせる: {out:?}");
    assert!(daemon.pid.is_some(), "PID ファイルができる");
    assert!(
        sb.desired().exists(),
        "start で「起動していた」の記録が置かれる"
    );
    daemon
}

fn has_japanese(s: &str) -> Option<char> {
    s.chars()
        .find(|c| matches!(*c as u32, 0x3000..=0x30FF | 0x4E00..=0x9FFF | 0xFF00..=0xFFEF))
}

fn dump(name: &str, out: &Out) {
    if let Some(dir) = std::env::var_os("I3112_DUMP").map(PathBuf::from) {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(
            dir.join(format!("{name}.txt")),
            format!(
                "exit={}\n--- stdout\n{}--- stderr\n{}",
                out.code, out.stdout, out.stderr
            ),
        );
    }
}

/// 本物の daemon のケースを走らせるか（tmux が無ければ daemon が起動を拒む）。走らないことを 1 行で残す
fn daemon_available(what: &str) -> bool {
    let ok = tako_core::backend::capabilities().detached_access;
    if ok {
        eprintln!("[issue3112 remote stop] {what}: 本物の daemon で走った");
    } else {
        eprintln!(
            "[issue3112 remote stop] {what}: tmux が無い（remote daemon は起動を拒む）ので走らせていない"
        );
        assert!(
            std::env::var("I3112_REQUIRE_DAEMON").as_deref() != Ok("1"),
            "I3112_REQUIRE_DAEMON=1 なのに本物の daemon のケースを走らせていない（tmux が無い）"
        );
    }
    ok
}

/// 修正後: 書けない置き場で止めると、daemon は止まるが成功と答えず、記録のパスと消し方を表示言語で出す
#[test]
fn 書けない置き場で止めると成功と答えない() {
    if !daemon_available("書けない置き場で止める（修正後）") {
        return;
    }
    for lang in ["ja", "en"] {
        let sb = Sandbox::new(lang, "fixed");
        let daemon = start(&sb);
        sb.set_mode(0o555);
        if !sb.read_only_holds() {
            eprintln!("権限を越えて書ける（root）ので確かめずに抜ける");
            return;
        }
        let out = sb.run(&["remote", "stop"], false);
        dump(&format!("fixed-{lang}"), &out);
        let desired = sb.desired().display().to_string();
        assert_ne!(
            out.code, 0,
            "[{lang}] 記録を消せない stop は非 0 で終わる: {out:?}"
        );
        assert!(
            out.stdout.trim().is_empty(),
            "[{lang}] 断りは stdout に成功の JSON を書かない: {out:?}"
        );
        assert!(
            out.stderr.contains(&desired) && out.stderr.contains("tako remote stop"),
            "[{lang}] 記録のパスと次の一手を出す: {out:?}"
        );
        match lang {
            "ja" => assert!(
                out.stderr
                    .contains("リモートサーバーは止まっていますが、「起動していた」の記録")
                    && out.stderr.contains("自動で起動し直します"),
                "[ja] 日本語の断り: {out:?}"
            ),
            _ => {
                assert!(
                    out.stderr
                        .contains("the remote server is stopped, but its \"was running\" record")
                        && out.stderr.contains("start again automatically"),
                    "[en] 英語の断り: {out:?}"
                );
                // 見るのは断り（`error: ` から後ろ）。その前の行は停止の後片付け（serve の相手の解決）が出す
                // stderr の診断で、診断は日本語のまま（#2365 の方針。偽 tailscale のノード名が URL と違うので出る）
                let refusal = out
                    .stderr
                    .find("error: ")
                    .map(|at| &out.stderr[at..])
                    .unwrap_or_else(|| panic!("[en] `error: ` の行が無い: {out:?}"));
                assert_eq!(
                    has_japanese(refusal),
                    None,
                    "[en] 英語表示の断りに日本語が混ざらない: {out:?}"
                );
            }
        }
        // daemon は止まっていて、記録は残る（= このままでは次の GUI の起動で戻る）
        let status = sb.status();
        assert_eq!(
            status["running"], false,
            "[{lang}] daemon は止まった: {status}"
        );
        assert_eq!(status["desired"], true, "[{lang}] 記録は残る: {status}");

        // 置き場を戻してもう一度止めると記録が消える（stop 自体は「もう止まっている」で非 0 = 修正前と同じ）
        sb.set_mode(0o755);
        let again = sb.run(&["remote", "stop"], false);
        dump(&format!("fixed-again-{lang}"), &again);
        assert!(
            !sb.desired().exists(),
            "[{lang}] 書けるようになれば消える: {again:?}"
        );
        assert_eq!(sb.status()["desired"], false, "[{lang}] 記録が消えた");
        drop(daemon);
    }
}

/// A/B の旧アーム（修正前の形）: 記録が残ったまま `{"stopped": true}` と終了コード 0
#[test]
fn 旧アームは記録が残っても成功と答える() {
    if !daemon_available("書けない置き場で止める（旧アーム）") {
        return;
    }
    let sb = Sandbox::new("ja", "legacy");
    let daemon = start(&sb);
    sb.set_mode(0o555);
    if !sb.read_only_holds() {
        eprintln!("権限を越えて書ける（root）ので確かめずに抜ける");
        return;
    }
    let out = sb.run(&["remote", "stop"], true);
    dump("legacy-ja", &out);
    assert_eq!(
        out.code, 0,
        "旧アーム: 成功と答える（修正前の嘘の成功）: {out:?}"
    );
    let reply: serde_json::Value = serde_json::from_str(&out.stdout)
        .unwrap_or_else(|e| panic!("旧アーム: stdout が JSON（{e}）: {out:?}"));
    assert_eq!(reply["stopped"], true, "旧アーム: stopped: true: {out:?}");
    assert!(sb.desired().exists(), "旧アーム: 記録は残っている");
    let status = sb.status();
    assert_eq!(status["running"], false, "daemon は止まった: {status}");
    assert_eq!(
        status["desired"], true,
        "記録が残る = 次の GUI の起動で daemon が戻る: {status}"
    );
    drop(daemon);
}

/// 境界: 記録がもともと無い（`NotFound`）stop は今までどおり成功する
#[test]
fn 記録が無い_stop_は今までどおり成功する() {
    if !daemon_available("記録が無い stop") {
        return;
    }
    let sb = Sandbox::new("ja", "notfound");
    let daemon = start(&sb);
    std::fs::remove_file(sb.desired()).expect("記録を先に消せる");
    let out = sb.run(&["remote", "stop"], false);
    dump("notfound-ja", &out);
    assert_eq!(out.code, 0, "記録が無い stop は成功: {out:?}");
    let reply: serde_json::Value = serde_json::from_str(&out.stdout)
        .unwrap_or_else(|e| panic!("stdout が JSON（{e}）: {out:?}"));
    assert_eq!(reply["stopped"], true, "stopped: true: {out:?}");
    assert!(
        !out.stderr.contains("「起動していた」の記録"),
        "記録の断りを出さない: {out:?}"
    );
    drop(daemon);
}

/// 境界: daemon も記録も無い stop は修正前と同じ断り（記録の断りを足さない）。tmux が無くても走る
#[test]
fn 何も無い_stop_は修正前と同じ断り() {
    let sb = Sandbox::new("ja", "nothing");
    let out = sb.run(&["remote", "stop"], false);
    dump("nothing-ja", &out);
    assert_ne!(
        out.code, 0,
        "止める daemon が居ない stop は非 0（修正前と同じ）: {out:?}"
    );
    assert!(
        out.stderr
            .contains("リモートサーバーが起動していない（PID ファイルが無い）"),
        "修正前と同じ断り: {out:?}"
    );
    assert!(
        !out.stderr.contains("「起動していた」の記録"),
        "記録が無いので記録の断りを足さない: {out:?}"
    );
}
