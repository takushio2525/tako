//! 偽の ssh / sftp / ログインシェルの砂場（#3191 / #3198 の実経路のテストが共有する）。
//!
//! 一時 dir の `fake/remote/` を SSH 先として読み書きする。[`Sandbox::run`] 1 回が 1 プロセス = tako の 1 回の起動で、
//! 退避を書くプロセスと送り直すプロセスを分けられる。手順を解釈するのは各テストの `driver`（子だけが動く）。
//!
//! 使う側は `const LEGACY_ENV: &str`（修正前の形へ戻す env の名前）を同じ階層に持つ

use std::path::{Path, PathBuf};
use std::process::Command;

use tako_control::protocol::Request;
use tako_control::{
    PreviewHost, RemoteHost, SessionHost, SystemHost, TmuxHost, UiStateHost, WebViewHost,
    WorkspaceHost,
};
use tako_core::remote_fs;
use tako_core::test_residue::ScratchDir;
use tako_core::{Pane, PaneId, PaneOrigin, SpawnOptions, TerminalSession, Workspace};

use super::LEGACY_ENV;

pub const STEPS_ENV: &str = "TAKO_REMOTE_SANDBOX_STEPS";
pub const HOST_ENV: &str = "TAKO_REMOTE_SANDBOX_HOST";
pub const REMOTE_PATH: &str = "/home/testuser/note.txt";

/// 偽の ssh。`net-down` があれば届かない。ControlMaster は ControlPath の場所に印を置くだけ
const FAKE_SSH: &str = r##"#!/bin/sh
cp=""; op=""; master=0; prev=""
for a in "$@"; do
  case "$a" in
    ControlPath=*) cp="${a#ControlPath=}"; cp="${cp#\"}"; cp="${cp%\"}" ;;
    -N) master=1 ;;
  esac
  [ "$prev" = "-O" ] && op="$a"
  prev="$a"
done
[ -n "$cp" ] && echo "$cp" >> "$FAKE_DIR/control-paths"
if [ "$op" = exit ]; then [ -n "$cp" ] && rm -f "$cp"; exit 0; fi
if [ -e "$FAKE_DIR/net-down" ]; then
  echo "ssh: connect to host fakehost port 22: Network is unreachable" >&2
  exit 255
fi
if [ "$op" = check ]; then [ -n "$cp" ] && [ -e "$cp" ] && exit 0; exit 255; fi
if [ "$master" = 1 ]; then [ -n "$cp" ] && : > "$cp"; exit 0; fi
exit 255
"##;

const FAKE_SFTP: &str = r##"#!/bin/sh
exec /usr/bin/perl "$FAKE_DIR/sftp.pl" "$@"
"##;

