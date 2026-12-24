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
#   E. 切断中に保存した間に SSH 先が変わっていたら、送らずに競合として残す
#   F. 書き込み権限の無いファイル（読み取り専用）
# fixed の段は A / B / C とも新しい中身が残り、legacy の段（`TAKO_3191_LEGACY=1`）は 3 つとも古い中身へ戻る。
#
# **本物の ssh 先・本物の `~/.ssh`・本番の tako に触らない**: HOME / data / discovery は mktemp 配下。落とすのは
# 自分で起こした pid だけ。窓は常設の仮想ディスプレイ（tako-vd）へ出る。**tako-vd が眠っている・無いなら何も
# 起こさずに終了コード 2（未実測）で終わる**（眠っている画面を起こさない = #3145）。判定は共通の
# `virtual-display.sh status`（読むだけ）で、蓋の開閉では決めない（蓋を閉じて外付けの画面を使っていれば描ける）。
#
# 選んで回す: ONLY=fixed|legacy（既定は両方）。画面の見た目も確かめる: SHOT_DIR=<dir>（窓だけを撮って文字を読む。
# 画面収録の権限が要る。渡さなければ CLI で読める状態だけを見る）。CI には登録しない（GUI が要る）。GUI の要らない所の担保は
# `crates/tako-control/tests/issue3191_stale_pending.rs`（同じ 3 つの形 + 端の場合）と番犬
# `issue3191_pending_settle_watchdog.rs`。プレビューの見出しの表示（#3200）は SHOT_DIR を渡した回だけが見る
# （コードの側は番犬 `issue3200_remote_save_header_watchdog.rs`）。
#
# 使い方: [SHOT_DIR=<dir>] bash scripts/test-remote-stale-pending-3191.sh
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

# tako-vd へ窓を出せるか（読むだけ）。起動の補助（`launch_isolated_gui`）は眠っている面を起こすので、
# **起動の直前に毎回**ここで確かめ、眠っていれば起動まで進まない
VD_STATUS=""
vd_usable() {
  local rc=0
  VD_STATUS="$(bash "$REPO_ROOT/scripts/lib/virtual-display.sh" status 2>&1)" || rc=$?
  VD_STATUS="${VD_STATUS%%$'\n'*}"
  return "$rc"
}
if ! vd_usable; then
  echo "未実測: 検証用 GUI を立てない（${VD_STATUS}）" >&2
  exit 2
fi

# 面の uuid の記録の置き場。GUI の HOME は砂場なので渡さないと読めず、OS が面の名前を返さない瞬間に起動を断る（#1697）
VD_RECORD_DIR="${TAKO_VD_RECORD_DIR:-$HOME/Library/Caches/tako/virtual-display}"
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
# 見出しの帯の文が読める幅（座標は tako-vd の中。中央へ置く）
ISOLATED_GUI_BOUNDS=${ISOLATED_GUI_BOUNDS:-2400,1200}
SIDEBAR_W=560
# タブの帯とステータスバーの高さ（`list` の矩形はその間を 0〜1 で表す。見出しを切り抜くときに使う）
TAB_BAR_H=44
STATUS_BAR_H=32
SHOT_DIR="${SHOT_DIR:-}"
if [ -n "$SHOT_DIR" ]; then
  mkdir -p "$SHOT_DIR" "$TMP/bin"
  for tool in winbounds ocr-frames; do
    swiftc -O -o "$TMP/bin/$tool" "$REPO_ROOT/scripts/promo/$tool.swift" || exit 1
  done
