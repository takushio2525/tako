#!/usr/bin/env bash
# tako:run bash
# #3067 の実経路: 隔離 GUI が内蔵する MCP の HTTP（TAKO_MCP_URL）の accept(2) に EMFILE を返させ、
# その前後で `initialize` の POST が答えるかを見る。
#
# GUI の fd の soft 上限を小さくして起こし（`ulimit -S -n` の下で起こし、`TAKO_2359_LEGACY=1` で引き上げを止める）、
# 何もしない接続を保持するだけの perl で GUI の fd 表を埋める。負荷は作らない（接続は張ったまま何も送らない）。
#   A. 修正後: 埋める前に initialize 200 → 埋めると persist.log に `MCP の HTTP: http_accept_rearm_failed` /
#      `http_accept_rearm`（errno）→ 諦めるまでの時間（30 秒）の内に放すと、同じ URL で initialize 200 と
#      `http_accept_rearm`（GUI は生きたまま・persist.log の行に URL もトークンも載らない）。
#      fd 表が埋まっている間は GUI の他のスレッドも空いた fd を取り合うので、持ち手の複製（張り直し）は
#      放すまで EMFILE で失敗し続けることがある（2026-12-07 の実測）
#   B. A/B（TAKO_3067_LEGACY=1 = 修正前の形）: 埋めると受けが止まり、放しても initialize が答えない。理由も残らない
#   C. 諦め: 諦めるまでの時間を縮めて（`TAKO_3060_GIVE_UP_MS`）埋めたままにすると、persist.log に
#      `http_accept_gave_up` を 1 行残して受けをやめる（GUI を再起動するまで答えない = #3079）
#
# 使い方: bash scripts/test-mcp-http-accept-3067.sh   （重いビルドを含むので `tako queue` から起こす）
# 終了コード: 0 = 全部通った / 1 = 落ちた / 4 = 前提が無い（未実測）
# set -e は使わない（判定はすべて pass / fail で数え、止める所は明示の exit = #3060 の実経路と同じ形）
set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT" || exit 1

for bin in curl jq perl /usr/sbin/lsof; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 4; }
done

# GUI の soft（EMFILE を起こす回）。Finder から起こした GUI が #2359 の前に受け継いでいた値
NOFILE="${TAKO_3067_NOFILE:-256}"
# 保持する接続の上限（GUI 側は 1 接続で fd を 2 本使うので、soft の半分を超えれば必ず届く）
HOLD_MAX="${TAKO_3067_HOLD_MAX:-400}"
# 状態を待つ上限（秒。満たせば待たない）
CAP_S="${TAKO_3067_CAP_S:-60}"

# `/tmp` 直下に取る（tmux の sun_path の上限に当たらない長さ。#1441）
TMP="$(mktemp -d /tmp/t3067-XXXXXX)" || exit 1
APP_PID=""
HOLD_PID=""
PASS=0
FAIL=0

. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
. "$REPO_ROOT/scripts/lib/fake-exec.sh"

pass() { PASS=$((PASS + 1)); echo "PASS: $*"; }
fail() { FAIL=$((FAIL + 1)); echo "FAIL: $*"; }

# 偽 claude（GUI 自身の問い合わせに答えるだけ。本物の claude は起こさない）を PATH の先頭へ置く
mkdir -p "$TMP/bin"
cat > "$TMP/bin/claude" <<'STUB'
#!/bin/sh
case "$1" in
  --version) echo "2.1.294 (Claude Code)"; exit 0 ;;
  agents) echo "[]"; exit 0 ;;
esac
exit 0
STUB
fake_exec_warm "$TMP/bin/claude"

