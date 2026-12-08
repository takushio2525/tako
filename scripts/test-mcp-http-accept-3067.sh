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
#   C. 諦めと立て直し（#3079）: 諦めるまでの時間を縮めて（`TAKO_3060_GIVE_UP_MS`）埋めたままにすると、
#      persist.log に `http_accept_gave_up`（"revive":true）を 1 行残して諦めるが、ポートは閉じない。
#      埋まっている間は立て直さず、その間に来た initialize は待ち行列で待つ。放すと同じ URL（ポート）で
#      立て直し（`http_accept_revive` = 試行・`http_accept_revived` = 結果）、待っていた initialize にも新しい
#      initialize にも 200
#      立て直しの試行から張り直しまで 5 秒以内（待ち行列が埋まっていても受けのスレッドが止まらない）
#   D. A/B（TAKO_3079_LEGACY=1 = #3079 の修正前の形）: C と同じ注入で諦めると受けのループが抜けて誰も受けず、
#      放しても initialize が答えない（GUI を再起動するまで答えない）。立て直しの行も無い。
#      #3098: 抜けると監督が drop される。張り直す前の Server の手放しは背景で行うので、諦めの行を見てから
#      待ち受けが閉じるまで 5 秒以内（秒を出す）
#   E. A/B（D に TAKO_3098_LEGACY=1 を重ねる = #3098 の修正前の形）: 監督の drop が張り直す前の Server を
#      呼び手のスレッドで drop し、埋まった待ち行列への self-connect で止まる = 諦めの行を見てから 10 秒を超えて
#      待ち受けが LISTEN のまま残る（誰も受けない。閉じるまでの秒、閉じなければ上限を出す）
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
# 諦めてから待ち受けが閉じるまでを待つ上限（秒。#3098 の修正前の形は connect の期限 =
# macOS のループバックの実測で 1 本あたり約 8 秒 × 手放す本数止まる）
CLOSE_CAP_S="${TAKO_3098_CLOSE_CAP_S:-90}"
case "$CLOSE_CAP_S" in
  '' | *[!0-9]*) echo "TAKO_3098_CLOSE_CAP_S は秒の整数で渡す（いま: ${CLOSE_CAP_S}）"; exit 2 ;;
esac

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
  # 背景の initialize（C / D の curl。自分が起こした pid だけ）
  if [ -n "${PENDING_PID:-}" ]; then
    kill "$PENDING_PID" 2>/dev/null || true
    wait "$PENDING_PID" 2>/dev/null || true
  fi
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

# 諦めの 1 行が出るまで埋め続け、行の欄を確かめる（$1 = 腕の名前・$2 = "revive" の値 true / false）
expect_gave_up() {
  local arm="$1" revive="$2" line
  if wait_for "$CAP_S" has_line http_accept_gave_up; then
    pass "${arm}. 埋まり続けると諦め、persist.log へ 1 行（$(count_line http_accept_gave_up) 行）"
    line="$(grep 'MCP の HTTP: http_accept_gave_up ' "$TAKO_DATA_DIR/persist.log" | sed -n 1p)"
    case "$line" in
      *'"why":"budget"'*) pass "${arm}. 諦めた理由は budget: ${line#*MCP の HTTP: }" ;;
      *) fail "${arm}. 諦めた理由が budget ではない: ${line#*MCP の HTTP: }" ;;
    esac
    case "$line" in
      *"\"revive\":${revive}"*) pass "${arm}. 諦めの行の \"revive\" は ${revive}" ;;
      *) fail "${arm}. 諦めの行の \"revive\" が ${revive} ではない" ;;
    esac
  else
    fail "${arm}. ${CAP_S} 秒以内に諦めの行が出ない"
  fi
}

# 待ち受けが開いているか（GUI が MCP のポートで LISTEN しているソケットを持つか）
port_listening() {
  /usr/sbin/lsof -nP -a -p "$APP_PID" -iTCP:"$PORT" -sTCP:LISTEN >/dev/null 2>&1
}
port_closed() { ! port_listening; }

