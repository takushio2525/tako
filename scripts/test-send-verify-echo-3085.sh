#!/usr/bin/env bash
# test-send-verify-echo-3085.sh — 改行つきのスラッシュコマンドの送信の後の送達確認が、開いた窓へ
# Enter を打ち込まないことの実経路テスト（#3085）
#
# 隔離した data / HOME / tmux で**実 tako-app** を立て、claude の画面の形を描く偽の claude
# （`scripts/lib/fake-agent-slash-3085.sh`。API へは繋がない・窓の中で受けたキーを記録するだけ）へ
# `tako send --pane N "/resume"` を送り、
#   ① GUI の送達フロー: `/resume`・`/login` の Paste code の画面・窓が遅れて描かれる `/resume` の
#      3 つで、窓の中の Enter が 0 回・`delivery` が「届いた」（delivered）で決着する
#   ② 対照: 本当に Enter を取りこぼした `/compact`（偽の claude が最初の Enter を捨てる）は送り直して届く
#   ③ 器越しの送達（`--tmux-session`。ペインが GUI に無い経路 = `deliver_via_tmux`）も ① と同じ
#   ④ persist.log の「送達フロー:」行の決着
# を、修正後と修正前の腕（`TAKO_3085_LEGACY=1`。検証プロセスでだけ効く）の 2 回で測って並べる。
# 修正前の腕は ① ③ で窓へ Enter が入る（= #3085 の症状）ことを確かめる。
#
# **本番の tako / 設定には一切触らない**（data / HOME は mktemp 配下、tmux は腕ごとの専用ソケット、
# 落とすのは自分で起こした pid だけ）。窓は常設の仮想ディスプレイ（tako-vd）へ出る（#1141）。
# 本物の claude は起こさない。**CI には登録しない**（実 GUI を立てる）。CI 側の担保は
# `claude_tui.rs` の `issue3085_tests`・`issue3085_send_verify_echo_e2e.rs`（器越しの実キー）・番犬。
#
# 使い方: bash scripts/test-send-verify-echo-3085.sh
set -uo pipefail
# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  TAKO_BACKEND_SOCKET TAKO_CLI TAKO_3085_LEGACY

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$REPO_ROOT/scripts/lib/tmux-socket.sh"
FAKE="$REPO_ROOT/scripts/lib/fake-agent-slash-3085.sh"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}

TMP="$(mktemp -d /tmp/tako-3085-XXXXXX)"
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

# 偽の claude を自分のタブの右側の大きなペインで立てる
spawn_fake() {
  local mode="$1" name="$2" log="$3" base
  base="$(T tab new --title "$name" | jqv .pane)"
  T split --pane "$base" --right --ratio 0.75 -- /bin/bash "$FAKE" "$mode" "$name" "$log" | tr -dc '0-9'
}

# 偽の claude が入力欄を描くまで待つ（描く前に送ると送達フローが入力欄待ちで止まる）
wait_drawn() {
  local pane="$1" i out
  for i in $(seq 1 50); do
    out="$(T read --pane "$pane")"
    [[ "$out" == *"fake claude"* ]] && return 0
    sleep 0.2
  done
  return 1
}

