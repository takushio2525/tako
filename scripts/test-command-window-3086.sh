#!/usr/bin/env bash
# test-command-window-3086.sh — 人の打ったスラッシュコマンドの窓を AI の問いとして返さないことの
# 実経路テスト（#3086）
#
# 隔離した data / HOME / tmux で**実 tako-app** を立て、claude の画面の形を描く偽の claude
# （`scripts/lib/fake-agent-login-3086.sh`。API へは繋がない・本物の認証に触らない・窓の中で受けた
# キーを記録するだけ）へ `tako send --pane N "/login"` を送り、窓が開いた状態で
#   ① `tako read` の `[choice_dialog]` の 1 行（MCP の read_pane の choice_dialog と同じ値）
#   ② `tako orchestrator respond --pane N`（choice 省略 = 下見。キーは送らない）の kind / 推奨 / 開いたコマンド
#   ③ `tako orchestrator watch --pane N` の WORKER_DIALOG の行（窓でも黙らず、窓だと分かる）
#   ④ 窓の間の `tako send --key 1`（断る = 窓の選択を確定させない）と `--key Escape`（通る = 閉じるだけ）
#   ⑤ 窓を開き直して `tako orchestrator respond --pane N --choice 2`（意図して選ぶ道は残る）
# を、修正後と修正前の腕（`TAKO_3086_LEGACY=1`。検証プロセスでだけ効く）の 2 回で測って並べる。
#
# **本番の tako / 設定には一切触らない**（data / HOME は mktemp 配下、tmux は腕ごとの専用ソケット、
# 落とすのは自分で起こした pid だけ）。窓は常設の仮想ディスプレイ（tako-vd）へ出る（#1141）。
# 本物の claude は起こさない。**CI には登録しない**（実 GUI を立てる）。CI 側の担保は
# `tests/issue3086_command_window.rs`・`orchestrator/wait.rs` / `dispatch.rs` / `remote.rs` の #3086 のテスト。
#
# 使い方: bash scripts/test-command-window-3086.sh
set -uo pipefail
# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  TAKO_BACKEND_SOCKET TAKO_CLI TAKO_3086_LEGACY

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$REPO_ROOT/scripts/lib/tmux-socket.sh"
FAKE="$REPO_ROOT/scripts/lib/fake-agent-login-3086.sh"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}

TMP="$(mktemp -d /tmp/tako-3086-XXXXXX)"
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
  for i in $(seq 1 60); do
    [[ "$(T read --pane "$pane")" == *"$needle"* ]] && return 0
    sleep 0.25
  done
  return 1
}

# 記録の行数（偽の claude が窓の中で受けたキー）
count() { grep -c "^$1 $2\$" "$3" 2>/dev/null || true; }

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
  export TAKO_TMUX_SOCKET="tako-3086-$arm-$$"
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

  # 窓を開く（人が打ったのと同じ = 改行つきの送信）
  T send --pane "$pane" "/login" >/dev/null
  if ! wait_screen "$pane" "Select login method"; then
    echo "  /login の窓が描かれない"; T read --pane "$pane" | tail -12
    exit 1
  fi
  T read --pane "$pane" > "$d/screen.txt"

  # ① tako read の [choice_dialog] の 1 行
  echo "read=$(T read --pane "$pane" | grep '^\[choice_dialog\] ' | tail -1)" >> "$d/result"

  # ② respond の下見（キーは送らない）
  local preview
  preview="$(T orchestrator respond --pane "$pane")"
  printf '%s\n' "$preview" > "$d/preview.json"
  echo "preview.kind=$(printf '%s' "$preview" | jqv .kind)" >> "$d/result"
  echo "preview.action=$(printf '%s' "$preview" | jqv .recommended_action)" >> "$d/result"
  echo "preview.slash_command=$(printf '%s' "$preview" | jqv .slash_command)" >> "$d/result"
  echo "preview.options=$(printf '%s' "$preview" | jqv '.options | length')" >> "$d/result"
  echo "preview.chose=$(count "$arm" "CHOSE [0-9]" "$log")" >> "$d/result"

  # ③ watch（idle の worker が窓で止まった = WORKER_DIALOG を出して終わる）
  T orchestrator watch --pane "$pane" --timeout 40 > "$d/watch.txt"
  echo "watch.head=$(grep -m1 '^WORKER_' "$d/watch.txt")" >> "$d/result"
  echo "watch.command=$(grep -m1 '^  command: ' "$d/watch.txt" | sed 's/^  command: //')" >> "$d/result"
  echo "watch.action=$(grep -m1 '^  action: ' "$d/watch.txt" | sed 's/^  action: //')" >> "$d/result"
  echo "watch.close=$(grep -c '^  close: ' "$d/watch.txt")" >> "$d/result"

  # ④ 窓の間の keys: 番号は断る（選択が確定しない）・Escape は修正後だけ通る
  local out rc
  out="$(T send --pane "$pane" --key 1)"; rc=$?
  printf '%s\n' "$out" > "$d/key1.txt"
  echo "key1.rc=$rc" >> "$d/result"
  out="$(T send --pane "$pane" --key Escape)"; rc=$?
  printf '%s\n' "$out" > "$d/escape.txt"
  echo "escape.rc=$rc" >> "$d/result"
  # Escape が届けば偽の claude が窓を閉じて `Login interrupted` を書く。届かなければ窓のまま
  if [ "$rc" -eq 0 ]; then
    wait_screen "$pane" "Login interrupted" || true
  else
    sleep 2
  fi
  echo "escape.logged=$(count "$arm" ESCAPE "$log")" >> "$d/result"
  echo "keys.chose_after_keys=$(count "$arm" "CHOSE [0-9]" "$log")" >> "$d/result"

  # ⑤ 意図して選ぶ道: 窓が閉じていれば開き直し、番号を明示して respond する
  if ! [[ "$(T read --pane "$pane")" == *"Select login method"* ]]; then
    T send --pane "$pane" "/login" >/dev/null
    wait_screen "$pane" "Select login method" || { echo "  窓を開き直せない"; exit 1; }
  fi
  local answered
  answered="$(T orchestrator respond --pane "$pane" --choice 2)"
  printf '%s\n' "$answered" > "$d/respond.json"
  echo "respond.responded=$(printf '%s' "$answered" | jqv .responded)" >> "$d/result"
  echo "respond.kind=$(printf '%s' "$answered" | jqv .kind)" >> "$d/result"
  for x in $(seq 1 20); do
    [ "$(count "$arm" "CHOSE 2" "$log")" -ge 1 ] && break
    sleep 0.25
  done
  echo "respond.chose2=$(count "$arm" "CHOSE 2" "$log")" >> "$d/result"
  grep '\[dialog-respond\]' "$TAKO_DATA_DIR/persist.log" > "$d/respond-audit.log" 2>/dev/null || true
  echo "respond.audit=$(sed -n 's/.* kind=\([a-z_]*\) choice=.*/\1/p' "$d/respond-audit.log" | tail -1)" >> "$d/result"
  /bin/cp -f "$log" "$d/fake-final.log"

  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