# 今の時刻（ミリ秒）
now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time() * 1000'; }

# 待ち受けが閉じるまでの秒（#3098。呼んだ時点 = 諦めの行を見た直後から測る）。$1 = 上限の秒。
# CLOSE_SECS へ置く（上限まで閉じなければ空）。上限は時計で数える（lsof の 1 回の時間に引きずられない）
CLOSE_SECS=""
measure_close() {
  local cap="$1" t0 now
  t0="$(now_ms)"
  CLOSE_SECS=""
  while :; do
    now="$(now_ms)"
    if port_closed; then
      CLOSE_SECS="$(perl -e 'printf "%.1f", ($ARGV[1] - $ARGV[0]) / 1000' "$t0" "$now")"
      return 0
    fi
    if [ $((now - t0)) -ge $((cap * 1000)) ]; then return 1; fi
    sleep 0.2
  done
}
# $1 秒が $2 秒以下か（小数で比べる）
secs_le() { perl -e 'exit(($ARGV[0] <= $ARGV[1]) ? 0 : 1)' "$1" "$2"; }

# 諦めている間に来る initialize（背景で 1 本。待ち行列で待つか断られるか）。終わったら状態を読む
PENDING_PID=""
start_pending() {
  rm -f "${TMP:?}/pending.code" "${TMP:?}/pending.out"
  curl -s -o "$TMP/pending.out" -w '%{http_code}' --max-time "$CAP_S" \
    -H "Authorization: Bearer $(cat "$TAKO_DATA_DIR/token")" \
    -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
    --data "$INIT" "$URL" >"$TMP/pending.code" 2>/dev/null &
  PENDING_PID=$!
}
# 背景の initialize の終わりを待ち（上限は curl の --max-time）、HTTP の状態を PENDING_CODE へ置く。
# `$( … )` の中で呼ばない（サブシェルの wait は親の子を待てず、curl が書く前に読んでしまう）
PENDING_CODE=""
finish_pending() {
  if [ -n "$PENDING_PID" ]; then wait "$PENDING_PID" 2>/dev/null || true; fi
  PENDING_PID=""
  PENDING_CODE="$(cat "$TMP/pending.code" 2>/dev/null || true)"
}

# persist.log の行の時刻（秒）。$1 = 行
line_epoch() {
  local ts
  ts="$(printf '%s\n' "$1" | sed -n 's/^\[\([^]]*\)\].*/\1/p')"
  [ -n "$ts" ] || return 1
  date -j -u -f '%Y-%m-%dT%H:%M:%SZ' "$ts" +%s 2>/dev/null
}

# 立て直しの試行の行から、その後の最初の張り直しの行までの秒（persist.log の時刻は秒単位）
revive_to_rearm_secs() {
  local log="$TAKO_DATA_DIR/persist.log" at tried rearm t1 t2
  at="$(grep -n 'MCP の HTTP: http_accept_revive ' "$log" 2>/dev/null | sed -n '1s/:.*//p')"
  [ -n "$at" ] || return 1
  tried="$(sed -n "${at}p" "$log")"
  rearm="$(tail -n "+${at}" "$log" | grep 'MCP の HTTP: http_accept_rearm ' | sed -n 1p)"
  t1="$(line_epoch "$tried")" || return 1
  t2="$(line_epoch "$rearm")" || return 1
  echo $((t2 - t1))
}

