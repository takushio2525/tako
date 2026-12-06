#!/usr/bin/env bash
# test-open-reap-3048.sh — 隔離 GUI の「既定のアプリで開く」が起こした子をゾンビで残さないことを、
# GUI の pid の子のゾンビ（`ps` の stat が Z）を数えて確かめる（#3048）
#
# 入口は CLI `tako file open <path>`（dispatch `FileOp` の OpenDefault = ファイルツリーの右クリック・
# MCP `tako_file_op` と同じ 1 実装 → 境界 B8 の `os_integration::open_default`）。1 回ずつ 2 回呼び、
# 呼ぶたびに GUI の子のゾンビの数と、起きた子の `ps -o stat=` を出す。
#
#   修正後の腕（`TAKO_3048_LEGACY=0`）: 起きた子は刈り取り係が看取る = ゾンビは 0 のまま・子は ps から居なくなる
#   A/B の腕（`TAKO_3048_LEGACY=1`）  : 修正前の形 = 1 回ごとにゾンビが 1 つ増え、子は Z のまま残る
#
#   bash scripts/test-open-reap-3048.sh      （両方の腕を順に回す。1 回の起動で 1 つの腕）
#
# **本物の `open` は起こさない**: 検証プロセスの門の内側だけで効く `TAKO_3048_INJECT_LAUNCHER` で、
# 自分の pid を書いてすぐ終わる偽物を起こす（利用者の画面にアプリを出さない）。
#
# remote daemon のデスクトップ通知（`osascript`）はここでは通さない: 発火はペアリング済みの端末の承認・
# WebSocket の接続・操作の開始だけで、隔離で通すには端末の登録と接続元の検証（#841）の一式が要る。
# 同じ口（`spawn_reaped`）を通る `notify` は `os_integration` の単体テストが偽物で見る。
#
# CI には登録しない（実ディスプレイが要る）。窓は常設の仮想ディスプレイ `tako-vd` へ出す（#1141 / #1150）。
# 落とすのは自分で起こしたプロセスだけ。
set -uo pipefail

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO_ROOT" || exit 1
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL

TMP=${TAKO_3048_TMP:-$(mktemp -d "${TMPDIR:-/tmp}/tako-3048-XXXXXX")}
mkdir -p "$TMP/home" "$TMP/zdot"
PASS=0; FAIL=0
pass() { PASS=$((PASS+1)); printf '  OK   %s\n' "$1"; }
fail() { FAIL=$((FAIL+1)); printf '  NG   %s\n' "$1"; }

# 起動は必ずヘルパ経由（#1490）
# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# 偽物は作った時点で空打ちする（#2222。初回の exec の検査を待ちの外で済ませる）
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
trap 'stop_isolated_gui' EXIT

# ペインのプロンプトに実ユーザー名・実ホスト名を出さない（#927）
printf "PROMPT='tako %%1~ %%%% '\nRPROMPT=''\n" > "$TMP/zdot/.zshrc"

# 偽の open: 自分の pid を 1 行足してすぐ終わる（引数は読まない。空打ちは本文の前で抜ける = 記録に残らない）
PIDS="$TMP/launched.pids"
FAKE="$TMP/fake-open"
printf '#!/bin/sh\necho $$ >> "%s"\n' "$PIDS" > "$FAKE"
fake_exec_warm "$FAKE" || exit 1
printf 'x\n' > "$TMP/target.txt"

# GUI（$1）の子のうちゾンビの数
zombies_of() {
    ps -axo ppid=,stat= | awk -v p="$1" '$1 == p && $2 ~ /^Z/ { n++ } END { print n + 0 }'
}

# その pid の ps -o stat=（居なければ空）
pid_stat() {
    ps -o stat= -p "$1" 2>/dev/null | tr -d ' '
}

# 記録された pid の n 行目（無ければ空）
nth_pid() {
    sed -n "${1}p" "$PIDS" 2>/dev/null | tr -d ' '
}

# 状態を上限つきで待つ（10 秒）。$1 = want（gone / zombie）、$2 = pid
wait_state() {
    local want="$1" pid="$2" i stat
    for i in $(seq 1 100); do
        stat=$(pid_stat "$pid")
        case "$want" in
            gone) [ -z "$stat" ] && return 0 ;;
            zombie) case "$stat" in Z*) return 0 ;; esac ;;
        esac
        sleep 0.1
    done
    return 1
}

