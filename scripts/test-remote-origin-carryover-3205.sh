#!/usr/bin/env bash
# test-remote-origin-carryover-3205.sh — #3205: SSH 先のファイルを出したプレビューを別のファイルへ差し替えた後の保存が、
# 前の SSH 先のファイルを上書きしないことの実経路テスト
#
# 隔離した tako-app に偽の ssh / sftp の先（砂場の中の小さな「リモート」。ホストごとに別の木）を開き、CLI・自動保存・
# スマホの API で「A を開く → 別のファイルへ差し替える → 保存する」を通して、SSH 先とローカルのバイト列を前後で比べる。
# 修正後（fixed）と、同じバイナリで修正前の形にした腕（legacy = `TAKO_3205_LEGACY=1`）を並べて走らせる。
#   ① ローカルの B へ差し替えて保存（CLI / 自動保存 / スマホ / 名前と中身が同じ B）
#   ② 別の SSH 先の C（同じホスト・別のホストの同じパス）
#   ③ 同じ A の開き直し（行の指定・表示の切り替え・外部変更の読み直し・ジャンプ履歴の戻る / 進む・閉じた後の戻る）
#   ④ 「読み取り専用」「送れていません」を持ち越さない・送れなかった保存の退避が残る
#   ⑤ 書き戻しの途中の差し替え（自動保存の 1 回目と 2 回目・CLI の保存・失敗）と、途中でペインを閉じた場合
#   ⑥ 端の場合（画像 / PDF / 無いファイル / 未保存の変更がある A）
# ⌘S と見出しの「保存」ボタンは自動保存と同じ `push_preview_remote_async` で書き戻す（ボタンを実マウスで押すのは
# `scripts/test-remote-save-button-3189.sh`）。
#
# **本番の tako・daemon・tailscale・本物の ssh 先・`~/.ssh` には触らない**: HOME / data / state / discovery は mktemp
# 配下、tailscale / ssh / sftp は偽物。落とすのは自分で起こした pid だけ。窓は常設の仮想ディスプレイ（tako-vd）へ出る。
# 用意できなければ終了コード 4（未実測）で終わる。CI には登録しない（GUI が要る）。CI 側の担保は番犬
# `crates/tako-control/tests/issue3205_remote_origin_carryover_watchdog.rs`。
#
# 使い方: bash scripts/test-remote-origin-carryover-3205.sh   （ONLY=fixed|legacy で片方だけ・KEEP=1 で砂場を残す）
set -uo pipefail
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL TAKO_CLI \
  CLAUDE_CODE_PLUGIN_DIRS CLAUDE_CONFIG_DIR TAKO_3205_LEGACY TAKO_3191_LEGACY TAKO_3189_LEGACY \
  TAKO_3026_LEGACY TAKO_966_LEGACY TAKO_1659_LEGACY TAKO_1677_LEGACY TAKO_OFFLOAD
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ARMS="${ONLY:-fixed legacy}"
TMP="$(mktemp -d /tmp/tk3205-XXXXXX)"
TMP="$(cd "$TMP" && pwd -P)"
R=/home/testuser

arm_pid() { cat "$TMP/$1/gui.pid" 2>/dev/null || true; }
cleanup() {
  local arm pid
  for arm in $ARMS; do
    (arm_env "$arm"; [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.pid" ] && "$TAKO_BIN" remote stop) > /dev/null 2>&1
    pid="$(arm_pid "$arm")"
    [ -n "$pid" ] && stop_isolated_gui "$pid"
  done
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "SSH 先のファイルを差し替えた後の保存（#3205）の実経路テスト"
# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1

# --- 偽の tailscale / ssh / sftp / ログインシェル ---------------------------------------
mkdir -p "$TMP/stubs" "$TMP/ts"
# 偽の tailscale は PATH の外に置く（隔離中の門 #2619 は PATH で引ける `tailscale` を本物とみなす）
cat > "$TMP/ts/tailscale" <<'SH'
#!/bin/sh
STATE="$TAKO_REMOTE_STATE_DIR"
[ "${1:-}" = "--socket" ] && shift 2
NODE="fake-3205.tailfake.ts.net"
case "${1:-}" in
  --version) echo "1.0.0-fake" ;;
  status)
    printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE" ;;
  whois)
    printf '{"Node":{"StableID":"nFAKE3205","Name":"iphone.tailfake.ts.net.","Hostinfo":{"Hostname":"iPhone"}},"UserProfile":{"LoginName":"tester@example.com"}}\n' ;;
  serve)
    case "${2:-}" in
      status) cat "$STATE/serve.json" 2>/dev/null || echo '{}' ;;
      --bg)
        printf '{"TCP":{"443":{"HTTPS":true}},"Web":{"%s:443":{"Handlers":{"/":{"Proxy":"%s"}}}}}\n' "$NODE" "${4:-}" > "$STATE/serve.json" ;;
      --https=443) echo '{}' > "$STATE/serve.json" ;;
      *) exit 1 ;;
    esac ;;
  *) exit 1 ;;
