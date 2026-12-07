#!/bin/bash
# test-reveal-nested-3014.sh — 「Finder で表示」で GUI が RefCell already borrowed で落ちる（#3014）の実経路テスト（隔離 GUI）
#
# 本番の落ち方（.ips 4 本で確定）: クリックのハンドラ / IPC の dispatch が gpui の App を借用したまま同期で
#   `activateFileViewerSelectingURLs:` を呼ぶ → AppKit が Services の処理の中で `nextEventMatchingMask:` の
#   入れ子のイベントループを回す → 積まれていた gpui の前景タスクの `AsyncApp::update_entity` が
#   `borrow_mut()` で二重借用 → `extern "C"` を跨いで abort（GUI ごと落ちる）
#
# 何を確かめるか（本物の Finder は呼ばない。注入 `TAKO_3014_INJECT_NESTED_LOOP` = 偽の
# `activateFileViewerSelectingURLs:` が gpui へ再入する口を 1 つ用意してから入れ子のループを短く回す。
# 検証プロセスの門の内側だけで効く）:
#   ① visual-test `reveal-nested-3014`（注入 task = 前景タスクを 1 本積む = .ips と同じ形）:
#      クリックのハンドラと同じ段（run loop の素の文脈で App を借用中）からプレビューのメニューの
#      「Finder で表示」を押す → 偽物が 1 回・積んだ前景タスクが App を借りられる・GUI は落ちない /
#      続けて 2 回 / 開いた後に消えたファイルは偽物を呼ばず理由を通知 / ツリー・パスのメニュー・右パネルの添付
#   ② A/B: `TAKO_3014_LEGACY=1`（修正前 = 借用の内側で同期に AppKit）では ① の最初の押下で
#      RefCell already borrowed の panic で GUI ごと落ちる
#   ③ 実 GUI + 実 CLI / MCP（注入 timer = run loop のタイマーから同期で App を借りる = 窓のコールバック等と
#      同じ形。IPC の dispatch は main queue の callout の中なので、前景タスクでは修正前でも走らない）:
#      `tako file reveal`（空白 + 日本語）→ 偽物が 1 回・入れ子のループの最中に App を借りられる
#      （nested=1 ok=1）・GUI は応答し続ける / 続けて 2 回 / ディレクトリ / MCP `tako_file_op` /
#      存在しないパスは理由つきで断り偽物を呼ばない
#   ④ A/B: `TAKO_3014_LEGACY=1` の GUI では同じ CLI で GUI ごと落ちる（panic.log に RefCell already borrowed）
#
# **本物の Finder の窓を出さない**: GUI の env に注入と `TAKO_REVEAL_RECORD`（偽物の記録の置き場。
# 注入が効かなくても Finder を開かない安全網）を渡し、GUI の env を `ps -E` で読んで両方が効いていることを
# 確かめてから押す（違えば押さずに止まる）。visual-test の節も同じ確認を自分で行う。
#
# 使い方: bash scripts/test-reveal-nested-3014.sh
#   バイナリは `isolated_gui_bins visual-test` が今の木から建てる（最新なら cargo は何もしない）
#
# **本番の tako / 設定・本物のファイルには一切触らない**（data / HOME / fixture は mktemp 配下、
# 器は使わない（TAKO_PERSIST=0）、落とすのは自分で起こした pid と、自分の一時 dir を env に持つペインだけ）。
# 窓は仮想ディスプレイ tako-vd へ出す（`scripts/lib/isolated-gui.sh` の 1 実装）。面を用意できなければ
# 起動せず終了コード 4 で「未実測」を返す。蓋閉じでフレームが組まれなくても回る（押下は描画に頼らない）。
# **CI には載せない**（実 GUI が要る）。macOS 専用
set -uo pipefail

unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT" || exit 1
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}