val() { sed -n "s/^$2=//p" "$TMP/$1/result" | tail -1; }

run_arm fixed
run_arm legacy TAKO_3086_LEGACY=1

echo
echo "== 窓の画面（修正後の腕の tako read。偽の claude が描いた Claude Code 2.1.323 の /login の形）=="
sed 's/^/    /' "$TMP/fixed/screen.txt" | tail -16
echo
echo "== 結果（修正後 / 修正前 TAKO_3086_LEGACY=1）=="
for key in read preview.kind preview.action preview.slash_command preview.options preview.chose \
  watch.head watch.command watch.action watch.close key1.rc escape.rc escape.logged \
  keys.chose_after_keys respond.responded respond.kind respond.chose2 respond.audit; do
  printf '  %-24s %s\n  %-24s %s\n' "$key" "$(val fixed "$key")" "" "$(val legacy "$key")"
done
echo
echo "== 修正後の腕の watch の出力 =="
sed 's/^/    /' "$TMP/fixed/watch.txt"
echo "== 修正後の腕の --key 1 の断り =="
sed 's/^/    /' "$TMP/fixed/key1.txt"

echo
echo "== 判定 =="
check_eq "修正後: read の choice_dialog が窓の印を出す" \
  "[choice_dialog] kind=command_window action=needs_human options=3 slash_command=/login" "$(val fixed read)"
check_eq "修正後: respond の下見は kind=command_window" command_window "$(val fixed preview.kind)"
check_eq "修正後: respond の下見は needs_human（respond を勧めない）" needs_human "$(val fixed preview.action)"
check_eq "修正後: 下見は開いたコマンドを返す" /login "$(val fixed preview.slash_command)"
check_eq "修正後: 下見は選択肢を返し続ける" 3 "$(val fixed preview.options)"
check_eq "下見はキーを送らない" 0 "$(val fixed preview.chose)"
check_eq "修正後: watch は黙らず WORKER_DIALOG（command_window）を出す" \
  "WORKER_DIALOG: tako:$(val fixed pane) (command_window)" "$(val fixed watch.head)"
check_eq "修正後: watch の command: 行" /login "$(val fixed watch.command)"
check_eq "修正後: watch の action: 行" needs_human "$(val fixed watch.action)"
check_eq "修正後: watch の close: 行" 1 "$(val fixed watch.close)"
if [ "$(val fixed key1.rc)" != 0 ]; then pass "修正後: 窓の間の --key 1 は断る"; else fail "修正後: --key 1 が通った"; fi
check_eq "修正後: 窓の間の --key Escape は通る" 0 "$(val fixed escape.rc)"
check_eq "修正後: Escape が偽の claude に届き窓が閉じた" 1 "$(val fixed escape.logged)"
check_eq "修正後: keys の間に選択は確定していない" 0 "$(val fixed keys.chose_after_keys)"
check_eq "修正後: 番号を明示した respond は選べる（意図して選ぶ道）" true "$(val fixed respond.responded)"
check_eq "修正後: respond で 2 が確定した" 1 "$(val fixed respond.chose2)"
check_eq "修正後: 監査記録の kind" command_window "$(val fixed respond.audit)"
check_eq "修正前: read は select / respond（= #3086 の症状）" \
  "[choice_dialog] kind=select action=respond options=3" "$(val legacy read)"
check_eq "修正前: 下見は select" select "$(val legacy preview.kind)"
check_eq "修正前: 下見は respond を勧める" respond "$(val legacy preview.action)"
check_eq "修正前: watch は WORKER_DIALOG（select）" \
  "WORKER_DIALOG: tako:$(val legacy pane) (select)" "$(val legacy watch.head)"
if [ "$(val legacy escape.rc)" != 0 ]; then pass "修正前: 窓の間の --key Escape も断る"; else fail "修正前: Escape が通った（A/B が効いていない）"; fi
check_eq "修正前: Escape は届いていない" 0 "$(val legacy escape.logged)"
echo
echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