esac
SH
# 偽の ssh。ControlMaster は ControlPath の場所に印を置くだけ
cat > "$TMP/stubs/ssh" <<'SH'
#!/bin/sh
cp=""; op=""; master=0; prev=""
for a in "$@"; do
  case "$a" in
    ControlPath=*) cp="${a#ControlPath=}"; cp="${cp#\"}"; cp="${cp%\"}" ;;
    -N) master=1 ;;
  esac
  [ "$prev" = "-O" ] && op="$a"
  prev="$a"
done
if [ "$op" = exit ]; then [ -n "$cp" ] && rm -f "$cp"; exit 0; fi
if [ "$op" = check ]; then [ -n "$cp" ] && [ -e "$cp" ] && exit 0; exit 255; fi
if [ "$master" = 1 ]; then [ -n "$cp" ] && : > "$cp"; exit 0; fi
echo "fake ssh (#3205): $*"
exit 255
SH
cat > "$TMP/stubs/sftp" <<SH
#!/bin/sh
exec /usr/bin/perl "$TMP/stubs/sftp.pl" "\$@"
SH
# 偽の sftp（バッチを stdin から読み、`$FAKE_DIR/remote/<ホスト>` を相手のファイルシステムとして読み書きする）。
#   slow-put: 中身の秒数だけ put の前で眠る（眠っている間だけ `putting` が在る = 送っている途中の印）
#   fail-put: put を Permission denied で断る（送れない経路）
# put した中身は put.log へ「<ホスト> <中身>」で 1 行ずつ（改行は \n）記録する
cat > "$TMP/stubs/sftp.pl" <<'PL'
use strict;
use warnings;
use File::Copy qw(copy);
my $fake = $ENV{FAKE_DIR} or die "FAKE_DIR が無い\n";
my $host = $ARGV[-1];
my $root = "$fake/remote/$host";
my @lines = <STDIN>;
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
sub row {
  my ($path, $name) = @_;
  my $dir = -d $path;
  my $size = $dir ? 96 : (-s $path || 0);
  my $mode = $dir ? 'drwxr-xr-x' : ((stat($path))[2] & 0222) ? '-rw-r--r--' : '-r--r--r--';
  return sprintf("%s    1 fake     staff    %8d Nov 17 10:00 %s\n", $mode, $size, $name);
}
my $rc = 0;
$| = 1;
for my $line (@lines) {
  chomp $line;
  print "sftp> $line\n";
  my $soft = ($line =~ s/^-//);
  my ($cmd, @a) = args($line);
  next unless defined $cmd;
  last if $cmd eq 'bye';
  my $ok = 1;
  if ($cmd eq 'pwd') {
    print "Remote working directory: /home/testuser\n";
  } elsif ($cmd eq 'ls') {
    my $p = $a[-1];
    my $l = "$root$p";
    if (-d $l) {
      print row($l, '.'), row($l, '..');
      opendir(my $d, $l);
      for my $n (sort grep { !/^\./ } readdir $d) { print row("$l/$n", $n) }
    } elsif (-e $l) {
      (my $base = $p) =~ s{.*/}{};
      print row($l, $base);
    } else {
      print STDERR "Can't ls: \"$p\" not found\n";
      $ok = 0;
    }
  } elsif ($cmd eq 'get') {
    my ($r, $loc) = @a;
    unlink $loc;
    copy("$root$r", $loc) or do { print STDERR "File \"$r\" not found.\n"; $ok = 0 };
  } elsif ($cmd eq 'put') {
    my ($loc, $r) = @a;
    if (-e "$fake/slow-put") {
      open(my $h, '<', "$fake/slow-put"); my $s = <$h> // 1; close $h; chomp $s;
      open(my $p, '>', "$fake/putting"); close $p;
      select(undef, undef, undef, $s);
      unlink "$fake/putting";
    }
    if (-e "$fake/fail-put") {
      print STDERR "remote open(\"$r\"): Permission denied\n";
      $ok = 0;
    } else {
      copy($loc, "$root$r") or $ok = 0;
      open(my $in, '<', $loc); my $body = do { local $/; <$in> } // ''; close $in;
      $body =~ s/\n/\\n/g;
      open(my $log, '>>', "$fake/put.log"); print $log "$host $body\n"; close $log;
    }
  } elsif ($cmd eq 'rename') {
    rename("$root$a[0]", "$root$a[1]") or $ok = 0;
  } elsif ($cmd eq 'rm') {
    unlink "$root$a[0]";
  }
  if (!$ok && !$soft) { $rc = 1; last }
}
exit $rc;
PL
# 偽のログインシェル: `command -v ssh` / `sftp` には偽物を答える。それ以外は /bin/sh
cat > "$TMP/stubs/isosh" <<SH
#!/bin/sh
if [ "\$1" = "-l" ]; then shift; fi
case "\$*" in
  *"command -v ssh"*) echo "$TMP/stubs/ssh"; exit 0 ;;
  *"command -v sftp"*) echo "$TMP/stubs/sftp"; exit 0 ;;
