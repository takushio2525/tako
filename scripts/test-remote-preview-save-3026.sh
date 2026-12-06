#!/usr/bin/env bash
# test-remote-preview-save-3026.sh — #3026: SSH 先のファイルのプレビューの保存（MCP / CLI）と、実行の前の保存が
# GUI を止めないことの実経路テスト
#
# 偽の ssh / sftp（どこへも繋がない。sftp は砂場の中の小さな「リモート」を読み書きする）を置いた隔離 GUI で、
# リモートフォルダの open-file → 編集開始 → 1 文字打つ、までを済ませてから保存を投げる。番号は Issue #3026 の受け入れ条件:
#   1. 返らない sftp で保存（MCP `tako_preview_save`・CLI `tako edit save`・CLI `tako run` の保存前）を投げ、
#      その最中に別の IPC（`tako list`）が待たされるかと、perf.log の `メインスレッド専有: dispatch:<要求>` を見る。
#      修正後は `tako list` がすぐ返り専有が出ない。修正前のバイナリ（`PRE_FIX=1`）と `TAKO_3026_LEGACY=1` は
#      偽物を落とすまで待たされる
#   2. 返る sftp で、保存の結果（応答の JSON と、相手側に書かれた中身）を段ごとに残す
#      （save / overwrite / `--force`・競合・失敗）。`OUT_DIR` を渡すと段の出力を写す = 修正前のバイナリの
#      出力と突き合わせられる。同じ回の gui と legacy は最後に突き合わせる
#   3. 境界: 重なった保存（遅い put の最中に次の保存）で古い本文が後から書き戻されない・
#      転送の最中にプレビューを閉じても panic・ハングせず理由つきで返る
#
# **本物の ssh 先・本物の `~/.ssh`・本番の tako に触らない**: HOME / data / discovery は mktemp 配下。
# ssh / sftp はログインシェルの `command -v` が答える偽物（偽のログインシェル `isosh`）。落とすのは自分で起こした
# pid だけ。窓は常設の仮想ディスプレイ（tako-vd）へ出る。
#
# 選んで回す: ONLY=gui|legacy（既定は両方）・PRE_FIX=1（`TAKO_BIN` / `APP_BIN` に修正前のバイナリを渡した回。
# gui の段の期待を「待たされる」にし、legacy の段は回さない）・OUT_DIR=<dir>（段の出力の写し先）。
# CI には登録しない（GUI が要る）。CI 側の担保は単体テスト（dispatch.rs の `issue3026_*`・remote_fs.rs の
# `issue3026_*`）と番犬（`crates/tako-control/tests/issue3026_remote_preview_save_offload_watchdog.rs`）。
#
# 使い方: bash scripts/test-remote-preview-save-3026.sh
set -uo pipefail
# 人が読む出力は表示言語に従う（#2365）。判定は日本語の字面なので日本語表示へ固定する
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  CLAUDE_CODE_PLUGIN_DIRS TAKO_CLI TAKO_3026_LEGACY TAKO_IPC_TIMEOUT_SECS TAKO_PERF_LOG CLAUDE_CONFIG_DIR \
  TAKO_TMUX_BIN TAKO_TMUX_SOCKET TAKO_966_LEGACY TAKO_OFFLOAD
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ONLY="${ONLY:-}"
PRE_FIX="${PRE_FIX:-}"
OUT_DIR="${OUT_DIR:-}"
PASS=0
FAIL=0
UNMEASURED=0

pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
unmeasured() { UNMEASURED=$((UNMEASURED + 1)); echo "  [未実測] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}
want() { [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]; }
now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }

TMP="$(mktemp -d /tmp/tako-3026-XXXXXX)"
APP_PID=""
MCP_PID=""
FAKE_DIR="$TMP/fake"
HOST3026="fakehost3026"
REMOTE_DIR="/home/testuser"
# セクションごとに別のファイル（同じファイルを開き直すと、手元の写しの読み直しが編集中のバッファと競合する）
REMOTE_FILE="$REMOTE_DIR/hello.sh"
ORIGINAL="$(printf '#!/bin/sh\necho hello-3026\n')"

# 偽物を落とす（止まる前に自分で書いた pid だけ）
kill_fakes() {
  local f
  for f in "$FAKE_DIR/pids"/*; do
    [ -f "$f" ] || continue
    kill -KILL "${f##*/}" >/dev/null 2>&1 || true
    rm -f "$f"
  done
}
cleanup() {
  kill_fakes
  [ -n "$MCP_PID" ] && kill -KILL "$MCP_PID" >/dev/null 2>&1
  stop_isolated_gui "$APP_PID"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "SSH 先のプレビューの保存が GUI を止めないかの実経路テスト（#3026）"

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
caffeinate -d -u -w $$ >/dev/null 2>&1 &

# --- 偽の ssh / sftp / ログインシェル ------------------------------------------------
HOME_DIR="$TMP/home"
mkdir -p "$HOME_DIR" "$TMP/stubs" "$FAKE_DIR/pids" "$FAKE_DIR/remote$REMOTE_DIR" "$TMP/out"
# 偽の ssh。ControlMaster の `-O check` / `-O exit` と張る形（`-N -f`）には ControlPath のファイルで答え、
# それ以外（SSH ペイン）はどこへも繋がずに終わる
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
case "$op" in
  check) [ -n "$cp" ] && [ -e "$cp" ] && exit 0; exit 255 ;;
  exit) [ -n "$cp" ] && rm -f "$cp"; exit 0 ;;