# --- C. 諦めと立て直し（#3079）-----------------------------------------------------------------
echo "== C. 諦めと立て直し（TAKO_3060_GIVE_UP_MS=3000）: 埋めたまま諦めさせ、放す =="
start_gui giveup "TAKO_3060_GIVE_UP_MS=3000"
if init_ok; then pass "C. 埋める前に initialize が 200"; else fail "C. 埋める前の initialize（$(init_code)）"; fi
rm -f "${TMP:?}/held"
start_hold
expect_gave_up C true
wait_for "$CAP_S" held_ready || true
echo "   保持した接続: $(cat "$TMP/held" 2>/dev/null || echo '?') 本"
if port_listening; then pass "C. 諦めてもポート ${PORT} の待ち受けは閉じない"; else fail "C. 諦めたら待ち受けが閉じた"; fi
start_pending
# 埋まっている間は立て直さない（試しても同じ EMFILE で諦めるだけ）。数秒見る
sleep 3
if has_line http_accept_revive; then fail "C. 埋まっている間に立て直しを試した"; else pass "C. 埋まっている間は立て直さない"; fi
stop_hold
if wait_for "$CAP_S" has_line http_accept_revive; then
  line="$(grep 'MCP の HTTP: http_accept_revive ' "$TAKO_DATA_DIR/persist.log" | sed -n 1p)"
  pass "C. 放すと立て直しを試し、persist.log へ 1 行: ${line#*MCP の HTTP: }"
else
  fail "C. 放しても ${CAP_S} 秒以内に立て直しを試さない"
fi
finish_pending
if [ "$PENDING_CODE" = "200" ] && grep -q '"protocolVersion"' "$TMP/pending.out" 2>/dev/null; then
  pass "C. 諦めている間に来た initialize も、立て直した後に 200"
else
  fail "C. 諦めている間に来た initialize が答えない（${PENDING_CODE}）"
fi
if wait_for "$CAP_S" init_ok; then
  pass "C. 放すと同じ URL（ポート ${PORT}）の initialize が 200（GUI は再起動していない）"
else
  fail "C. 放しても initialize が答えない（$(init_code)）"
fi
if port_listening; then pass "C. 待ち受けはポート ${PORT} のまま"; else fail "C. ポート ${PORT} で待ち受けていない"; fi
# 立て直しの試行から張り直しまでが止まらない（張り直す前の Server の drop を受けのスレッドで待たない。
# 待ち行列が埋まっていると drop が自分の待ち受けへ繋いで返らず、修正の途中の形では 23 秒止まった）
gap="$(revive_to_rearm_secs || true)"
if [ -n "$gap" ] && [ "$gap" -le 5 ]; then
  pass "C. 立て直しの試行から張り直しまで ${gap} 秒（受けのスレッドが止まらない）"
else
  fail "C. 立て直しの試行から張り直しまで ${gap:-?} 秒（5 秒を超えた）"
fi
if wait_for "$CAP_S" has_line http_accept_revived; then
  line="$(grep 'MCP の HTTP: http_accept_revived ' "$TAKO_DATA_DIR/persist.log" | sed -n 1p)"
  pass "C. 立て直しの結果を persist.log へ 1 行: ${line#*MCP の HTTP: }"
else
  fail "C. ${CAP_S} 秒以内に立て直しの結果の行が出ない"
fi
tried="$(count_line http_accept_revive)"
done_ok="$(count_line http_accept_revived)"
done_ng="$(count_line http_accept_revive_failed)"
if [ "$tried" = "$((done_ok + done_ng))" ]; then
  pass "C. 試行 ${tried} 行 = 結果 $((done_ok + done_ng)) 行（持った ${done_ok}・また諦めた ${done_ng}）"
else
  fail "C. 試行 ${tried} 行と結果（持った ${done_ok}・また諦めた ${done_ng}）が対にならない"
fi
lines_complete C
mcp_text="$(grep 'MCP の HTTP: ' "$TAKO_DATA_DIR/persist.log" 2>/dev/null || true)"
if grep -qE '127\.0\.0\.1|/mcp|Bearer' <<<"$mcp_text"; then
  fail "C. persist.log の行に URL / トークンが載った"
else
  pass "C. persist.log の行に URL / トークンが載らない"
fi
if gui_alive; then pass "C. GUI 自体は生きている（同じ pid ${APP_PID}）"; else fail "C. GUI が落ちた"; fi
show_lines
stop_gui