esac
exec /bin/sh "\$@"
SH
fake_exec_warm "$TMP/ts/tailscale" "$TMP/stubs/ssh" "$TMP/stubs/sftp" "$TMP/stubs/isosh" || exit 1

# --- 腕ごとの隔離した環境（置き場もソケットも分ける） -------------------------------------
TOOLS="/usr/bin:/bin:/usr/sbin:/sbin"
export TAKO_ISOLATED=1 TAKO_PERSIST=0 TAKO_AUTO_RENAME=0 SHELL="$TMP/stubs/isosh" PATH="$TMP/stubs:$TOOLS"
export TAKO_TAILSCALE_BIN="$TMP/ts/tailscale"
# #841 / #1452: 隔離環境では curl を serve の代わり・GUI 側として名乗る
export TAKO_REMOTE_TRUSTED_PEER_NAMES="curl" TAKO_REMOTE_TRUSTED_ADMIN_NAMES="curl"
arm_env() {
  local d="$TMP/$1"
  export HOME="$d/home" FAKE_DIR="$d/fake" TAKO_DATA_DIR="$d/data" TAKO_DISCOVERY_DIR="$d/disc"
  export TAKO_REMOTE_STATE_DIR="$d/remote" TAKO_ORCHESTRATOR_DIR="$d/orch" TAKO_SESSIONS_FILE="$d/sessions.yaml"
  export TAKO_PANE_LOG_DIR="$d/panelogs" TAKO_WORKERS_FILE="$d/workers.yaml" TAKO_TMUX_SOCKET="tk3205-$$-$1"
  ISOLATED_GUI_DISCOVERY_DIR="$d/disc"
}
for name in ssh sftp; do
  case "$(command -v "$name")" in
    "$TMP"/*) : ;;
    *) echo "砂場の PATH の $name が偽物でない"; exit 1 ;;
  esac
done
for name in tailscale claude; do
  if command -v "$name" > /dev/null 2>&1; then echo "砂場の PATH に $name が居る"; exit 1; fi
done

# --- 判定 -------------------------------------------------------------------------------
pass() { echo "  [OK] $1"; }
fail() { echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}
# 腕ごとの期待（$2 = fixed / $3 = legacy）。legacy の腕の OK は「修正前の壊れ方がそのまま出た」なので、値を添える
check_arm() {
  if [ "$ARM" = legacy ]; then
    check_eq "$1 → 修正前は '${3}'" "$3" "$4"
  else
    check_eq "$1" "$2" "$4"
  fi
}
# 条件が成り立つまで待つ（最大 15 秒。合否は続く check が決める）
until_true() {
  local i
  for i in $(seq 1 150); do
    if "$@"; then return 0; fi
    sleep 0.1
  done
  return 1
}
one_line() { perl -0pe 's/\n/\\n/g' "$1" 2>/dev/null; }

# --- 手順の部品（どれも腕の env の中で呼ぶ） ----------------------------------------------
t() { "$TAKO_BIN" "$@" 2>> "$D/cli.err"; }
remote_file() { echo "$FAKE_DIR/remote/$1$R/$2"; }
remote_is() { [ "$(one_line "$(remote_file "$1" "$2")")" = "$3" ]; }
puts() { wc -l 2>/dev/null < "$FAKE_DIR/put.log" | tr -d ' '; }
puts_are() { [ "$(puts)" = "$1" ]; }
putting() { [ -e "$FAKE_DIR/putting" ]; }
not_putting() { ! putting; }
file_is() { [ "$(one_line "$1")" = "$2" ]; }
pane_json() { t list | jq -c --argjson p "$1" 'first(.tabs[].panes[] | select(.id == $p) | .preview)'; }
# そのペインが指す SSH 先（ローカルなら -）と書き戻しの状態
origin_of() { pane_json "$1" | jq -r 'if .remote == null then "-" else .remote.label end'; }
state_of() { pane_json "$1" | jq -r 'if .remote == null then "-" else .remote.state end'; }
state_is() { [ "$(state_of "$1")" = "$2" ]; }
close_previews() {
  local pane
  for pane in $(t list | jq -r '.tabs[].panes[] | select(.preview != null) | .id'); do
    t close --pane "$pane" > /dev/null || fail "プレビューのペイン ${pane} を閉じられない"
  done
}
# 相手とローカルを決まった中身へ戻し、プレビューを閉じる
reset() {
  close_previews
  rm -f "${FAKE_DIR:?}/slow-put" "${FAKE_DIR:?}/fail-put" "${FAKE_DIR:?}/put.log"
  : > "$FAKE_DIR/put.log"
  printf 'A1\nA2\nA3\n' > "$(remote_file h1 a.txt)"
  printf 'C\n' > "$(remote_file h1 c.txt)"
  printf 'other A\n' > "$(remote_file h2 a.txt)"
  printf '# title\n\ntext\n' > "$(remote_file h1 note.md)"
  printf 'B1\nB2\n' > "$W/b.txt"
}
open_remote() { t remote-folder open-file "$1" "$R/$2" --no-focus > "$D/open.json" && jq -r .pane < "$D/open.json"; }
cached() { jq -r .cached_path < "$D/open.json"; }
open_local() { t open --pane "$ROOT" "$@" > "$D/open-local.json" && jq -r .pane < "$D/open-local.json"; }
jump() { t jump "$1" --pane "$ROOT" --json > "$D/jump.json"; }
# 全文を置き換えて保存する（応答を save.json へ）
edit_save() {
  t edit apply "$2" --pane "$1" > /dev/null && t edit save --pane "$1" > "$D/save.json"
}

# 1 回目（$2）の書き戻しの途中に 2 回目（$3）の自動保存を入れる（2 回目は手元に書けて、送るのは待っている）
save_twice_midway() {
  t edit start --pane "$1" > /dev/null
  t edit autosave true --pane "$1" > /dev/null
  echo 3 > "$FAKE_DIR/slow-put"
  t edit apply "$2" --pane "$1" > /dev/null
  until_true putting || fail "1 回目の自動保存が書き戻しを始めない"
  t edit apply "$3" --pane "$1" > /dev/null
  until_true file_is "$(cached)" "$(printf %s "$3" | perl -0pe 's/\n/\\n/g')" || fail "2 回目の自動保存が手元へ書かれない"
  putting || fail "2 回目の保存が 1 回目の書き戻しの途中に入らなかった（段取りの失敗）"
}
pending_body() { one_line "$(find "$TAKO_DATA_DIR/remote-cache/pending" -name '*.body' | head -n 1)"; }
pending_is() { [ "$(pending_body)" = "$1" ]; }

HOST_HDR="fake-3205.tailfake.ts.net"
api() {
  local method="$1" path="$2" body="${3:-}"
  set -- -s -o "$D/body" -w '%{http_code}' -X "$method" "$BASE$path" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR"
  [ -n "$body" ] && set -- "$@" -H 'Content-Type: application/json' --data-binary "$body"
  curl "$@"
}
api_ok() { [ "$(api GET /api/health)" = 200 ]; }
start_daemon() {
  t remote start > "$D/daemon.log" || { fail "daemon を起こせない"; return 1; }
  until_true test -s "$TAKO_REMOTE_STATE_DIR/tako-remote.port" || { fail "daemon の port が読めない"; return 1; }
  BASE="http://127.0.0.1:$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.port")"
  until_true api_ok
  api POST /api/pair '{"name":"iPhone","role":"interact"}' > /dev/null
  curl -s -o /dev/null -X POST "$BASE/api/admin/pair/approve" \
    -H "X-Tako-Admin: $(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.token")" \
    -H 'Content-Type: application/json' -d '{"device_id":"nFAKE3205","role":"interact"}'
  api GET /api/files > /dev/null
  LOCAL_ROOT="$(jq -r 'first(.roots[] | select(.ssh != true and .name == "work") | .id) // ""' < "$D/body")"
  SSH_ROOT="$(jq -r 'first(.roots[] | select(.ssh == true) | .id) // ""' < "$D/body")"
  [ -n "$LOCAL_ROOT" ] && [ -n "$SSH_ROOT" ] || { fail "スマホのルートの一覧が揃わない"; return 1; }
}
phone_save() {
  local etag
  api GET "/api/files/content?root=$1&path=$2" > /dev/null
  etag="$(jq -r .etag < "$D/body")"
  api PUT "/api/files/content?root=$1&path=$2" "$(jq -cn --arg t "$3" --arg e "$etag" '{text:$t,etag:$e}')"
}

# --- 本体 -------------------------------------------------------------------------------
scenario() {
  local p q b="$W/b.txt" a="$(remote_file h1 a.txt)" copy
  echo "== ① ローカルの B へ差し替えて保存する"
  reset
  p="$(open_remote h1 a.txt)"
  q="$(open_local "$b")"
  check_eq "同じペインが B に差し替わる" "$p" "$q"
  check_arm "差し替えた後のペインが指す SSH 先" "-" "h1:$R/a.txt" "$(origin_of "$q")"
  edit_save "$q" $'B by cli\n'
  check_eq "CLI: B に書かれる" 'B by cli\n' "$(one_line "$b")"
  check_arm "CLI: SSH 先の A" 'A1\nA2\nA3\n' 'B by cli\n' "$(one_line "$a")"
  check_arm "CLI: 応答が SSH 先を言わない" null "h1:$R/a.txt" "$(jq -r '.remote.label // "null"' < "$D/save.json")"

  reset
  p="$(open_remote h1 a.txt)"
  q="$(open_local "$b")"
  t edit start --pane "$q" > /dev/null
  t edit autosave true --pane "$q" > /dev/null
  t edit apply $'B by autosave\n' --pane "$q" > /dev/null
  until_true file_is "$b" 'B by autosave\n'
  check_eq "自動保存: B に書かれる" 'B by autosave\n' "$(one_line "$b")"
  # 修正前はこの直後に A への書き戻しが走る（legacy の腕が届くまで待って、待ち方の検出力を示す）
  if [ "$ARM" = legacy ]; then until_true remote_is h1 a.txt 'B by autosave\n'; else sleep 2; fi
  check_arm "自動保存: SSH 先の A" 'A1\nA2\nA3\n' 'B by autosave\n' "$(one_line "$a")"
  check_arm "自動保存: SSH 先へ送った回数" 0 1 "$(puts)"

  reset
  check_eq "スマホ: SSH 先の A を保存できる" 200 "$(phone_save "$SSH_ROOT" a.txt $'A by phone\n')"
  check_eq "スマホ: A に書かれる" 'A by phone\n' "$(one_line "$a")"
  check_eq "スマホ: 続けてローカルの B を保存できる" 200 "$(phone_save "$LOCAL_ROOT" b.txt $'B by phone\n')"
  check_eq "スマホ: B に書かれる" 'B by phone\n' "$(one_line "$b")"
  check_arm "スマホ: SSH 先の A" 'A by phone\n' 'B by phone\n' "$(one_line "$a")"

  reset
  cp "$a" "$W/a.txt"
  p="$(open_remote h1 a.txt)"
  cp "$(cached)" "$W/$(basename "$(cached)")"
  for copy in "$W/a.txt" "$W/$(basename "$(cached)")"; do
    open_remote h1 a.txt > /dev/null
    q="$(open_local "$copy")"
    edit_save "$q" $'same name\n'
    check_arm "名前と中身が同じローカルのファイル: SSH 先の A" 'A1\nA2\nA3\n' 'same name\n' "$(one_line "$a")"
    printf 'A1\nA2\nA3\n' > "$a"
  done

  echo "== ② 別の SSH 先の C へ差し替えて保存する"
  reset
  p="$(open_remote h1 a.txt)"
  q="$(open_remote h1 c.txt)"
  check_eq "同じホスト: 同じペインが C に差し替わる" "$p" "$q"
  edit_save "$q" $'C edited\n'
  check_eq "同じホスト: C にだけ書かれる" 'C edited\n|A1\nA2\nA3\n' "$(one_line "$(remote_file h1 c.txt)")|$(one_line "$a")"
  q="$(open_remote h2 a.txt)"
  check_eq "別のホスト: 同じペインが差し替わる" "$p" "$q"
  edit_save "$q" $'other edited\n'
  check_eq "別のホストの同じパス: そのホストにだけ書かれる" 'other edited\n|A1\nA2\nA3\n|C edited\n' \
    "$(one_line "$(remote_file h2 a.txt)")|$(one_line "$a")|$(one_line "$(remote_file h1 c.txt)")"

  echo "== ③ 同じ A の開き直しの後も SSH 先へ届く"
  reset
  p="$(open_remote h1 a.txt)"
  copy="$(cached)"
  check_eq "行の指定: 同じペイン" "$p" "$(open_local "$copy" --line 2)"
  edit_save "$p" $'A by line\nA2\n'
  check_eq "行の指定で開き直した後の保存が A へ届く" 'A by line\nA2\n' "$(one_line "$a")"
  t edit stop --pane "$p" > /dev/null
  check_eq "行を指定しない開き直し: 同じペイン" "$p" "$(open_local "$copy")"
  edit_save "$p" $'A reopened\nA2\n'
  check_eq "行を指定せず開き直した後の保存が A へ届く" 'A reopened\nA2\n' "$(one_line "$a")"

  p="$(open_remote h1 note.md)"
  copy="$(cached)"
  open_local "$copy" --mode code > /dev/null
  check_eq "表示の切り替え（コード）で SSH 先が残る" "h1:$R/note.md" "$(origin_of "$p")"
  open_local "$copy" --mode markdown > /dev/null
  edit_save "$p" $'# by mode\n'
  check_eq "表示を切り替えた後の保存が届く" '# by mode\n' "$(one_line "$(remote_file h1 note.md)")"
  t edit stop --pane "$p" > /dev/null

  p="$(open_remote h1 a.txt)"
  copy="$(cached)"
  printf 'touched outside\n' > "$copy"
  sleep 1
  check_eq "外部変更の読み直しの後も SSH 先が残る" "h1:$R/a.txt" "$(origin_of "$p")"
  edit_save "$p" $'A after reload\n'
  check_eq "読み直した後の保存が届く" 'A after reload\n' "$(one_line "$a")"

  reset
  p="$(open_remote h1 a.txt)"
  copy="$(cached)"
  open_local "$b" --line 1 > /dev/null
  edit_save "$p" $'B before back\n'
  t edit stop --pane "$p" > /dev/null
  jump back
  check_eq "戻る: 同じペインが A の写しを映す" "$p $copy" "$(jq -r '"\(.open.pane) \(.open.path)"' < "$D/jump.json")"
  check_eq "戻る: SSH 先が付いている" "h1:$R/a.txt" "$(origin_of "$p")"
  edit_save "$p" $'A after back\n'
  check_eq "戻った後の保存が A へ届く" 'A after back\n' "$(one_line "$a")"
  t edit stop --pane "$p" > /dev/null
  jump forward
  check_arm "進む: B には SSH 先が付かない" "-" "h1:$R/a.txt" "$(origin_of "$p")"
  edit_save "$p" $'B after forward\n'
  check_eq "進んだ後の保存は B に書かれる" 'B after forward\n' "$(one_line "$b")"
  check_arm "進んだ後の保存で A は変わらない" 'A after back\n' 'B after forward\n' "$(one_line "$a")"

  reset
  p="$(open_remote h1 a.txt)"
  copy="$(cached)"
  open_local "$copy" --line 2 > /dev/null
  open_local "$b" --line 1 > /dev/null
  t close --pane "$p" > /dev/null
  jump back
  q="$(jq -r .open.pane < "$D/jump.json")"
  check_arm "閉じた後の戻る: 新しいペインにも SSH 先が付く" "h1:$R/a.txt" "-" "$(origin_of "$q")"

  echo "== ④ 読み取り専用・送れていないの状態を持ち越さない"
  reset
  chmod 444 "$(remote_file h1 c.txt)"
  p="$(open_remote h1 c.txt)"
  if t edit start --pane "$p" > /dev/null; then fail "読み取り専用の C を編集できてしまう"; else pass "読み取り専用の C は編集を断る"; fi
  open_local "$b" > /dev/null
  if t edit start --pane "$p" > /dev/null; then q=editable; else q=refused; fi
  check_arm "差し替えた B は編集できる" editable refused "$q"
  chmod 644 "$(remote_file h1 c.txt)"

  reset
  p="$(open_remote h1 a.txt)"
  copy="$(cached)"
  : > "$FAKE_DIR/fail-put"
  if edit_save "$p" $'A unsent\n'; then fail "送れない保存が成功と言う"; else pass "送れない保存は失敗と言う"; fi
  check_eq "A の状態は failed" failed "$(state_of "$p")"
  t edit stop --pane "$p" > /dev/null
  open_local "$b" > /dev/null
  check_arm "差し替えた B に「送れていない」が残らない" "-" failed "$(state_of "$p")"
  check_eq "送れなかった A の中身は退避に残っている" 'A unsent\n' \
    "$(pending_body)"
  edit_save "$p" $'B while pending\n' || true
  check_arm "B を保存しても退避は A の中身のまま" 'A unsent\n' 'B while pending\n' \
    "$(pending_body)"
  rm -f "${FAKE_DIR:?}/fail-put"
  t edit stop --pane "$p" > /dev/null
  if [ "$ARM" = fixed ]; then
    open_local "$copy" > /dev/null
    check_eq "A の写しへ戻ると「送れていない」が出る" "pending" "$(state_of "$p")"
    open_local "$b" > /dev/null
    t remote-folder push h1 "$R/a.txt" > /dev/null
    check_eq "送り直すと A に届く" 'A unsent\n' "$(one_line "$a")"
  else
    rm -f "${TAKO_DATA_DIR:?}"/remote-cache/pending/*
  fi

  echo "== ⑤ 書き戻しの途中で差し替える"
  reset
  p="$(open_remote h1 a.txt)"
  save_twice_midway "$p" $'A v1\n' $'A v2\n'
  q="$(open_local "$b")"
  check_eq "途中でも同じペインが B に差し替わる" "$p" "$q"
  t edit start --pane "$p" > /dev/null
  check_arm "途中: B に「送っている途中」が出ない" "-" uploading "$(state_of "$p")"
  until_true puts_are 2
  until_true not_putting
  sleep 0.5
  check_arm "A へ送ったのは A の 1 回目と 2 回目の中身" 'h1 A v1\n h1 A v2\n' 'h1 A v1\n h1 B1\nB2\n' \
    "$(paste -sd' ' "$FAKE_DIR/put.log")"
  check_arm "A は 2 回目の中身で終わる" 'A v2\n' 'B1\nB2\n' "$(one_line "$a")"
  check_arm "書き戻しの結果が B に付かない" "-" saved "$(state_of "$p")"
  check_eq "B は変わっていない" 'B1\nB2\n' "$(one_line "$b")"

  reset
  p="$(open_remote h1 a.txt)"
  echo 2 > "$FAKE_DIR/slow-put"
  t edit apply $'A by cli save\n' --pane "$p" > /dev/null
  t edit save --pane "$p" > "$D/save-bg.json" &
  until_true putting || fail "CLI の保存が書き戻しを始めない"
  open_local "$b" > /dev/null
  wait $!
  check_eq "CLI の保存の途中で差し替えても A の中身で終わる" 'A by cli save\n' "$(one_line "$a")"
  check_arm "CLI の応答は差し替わったことを言う" true null "$(jq -r '.pane_closed // "null"' < "$D/save-bg.json")"
  check_arm "CLI の保存の結果が B に付かない" "-" saved "$(state_of "$p")"

  reset
  p="$(open_remote h1 a.txt)"
  t edit start --pane "$p" > /dev/null
  t edit autosave true --pane "$p" > /dev/null
  echo 2 > "$FAKE_DIR/slow-put"
  : > "$FAKE_DIR/fail-put"
  t edit apply $'A fails later\n' --pane "$p" > /dev/null
  until_true putting || fail "失敗する書き戻しが始まらない"
  open_local "$b" > /dev/null
  until_true not_putting
  sleep 1
  check_arm "途中で差し替えた後の失敗が B に付かない" "-" failed "$(state_of "$p")"
  check_eq "失敗した A の中身は退避に残る" 'A fails later\n' \
    "$(pending_body)"
  rm -f "${TAKO_DATA_DIR:?}"/remote-cache/pending/*

  echo "== ⑤' 書き戻しの途中に 2 回目を保存して、ペインを閉じる"
  reset
  p="$(open_remote h1 a.txt)"
  save_twice_midway "$p" $'A v1\n' $'A v2\n'
  t close --pane "$p" > /dev/null || fail "書き戻しの途中のペインを閉じられない"
  # 修正前は 1 回目が届いたところで終わる（2 回目が来ないことを 2 秒見る）
  if [ "$ARM" = legacy ]; then until_true puts_are 1; sleep 2; else until_true remote_is h1 a.txt 'A v2\n'; fi
  check_arm "閉じても 2 回目の保存が A へ届く" 'A v2\n' 'A v1\n' "$(one_line "$a")"
  check_eq "届いたので退避は残らない" '' "$(pending_body)"
  rm -f "${FAKE_DIR:?}/slow-put"
  open_remote h1 a.txt > /dev/null
  check_arm "次に A を開くと 2 回目の中身が出る" 'A v2\n' 'A v1\n' "$(one_line "$(cached)")"

  reset
  p="$(open_remote h1 a.txt)"
  save_twice_midway "$p" $'A v1\n' $'A v2\n'
  : > "$FAKE_DIR/fail-put"
  t close --pane "$p" > /dev/null || fail "書き戻しの途中のペインを閉じられない"
  if [ "$ARM" = legacy ]; then until_true pending_is 'A v1\n'; sleep 2; else until_true pending_is 'A v2\n'; fi
  check_arm "閉じた後に送れなければ 2 回目の中身が退避に残る" 'A v2\n' 'A v1\n' "$(pending_body)"
  check_eq "送れなかった A は変わらない" 'A1\nA2\nA3\n' "$(one_line "$a")"
  rm -f "${FAKE_DIR:?}/slow-put" "${FAKE_DIR:?}/fail-put"
  t remote-folder push h1 "$R/a.txt" > /dev/null
  check_arm "送り直すと 2 回目の中身が A に届く" 'A v2\n' 'A v1\n' "$(one_line "$a")"

  echo "== ⑥ 端の場合"
  reset
  for copy in "$W/pic.png" "$W/doc.pdf"; do
    p="$(open_remote h1 a.txt)"
    q="$(open_local "$copy")"
    check_eq "${copy##*/}: 同じペインが差し替わる" "$p" "$q"
    check_arm "${copy##*/}: SSH 先が残らない" "-" "h1:$R/a.txt" "$(origin_of "$q")"
  done
  p="$(open_remote h1 a.txt)"
  if open_local "$W/none.txt" > /dev/null; then fail "無いファイルを開けてしまう"; else pass "無いファイルは開くのを断る"; fi
  check_eq "断られた後も A のまま" "h1:$R/a.txt" "$(origin_of "$p")"
  t edit apply $'A dirty\n' --pane "$p" > /dev/null
  q="$(open_local "$b")"
  if [ "$p" != "$q" ]; then pass "未保存の A は差し替えず、B は別のペインに開く"; else fail "未保存の A が差し替わった"; fi
  check_eq "未保存の A の SSH 先は残り、B には付かない" "h1:$R/a.txt -" "$(origin_of "$p") $(origin_of "$q")"
  edit_save "$q" $'B beside\n'
  check_eq "B の保存は B だけ" 'B beside\n|A1\nA2\nA3\n' "$(one_line "$b")|$(one_line "$a")"
  t edit save --pane "$p" > /dev/null
  check_eq "A の保存は A に届く" 'A dirty\n' "$(one_line "$a")"
}

