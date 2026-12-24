#!/usr/bin/env bash
# test-remote-save-button-3189.sh — #3189: SSH 先のファイルのプレビューで、見出しの「保存」ボタンが ⌘S と同じ保存に
# なるか（SSH 先まで書く・送れなければ同じ失敗の表示と退避・保存時整形・押したペインが相手）の実経路テスト
#
# 隔離 GUI の visual-test `save-button-3189` が、描いたボタンの実矩形を実マウスで押す。SSH 先は偽の ssh / sftp
# （どこへも繋がない。sftp は砂場の中の小さな「リモート」を読み書きする）。
#   ① 新: 節の ①〜⑦ が全部通る（SSH 先の中身・失敗と退避・送っている途中・続けて 2 回・競合中・フォーカスが別の
#      ペイン・ローカルの対照・保存時整形 ON / OFF）
#   ② 修正前（`TAKO_3189_LEGACY=1` = 同じバイナリでボタンだけ手元の写しへ書いて終わる）: 節の ① で落ちる。見出しは
#      「保存しました」・SSH 先は元のまま・put は 0 回・退避も無い
#   `PRE_FIX=1` は `TAKO_BIN` / `APP_BIN` に修正前の木のバイナリを渡した回（② の期待を env なしで確かめる）
#
# **本物の ssh 先・本物の `~/.ssh`・本番の tako に触らない**: HOME / data / discovery は mktemp 配下。ssh / sftp は
# ログインシェルの `command -v` が答える偽物（節は実体が偽物でなければ始めない）。落とすのは自分で起こした pid だけ。
# 窓は常設の仮想ディスプレイ（tako-vd）へ出る。面を用意できなければ起動せず終了コード 4 で「未実測」を返す。
# CI には登録しない（GUI が要る）。CI 側の担保は番犬 `crates/tako-control/tests/issue3189_gui_save_watchdog.rs`。
# CLI / MCP の保存が SSH 先まで書くことは `scripts/test-remote-preview-save-3026.sh` が見る。
#
# 使い方: bash scripts/test-remote-save-button-3189.sh
#   TAKO_VISUAL_DUMP_DIR=<dir> で節の画面を PNG に落とす
set -uo pipefail
# 見出しの文面の判定は日本語の字面なので日本語表示へ固定する
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  CLAUDE_CODE_PLUGIN_DIRS TAKO_CLI TAKO_3189_LEGACY TAKO_966_LEGACY TAKO_3191_LEGACY CLAUDE_CONFIG_DIR \
  TAKO_TMUX_BIN TAKO_TMUX_SOCKET
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PRE_FIX="${PRE_FIX:-}"
DUMP_DIR="${TAKO_VISUAL_DUMP_DIR:-}"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}