# 送達の決着（delivered / gave_up）を待って `状態/顛末` を返す。
# CLI の read は本文を stdout、送達の顛末を stderr の `[delivery] state=… outcome=…` の 1 行で出す（#1259）
wait_delivery() {
  local pane="$1" got="" line i
  for i in $(seq 1 60); do
    line="$(T read --pane "$pane" | grep '^\[delivery\] ' | tail -1)"
    got="none"
    if [ -n "$line" ]; then
      got="$(printf '%s\n' "$line" | sed -n 's/^\[delivery\] state=\([a-z_]*\).*/\1/p')/$(printf '%s\n' "$line" | sed -n 's/.* outcome=\([a-z_]*\).*/\1/p')"
    fi
    case "$got" in delivered/* | gave_up/*) break ;; esac
    sleep 0.5
  done
  echo "$got"
}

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
  export TAKO_TMUX_SOCKET="tako-3085-$arm-$$"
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

  echo "== [$arm] 隔離 GUI を起こす =="
  launch_isolated_gui "$d/app.log" "$@" || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$d/app.log" || exit 1
  local tabs
  tabs="$(T list | jqv '.tabs | length')"
  if [ "$tabs" != "1" ]; then
    echo "繋がった先が隔離インスタンスではない（タブ ${tabs} 枚）。中止する。"; exit 1
  fi

  # ① ② GUI の送達フロー
  local mode name pane cmd
  : > "$d/result"
  for mode in resume login slow drop; do
    name="gui-$mode"
    pane="$(spawn_fake "$mode" "$name" "$log")"
    if [ -z "$pane" ] || ! wait_drawn "$pane"; then
      echo "  偽の claude（${name}）が描かれない"; T read --pane "${pane:-0}" | tail -8
      exit 1
    fi
    case "$mode" in
      resume | slow) cmd="/resume" ;;
      login) cmd="/login" ;;
      drop) cmd="/compact" ;;
    esac
    T send --pane "$pane" "$cmd" >/dev/null
    echo "$name.pane=$pane" >> "$d/result"
    echo "$name.delivery=$(wait_delivery "$pane")" >> "$d/result"
  done

  # ③ 器越し（ペインが GUI に無い = `--tmux-session` の経路）
  local session="fake3085"
  tmux -L "$TAKO_TMUX_SOCKET" -f /dev/null new-session -d -s "$session" -x 110 -y 30 \
    "/bin/bash '$FAKE' resume tmux-resume '$log'"
  local screen
  for x in $(seq 1 50); do
    screen="$(tmux -L "$TAKO_TMUX_SOCKET" capture-pane -p -t "$session" 2>/dev/null)"
    [[ "$screen" == *"fake claude"* ]] && break
    sleep 0.2
  done
  T send --pane 999999 --tmux-session "$session" "/resume" >/dev/null
  # 器越しは背景のスレッドで走り、顛末は persist.log の `session=` の行に出る
  for x in $(seq 1 40); do
    grep -q "送達フロー: pane=- .*session=$session" "$TAKO_DATA_DIR/persist.log" 2>/dev/null && break
    sleep 0.5
  done
  echo "tmux-resume.delivery=$(grep "送達フロー: pane=- .*session=$session" "$TAKO_DATA_DIR/persist.log" | tail -1 | sed -n 's/.*状態=\([a-z_]*\).*顛末=\([a-z_]*\).*/\1\/\2/p')" >> "$d/result"
  # 送り直しの最後のキーが偽の claude に届くのを待つ
  sleep 1

  for name in gui-resume gui-login gui-slow gui-drop tmux-resume; do
    echo "$name.window_enter=$(count "$name" "WINDOW_KEY Enter" "$log")" >> "$d/result"
    echo "$name.submit=$(grep -c "^$name SUBMIT " "$log" 2>/dev/null || true)" >> "$d/result"
  done
  echo "gui-drop.dropped=$(count gui-drop DROPPED_ENTER "$log")" >> "$d/result"
  # ④ persist.log の「送達フロー:」行の決着（本文・画面は書かれない）
  grep "送達フロー: " "$TAKO_DATA_DIR/persist.log" | grep -E "状態=(delivered|gave_up)" > "$d/flows.log" || true

  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

val() { sed -n "s/^$2=//p" "$TMP/$1/result" | tail -1; }

run_arm fixed
run_arm legacy TAKO_3085_LEGACY=1

echo
echo "== 結果（修正後 / 修正前 TAKO_3085_LEGACY=1）=="
for name in gui-resume gui-login gui-slow gui-drop tmux-resume; do
  printf '  %-12s 窓への Enter: %s / %s   送信を受けた回数: %s / %s   delivery: %s / %s\n' "$name" \
    "$(val fixed "$name.window_enter")" "$(val legacy "$name.window_enter")" \
    "$(val fixed "$name.submit")" "$(val legacy "$name.submit")" \
    "$(val fixed "$name.delivery")" "$(val legacy "$name.delivery")"
done
echo
echo "== persist.log の「送達フロー:」の決着（修正後）=="
sed 's/^/  /' "$TMP/fixed/flows.log"
echo "== persist.log の「送達フロー:」の決着（修正前）=="
sed 's/^/  /' "$TMP/legacy/flows.log"
echo

echo "== 判定 =="
for name in gui-resume gui-login gui-slow tmux-resume; do
  check_eq "修正後: $name の窓へ Enter を打たない" "0" "$(val fixed "$name.window_enter")"
  check_eq "修正後: $name の送信は 1 回届く" "1" "$(val fixed "$name.submit")"
  case "$(val fixed "$name.delivery")" in
    delivered/*) pass "修正後: $name の delivery は届いたで決着（$(val fixed "$name.delivery")）" ;;
    *) fail "修正後: $name の delivery が届いたで決着しない（$(val fixed "$name.delivery")）" ;;
  esac
  x="$(val legacy "$name.window_enter")"
  if [ "${x:-0}" -ge 1 ]; then
    pass "修正前: $name の窓へ Enter が入る（${x} 回 = #3085 の症状）"
  else
    fail "修正前: $name の窓へ Enter が入らない（A/B の対照にならない）"
  fi
done
check_eq "対照: 取りこぼした /compact は捨てられた Enter が 1 回" "1" "$(val fixed gui-drop.dropped)"
check_eq "対照: 取りこぼした /compact は送り直して 1 回届く" "1" "$(val fixed gui-drop.submit)"
case "$(val fixed gui-drop.delivery)" in
  delivered/*) pass "対照: /compact の delivery は届いたで決着" ;;
  *) fail "対照: /compact の delivery が届いたで決着しない（$(val fixed gui-drop.delivery)）" ;;
esac

echo
echo "PASS $PASS / FAIL $FAIL"
[ "$FAIL" -eq 0 ]