run_arm() {
  ARM="$1" D="$TMP/$1" W="$TMP/$1/work"
  arm_env "$ARM"
  BASE="" LOCAL_ROOT="" SSH_ROOT=""
  ROOT="$(t list | jq -r '.tabs[0].panes[0].id')"
  reset
  t tree add "$W" > /dev/null && t remote-folder open h1 "$R" --no-terminal > /dev/null \
    || { fail "フォルダと偽の SSH 先を開けない"; return; }
  start_daemon && scenario
  t remote stop > /dev/null
  if grep -q panicked "$D/app.log"; then fail "GUI のログに panic がある"; else pass "GUI のログに panic が無い"; fi
  echo "ARM_DONE"
}

for arm in $ARMS; do
  d="$TMP/$arm"
  mkdir -p "$d/home" "$d/data" "$d/disc" "$d/remote" "$d/orch" "$d/work" "$d/fake/remote/h1$R" "$d/fake/remote/h2$R"
  # 1x1 の PNG と、いちばん小さい PDF
  printf 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==' \
    | base64 -D > "$d/work/pic.png"
  printf '%%PDF-1.1\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 99 99]>>endobj\ntrailer<</Root 1 0 R>>\n' \
    > "$d/work/doc.pdf"
  arm_env "$arm"
  rc=0
  if [ "$arm" = legacy ]; then set -- TAKO_3205_LEGACY=1; else set --; fi
  launch_isolated_gui "$d/app.log" ${1+"$@"} || rc=$?
  if [ "$rc" -ne 0 ]; then
    echo "未実測: 隔離 GUI を立てられない（終了コード ${rc}）"
    exit "$rc"
  fi
  echo "$ISOLATED_GUI_PID" > "$d/gui.pid"
  wait_isolated_gui "$d/app.log" || exit 1
  if [ "$("$TAKO_BIN" list | jq '.tabs | length')" != 1 ]; then
    echo "繋がった先が隔離インスタンスではない。本番 GUI を触る恐れがあるので中止する"
    exit 1
  fi
done
# 腕は互いに頼らない（置き場・ソケット・GUI が別）ので並べて走らせる
pids=""
for arm in $ARMS; do
  (run_arm "$arm") > "$TMP/$arm/out.log" 2>&1 &
  pids="$pids $!"
done
for pid in $pids; do wait "$pid"; done

PASS=0
FAIL=0
for arm in $ARMS; do
  echo
  echo "#### ${arm}"
  sed -e "s#${TMP}#<TMP>#g" "$TMP/$arm/out.log" | grep -v '^ARM_DONE$'
  PASS=$((PASS + $(grep -c '^  \[OK\]' "$TMP/$arm/out.log")))
  FAIL=$((FAIL + $(grep -c '^  \[NG\]' "$TMP/$arm/out.log")))
  if ! grep -q '^ARM_DONE$' "$TMP/$arm/out.log"; then
    echo "  [NG] ${arm} の腕が最後まで走っていない"
    FAIL=$((FAIL + 1))
  fi
done
echo
echo "結果: PASS ${PASS} / FAIL ${FAIL}"
[ "$FAIL" -eq 0 ] || exit 1
tako_exit 0
