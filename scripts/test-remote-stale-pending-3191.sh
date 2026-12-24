#!/usr/bin/env bash
# test-remote-stale-pending-3191.sh — #3191: SSH 先のファイルの古い退避が、接続の復帰の後に新しい中身を
# 上書きしないことの、GUI からの実経路テスト
#
# 偽の ssh / sftp（どこへも繋がない。sftp は砂場の中の小さな「リモート」を読み書きする）を置いた隔離 GUI で、
# Issue #3191 の 3 つの形を CLI / MCP から起こし、2 秒ごとの見張り（`drive_remote_recovery`）が接続の復帰を
# 見つけて送り直すまで待って、偽の SSH 先の中身・`tako remote-folder pending`・プレビューの状態を見る:
#   A. 切断中に保存 → tako を起動し直し → 戻った後に保存し直す
#   B. 競合を「上書き保存」で抜けて編集を続ける
#   C. 競合で開き直し、相手の版を採る
#   D. 切断中に 1 回だけ保存した中身は、復帰で自動的に送られる（#1040 の動きのまま）
# fixed の段は A / B / C とも新しい中身が残り、legacy の段（`TAKO_3191_LEGACY=1`）は 3 つとも古い中身へ戻る。
#
# **本物の ssh 先・本物の `~/.ssh`・本番の tako に触らない**: HOME / data / discovery は mktemp 配下。落とすのは
# 自分で起こした pid だけ。窓は常設の仮想ディスプレイ（tako-vd）へ出る。**蓋が閉じている間は何も起こさずに
# 終了コード 2（未実測）で終わる**（眠っている画面を起こさない = #3145）。
#
# 選んで回す: ONLY=fixed|legacy（既定は両方）。CI には登録しない（GUI が要る）。GUI の要らない所の担保は
# `crates/tako-control/tests/issue3191_stale_pending.rs`（同じ 3 つの形 + 端の場合）と番犬
# `issue3191_pending_settle_watchdog.rs`。
#
# 使い方: bash scripts/test-remote-stale-pending-3191.sh
set -uo pipefail
# 人が読む出力は表示言語に従う（#2365）。判定は日本語の字面なので日本語表示へ固定する
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  CLAUDE_CODE_PLUGIN_DIRS TAKO_CLI TAKO_3191_LEGACY TAKO_3026_LEGACY TAKO_IPC_TIMEOUT_SECS TAKO_PERF_LOG \
  CLAUDE_CONFIG_DIR TAKO_TMUX_BIN TAKO_TMUX_SOCKET TAKO_966_LEGACY TAKO_OFFLOAD
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ONLY="${ONLY:-}"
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

# パイプで `grep -q` へ渡さない（pipefail の下では、先に抜けた grep のせいで ioreg が SIGPIPE で落ち、当たりが外れになる）
LID="$(ioreg -r -k AppleClamshellState -d 4 2>/dev/null || true)"
case "$LID" in
  *'"AppleClamshellState" = Yes'*)
    echo "未実測: 蓋が閉じているので検証用 GUI を立てない（開いてから回し直す）" >&2
    exit 2
    ;;
esac

TMP="$(mktemp -d /tmp/tako-3191-XXXXXX)"
APP_PID=""
FAKE_DIR="$TMP/fake"
FAKE_HOST="fakehost3191"
REMOTE_DIR="/home/testuser"