stop_hold() {
  if [ -n "$HOLD_PID" ]; then
    kill "$HOLD_PID" 2>/dev/null || true
    wait "$HOLD_PID" 2>/dev/null || true
  fi
  HOLD_PID=""
}
stop_gui() {
  # 明示 pid だけを落とす（pkill / killall は本番 GUI にも当たる）
  if [ -n "$APP_PID" ]; then stop_isolated_gui "$APP_PID"; fi
  APP_PID=""
  if [ -n "${TAKO_TMUX_SOCKET:-}" ]; then tmux -L "$TAKO_TMUX_SOCKET" kill-server >/dev/null 2>&1 || true; fi
}
cleanup() {
  stop_hold
  stop_gui
  if [ -n "${KEEP:-}" ]; then echo "置き場を残した: $TMP"; else rm -rf "${TMP:?}"; fi
}
trap cleanup EXIT

isolated_gui_bins || exit 1
export TAKO_PERSIST=0

# 状態を待つ（$1 = 上限の秒・残りは条件のコマンド）。満たせば 0
wait_for() {
  local cap="$1" i
  shift
  for i in $(seq 1 $((cap * 10))); do
    if "$@"; then return 0; fi
    sleep 0.1
  done
  return 1
}

INIT='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t3067","version":"0"}}}'

# initialize を POST して HTTP の状態を返す（届かなければ 000）。トークンは表示しない
init_code() {
  curl -s -o "$TMP/init.out" -w '%{http_code}' --max-time 5 \
    -H "Authorization: Bearer $(cat "$TAKO_DATA_DIR/token")" \
    -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
    --data "$INIT" "$URL" 2>/dev/null || true
}
init_ok() { [ "$(init_code)" = "200" ] && grep -q '"protocolVersion"' "$TMP/init.out"; }
init_refused() { [ "$(init_code)" = "000" ]; }
mcp_lines() { grep -c '^.*MCP の HTTP: ' "$TAKO_DATA_DIR/persist.log" 2>/dev/null || true; }
has_line() { grep -q "MCP の HTTP: $1 " "$TAKO_DATA_DIR/persist.log" 2>/dev/null; }
count_line() { grep -c "MCP の HTTP: $1 " "$TAKO_DATA_DIR/persist.log" 2>/dev/null || true; }
# 張り直しの行の generation（何代目か）の最大。行が 1 本も消えていなければ張り直しの行の本数と一致する
max_generation() {
  grep "MCP の HTTP: http_accept_rearm " "$TAKO_DATA_DIR/persist.log" 2>/dev/null |
    sed -n 's/.*"generation":\([0-9][0-9]*\).*/\1/p' | sort -n | tail -1 || true
}
lines_complete() {
  local label="$1" n g
  n="$(count_line http_accept_rearm)"
  g="$(max_generation)"
  if [ -z "$g" ]; then
    echo "   （${label}: 張り直しの行が無い）"
  elif [ "$n" = "$g" ]; then
    pass "${label}. fd 表が満杯の間の張り直しの行が消えていない（${n} 本 = ${g} 代目まで）"
  else
    fail "${label}. 張り直しの行が消えた（${n} 本・${g} 代目まで）"
  fi
}
any_line() { [ "$(mcp_lines)" != "0" ]; }
show_lines() {
  echo "   MCP の HTTP の行: $(mcp_lines) 行"
  grep 'MCP の HTTP: ' "$TAKO_DATA_DIR/persist.log" 2>/dev/null | sed 's/^/   | /' || true
}
gui_alive() { kill -0 "$APP_PID" 2>/dev/null; }