TMP="$(mktemp -d "${TMPDIR:-/tmp}/tako-3014-XXXXXX")"
TMP="$(cd "$TMP" && pwd -P)"
APP_PID=""
# 落ちた GUI のペイン（launchd の子になる）を自分の一時 dir の env で探して落とす
reap_own_panes() {
  local pid
  for pid in $(ps -E -ww -A -o pid=,command= | grep -F "ZDOTDIR=$TMP/zdot" | grep -v grep | awk '{print $1}'); do
    [ "$pid" = "$$" ] && continue
    kill "$pid" 2>/dev/null || true
  done
}
cleanup() {
  # isolated-gui.sh を読む前（ビルド中）に抜けたときは落とす GUI が無い
  [ -n "$APP_PID" ] && stop_isolated_gui "$APP_PID"
  reap_own_panes
  rm -rf "${TMP:?}"
}
trap cleanup EXIT

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
isolated_gui_bins visual-test || exit 1

mkdir -p "$TMP/home" "$TMP/zdot" "$TMP/orch" "$TMP/tmpdir"
# 証拠ログに実ユーザー名・実ホスト名を写さない（#927）
printf "PROMPT='tako %%1~ %%%% '\nRPROMPT=''\n" > "$TMP/zdot/.zshrc"
RECORD="$TMP/reveal.log"
# この OS で tako が Finder へ前面を譲れるか（yieldActivation… は macOS 14 から）
if [ "$(sw_vers -productVersion | cut -d. -f1)" -ge 14 ]; then YIELD=1; else YIELD=0; fi

# GUI の一時 dir も $TMP の中へ（visual-test の fixture が節の途中で落ちても後片付けで消える）
common_env=(
  HOME="$TMP/home" ZDOTDIR="$TMP/zdot" TAKO_LANG=ja TMPDIR="$TMP/tmpdir/"
  TAKO_PERSIST=0 TAKO_AUTORENAME=0 TAKO_ORCHESTRATOR_DIR="$TMP/orch"
  TAKO_SESSIONS_FILE="$TMP/sessions.yaml" TAKO_PANE_LOG_DIR="$TMP/panelogs"
  TAKO_WORKERS_FILE="$TMP/workers.yaml" TAKO_REVEAL_RECORD="$RECORD"
)

# 落ちた GUI の panic.log の要点（場所はクレートの中の相対だけ。ホームのパスを写さない）
panic_of() {
  grep -o '[a-z_]*/[a-z_]*\.rs:[0-9]*:[0-9]*: RefCell already borrowed' "$1/panic.log" 2>/dev/null | sed -n '1p'
}

# 記録の行（偽物 = `fake <パス> yield=N <種類>` / 再入 = `reentry <種類> nested=N ok=N`）を、$1 行になるまで
# 待ってから並べ替えて「|」で繋ぐ。着いた後も少し待って余計な行が来ないことまで見る。読んだら空にする
settle() {
  local want="$1" i
  for i in $(seq 1 100); do
    [ "$(grep -c . "$RECORD" 2>/dev/null || true)" -ge "$want" ] && break
    sleep 0.1
  done
  sleep 0.6
  python3 - "$RECORD" "$TMP" <<'PY'
import sys
out = []
try:
    lines = open(sys.argv[1], encoding="utf-8").read().splitlines()
except FileNotFoundError:
    lines = []
for l in lines:
    c = l.split("\t")
    if c[0] == "fake:activateFileViewerSelectingURLs:" and len(c) == 4:
        out.append("fake " + " ".join(c[1:]))
    elif c[0] == "reentry" and len(c) == 4:
        out.append("reentry " + " ".join(c[1:]))
    else:
        out.append("?" + l)
print("|".join(sorted(out)).replace(sys.argv[2], "<TMP>"))
PY
  : > "$RECORD"
}