# 1 つの腕を回す。$1 = 腕の名前、$2 = TAKO_3048_LEGACY の値
run_arm() {
    local arm="$1" legacy="$2" gui n i pid count
    : > "$PIDS"
    echo "=== 隔離 GUI（${arm}・TAKO_3048_LEGACY=${legacy}）==="
    # 腕ごとに置き場と器のソケットを分ける（前の腕の残りを拾わない）
    launch_isolated_gui "$TMP/run-$arm.log" \
        HOME="$TMP/home" ZDOTDIR="$TMP/zdot" \
        TAKO_PERSIST=0 TAKO_AUTORENAME=0 \
        TAKO_DATA_DIR="$TMP/data-$arm" TAKO_DISCOVERY_DIR="$TMP/disc-$arm" \
        TAKO_SESSIONS_FILE="$TMP/sessions-$arm.yaml" TAKO_PANE_LOG_DIR="$TMP/panelogs-$arm" \
        TAKO_TMUX_SOCKET="tako-3048-$arm-$$" \
        TAKO_3048_INJECT_LAUNCHER="$FAKE" TAKO_3048_LEGACY="$legacy" || exit $?   # 面を用意できない = 4（未実測）で止まる
    if ! wait_isolated_gui "$TMP/run-$arm.log"; then
        fail "[${arm}] GUI へ繋がらない（ログ: $TMP/run-$arm.log）"
        stop_isolated_gui
        return 1
    fi
    gui=$ISOLATED_GUI_PID
    printf '  観測: [%s] 呼ぶ前の GUI（pid %s）の子のゾンビ = %s\n' "$arm" "$gui" "$(zombies_of "$gui")"
    for n in 1 2; do
        if ! iso_cli file open "$TMP/target.txt" > "$TMP/open-$arm-$n.out" 2>&1; then
            fail "[${arm}] ${n} 回目の tako file open が失敗: $(head -c 300 "$TMP/open-$arm-$n.out")"
            continue
        fi
        # 偽物が n 回起きるまで待つ（上限つき）
        pid=""
        for i in $(seq 1 100); do
            pid=$(nth_pid "$n")
            [ -n "$pid" ] && break
            sleep 0.1
        done
        if [ -z "$pid" ]; then
            fail "[${arm}] ${n} 回目: 偽の open が起きていない（GUI が子を起こしていない）"
            continue
        fi
        if [ "$legacy" = 1 ]; then
            wait_state zombie "$pid" || fail "[${arm}] ${n} 回目: 子 ${pid} がゾンビにならない"
        else
            wait_state gone "$pid" || fail "[${arm}] ${n} 回目: 子 ${pid} が刈り取られずに残っている"
        fi
        count=$(zombies_of "$gui")
        printf '  観測: [%s] %s 回目の後: 子 %s の ps -o stat= = "%s"・GUI の子のゾンビ = %s・応答 = %s\n' \
            "$arm" "$n" "$pid" "$(pid_stat "$pid")" "$count" "$(head -c 200 "$TMP/open-$arm-$n.out" | tr '\n' ' ')"
        if [ "$legacy" = 1 ]; then
            [ "$count" -eq "$n" ] && pass "[${arm}] ${n} 回目でゾンビが ${n} つ（1 回ごとに 1 つ増える = 修正前の形）" \
                || fail "[${arm}] ${n} 回目のゾンビが ${count}（${n} の想定）"
        else
            [ "$count" -eq 0 ] && pass "[${arm}] ${n} 回目の後もゾンビは 0（子は刈り取られた）" \
                || fail "[${arm}] ${n} 回目の後にゾンビが ${count} 残る"
        fi
    done
    stop_isolated_gui
}

# 腕の中で GUI へ繋がらなければ止まる（起動できないときは run_arm の中で exit 済み）
run_arm new 0 || exit $?
run_arm legacy 1 || exit $?

echo
printf '%s PASS / %s FAIL  （置き場: %s）\n' "$PASS" "$FAIL" "$TMP"
[ "$FAIL" -eq 0 ]
