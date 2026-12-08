#!/usr/bin/env bash
# test-close-kill-3109.sh — ペインを閉じたときの器（tmux）の kill の失敗を捨てないかの実経路テスト（#3109）
#
# 隔離 GUI（`TAKO_ISOLATED=1`・器あり = `TAKO_PERSIST=1`・このスクリプト専用の tmux ソケット）の tmux を
# 包み（`TAKO_TMUX_BIN`）、印のファイルがある間だけ `kill-session` を応答させない（= 器のサーバーの詰まりと
# 同じ「上限 5 秒まで応答しない」）。本物の tmux は詰まらせない（包みが kill-session を本物へ渡さないだけ）。
#   ① 修正後: ペインを閉じると persist.log に「要求」→「結果: 失敗（理由）。2 秒後に再試行」→「再試行: も失敗。
#      印を残した」が残り、kill-session は 2 回届き、器は生きたまま、印（<data_dir>/backend-kill-pending/）が残る。
#      閉じなかった隣のペインの器は無傷で印も付かない
#   ② 修正後の再起動（包みは素通し）: 印の器は「復帰」タブへ戻らず、起動時の回収が猶予（1 時間）の外で kill し
#      印が外れる。印の無い生きた器（このスクリプトが同じソケットに立てた孤児）は「復帰」タブへ戻り、kill されない
#   ③ A/B（TAKO_3109_LEGACY=1 = 修正前）: 「要求」の行しか残らず、kill-session は 1 回だけ、印は無く、器は残る。
#      再起動すると閉じたはずのペインの器が「復帰」タブへ戻ってくる
#   ④ 境界: 失敗しない kill（包みは素通し）は「結果: kill した」の 1 行で印は残らない
#
# **本番の GUI / tmux / data dir には一切触らない**（置き場は mktemp 配下。落とすのは自分で起こした GUI と
# 自分の隔離 tmux ソケットだけ）。窓は仮想ディスプレイ（tako-vd）へ出す。
#
# 使い方: bash scripts/test-close-kill-3109.sh
set -uo pipefail

# 本番 tako のペインから回しても CLI が本番の GUI へ繋がないよう、本番が配る env を落とす（#1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL TMUX TAKO_3109_LEGACY TAKO_TMUX_BIN TAKO_ORCHESTRATOR_ROLE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}
check_ge() {
  if [ "$3" -ge "$2" ]; then pass "$1（${3}）"; else fail "$1（${2} 以上のはずが ${3}）"; fi
}

for bin in jq perl zsh tmux; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 4; }
done
REAL_TMUX="$(command -v tmux)"
TMP="$(mktemp -d /tmp/t3109-XXXXXX)"
APP_PID=""
SOCKETS=""
LAUNCHES=0

. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
. "$REPO_ROOT/scripts/lib/tmux-socket.sh"
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1

cleanup() {
  if [ -n "$APP_PID" ]; then stop_isolated_gui "$APP_PID"; fi
  local s
  # 器はソケットファイルまで消す（#2399）
  for s in $SOCKETS; do tmux_socket_kill "$s"; done
  if [ -n "${KEEP:-}" ]; then echo "置き場を残した: $TMP"; else rm -rf "${TMP:?}"; fi
}
trap cleanup EXIT

mkdir -p "$TMP/ctl" "$TMP/zdot"
command cp -f "$TAKO_BIN" "$TMP/ctl/tako"
CLI="$TMP/ctl/tako"
printf '%s\n' 'PS1="[test@host:%1~]\$ "' > "$TMP/zdot/.zshrc"

# tmux の包み: 印（$TMP/hang）がある間だけ kill-session を応答させない（上限 5 秒で打ち切られる）。
# それ以外は本物の tmux へそのまま渡す。kill-session が届いた回数は $TMP/kill-calls へ
WRAP="$TMP/tmux-wrap"
cat > "$WRAP" <<WRAP_EOF
#!/bin/sh
for a in "\$@"; do
  if [ "\$a" = kill-session ]; then
    echo "\$*" >> "$TMP/kill-calls"
    if [ -f "$TMP/hang" ]; then exec sleep 30; fi
  fi