# 本物の Finder を出さない: GUI の env に注入と記録の口が無ければ押さない
guard_gui_env() {
  local kind="$1" envs
  envs="$(ps -E -ww -o command= -p "$APP_PID" | tr ' ' '\n')"
  if grep -qx "TAKO_REVEAL_RECORD=$RECORD" <<<"$envs" && grep -qx "TAKO_3014_INJECT_NESTED_LOOP=$kind" <<<"$envs" \
    && grep -qx "TAKO_ISOLATED=1" <<<"$envs"; then
    pass "GUI の env に注入（${kind}）・記録の口・TAKO_ISOLATED=1 がある"
  else
    echo "GUI の env に注入・記録の口・TAKO_ISOLATED が無い（本物の Finder を出さないため止める）"
    exit 1
  fi
}

# GUI が落ちるのを待つ（落ちたら GUI_EXIT に終了コード、10 秒で落ちなければ空）。
# 親の子を wait するので `$(…)` の中で呼ばない（サブシェルからは待てない）
GUI_EXIT=""
wait_gui_exit() {
  local i
  GUI_EXIT=""
  for i in $(seq 1 100); do
    if ! kill -0 "$APP_PID" 2>/dev/null; then
      wait "$APP_PID" 2>/dev/null
      GUI_EXIT=$?
      APP_PID=""
      return 0
    fi
    sleep 0.1
  done
}

# visual-test の節を 1 回走らせる（$1 = ログ / $2 = data dir / 残りは追加の env）
run_visual() {
  local log="$1" data="$2"
  shift 2
  mkdir -p "$data" "$data-disc"
  : > "$RECORD"
  ISOLATED_GUI_BOUNDS=${ISOLATED_GUI_BOUNDS:-0,0,1400,900}
  launch_isolated_gui "$log" ${common_env[@]+"${common_env[@]}"} \
    TAKO_DATA_DIR="$data" TAKO_DISCOVERY_DIR="$data-disc" TAKO_TMUX_SOCKET="tako-3014-$$-v$RANDOM" \
    TAKO_3014_INJECT_NESTED_LOOP=task \
    TAKO_VISUAL_TEST=1 TAKO_VISUAL_ONLY=reveal-nested-3014 \
    ${1+"$@"} || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  guard_gui_env task
  wait "$APP_PID"
  local rc=$?
  APP_PID=""
  ISOLATED_GUI_PID=""
  return $rc
}

echo "== ① visual-test reveal-nested-3014（注入 task・クリックのハンドラと同じ段から押す） =="
run_visual "$TMP/visual.log" "$TMP/data-visual"
RC=$?
check_eq "節が終了コード 0 で終わる" "0" "$RC"
if grep -q 'TAKO_VISUAL_TEST_OK' "$TMP/visual.log"; then
  pass "TAKO_VISUAL_TEST_OK"
else
  fail "OK 行が出ない"
  grep 'TAKO_APP_SELF_TEST_FAILED' "$TMP/visual.log" | sed -e "s#${TMP}#<TMP>#g" -e 's/^/    /'
fi
grep 'TAKO_VISUAL_PIXEL: reveal-nested-3014' "$TMP/visual.log" | sed -e "s#${TMP}#<TMP>#g" -e 's/^/  観測: /'
check_eq "panic.log に二重借用が無い" "" "$(panic_of "$TMP/data-visual")"
reap_own_panes

echo
echo "== ② A/B: TAKO_3014_LEGACY=1 では最初の押下で RefCell already borrowed で落ちる =="
run_visual "$TMP/legacy.log" "$TMP/data-legacy" TAKO_3014_LEGACY=1
RC=$?
if [ "$RC" -ne 0 ]; then
  pass "LEGACY の節は非ゼロで終わる（終了コード ${RC}。134 = SIGABRT）"
else
  fail "LEGACY でも節が通った（検出力が無い）"
fi
grep 'TAKO_VISUAL_PIXEL: reveal-nested-3014\|TAKO_APP_SELF_TEST_FAILED\|TAKO_VISUAL_TEST_OK' "$TMP/legacy.log" \
  | sed -e "s#${TMP}#<TMP>#g" -e 's/^/  観測: /'
