#!/bin/bash
# tako:run bash scripts/test-reap-missed-pane-died-2985.sh
# test-reap-missed-pane-died-2985.sh — tmux が pane-died を捨てた器（#2985）を、tako が猶予の後に
# 書き出してから閉じるかを、隔離 GUI で修正前（同じバイナリの TAKO_2985_LEGACY=1）と並べて確かめる
#
# 何をするか（器 = tmux のペイン。隔離 GUI の器のサーバー = 自分のソケットだけ）:
#   1. `tako split -- <cmd>` で器のペインを 2 枚立てる。M2 は番号つきの行を出して 4 秒後に終わり、
#      M1 は 1 秒後に終わる（どちらも成功 = 終わったら閉じるペイン。FR-2.5.14）
#   2. 注入 D（#2985 の Issue の表）: 器のフックの `save-buffer` を、印 `@tako-2985-arm` が立っている間の
#      最初の 1 回だけ読み手の無い FIFO へ向ける。M1 が死ぬとサーバーは FIFO の open で止まり、M2 が
#      死んだ SIGCHLD で EINTR で明ける。待ちが明けた同じ周回で処理される M2 の pane-died を tmux が捨てる
#   3. M1 は自分のフックで閉じる。M2 は死んだまま残る（tako のペインは空のまま）
#   4. 修正後は、ペインログの取り込みの器の一覧（30 秒ごとの保険）が死んだ M2 を見つけ、死んでから
#      猶予（10 秒）を過ぎた最初の tick で tako が書き出してから閉じる → tako のペインが閉じ、
#      persist.log に 1 行残り、ペインログに M2 の出力が最後まで入る
#   5. 修正前（TAKO_2985_LEGACY=1）は M2 のペインが閉じない（猶予 + 一覧の周期を過ぎても残る）
#   どちらも、最初のペイン（生きているシェル）が残ることを見る
# 使い方: bash scripts/test-reap-missed-pane-died-2985.sh [new|legacy|both（既定）]
#
# 隔離 GUI・tako-vd・自分の tmux ソケットだけ。落とすのは自分で起こした pid と自分のソケットだけ。
set -uo pipefail
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL TAKO_ORCHESTRATOR_ROLE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$REPO_ROOT/scripts/lib/tmux-socket.sh"
ARMS="${1:-both}"
TMP="$(mktemp -d /tmp/tako-2985-XXXXXX)"
SOCK_NAME="tako-2985-$$"
FIFO="$TMP/block.fifo"
PASS=0
FAIL=0
# 修正後に閉じるまでの上限: 猶予 10 秒 + 器の一覧の保険 30 秒 + tick 2 秒 + ゆとり
CLOSE_LIMIT=60