done
exec "$REAL_TMUX" "\$@"
WRAP_EOF
fake_exec_warm "$WRAP"

# 隔離 GUI を起こす（$1 = 腕の dir・残りは GUI へ渡す VAR=VAL）
start_gui() {
  local D="$1"
  shift
  LAUNCHES=$((LAUNCHES + 1))
  launch_isolated_gui "$D/app-$LAUNCHES.log" "SHELL=/bin/zsh" "ZDOTDIR=$TMP/zdot" \
    "TMPDIR=$D/tmpd/" "TAKO_PERSIST=1" "TAKO_TMUX_BIN=$WRAP" "$@" || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui || { fail "隔離 GUI が起動しない"; return 1; }
  "$CLI" autorename off >/dev/null 2>&1
  sleep 2
}
stop_gui() {
  stop_isolated_gui "$APP_PID"
  APP_PID=""
}
alive() { "$REAL_TMUX" -L "$TAKO_TMUX_SOCKET" has-session -t "=$1" 2>/dev/null && echo yes || echo no; }
session_of() { "$CLI" list | jq -r --argjson p "$1" '[.tabs[].panes[] | select(.id == $p) | .tmux_session] | first // ""'; }
# いまの GUI でその器を持つペインの数（「復帰」タブへ戻ったか）
holders() { "$CLI" list | jq -r --arg s "$1" '[.tabs[].panes[] | select(.tmux_session == $s)] | length'; }
kill_calls() { grep -c -- "$1" "$TMP/kill-calls" 2>/dev/null || true; }
# persist.log からその器の行を抜く（pid などの揺れは落とす）
persist_lines() {
  grep -F -- "$2" "$1/data/persist.log" 2>/dev/null \
    | sed -E 's/^\[[^]]*\] //; s/\[pid [0-9]+\]//' || true
}
wait_for_line() {
  local file="$1" needle="$2" tries="${3:-200}" i
  for i in $(seq 1 "$tries"); do
    grep -qF -- "$needle" "$file" 2>/dev/null && return 0
    sleep 0.1
  done
  return 1
}

