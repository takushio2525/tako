//! 実経路: SSH 先のファイルの古い退避が、後から保存した新しい中身を上書きしない（Issue #3191）。
//!
//! 修正前は、退避（送れなかった保存）を消すのが送り直しの成功だけで、退避は「どの版を元に書いたか」も
//! 持たなかった。保存し直しても（A）、競合を上書き保存で抜けても（B）、相手の版を採っても（C）退避が残り、
//! 次に接続が戻ったとき自動の送り直しが古い中身を黙って送った。
//!
//! 偽の ssh / sftp / ログインシェルを一時 dir に置き、CLI / MCP / スマホの保存の押し出し（`RemotePreviewPush::run`。
//! GUI の ⌘S も同じ `PushTicket::save`）・復帰の送り直し（`resend_pending`）・`tako remote-folder push` / `pending` の
//! 応答（`dispatch`）を走らせて、偽の SSH 先のファイルの中身と退避を見る。`Sandbox::run` 1 回が 1 プロセス =
//! tako の 1 回の起動で、退避を書くプロセスと送り直すプロセスを分けられる。
//! 画面の表示と 2 秒ごとの見張りから始まる経路は `scripts/test-remote-stale-pending-3191.sh`（GUI が要る）。
//!
//! `TAKO_3191_LEGACY=1`（修正前の形）の腕も同じ手順で走らせ、3 つとも古い中身に戻ることを確かめる
//! （手順が修正の有無を見分けていることの証拠）。所要の秒数では判定しない
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use tako_control::protocol::Request;
use tako_control::{
    PreviewHost, RemoteHost, RemotePreviewPush, SessionHost, SystemHost, TmuxHost, UiStateHost,
    WebViewHost, WorkspaceHost,
};
use tako_core::remote_fs;
use tako_core::test_residue::ScratchDir;
use tako_core::{Pane, PaneId, PaneOrigin, SpawnOptions, TerminalSession, Workspace};

const STEPS_ENV: &str = "TAKO_3191_STEPS";
const HOST_ENV: &str = "TAKO_3191_HOST";
const REMOTE_PATH: &str = "/home/testuser/note.txt";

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
      printf("-rw-r--r--    1 fake     staff    %8d Nov 17 10:00 %s\n", (-s $l || 0), $a[-1]);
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

struct Sandbox {
    dir: ScratchDir,
    host: String,
}