# 止まったサーバーを明ける（FIFO を読み手として非ブロックで開いて閉じる）
unblock() {
  [ -p "$FIFO" ] && python3 -c 'import os,sys; os.close(os.open(sys.argv[1], os.O_RDONLY | os.O_NONBLOCK))' "$FIFO" 2>/dev/null
  return 0
}
cleanup() {
  unblock
  stop_isolated_gui "${ISOLATED_GUI_PID:-}"
  tmux_socket_kill "$SOCK_NAME"
  rm -rf "${TMP:?}"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP PIPE

export TAKO_ISO_PROFILE="${TAKO_ISO_PROFILE:-release}"
# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
isolated_gui_bins || exit 1

export HOME="$TMP/home"
export TAKO_DATA_DIR="$TMP/data"
export TAKO_DISCOVERY_DIR="$TMP/disc"
export TAKO_ORCHESTRATOR_DIR="$TMP/orch"
export TAKO_SESSIONS_FILE="$TMP/sessions.yaml"
export TAKO_PANE_LOG_DIR="$TMP/panelogs"
export TAKO_WORKERS_FILE="$TMP/workers.yaml"
export TAKO_TMUX_SOCKET="$SOCK_NAME"
mkdir -p "$HOME"

pass() { PASS=$((PASS + 1)); echo "  PASS: $*"; }
fail() { FAIL=$((FAIL + 1)); echo "  FAIL: $*"; }
T() { tmux -L "$SOCK_NAME" "$@"; }
pane_alive() { "$TAKO_BIN" list | python3 -c 'import json,sys; d=json.load(sys.stdin); sys.exit(0 if any(p["id"]==int(sys.argv[1]) for t in d["tabs"] for p in t["panes"]) else 1)' "$1"; }
now() { python3 -c 'import time; print(time.time())'; }

# 器の conf（GUI が書いた本物）の save-buffer の行だけを、印が立っている間の最初の 1 回だけ FIFO へ向ける
inject_d() {
  local conf
  conf="$TAKO_DATA_DIR/tmux-backend.conf"
  [ -f "$conf" ] || { echo "器の conf が見つからない（${conf}）"; return 1; }
  python3 - "$conf" "$FIFO" "$TMP/inject.conf" <<'PY'
import sys
src, fifo, out = sys.argv[1:4]
text = open(src, encoding="utf-8").read()
lines = text.split("\n")
idx = [i for i, l in enumerate(lines) if "save-buffer -b tako-pane-died " in l]
if len(idx) != 1:
    sys.exit("save-buffer の行が 1 つでない: %d" % len(idx))
i = idx[0]
orig = lines[i].strip()
lines[i] = ("    if -F '#{==:#{@tako-2985-arm},1}' { set -g @tako-2985-arm 0 ; save-buffer -b tako-pane-died '%s' } { %s }" % (fifo, orig))
open(out, "w", encoding="utf-8").write("\n".join(lines))
PY
  T source-file "$TMP/inject.conf"
}

run_arm() { # <名前> [VAR=VAL...]
  local arm="$1"
  shift
  echo "== ${arm}（$*）"
  unblock
  rm -rf "${TAKO_DATA_DIR:?}" "${TAKO_DISCOVERY_DIR:?}" "${TAKO_ORCHESTRATOR_DIR:?}" "${TAKO_PANE_LOG_DIR:?}" "${FIFO:?}"
  mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR"
  mkfifo "$FIFO"
  tmux_socket_kill "$SOCK_NAME"
  launch_isolated_gui "$TMP/app-$arm.log" TAKO_PERSIST=1 "$@" || exit $?
  local i
  for i in $(seq 1 300); do
    [ -f "$TAKO_DATA_DIR/token" ] && break
    sleep 0.1
  done
  local sock_path="$TAKO_DATA_DIR/tako.sock"
  [ -f "$TAKO_DATA_DIR/tako.sock.path" ] && sock_path="$(cat "$TAKO_DATA_DIR/tako.sock.path")"
  export TAKO_SOCKET="$sock_path"
  TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token" 2>/dev/null)"
  export TAKO_TOKEN
  # 空なら進めない（空の TAKO_SOCKET は既定の解決 = 本番 GUI へ落ちる）
  [ -n "$TAKO_SOCKET" ] && [ -n "$TAKO_TOKEN" ] || { echo "隔離先の socket / token が空なので止める"; exit 1; }
  wait_isolated_gui "$TMP/app-$arm.log" 600 || exit 1
  "$TAKO_BIN" autorename off >/dev/null 2>&1 || true
  local first m1 m2 died gone after out
  first="$("$TAKO_BIN" list | python3 -c 'import json,sys; print(json.load(sys.stdin)["tabs"][0]["panes"][0]["id"])')"
  inject_d || { fail "${arm}: 注入 D を当てられない"; return; }

  m2="$("$TAKO_BIN" split --pane "$first" --right -- /bin/sh -c "seq -f 'M2-%g' 1 5; sleep 4" | tr -d '[:space:]')"
  T set -g @tako-2985-arm 1
  m1="$("$TAKO_BIN" split --pane "$first" --right -- /bin/sh -c 'sleep 1; echo m1' | tr -d '[:space:]')"
  "$TAKO_BIN" focus "$first" >/dev/null 2>&1
  # M2 が死ぬ（サーバーは M1 のフックの FIFO で止まり、M2 の死で明ける）まで待つ
  for i in $(seq 1 150); do
    out="$(T list-panes -a -F '#{pane_dead} #{pane_dead_time}' 2>/dev/null)"
    grep -q '^1 [0-9]' <<<"$out" && break
    sleep 0.2
  done
  died="$(now)"
  for i in $(seq 1 100); do
    pane_alive "$m1" || break
    sleep 0.2
  done
  if pane_alive "$m1"; then
    fail "${arm}: M1（注入 D で書き出しに失敗する側）が閉じない"
  else
    echo "  M1 は自分のフックで閉じた"
  fi
  echo "  器の一覧: $(T list-panes -a -F '#{session_name}:#{pane_id}:dead=#{pane_dead}' 2>/dev/null | tr '\n' ' ')"

  gone=""
  for i in $(seq 1 $((CLOSE_LIMIT * 5))); do
    if ! pane_alive "$m2"; then
      gone="$(now)"
      break
    fi
    sleep 0.2
  done
  local line
  line="$(grep -a '#2985' "$TAKO_DATA_DIR/persist.log" 2>/dev/null | tail -1)"
  if [ -n "$gone" ]; then
    after="$(python3 -c "print(round(float('$gone') - float('$died'), 1))")"
    echo "  M2 は死んでから ${after} 秒で閉じた / persist.log: ${line:-（無し）}"
  else
    echo "  M2 は ${CLOSE_LIMIT} 秒たっても閉じない / persist.log: ${line:-（無し）}"
  fi
  local logged=no
  grep -a -h '^M2-5$' "$TAKO_PANE_LOG_DIR"/*_pane"$m2"* >/dev/null 2>&1 && logged=yes
  if [ "$arm" = new ]; then
    # 猶予（10 秒）より前に閉じたなら、回収ではなくフックが走った = 注入 D の場面が成り立っていない
    if [ -n "$gone" ] && [ -n "$line" ] && [ "$logged" = yes ] && python3 -c "import sys; sys.exit(0 if float('$after') >= 9.5 else 1)"; then
      pass "${arm}: 取りこぼされた M2 を tako が ${after} 秒で閉じ、persist.log に 1 行・ペインログに最後の行まで入った"
    else
      fail "${arm}: 閉じた=${gone:+yes} persist.log=${line:+yes} ペインログ=${logged}"
    fi
  else
    if [ -z "$gone" ] && [ -z "$line" ]; then
      pass "${arm}: 修正前の再現 = M2 は ${CLOSE_LIMIT} 秒たっても死んだまま閉じない（persist.log の行も無い）"
    else
      fail "${arm}: 修正前なのに閉じた（${gone:+閉じた} ${line:+persist.log あり}）= 注入 D の場面が成り立っていない"
    fi
  fi
  if pane_alive "$first"; then
    pass "${arm}: 生きている最初のペインは残る"
  else
    fail "${arm}: 生きている最初のペインが閉じた"
  fi

  stop_isolated_gui "$ISOLATED_GUI_PID"
  ISOLATED_GUI_PID=""
  unblock
  tmux_socket_kill "$SOCK_NAME"
  unset TAKO_SOCKET TAKO_TOKEN
}

case "$ARMS" in
  new) run_arm new ;;
  legacy) run_arm legacy TAKO_2985_LEGACY=1 ;;
  both)
    run_arm new
    run_arm legacy TAKO_2985_LEGACY=1
    ;;
  *) echo "不明: ${ARMS}（new / legacy / both）" >&2; exit 2 ;;
esac
echo
echo "PASS ${PASS} / FAIL ${FAIL}"
[ "$FAIL" = 0 ]