# 隔離 GUI を soft ${NOFILE} で起こす（$1 = 腕の名前・$2… = GUI へ渡す VAR=VAL）。URL を置く
start_gui() {
  local arm="$1" orig port
  shift
  local G="$TMP/$arm"
  mkdir -p "$G/data" "$G/disc" "$G/orch" "$G/home"
  # 腕ごとに置き場と tmux のソケットを分ける（2 回目が前の器を拾わない）
  export TAKO_ISOLATED=1 TAKO_DATA_DIR="$G/data" TAKO_DISCOVERY_DIR="$G/disc" \
    TAKO_ORCHESTRATOR_DIR="$G/orch" TAKO_TMUX_SOCKET="t3067-$arm-$$" HOME="$G/home"
  for p in "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR" "$HOME"; do
    case "$p" in "$TMP"/*) : ;; *) echo "隔離されていない: $p"; exit 1 ;; esac
  done
  orig="$(ulimit -S -n)"
  ulimit -S -n "$NOFILE"
  launch_isolated_gui "$G/app.log" "HOME=$HOME" "PATH=$TMP/bin:$PATH" "TAKO_2359_LEGACY=1" ${@+"$@"} || exit $?
  ulimit -S -n "$orig"
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$G/app.log" || { echo "隔離 GUI が起動しない（${arm}）"; exit 1; }
  local tabs
  tabs="$(iso_cli list | jq '.tabs | length')"
  if [ "$tabs" != "1" ]; then
    echo "繋がった先が隔離インスタンスではない（タブ ${tabs} 枚）。本番 GUI を触る恐れがあるので中止する"
    exit 1
  fi
  # MCP の HTTP は GUI が 127.0.0.1 の空きポートで待ち受ける唯一の TCP（IPC は UDS）
  port="$(/usr/sbin/lsof -nP -a -p "$APP_PID" -iTCP -sTCP:LISTEN -Fn 2>/dev/null | sed -n 's/^n127\.0\.0\.1:\([0-9][0-9]*\)$/\1/p' | sed -n 1p)"
  if [ -z "$port" ]; then echo "MCP の HTTP の待ち受けが見つからない（${arm}）"; exit 1; fi
  URL="http://127.0.0.1:${port}/mcp"
  PORT="$port"
  echo "隔離 GUI（${arm}）: pid ${APP_PID}・soft ${NOFILE}・MCP のポート ${port}"
}

# 何もしない接続を保持する（GUI の fd 表を埋める）。連続 3 回繋がらなければ止めて保持だけ続ける
start_hold() {
  (
    ulimit -S -n 4096
    exec perl -MIO::Socket::INET -e '
      my ($port, $max, $ready) = @ARGV;
      my (@held, $miss);
      for (1 .. $max) {
        my $c = IO::Socket::INET->new(PeerAddr => "127.0.0.1", PeerPort => $port, Proto => "tcp", Timeout => 1);
        if ($c) { push @held, $c; $miss = 0; } else { last if ++$miss >= 3; }
      }
      open(my $f, ">", $ready) or die; print $f scalar(@held), "\n"; close $f;
      sleep 3600;
    ' "$PORT" "$HOLD_MAX" "$TMP/held"
  ) &
  HOLD_PID=$!
}
held_ready() { [ -s "$TMP/held" ]; }

# --- A. 修正後 ------------------------------------------------------------------------------
echo "== A. 修正後: soft ${NOFILE} の隔離 GUI の fd 表を MCP の HTTP への接続で埋める =="
start_gui fixed
if init_ok; then pass "A. 埋める前に initialize が 200"; else fail "A. 埋める前の initialize（$(init_code)）"; fi
rm -f "${TMP:?}/held"
start_hold
if wait_for "$CAP_S" any_line; then
  line="$(grep 'MCP の HTTP: ' "$TAKO_DATA_DIR/persist.log" | sed -n 1p)"
  pass "A. accept の誤りを persist.log へ 1 行: ${line#*MCP の HTTP: }"
  case "$line" in
    *'"errno":"EMFILE"'* | *'"cause":"accept_thread_gone"'*) pass "A. 理由は EMFILE / 受け入れのスレッドの消失" ;;
    *) fail "A. 理由が EMFILE でも消失でもない" ;;
  esac
else
  fail "A. ${CAP_S} 秒以内に MCP の HTTP の行が出ない"
fi
wait_for "$CAP_S" held_ready || true
echo "   保持した接続: $(cat "$TMP/held" 2>/dev/null || echo '?') 本"
# 諦めるまでの時間（30 秒）の内に放す
stop_hold
if wait_for "$CAP_S" init_ok; then
  pass "A. 接続を放すと同じ URL（ポート ${PORT}）の initialize が 200"
else
  fail "A. 接続を放しても initialize が答えない（$(init_code)）"
fi
if has_line http_accept_rearm; then pass "A. 張り直しを persist.log へ残した（$(count_line http_accept_rearm) 回）"; else fail "A. 張り直しの行が無い"; fi
if has_line http_accept_gave_up; then fail "A. 諦めた（予算の内に放したのに）"; else pass "A. 諦めていない"; fi
lines_complete A
mcp_text="$(grep 'MCP の HTTP: ' "$TAKO_DATA_DIR/persist.log" 2>/dev/null || true)"
if grep -qE '127\.0\.0\.1|/mcp|Bearer' <<<"$mcp_text"; then
  fail "A. persist.log の行に URL / トークンが載った"
else
  pass "A. persist.log の行に URL / トークンが載らない"
fi
if gui_alive && iso_cli list >/dev/null 2>&1; then pass "A. GUI は生きていて IPC も答える"; else fail "A. GUI / IPC が止まった"; fi
show_lines
stop_gui

# --- B. A/B（修正前の形）---------------------------------------------------------------------
echo "== B. A/B（TAKO_3067_LEGACY=1）: 同じ注入 =="
start_gui legacy "TAKO_3067_LEGACY=1"
if init_ok; then pass "B. 埋める前に initialize が 200"; else fail "B. 埋める前の initialize（$(init_code)）"; fi
rm -f "${TMP:?}/held"
start_hold
wait_for "$CAP_S" held_ready || true
echo "   保持した接続: $(cat "$TMP/held" 2>/dev/null || echo '?') 本"
stop_hold
# 修正前は待ち受けが閉じる = 放しても繋がらない（間を置いても戻らないことを数秒見る）
sleep 5
if init_refused; then pass "B. 修正前の形は接続を放しても initialize が答えない（GUI を再起動するまで戻らない）"; else fail "B. 修正前の形なのに答えた（$(init_code)）"; fi
if [ "$(mcp_lines)" = "0" ]; then pass "B. 修正前の形は理由を残さない"; else fail "B. 修正前の形なのに行がある"; fi
if gui_alive; then pass "B. GUI 自体は生きている"; else fail "B. GUI が落ちた"; fi
stop_gui

# --- C. 諦め ---------------------------------------------------------------------------------
echo "== C. 諦め（TAKO_3060_GIVE_UP_MS=3000）: 埋めたままにする =="
start_gui giveup "TAKO_3060_GIVE_UP_MS=3000"
if init_ok; then pass "C. 埋める前に initialize が 200"; else fail "C. 埋める前の initialize（$(init_code)）"; fi
rm -f "${TMP:?}/held"
start_hold
if wait_for "$CAP_S" has_line http_accept_gave_up; then
  pass "C. 埋まり続けると諦め、persist.log へ 1 行（$(count_line http_accept_gave_up) 行）"
  line="$(grep 'MCP の HTTP: http_accept_gave_up ' "$TAKO_DATA_DIR/persist.log" | sed -n 1p)"
  case "$line" in
    *'"why":"budget"'*) pass "C. 諦めた理由は budget: ${line#*MCP の HTTP: }" ;;
    *) fail "C. 諦めた理由が budget ではない: ${line#*MCP の HTTP: }" ;;
  esac
else
  fail "C. ${CAP_S} 秒以内に諦めの行が出ない"
fi
wait_for "$CAP_S" held_ready || true
stop_hold
sleep 3
if init_refused; then pass "C. 諦めた後は答えない（立て直しは #3079）"; else fail "C. 諦めたのに答えた（$(init_code)）"; fi
lines_complete C
if gui_alive; then pass "C. GUI 自体は生きている"; else fail "C. GUI が落ちた"; fi
show_lines
stop_gui

echo "== 結果: PASS ${PASS} / FAIL ${FAIL} =="
[ "$FAIL" -eq 0 ]
