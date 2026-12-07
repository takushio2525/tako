#!/usr/bin/env bash
# test-command-window-send-3087.sh — 選択肢として読めないスラッシュコマンドの窓の間に字も Enter も
# 入れないことの実経路テスト（#3087）
#
# 隔離した data / HOME / tmux で**実 tako-app** を立て、claude の画面の形を描く偽の claude
# （`scripts/lib/fake-agent-window-3087.sh`。API へは繋がない・窓の中で受けたキーを記録するだけ）へ:
#   ① `/hooks`（エコーが見える窓・choice_dialog は null）を開き、`tako read` の `[input_status]`・
#      窓の間の `tako send --pane N "hello"`（入口で断る）・13 秒待って窓に何も入らないこと・
#      `--key Escape` で閉じた直後の送信が届くこと
#   ② `/theme`（エコーが画面の上へ流れた背の高い窓 = #3086 の窓の検知に載らない形）を開く送信と
#      `hello` を続けて送り（窓が送信の途中で開く）、窓の間は送達フローが待って窓に何も入らないこと・
#      `tako read` の delivery が待ちの理由 command_window を出すこと・Escape で閉じたら届くこと
# を、修正後と修正前の腕（`TAKO_3087_LEGACY=1`。検証プロセスでだけ効く）の 2 回で測って並べる。
#
# **本番の tako / 設定には一切触らない**（data / HOME は mktemp 配下、tmux は腕ごとの専用ソケット、
# 落とすのは自分で起こした pid だけ）。窓は常設の仮想ディスプレイ（tako-vd）へ出る（#1141）。
# 本物の claude は起こさない。**CI には登録しない**（実 GUI を立てる）。CI 側の担保は
# `tests/issue3087_command_window_send.rs` と `dispatch.rs` の `issue3087_*`。
#
# 使い方: bash scripts/test-command-window-send-3087.sh
set -uo pipefail
# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  TAKO_BACKEND_SOCKET TAKO_CLI TAKO_3087_LEGACY

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$REPO_ROOT/scripts/lib/tmux-socket.sh"
FAKE="$REPO_ROOT/scripts/lib/fake-agent-window-3087.sh"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}

TMP="$(mktemp -d /tmp/tako-3087-XXXXXX)"
APP_PID=""
SOCKETS=()
cleanup() {
  stop_isolated_gui "$APP_PID"
  local s
  for s in ${SOCKETS[@]+"${SOCKETS[@]}"}; do
    tmux_socket_kill "$s"
  done
  rm -rf "${TMP:?}"
}
trap cleanup EXIT

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# ビルドは HOME を差し替える前に（後だとツールチェーンを一時 HOME へ取り直す）
isolated_gui_bins || exit 1

# --- 隔離した環境 -------------------------------------------------------------
export HOME="$TMP/home"
mkdir -p "$HOME"
printf "PROMPT='tako %%1~ %%%% '\nRPROMPT=''\n" > "$HOME/.zshrc"
export TAKO_ISOLATED=1

T() { iso_cli "$@" 2>&1; }
jqv() { jq -r "$1" 2>/dev/null; }

# 画面に字が出るまで待つ（状態で待つ。固定の sleep にしない）
wait_screen() {
  local pane="$1" needle="$2" i
  for i in $(seq 1 80); do
    [[ "$(T read --pane "$pane")" == *"$needle"* ]] && return 0
    sleep 0.25
  done
  return 1
}

# 記録の行数（偽の claude が受けたもの）
count() { grep -c "^$1 $2\$" "$3" 2>/dev/null || true; }
# 窓の中で受けたキー（字・ペースト・Enter・選択の確定）の行数
window_keys() { grep -cE "^$1 (WINDOW_KEY |CHOSE )" "$2" 2>/dev/null || true; }

# 記録に行が現れるまで待つ（最大 $3 × 0.25 秒）
wait_log() {
  local pattern="$1" log="$2" tries="${3:-80}" i
  for i in $(seq 1 "$tries"); do
    grep -q "$pattern" "$log" 2>/dev/null && return 0
    sleep 0.25
  done
  return 1
}