P="$(panic_of "$TMP/data-legacy")"
echo "  観測: panic.log: ${P:-（無し）}"
case "$P" in
  *"RefCell already borrowed") pass "LEGACY は RefCell already borrowed の panic で落ちる（本番と同じ署名）" ;;
  *) fail "LEGACY の落ち方が想定と違う（panic.log: ${P:-無し}）" ;;
esac
check_eq "LEGACY は落ちる前に偽物へ 1 回届いている（前景タスクは借りられずに落ちた）" \
  "fake <TMP>/tmpdir/tako-visual-reveal-nested-3014-PID/空白 と 日本語.md yield=${YIELD} task" \
  "$(settle 1 | sed -E 's#tako-visual-reveal-nested-3014-[0-9]+#tako-visual-reveal-nested-3014-PID#')"
reap_own_panes

echo
echo "== ③ 実 GUI + 実 CLI / MCP（注入 timer） =="
export TAKO_ISOLATED=1 HOME="$TMP/home" TAKO_ORCHESTRATOR_DIR="$TMP/orch" \
  TAKO_SESSIONS_FILE="$TMP/sessions.yaml" TAKO_PANE_LOG_DIR="$TMP/panelogs" TAKO_WORKERS_FILE="$TMP/workers.yaml"
P_DIR="$TMP/proj"
mkdir -p "$P_DIR/sub dir"
SPACED="$P_DIR/空白 と 日本語.md"
printf '# 空白 と 日本語\n\n本文\n' > "$SPACED"