fi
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
  # f.txt は書き込み権限の無いファイル（読み取り専用の表示を見る）
  my $mode = $dir ? 'drwxr-xr-x' : $name eq 'f.txt' ? '-r--r--r--' : '-rw-r--r--';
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
    copy("$root$r", $loc) or do { print STDERR "File \"$r\" not found.\n"; $ok = 0 };
  } elsif ($cmd eq 'put') {
    my ($loc, $r) = @a;
    # `put-hold` がある間は書かずに待つ（送っている途中の表示を見る。上限 20 秒）
    for (1 .. 200) { last unless mark('put-hold'); select(undef, undef, undef, 0.1) }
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
  echo "HOME=$HOME_DIR" "SHELL=$TMP/stubs/isosh" "TAKO_ISOLATED=1" "PATH=$SANDBOX_PATH" "FAKE_DIR=$FAKE_DIR" \
    "TAKO_VD_RECORD_DIR=$VD_RECORD_DIR"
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
  if ! vd_usable; then
    unmeasured "GUI を立てない（${VD_STATUS}）"
    return 1
  fi
  # shellcheck disable=SC2046
  launch_isolated_gui "$TMP/app-${name}.log" $(sandbox_env) ${@+"$@"} || rc=$?
  if [ "$rc" -ne 0 ]; then
    unmeasured "GUI を立てられない（終了コード ${rc}）"
    return 1
  fi
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$TMP/app-${name}.log" || return 1
  if grep -q "ディスプレイ指定 ${ISOLATED_GUI_DISPLAY}: .* で解決" "$TMP/app-${name}.log" "$TAKO_DATA_DIR/persist.log" 2>/dev/null; then
    pass "$name: 窓は ${ISOLATED_GUI_DISPLAY} に出ている"
  else
    fail "$name: 窓が ${ISOLATED_GUI_DISPLAY} に出たと確かめられない"
    return 1
  fi
  cli "$name-sidebar" panel --sidebar-width "$SIDEBAR_W"
  # 初回起動の案内はペインの上を占めるので閉じる（矩形から見出しの位置を出せるようにする）
  cli "$name-welcome" welcome hide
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
# 送っている途中の見出しを見ながら保存する（偽の sftp の put を待たせておき、読めたら進める）
type_save_held() {
  local phase="$1" name="$2" text="$3" expect="$4" saver
  : > "$FAKE_DIR/put-hold"
  cli "$phase-$name-type" edit type "$text" --pane "$PANE"
  ( cli "$phase-$name-save" edit save --pane "$PANE"; exit "$RC" ) &
  saver=$!
  check_screen "$phase: 送っている途中だと出る" "$phase-2-uploading" "$PANE" "リモートへ保存しています" 1
  rm -f "${FAKE_DIR:?}/put-hold"
  RC=0
  wait "$saver" || RC=$?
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
# `list` のペイン <番号> の欄（`preview/remote` / `rect`）を JSON で出す（無ければ null）
pane_json() {
  cli list list
  perl -MJSON::PP -e '
    local $/; my $v = eval { JSON::PP->new->utf8->decode(scalar <STDIN>) };
    my ($id, @path) = ($ARGV[0], split m{/}, $ARGV[1]);
    sub find {
      my $n = shift;
      if (ref $n eq "HASH") {
        return $n if exists $n->{rect} && defined $n->{id} && $n->{id} eq $id;
        for my $k (sort keys %$n) { my $r = find($n->{$k}); return $r if $r }
      } elsif (ref $n eq "ARRAY") {
        for my $c (@$n) { my $r = find($c); return $r if $r }
      }
      return undef;
    }
    my $n = find($v);
    for my $k (@path) { $n = ref $n eq "HASH" ? $n->{$k} : undef }
    print JSON::PP->new->utf8->canonical->allow_nonref->encode($n), "\n"' "$1" "$2" < "$TMP/out/list.out"
}
# プレビューの SSH 先の状態（`state` / `pending_write`）。`kind` は続けて $TMP/out/status.out から読む
preview_state() {
  pane_json "$1" preview/remote > "$TMP/out/status.out"
  echo "$(jf state < "$TMP/out/status.out")/$(jf pending_write < "$TMP/out/status.out")"
}
# プレビューは 1 つのタブで 1 枚を使い回すので、並べて見るものは別のタブへ退けておき、後で <相手> の下へ戻す
park_pane() {
  cli park tab move-pane --new --pane "$1"
  [ "$RC" = 0 ] || fail "ペイン $1 を別のタブへ移せない: $(cat "$TMP/out/park.err")"
}
#   place_pane <ペイン> <相手> <--down|--right>
place_pane() {
  cli place tab move-pane --target "$2" "$3" --pane "$1"
  [ "$RC" = 0 ] || fail "ペイン $1 を戻せない: $(cat "$TMP/out/place.err")"
}

# 窓だけを撮って、切り抜いた所の文字を空白なしの 1 行で出す（他のアプリの窓は写らない。前面へも出さない）。
# 窓の全体を渡すと文字が 1 つも読めないので、サイドバーかペインの見出しのまわりだけを切り抜く
#   screen_text <png> <side|ペイン番号>
screen_text() {
  local png="$1" area="$2" wid _x _y w h px rect crop
  read -r wid _x _y w h < <("$TMP/bin/winbounds" "$APP_PID") || return 1
  screencapture -x -o -l"$wid" "$png" 2>/dev/null || return 1
  px="$(sips -g pixelWidth "$png" | awk '/pixelWidth/ {print $2}')"
  if [ "$area" = side ]; then rect=null; else rect="$(pane_json "$area" rect)"; fi
  # 切り抜きの「高さ 幅 上 左」（画素）。sips は 0 を「中央」と読むので 1 から始める
  crop="$(RECT="$rect" perl -MJSON::PP -e '
    my ($px, $w, $h, $side, $top, $bottom) = @ARGV;
    my $k = $px / $w;
    my @c = ($h, $side, 0, 0);
    if ($ENV{RECT} ne "null") {
      my $r = JSON::PP->new->decode($ENV{RECT});
      my ($cw, $ch) = ($w - $side, $h - $top - $bottom);
      my $ph = $r->{height} * $ch;
      @c = ($ph < 130 ? $ph : 130, $r->{width} * $cw, $top + $r->{y} * $ch, $side + $r->{x} * $cw);
    }
    print join(" ", map { my $v = int($_ * $k); $v < 1 ? 1 : $v } @c)' \
    "$px" "$w" "$h" "$SIDEBAR_W" "$TAB_BAR_H" "$STATUS_BAR_H")" || return 1
  # shellcheck disable=SC2086
  set -- $crop
  sips -c "$1" "$2" --cropOffset "$3" "$4" "$png" --out "$TMP/out/crop.png" >/dev/null 2>&1 || return 1
  "$TMP/bin/ocr-frames" "$TMP/out/crop.png" 2>/dev/null | cut -f 2- | tr -d ' \n'
}
# 画面の <所> に <文> が出ている（1）/ 出ていない（0）。撮るのは SHOT_DIR を渡したときだけ。描き終わりは文字で待つ
#   check_screen <見出し> <撮った絵の名前> <side|ペイン番号> <文> <1|0>
check_screen() {
  local label="$1" png="$SHOT_DIR/$2.png" area="$3" text="$4" want="$5" seen="" n=0 i
  [ -n "$SHOT_DIR" ] || return 0
  for i in 1 2 3 4 5 6; do
    seen="$(screen_text "$png" "$area")" || { unmeasured "${label}（窓を撮れない）"; return 0; }
    # 何も読めない絵で「出ていない」を合格にしない
    [ -n "$seen" ] || { sleep 0.5; continue; }
    case "$seen" in (*"$text"*) n=1 ;; (*) n=0 ;; esac
    [ "$n" = "$want" ] && { pass "${label}（画面の「${text}」= ${n}）"; return 0; }
    sleep 0.5
  done
  fail "${label}（画面の「${text}」: 期待 ${want} / 実際 ${n}。読めた文字: $(printf '%s' "$seen" | cut -c 1-900)）"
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
  for f in a b c d e f; do set_remote "$f" v0; done

  echo "== ${phase}: 1 回目の起動（B・C の競合と、A の切断中の保存）"
  start_app "$phase" ${@+"$@"} || return

  # ローカルのファイルの見出しは今までどおり（SSH 先の状態は出ない。出ていれば「リモート」の字が混ざる）
  printf 'local\n' > "$HOME_DIR/local.txt"
  cli list list
  cli "$phase-local-open" open "$HOME_DIR/local.txt" --pane "$(jf tabs/0/panes/0/id < "$TMP/out/list.out")"
  PANE="$(jf pane < "$TMP/out/$phase-local-open.out")"
  cli "$phase-local-edit" edit start --pane "$PANE"
  check_eq "$phase: ローカルのファイルの編集を始めた（終了コード）" "0" "$RC"
  cli "$phase-local-autosave" edit autosave false --pane "$PANE"
  type_save "$phase" local 1 0
  check_screen "$phase: ローカル: 保存しましたと出る" "$phase-1-local" "$PANE" "保存しました" 1
  check_screen "$phase: ローカル: SSH 先の状態は出ない" "$phase-1-local" "$PANE" "リモート" 0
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
  check_eq "$phase: C: 競合で断られた後のプレビューの状態" "failed/true" "$(preview_state "$PANE")"
  check_eq "$phase: C: 断られた理由" "conflict" "$(jf kind < "$TMP/out/status.out")"
  check_screen "$phase: C: 競合と、書き戻していないことが帯に出る" "$phase-1-c-conflict" "$PANE" "書き戻していません" 1
  check_screen "$phase: C: 見出しに送れていないと出る" "$phase-1-c-conflict" "$PANE" "リモートへ送れていません" 1
  # 競合が解けないままもう一度保存しても、手元の写しへ書けただけを「保存しました」と言わない（#3200）
  type_save "$phase" c1-again "" 1
  check_eq "$phase: C: もう一度保存しても SSH 先は相手の版のまま" "other" "$(remote_body c)"
  check_screen "$phase: C: もう一度保存しても送れていないと出たまま" "$phase-1-c-again" "$PANE" "リモートへ送れていません" 1
  check_screen "$phase: C: もう一度保存しても保存しましたとは出ない" "$phase-1-c-again" "$PANE" "保存しました" 0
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
  type_save_held "$phase" a2 2 0
  check_eq "$phase: A: 保存し直した中身が載った" "2v0" "$(remote_body a)"
  local pane_a="$PANE"
  if [ "$phase" = fixed ]; then
    check_eq "$phase: A: 保存し直した後のプレビューの状態" "saved/false" "$(preview_state "$pane_a")"
    check_eq "$phase: A: 保存し直した後の退避" "none" "$(pending_of a)"
  fi
  check_screen "$phase: A: 保存し直したら、保存できたと出る" "$phase-2-saved" "$pane_a" "リモートへ保存しました" 1
  # C: 前の起動で採った相手の版を開いておく（復帰の後の表示を見る）
  open_edit "$phase" c || return
  local pane_c="$PANE"
  check_eq "$phase: C: 開いただけで、送れていない保存があると分かる" "pending/true" "$(preview_state "$pane_c")"
  park_pane "$pane_c"
  # D: 切断中に 1 回だけ保存する・E: 同じ間に SSH 先が変わる
  open_edit "$phase" e || return
  local pane_e="$PANE"
  park_pane "$pane_e"
  # F: 読み取り専用
  cli "$phase-f-open" remote-folder open-file "$FAKE_HOST" "$(remote_path f)"
  local pane_f
  pane_f="$(jf pane < "$TMP/out/$phase-f-open.out")"
  check_screen "$phase: F: 読み取り専用だと出る" "$phase-2-readonly" "$pane_f" "読み取り専用" 1
  park_pane "$pane_f"
  open_edit "$phase" d || return
  local pane_d="$PANE"
  # D は広いまま・その下に C（半分の幅）と E・F（4 分の 1 の幅）を並べる = 狭い見出しでも読めるかを見る
  place_pane "$pane_c" "$pane_d" --down
  place_pane "$pane_e" "$pane_c" --right
  place_pane "$pane_f" "$pane_e" --right
  drop_and_notice "$phase"
  type_save "$phase" d1 1 1
  PANE="$pane_e"
  type_save "$phase" e1 1 1
  set_remote e other
  check_eq "$phase: D: 復帰の前のプレビューの状態" "failed/true" "$(preview_state "$pane_d")"
  check_screen "$phase: 復帰の前: C（前の起動の退避）に送れていないと出る" "$phase-2-before" "$pane_c" "送れていません" 1
  check_screen "$phase: 復帰の前: D に送れていないと出る" "$phase-2-before" "$pane_d" "リモートへ送れていません" 1
  check_screen "$phase: 復帰の前: D は見出しから送り直せる" "$phase-2-before" "$pane_d" "送り直す" 1
  check_screen "$phase: 復帰の前: E に送れていないと出る" "$phase-2-before" "$pane_e" "送れていません" 1
  check_screen "$phase: 復帰の前: F は狭くても読み取り専用だと読める" "$phase-2-before" "$pane_f" "読み取り専用" 1
  recover "$phase"
  if [ "$phase" = fixed ]; then
    check_screen "$phase: 通知に、送った件数（D）が出る" "$phase-3-after" side "保留していた保存1件を送りました" 1
    check_screen "$phase: 通知に、送れずに残った件数（C・E）が出る" "$phase-3-after" side "送れていない保存が2件残っています" 1
    check_screen "$phase: 復帰の後: C には送れていないと出たまま" "$phase-3-after" "$pane_c" "送れていません" 1
  else
    check_screen "$phase: 古い退避 3 件（A・B・C）も送ってしまう" "$phase-3-after" side "保留していた保存4件を送りました" 1
    check_screen "$phase: 復帰の後: C の送れていない印は消える" "$phase-3-after" "$pane_c" "送れていません" 0
  fi
  check_screen "$phase: 復帰の後: D は保存できたと出る" "$phase-3-after" "$pane_d" "リモートへ保存しました" 1
  check_screen "$phase: 復帰の後: D の送れていない印は消える" "$phase-3-after" "$pane_d" "送れていません" 0
  check_screen "$phase: 復帰の後: D の送り直すは消える" "$phase-3-after" "$pane_d" "送り直す" 0
  check_screen "$phase: 復帰の後: E は競合の帯に変わる" "$phase-3-after" "$pane_e" "書き戻していません" 1
  check_screen "$phase: 復帰の後: E は送れていないと出たまま" "$phase-3-after" "$pane_e" "送れていません" 1

  echo "    SSH 先: a=$(remote_body a) b=$(remote_body b) c=$(remote_body c) d=$(remote_body d) e=$(remote_body e)"
  check_eq "$phase: A: 復帰の後の SSH 先" "$want_a" "$(remote_body a)"
  check_eq "$phase: B: 復帰の後の SSH 先" "$want_b" "$(remote_body b)"
  check_eq "$phase: C: 復帰の後の SSH 先" "$want_c" "$(remote_body c)"
  check_eq "$phase: D: 切断中の 1 回の保存は復帰で送られる" "1v0" "$(remote_body d)"
  check_eq "$phase: E: 復帰の後の SSH 先（相手の版のまま）" "other" "$(remote_body e)"
  check_eq "$phase: D: 送れたので、プレビューの「送れていない」が消える" "saved/false" "$(preview_state "$pane_d")"
  check_eq "$phase: E: プレビューの理由が競合に変わる" "failed/true" "$(preview_state "$pane_e")"
  check_eq "$phase: E: 残った理由" "conflict" "$(jf kind < "$TMP/out/status.out")"
  if [ "$phase" = fixed ]; then
    check_eq "$phase: 復帰の後の退避（a b c d e）" "none none conflict:hand none conflict:hand" \
      "$(pending_of a) $(pending_of b) $(pending_of c) $(pending_of d) $(pending_of e)"
    check_eq "$phase: C: 復帰の後も、送れていない保存があると分かる" "pending/true" "$(preview_state "$pane_c")"
  else
    # 古い退避が相手の版を上書きしたのに、送れていない印は消える（= 黙って失われる）
    check_eq "$phase: C: 復帰の後のプレビューの状態" "idle/false" "$(preview_state "$pane_c")"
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