# 1 回ぶん（腕）を測る。結果は $TMP/<腕>/result へ `キー=値` で書く
run_arm() {
  local arm="$1" d
  shift
  d="$TMP/$arm"
  export TAKO_DATA_DIR="$d/data"
  export TAKO_DISCOVERY_DIR="$d/disc"
  export TAKO_ORCHESTRATOR_DIR="$d/orch"
  export TAKO_SESSIONS_FILE="$d/sessions.yaml"
  export TAKO_PANE_LOG_DIR="$d/panelogs"
  export TAKO_WORKERS_FILE="$d/workers.yaml"
  # 腕ごとに器の置き場を分ける（2 回目が前の器を拾わない）
  export TAKO_TMUX_SOCKET="tako-3087-$arm-$$"
  SOCKETS+=("$TAKO_TMUX_SOCKET")
  mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR"
  local x
  for x in "$HOME" "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR"; do
    case "$x" in
      "$TMP"/*) : ;;
      *) echo "隔離されていないディレクトリ: $x"; exit 1 ;;
    esac
  done
  printf '{"auto_rename": false}\n' > "$TAKO_DATA_DIR/settings.json"
  local log="$d/fake.log"
  : > "$log"
  : > "$d/result"

  echo "== [$arm] 隔離 GUI を起こす =="
  launch_isolated_gui "$d/app.log" "$@" || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$d/app.log" || exit 1
  local tabs
  tabs="$(T list | jqv '.tabs | length')"
  if [ "$tabs" != "1" ]; then
    echo "繋がった先が隔離インスタンスではない（タブ ${tabs} 枚）。中止する。"; exit 1
  fi

  # 偽の claude を自分のタブの右側の大きなペインで立てる
  local base pane
  base="$(T tab new --title "fake-$arm" | jqv .pane)"
  pane="$(T split --pane "$base" --right --ratio 0.75 -- /bin/bash "$FAKE" "$arm" "$log" | tr -dc '0-9')"
  if [ -z "$pane" ] || ! wait_screen "$pane" "fake claude"; then
    echo "  偽の claude が描かれない"; T read --pane "${pane:-0}" | tail -8
    exit 1
  fi
  echo "pane=$pane" >> "$d/result"

  # ---- ① /hooks（エコーが見える窓・選択肢として読めない）----
  T send --pane "$pane" "/hooks" >/dev/null
  if ! wait_screen "$pane" "Enter to view"; then
    echo "  /hooks の窓が描かれない"; T read --pane "$pane" | tail -12
    exit 1
  fi
  T read --pane "$pane" > "$d/hooks-screen.txt"
  # read の [input_status] と [choice_dialog] の行（MCP の read_pane と同じ値）
  echo "hooks.input_status=$(T read --pane "$pane" | grep '^\[input_status\]' | tail -1)" >> "$d/result"
  echo "hooks.choice_dialog=$(T read --pane "$pane" | grep -c '^\[choice_dialog\]')" >> "$d/result"
  local out rc
  out="$(T send --pane "$pane" "hello")"; rc=$?
  printf '%s\n' "$out" > "$d/hooks-send.txt"
  echo "hooks.send.rc=$rc" >> "$d/result"
  # 修正前は 2 秒で貼り・10 秒で Enter（反映を確かめられずに打ち切る）。それより長く待って窓の中を数える
  sleep 13
  echo "hooks.window_keys=$(window_keys "$arm" "$log")" >> "$d/result"
  grep -E "^$arm (WINDOW_KEY|CHOSE)" "$log" > "$d/hooks-window-keys.txt" || true
  # Escape で閉じる（窓の間でも通る）→ 閉じた直後の送信は届く
  out="$(T send --pane "$pane" --key Escape)"; rc=$?
  echo "hooks.escape.rc=$rc" >> "$d/result"
  # 偽の claude は単独の ESC を 1 秒待って見分ける。会話に元からある「Settings dialog dismissed」と
  # 取り違えないよう、閉じた後の行と記録で待つ
  wait_screen "$pane" "Hooks dialog dismissed" || true
  wait_log "^$arm ESCAPE\$" "$log" || true
  echo "hooks.escape.logged=$(count "$arm" ESCAPE "$log")" >> "$d/result"
  T send --pane "$pane" "after-hooks" >/dev/null
  wait_log "^$arm SUBMIT after-hooks\$" "$log" || true
  echo "hooks.after_close=$(count "$arm" "SUBMIT after-hooks" "$log")" >> "$d/result"

  # ---- ② /theme（エコーが画面の上へ流れた背の高い窓）を開く送信と hello を続けて送る ----
  local before
  before="$(window_keys "$arm" "$log")"
  T send --pane "$pane" "/theme" > "$d/theme-open.txt"
  out="$(T send --pane "$pane" "hello-theme")"; rc=$?
  printf '%s\n' "$out" > "$d/theme-send.txt"
  echo "theme.send.rc=$rc" >> "$d/result"
  if ! wait_screen "$pane" "Choose the text style"; then
    # 修正前は hello-theme が窓へ入って Enter でテーマが決まり、窓がすぐ閉じることがある
    echo "  （/theme の窓が見えないうちに閉じた）" >> "$d/result"
  fi
  echo "theme.input_status=$(T read --pane "$pane" | grep '^\[input_status\]' | tail -1)" >> "$d/result"
  sleep 13
  T read --pane "$pane" > "$d/theme-read.txt" 2>&1
  echo "theme.delivery=$(grep -o 'command_window' "$d/theme-read.txt" | head -1)" >> "$d/result"
  echo "theme.window_keys=$(( $(window_keys "$arm" "$log") - before ))" >> "$d/result"
  echo "theme.chose=$(count "$arm" "CHOSE theme" "$log")" >> "$d/result"
  echo "theme.submit_before_close=$(count "$arm" "SUBMIT hello-theme" "$log")" >> "$d/result"
  # Escape で閉じると、待っていた hello-theme が入力欄へ届く
  if [[ "$(T read --pane "$pane")" == *"Choose the text style"* ]]; then
    T send --pane "$pane" --key Escape >/dev/null
    wait_screen "$pane" "Theme picker dismissed" || true
  fi
  wait_log "^$arm SUBMIT hello-theme\$" "$log" 60 || true
  echo "theme.submit_after_close=$(count "$arm" "SUBMIT hello-theme" "$log")" >> "$d/result"
  /bin/cp -f "$log" "$d/fake-final.log"

  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

val() { sed -n "s/^$2=//p" "$TMP/$1/result" | tail -1; }

run_arm fixed
run_arm legacy TAKO_3087_LEGACY=1

echo
echo "== /hooks の窓の画面（修正後の腕の tako read。偽の claude が描いた Claude Code 2.1.323 の形）=="
sed 's/^/    /' "$TMP/fixed/hooks-screen.txt" | tail -14
echo
echo "== 結果（修正後 / 修正前 TAKO_3087_LEGACY=1）=="
for key in hooks.input_status hooks.choice_dialog hooks.send.rc hooks.window_keys hooks.escape.rc \
  hooks.escape.logged hooks.after_close theme.send.rc theme.input_status theme.delivery \
  theme.window_keys theme.chose theme.submit_before_close theme.submit_after_close; do
  printf '  %-28s %s\n  %-28s %s\n' "$key" "$(val fixed "$key")" "" "$(val legacy "$key")"
done
echo
echo "== 修正後の腕の /hooks の間の send の断り =="
sed 's/^/    /' "$TMP/fixed/hooks-send.txt"
echo "== 修正後の腕の /theme の間の read（delivery の行）=="
grep -i 'delivery\|command_window' "$TMP/fixed/theme-read.txt" | sed 's/^/    /' | head -5
echo "== 修正前の腕の窓の中のキー（/hooks）=="
sed 's/^/    /' "$TMP/legacy/hooks-window-keys.txt"
echo "== 偽の claude の記録（修正後 / 修正前）=="
sed 's/^/    /' "$TMP/fixed/fake-final.log"
echo "    --"
sed 's/^/    /' "$TMP/legacy/fake-final.log"

echo
echo "== 判定 =="
check_eq "修正後: /hooks の窓の間の read は input_status を出さない" "" "$(val fixed hooks.input_status)"
check_eq "前提: /hooks の窓は choice_dialog が null" 0 "$(val fixed hooks.choice_dialog)"
if [ "$(val fixed hooks.send.rc)" != 0 ]; then pass "修正後: /hooks の窓の間の send は断る"; else fail "修正後: /hooks の間の send が通った"; fi
if grep -q -- "--key Escape" "$TMP/fixed/hooks-send.txt"; then pass "修正後: 断りが Esc で閉じる案内を出す"; else fail "修正後: 断りに閉じ方の案内が無い"; fi
check_eq "修正後: /hooks の窓に字も Enter も入らない" 0 "$(val fixed hooks.window_keys)"
check_eq "修正後: 窓の間の --key Escape は通る" 0 "$(val fixed hooks.escape.rc)"
check_eq "修正後: Escape が届き窓が閉じた" 1 "$(val fixed hooks.escape.logged)"
check_eq "修正後: 窓を閉じた直後の送信は届く" 1 "$(val fixed hooks.after_close)"
check_eq "修正後: /theme の窓が開く前の send は入口を通る（積む）" 0 "$(val fixed theme.send.rc)"
check_eq "修正後: /theme の窓の間の read は input_status を出さない" "" "$(val fixed theme.input_status)"
check_eq "修正後: 送達フローは command_window で待つ" command_window "$(val fixed theme.delivery)"
check_eq "修正後: /theme の窓に字も Enter も入らない" 0 "$(val fixed theme.window_keys)"
check_eq "修正後: テーマは決まっていない" 0 "$(val fixed theme.chose)"
check_eq "修正後: 窓の間は届いていない" 0 "$(val fixed theme.submit_before_close)"
check_eq "修正後: 窓を閉じたら待っていた送信が届く" 1 "$(val fixed theme.submit_after_close)"
if [ -n "$(val legacy hooks.input_status)" ]; then pass "修正前: /hooks の窓の行を input_status に出す（= #3087 の症状）"; else fail "修正前: input_status が出ない（A/B が効いていない）"; fi
check_eq "修正前: /hooks の窓の間の send を断らない" 0 "$(val legacy hooks.send.rc)"
if [ "$(val legacy hooks.window_keys)" -ge 1 ] 2>/dev/null; then pass "修正前: /hooks の窓に字か Enter が入る（= #3087 の症状）"; else fail "修正前: 窓に入っていない（A/B が効いていない）"; fi
if [ "$(val legacy theme.window_keys)" -ge 1 ] 2>/dev/null; then pass "修正前: /theme の窓に字か Enter が入る（= #3087 の症状）"; else fail "修正前: /theme の窓に入っていない"; fi
echo
echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