impl Sandbox {
    fn new(tag: &str) -> Self {
        let dir = ScratchDir::new(&format!("issue3191-{tag}"));
        let host = format!("fake3191-{tag}-{}", std::process::id());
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
    fn fake(&self) -> PathBuf {
        self.dir.path().join("fake")
    }
    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    /// 1 プロセスで手順を走らせる（tako の 1 回の起動に当たる）。返すのは手順ごとの記録
    fn run(&self, steps: &[&str]) -> Vec<String> {
        self.run_as(steps, false)
    }
    /// 修正前の形（`TAKO_3191_LEGACY=1`）で走らせる
    fn run_legacy(&self, steps: &[&str]) -> Vec<String> {
        self.run_as(steps, true)
    }
    fn run_as(&self, steps: &[&str], legacy: bool) -> Vec<String> {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "driver", "--nocapture", "--test-threads=1"])
            .env(STEPS_ENV, steps.join("\n"))
            .env(HOST_ENV, &self.host)
            .env("FAKE_DIR", self.fake())
            .env("SHELL", self.fake().join("fakesh"))
            .env("TAKO_DATA_DIR", self.data())
            .env("HOME", self.dir.path())
            .env_remove(remote_fs::ISSUE3191_LEGACY_ENV);
        if legacy {
            cmd.env(remote_fs::ISSUE3191_LEGACY_ENV, "1");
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

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_string()
}

fn said<T>(result: Result<T, remote_fs::RemoteError>) -> String {
    match result {
        Ok(_) => "書けた".into(),
        Err(e) => format!("失敗 {}", e.kind.as_str()),
    }
}

/// CLI / MCP / スマホの保存の押し出し（background の段）
fn save(host: &str, bytes: &[u8], force: bool) -> String {
    let push = RemotePreviewPush {
        pane: PaneId::from_raw(1),
        remote: remote_fs::RemoteRef::new(host, REMOTE_PATH),
        bytes: std::sync::Arc::new(bytes.to_vec()),
        force,
        ticket: remote_fs::push_ticket(host, REMOTE_PATH),
    };
    said(push.run().result)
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
fn remote_folder(host: &str, action: &str, force: bool) -> Result<serde_json::Value, String> {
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

/// `tako remote-folder push [--force]`。断りの文は種別が読めないので、退避に残る理由で言う
fn push(host: &str, force: bool) -> String {
    match remote_folder(host, "push", force) {
        Ok(v) => {
            assert_eq!(v["pushed"].as_array().map(Vec::len), Some(1), "{v}");
            "書けた".into()
        }
        Err(e) => format!("断り「{e}」"),
    }
}

/// 接続が戻ったときの自動の送り直し（GUI の `probe_and_push` と同じ順）
fn reconnect(host: &str) -> String {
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

/// 退避の記録（`.json`）を #3191 より前の版が書いた形（元にした中身と順番を持たない）へ戻す
fn forget_base() {
    let dir =
        PathBuf::from(std::env::var_os("TAKO_DATA_DIR").unwrap()).join("remote-cache/pending");
    let mut seen = 0;
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().extension().is_some_and(|e| e == "json") {
            let bytes = std::fs::read(entry.path()).unwrap();
            let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let map = v.as_object_mut().unwrap();
            assert!(map.remove("base").is_some() && map.remove("order").is_some());
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            assert_eq!(
                keys,
                ["at", "attempts", "error", "host", "kind", "path", "size"],
                "前の版が書いた欄の組と違う"
            );
            std::fs::write(entry.path(), serde_json::to_vec_pretty(&v).unwrap()).unwrap();
            seen += 1;
        }
    }
    assert_eq!(seen, 1, "退避が 1 件ある");
}

/// 番を待つのを諦めた新しい保存（v2）の後で、前の札の古い保存（v1）が終わる順番を作る
fn late_old_save(host: &str, old_save_reaches: bool) -> String {
    let fake = PathBuf::from(std::env::var_os("FAKE_DIR").unwrap());
    let old = remote_fs::push_ticket(host, REMOTE_PATH);
    let new = remote_fs::push_ticket(host, REMOTE_PATH);
    let new_said = said(new.save_within(b"v2\n", false, Duration::ZERO));
    if !old_save_reaches {
        std::fs::write(fake.join("net-down"), "").unwrap();
    }
    let old_said = said(old.save(b"v1\n", false));
    let _ = std::fs::remove_file(fake.join("net-down"));
    format!("v2={new_said} v1={old_said}")
}

/// 自動の送り直しが `put` の手前にいる間に、新しい中身（v2）を保存する
fn save_during_resend(host: &str) -> String {
    let fake = PathBuf::from(std::env::var_os("FAKE_DIR").unwrap());
    std::fs::write(fake.join("hold-put"), "").unwrap();
    let release = || std::fs::remove_file(fake.join("hold-put")).unwrap();
    std::thread::scope(|s| {
        let resend = s.spawn(|| reconnect(host));
        while !fake.join("put-reached").exists() {
            assert!(!resend.is_finished(), "送り直しが put まで来ずに終わった");
            std::thread::sleep(Duration::from_millis(5));
        }
        let ticket = remote_fs::push_ticket(host, REMOTE_PATH);
        if remote_fs::issue3191_legacy() {
            // 修正前: 送り直しは札を取らないので、保存は待たずに走り終える。そのあと古い中身が被さる
            let saved = said(ticket.save(b"v2\n", false));
            release();
            format!("{saved} / {}", resend.join().unwrap())
        } else {
            // 札は送り直しの後ろ。送り直しを進めれば、保存がその後に書く
            let save = s.spawn(move || said(ticket.save(b"v2\n", false)));
            release();
            format!("{} / {}", save.join().unwrap(), resend.join().unwrap())
        }
    })
}

/// 手順の 1 行ずつを走らせて、そのたびに SSH 先と退避の状態を言う（[`Sandbox::run`] の子だけが動く）
#[test]
fn driver() {
    let Ok(steps) = std::env::var(STEPS_ENV) else {
        return;
    };
    let host = std::env::var(HOST_ENV).unwrap();
    let fake = PathBuf::from(std::env::var_os("FAKE_DIR").unwrap());
    let remote = fake.join(format!("remote{REMOTE_PATH}"));
    println!();
    for step in steps.lines() {
        let (cmd, arg) = step.split_once(' ').unwrap_or((step, ""));
        // 引数なしの `save` は空のファイル
        let body = if arg.is_empty() {
            Vec::new()
        } else {
            format!("{arg}\n").into_bytes()
        };
        let done = |r: std::io::Result<()>| {
            r.unwrap();
            "済み".to_string()
        };
        let said = match cmd {
            "open" => {
                match remote_fs::fetch_file(&host, REMOTE_PATH, remote_fs::MAX_PREVIEW_BYTES) {
                    Ok((p, _)) => format!("{:?}", text_of(&std::fs::read(p).unwrap())),
                    Err(e) => format!("失敗 {}", e.kind.as_str()),
                }
            }
            "down" => done(std::fs::write(fake.join("net-down"), "")),
            "up" => done(std::fs::remove_file(fake.join("net-down"))),
            "fault" => done(std::fs::write(fake.join("fault"), arg)),
            "remote" => done(std::fs::write(&remote, &body)),
            "remote-gone" => done(std::fs::remove_file(&remote)),
            "save" => save(&host, &body, false),
            "force" => save(&host, &body, true),
            "reconnect" => reconnect(&host),
            "push" => push(&host, false),
            "push-force" => push(&host, true),
            "forget-base" => {
                forget_base();
                "済み".to_string()
            }
            "late-old-ok" => late_old_save(&host, true),
            "late-old-fails" => late_old_save(&host, false),
            "save-during-resend" => save_during_resend(&host),
            other => panic!("知らない手順: {other}"),
        };
        let now = std::fs::read(&remote).map_or("（無い）".to_string(), |b| text_of(&b));
        let listed = remote_folder(&host, "pending", false).unwrap();
        let pending: Vec<String> = listed["pending"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let body = remote_fs::pending_body(&host, p["path"].as_str().unwrap()).unwrap();
                format!(
                    "{}:{}{}",
                    text_of(&body),
                    p["kind"].as_str().unwrap(),
                    if p["auto_resend"] == true {
                        ""
                    } else {
                        "（手で送る）"
                    }
                )
            })
            .collect();
        assert_eq!(
            remote_fs::has_pending(&host, REMOTE_PATH),
            !pending.is_empty(),
            "`pending_write` の元と一覧が食い違う"
        );
        println!(
            "@@ {step} → {said} | SSH 先={now} 退避=[{}]",
            pending.join(",")
        );
    }
}

/// 最後の手順の記録が `want` で終わる
fn assert_ends(lines: &[String], want: &str) {
    let last = lines.last().unwrap();
    assert!(last.ends_with(want), "期待 …{want}\n実際 {last}");
}

/// A: 切断中に保存 → 戻った後に保存し直す
const A: &[&str] = &["open", "down", "save v1", "up", "save v2"];
/// B: 競合 → 「上書き保存」で抜けて編集を続ける
const B: &[&str] = &[
    "open",
    "remote other",
    "save v1",
    "force v1",
    "save v2",
    "save v3",
];
/// C: 競合 → 開き直して相手の版を採る
const C: &[&str] = &["open", "remote other", "save v1", "open"];

/// 保存と復帰を「別の起動」と「同じ起動」の両方で走らせ、復帰の後の状態を返す
fn recover(tag: &str, steps: &[&str], legacy: bool) -> [Vec<String>; 2] {
    println!("== {tag}");
    let split = Sandbox::new(&format!("{tag}-split"));
    split.run_as(steps, legacy);
    let across = split.run_as(&["reconnect"], legacy);
    let joined = Sandbox::new(&format!("{tag}-same"));
    let mut all = steps.to_vec();
    all.push("reconnect");
    let same = joined.run_as(&all, legacy);
    assert_eq!(across.last(), same.last(), "起動をまたぐと結果が変わる");
    [across, same]
}

#[test]
fn a_切断中の保存の後に保存し直した中身が残る() {
    for lines in recover("a", A, false) {
        assert_ends(&lines, "送った 0 残した [] | SSH 先=v2 退避=[]");
    }
}

#[test]
fn b_競合を上書き保存で抜けた後の中身が残る() {
    for lines in recover("b", B, false) {
        assert_ends(&lines, "送った 0 残した [] | SSH 先=v3 退避=[]");
    }
}

#[test]
fn c_相手の版を採った中身が残り_送れていない保存は競合として見える() {
    for lines in recover("c", C, false) {
        assert_ends(
            &lines,
            "送った 0 残した [\"人待ち\"] | SSH 先=other 退避=[v1:conflict（手で送る）]",
        );
    }
}

/// 競合した後で、SSH 先が編集の元と同じ中身へ戻された（相手が自分の変更を取り消した）。中身の比べだけだと
/// 「元から変わっていない」に見えるが、いちど競合になった保存を送るかは人が決める
#[test]
fn 競合した保存はssh先が元の中身へ戻っても自動では送らない() {
    let mut steps = C.to_vec();
    steps.push("remote v0");
    for lines in recover("c-reverted", &steps, false) {
        assert_ends(
            &lines,
            "送った 0 残した [\"人待ち\"] | SSH 先=v0 退避=[v1:conflict（手で送る）]",
        );
    }
    // 人が送ると決めたら、元と同じ中身なので `--force` なしで送れる
    let sb = Sandbox::new("c-reverted-hand");
    sb.run(&steps);
    assert_ends(&sb.run(&["push"]), "書けた | SSH 先=v1 退避=[]");
}

/// 同じ手順が、修正前の形では 3 つとも古い中身（v1）へ戻る
#[test]
fn 修正前の形では三つとも古い退避が上書きする() {
    for (tag, steps) in [("a-old", A), ("b-old", B), ("c-old", C)] {
        for lines in recover(tag, steps, true) {
            assert_ends(&lines, "送った 1 残した [] | SSH 先=v1 退避=[]");
        }
    }
}

/// #1040 の動きはそのまま: 切断中に 1 回だけ保存した中身は、復帰で自動的に送られる
#[test]
fn 切断中の保存1回は復帰で送られる() {
    let steps = &["open", "down", "save v1", "up"];
    for legacy in [false, true] {
        let tag = if legacy { "once-old" } else { "once" };
        for lines in recover(tag, steps, legacy) {
            assert_ends(&lines, "送った 1 残した [] | SSH 先=v1 退避=[]");
        }
    }
}

/// 切断中に退避したまま、SSH 先が別の人に書き換えられていた（開き直して基準が進んでいても見抜く）
#[test]
fn 元にした後で変わったファイルへは送らず競合として残す() {
    for (tag, steps) in [
        (
            "changed",
            &["open", "down", "save v1", "up", "remote other"][..],
        ),
        (
            "changed-reopened",
            &["open", "down", "save v1", "up", "remote other", "open"][..],
        ),
    ] {
        for lines in recover(tag, steps, false) {
            assert_ends(
                &lines,
                "残した [\"conflict（新）\"] | SSH 先=other 退避=[v1:conflict（手で送る）]",
            );
        }
    }
}

/// 切断中に続けて 2 回保存したら、退避は後の中身 1 件で、復帰で送られる
#[test]
fn 退避が続けて2回できたら後の中身が送られる() {
    for lines in recover(
        "twice",
        &["open", "down", "save v1", "save v2", "up"],
        false,
    ) {
        assert_ends(&lines, "送った 1 残した [] | SSH 先=v2 退避=[]");
    }
}

/// 古い保存の成功は、後から失敗した新しい中身の退避を消さない（番を待つのを諦めた新しい保存が先に退避される）
#[test]
fn 古い保存の成功は新しい退避を消さない() {
    let sb = Sandbox::new("late-ok");
    let lines = sb.run(&["open", "late-old-ok"]);
    assert_ends(
        &lines,
        "v2=失敗 no_response v1=書けた | SSH 先=v1 退避=[v2:no_response]",
    );
    // 残った v2 は人が送れる
    let lines = sb.run(&["push-force"]);
    assert_ends(&lines, "書けた | SSH 先=v2 退避=[]");
}

/// 古い保存の失敗も、先に退避された新しい中身を置き換えない
#[test]
fn 古い保存の失敗は新しい退避を置き換えない() {
    let sb = Sandbox::new("late-fails");
    let lines = sb.run(&["open", "late-old-fails"]);
    assert_ends(&lines, "SSH 先=v0 退避=[v2:no_response]");
    let lines = sb.run(&["reconnect"]);
    assert_ends(&lines, "送った 1 残した [] | SSH 先=v2 退避=[]");
}

/// 送り直しの最中に ⌘S が来ても、最後に載るのは新しい中身（送り直しも同じ札の列に並ぶ）
#[test]
fn 送り直しと保存が重なっても新しい中身が残る() {
    let steps = &["open", "down", "save v1", "up", "save-during-resend"];
    let lines = Sandbox::new("overlap").run(steps);
    assert_ends(&lines, "SSH 先=v2 退避=[]");
    let lines = Sandbox::new("overlap-old").run_legacy(steps);
    assert_ends(&lines, "SSH 先=v1 退避=[]");
}

/// 元にした中身を持たない古い退避: 読める・消えない・自動では送らない・手では送れる
#[test]
fn 前の版が書いた退避は自動では送らず手で送れる() {
    let sb = Sandbox::new("old-format");
    sb.run(&["open", "down", "save v1", "up", "forget-base"]);
    for _ in 0..2 {
        let lines = sb.run(&["reconnect"]);
        assert_ends(
            &lines,
            "送った 0 残した [\"人待ち\"] | SSH 先=v0 退避=[v1:unreachable（手で送る）]",
        );
    }
    let lines = sb.run(&["push"]);
    assert_ends(&lines, "書けた | SSH 先=v1 退避=[]");
}

/// 前の版が書いた退避も、保存し直せば片付く（順番を持たない退避は本文の更新時刻で比べる）
#[test]
fn 前の版が書いた退避も後の保存の成功で片付く() {
    let sb = Sandbox::new("old-settled");
    sb.run(&["open", "down", "save v1", "up", "forget-base"]);
    let lines = sb.run(&["save v2", "reconnect"]);
    assert_ends(&lines, "SSH 先=v2 退避=[]");
}

/// SSH 先のファイルが消えていたら、送らずに残す（消した側の操作を覆さない）
#[test]
fn ssh先のファイルが消えていたら退避を残す() {
    let sb = Sandbox::new("gone");
    sb.run(&["open", "down", "save v1", "up", "remote-gone"]);
    let lines = sb.run(&["reconnect"]);
    assert_ends(
        &lines,
        "残した [\"not_found（新）\"] | SSH 先=（無い） 退避=[v1:not_found]",
    );
}

/// 空のファイルも同じ扱い（元が空・書く中身が空のどちらも、分からない扱いにならない）
#[test]
fn 空のファイルでも元と比べる() {
    let sb = Sandbox::new("empty-base");
    sb.run(&["remote", "open", "down", "save v1", "up"]);
    assert_ends(
        &sb.run(&["reconnect"]),
        "送った 1 残した [] | SSH 先=v1 退避=[]",
    );
    let sb = Sandbox::new("empty-body");
    sb.run(&["open", "down", "save", "up"]);
    assert_ends(
        &sb.run(&["reconnect"]),
        "送った 1 残した [] | SSH 先= 退避=[]",
    );
    let sb = Sandbox::new("empty-conflict");
    sb.run(&["remote", "open", "down", "save v1", "up", "remote other"]);
    assert_ends(
        &sb.run(&["reconnect"]),
        "SSH 先=other 退避=[v1:conflict（手で送る）]",
    );
}

/// 送り直しの途中で切れても退避は残り、次の復帰で送られる。置き換えた直後に切れた形（SSH 先にはもう
/// 載っている）を競合と取り違えない
#[test]
fn 送り直しの途中で切れても次の復帰で片付く() {
    for at in ["put", "rename"] {
        let sb = Sandbox::new(&format!("cut-{at}"));
        sb.run(&["open", "down", "save v1", "up", &format!("fault {at}")]);
        let lines = sb.run(&["reconnect"]);
        assert!(
            lines[0].contains("SSH 先=v0 退避=[v1:"),
            "切れた送り直しは退避を残す: {}",
            lines[0]
        );
        assert_ends(
            &sb.run(&["reconnect"]),
            "送った 1 残した [] | SSH 先=v1 退避=[]",
        );
    }
    let sb = Sandbox::new("cut-after");
    sb.run(&["open", "down", "save v1", "up", "fault after-rename"]);
    let lines = sb.run(&["reconnect"]);
    assert!(lines[0].contains("SSH 先=v1 退避=[v1:"), "{}", lines[0]);
    assert_ends(
        &sb.run(&["reconnect"]),
        "送った 1 残した [] | SSH 先=v1 退避=[]",
    );
}

/// 手の `push`: 競合していれば断って残し、`--force` で上書きできる
#[test]
fn 手の送り直しは競合で断りforceで上書きする() {
    let sb = Sandbox::new("hand");
    sb.run(C);
    let lines = sb.run(&["push"]);
    assert!(lines[0].contains("断り「"), "{}", lines[0]);
    assert_ends(&lines, "| SSH 先=other 退避=[v1:conflict（手で送る）]");
    assert_ends(&sb.run(&["push-force"]), "書けた | SSH 先=v1 退避=[]");
    // もう無いものを送れとは言えない
    let lines = sb.run(&["push"]);
    assert!(lines[0].contains("断り「"), "{}", lines[0]);
    assert_ends(&lines, "| SSH 先=v1 退避=[]");
}