cleanup() {
  stop_isolated_gui "$APP_PID"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "SSH 先の古い退避が新しい中身を上書きしないかの実経路テスト（#3191）"

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
# 検証の間だけ画面を眠らせない（`-u` = 利用者が触った扱い、は使わない。眠っている画面を起こす）
caffeinate -d -w $$ >/dev/null 2>&1 &

# --- 偽の ssh / sftp / ログインシェル ------------------------------------------------
HOME_DIR="$TMP/home"
mkdir -p "$HOME_DIR" "$TMP/stubs" "$FAKE_DIR/remote$REMOTE_DIR" "$TMP/out"
# 偽の ssh。`net-down` があれば届かない。ControlMaster は ControlPath の場所に印を置くだけ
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
if [ -e "$FAKE_DIR/net-down" ]; then
  echo "ssh: connect to host fakehost port 22: Network is unreachable" >&2
  exit 255
fi
if [ "$op" = check ]; then [ -n "$cp" ] && [ -e "$cp" ] && exit 0; exit 255; fi
if [ "$master" = 1 ]; then [ -n "$cp" ] && : > "$cp"; exit 0; fi
echo "fake ssh (#3191): $*"
exit 255
SH
# 偽の sftp（バッチを stdin から読み、`$FAKE_DIR/remote` を相手のファイルシステムとして読み書きする）。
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
if (mark('net-down')) { print STDERR "Connection closed\n"; exit 255 }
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
    copy($loc, "$root$r") or $ok = 0;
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


# 砂場の env で CLI を起こす。出力は $TMP/out/<名前>.out|.err・終了コードは RC
#   cli <名前> <引数…>
cli() {
  local name="$1"
  shift
  RC=0
  # shellcheck disable=SC2046
  env $(sandbox_env) TAKO_SOCKET="$(gui_socket)" TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token")" \
    "$TAKO_BIN" "$@" < /dev/null > "$TMP/out/$name.out" 2> "$TMP/out/$name.err" || RC=$?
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


start_app() {
  local name="$1" rc=0
  shift
  use_dirs "$name"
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
  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

# --- 手順の部品 ------------------------------------------------------------------------
remote_path() { echo "$REMOTE_DIR/$1.txt"; }
set_remote() { printf '%s\n' "$2" > "$FAKE_DIR/remote$(remote_path "$1")"; }
remote_body() { cat "$FAKE_DIR/remote$(remote_path "$1")"; }
net_down() { : > "$FAKE_DIR/net-down"; }
net_up() { rm -f "${FAKE_DIR:?}/net-down"; }

# リモートフォルダをツリーへ開く（復帰の見張りはツリーに出ているホストだけを見る）
open_folder() {
  cli "$1-folder" remote-folder open "$FAKE_HOST" "$REMOTE_DIR" --no-terminal
  check_eq "$1: リモートフォルダを開いた（終了コード）" "0" "$RC"
}
# <ファイル> をプレビューへ開いて編集を始める。PANE を埋める
open_edit() {
  local phase="$1" file="$2"
  cli "$phase-$file-open" remote-folder open-file "$FAKE_HOST" "$(remote_path "$file")"
  PANE="$(jf pane < "$TMP/out/$phase-$file-open.out")"
  if ! [ "$PANE" -gt 0 ] 2>/dev/null; then
    fail "$phase: $file を開けない（$(head -c 300 "$TMP/out/$phase-$file-open.err")）"
    return 1
  fi
  cli "$phase-$file-edit" edit start --pane "$PANE"
  check_eq "$phase: $file の編集を始めた（終了コード）" "0" "$RC"
}
# 本文の先頭へ <字> を打って保存する。期待の終了コードを確かめる
#   type_save <段> <名前> <字> <期待> [--force]
type_save() {
  local phase="$1" name="$2" text="$3" expect="$4"
  shift 4
  if [ -n "$text" ]; then
    cli "$phase-$name-type" edit type "$text" --pane "$PANE"
    [ "$RC" = 0 ] || fail "$phase: 打鍵 $text が通らない: $(cat "$TMP/out/$phase-$name-type.err")"
  fi
  cli "$phase-$name-save" edit save ${@+"$@"} --pane "$PANE"
  check_eq "$phase: 保存（${name}）の終了コード" "$expect" "$RC"
}
# <ファイル> の退避を「種別:自動で送るか」で言う（無ければ none）
pending_of() {
  cli "pending" remote-folder pending
  perl -MJSON::PP -e '
    local $/; my $v = eval { JSON::PP->new->utf8->decode(scalar <STDIN>) } or do { print "absent\n"; exit };
    for my $p (@{ $v->{pending} || [] }) {
      next unless $p->{path} eq $ARGV[0];
      print "$p->{kind}:", ($p->{auto_resend} ? "auto" : "hand"), "\n"; exit;
    }
    print "none\n"' "$(remote_path "$1")" < "$TMP/out/pending.out"
}
# プレビューの SSH 先の状態（`remote.state` / `remote.pending_write`）
preview_state() {
  cli "status" edit status --pane "$1"
  echo "$(jf remote/state < "$TMP/out/status.out")/$(jf remote/pending_write < "$TMP/out/status.out")"
}

log_count() { grep -c "$1" "$TAKO_DATA_DIR/persist.log" 2>/dev/null || true; }
# persist.log に <文> の行が <前の数> より増えるまで状態で待つ（上限 60 秒）
wait_log() {
  local text="$1" before="${2:-0}" i now
  for i in $(seq 1 600); do
    now="$(log_count "$text")"
    [ "${now:-0}" -gt "${before:-0}" ] && return 0
    sleep 0.1
  done
  return 1
}
# 回線を切り、見張りが切断を見つけて繋ぎ直しに失敗するのを待つ
drop_and_notice() {
  local before
  before="$(log_count "リモートフォルダの自動復帰に失敗: $FAKE_HOST")"
  net_down
  wait_log "リモートフォルダの自動復帰に失敗: $FAKE_HOST" "$before" \
    || fail "$1: 60 秒待っても見張りが切断を見つけない"
}
# 回線を戻し、見張りが接続の復帰と送り直しを終えるのを待つ
recover() {
  local before
  before="$(log_count "リモートフォルダを自動復帰: $FAKE_HOST")"
  net_up
  wait_log "リモートフォルダを自動復帰: $FAKE_HOST" "$before" || fail "$1: 60 秒待っても自動復帰しない"
  grep "リモートフォルダを自動復帰: $FAKE_HOST" "$TAKO_DATA_DIR/persist.log" | tail -n 1 | sed 's/^/      /'
}

# --- 段 --------------------------------------------------------------------------------
#   phase <段> <A の期待> <B の期待> <C の期待> [env…]
phase() {
  local phase="$1" want_a="$2" want_b="$3" want_c="$4" f
  shift 4
  net_up
  for f in a b c d; do set_remote "$f" v0; done

  echo "== ${phase}: 1 回目の起動（B・C の競合と、A の切断中の保存）"
  start_app "$phase" ${@+"$@"} || return
  open_folder "$phase"

  # B: 競合 → 上書き保存 → 編集を続けて保存
  open_edit "$phase" b || return
  set_remote b other
  type_save "$phase" b1 1 1
  check_eq "$phase: B: 競合の間、SSH 先は相手の版のまま" "other" "$(remote_body b)"
  type_save "$phase" b-force "" 0 --force
  type_save "$phase" b2 2 0
  check_eq "$phase: B: 上書きの後の編集が載った" "12v0" "$(remote_body b)"

  # C: 競合 → 開き直して相手の版を採る
  open_edit "$phase" c || return
  set_remote c other
  type_save "$phase" c1 1 1
  open_edit "$phase" c || return

  # A: 切断中に保存（退避される）。戻る前に tako を終える
  open_edit "$phase" a || return
  net_down
  type_save "$phase" a1 1 1
  echo "    退避: a=$(pending_of a) b=$(pending_of b) c=$(pending_of c)"
  stop_app
  net_up

  echo "== ${phase}: 2 回目の起動（A の保存し直しと、切断からの復帰）"
  start_app "$phase" ${@+"$@"} || return
  open_folder "$phase"
  open_edit "$phase" a || return
  type_save "$phase" a2 2 0
  check_eq "$phase: A: 保存し直した中身が載った" "2v0" "$(remote_body a)"
  local pane_a="$PANE"
  if [ "$phase" = fixed ]; then
    check_eq "$phase: A: 保存し直した後のプレビューの状態" "saved/false" "$(preview_state "$pane_a")"
    check_eq "$phase: A: 保存し直した後の退避" "none" "$(pending_of a)"
  fi
  # D: 切断中に 1 回だけ保存する
  open_edit "$phase" d || return
  drop_and_notice "$phase"
  type_save "$phase" d1 1 1
  recover "$phase"

  echo "    SSH 先: a=$(remote_body a) b=$(remote_body b) c=$(remote_body c) d=$(remote_body d)"
  check_eq "$phase: A: 復帰の後の SSH 先" "$want_a" "$(remote_body a)"
  check_eq "$phase: B: 復帰の後の SSH 先" "$want_b" "$(remote_body b)"
  check_eq "$phase: C: 復帰の後の SSH 先" "$want_c" "$(remote_body c)"
  check_eq "$phase: D: 切断中の 1 回の保存は復帰で送られる" "1v0" "$(remote_body d)"
  if [ "$phase" = fixed ]; then
    check_eq "$phase: 復帰の後の退避（a b c d）" "none none conflict:hand none" \
      "$(pending_of a) $(pending_of b) $(pending_of c) $(pending_of d)"
    check_eq "$phase: D: 復帰の後のプレビューの状態" "saved/false" "$(preview_state "$PANE")"
    open_edit "$phase" c || return
    check_eq "$phase: C: 開き直しても送れていない保存があると分かる" "pending/true" "$(preview_state "$PANE")"
  fi
  if grep -q "panicked" "$TMP/app-${phase}.log"; then
    fail "$phase: GUI のログに panic がある"
  else
    pass "$phase: GUI のログに panic が無い"
  fi
  stop_app
}

if want fixed; then phase fixed 2v0 12v0 other; fi
if want legacy; then phase legacy 1v0 1v0 1v0 TAKO_3191_LEGACY=1; fi

echo
echo "結果: PASS ${PASS} / FAIL ${FAIL} / 未実測 ${UNMEASURED}"
[ "$FAIL" -eq 0 ] || exit 1
[ "$UNMEASURED" -eq 0 ] || exit 2
tako_exit 0
