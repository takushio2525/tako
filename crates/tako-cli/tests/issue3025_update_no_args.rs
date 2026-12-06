//! 実経路: 引数なしの `tako update` は `tako update status` と同じ要求を送り、同じ出力（stdout /
//! stderr）と同じ終了コードで終わる（Issue #3025）。
//!
//! 修正前は update のサブコマンドが必須で、`tako update` は使い方を出すだけ（終了コード 2・GUI へ何も
//! 送らない）だった。`--help` の説明（「引数なしで配布系統・現在バージョン・重複 CLI を表示する」）と
//! MCP `tako_update` の action の省略（dispatch の `unwrap_or("status")`）が言うとおり、素の `tako update`
//! を status へ落とす（#322 の最簡形）。要求の組み立ての単体テストは `main.rs` の
//! `issue3025_引数なしのupdateはstatusと同じ要求`（Windows でも回る）。
//!
//! **ビルドした `tako` をそのまま**叩く。GUI の代わりに要求を記録して決まった応答を返す受け口
//! （偽の GUI）を立てる。本物の更新は走らない（偽の GUI は status の形の固定の JSON を返すだけ）。
//! 本番の data dir・GUI へ届かないよう `TAKO_*` を全部外して一時の置き場と偽の GUI の口だけを渡す。
//! unix だけ（偽の GUI が Unix domain socket）

#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tako_control::protocol::ResponseEnvelope;
use tako_core::test_residue::ScratchDir;

struct Sandbox {
    dir: ScratchDir,
}

impl Sandbox {
    fn new() -> Self {
        // 偽の GUI の socket が macOS の上限（104 バイト）に収まるよう短い名前にする
        let dir = ScratchDir::new("i3025u");
        for d in ["data", "disc", "home", "tmp", "w"] {
            std::fs::create_dir_all(dir.path().join(d)).expect("砂場を作れる");
        }
        std::fs::write(
            dir.path().join("data/settings.json"),
            "{\"language\":\"ja\"}",
        )
        .expect("settings.json を書ける");
        Self { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// 要求を記録し、`update` には status の形の固定の `result` を返す偽の GUI
    fn fake_gui(&self, tag: &str) -> (PathBuf, Arc<Mutex<Vec<Value>>>) {
        let path = self.path().join(format!("{tag}.sock"));
        let listener = UnixListener::bind(&path).expect("受け口を作れる");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let mut line = String::new();
                let _ =
                    BufReader::new(stream.try_clone().expect("複製できる")).read_line(&mut line);
                let request: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                let result = match request["method"].as_str() {
                    Some("update") => json!({
                        "install_method": "zip",
                        "current_version": "0.0.0-test",
                        "channel": "stable",
                        "duplicate_clis": [],
                    }),
                    _ => Value::Null,
                };
                log.lock().unwrap().push(request);
                let reply = ResponseEnvelope::ok(1, result);
                let mut stream = stream;
                let _ = writeln!(
                    stream,
                    "{}",
                    serde_json::to_string(&reply).expect("応答を組める")
                );
            }
        });
        (path, seen)
    }

    /// `tako <args>` を偽の GUI へ向けて走らせる。返すのは出力と、GUI へ届いた要求の
    /// （method, params）の並び（id / token は比べない）
    fn run(&self, tag: &str, args: &[&str]) -> (Out, Vec<Value>) {
        let (socket, seen) = self.fake_gui(tag);
        let mut command = Command::new(env!("CARGO_BIN_EXE_tako"));
        command
            .args(args)
            .current_dir(self.path().join("w"))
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
            .env("PATH", "/usr/bin:/bin")
            .env("SHELL", "/bin/sh")
            .env("TAKO_ISOLATED", "1")
            .env("TAKO_DATA_DIR", self.path().join("data"))
            .env("TAKO_DISCOVERY_DIR", self.path().join("disc"))
            .env("HOME", self.path().join("home"))
            .env("TMPDIR", self.path().join("tmp"))
            .env("TAKO_SOCKET", &socket)
            .env("TAKO_TOKEN", "t");
        let out = command.output().expect("tako が終わる");
        let requests = seen
            .lock()
            .unwrap()
            .iter()
            .map(|r| json!({ "method": r["method"], "params": r["params"] }))
            .collect();
        (
            Out {
                code: out.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&out.stdout).to_string(),
                stderr: String::from_utf8_lossy(&out.stderr).to_string(),
            },
            requests,
        )
    }
}

#[derive(Debug, PartialEq)]
struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

#[test]
fn 引数なしのupdateはstatusと同じ要求_出力_終了コード() {
    let sb = Sandbox::new();
    let (bare, bare_requests) = sb.run("bare", &["update"]);
    let (status, status_requests) = sb.run("status", &["update", "status"]);
    eprintln!(
        "[3025] tako update: code={} stdout={:?}\nstderr:\n{}",
        bare.code, bare.stdout, bare.stderr
    );
    assert_eq!(
        status.code, 0,
        "tako update status が偽の GUI で通らない: {status:?}"
    );
    assert!(
        status_requests.len() == 1
            && status_requests[0]["method"] == "update"
            && status_requests[0]["params"]["action"] == "status",
        "tako update status の要求: {status_requests:?}"
    );
    assert_eq!(
        bare_requests, status_requests,
        "引数なしの tako update が status と同じ要求を送らない（#3025）: {bare:?}"
    );
    assert_eq!(
        bare, status,
        "引数なしの tako update の出力・終了コードが status と違う（#3025）"
    );
    assert!(
        bare.stdout.contains("\"install_method\": \"zip\""),
        "応答の JSON がそのまま出る: {bare:?}"
    );
}

/// 境界: 知らない語・update が持たないオプションは、引数なしの形でも GUI へ何も送らずに断る
/// （clap の使い方の誤り = 終了コード 2）。`--json` は status も受けない（出力は常に JSON）
#[test]
fn 知らない語と持たないオプションは引数なしでも断る() {
    let sb = Sandbox::new();
    for (tag, args) in [
        ("foo", &["update", "foo"][..]),
        ("json", &["update", "--json"][..]),
        ("sjson", &["update", "status", "--json"][..]),
        ("chan", &["update", "--channel", "test"][..]),
    ] {
        let (out, requests) = sb.run(tag, args);
        assert_eq!(out.code, 2, "tako {args:?} は使い方の誤りで断る: {out:?}");
        assert!(out.stdout.is_empty(), "tako {args:?} の stdout: {out:?}");
        assert!(
            requests.is_empty(),
            "tako {args:?} が GUI へ要求を送った: {requests:?}"
        );
    }
}
