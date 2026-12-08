//! 器の kill の失敗を「既に無い」と区別する（#3109）。
//!
//! `Backend::kill`（tmux）は修正前、`tmux kill-session` の結果を捨てて常に `Ok` を返していた。
//! 器の tmux サーバーが上限（5 秒）まで応答しない（`TimedOut`）・tmux を起こせない（`Spawn`）も
//! 「既に無い」と同じく潰したので、閉じたペインの中の claude が裏で動き続けても誰にも見えなかった。
//!
//! ここでは偽の tmux（`TAKO_TMUX_BIN`）で kill を失敗させ、**このテストバイナリを子の役で起こし直して**
//! 修正後と修正前（`TAKO_3109_LEGACY=1`）を並べる（tmux の実行ファイルの解決と A/B の門はプロセスで
//! 1 回だけ決まるので、腕ごとに起こし直す）。本物の tmux は詰まらせない（偽物を起こすだけ）。
//!
//! - 修正後: 打ち切り・起こせない・`Permission denied`・`server exited unexpectedly` は誤り、
//!   「無い」系（実測とソースで確かめた 4 文言）と成功は `Ok`
//! - 修正前: どれも `Ok`

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tako_core::backend::{SessionBackend, SessionRef, TmuxBackend};

/// 子の役を選ぶ env（このテストバイナリを起こし直したときだけ立つ）
const ROLE_ENV: &str = "TAKO_3109_KILL_ROLE";
/// 偽の tmux の振る舞いを選ぶ env（偽の tmux が読む）
const FAKE_ENV: &str = "TAKO_3109_FAKE";
/// kill の対象（偽の tmux は名前を見ない）
const SESSION: &str = "tako-3109kill";

/// 偽の tmux。`-V` は本物を名乗り（ターゲット構文の判定を通す）、kill-session は [`FAKE_ENV`] の
/// 振る舞いをする。文言は tmux 3.6b の隔離ソケットでの実測そのまま（パスだけ伏せた）
const FAKE_TMUX: &str = r#"#!/bin/sh
case " $* " in
  *" -V "*) echo 'tmux 3.6b'; exit 0 ;;
esac
case "$TAKO_3109_FAKE" in
  ok) exit 0 ;;
  hang) exec sleep 30 ;;
  gone) echo "can't find session: tako-3109kill" >&2; exit 1 ;;
  empty) echo "no current target" >&2; exit 1 ;;
  refused) echo "no server running on /tmp/tmux-0/sock" >&2; exit 1 ;;
  enoent) echo "error connecting to /tmp/tmux-0/sock (No such file or directory)" >&2; exit 1 ;;
  eacces) echo "error connecting to /tmp/tmux-0/sock (Permission denied)" >&2; exit 1 ;;
  exited) echo "server exited unexpectedly" >&2; exit 1 ;;
esac
exit 2
"#;

/// 子が出した `RESULT …` を読む（#2248: 直列の libtest は `test 子の役 ... ` の後ろへ改行なしで続けるので、
/// 行頭ではなく行の途中から拾う）。`Ok(())` = kill が成功、`Err(文)` = kill の誤り
fn parse_result(stdout: &str) -> Option<Result<(), String>> {
    let (_, rest) = stdout.split_once("RESULT ")?;
    let line = rest.lines().next().unwrap_or("");
    if line == "ok" {
        return Some(Ok(()));
    }
    line.strip_prefix("err ").map(|e| Err(e.to_string()))
}

/// 子の役を起こして kill の結果を返す（修正後の打ち切りは 5 秒で返る）
fn run_child(bin: &Path, fake: &str, legacy: bool) -> (Result<(), String>, Duration) {
    let exe = std::env::current_exe().expect("テストバイナリ");
    let mut cmd = Command::new(exe);
    // 子は直列で起こし、出力の形を親の env（RUST_TEST_THREADS）に依らず 1 つに決める（#2248）
    cmd.args([
        "--exact",
        "子の役",
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ])
    .env(ROLE_ENV, "kill")
    .env("TAKO_TMUX_BIN", bin)
    .env(FAKE_ENV, fake)
    .env_remove("TAKO_3109_LEGACY")
    .stdin(Stdio::null())
    .stderr(Stdio::null());
    if legacy {
        cmd.env("TAKO_3109_LEGACY", "1");
    }
    let started = Instant::now();
    let out = cmd.output().expect("子の役を起こす");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let result = parse_result(&stdout)
        .unwrap_or_else(|| panic!("子の役が RESULT を出していない（{fake}）: {stdout}"));
    (result, started.elapsed())
}

