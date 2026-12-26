#!/usr/bin/env bash
# test-stale-body-save-3198.sh — #3198: 送れなかった保存があるファイルを開き直して編集しても、送れなかった中身が
# 黙って失われないことの、GUI からの実経路テスト
#
# 隔離した tako-app に偽の ssh / sftp の先（砂場の中の小さな「リモート」）を開き、「開く → 切れている間に保存する →
# GUI を終えて起動し直す → SSH 先から開き直す → 繋ぎ直す → 編集して保存する」を通して、SSH 先・手元の写し・退避の
# バイト列を前後で比べる。2 つの腕を並べて走らせる。
#   fixed  = 直した版
#   legacy = 同じバイナリで修正前の形（`TAKO_3198_LEGACY=1`。壊れ方がそのまま出る）
# 見るもの:
#   A 送り直し（自動）の後に、送る前から開いていた古い本文を保存する      → 競合（修正前は送れた中身が消える）
#   B 送り直しの前に、開き直した本文を編集して保存する                      → 前の退避が残り、見出しでも分かる
#   C 手の `tako remote-folder push` の後の保存 / 開いているペインの「送れていません」が外れる
#   D 編集せずに保存する（CLI）                                              → 送れなかった中身が残る
#   E 1 つのペインで切れている間に 2 回保存 → 送り直し → 続けて編集して保存 → 競合にならない
#   F 同じファイルを 2 つのペインで開いて、古いほうから保存する              → 先の保存が消えない
#   G 写しにだけ残った編集（退避なし）を開き直す                             → 退避へ入れてから写しを替える
#   H スマホからの保存も同じ判定                                             → 前の退避が残る
#
# **本番の tako・daemon・tailscale・本物の ssh 先・`~/.ssh` には触らない**: HOME / data / state / discovery は mktemp
# 配下、tailscale / ssh / sftp は偽物。落とすのは自分で起こした pid だけ。窓は常設の仮想ディスプレイ（tako-vd）へ出る。
# 用意できなければ終了コード 4（未実測）で終わる。CI には登録しない（GUI が要る）。CI 側の担保は
# `crates/tako-control/tests/issue3198_stale_body.rs`（同じ形 + 端の場合）と番犬 `issue3198_body_basis_watchdog.rs`。
#
# 使い方: bash scripts/test-stale-body-save-3198.sh   （ONLY=fixed / ONLY=legacy で絞る・KEEP=1 で砂場を残す）
set -uo pipefail
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL TAKO_CLI \
  CLAUDE_CODE_PLUGIN_DIRS CLAUDE_CONFIG_DIR TAKO_3198_LEGACY TAKO_3208_LEGACY TAKO_3205_LEGACY TAKO_3191_LEGACY TAKO_3189_LEGACY \
  TAKO_3026_LEGACY TAKO_966_LEGACY TAKO_1659_LEGACY TAKO_1677_LEGACY TAKO_OFFLOAD
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ARMS="${ONLY:-fixed legacy}"
TMP="$(mktemp -d /tmp/tk3198-XXXXXX)"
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
    tmux_socket_kill "tk3198-$$-$arm"
  done
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "送れなかった保存が残るファイルの保存（#3198）の実経路テスト"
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
NODE="fake-3198.tailfake.ts.net"
case "${1:-}" in
  --version) echo "1.0.0-fake" ;;
  status)
    printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE" ;;
  whois)
    printf '{"Node":{"StableID":"nFAKE3198","Name":"iphone.tailfake.ts.net.","Hostinfo":{"Hostname":"iPhone"}},"UserProfile":{"LoginName":"tester@example.com"}}\n' ;;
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
echo "fake ssh (#3198): $*"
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
  export TAKO_PANE_LOG_DIR="$d/panelogs" TAKO_WORKERS_FILE="$d/workers.yaml" TAKO_TMUX_SOCKET="tk3198-$$-$1"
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
pending_of() { # <SSH 先のパスの名前> の退避を「中身:種別」で並べる（無ければ空）
  local json
  for json in "$TAKO_DATA_DIR"/remote-cache/pending/*.json; do
    [ -e "$json" ] || continue
    [ "$(jq -r .path < "$json")" = "$R/$1" ] || continue
    printf '%s:%s\n' "$(one_line "${json%.json}.body")" "$(jq -r .kind < "$json")"
  done | LC_ALL=C sort | paste -s -d ' ' -
}
# `tako remote-folder pending` が言う件数
pending_count() { t remote-folder pending h1 | jq --arg p "$R/$1" '[.pending[] | select(.path == $p)] | length'; }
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
  # 繋がるようになるのは、GUI が止まっている間（動いている間に戻すと、自動の送り直しが先に走る）
  rm -f "${FAKE_DIR:?}/offline"
  launch ${1+"$@"} || { fail "起動し直せない"; return 1; }
}

HOST_HDR="fake-3198.tailfake.ts.net"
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
    -H 'Content-Type: application/json' -d '{"device_id":"nFAKE3198","role":"interact"}'
}
ssh_root() {
  api GET /api/files > /dev/null
  SSH_ROOT="$(jq -r 'first(.roots[] | select(.ssh == true) | .id) // ""' < "$D/body")"
  [ -n "$SSH_ROOT" ]
}
phone_read() { api GET "/api/files/content?root=$SSH_ROOT&path=$1" > /dev/null; jq -r .etag < "$D/body"; }
phone_write() { api PUT "/api/files/content?root=$SSH_ROOT&path=$1" "$(jq -cn --arg t "$2" --arg e "$3" '{text:$t,etag:$e}')"; }

remote_put() { printf %s "$2" > "$(remote_file h1 "$1")"; }

# --- 手順 ----------------------------------------------------------------------------------
log_count() { grep -cF -- "$1" "$TAKO_DATA_DIR/persist.log" 2> /dev/null || true; }
log_grew() { [ "$(log_count "$1")" -gt "$2" ]; }
# 2 秒ごとの見張り（`drive_remote_recovery`）が切断 / 復帰を見つけるまで待つ（最大 60 秒）
wait_log() { # <行> <前の件数>
  local i
  for i in 1 2 3 4; do until_true log_grew "$1" "$2" && return 0; done
  fail "見張りが「$1」を記録しない"
}
go_offline() {
  local before
  before="$(log_count "リモートフォルダの自動復帰に失敗: h1")"
  : > "$FAKE_DIR/offline"
  wait_log "リモートフォルダの自動復帰に失敗: h1" "$before"
}
come_back() {
  local before
  before="$(log_count "リモートフォルダを自動復帰: h1")"
  rm -f "${FAKE_DIR:?}/offline"
  wait_log "リモートフォルダを自動復帰: h1" "$before"
}
pending_flag() { pane_json "$1" | jq -r '.remote.pending_write // false'; }

scenario() {
  local env_arg="${1:-}" a b c d e f1 f2 g h etag copy name panes=""
  echo "== 用意: 切れている間に保存して、GUI を終えて起動し直す"
  for name in a b c d h; do panes="$panes $(open_remote_tab "$name.txt")"; done
  open_remote_tab g.txt > /dev/null
  : > "$FAKE_DIR/offline"
  for a in $panes; do edit_save "$a" $'v1\n'; done
  check_eq "SSH 先は v0 のまま・退避に v1" 'v0\n v1\n:unreachable' "$(text_of a.txt) $(pending_of a.txt)"
  copy="$(copy_of g.txt)"
  restart g.txt ${env_arg:+"$env_arg"} || return
  # G の用意: 前の版が写しにだけ保存した編集（退避なし）
  printf 'only here\n' > "$copy"

  echo "== B: 送り直しの前に、開き直した本文を編集して保存する"
  b="$(open_remote b.txt)"
  check_eq "B: 開き直した本文は SSH 先の v0" 'v0\n' "$(one_line "$(cached)")"
  check_eq "B: 開いただけで、送れていない保存があると分かる" "pending true" "$(state_of "$b") $(pending_flag "$b")"
  edit_save "$b" $'v0 edited\n'
  check_eq "B: 保存は書けた" 'true v0 edited\n' "$(saved) $(text_of b.txt)"
  check_arm "B: 前の起動の v1 が退避に残る" 'v1\n:unreachable' "" "$(pending_of b.txt)"
  check_arm "B: remote-folder pending で分かる" 1 0 "$(pending_count b.txt)"
  check_arm "B: 開いているペインでも分かる" "saved true" "saved false" "$(state_of "$b") $(pending_flag "$b")"
  t remote-folder push h1 "$R/b.txt" > /dev/null
  check_arm "B: 残した v1 を後で送っても、黙って上書きしない" 'v0 edited\n v1\n:conflict' 'v0 edited\n ' \
    "$(text_of b.txt) $(pending_of b.txt)"

  echo "== D: 編集せずに保存する"
  d="$(open_remote d.txt)"
  t edit start --pane "$d" > /dev/null
  t edit save --pane "$d" > "$D/save.json" 2> "$D/save.err"
  check_arm "D: v1 が退避に残る" 'v0\n v1\n:unreachable' 'v0\n ' "$(text_of d.txt) $(pending_of d.txt)"

  echo "== C: 手の push の後の保存"
  c="$(open_remote_tab c.txt)"
  t edit start --pane "$c" > /dev/null
  check_eq "C: 送る前は「送れていない」" "pending true" "$(state_of "$c") $(pending_flag "$c")"
  t remote-folder push h1 "$R/c.txt" > /dev/null
  check_eq "C: v1 が SSH 先に載り、退避が片付く" 'v1\n ' "$(text_of c.txt) $(pending_of c.txt)"
  check_eq "C: 開いているペインの「送れていない」が外れる" "idle false" "$(state_of "$c") $(pending_flag "$c")"
  edit_save "$c" $'v0 edited\n'
  check_arm "C: 送る前から開いていた本文の保存は断られ、v1 が残る" 'false v1\n' 'true v0 edited\n' "$(saved) $(text_of c.txt)"
  check_arm "C: 断られた編集は退避に残る" 'v0 edited\n:conflict' "" "$(pending_of c.txt)"

  echo "== G: 写しにだけ残った編集を開き直す"
  g="$(open_remote g.txt)"
  check_eq "G: 開き直した本文は SSH 先の版" 'v0\n' "$(one_line "$copy")"
  check_arm "G: 写しにだけあった編集が退避に残る" 'only here\n:unsent' "" "$(pending_of g.txt)"
  check_arm "G: 見出しで分かる" "pending true" "idle false" "$(state_of "$g") $(pending_flag "$g")"
  if [ "$ARM" != legacy ]; then
    t remote-folder push h1 "$R/g.txt" > /dev/null
    check_eq "G: 人が送れば届く" 'only here\n ' "$(text_of g.txt) $(pending_of g.txt)"
  fi

  echo "== H: スマホからの保存"
  start_daemon && until_true ssh_root || fail "スマホのルートの一覧に SSH 先が無い"
  etag="$(phone_read h.txt)"
  h="$(phone_write h.txt $'by phone\n' "$etag")"
  check_eq "H: 書けた" '200 by phone\n' "$h $(text_of h.txt)"
  check_arm "H: 前の起動の v1 が退避に残る" 'v1\n:unreachable' "" "$(pending_of h.txt)"
  t remote stop > /dev/null

  echo "== E: 1 つのペインで切れている間に 2 回保存し、繋がった後も続ける"
  remote_put e.txt $'v0\n'
  e="$(open_remote_tab e.txt)"
  a="$(open_remote_tab a.txt)"
  t edit start --pane "$a" > /dev/null
  go_offline
  edit_save "$e" $'e1\n'
  edit_save "$e" $'e2\n'
  check_eq "E: 切れている間は後の中身だけが退避に残る" 'v0\n e2\n:unreachable' "$(text_of e.txt) $(pending_of e.txt)"
  come_back
  check_eq "E: 自動の送り直しで後の中身が届く" 'e2\n ' "$(text_of e.txt) $(pending_of e.txt)"
  check_eq "E: ペインの「送れていない」が外れる" "saved false" "$(state_of "$e") $(pending_flag "$e")"
  edit_save "$e" $'e3\n'
  check_eq "E: 続けて編集した保存は競合にならない" 'true e3\n ' "$(saved) $(text_of e.txt) $(pending_of e.txt)"

  echo "== A: 自動の送り直しの後に、送る前から開いていた古い本文を保存する"
  check_eq "A: 前の起動の v1 が自動で SSH 先に載った" 'v1\n ' "$(text_of a.txt) $(pending_of a.txt)"
  check_arm "D: 残っていた v1 も、復帰で自動的に届く" 'v1\n ' 'v0\n ' "$(text_of d.txt) $(pending_of d.txt)"
  edit_save "$a" $'v0 edited\n'
  check_arm "A: 保存は断られ、v1 が残る" 'false v1\n' 'true v0 edited\n' "$(saved) $(text_of a.txt)"
  check_arm "A: 断られた編集は退避に残る" 'v0 edited\n:conflict' "" "$(pending_of a.txt)"
  check_arm "A: ペインにも送れていないと出る" "failed true" "saved false" "$(state_of "$a") $(pending_flag "$a")"
  if [ "$ARM" != legacy ]; then
    if grep -q '変わ' "$D/save.err"; then pass "A: 断りが「SSH 先が変わっている」と言う"; else fail "A: 断りの文: $(cat "$D/save.err")"; fi
  fi
  a="$(open_remote a.txt)"
  edit_save "$a" $'v1 edited\n'
  check_eq "A: 開き直せば v1 の続きとして保存できる" 'true v1 edited\n' "$(saved) $(text_of a.txt)"

  echo "== F: 同じファイルを 2 つのペインで開く"
  remote_put f.txt $'v0\n'
  f1="$(open_remote_tab f.txt)"
  f2="$(open_tab "$(copy_of f.txt)")"
  # f2 に未保存の編集がある = f1 の保存へ追従できない本文
  t edit start --pane "$f2" > /dev/null
  t edit apply $'from f2\n' --pane "$f2" > /dev/null
  edit_save "$f1" $'from f1\n'
  check_eq "F: 先の保存が届く" 'true from f1\n' "$(saved) $(text_of f.txt)"
  "$TAKO_BIN" edit save --pane "$f2" > "$D/save.json" 2> "$D/save.err"
  check_eq "F: 後の保存は保存済みと言わず、先の保存が消えない" 'false from f1\n' "$(saved) $(text_of f.txt)"
}

run_arm() {
  ARM="$1" D="$TMP/$1" W="$TMP/$1/work" RUN=0 BASE="" SSH_ROOT="" ROOT=""
  arm_env "$ARM"
  local first=""
  [ "$ARM" = fixed ] || first="TAKO_3198_LEGACY=1"
  launch ${first:+"$first"} || return
  if [ "$(t list | jq '.tabs | length')" != 1 ]; then
    fail "繋がった先が隔離インスタンスではない。本番 GUI を触る恐れがあるので中止する"
    return
  fi
  ROOT="$(t list | jq -r '.tabs[0].panes[0].id')"
  t remote-folder open h1 "$R" --no-terminal > /dev/null || { fail "偽の SSH 先を開けない"; return; }
  case "$ARM" in
    legacy) scenario TAKO_3198_LEGACY=1 ;;
    *) scenario ;;
  esac
  if grep -l panicked "$D"/app.*.log; then fail "GUI のログに panic がある"; else pass "GUI のログに panic が無い"; fi
  echo "ARM_DONE"
}

for arm in $ARMS; do
  d="$TMP/$arm"
  mkdir -p "$d/home" "$d/data" "$d/disc" "$d/remote" "$d/orch" "$d/work" "$d/fake/remote/h1$R"
  h="$d/fake/remote/h1$R"
  for name in a b c d g h; do printf 'v0\n' > "$h/$name.txt"; done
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
