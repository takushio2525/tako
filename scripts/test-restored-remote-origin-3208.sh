#!/usr/bin/env bash
# test-restored-remote-origin-3208.sh — #3208: tako を再起動した後、復元された SSH 先のファイルのプレビューの保存が
# SSH 先へ届くことの実経路テスト
#
# 隔離した tako-app に偽の ssh / sftp の先（砂場の中の小さな「リモート」）を開き、「開く → GUI を終えて起動し直す →
# 編集して保存する」を通して、SSH 先・手元の写し・退避のバイト列を前後で比べる。3 つの腕を並べて走らせる。
#   fixed   = 直した版どうしの再起動
#   legacy  = 同じバイナリで修正前の形にした再起動（`TAKO_3208_LEGACY=1`。壊れ方がそのまま出る）
#   upgrade = 修正前の形で開いた写し（SSH 先の記録が無い）を、直した版で復元する = 版を上げた直後の 1 回目の再起動
# 見るもの:
#   ① 保存が届く（CLI・自動保存・Markdown・同じ A の 2 枚目）・復元のときに SSH 先へファイルを取りに行かない
#   ② 再起動の間に SSH 先が変わった・基準が無い → 上書きせず競合
#   ③ 読み取り専用・ローカルのファイル・写しが消えた
#   ④ SSH 先の記録が壊れている・別のファイルを指している → どこへも書かずに断り、開き直すと直る
#   ⑤ 復元した A を別のファイルへ差し替えた後の保存（#3205）
#   ⑥ 切断中の保存と 2 回続けた再起動・送り直し・スマホの保存・未保存のままの再起動
# ⌘S と見出しの「保存」ボタンは自動保存と同じ `push_preview_remote_async` で書き戻す（ボタンを実マウスで押すのは
# `scripts/test-remote-save-button-3189.sh`）。
#
# **本番の tako・daemon・tailscale・本物の ssh 先・`~/.ssh` には触らない**: HOME / data / state / discovery は mktemp
# 配下、tailscale / ssh / sftp は偽物。落とすのは自分で起こした pid だけ。窓は常設の仮想ディスプレイ（tako-vd）へ出る。
# 用意できなければ終了コード 4（未実測）で終わる。CI には登録しない（GUI が要る）。CI 側の担保は `remote_fs` の
# 単体テストと番犬 `crates/tako-control/tests/issue3205_remote_origin_carryover_watchdog.rs`。
#
# 使い方: bash scripts/test-restored-remote-origin-3208.sh   （ONLY="fixed legacy upgrade" の一部で絞る・KEEP=1 で砂場を残す）
set -uo pipefail
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL TAKO_CLI \
  CLAUDE_CODE_PLUGIN_DIRS CLAUDE_CONFIG_DIR TAKO_3208_LEGACY TAKO_3205_LEGACY TAKO_3191_LEGACY TAKO_3189_LEGACY \
  TAKO_3026_LEGACY TAKO_966_LEGACY TAKO_1659_LEGACY TAKO_1677_LEGACY TAKO_OFFLOAD
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ARMS="${ONLY:-fixed legacy upgrade}"
TMP="$(mktemp -d /tmp/tk3208-XXXXXX)"
TMP="$(cd "$TMP" && pwd -P)"
R=/home/testuser
# 砂場の PATH には tmux が無いので、後片付け（tmux_socket_kill）が使う本物を先に控える
REAL_TMUX="$(command -v tmux || true)"

arm_pid() { cat "$TMP/$1/gui.pid" 2>/dev/null || true; }
cleanup() {
  local arm pid
  for arm in $ARMS; do
    (arm_env "$arm"; [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.pid" ] && "$TAKO_BIN" remote stop) > /dev/null 2>&1
    pid="$(arm_pid "$arm")"
    [ -n "$pid" ] && stop_isolated_gui "$pid"
    # 器（tmux）のサーバーは GUI を終えても残る。この腕の器だけを名指して落とす
    tmux_socket_kill "tk3208-$$-$arm"
  done
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "再起動で復元した SSH 先のファイルの保存（#3208）の実経路テスト"
# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/tmux-socket.sh
. "$REPO_ROOT/scripts/lib/tmux-socket.sh"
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
NODE="fake-3208.tailfake.ts.net"
case "${1:-}" in
  --version) echo "1.0.0-fake" ;;
  status)
    printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE" ;;
  whois)
    printf '{"Node":{"StableID":"nFAKE3208","Name":"iphone.tailfake.ts.net.","Hostinfo":{"Hostname":"iPhone"}},"UserProfile":{"LoginName":"tester@example.com"}}\n' ;;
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
if [ -e "$FAKE_DIR/offline" ]; then
  [ "$op" = check ] || echo "ssh: connect to host h1 port 22: Connection refused" >&2
  exit 255