TMP="$(mktemp -d /tmp/tako-3189-XXXXXX)"
TMP="$(cd "$TMP" && pwd -P)"
APP_PID=""
cleanup() {
  [ -n "$APP_PID" ] && stop_isolated_gui "$APP_PID"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "見出しの「保存」ボタンの実経路テスト（#3189）"

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins visual-test || exit 1
# 見出しの幅が 300 px を切ると「保存」ボタンは畳まれる。3〜4 枚開いても出る広さにする
ISOLATED_GUI_BOUNDS=${ISOLATED_GUI_BOUNDS:-0,0,1400,880}
# 保存時整形の相手（偽の言語サーバ）。GUI の隣に在るものを節が使う
if [ ! -x "$(dirname "$APP_BIN")/tako-lsp-fake" ]; then
  (cd "$REPO_ROOT" && run_heavy cargo build -q -p tako-control --bin tako-lsp-fake) || exit 1
fi
caffeinate -d -u -w $$ >/dev/null 2>&1 &

# --- 偽の ssh / sftp / ログインシェル ------------------------------------------------
mkdir -p "$TMP/stubs"
# 偽の ssh。ControlMaster の `-O check` / `-O exit` と張る形（`-N -f`）には ControlPath のファイルで答え、
# それ以外はどこへも繋がずに終わる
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
echo "fake ssh (#3189): $*"
exit 255
SH
# 偽の sftp（バッチを stdin から読み、`$FAKE_DIR/remote` を相手のファイルシステムとして読み書きする）。
#   slow-put: 中身の秒数だけ put の前で眠る（眠っている間だけ `putting` が在る = 送っている途中の印）
#   fail-put: put を Permission denied で断る（送れない経路）
# put した中身は put.log へ 1 行ずつ（改行は \n）記録する = 相手側へ書いた順番を後から読む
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
      open(my $h, '<', "$fake/slow-put"); my $s = <$h> // 2; close $h; chomp $s;
      open(my $p, '>', "$fake/putting"); close $p;
      sleep($s || 2);
      unlink "$fake/putting";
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
for name in ssh sftp; do
  resolved="$(env -i PATH="$SANDBOX_PATH" /bin/sh -c "command -v $name")"
  case "$resolved" in
    "$TMP"/*) pass "砂場の PATH の $name は偽物" ;;
    *) fail "砂場の PATH の $name が偽物でない（${resolved}）"; exit 1 ;;
  esac
done
check_eq "砂場の PATH に claude が居ない" "" "$(env -i PATH="$SANDBOX_PATH" /bin/sh -c 'command -v claude' || true)"

# 節を 1 回走らせる（$1 = 名前 / 残りは追加の env）。終了コードは RC・ログは $TMP/<名前>.log・相手は $TMP/<名前>/fake
# 蓋閉じ・ディスプレイスリープの間は、ensure の直後でも tako-vd が OS の一覧から消えて GUI が窓を開かずに
# 終わることがある（終了コード 4）。1 回だけやり直し、だめなら合否に数えず「未実測」で終わる
run_visual() {
  run_visual_once "$@"
  [ "$RC" -eq "$ISOLATED_GUI_RC_NO_DISPLAY" ] || return 0
  echo "  [$1] 置き先に断られて窓を開かずに終わった（終了コード ${RC}）。1 回だけやり直す"
  run_visual_once "$@"
  [ "$RC" -eq "$ISOLATED_GUI_RC_NO_DISPLAY" ] || return 0
  echo "未実測: tako-vd へ窓を開けない（蓋閉じ・ディスプレイスリープ。scripts/lib/virtual-display.sh status）"
  exit "$RC"
}
run_visual_once() {
  local name="$1" d
  shift
  # 腕ごとに分ける（同じ名前の画像を後の腕が上書きしない）
  [ -n "$DUMP_DIR" ] && set -- "TAKO_VISUAL_DUMP_DIR=$DUMP_DIR/$name" ${1+"$@"}
  d="$TMP/$name"
  mkdir -p "$d/home" "$d/data" "$d/disc" "$d/orch" "$d/tmp" "$d/fake/remote/home/testuser"
  RC=0
  launch_isolated_gui "$TMP/$name.log" \
    HOME="$d/home" SHELL="$TMP/stubs/isosh" PATH="$SANDBOX_PATH" TMPDIR="$d/tmp/" \
    TAKO_PERSIST=0 TAKO_AUTORENAME=0 TAKO_DATA_DIR="$d/data" TAKO_DISCOVERY_DIR="$d/disc" \
    TAKO_ORCHESTRATOR_DIR="$d/orch" TAKO_SESSIONS_FILE="$d/sessions.yaml" \
    TAKO_PANE_LOG_DIR="$d/panelogs" TAKO_WORKERS_FILE="$d/workers.yaml" \
    TAKO_TMUX_SOCKET="tako-3189-$$-$name" \
    FAKE_DIR="$d/fake" TAKO_3189_FAKE_DIR="$d/fake" TAKO_3189_FAKE_BIN="$TMP/stubs/" \
    TAKO_LSP_AUTOSTART=1 TAKO_VISUAL_TEST=1 TAKO_VISUAL_ONLY=save-button-3189 \
    ${1+"$@"} || RC=$?
  if [ "$RC" -ne 0 ]; then
    echo "未実測: 検証用 GUI を立てられない（終了コード ${RC}）"
    exit "$RC"
  fi
  APP_PID="$ISOLATED_GUI_PID"
  wait "$APP_PID"
  RC=$?
  APP_PID=""
}
observe() {
  grep 'TAKO_VISUAL_PIXEL: save-button-3189\|TAKO_VISUAL_3189\|TAKO_APP_SELF_TEST_FAILED\|TAKO_VISUAL_TEST_OK\|TAKO_VISUAL_TEST_UNMET\|panicked' \
    "$TMP/$1.log" | sed -e "s#${TMP}#<TMP>#g" -e 's/^/  観測: /'
}
# 修正前の落ち方: ① で落ちる・見出しは「保存しました」・SSH 先は元のまま・put は 0 回・退避も無い
check_before() {
  local name="$1" line
  if [ "$RC" -ne 0 ]; then
    pass "修正前は節が非ゼロで終わる（終了コード ${RC}）"
  else
    fail "修正前なのに節が通った（検出力が無い）"
  fi
  line="$(grep 'TAKO_APP_SELF_TEST_FAILED' "$TMP/$name.log" | head -n 1)"
  case "$line" in
    *'①: 「保存」ボタンで SSH 先の中身が変わる'*'保存しました'*)
      pass "修正前は ① で落ちる（見出しは「保存しました」なのに SSH 先が変わらない）" ;;
    *) fail "修正前の落ち方が想定と違う: ${line:-（FAILED の行が無い）}" ;;
  esac
  check_eq "修正前: SSH 先のファイルは元のまま" "one" "$(cat "$TMP/$name/fake/remote/home/testuser/a.txt")"
  check_eq "修正前: SSH 先へは 1 回も送っていない" "0" "$(cat "$TMP/$name/fake/put.log" 2>/dev/null | wc -l | tr -d ' ')"
  check_eq "修正前: 退避にも残らない" "0" \
    "$(find "$TMP/$name/data/remote-cache/pending" -name '*.body' 2>/dev/null | wc -l | tr -d ' ')"
}

if [ -n "$PRE_FIX" ]; then
  echo "== 修正前のバイナリ（PRE_FIX=1）: 「保存」ボタンは SSH 先へ書かない =="
  run_visual pre-fix
  observe pre-fix
  check_before pre-fix
else
  echo "== ① 新: 「保存」ボタンが ⌘S と同じ保存になる =="
  run_visual new
  observe new
  check_eq "節が終了コード 0 で終わる" "0" "$RC"
  if grep -q 'TAKO_VISUAL_TEST_OK' "$TMP/new.log"; then pass "TAKO_VISUAL_TEST_OK"; else fail "OK の行が出ない"; fi
  check_eq "①: SSH 先のファイルに編集が書かれている" "A2 A1 one" "$(cat "$TMP/new/fake/remote/home/testuser/a.txt")"

  echo
  echo "== ② 修正前（TAKO_3189_LEGACY=1）: 「保存」ボタンは SSH 先へ書かない =="
  run_visual legacy TAKO_3189_LEGACY=1
  observe legacy
  check_before legacy
fi

echo
echo "結果: OK ${PASS} / NG ${FAIL}"
[ "$FAIL" -eq 0 ] || exit 1
tako_exit 0