# ① / ③ の 1 回: GUI を起こし、ペインを 1 枚足して閉じる（包みが kill-session を打ち切らせる）
close_round() {
  local arm="$1" D
  shift
  D="$TMP/$arm"
  mkdir -p "$D/data" "$D/disc" "$D/tmpd"
  export TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
    TAKO_TMUX_SOCKET="t3109-$arm-$$" TAKO_LANG=ja
  SOCKETS="$SOCKETS $TAKO_TMUX_SOCKET"
  case "$TAKO_DATA_DIR" in "$TMP"/*) : ;; *) echo "隔離されていない: $TAKO_DATA_DIR"; exit 1 ;; esac
  start_gui "$D" "$@" || return 1
  FIRST="$("$CLI" list | jq -r '.tabs[0].panes[0].id')"
  KEEP_S="$(session_of "$FIRST")"
  CLOSED="$("$CLI" split --pane "$FIRST")"
  sleep 1
  CLOSED_S="$(session_of "$CLOSED")"
  if [ -z "$KEEP_S" ] || [ -z "$CLOSED_S" ]; then
    fail "[$arm] 器のペインにならない（TAKO_PERSIST=1 が効いていない: '${KEEP_S}' / '${CLOSED_S}'）"
    return 1
  fi
  echo "    （閉じるペイン $CLOSED = 器 $CLOSED_S / 残すペイン $FIRST = 器 ${KEEP_S}）"
  touch "$TMP/hang"
  : > "$TMP/kill-calls"
  "$CLI" close --pane "$CLOSED" --force >/dev/null 2>&1
  check_eq "[$arm] close でペインが消えた" 0 "$(holders "$CLOSED_S")"
}

echo "== ① 修正後: kill が打ち切られる close =="
close_round fixed || exit 1
FIXED_S="$CLOSED_S"
FIXED_KEEP="$KEEP_S"
FIXED_PANE="$CLOSED"
D="$TMP/fixed"
if wait_for_line "$D/data/persist.log" "セッション kill の再試行: pane=$FIXED_PANE" 250; then
  pass "[fixed] 再試行の行が出た"
else
  fail "[fixed] 再試行の行が 25 秒で出ない"
fi
rm -f "${TMP:?}/hang"
persist_lines "$D" "session=$FIXED_S" | sed 's/^/    persist.log: /'
check_eq "[fixed] 「要求」の行" 1 "$(persist_lines "$D" "セッション kill を要求: pane=$FIXED_PANE session=$FIXED_S" | wc -l | tr -dc 0-9)"
check_eq "[fixed] 「結果: 失敗（打ち切り）→ 再試行する」の行" 1 \
  "$(persist_lines "$D" "セッション kill の結果: pane=$FIXED_PANE session=$FIXED_S 失敗（tmux が 5 秒応答しないので打ち切った）。2 秒後に 1 回だけ再試行する" | wc -l | tr -dc 0-9)"
check_eq "[fixed] 「再試行: も失敗・印を残した」の行" 1 \
  "$(persist_lines "$D" "セッション kill の再試行: pane=$FIXED_PANE session=$FIXED_S も失敗（tmux が 5 秒応答しないので打ち切った）。閉じたのに残っている器の印を残した" | wc -l | tr -dc 0-9)"
check_eq "[fixed] kill-session は 2 回届いた（1 回 + 再試行 1 回）" 2 "$(kill_calls "$FIXED_S")"
check_eq "[fixed] 器は生きたまま（kill できていない）" yes "$(alive "$FIXED_S")"
MARK="$D/data/backend-kill-pending/$FIXED_S.json"
check_eq "[fixed] 印が残った" yes "$([ -f "$MARK" ] && echo yes || echo no)"
check_eq "[fixed] 印のサーバーと理由" "t3109-fixed-$$|tmux が 5 秒応答しないので打ち切った" \
  "$(jq -r '"\(.socket)|\(.reason)"' "$MARK" 2>/dev/null)"
check_eq "[fixed] tako tmux list の left_after_close" true \
  "$("$CLI" tmux list --socket "$TAKO_TMUX_SOCKET" | jq -r --arg s "$FIXED_S" '[.sessions[] | select(.name == $s) | .left_after_close] | first')"
check_eq "[fixed] 残したペインの器は無傷" yes "$(alive "$FIXED_KEEP")"
check_eq "[fixed] 残したペインの器に印は無い" no "$([ -f "$D/data/backend-kill-pending/$FIXED_KEEP.json" ] && echo yes || echo no)"
check_eq "[fixed] 残したペインの left_after_close" false \
  "$("$CLI" tmux list --socket "$TAKO_TMUX_SOCKET" | jq -r --arg s "$FIXED_KEEP" '[.sessions[] | select(.name == $s) | .left_after_close] | first')"

echo
echo "== ④ 境界: 失敗しない kill =="
OK_PANE="$("$CLI" split --pane "$FIRST")"
sleep 1
OK_S="$(session_of "$OK_PANE")"
"$CLI" close --pane "$OK_PANE" --force >/dev/null 2>&1
if wait_for_line "$D/data/persist.log" "セッション kill の結果: pane=$OK_PANE session=$OK_S kill した" 100; then
  pass "[fixed] 失敗しない kill は「結果: kill した」"
else
  fail "[fixed] 失敗しない kill の結果の行が出ない"
fi
check_eq "[fixed] 失敗しない kill は再試行しない" 0 "$(persist_lines "$D" "セッション kill の再試行: pane=$OK_PANE" | wc -l | tr -dc 0-9)"
check_eq "[fixed] 失敗しない kill の器は消えた" no "$(alive "$OK_S")"
check_eq "[fixed] 失敗しない kill の印は残らない" no "$([ -f "$D/data/backend-kill-pending/$OK_S.json" ] && echo yes || echo no)"
stop_gui

echo
echo "== ② 修正後の再起動: 印の器だけを回収する =="
# 印の無い生きた器（孤児）を同じソケットに立てる（直近に動いた = 猶予の内側）
FREE_S="tako-3109free$$"
"$REAL_TMUX" -L "$TAKO_TMUX_SOCKET" new-session -d -s "$FREE_S" "exec sleep 600"
check_eq "[fixed] 印の無い孤児を立てた" yes "$(alive "$FREE_S")"
start_gui "$D" || exit 1
if wait_for_line "$D/data/persist.log" "閉じたのに残っている器 ${FIXED_S}（pane=${FIXED_PANE}）を回収で kill した" 150; then
  pass "[fixed] 起動時の回収が印の器を kill した"
else
  fail "[fixed] 起動時の回収の行が出ない"
fi
grep -F -e "閉じたのに残っている器" -e "tmux cleanup: 起動時" -e "orphan 自動復帰" "$D/data/persist.log" \
  | sed -E 's/^\[[^]]*\] //; s/^/    persist.log: /'
check_eq "[fixed] 印の器は消えた" no "$(alive "$FIXED_S")"
check_eq "[fixed] 印は外れた" no "$([ -f "$MARK" ] && echo yes || echo no)"
check_eq "[fixed] 印の器は「復帰」タブへ戻らない" 0 "$(holders "$FIXED_S")"
check_eq "[fixed] 印の器は復帰させないと残す" 1 \
  "$(persist_lines "$D" "orphan 自動復帰: 閉じたのに残っている器 1 件は復帰させない" | wc -l | tr -dc 0-9)"
check_eq "[fixed] 印の無い生きた器は kill されない" yes "$(alive "$FREE_S")"
check_eq "[fixed] 印の無い生きた器は「復帰」タブへ戻る（従来どおり）" 1 "$(holders "$FREE_S")"
check_eq "[fixed] 残したペインの器は無傷" yes "$(alive "$FIXED_KEEP")"
stop_gui

echo
echo "== ③ A/B（TAKO_3109_LEGACY=1 = 修正前） =="
close_round legacy TAKO_3109_LEGACY=1 || exit 1
LEGACY_S="$CLOSED_S"
LEGACY_PANE="$CLOSED"
D="$TMP/legacy"
# 修正前は打ち切り 1 回（5 秒）で終わる。再試行の分まで待っても行が増えないことを見る
sleep 14
rm -f "${TMP:?}/hang"
persist_lines "$D" "session=$LEGACY_S" | sed 's/^/    persist.log: /'
check_eq "[legacy] 「要求」の行だけ" 1 "$(persist_lines "$D" "session=$LEGACY_S" | wc -l | tr -dc 0-9)"
check_eq "[legacy] 結果の行は無い" 0 "$(persist_lines "$D" "セッション kill の結果: pane=$LEGACY_PANE" | wc -l | tr -dc 0-9)"
check_eq "[legacy] kill-session は 1 回だけ" 1 "$(kill_calls "$LEGACY_S")"
check_eq "[legacy] 器は生きたまま" yes "$(alive "$LEGACY_S")"
check_eq "[legacy] 印は無い" no "$([ -n "$(command ls -A "$D/data/backend-kill-pending" 2>/dev/null)" ] && echo yes || echo no)"
stop_gui
start_gui "$D" TAKO_3109_LEGACY=1 || exit 1
sleep 3
check_eq "[legacy] 再起動で閉じたはずのペインの器が「復帰」タブへ戻ってくる（修正前の症状）" 1 "$(holders "$LEGACY_S")"
check_eq "[legacy] 器は生きたまま" yes "$(alive "$LEGACY_S")"
stop_gui

echo
echo "PASS $PASS / FAIL $FAIL"
[ "$FAIL" -eq 0 ]