# --- D. A/B（#3079 の修正前の形）----------------------------------------------------------------
echo "== D. A/B（TAKO_3079_LEGACY=1・TAKO_3060_GIVE_UP_MS=3000）: C と同じ注入 =="
start_gui legacy3079 "TAKO_3060_GIVE_UP_MS=3000" "TAKO_3079_LEGACY=1"
if init_ok; then pass "D. 埋める前に initialize が 200"; else fail "D. 埋める前の initialize（$(init_code)）"; fi
rm -f "${TMP:?}/held"
start_hold
expect_gave_up D false
# 修正前の形は受けのループが抜け、監督の drop が待ち受けを閉じる（#3098: 張り直す前の Server は背景で手放すので
# 待たない。呼び手のスレッドで drop する形は、埋まった待ち行列への self-connect で止まる間 LISTEN のまま = E）
measure_close "$CLOSE_CAP_S" || true
if [ -z "$CLOSE_SECS" ]; then
  fail "D. 諦めの行を見てから ${CLOSE_CAP_S} 秒たっても待ち受けが閉じない（監督の drop が止まった）"
elif secs_le "$CLOSE_SECS" 5; then
  pass "D. 諦めの行を見てから待ち受けが閉じるまで ${CLOSE_SECS} 秒（監督の drop が止まらない）"
else
  fail "D. 諦めの行を見てから待ち受けが閉じるまで ${CLOSE_SECS} 秒（5 秒を超えた）"
fi
wait_for "$CAP_S" held_ready || true
echo "   保持した接続: $(cat "$TMP/held" 2>/dev/null || echo '?') 本"
start_pending
stop_hold
finish_pending
if [ "$PENDING_CODE" != "200" ]; then pass "D. 諦めている間に来た initialize は答えない（${PENDING_CODE}）"; else fail "D. 修正前の形なのに諦めている間の initialize が 200"; fi
# 修正前は戻らない = 放しても繋がらない（間を置いても戻らないことを数秒見る）
sleep 5
if init_refused; then pass "D. 修正前の形は接続を放しても initialize が答えない（GUI を再起動するまで戻らない）"; else fail "D. 修正前の形なのに答えた（$(init_code)）"; fi
if has_line http_accept_revive; then fail "D. 修正前の形なのに立て直しを試した"; else pass "D. 修正前の形は立て直さない"; fi
lines_complete D
if gui_alive; then pass "D. GUI 自体は生きている"; else fail "D. GUI が落ちた"; fi
show_lines
stop_gui

# --- E. A/B（#3098 の修正前の形）----------------------------------------------------------------
echo "== E. A/B（D に TAKO_3098_LEGACY=1 を重ねる）: 監督の drop が呼び手のスレッドで手放す =="
start_gui legacy3098 "TAKO_3060_GIVE_UP_MS=3000" "TAKO_3079_LEGACY=1" "TAKO_3098_LEGACY=1"
if init_ok; then pass "E. 埋める前に initialize が 200"; else fail "E. 埋める前の initialize（$(init_code)）"; fi
rm -f "${TMP:?}/held"
start_hold
expect_gave_up E false
measure_close "$CLOSE_CAP_S" || true
if [ -z "$CLOSE_SECS" ]; then
  pass "E. 修正前の形は諦めの行を見てから ${CLOSE_CAP_S} 秒たっても待ち受けが閉じない（LISTEN のまま・誰も受けない）"
elif ! secs_le "$CLOSE_SECS" 10; then
  pass "E. 修正前の形は諦めの行を見てから待ち受けが閉じるまで ${CLOSE_SECS} 秒（その間 LISTEN のまま・誰も受けない）"
else
  fail "E. 修正前の形なのに ${CLOSE_SECS} 秒で閉じた（再現していない）"
fi
stop_hold
if gui_alive; then pass "E. GUI 自体は生きている"; else fail "E. GUI が落ちた"; fi
show_lines
stop_gui

echo "== 結果: PASS ${PASS} / FAIL ${FAIL} =="
[ "$FAIL" -eq 0 ]