# GUI を 1 本立てる（$1 = 名前 / 残りは追加の env）。discovery / tmux / data は回ごとに分ける（#2157）
launch_cli_gui() {
  local name="$1"
  shift
  export TAKO_DATA_DIR="$TMP/data-$name" TAKO_DISCOVERY_DIR="$TMP/disc-$name" TAKO_TMUX_SOCKET="tako-3014-$$-$name"
  mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR"
  for d in "$HOME" "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR"; do
    case "$d" in
      "$TMP"/*) : ;;
      *) echo "隔離されていないディレクトリ: $d"; exit 1 ;;
    esac
  done
  : > "$RECORD"
  launch_isolated_gui "$TMP/gui-$name.log" ${common_env[@]+"${common_env[@]}"} \
    TAKO_DATA_DIR="$TAKO_DATA_DIR" TAKO_DISCOVERY_DIR="$TAKO_DISCOVERY_DIR" TAKO_TMUX_SOCKET="$TAKO_TMUX_SOCKET" \
    TAKO_3014_INJECT_NESTED_LOOP=timer ${1+"$@"} || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$TMP/gui-$name.log" || exit 1
  guard_gui_env timer
}

json() { python3 -c "import json,sys; d=json.load(sys.stdin); print(eval(sys.argv[1]))" "$1" 2>/dev/null; }
mcp() { # 引数のツール名と JSON → 応答本文
  local sock token
  sock="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["socket"])' "$TAKO_DISCOVERY_DIR/control.json")"
  token="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["token"])' "$TAKO_DISCOVERY_DIR/control.json")"
  printf '%s\n%s\n' \
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test-3014","version":"0"}}}' \
    "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" \
    | env TAKO_SOCKET="$sock" TAKO_TOKEN="$token" "$TAKO_BIN" mcp serve 2>/dev/null \
    | python3 -c 'import json,sys
for l in sys.stdin:
    m = json.loads(l)
    if m.get("id") == 2:
        r = m.get("result")
        print(r["content"][0]["text"] if r else json.dumps(m.get("error"), ensure_ascii=False)); break'
}

launch_cli_gui new
FAKE="fake <TMP>/proj/空白 と 日本語.md yield=${YIELD} timer"
NESTED="reentry timer nested=1 ok=1"
OUT="$("$TAKO_BIN" file reveal "$SPACED" 2>&1)"
RC=$?
check_eq "CLI: tako file reveal（空白 + 日本語）は成功で返る" "0" "$RC"
check_eq "CLI の応答は今までどおり revealed（Finder へ頼んだ）" "<TMP>/proj/空白 と 日本語.md" \
  "$(printf '%s' "$OUT" | json 'd["revealed"]' | sed "s#${TMP}#<TMP>#g")"
check_eq "CLI: 偽物へ 1 回・入れ子のループの最中に App を借りられる" "${FAKE}|${NESTED}" "$(settle 2)"
kill -0 "$APP_PID" 2>/dev/null && pass "GUI は生きている" || fail "GUI が落ちた"
"$TAKO_BIN" list >/dev/null 2>&1 && pass "GUI は IPC に応答し続ける（tako list）" || fail "tako list が返らない"

"$TAKO_BIN" file reveal "$SPACED" >/dev/null 2>&1
"$TAKO_BIN" file reveal "$SPACED" >/dev/null 2>&1
check_eq "CLI: 続けて 2 回押すと偽物も再入も 2 回" "${FAKE}|${FAKE}|${NESTED}|${NESTED}" "$(settle 4)"
"$TAKO_BIN" file reveal "$P_DIR/sub dir" >/dev/null 2>&1
check_eq "CLI: ディレクトリも同じ段で" "fake <TMP>/proj/sub dir yield=${YIELD} timer|${NESTED}" "$(settle 2)"
R="$(mcp tako_file_op "$(python3 -c 'import json,sys; print(json.dumps({"op":"reveal","path":sys.argv[1]}, ensure_ascii=False))' "$SPACED")")"
check_eq "MCP: tako_file_op op=reveal の応答" "<TMP>/proj/空白 と 日本語.md" \
  "$(printf '%s' "$R" | json 'd["revealed"]' | sed "s#${TMP}#<TMP>#g")"
check_eq "MCP: 同じ段で偽物へ 1 回" "${FAKE}|${NESTED}" "$(settle 2)"
OUT="$("$TAKO_BIN" file reveal "$P_DIR/無い.md" 2>&1)"
RC=$?
[ "$RC" -ne 0 ] && pass "存在しないパスは非ゼロで断る（終了コード ${RC}）" || fail "存在しないパスが成功扱い"
case "$OUT" in *存在しない*) pass "断る理由は「存在しない」" ;; *) fail "断る理由が違う: $OUT" ;; esac
check_eq "存在しないパスでは偽物を呼ばない" "" "$(settle 0)"
kill -0 "$APP_PID" 2>/dev/null && pass "最後まで GUI は生きている" || fail "GUI が落ちた"
check_eq "panic.log に二重借用が無い" "" "$(panic_of "$TAKO_DATA_DIR")"
stop_isolated_gui "$APP_PID"
APP_PID=""
reap_own_panes

echo
echo "== ④ A/B: TAKO_3014_LEGACY=1 の GUI では同じ CLI で落ちる =="
launch_cli_gui legacy TAKO_3014_LEGACY=1
OUT="$("$TAKO_BIN" file reveal "$SPACED" 2>&1)"
RC=$?
echo "  観測: CLI の終了コード ${RC}"
wait_gui_exit
if [ -n "$GUI_EXIT" ]; then
  pass "LEGACY の GUI は落ちた（終了コード ${GUI_EXIT}。134 = SIGABRT）"
else
  fail "LEGACY の GUI が落ちない（検出力が無い）"
fi
P="$(panic_of "$TAKO_DATA_DIR")"
echo "  観測: panic.log: ${P:-（無し）}"
case "$P" in
  *"RefCell already borrowed") pass "LEGACY は RefCell already borrowed の panic で落ちる（本番と同じ署名）" ;;
  *) fail "LEGACY の落ち方が想定と違う（panic.log: ${P:-無し}）" ;;
esac
check_eq "LEGACY は落ちる前に偽物へ 1 回届いている（再入は借りられずに落ちた）" "$FAKE" "$(settle 1)"
reap_own_panes

echo
echo "結果: PASS=${PASS} FAIL=${FAIL}"
[ "$FAIL" -eq 0 ]