/// 偽の sftp の本体。`remote/` の下を SSH 先として読み書きする。注入:
/// - `net-down`: 届かない
/// - `fault`（中身 = 命令の名前）: その命令の手前で 1 回だけ切れる。`after-rename` は置き換えた直後に切れる
/// - `mode`（中身 = `ls -la` の権限欄）: 全ファイルの権限をこれだと答える
/// - `hold-put`: 最初の `put` の手前で `put-reached` を置き、`hold-put` が消えるまで待つ
const FAKE_SFTP_PL: &str = r##"use strict;
use warnings;
use File::Copy qw(copy);
my $fake = $ENV{FAKE_DIR} or die "FAKE_DIR\n";
my $root = "$fake/remote";
my @lines = <STDIN>;
if (-e "$fake/net-down") { print STDERR "Connection closed\n"; exit 255 }
sub args {
  my $s = shift;
  my @out;
  while ($s =~ /\G\s*(?:"((?:[^"\\]|\\.)*)"|(\S+))/gc) {
    my $v = defined $1 ? $1 : $2;
    $v =~ s/\\(.)/$1/g;
    push @out, $v;
  }
  return @out;
}
sub fault {
  my $want = shift;
  open(my $fh, '<', "$fake/fault") or return;
  my $at = <$fh>;
  close $fh;
  chomp $at;
  return if $at ne $want;
  unlink "$fake/fault";
  print STDERR "Connection closed\n";
  exit 255;
}
$| = 1;
for my $line (@lines) {
  chomp $line;
  print "sftp> $line\n";
  my $soft = ($line =~ s/^-//);
  my ($cmd, @a) = args($line);
  next unless defined $cmd;
  last if $cmd eq 'bye';
  my $ok = 1;
  fault($cmd);
  if ($cmd eq 'pwd') {
    print "Remote working directory: /home/testuser\n";
  } elsif ($cmd eq 'ls') {
    my $l = "$root$a[-1]";
    if (-e $l) {
      my $mode = '-rw-r--r--';
      if (open(my $fh, '<', "$fake/mode")) { chomp($mode = <$fh>); close $fh }
      printf("%s    1 fake     staff    %8d Nov 17 10:00 %s\n", $mode, (-s $l || 0), $a[-1]);
    } else {
      print STDERR "Can't ls: \"$a[-1]\" not found\n";
      $ok = 0;
    }
  } elsif ($cmd eq 'get') {
    copy("$root$a[0]", $a[1]) or do { print STDERR "File \"$a[0]\" not found.\n"; $ok = 0 };
  } elsif ($cmd eq 'put') {
    if (-e "$fake/hold-put" && !-e "$fake/put-reached") {
      open(my $fh, '>', "$fake/put-reached"); close $fh;
      select(undef, undef, undef, 0.01) while -e "$fake/hold-put";
    }
    copy($a[0], "$root$a[1]") or $ok = 0;
  } elsif ($cmd eq 'rename') {
    rename("$root$a[0]", "$root$a[1]") or $ok = 0;
    fault('after-rename');
  } elsif ($cmd eq 'rm') {
    unlink "$root$a[0]";
  }
  if (!$ok && !$soft) { exit 1 }
}
exit 0;
"##;

pub struct Sandbox {
    dir: ScratchDir,
    host: String,
}

impl Sandbox {
    pub fn new(tag: &str) -> Self {
        let dir = ScratchDir::new(&format!("remote-sandbox-{tag}"));
        let host = format!("fakebox-{tag}-{}", std::process::id());
        let sb = Self { dir, host };
        let fake = sb.fake();
        std::fs::create_dir_all(fake.join("remote/home/testuser")).unwrap();
        std::fs::create_dir_all(sb.data()).unwrap();
        std::fs::write(fake.join("sftp.pl"), FAKE_SFTP_PL).unwrap();
        tako_core::fake_exec::write_script(&fake.join("ssh"), FAKE_SSH);
        tako_core::fake_exec::write_script(&fake.join("sftp"), FAKE_SFTP);
        tako_core::fake_exec::write_script(
            &fake.join("fakesh"),
            &format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = \"-l\" ]; then shift; fi\n\
                 case \"$*\" in\n\
                   *\"command -v ssh\"*) echo '{d}/ssh'; exit 0 ;;\n\
                   *\"command -v sftp\"*) echo '{d}/sftp'; exit 0 ;;\n\
                 esac\n\
                 exec /bin/sh \"$@\"\n",
                d = fake.display()
            ),
        );
        std::fs::write(fake.join(format!("remote{REMOTE_PATH}")), "v0\n").unwrap();
        sb
    }
    pub fn fake(&self) -> PathBuf {
        self.dir.path().join("fake")
    }
    pub fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    /// 1 プロセスで手順を走らせる（tako の 1 回の起動に当たる）。返すのは手順ごとの記録
    pub fn run(&self, steps: &[&str]) -> Vec<String> {
        self.run_as(steps, false)
    }
    /// 修正前の形（[`LEGACY_ENV`]`=1`）で走らせる
    pub fn run_legacy(&self, steps: &[&str]) -> Vec<String> {
        self.run_as(steps, true)
    }
    pub fn run_as(&self, steps: &[&str], legacy: bool) -> Vec<String> {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "driver", "--nocapture", "--test-threads=1"])
            .env(STEPS_ENV, steps.join("\n"))
            .env(HOST_ENV, &self.host)
            .env("FAKE_DIR", self.fake())
            .env("SHELL", self.fake().join("fakesh"))
            .env("TAKO_DATA_DIR", self.data())
            .env("HOME", self.dir.path())
            .env_remove(LEGACY_ENV);
        if legacy {
            cmd.env(LEGACY_ENV, "1");
        }
        let out = cmd.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            out.status.success(),
            "{text}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let lines: Vec<String> = text
            .lines()
            .filter_map(|l| l.split_once("@@ ").map(|(_, r)| r.to_string()))
            .collect();
        println!(
            "  [{}]",
            if legacy {
                "修正前の形"
            } else {
                "修正後"
            }
        );
        for l in &lines {
            println!("    {l}");
        }
        assert_eq!(lines.len(), steps.len(), "手順の数だけ記録がある: {text}");
        lines
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if let Ok(list) = std::fs::read_to_string(self.fake().join("control-paths")) {
            for cp in list.lines() {
                let _ = std::fs::remove_file(Path::new(cp));
            }
        }
    }
}

/// GUI の代わり（`remote-folder` の `pending` / `push` はペインの木しか要らない）
struct Host(Workspace);

impl WorkspaceHost for Host {
    fn workspace(&self) -> &Workspace {
        &self.0
    }
    fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.0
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
impl PreviewHost for Host {}
impl TmuxHost for Host {}
impl UiStateHost for Host {}
impl WebViewHost for Host {}
impl RemoteHost for Host {}
impl SystemHost for Host {}

/// `tako remote-folder <action>` / MCP `tako_remote_folder` の応答
pub fn remote_folder(host: &str, action: &str, force: bool) -> Result<serde_json::Value, String> {
    let mut app = Host(Workspace::new("1", Pane::new(PaneOrigin::User)));
    tako_control::dispatch(
        &mut app,
        Request::RemoteFolder {
            action: action.into(),
            host: Some(host.into()),
            path: None,
            tab: None,
            focus: None,
            all: false,
            force,
            enabled: None,
            terminal: None,
        },
        PaneOrigin::Cli,
    )
    .map_err(|e| e.to_string())
}

/// 接続が戻ったときの自動の送り直し（GUI の `probe_and_push` と同じ順）
pub fn reconnect(host: &str) -> String {
    if let Err(e) = remote_fs::connect(host) {
        return format!("connect 失敗 {}", e.kind.as_str());
    }
    let report = remote_fs::resend_pending(host);
    let kept: Vec<String> = report
        .kept
        .iter()
        .map(|k| {
            let why = k.error.as_ref().map_or("人待ち", |e| e.kind.as_str());
            format!("{why}{}", if k.news { "（新）" } else { "" })
        })
        .collect();
    format!("送った {} 残した {kept:?}", report.sent.len())
}
