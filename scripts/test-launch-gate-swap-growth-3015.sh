#!/usr/bin/env bash
# test-launch-gate-swap-growth-3015.sh — agent の起動待ち（#2413）の swap の判定を、使用の量ではなく
# 直近の増加で行うことの実経路テスト（#3015）
#
# 隔離した data / HOME / tmux で**実 tako-app** を立て、機の値は**注入**（`TAKO_2413_INJECT` のファイル。
# GUI は 1 秒ごとに読み直し、読み直した時刻ごとの `swap_used_mb` の推移から増加を数える）で与える
# = 負荷は生成しない・swap は膨らませない。claude は偽物（起動した時刻・pid・引数を記録して眠るだけ）。
#
#   ① 増加: 平らな swap 10 GB を見せた後に 13 GB へ書き換える → spawn は理由 `swap_growth` で待ち、
#      理由の文（何 MB / 何秒）が spawn の応答・`tako queue`（文 / JSON）・MCP `tako_queue`・帯（`tako list`）・
#      persist.log の `[launch-gate] 待ち … 詳細=` に出る
#   ② 自然に明ける: swap を 13 GB のまま（増えない）にしておくと、窓が明けた時点で上書き無しに起きる
#   ③ 高止まり: 窓を見終えた 13 GB の平らな機の spawn は待たずに起きる
#   ④ A/B: `TAKO_3015_LEGACY=1` は同じ高止まり（10 GB・平ら）で理由 `swap` のまま待ち続ける（修正前）
#
# **本番の tako / 設定には一切触らない**（data / HOME は mktemp 配下、tmux は回ごとの専用ソケット、
# 落とすのは自分で起こした pid と自分のソケットだけ）。窓は常設の仮想ディスプレイ（tako-vd）へ出る（#1141）。
# CI には登録しない（実 GUI を立てる）。CI 側の担保は単体テスト（`tako_core::queue` の issue3015_*）と
# 番犬 `crates/tako-control/tests/issue3015_swap_growth_watchdog.rs`。
#
# 使い方: bash scripts/test-launch-gate-swap-growth-3015.sh
#         WINDOW=30 bash scripts/test-launch-gate-swap-growth-3015.sh   # 増加を見る窓（秒。本番は 120）
set -uo pipefail

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL TMUX
unset CLAUDE_CONFIG_DIR TAKO_3015_LEGACY TAKO_2413_LEGACY

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# 増加を見る窓（秒。注入で縮める = 本番の既定は 120 秒）。① の確かめ（MCP の往復で約 10 秒）より長くする
WINDOW="${WINDOW:-20}"
# 立ち上がりの窓（秒。起きた件を長めに「立ち上がり中」に置き、起動待ちの tick を回し続ける）
STARTUP="${STARTUP:-60}"

PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check() { if [ "$1" = "1" ]; then pass "$2"; else fail "$2"; fi; }
check_eq() {
  if [ "${2}" = "${3}" ]; then pass "${1}（${3}）"; else fail "${1}（期待 '${2}' / 実際 '${3}'）"; fi
}

for bin in tmux zsh python3 perl; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 4; }
done

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/tmux-socket.sh
. "$REPO_ROOT/scripts/lib/tmux-socket.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
# HOME を差し替える**前**にバイナリを決める（後で呼ぶとツールチェーンを一時 HOME へ取り直す）
isolated_gui_bins || exit 1

ROOT="$(mktemp -d /tmp/t3015-XXXXXX)"
SOCKETS=""
cleanup() {
  [ -n "${ISOLATED_GUI_PID:-}" ] && stop_isolated_gui "$ISOLATED_GUI_PID"
  local s
  for s in $SOCKETS; do
    tmux_socket_kill "$s"
  done
  if [ -n "${KEEP:-}" ]; then
    echo "置き場を残した: $ROOT"
  else
    rm -rf "${ROOT:?}"
  fi
}
trap cleanup EXIT

TOOL="$ROOT/tool.py"
cat > "$TOOL" <<'PYEOF'
import json, sys

cmd = sys.argv[1]
if cmd == "get":
    # get <json ファイル> <a.b.c>（配列は数字）。null / 無い は "null"
    try:
        d = json.load(open(sys.argv[2]))
    except Exception:
        print("null")
        raise SystemExit(0)
    for k in sys.argv[3].split("."):
        if isinstance(d, list):
            d = d[int(k)] if int(k) < len(d) else None
        elif isinstance(d, dict):
            d = d.get(k)
        else:
            d = None
    print("null" if d is None else (json.dumps(d, ensure_ascii=False) if isinstance(d, (dict, list)) else d))
