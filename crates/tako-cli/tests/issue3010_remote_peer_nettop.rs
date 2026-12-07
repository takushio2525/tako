//! 実経路: ソケット表が呼び手自身のソケットしか返さない macOS 27 の形でも、serve の中継元を名乗る
//! 正規の接続は接続元検証を通り、tailscale でない別プロセスの接続は従来どおり 403 になる（Issue #3010）。
//!
//! 修正前は表で引けないとそのまま `peer_unresolved` で、Homebrew 版（root の tailscaled）でも
//! App Store 版（サンドボックスの中の拡張）でも serve 経由の要求が**全部** 403 になった。
//!
//! **ビルドした `tako` の本物の daemon** を起こし（`tako remote start` → `tako remote serve`）、
//! 待ち受けのループバックへ**別プロセス**（このテストが `cc` で作る小さなクライアント）から
//! serve と同じ転送ヘッダを付けて繋ぐ。報告の形は注入 `TAKO_3010_INJECT=scoped-list`
//! （検証プロセスでだけ効く。daemon のソケット表を自分のソケットだけにする）で作る。
//! 判定（所有者と名前の 2 つのゲート）は差し替えない。見ること:
//! - `tailscaled` という名前のクライアントは接続元検証を通る（403 `peer_unverified` にならない）
//! - 別名のクライアントは 403 `not_tailscale_daemon`（接続元は引けたうえで名前で断る）
//! - status の `peer_verification.pid_from_nettop_at` が立ち、拒否は別名の 1 件だけ
//! - A/B（`TAKO_3010_LEGACY=1`）は修正前の形 = どちらも 403 `peer_unresolved`
//!
//! 別 uid・root の接続元は sudo 無しでは作れないので、ゲートの判定は `local_endpoint` の単体テストが
//! 注入で、nettop の口が root の接続の持ち主と uid 0 を引けることは tako-core の単体テストが実物で持つ。
//!
//! daemon は器の門（#2771）を通らないと待ち受けより前で断るので、器（tmux）の無い環境では走らせない。
//! **走ったかどうかを必ず stderr に 1 行出し**、`I3010_REQUIRE_DAEMON=1` なら走らなかったことを失敗にする。
//! 本番の data dir・GUI・tailscale へ届かないよう、`TAKO_*` を全部外して一時の置き場だけを渡す
//! （隔離中の serve は #2619 の門を偽の tailscale で通す）
#![cfg(target_os = "macos")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;
use tako_core::test_residue::ScratchDir;

/// 叩くバイナリ（既定はこの木でビルドした `tako`）
fn tako() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tako"))
}

/// 偽の tailscale（ログイン済み）。serve の設定は隣の `serve.json` に持つ。whois は答えない
const FAKE_TAILSCALE: &str = r#"#!/bin/sh
D="$(dirname "$0")"
while [ $# -gt 0 ]; do case "$1" in --socket) shift 2 ;; *) break ;; esac; done
NODE="fake-3010.tailfake.ts.net"
[ -f "$D/serve.json" ] || echo '{}' > "$D/serve.json"
case "$1" in
  --version) echo 1.0.0-fake ;;
  status) printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE" ;;
  serve)
    case "${2:-} ${3:-} ${4:-}" in
      "status "*) cat "$D/serve.json" ;;
      "--bg --https=443 "*)
        printf '{"TCP":{"443":{"HTTPS":true}},"Web":{"%s:443":{"Handlers":{"/":{"Proxy":"%s"}}}}}\n' "$NODE" "$4" > "$D/serve.json" ;;
      "--https=443 off ") echo '{}' > "$D/serve.json" ;;
      *) exit 1 ;;
    esac ;;
  *) exit 1 ;;
esac
"#;

/// serve の中継元を装うクライアント。daemon の待ち受けへ繋ぎ、serve と同じ転送ヘッダを付けた
/// GET を 1 本送って応答をそのまま出す（読みの上限 20 秒）
const CLIENT_C: &str = r#"
#include <arpa/inet.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>
int main(int argc, char **argv) {
  if (argc > 1 && strcmp(argv[1], "tako-fake-exec-warm") == 0) return 0;
  if (argc < 3) return 2;
  int fd = socket(AF_INET, SOCK_STREAM, 0);
  struct timeval tv = {20, 0};
  setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
  struct sockaddr_in a;
  memset(&a, 0, sizeof a);
  a.sin_family = AF_INET;
  a.sin_port = htons((unsigned short)atoi(argv[1]));
  a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  if (connect(fd, (struct sockaddr *)&a, sizeof a) != 0) { perror("connect"); return 3; }
  char req[512];
  int n = snprintf(req, sizeof req,
      "GET %s HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Forwarded-For: 100.64.0.9\r\n"
      "X-Forwarded-Host: fake-3010.tailfake.ts.net\r\nConnection: close\r\n\r\n", argv[2]);
  if (write(fd, req, (size_t)n) != n) return 4;
  char buf[4096];
  ssize_t r;
  while ((r = read(fd, buf, sizeof buf)) > 0) fwrite(buf, 1, (size_t)r, stdout);
  return 0;
}
"#;