fi
if [ "$op" = exit ]; then [ -n "$cp" ] && rm -f "$cp"; exit 0; fi
if [ "$op" = check ]; then [ -n "$cp" ] && [ -e "$cp" ] && exit 0; exit 255; fi
if [ "$master" = 1 ]; then [ -n "$cp" ] && : > "$cp"; exit 0; fi
echo "fake ssh (#3208): $*"
exit 255
SH
cat > "$TMP/stubs/sftp" <<SH
#!/bin/sh
exec /usr/bin/perl "$TMP/stubs/sftp.pl" "\$@"
SH
# 偽の sftp（バッチを stdin から読み、`$FAKE_DIR/remote/<ホスト>` を相手のファイルシステムとして読み書きする）。
#   offline: 繋がらない（ssh も同じ）
# 受けた命令は sftp.log、put した中身は put.log へ「<ホスト> <中身>」で 1 行ずつ（改行は \n）記録する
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
if (-e "$fake/offline") {
  print STDERR "ssh: connect to host $host port 22: Connection refused\nConnection closed\n";
  exit 255;
}
for my $line (@lines) {
  chomp $line;
  print "sftp> $line\n";
  my $soft = ($line =~ s/^-//);
  open(my $all, '>>', "$fake/sftp.log"); print $all "$line\n"; close $all;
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
    copy($loc, "$root$r") or $ok = 0;
    open(my $in, '<', $loc); my $body = do { local $/; <$in> } // ''; close $in;
    $body =~ s/\n/\\n/g;
    open(my $log, '>>', "$fake/put.log"); print $log "$host $body\n"; close $log;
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
# 復元を見るので永続化は入れる（器のソケットは腕ごと）
TOOLS="/usr/bin:/bin:/usr/sbin:/sbin"
export TAKO_ISOLATED=1 TAKO_PERSIST=1 TAKO_AUTO_RENAME=0 SHELL="$TMP/stubs/isosh" PATH="$TMP/stubs:$TOOLS"
export TAKO_TAILSCALE_BIN="$TMP/ts/tailscale"
# #841 / #1452: 隔離環境では curl を serve の代わり・GUI 側として名乗る
export TAKO_REMOTE_TRUSTED_PEER_NAMES="curl" TAKO_REMOTE_TRUSTED_ADMIN_NAMES="curl"
arm_env() {
  local d="$TMP/$1"
  export HOME="$d/home" FAKE_DIR="$d/fake" TAKO_DATA_DIR="$d/data" TAKO_DISCOVERY_DIR="$d/disc"
  export TAKO_REMOTE_STATE_DIR="$d/remote" TAKO_ORCHESTRATOR_DIR="$d/orch" TAKO_SESSIONS_FILE="$d/sessions.yaml"
  export TAKO_PANE_LOG_DIR="$d/panelogs" TAKO_WORKERS_FILE="$d/workers.yaml" TAKO_TMUX_SOCKET="tk3208-$$-$1"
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
text_of() { one_line "$(remote_file h1 "$1")"; }
remote_is() { [ "$(text_of "$1")" = "$2" ]; }
pane_json() { t list | jq -c --argjson p "$1" 'first(.tabs[].panes[] | select(.id == $p) | .preview)'; }
# そのペインが指す SSH 先（ローカルなら -・分からなければ ?）と書き戻しの状態
origin_of() { pane_json "$1" | jq -r 'if .remote == null then "-" else (.remote.label // "?") end'; }
state_of() { pane_json "$1" | jq -r 'if .remote == null then "-" else .remote.state end'; }
read_only_of() { pane_json "$1" | jq -r 'if .remote == null then "-" else .remote.read_only end'; }
pending_of() { # <SSH 先のパスの名前> の退避の本文（無ければ空）
  local json
  for json in "$TAKO_DATA_DIR"/remote-cache/pending/*.json; do
    [ -e "$json" ] || continue
    [ "$(jq -r .path < "$json")" = "$R/$1" ] && one_line "${json%.json}.body"
  done
}
# 開く（既存のプレビューを差し替える）。写しのパスは cached で読む
open_remote() { t remote-folder open-file h1 "$R/$1" --no-focus > "$D/open.json" && jq -r .pane < "$D/open.json"; }
cached() { jq -r .cached_path < "$D/open.json"; }
# 自分だけのタブに開く（同じタブの別のプレビューを差し替えない）
open_tab() { t open "$1" --pane "$ROOT" --new-tab > "$D/open-tab.json" && jq -r .pane < "$D/open-tab.json"; }
# SSH 先のファイルを自分だけのタブに開き、ペインの番号を返す（写しのパスは <名前>.copy へ）
open_remote_tab() {
  open_remote "$1" > /dev/null
  cached > "$D/${1##*/}.copy"
  open_tab "$(cached)"
}
copy_of() { cat "$D/$1.copy"; }
edit_save() { # 全文を置き換えて保存する（応答は save.json・断りの文は save.err）
  : > "$D/save.json"
  "$TAKO_BIN" edit apply "$2" --pane "$1" > /dev/null 2> "$D/save.err" \
    && "$TAKO_BIN" edit save --pane "$1" > "$D/save.json" 2> "$D/save.err"
}
saved() { jq -r '.saved // false' < "$D/save.json" 2>/dev/null | grep . || echo false; }
file_has() { grep -qF -- "$2" "$1" 2>/dev/null; }

launch() { # 腕の env で GUI を起こす（引数は env の追加）
  local rc=0 log
  RUN=$((RUN + 1))
  log="$D/app.$RUN.log"
  launch_isolated_gui "$log" ${1+"$@"} || rc=$?
  if [ "$rc" -ne 0 ]; then
    echo "未実測: 隔離 GUI を立てられない（終了コード ${rc}）"
    return "$rc"
  fi
  echo "$ISOLATED_GUI_PID" > "$D/gui.pid"
  wait_isolated_gui "$log" || return 1
}
# 自分で起こした GUI を終えて、同じ置き場で起こし直す。$1 = レイアウトへ書かれたことを待つファイルの名前
restart() {
  local name="$1" old
  shift
  until_true file_has "$TAKO_DATA_DIR/layout.json" "$name" || fail "再起動の前に ${name} がレイアウトへ書かれない"
  old="$(cat "$D/gui.pid")"
  stop_isolated_gui "$old"
  : > "$D/gui.pid"
  : > "$FAKE_DIR/sftp.log"
  launch ${1+"$@"} || { fail "起動し直せない"; return 1; }
}

HOST_HDR="fake-3208.tailfake.ts.net"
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
    -H 'Content-Type: application/json' -d '{"device_id":"nFAKE3208","role":"interact"}'
}
ssh_root() {
  api GET /api/files > /dev/null
  SSH_ROOT="$(jq -r 'first(.roots[] | select(.ssh == true) | .id) // ""' < "$D/body")"
  [ -n "$SSH_ROOT" ]
}
phone_read() { api GET "/api/files/content?root=$SSH_ROOT&path=$1" > /dev/null; jq -r .etag < "$D/body"; }
phone_write() { api PUT "/api/files/content?root=$SSH_ROOT&path=$1" "$(jq -cn --arg t "$2" --arg e "$3" '{text:$t,etag:$e}')"; }

remote_put() { printf %s "$2" > "$(remote_file h1 "$1")"; }

# --- 直した版どうし / 修正前どうしの再起動 --------------------------------------------------
scenario() {
  local env_arg="${1:-}" a a2 note ro b d e g m f x p etag copy
  echo "== 用意: 開いて、GUI を終えて起動し直す"
  a="$(open_remote_tab a.txt)"
  a2="$(open_tab "$(copy_of a.txt)")"
  note="$(open_remote_tab note.md)"
  ro="$(open_remote_tab ro.txt)"
  d="$(open_remote_tab d.txt)"
  e="$(open_remote_tab e.txt)"
  g="$(open_remote_tab g.txt)"
  m="$(open_remote_tab m.txt)"
  f="$(open_remote_tab f.txt)"
  b="$(open_tab "$W/b.txt")"
  check_eq "再起動の前: A が SSH 先を指す" "h1:$R/a.txt h1:$R/a.txt" "$(origin_of "$a") $(origin_of "$a2")"
  # 止まっている間に起きること: 相手の変更・基準の消失・記録の破損・別のファイルを指す記録・写しの消失
  until_true file_has "$TAKO_DATA_DIR/layout.json" b.txt
  remote_put d.txt $'D changed by someone\n'
  rm -f "$(copy_of e.txt).tako-base"
  if [ -e "$(copy_of g.txt).tako-origin" ]; then
    printf '{"host":"h1","pa' > "$(copy_of g.txt).tako-origin"
    cp "$(copy_of a.txt).tako-origin" "$(copy_of m.txt).tako-origin"
  fi
  rm -f "$(copy_of f.txt)"
  restart b.txt ${env_arg:+"$env_arg"} || return

  echo "== ① 復元した A の保存が SSH 先へ届く"
  check_eq "復元のときに SSH 先のファイルを取りに行かない" 0 "$(grep -c '^\(get\|put\)' "$FAKE_DIR/sftp.log")"
  check_arm "A と 2 枚目が SSH 先を指す" "h1:$R/a.txt h1:$R/a.txt" "- -" "$(origin_of "$a") $(origin_of "$a2")"
  edit_save "$a" $'A by cli\n'
  check_eq "CLI: 応答は保存済み" true "$(saved)"
  check_arm "CLI: SSH 先の A" 'A by cli\n' 'A1\nA2\n' "$(text_of a.txt)"
  check_arm "CLI: 応答が書き戻しを言う" saved null "$(jq -r '.remote.state // "null"' < "$D/save.json")"
  t edit stop --pane "$a" > /dev/null
  t edit start --pane "$a2" > /dev/null
  check_arm "自動保存は SSH 先のファイルでは既定で切れている" false true "$(t edit autosave --pane "$a2" | jq -r .autosave)"
  t edit autosave true --pane "$a2" > /dev/null
  t edit apply $'A by autosave\n' --pane "$a2" > /dev/null
  if [ "$ARM" = legacy ]; then sleep 2; else until_true remote_is a.txt 'A by autosave\n'; fi
  check_arm "2 枚目の自動保存（⌘S・ボタンと同じ書き戻し）: SSH 先の A" 'A by autosave\n' 'A1\nA2\n' "$(text_of a.txt)"
  t edit stop --pane "$a2" > /dev/null
  edit_save "$note" $'# edited\n'
  check_arm "Markdown: SSH 先" '# edited\n' '# title\n' "$(text_of note.md)"
  p="$(open_tab "$(copy_of a.txt)")"
  check_eq "写しのパスを直接開く（最近開いたファイル・ジャンプ履歴と同じ口）" "$(origin_of "$a")" "$(origin_of "$p")"

  echo "== ② 再起動の間に変わった・基準が無い"
  edit_save "$d" $'D mine\n'
  check_arm "D: 保存済みと言わない" false true "$(saved)"
  check_eq "D: 相手の変更が残る" 'D changed by someone\n' "$(text_of d.txt)"
  check_arm "D: 書きたかった中身は退避に残る" 'D mine\n' '' "$(pending_of d.txt)"
  check_arm "D: 競合と記録される" conflict "" \
    "$(cat "$TAKO_DATA_DIR"/remote-cache/pending/*.json 2>/dev/null | jq -r --arg p "$R/d.txt" 'select(.path == $p) | .kind')"
  edit_save "$e" $'E mine\n'
  check_arm "E（基準が無い）: 保存済みと言わない" false true "$(saved)"
  check_eq "E: SSH 先は変わらない" 'E\n' "$(text_of e.txt)"

  echo "== ③ 読み取り専用・ローカル・写しが消えた"
  check_arm "読み取り専用と出る" true - "$(read_only_of "$ro")"
  edit_save "$ro" $'RO mine\n'
  check_arm "読み取り専用: 保存済みと言わない" false true "$(saved)"
  check_eq "読み取り専用: SSH 先は変わらない" 'RO\n' "$(text_of ro.txt)"
  check_eq "ローカルの B には SSH 先が付かない" "-" "$(origin_of "$b")"
  edit_save "$b" $'B local\n'
  check_eq "ローカルの B は今までどおり保存できる" 'true B local\n' "$(saved) $(one_line "$W/b.txt")"
  edit_save "$f" $'F mine\n'
  check_eq "写しが消えた F: SSH 先は変わらない" 'F\n' "$(text_of f.txt)"

  echo "== ④ SSH 先の記録が信じられない"
  for x in "$g g.txt G" "$m m.txt M"; do
    # shellcheck disable=SC2086 # 3 つの語へ分ける
    set -- $x
    check_arm "$2: SSH 先が分からないと言う" "? unknown" "- -" "$(origin_of "$1") $(state_of "$1")"
    edit_save "$1" $'mine\n'
    check_arm "$2: 保存済みと言わない" false true "$(saved)"
    if [ "$ARM" != legacy ]; then
      if grep -q '開き直' "$D/save.err"; then pass "$2: 断りが「開き直す」と言う"; else fail "$2: 断りの文: $(cat "$D/save.err")"; fi
    fi
    check_eq "$2: SSH 先は変わらない" "$3\\n" "$(text_of "$2")"
  done
  check_arm "記録が指していた A にも書かれない" 'A by autosave\n' 'A1\nA2\n' "$(text_of a.txt)"
  p="$(open_remote g.txt)"
  edit_save "$p" $'G reopened\n'
  check_eq "SSH 先から開き直すと保存が届く" 'true G reopened\n' "$(saved) $(text_of g.txt)"
  check_eq "開き直した後は、写しを開いたペインも SSH 先を指す" "h1:$R/g.txt" \
    "$(origin_of "$(open_tab "$(copy_of g.txt)")")"

  echo "== ⑤ 復元した A を別のファイルへ差し替える（#3205）"
  remote_put a.txt $'A by autosave\n'
  t edit stop --pane "$a" > /dev/null
  p="$(t open "$W/b.txt" --pane "$a" | jq -r .pane)"
  check_eq "同じペインが B に差し替わる" "$a" "$p"
  edit_save "$a" $'B swapped\n'
  check_eq "B だけに書かれる" 'B swapped\n|A by autosave\n' "$(one_line "$W/b.txt")|$(text_of a.txt)"
  t edit stop --pane "$a" > /dev/null
  t open "$(copy_of note.md)" --mode code --pane "$a" > /dev/null
  edit_save "$a" $'# swapped\n'
  check_arm "別の SSH 先の写しへ差し替えるとそちらへ届く" '# swapped\n' '# title\n' "$(text_of note.md)"
  check_eq "A は変わらない" 'A by autosave\n' "$(text_of a.txt)"
  t edit stop --pane "$a" > /dev/null

  echo "== ⑥ 切断中の保存・2 回続けた再起動・スマホ"
  remote_put o.txt $'O\n'
  remote_put s.txt $'S\n'
  remote_put u.txt $'U\n'
  p="$(open_remote_tab o.txt)"
  x="$(open_remote_tab s.txt)"
  m="$(open_remote_tab u.txt)"
  start_daemon && until_true ssh_root || fail "スマホのルートの一覧に SSH 先が無い"
  etag="$(phone_read s.txt)"
  t edit apply $'U unsaved\n' --pane "$m" > /dev/null
  restart u.txt ${env_arg:+"$env_arg"} || return
  check_eq "未保存のままの再起動: 本文は SSH 先の版で、SSH 先も変わらない" 'U\n|U\n' "$(one_line "$(copy_of u.txt)")|$(text_of u.txt)"
  : > "$FAKE_DIR/offline"
  edit_save "$p" $'O offline\n'
  check_arm "切断中: 保存済みと言わない" false true "$(saved)"
  check_arm "切断中: 送れていないと言う" failed - "$(state_of "$p")"
  check_arm "切断中: 退避に残る" 'O offline\n' '' "$(pending_of o.txt)"
  until_true api_ok
  phone_write s.txt $'S by phone\n' "$etag" > "$D/phone.code"
  check_arm "スマホ・切断中: 退避に残る" 'S by phone\n' '' "$(pending_of s.txt)"
  restart u.txt ${env_arg:+"$env_arg"} || return
  check_arm "切断中に続けて再起動しても SSH 先と「送れていない」が残る" "h1:$R/o.txt pending" "- -" "$(origin_of "$p") $(state_of "$p")"
  check_eq "本文は送れなかった編集のまま" 'O offline\n' "$(one_line "$(copy_of o.txt)")"
  check_eq "SSH 先はまだ変わらない" 'O\n S\n' "$(text_of o.txt) $(text_of s.txt)"
  rm -f "${FAKE_DIR:?}/offline"
  t remote-folder push h1 "$R/o.txt" > /dev/null
  t remote-folder push h1 "$R/s.txt" > /dev/null
  check_arm "繋がった後に送り直すと届く" 'O offline\n S by phone\n' 'O\n S\n' "$(text_of o.txt) $(text_of s.txt)"
  # スマホの保存は取り直してから書くので、繋がっている間は修正前でも届く
  until_true api_ok
  check_eq "スマホ・繋がっている間: 届く" '200 U by phone\n' \
    "$(phone_write u.txt $'U by phone\n' "$(phone_read u.txt)") $(text_of u.txt)"
  t remote stop > /dev/null
}

# --- 版を上げた直後の 1 回目の再起動 -------------------------------------------------------
scenario_upgrade() {
  local a deep ro b p
  echo "== 前の版で開いた写しを、直した版で復元する"
  a="$(open_remote_tab a.txt)"
  deep="$(open_remote_tab sub/deep.txt)"
  ro="$(open_remote_tab ro.txt)"
  b="$(open_tab "$W/b.txt")"
  check_eq "前の版は SSH 先の記録を残さない" 0 "$(find "$TAKO_DATA_DIR/remote-cache" -name '*.tako-origin' | wc -l | tr -d ' ')"
  restart b.txt || return
  check_eq "開いているフォルダの直下の A は SSH 先が分かる" "h1:$R/a.txt" "$(origin_of "$a")"
  edit_save "$a" $'A upgraded\n'
  check_eq "A の保存が届く" 'true A upgraded\n' "$(saved) $(text_of a.txt)"
  check_eq "下のフォルダのファイルは SSH 先が分からないと言う" "? unknown" "$(origin_of "$deep") $(state_of "$deep")"
  edit_save "$deep" $'deep mine\n'
  check_eq "分からないものは保存済みと言わず、SSH 先も写しも変えない" 'false deep\n deep\n' \
    "$(saved) $(text_of sub/deep.txt) $(one_line "$(copy_of deep.txt)")"
  if grep -q '開き直' "$D/save.err"; then pass "断りが「開き直す」と言う"; else fail "断りの文: $(cat "$D/save.err")"; fi
  edit_save "$ro" $'RO mine\n'
  check_eq "読み取り専用（前の版の写しでは分からない）: 保存済みと言わず、SSH 先を変えない" 'false RO\n' "$(saved) $(text_of ro.txt)"
  edit_save "$b" $'B local\n'
  check_eq "ローカルの B は今までどおり" 'true B local\n -' "$(saved) $(one_line "$W/b.txt") $(origin_of "$b")"
  p="$(open_remote sub/deep.txt)"
  edit_save "$p" $'deep reopened\n'
  check_eq "SSH 先から開き直すと届く" 'true deep reopened\n' "$(saved) $(text_of sub/deep.txt)"
  restart deep.txt || return
  check_eq "次の再起動からは分かる" "h1:$R/sub/deep.txt" "$(origin_of "$deep")"
  edit_save "$deep" $'deep restored\n'
  check_eq "次の再起動の後の保存が届く" 'true deep restored\n' "$(saved) $(text_of sub/deep.txt)"
}

run_arm() {
  ARM="$1" D="$TMP/$1" W="$TMP/$1/work" RUN=0 BASE="" SSH_ROOT="" ROOT=""
  arm_env "$ARM"
  local first=""
  [ "$ARM" = fixed ] || first="TAKO_3208_LEGACY=1"
  launch ${first:+"$first"} || return
  if [ "$(t list | jq '.tabs | length')" != 1 ]; then
    fail "繋がった先が隔離インスタンスではない。本番 GUI を触る恐れがあるので中止する"
    return
  fi
  ROOT="$(t list | jq -r '.tabs[0].panes[0].id')"
  t remote-folder open h1 "$R" --no-terminal > /dev/null || { fail "偽の SSH 先を開けない"; return; }
  case "$ARM" in
    upgrade) scenario_upgrade ;;
    legacy) scenario TAKO_3208_LEGACY=1 ;;
    *) scenario ;;
  esac
  if grep -l panicked "$D"/app.*.log; then fail "GUI のログに panic がある"; else pass "GUI のログに panic が無い"; fi
  echo "ARM_DONE"
}

for arm in $ARMS; do
  d="$TMP/$arm"
  mkdir -p "$d/home" "$d/data" "$d/disc" "$d/remote" "$d/orch" "$d/work" "$d/fake/remote/h1$R/sub"
  h="$d/fake/remote/h1$R"
  printf 'A1\nA2\n' > "$h/a.txt"
  printf '# title\n' > "$h/note.md"
  for name in ro d e g m f; do printf '%s\n' "$(printf %s "$name" | tr '[:lower:]' '[:upper:]')" > "$h/$name.txt"; done
  chmod 444 "$h/ro.txt"
  printf 'deep\n' > "$h/sub/deep.txt"
  printf 'B1\n' > "$d/work/b.txt"
  : > "$d/fake/sftp.log"
done
# 面を先に 1 回だけ用意する（腕を並べると同時に起こしに行く）
iso_ensure_display || { echo "未実測: 仮想ディスプレイを用意できない"; exit 4; }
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