elif cmd == "panes":
    d = json.load(open(sys.argv[2]))
    print(" ".join(str(p["id"]) for t in d["tabs"] for p in t["panes"]))
elif cmd == "launch_reason":
    # launch_reason <queue の json> <pane>: launches.waiting の行の code と reason
    d = json.load(open(sys.argv[2]))
    for w in (d.get("launches") or {}).get("waiting", []):
        if w.get("pane") == int(sys.argv[3]):
            print("%s\t%s" % (w.get("code"), w.get("reason")))
            break
    else:
        print("missing\t-")
elif cmd == "band":
    # band <tako list の json> <pane>: 起動待ちの帯の 2 行目（理由）
    d = json.load(open(sys.argv[2]))
    for t in d["tabs"]:
        for p in t["panes"]:
            if p["id"] == int(sys.argv[3]):
                b = p.get("launch_wait_band") or {}
                lines = b.get("lines") or []
                print(lines[1] if len(lines) > 1 else "-")
                raise SystemExit(0)
    print("missing")
else:
    raise SystemExit("未知のコマンド: " + cmd)
PYEOF
J() { python3 "$TOOL" "$@"; }

# 回ごとの置き場（data / discovery / orch / tmux を回で分ける = 前の回の器を拾わない）
#   new_round <名前>
new_round() {
  R="$ROOT/$1"
  mkdir -p "$R/bin" "$R/home/.claude/projects/p" "$R/zdot" "$R/work"
  export HOME="$R/home"
  export ZDOTDIR="$R/zdot"
  export TAKO_DATA_DIR="$R/data"
  export TAKO_DISCOVERY_DIR="$R/disc"
  export TAKO_ORCHESTRATOR_DIR="$R/orch"
  export TAKO_SESSIONS_FILE="$R/sessions.yaml"
  export TAKO_PANE_LOG_DIR="$R/panelogs"
  export TAKO_WORKERS_FILE="$R/workers.yaml"
  SOCK="t3015-$1-$$"
  SOCKETS="$SOCKETS $SOCK"
  export TAKO_TMUX_SOCKET="$SOCK"
  mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR/profiles"
  local d
  for d in "$HOME" "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR"; do
    case "$d" in "$ROOT"/*) : ;; *) echo "隔離されていない: $d"; exit 1 ;; esac
  done
  LAUNCHES="$R/launches.log"
  INJECT="$R/inject.json"
  # 偽 claude: GUI 自身の問い合わせ（--version / agents / -p）には答えるだけ。起動は時刻・pid・引数を記録して眠る
  cat > "$R/bin/claude" <<STUB
#!/bin/sh
case "\$1" in
  --version) echo "2.1.294 (Claude Code)"; exit 0 ;;
  agents) echo "[]"; exit 0 ;;
  -p) exit 0 ;;
esac
t=\$(perl -MTime::HiRes=time -e 'printf("%.3f", time)')
printf '%s %s %s\n' "\$t" "\$\$" "\$*" >> "$LAUNCHES"
echo "FAKECLAUDE-STARTED"
exec sleep 900
STUB
  # 作りたての偽物の初回の exec の検査は、ここで空打ちして GUI の待ちの外で済ませる（#2222）
  fake_exec_warm "$R/bin/claude"
  printf '%s\n' 'PS1="[test@host]$ "' "export PATH=\"$R/bin:\$PATH\"" > "$R/zdot/.zshrc"
  cat > "$TAKO_ORCHESTRATOR_DIR/profiles/default.yaml" <<YAML
env:
  PATH: "$R/bin:/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin"
YAML
  "$TAKO_BIN" orchestrator projects add --key t3015 --cwd "$R/work" \
    --description "#3015 の検証（自動削除される）" >/dev/null 2>&1
}

# 注入: inject <pressure> <swap MB>（書きかけを読ませない = 一時ファイルへ書いて rename）
inject() {
  printf '{"total_mb":36864,"available_mb":24000,"pressure":"%s","swap_used_mb":%s,"startup_secs":%s,"swap_window_secs":%s}\n' \
    "$1" "$2" "$STARTUP" "$WINDOW" > "$INJECT.tmp"
  command mv -f "$INJECT.tmp" "$INJECT"
}

#   start_gui <ログの名前> [VAR=VAL …]
start_gui() {
  local name="$1"
  shift
  launch_isolated_gui "$R/app-${name}.log" "TAKO_PERSIST=1" "SHELL=/bin/zsh" "ZDOTDIR=$ZDOTDIR" \
    "PATH=$R/bin:/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin" "TAKO_2413_INJECT=$INJECT" \
    ${@+"$@"} || exit $?
  if ! wait_isolated_gui "$R/app-${name}.log"; then
    fail "隔離 GUI が起動しない（${name}）"
    exit 1
  fi
  "$TAKO_BIN" list > "$R/list.json"
  MASTER="$(J panes "$R/list.json" | awk '{print $1}')"
  "$TAKO_BIN" title --pane "$MASTER" --role "orchestrator-master:t3015" >/dev/null 2>&1
}
stop_gui() {
  stop_isolated_gui "$ISOLATED_GUI_PID"
  ISOLATED_GUI_PID=""
}

launch_count() {
  if [ -f "$LAUNCHES" ]; then grep -c . "$LAUNCHES" | tr -d ' '; else echo 0; fi
}
# 起動の記録が n 行以上になるまで待つ（最大 s 秒）。結果の行数を返す
wait_launches() {
  local n="$1" s="$2" i
  for i in $(seq 1 $((s * 5))); do
    [ "$(launch_count)" -ge "$n" ] && break
    sleep 0.2
  done
  launch_count
}

spawn_json() {
  # spawn_json <出力> <ラベル>
  "$TAKO_BIN" orchestrator spawn --project t3015 --prompt "#3015 の検証" --pane "$MASTER" \
    --label "$2" > "$1" 2>"$1.err"
}

mcp_call() {
  # mcp_call <出力> <tool> <arguments の JSON>（MCP の stdio ブリッジ越し。token はログへ出さない）
  local out="$1" tool="$2" args="$3" sock tok
  sock="$(J get "$TAKO_DISCOVERY_DIR/control.json" socket)"
  tok="$(J get "$TAKO_DISCOVERY_DIR/control.json" token)"
  {
    printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t3015","version":"0"}}}'
    printf '%s\n' '{"jsonrpc":"2.0","method":"notifications/initialized"}'
    printf '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"%s","arguments":%s}}\n' "$tool" "$args"
    sleep 4
  } | env TAKO_SOCKET="$sock" TAKO_TOKEN="$tok" "$TAKO_BIN" mcp serve 2>/dev/null |
    python3 -c '
import json, sys
for line in sys.stdin:
    try:
        m = json.loads(line)
    except Exception:
        continue
    if m.get("id") == 2:
        print(m["result"]["content"][0]["text"])
        break
' > "$out"
}

now() { perl -MTime::HiRes=time -e 'printf("%.3f", time)'; }

# ============================== 修正後 ==============================
echo
echo "=== 修正後（増加の窓 ${WINDOW} 秒・立ち上がり ${STARTUP} 秒）==="
new_round fix
# 起動待ちの tick は待ちの件がある間だけ注入を読み直す = 推移を数える。warn で 1 本待たせて平らな 10 GB を見せる
inject warn 10240
start_gui fix
spawn_json "$R/s0.json" hold
P0="$(J get "$R/s0.json" pane_id)"
check_eq "準備: warn の spawn は待ち（推移を数え始める）" pressure_warn "$(J get "$R/s0.json" launch_gate.code)"
sleep 3

# ① 増加: normal・10 GB → 13 GB（3 GB 増えた）
inject normal 13312
T_GROW="$(now)"
sleep 2
spawn_json "$R/s1.json" grow
P1="$(J get "$R/s1.json" pane_id)"
check_eq "① swap が増えた直後の spawn は待ち" waiting "$(J get "$R/s1.json" launch_gate.state)"
check_eq "① 理由のコードは swap の増加" swap_growth "$(J get "$R/s1.json" launch_gate.code)"
REASON="$(J get "$R/s1.json" launch_gate.reason)"
echo "    spawn の理由: $REASON"
case "$REASON" in
  *"秒で 3072 MB 増えた"*"使用 13.0 GB"*) pass "① 理由の文に増えた量（MB）と秒数と使用量" ;;
  *) fail "① 理由の文に増えた量と秒数が無い: $REASON" ;;
esac
check_eq "① 待っている間は偽 claude が 1 本も起きない" 0 "$(launch_count)"
"$TAKO_BIN" queue --json > "$R/q1.json" 2>/dev/null
L1="$(J launch_reason "$R/q1.json" "$P1")"
check_eq "① tako queue --json の launches の理由のコード" swap_growth "${L1%%	*}"
echo "    tako queue --json: ${L1#*	}"
"$TAKO_BIN" queue 2>/dev/null > "$R/q1.txt"
grep "agent の起動" -A3 "$R/q1.txt" | sed 's/^/    /'
check "$(grep -q "MB 増えた" "$R/q1.txt" && echo 1 || echo 0)" "① tako queue の文に増えた量"
mcp_call "$R/mcp1.json" tako_queue '{"action":"status"}'
M1="$(J launch_reason "$R/mcp1.json" "$P1")"
check_eq "① MCP tako_queue の launches の理由のコード" swap_growth "${M1%%	*}"
echo "    MCP tako_queue: ${M1#*	}"
"$TAKO_BIN" list > "$R/list1.json" 2>/dev/null
BAND="$(J band "$R/list1.json" "$P1")"
echo "    帯の 2 行目: $BAND"
check "$(case "$BAND" in (*"MB 増加"*) echo 1 ;; (*) echo 0 ;; esac)" "① 帯（#2425）に増えた量と秒数"
LINE="$(grep "\[launch-gate\] 待ち pane=${P1} " "$TAKO_DATA_DIR/persist.log" 2>/dev/null | tail -1)"
echo "    persist.log: ${LINE#*] }"
case "$LINE" in
  # 2 本目は 1 本目の後ろなので、詳細は「前に並んでいる起動の後（止めている理由）」の形
  *"理由=swap_growth"*"詳細="*"swap が "*"秒で 3072 MB 増えた"*) pass "① persist.log の待ちの行に理由のコードと増えた量・秒数" ;;
  *) fail "① persist.log の待ちの行に増えた量が無い: $LINE" ;;
esac

# ② 自然に明ける: 13 GB のまま（増えない）。窓が明けたら上書き無しで起きる（準備の 1 本と ① の 1 本）
n="$(wait_launches 2 $((WINDOW + 10)))"
T_UP="$(now)"
check_eq "② 増えなくなって窓が明けると上書き無しに起きる" 2 "$n"
echo "    増やしてから起きるまで: $(awk -v t0="$T_GROW" '{printf "%.1fs ", $1 - t0}' "$LAUNCHES")（窓 ${WINDOW} 秒）"
check "$(grep -q "\[launch-gate\] 起動 pane=${P1} 入口=spawn 待ち=" "$TAKO_DATA_DIR/persist.log" && echo 1 || echo 0)" \
  "② persist.log は「起動」（上書きではない）"
check "$(grep -q "\[launch-gate\] 上書きで起動" "$TAKO_DATA_DIR/persist.log" && echo 0 || echo 1)" \
  "② 上書きの行が無い"

# ③ 高止まり: 窓を見終えた 13 GB の平らな機の spawn は待たない
sleep 1
spawn_json "$R/s3.json" plateau
P3="$(J get "$R/s3.json" pane_id)"
check_eq "③ 高止まり（13 GB・平ら）の spawn は待ちにならない" starting "$(J get "$R/s3.json" launch_gate.state)"
# 起こすと決めた後はペインのシェルの立ち上がりと起動コマンドの送達を待つ（判断そのものは上の starting）
n="$(wait_launches 3 30)"
check_eq "③ 待たずに起きる" 3 "$n"
echo "    spawn から起きるまで: $(perl -MTime::HiRes=time -e "printf('%.1fs', time - $T_UP)")"
"$TAKO_BIN" queue limits --json > "$R/limits.json" 2>/dev/null
echo "    上限: $("$TAKO_BIN" queue limits 2>/dev/null)"
check_eq "③ 上限の応答に増加の量" 256 "$(J get "$R/limits.json" swap_growth_mb)"
stop_gui
tmux_socket_kill "$SOCK"

# ============================== A/B ==============================
echo
echo "=== A/B: TAKO_3015_LEGACY=1（同じ高止まり 10 GB・平ら）==="
new_round legacy
inject normal 10240
start_gui legacy "TAKO_3015_LEGACY=1"
sleep 2
spawn_json "$R/a1.json" legacy
PA="$(J get "$R/a1.json" pane_id)"
check_eq "④ 修正前は高止まりでも待ち" waiting "$(J get "$R/a1.json" launch_gate.state)"
check_eq "④ 理由は swap の使用の量" swap "$(J get "$R/a1.json" launch_gate.code)"
echo "    理由: $(J get "$R/a1.json" launch_gate.reason)"
n="$(wait_launches 1 $((WINDOW + 4)))"
check_eq "④ 窓を過ぎても起きない（上書きまで永久に待つ = #3015 の症状）" 0 "$n"
grep "\[launch-gate\] 待ち pane=${PA} " "$TAKO_DATA_DIR/persist.log" 2>/dev/null | tail -1 | sed 's/^.*\] /    persist.log: /'
"$TAKO_BIN" queue limits --json > "$R/limits.json" 2>/dev/null
check_eq "④ 上限の応答の増加は null（量の判定）" null "$(J get "$R/limits.json" swap_growth_mb)"
stop_gui
tmux_socket_kill "$SOCK"

echo
echo "結果: PASS ${PASS} / FAIL ${FAIL}"
[ "$FAIL" -eq 0 ]