/// 子の役: 親が選んだ偽の tmux で `TmuxBackend::kill` を 1 回呼び、結果を 1 行で出す
#[test]
#[ignore = "issue3109 のテストが自分を起こし直したときだけ動く"]
fn 子の役() {
    if std::env::var(ROLE_ENV).as_deref() != Ok("kill") {
        return;
    }
    let backend = TmuxBackend::with_socket("tako-3109-fake".into());
    let session = SessionRef::new(SESSION).unwrap();
    match backend.kill(&session) {
        Ok(()) => println!("RESULT ok"),
        Err(e) => println!("RESULT err {e}"),
    }
}

fn fake_dir() -> (tako_core::test_residue::ScratchDir, std::path::PathBuf) {
    let dir = tako_core::test_residue::ScratchDir::new("issue3109-kill");
    let bin = dir.path().join("tmux");
    tako_core::fake_exec::write_script(&bin, FAKE_TMUX);
    (dir, bin)
}

/// 受け入れ条件 1: 打ち切り（`TimedOut`）は修正後に誤り・修正前は `Ok`
#[test]
fn 打ち切りは誤りで返し旧腕はokへ戻る() {
    let (_dir, bin) = fake_dir();
    // 2 つの腕を並べて走らせる（どちらも上限の 5 秒を待つ）
    let fixed = {
        let bin = bin.clone();
        std::thread::spawn(move || run_child(&bin, "hang", false))
    };
    let legacy = run_child(&bin, "hang", true);
    let fixed = fixed.join().unwrap();
    eprintln!("打ち切り: 修正後 {fixed:?} / 修正前 {legacy:?}");
    assert!(
        fixed
            .0
            .as_ref()
            .is_err_and(|e| e.contains("5 秒応答しない")),
        "修正後は打ち切りを誤りで返す: {fixed:?}"
    );
    assert_eq!(legacy.0, Ok(()), "修正前（A/B）は打ち切りも Ok");
}

/// 受け入れ条件 1: tmux を起こせない（`Spawn`）は修正後に誤り・修正前は `Ok`。
/// 起こせない理由が `No such file or directory` でも「器が無い」とは読まない
#[test]
fn 起こせないは誤りで返し旧腕はokへ戻る() {
    let dir = tako_core::test_residue::ScratchDir::new("issue3109-spawn");
    let missing = dir.path().join("no-such-tmux");
    let (fixed, _) = run_child(&missing, "ok", false);
    let (legacy, _) = run_child(&missing, "ok", true);
    assert!(
        fixed
            .as_ref()
            .is_err_and(|e| e.contains("tmux を実行できない")),
        "修正後は起こせないを誤りで返す: {fixed:?}"
    );
    assert_eq!(legacy, Ok(()), "修正前（A/B）は起こせないも Ok");
}

/// 「無い」系は修正後も `Ok`（潰す）、生死が分からない断りは誤り
#[test]
fn 無い系だけを潰す() {
    let (_dir, bin) = fake_dir();
    for (fake, ok) in [
        ("ok", true),
        ("gone", true),
        ("empty", true),
        ("refused", true),
        ("enoent", true),
        ("eacces", false),
        ("exited", false),
    ] {
        let (result, _) = run_child(&bin, fake, false);
        assert_eq!(result.is_ok(), ok, "{fake}: {result:?}");
        if let Err(e) = &result {
            assert!(
                !e.contains("/tmp/tmux-0"),
                "誤りの文にソケットのパスを出さない（#927）: {e}"
            );
        }
    }
}