/// 1 ケース分の砂場: data・発見の置き場・remote の state・ホーム・偽の tailscale・クライアント・器のソケット名
struct Sandbox {
    dir: ScratchDir,
    tmux: String,
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        let dir = ScratchDir::new("i3010");
        for d in ["data", "disc", "state", "hm", "ts", "bin"] {
            let d = dir.path().join(d);
            std::fs::create_dir_all(&d).unwrap_or_else(|e| panic!("{} を作れる: {e}", d.display()));
        }
        std::fs::write(
            dir.path().join("data/settings.json"),
            "{\"language\":\"ja\"}",
        )
        .expect("settings.json を書ける");
        let ts = dir.path().join("ts/tailscale");
        std::fs::write(&ts, FAKE_TAILSCALE).expect("偽 tailscale を書ける");
        std::fs::set_permissions(&ts, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let tmux = format!("t3010-{}-{name}", std::process::id());
        Self { dir, tmux }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn state(&self) -> PathBuf {
        self.path().join("state")
    }

    /// クライアントを `name` の名前で作る（`cc` が無ければ `None`）
    fn client(&self, name: &str) -> Option<PathBuf> {
        let src = self.path().join("client.c");
        std::fs::write(&src, CLIENT_C).expect("client.c を書ける");
        let out = self.path().join("bin").join(name);
        let built = Command::new("/usr/bin/cc")
            .arg("-o")
            .arg(&out)
            .arg(&src)
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !built.status.success() {
            eprintln!(
                "[issue3010] cc が失敗した: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            return None;
        }
        // 初回の exec の検査をここで済ませる（#2228 と同じ作法）
        tako_core::fake_exec::warm_binary(&out);
        Some(out)
    }

    /// `TAKO_*` を外して隔離の置き場だけを渡した `tako remote <sub>`（`extra` は足す env）
    fn remote(&self, sub: &str, extra: &[(&str, &str)]) -> Out {
        let mut command = Command::new(tako());
        command
            .args(["remote", sub])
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
            .env("TAKO_TAILSCALE_BIN", self.path().join("ts/tailscale"))
            .env("TAKO_TMUX_SOCKET", &self.tmux)
            .env("TAKO_REMOTE_NO_NOTIFY", "1")
            .env("HOME", self.path().join("hm"));
        for (k, v) in extra {
            command.env(k, v);
        }
        let out = command.output().expect("tako が終わる");
        Out {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        }
    }

    /// daemon の待ち受けのポート
    fn port(&self) -> String {
        std::fs::read_to_string(self.state().join("tako-remote.port"))
            .expect("ポートのファイル")
            .trim()
            .to_string()
    }

    /// クライアントで `/api/me` を叩き、(状態行の数字, 応答全体) を返す
    fn hit(&self, client: &Path) -> (u16, String) {
        let out = Command::new(client)
            .args([self.port().as_str(), "/api/me"])
            .stdin(Stdio::null())
            .output()
            .expect("クライアントが終わる");
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let status = text
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| panic!("HTTP の応答が無い（exit {:?}）:\n{text}", out.status));
        (status, text)
    }

    /// 起こした daemon を自分の pid だけで畳む（stop が成功した後は PID ファイルが無いので何もしない）
    fn stop_own_daemon(&self) {
        let pid = std::fs::read_to_string(self.state().join("tako-remote.pid"))
            .ok()
            .and_then(|s| s.lines().next().map(|l| l.trim().to_string()));
        if let Some(pid) = pid.filter(|p| p.parse::<u32>().is_ok()) {
            let _ = Command::new("kill").args(["-TERM", &pid]).status();
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        self.stop_own_daemon();
        tako_core::tmux_backend::kill_server(&self.tmux);
    }
}

/// 器（tmux）が使えるか。daemon の器の門（#2771）は画面の読み取りを求める
fn daemon_can_start() -> bool {
    let ran = tako_core::backend::capabilities().detached_capture;
    if ran {
        eprintln!("[issue3010] 本物の daemon のケース: 走った");
    } else {
        eprintln!("[issue3010] 本物の daemon のケース: 器（tmux）が無いので走らせない");
        assert!(
            std::env::var_os("I3010_REQUIRE_DAEMON").is_none(),
            "I3010_REQUIRE_DAEMON=1 なのに本物の daemon のケースを走らせられなかった"
        );
    }
    ran
}

/// macOS 27 の形（ソケット表 = daemon 自身のソケットだけ）
const SCOPED: (&str, &str) = ("TAKO_3010_INJECT", "scoped-list");

/// 403 の本文の理由コード（`peer_unverified` でなければ `None`）
fn peer_code(body: &str) -> Option<String> {
    let json = body.split("\r\n\r\n").nth(1)?;
    let v: Value = serde_json::from_str(json.trim()).ok()?;
    (v["kind"] == "peer_unverified").then(|| v["code"].as_str().unwrap_or("").to_string())
}

/// 砂場・クライアント 2 つ・daemon を用意する（走らせられなければ `None`）
fn prepare(name: &str, extra: &[(&str, &str)]) -> Option<(Sandbox, PathBuf, PathBuf)> {
    if !daemon_can_start() {
        return None;
    }
    let sb = Sandbox::new(name);
    let (Some(ts), Some(other)) = (sb.client("tailscaled"), sb.client("notscale")) else {
        eprintln!("[issue3010] cc でクライアントを作れないので走らせない");
        assert!(
            std::env::var_os("I3010_REQUIRE_DAEMON").is_none(),
            "I3010_REQUIRE_DAEMON=1 なのにクライアントを作れなかった"
        );
        return None;
    };
    let start = sb.remote("start", extra);
    assert_eq!(
        start.code, 0,
        "start が通る:\n{}\n{}",
        start.stdout, start.stderr
    );
    Some((sb, ts, other))
}

#[test]
fn ソケット表に載らない正規の中継元は通り別名のプロセスは断る() {
    let Some((sb, ts, other)) = prepare("fixed", &[SCOPED]) else {
        return;
    };
    let (status, body) = sb.hit(&ts);
    assert_eq!(
        peer_code(&body),
        None,
        "tailscaled の接続は接続元検証を通る（修正前は 403 peer_unresolved）: {status}\n{body}"
    );
    eprintln!("[issue3010] 修正後 tailscaled: HTTP {status}");
    let (status, body) = sb.hit(&other);
    assert_eq!(status, 403, "{body}");
    assert_eq!(
        peer_code(&body).as_deref(),
        Some("not_tailscale_daemon"),
        "別名のプロセスは引けたうえで名前で断る: {body}"
    );
    eprintln!("[issue3010] 修正後 notscale: HTTP {status} not_tailscale_daemon");

    let status = sb.remote("status", &[]);
    assert_eq!(status.code, 0, "{}", status.stderr);
    let st: Value = serde_json::from_str(&status.stdout).expect("status が JSON");
    let pv = &st["peer_verification"];
    assert!(
        pv["pid_from_nettop_at"].as_u64().is_some(),
        "status に nettop で通した印が出る: {}",
        status.stdout
    );
    assert_eq!(
        pv["rejected"], 1,
        "拒否は別名の 1 件だけ: {}",
        status.stdout
    );
    assert_eq!(pv["last_code"], "not_tailscale_daemon");
    let stop = sb.remote("stop", &[]);
    assert_eq!(stop.code, 0, "{}", stop.stderr);
}

#[test]
fn 修正前の形ではソケット表に載らない接続元はどちらもpeer_unresolved() {
    let Some((sb, ts, other)) = prepare("legacy", &[SCOPED, ("TAKO_3010_LEGACY", "1")]) else {
        return;
    };
    for (who, client) in [("tailscaled", &ts), ("notscale", &other)] {
        let (status, body) = sb.hit(client);
        assert_eq!(status, 403, "[{who}] {body}");
        assert_eq!(
            peer_code(&body).as_deref(),
            Some("peer_unresolved"),
            "[{who}] A/B は修正前の形（報告と同じ 403 peer_unresolved）: {body}"
        );
        eprintln!("[issue3010] 修正前 {who}: HTTP {status} peer_unresolved");
    }
    let status = sb.remote("status", &[]);
    let st: Value = serde_json::from_str(&status.stdout).expect("status が JSON");
    assert!(
        st["peer_verification"]["pid_from_nettop_at"].is_null(),
        "A/B では nettop を使わない: {}",
        status.stdout
    );
    let stop = sb.remote("stop", &[]);
    assert_eq!(stop.code, 0, "{}", stop.stderr);
}