esac
if [ "$master" = 1 ]; then
  [ -n "$cp" ] && : > "$cp"
  exit 0
fi
echo "fake ssh (#3026): $*"
exit 255
SH
# 偽の sftp（バッチを stdin から読み、`$FAKE_DIR/remote` を相手のファイルシステムとして読み書きする）。
#   hang-sftp: バッチが hello.sh を指すなら pid を書いて止まる（tree の読み直しなど他の sftp は止めない）
#   slow-put: 中身の秒数だけ put の前で眠る（重なった保存・転送中の close の窓）
#   fail-put: put を Permission denied で断る（失敗の経路）
# put した中身は put.log へ 1 行ずつ（改行は \n）記録する = 相手側へ書いた順番を後から読む。
# 本体は perl（空打ちの補助はシェルの 1 行を差し込むので、実行ファイルはシェルの包みにする）
cat > "$TMP/stubs/sftp" <<SH
#!/bin/sh
exec /usr/bin/perl "$TMP/stubs/sftp.pl" "\$@"
SH
cat > "$TMP/stubs/sftp.pl" <<'PL'
use strict;
use warnings;
use File::Copy qw(copy);
my $fake = $ENV{FAKE_DIR} or die "FAKE_DIR が無い\n";
my $root = "$fake/remote";
my @lines = <STDIN>;
sub mark { return -e "$fake/$_[0]" }
if (mark('hang-sftp') && grep { /hello/ } @lines) {
  open(my $h, '>', "$fake/pids/$$"); close $h;
  exec '/bin/sleep', '600';
}
# sftp の二重引用符の引数（\" と \\ だけを戻す）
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
  return sprintf("%s    1 fake     staff    %8d Nov 17 10:00 %s\n", $dir ? 'drwxr-xr-x' : '-rw-r--r--', $size, $name);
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
    copy("$root$r", $loc) or do { print STDERR "File \"$r\" not found.\n"; $ok = 0 };
  } elsif ($cmd eq 'put') {
    my ($loc, $r) = @a;
    if (mark('slow-put')) {
      open(my $h, '<', "$fake/slow-put"); my $s = <$h> // 3; close $h; chomp $s;
      sleep($s || 3);
    }
    if (mark('fail-put')) {
      print STDERR "remote open(\"$r\"): Permission denied\n";
      $ok = 0;
    } else {
      copy($loc, "$root$r") or $ok = 0;
      open(my $in, '<', $loc); my $body = do { local $/; <$in> } // ''; close $in;
      $body =~ s/\n/\\n/g;
      open(my $log, '>>', "$fake/put.log"); print $log "$body\n"; close $log;
    }
  } elsif ($cmd eq 'rename') {
    rename("$root$a[0]", "$root$a[1]") or $ok = 0;
  } elsif ($cmd eq 'rm') {
    unlink "$root$a[0]";
  } elsif ($cmd eq 'chmod') {
    # 何もしない（mode は row が決める）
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
# 実行権は空打ちの補助が付ける（素の chmod にしない = #2222 / #2228）
fake_exec_warm "$TMP/stubs/ssh" "$TMP/stubs/sftp" "$TMP/stubs/isosh" || exit 1
SANDBOX_PATH="$TMP/stubs:/usr/bin:/bin:/usr/sbin:/sbin"
# 砂場の env（GUI と CLI で同じ）
sandbox_env() {
  echo "HOME=$HOME_DIR" "SHELL=$TMP/stubs/isosh" "TAKO_ISOLATED=1" "PATH=$SANDBOX_PATH" "FAKE_DIR=$FAKE_DIR"
}
# 砂場の PATH で ssh / sftp が偽物を指し、claude が見つからないこと（本物へ繋がない・本物を起こさない前提）
for name in ssh sftp; do
  resolved="$(env -i PATH="$SANDBOX_PATH" /bin/sh -c "command -v $name")"
  case "$resolved" in
    "$TMP"/*) pass "砂場の PATH の $name は偽物（${resolved}）" ;;
    *) fail "砂場の PATH の $name が偽物でない（${resolved}）"; exit 1 ;;
  esac
done
check_eq "砂場の PATH に claude が居ない" "" "$(env -i PATH="$SANDBOX_PATH" /bin/sh -c 'command -v claude' || true)"

# 印を置き直す（前の要求の偽物と pid の記録は先に片付ける）
set_flags() {
  kill_fakes
  rm -f "${FAKE_DIR:?}"/hang-* "${FAKE_DIR:?}"/slow-put "${FAKE_DIR:?}"/fail-put
  local name
  for name in "$@"; do
    case "$name" in
      slow-put=*) echo "${name#slow-put=}" > "$FAKE_DIR/slow-put" ;;
      *) : > "$FAKE_DIR/$name" ;;
    esac
  done
}
reset_remote() {
  printf '%s\n' "$ORIGINAL" > "$FAKE_DIR/remote$REMOTE_FILE"
  rm -f "${FAKE_DIR:?}/put.log"
}
# 段の最初に 1 回だけリモートフォルダを開く
open_folder() {
  local phase="$1"
  printf '%s\n' "$ORIGINAL" > "$FAKE_DIR/remote$REMOTE_DIR/hello.sh"
  mcp_call tako_remote_folder "{\"action\":\"open\",\"host\":\"$HOST3026\",\"path\":\"$REMOTE_DIR\",\"terminal\":false,\"focus\":false}" "$phase-fopen" 60
  check_eq "$phase: リモートフォルダを開いた" "true" "$(jf opened < "$TMP/out/$phase-fopen.out")"
}
remote_body() { cat "$FAKE_DIR/remote$REMOTE_FILE"; }

# 隔離の data / discovery（段ごとに分ける = 前の段の器を拾わない。#2157）
use_dirs() {
  export TAKO_DATA_DIR="$TMP/$1/data"
  export TAKO_DISCOVERY_DIR="$TMP/$1/disc"
  export TAKO_ORCHESTRATOR_DIR="$TMP/$1/orch"
  export TAKO_SESSIONS_FILE="$TMP/$1/sessions.yaml"
  export TAKO_PANE_LOG_DIR="$TMP/$1/panelogs"
  export TAKO_WORKERS_FILE="$TMP/$1/workers.yaml"
  mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR"
}
gui_socket() {
  local sock="$TAKO_DATA_DIR/tako.sock"
  [ -f "$TAKO_DATA_DIR/tako.sock.path" ] && sock="$(cat "$TAKO_DATA_DIR/tako.sock.path")"
  echo "$sock"
}

# 砂場の env で GUI の CLI を起こし、終わるか LIMIT 秒を過ぎるまで状態で待つ。
#   run_case <名前> <LIMIT 秒> -- <引数…>
# 結果: RC・ELAPSED（秒・小数 1 桁）・HUNG（1 = 上限まで返らず、こちらで落とした）
run_case() {
  local name="$1" limit="$2" t0 pid
  shift 2
  [ "${1:-}" = "--" ] && shift
  t0="$(now_ms)"
  # shellcheck disable=SC2046
  env $(sandbox_env) TAKO_SOCKET="$(gui_socket)" TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token")" \
    "$TAKO_BIN" "$@" < /dev/null > "$TMP/out/$name.out" 2> "$TMP/out/$name.err" &
  pid=$!
  HUNG=0
  RC=""
  while kill -0 "$pid" 2>/dev/null; do
    if [ $(($(now_ms) - t0)) -ge $((limit * 1000)) ]; then
      HUNG=1
      kill -KILL "$pid" 2>/dev/null
      break
    fi
    sleep 0.05
  done
  wait "$pid" 2>/dev/null
  local rc=$?
  [ "$HUNG" = 1 ] || RC="$rc"
  ELAPSED="$(awk -v ms=$(($(now_ms) - t0)) 'BEGIN { printf "%.1f", ms / 1000 }')"
}
# CLI を背景で起こす（`bg_wait` で終わりを待つ）。結果は run_case と同じ名前の置き場
bg_start() {
  local name="$1"
  shift
  BG_NAME="$name"
  BG_T0="$(now_ms)"
  # shellcheck disable=SC2046
  env $(sandbox_env) TAKO_SOCKET="$(gui_socket)" TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token")" \
    "$TAKO_BIN" "$@" < /dev/null > "$TMP/out/$name.out" 2> "$TMP/out/$name.err" &
  BG_PID=$!
}
bg_wait() {
  local limit="$1"
  BG_HUNG=0
  while kill -0 "$BG_PID" 2>/dev/null; do
    if [ $(($(now_ms) - BG_T0)) -ge $((limit * 1000)) ]; then
      BG_HUNG=1
      kill -KILL "$BG_PID" 2>/dev/null
      break
    fi
    sleep 0.05
  done
  wait "$BG_PID" 2>/dev/null
  BG_RC=$?
  BG_ELAPSED="$(awk -v ms=$(($(now_ms) - BG_T0)) 'BEGIN { printf "%.1f", ms / 1000 }')"
}

# MCP の tools/call を背景で起こす（`mcp_wait` で終わりを待つ）。
#   mcp_start <ツール> <引数の JSON> <名前>
mcp_start() {
  printf '%s\n' \
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3026","version":"0"}}}' \
    "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" \
    > "$TMP/mcp-$3.jsonl"
  MCP_NAME="$3"
  MCP_T0="$(now_ms)"
  # shellcheck disable=SC2046
  env $(sandbox_env) TAKO_SOCKET="$(gui_socket)" TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token")" \
    "$TAKO_BIN" mcp serve < "$TMP/mcp-$3.jsonl" > "$TMP/out/$3-raw.out" 2> "$TMP/out/$3.err" &
  MCP_PID=$!
}
# 背景の MCP の終わりを LIMIT 秒まで待つ。結果: MCP_HUNG（1 = 返らず落とした）・MCP_ELAPSED・MCP_ERROR（isError）。
# 本文は $TMP/out/<名前>.out
mcp_wait() {
  local limit="$1"
  MCP_HUNG=0
  while kill -0 "$MCP_PID" 2>/dev/null; do
    if [ $(($(now_ms) - MCP_T0)) -ge $((limit * 1000)) ]; then
      MCP_HUNG=1
      kill -KILL "$MCP_PID" 2>/dev/null
      break
    fi
    sleep 0.05
  done
  wait "$MCP_PID" 2>/dev/null
  MCP_PID=""
  MCP_ELAPSED="$(awk -v ms=$(($(now_ms) - MCP_T0)) 'BEGIN { printf "%.1f", ms / 1000 }')"
  # tools/call（id 2）の本文だけを取り出す
  perl -MJSON::PP -ne '
    my $m = eval { JSON::PP->new->utf8->decode($_) } or next;
    next unless defined $m->{id} && $m->{id} == 2;
    binmode STDOUT, ":utf8";
    for my $c (@{ $m->{result}{content} || [] }) { print $c->{text}, "\n" if $c->{type} eq "text" }
    last;' "$TMP/out/$MCP_NAME-raw.out" > "$TMP/out/$MCP_NAME.out"
  MCP_ERROR="$(perl -MJSON::PP -ne '
    my $m = eval { JSON::PP->new->utf8->decode($_) } or next;
    next unless defined $m->{id} && $m->{id} == 2;
    print(($m->{result}{isError} ? "true" : "false"), "\n"); last;' "$TMP/out/$MCP_NAME-raw.out")"
}
mcp_call() {
  mcp_start "$1" "$2" "$3"
  mcp_wait "$4"
}

# JSON の欄（`a/b/0/c`）。無ければ absent・null は null・真偽は小文字
jf() {
  perl -MJSON::PP -e '
    local $/; my $t = <STDIN>;
    my $v = eval { JSON::PP->new->utf8->decode($t) };
    defined $v or do { print "absent\n"; exit };
    for my $k (grep { length } split m{/}, $ARGV[0]) {
      if (ref $v eq "HASH") { exists $v->{$k} or do { print "absent\n"; exit }; $v = $v->{$k} }
      elsif (ref $v eq "ARRAY" && $k =~ /^\d+$/) { $v = $v->[$k] }
      else { $v = undef }
      last unless defined $v;
    }
    binmode STDOUT, ":utf8";
    if (!defined $v) { print "null\n" }
    elsif (JSON::PP::is_bool($v)) { print(($v ? "true" : "false"), "\n") }
    elsif (ref $v) { print JSON::PP->new->canonical->encode($v), "\n" }
    else { print "$v\n" }' "$1"
}

# perf.log の「メインスレッド専有: dispatch:<要求> が Nms」の最大の N（無ければ 0）
perf_hold_ms() {
  local log="$TAKO_DATA_DIR/perf.log"
  [ -f "$log" ] || { echo 0; return; }
  perl -ne 'BEGIN { $m = 0 } $m = $1 if /メインスレッド専有: dispatch:'"$1"' が (\d+)ms/ && $1 > $m; END { print "$m\n" }' "$log"
}

start_app() {
  local name="$1"
  shift
  use_dirs "$name"
  local rc=0
  # shellcheck disable=SC2046
  launch_isolated_gui "$TMP/app-${name}.log" $(sandbox_env) ${@+"$@"} || rc=$?
  if [ "$rc" -ne 0 ]; then
    unmeasured "GUI を立てられない（終了コード ${rc}。tako-vd が無い / 蓋が閉じている）: 未実測"
    return 1
  fi
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$TMP/app-${name}.log" || return 1
}
stop_app() {
  kill_fakes
  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

# 返らない偽物が止まったこと（自分の pid を書いた = GUI が要求で偽物を起こした）を状態で待つ（上限 20 秒）
wait_fake_started() {
  local i f
  for i in $(seq 1 400); do
    for f in "$FAKE_DIR/pids"/*; do
      [ -f "$f" ] && return 0
    done
    sleep 0.05
  done
  return 1
}

# 要求の間に `tako list` が待たされるか（期待 = fast / blocked）。
# 返らない偽物が止まったのを確かめてから 1 回だけ叩く
list_during() {
  local label="$1" expect="$2" limit="$3"
  if ! wait_fake_started; then
    fail "$label: 20 秒待っても偽物が止まらない（GUI が偽物を起こしていない）"
    return
  fi
  run_case "list-$label" "$limit" -- list
  echo "    要求の最中の tako list: ${ELAPSED} 秒（HUNG=${HUNG}）"
  case "$expect" in
    fast)
      if [ "$HUNG" = 0 ] && awk -v e="$ELAPSED" 'BEGIN { exit !(e < 1.5) }'; then
        pass "$label: 要求の最中も tako list がすぐ返る（${ELAPSED} 秒）"
      else
        fail "$label: 要求の最中に tako list が待たされた（${ELAPSED} 秒・HUNG=${HUNG}）"
      fi
      ;;
    blocked)
      if [ "$HUNG" = 1 ] || awk -v e="$ELAPSED" 'BEGIN { exit !(e >= 2.0) }'; then
        pass "$label: tako list が要求の終わりまで待たされる（${ELAPSED} 秒・HUNG=$HUNG = GUI が止まっている）"
      else
        fail "$label: tako list がすぐ返った（${ELAPSED} 秒。修正前 / A/B なのに止まっていない）"
      fi
      ;;
  esac
}

# 偽物を落としてから要求の終わりを待つ（止まった sftp は落とされると失敗で返る）
release_after() {
  local secs="$1"
  ( sleep "$secs"; kill_fakes ) &
  RELEASER=$!
}

# <ファイル名> をプレビューへ開いて編集を始める。PANE / LOCAL_PATH / REMOTE_FILE を埋める
#   open_preview <名前> <リモートのファイル名>
open_preview() {
  local name="$1"
  REMOTE_FILE="$REMOTE_DIR/$2"
  set_flags
  reset_remote
  mcp_call tako_remote_folder "{\"action\":\"open-file\",\"host\":\"$HOST3026\",\"path\":\"$REMOTE_FILE\"}" "$name-ffile" 60
  PANE="$(jf pane < "$TMP/out/$name-ffile.out")"
  LOCAL_PATH="$(jf path < "$TMP/out/$name-ffile.out")"
  if ! [ "$PANE" -gt 0 ] 2>/dev/null; then
    fail "$name: open-file の応答にペインが無い（$(head -c 300 "$TMP/out/$name-ffile.out")）"
    return 1
  fi
  run_case "$name-edit-start" 20 -- edit start --pane "$PANE"
  check_eq "$name: 編集を始めた（終了コード）" "0" "$RC"
  echo "    プレビューのペイン ${PANE}・リモート ${REMOTE_FILE}"
}
# 1 文字打って未保存にする
dirty() {
  run_case "$1" 20 -- edit type "$2" --pane "$PANE"
  [ "$RC" = 0 ] || fail "打鍵 $2 が通らない: $(cat "$TMP/out/$1.err")"
}

# --- 1. 返らない sftp で保存の最中の tako list ---------------------------------------
hanging_saves() {
  local phase="$1" expect="$2"
  open_preview "$phase-h" hello-h.sh || return

  dirty "$phase-h-type1" "A"
  set_flags hang-sftp
  mcp_start tako_preview_save "{\"pane\":$PANE}" "$phase-mcp-save-hang"
  list_during "${phase}・返らない sftp（MCP tako_preview_save）" "$expect" 25
  kill_fakes
  mcp_wait 40
  check_eq "$phase: 返らない sftp: 偽物を落とすと MCP の保存が返る" "0" "$MCP_HUNG"
  check_eq "$phase: 返らない sftp: MCP の保存は失敗として返る（isError）" "true" "$MCP_ERROR"
  echo "    MCP の応答（${MCP_ELAPSED} 秒）: $(head -c 240 "$TMP/out/$phase-mcp-save-hang.out")"

  dirty "$phase-h-type2" "B"
  set_flags hang-sftp
  bg_start "$phase-cli-save-hang" edit save --pane "$PANE"
  list_during "${phase}・返らない sftp（CLI tako edit save）" "$expect" 25
  kill_fakes
  bg_wait 40
  check_eq "$phase: 返らない sftp: 偽物を落とすと CLI の保存が返る" "0" "$BG_HUNG"
  echo "    CLI の応答（${BG_ELAPSED} 秒・終了コード ${BG_RC}）: $(head -c 240 "$TMP/out/$phase-cli-save-hang.err")"

  dirty "$phase-h-type3" "C"
  set_flags hang-sftp
  bg_start "$phase-cli-run-hang" run "$LOCAL_PATH" --pane "$PANE"
  list_during "${phase}・返らない sftp（CLI tako run の保存前）" "$expect" 25
  kill_fakes
  bg_wait 40
  check_eq "$phase: 返らない sftp: 偽物を落とすと tako run が返る" "0" "$BG_HUNG"
  echo "    tako run の応答（${BG_ELAPSED} 秒・終了コード ${BG_RC}）: $(head -c 240 "$TMP/out/$phase-cli-run-hang.err")"
}

report_holds() {
  local phase="$1" want_hold="$2" kind ms
  for kind in PreviewSave Run; do
    ms="$(perf_hold_ms "$kind")"
    echo "    perf.log: dispatch:$kind の専有の最大 ${ms}ms"
    if [ "$want_hold" = 0 ]; then
      check_eq "$phase: perf.log に dispatch:$kind の専有が出ない" "0" "$ms"
    elif [ "$ms" -ge 2500 ]; then
      pass "$phase: perf.log に dispatch:$kind の専有（${ms}ms = UI スレッドで sftp を待った）"
    else
      fail "$phase: dispatch:$kind の専有が出ない（${ms}ms）"
    fi
  done
  grep -h "メインスレッド専有: dispatch:\(PreviewSave\|Run\)" "$TAKO_DATA_DIR/perf.log" 2>/dev/null \
    | sed 's/^/      /' | head -8
}

# --- 2. 返る sftp で保存の結果（応答の JSON と相手側の中身）を残す ----------------------
# 段の出力は <段>-r-<名前>.json（応答を正規化したもの）と <段>-r-<名前>.remote（相手側の中身）
normalize() {
  # 段ごとに違う置き場を伏せ、鍵の順を揃える
  perl -MJSON::PP -e '
    local $/; my $t = <STDIN>;
    my $tmp = $ARGV[0];
    $t =~ s/\Q$tmp\E\/[a-z-]+/<DIR>/g;
    my $v = eval { JSON::PP->new->utf8->decode($t) };
    if (defined $v) { print JSON::PP->new->utf8->canonical->pretty->encode($v) } else { print $t }' "$TMP"
}
keep_result() {
  local phase="$1" name="$2" src="$3"
  normalize < "$src" > "$TMP/out/$phase-r-$name.json"
  remote_body > "$TMP/out/$phase-r-$name.remote"
}
returning_saves() {
  local phase="$1"
  open_preview "$phase-r" hello-r.sh || return

  # 保存（save）
  dirty "$phase-r-type1" "1"
  mcp_call tako_preview_save "{\"pane\":$PANE}" "$phase-r-save" 60
  check_eq "$phase: 返る sftp: MCP の保存が通る" "false" "$MCP_ERROR"
  check_eq "$phase: 返る sftp: 応答の saved / remote.state" "true/saved" \
    "$(jf saved < "$TMP/out/$phase-r-save.out")/$(jf remote/state < "$TMP/out/$phase-r-save.out")"
  check_eq "$phase: 返る sftp: 相手側に編集が書かれた" "1$ORIGINAL" "$(remote_body)"
  keep_result "$phase" save "$TMP/out/$phase-r-save.out"

  # 競合（相手側が外で変わった）→ 断り → overwrite で通る
  printf 'changed remotely\n' > "$FAKE_DIR/remote$REMOTE_FILE"
  dirty "$phase-r-type2" "2"
  mcp_call tako_preview_save "{\"pane\":$PANE}" "$phase-r-conflict" 60
  check_eq "$phase: 競合: MCP の保存は断る（isError）" "true" "$MCP_ERROR"
  check_eq "$phase: 競合: 相手側は外で変えた中身のまま" "changed remotely" "$(remote_body)"
  keep_result "$phase" conflict "$TMP/out/$phase-r-conflict.out"
  run_case "$phase-r-conflict-status" 20 -- edit status --pane "$PANE"
  keep_result "$phase" conflict-status "$TMP/out/$phase-r-conflict-status.out"
  mcp_call tako_preview_save "{\"pane\":$PANE,\"action\":\"overwrite\"}" "$phase-r-overwrite" 60
  check_eq "$phase: overwrite: MCP の上書き保存が通る" "false" "$MCP_ERROR"
  check_eq "$phase: overwrite: 相手側に編集が書かれた" "12$ORIGINAL" "$(remote_body)"
  keep_result "$phase" overwrite "$TMP/out/$phase-r-overwrite.out"

  # CLI の save / save --force（競合ありで --force）
  dirty "$phase-r-type3" "3"
  run_case "$phase-r-cli-save" 60 -- edit save --pane "$PANE"
  check_eq "$phase: CLI の保存が通る（終了コード）" "0" "$RC"
  check_eq "$phase: CLI の保存: 相手側に編集が書かれた" "123$ORIGINAL" "$(remote_body)"
  keep_result "$phase" cli-save "$TMP/out/$phase-r-cli-save.out"
  printf 'changed again\n' > "$FAKE_DIR/remote$REMOTE_FILE"
  dirty "$phase-r-type4" "4"
  run_case "$phase-r-cli-conflict" 60 -- edit save --pane "$PANE"
  check_eq "$phase: CLI の保存: 競合は断る（終了コード 1）" "1" "$RC"
  normalize < "$TMP/out/$phase-r-cli-conflict.err" > "$TMP/out/$phase-r-cli-conflict.json"
  remote_body > "$TMP/out/$phase-r-cli-conflict.remote"
  run_case "$phase-r-cli-force" 60 -- edit save --force --pane "$PANE"
  check_eq "$phase: CLI の save --force が通る（終了コード）" "0" "$RC"
  check_eq "$phase: save --force: 相手側に編集が書かれた" "1234$ORIGINAL" "$(remote_body)"
  keep_result "$phase" cli-force "$TMP/out/$phase-r-cli-force.out"

  # 失敗（put を断る）→ 失敗の文・退避
  set_flags fail-put
  dirty "$phase-r-type5" "5"
  mcp_call tako_preview_save "{\"pane\":$PANE}" "$phase-r-fail" 60
  check_eq "$phase: 失敗: MCP の保存は失敗として返る（isError）" "true" "$MCP_ERROR"
  check_eq "$phase: 失敗: 相手側は前の中身のまま" "1234$ORIGINAL" "$(remote_body)"
  keep_result "$phase" fail "$TMP/out/$phase-r-fail.out"
  run_case "$phase-r-fail-status" 20 -- edit status --pane "$PANE"
  keep_result "$phase" fail-status "$TMP/out/$phase-r-fail-status.out"
  set_flags

  # 実行の前の保存（返る sftp）
  dirty "$phase-r-type6" "6"
  run_case "$phase-r-run" 60 -- run "$LOCAL_PATH" --pane "$PANE"
  check_eq "$phase: tako run の保存前が通る（終了コード）" "0" "$RC"
  check_eq "$phase: tako run: 相手側に編集が書かれた" "123456$ORIGINAL" "$(remote_body)"
  check_eq "$phase: tako run: saved_panes に保存したペイン" "[$PANE]" "$(jf saved_panes < "$TMP/out/$phase-r-run.out")"
}

# --- 3. 境界 ---------------------------------------------------------------------------
boundary_overlap() {
  local phase="$1"
  open_preview "$phase-o" hello-o.sh || return
  # 遅い put（3 秒）の最中に次の保存を重ねる: MCP の保存 A（本文 X…）の最中に打鍵して MCP の保存 B（本文 XY…）
  dirty "$phase-o-type1" "X"
  set_flags slow-put=3
  mcp_start tako_preview_save "{\"pane\":$PANE}" "$phase-o-save-a"
  local pid_a="$MCP_PID" name_a="$MCP_NAME" t0_a="$MCP_T0"
  sleep 1
  dirty "$phase-o-type2" "Y"
  mcp_start tako_preview_save "{\"pane\":$PANE}" "$phase-o-save-b"
  local pid_b="$MCP_PID" name_b="$MCP_NAME" t0_b="$MCP_T0"
  MCP_PID="$pid_a" MCP_NAME="$name_a" MCP_T0="$t0_a"
  mcp_wait 40
  check_eq "$phase: 重なった保存: A が返る" "0/false" "$MCP_HUNG/$MCP_ERROR"
  MCP_PID="$pid_b" MCP_NAME="$name_b" MCP_T0="$t0_b"
  mcp_wait 40
  check_eq "$phase: 重なった保存: B が返る" "0/false" "$MCP_HUNG/$MCP_ERROR"
  check_eq "$phase: 重なった保存: 相手側は新しい本文（XY…）で終わる" "XY$ORIGINAL" "$(remote_body)"
  echo "    相手側へ書いた順（put.log）:"
  sed 's/^/      /' "$FAKE_DIR/put.log"
  check_eq "$phase: 重なった保存: 最後に書いたのは新しい本文" "XY#!/bin/sh\\necho hello-3026\\n" "$(tail -n 1 "$FAKE_DIR/put.log")"

  # 自動保存（GUI の背景の押し出し = ⌘S と同じ口）と MCP の保存を重ねる: MCP の保存 C の最中に打鍵して自動保存を走らせる
  run_case "$phase-o-autosave" 20 -- edit autosave true --pane "$PANE"
  dirty "$phase-o-type3" "Z"
  set_flags slow-put=3
  mcp_start tako_preview_save "{\"pane\":$PANE}" "$phase-o-save-c"
  sleep 1
  dirty "$phase-o-type4" "W"
  mcp_wait 40
  check_eq "$phase: 自動保存と重なった保存: C が返る" "0/false" "$MCP_HUNG/$MCP_ERROR"
  # 自動保存（500ms）とその押し出し（3 秒）が終わるまで待つ: 相手側が最新の本文になれば終わり
  local i
  for i in $(seq 1 200); do
    [ "$(remote_body)" = "XYZW$ORIGINAL" ] && break
    sleep 0.1
  done
  check_eq "$phase: 自動保存と重なった保存: 相手側は最新の本文（XYZW…）で終わる" "XYZW$ORIGINAL" "$(remote_body)"
  sleep 4
  check_eq "$phase: 自動保存と重なった保存: 後から古い本文が書き戻されない" "XYZW$ORIGINAL" "$(remote_body)"
  echo "    相手側へ書いた順（put.log）:"
  sed 's/^/      /' "$FAKE_DIR/put.log"
  run_case "$phase-o-autosave-off" 20 -- edit autosave false --pane "$PANE"
  set_flags
}

boundary_close() {
  local phase="$1"
  # 転送の最中にプレビューを閉じる（成功で終わる転送）
  open_preview "$phase-c1" hello-c1.sh || return
  dirty "$phase-c1-type" "Q"
  set_flags slow-put=3
  mcp_start tako_preview_save "{\"pane\":$PANE}" "$phase-c1-save"
  sleep 1
  run_case "$phase-c1-close" 20 -- close --pane "$PANE"
  check_eq "$phase: 転送中の close が通る（終了コード）" "0" "$RC"
  mcp_wait 40
  check_eq "$phase: 転送中の close（成功）: 保存がハングせず返る" "0" "$MCP_HUNG"
  echo "    応答（${MCP_ELAPSED} 秒・isError=${MCP_ERROR}）: $(head -c 400 "$TMP/out/$phase-c1-save.out")"
  check_eq "$phase: 転送中の close（成功）: 相手側に書かれた" "Q$ORIGINAL" "$(remote_body)"
  check_eq "$phase: 転送中の close（成功）: 応答に理由（pane_closed）" "true" "$(jf pane_closed < "$TMP/out/$phase-c1-save.out")"

  # 転送の最中にプレビューを閉じる（失敗で終わる転送 = 返らない sftp を落とす）
  open_preview "$phase-c2" hello-c2.sh || return
  dirty "$phase-c2-type" "R"
  set_flags hang-sftp
  mcp_start tako_preview_save "{\"pane\":$PANE}" "$phase-c2-save"
  wait_fake_started || fail "$phase: 転送中の close（失敗）: 偽物が止まらない"
  run_case "$phase-c2-close" 20 -- close --pane "$PANE"
  check_eq "$phase: 転送中の close（失敗）: close が通る（終了コード）" "0" "$RC"
  kill_fakes
  mcp_wait 40
  check_eq "$phase: 転送中の close（失敗）: 保存がハングせず返る" "0" "$MCP_HUNG"
  check_eq "$phase: 転送中の close（失敗）: 失敗として返る（isError）" "true" "$MCP_ERROR"
  echo "    応答（${MCP_ELAPSED} 秒）: $(head -c 400 "$TMP/out/$phase-c2-save.out")"
  if grep -q "閉じられた" "$TMP/out/$phase-c2-save.out"; then
    pass "$phase: 転送中の close（失敗）: 理由（プレビューが閉じられた）を言う"
  else
    fail "$phase: 転送中の close（失敗）: 理由が無い"
  fi
  run_case "$phase-c-list" 20 -- list
  check_eq "$phase: 転送中の close の後も GUI が答える（tako list）" "0" "$RC"
  if grep -q "panicked" "$TMP/app-${phase}.log"; then
    fail "$phase: GUI のログに panic がある"
    grep -n "panicked" "$TMP/app-${phase}.log" | head -3 | sed 's/^/      /'
  else
    pass "$phase: GUI のログに panic が無い"
  fi
}

copy_out() {
  [ -n "$OUT_DIR" ] || return 0
  mkdir -p "$OUT_DIR"
  command cp -f "$TMP"/out/*-r-*.json "$TMP"/out/*-r-*.remote "$OUT_DIR"/ 2>/dev/null
  [ -f "$TAKO_DATA_DIR/perf.log" ] && command cp -f "$TAKO_DATA_DIR/perf.log" "$OUT_DIR/perf-$1.log"
  return 0
}

phase_gui() {
  local expect=fast hold=0
  if [ -n "$PRE_FIX" ]; then
    echo "== gui: 修正前のバイナリ（PRE_FIX=1）"
    expect=blocked
    hold=1
  else
    echo "== gui: 修正後"
  fi
  set_flags
  start_app gui || return
  open_folder gui
  hanging_saves gui "$expect"
  report_holds gui "$hold"
  returning_saves gui
  if [ -z "$PRE_FIX" ]; then
    boundary_overlap gui
    boundary_close gui
  fi
  copy_out gui
  stop_app
}

phase_legacy() {
  echo "== legacy: TAKO_3026_LEGACY=1（修正前の同期の形）"
  set_flags
  start_app legacy TAKO_3026_LEGACY=1 || return
  open_folder legacy
  hanging_saves legacy blocked
  report_holds legacy 1
  returning_saves legacy
  copy_out legacy
  stop_app
}

compare_results() {
  local f name
  for f in "$TMP"/out/gui-r-*.json "$TMP"/out/gui-r-*.remote; do
    [ -f "$f" ] || continue
    name="${f##*/gui-}"
    if [ ! -f "$TMP/out/legacy-$name" ]; then
      unmeasured "結果の突き合わせ: legacy の $name が無い"
    elif cmp -s "$f" "$TMP/out/legacy-$name"; then
      pass "結果の突き合わせ: $name が修正後と A/B（同期の形）でバイト一致"
    else
      fail "結果の突き合わせ: $name が修正後と A/B で違う"
      diff "$f" "$TMP/out/legacy-$name" | head -12 | sed 's/^/      /'
    fi
  done
}

if want gui; then phase_gui; fi
if [ -z "$PRE_FIX" ] && want legacy; then phase_legacy; fi
if [ -z "$PRE_FIX" ] && [ -z "$ONLY" ]; then compare_results; fi

echo
echo "結果: PASS ${PASS} / FAIL ${FAIL} / 未実測 ${UNMEASURED}"
[ "$FAIL" -eq 0 ] || exit 1
[ "$UNMEASURED" -eq 0 ] || exit 2
tako_exit 0
