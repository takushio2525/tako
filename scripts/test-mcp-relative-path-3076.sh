#!/bin/bash
# test-mcp-relative-path-3076.sh — #3076 の実経路: MCP の相対パスは呼び出し元ペインの cwd で解く
#
# 何を確かめるか:
#   隔離 GUI（仮想ディスプレイ tako-vd）を**プロセスの cwd = B** で起こし、cwd = A のペインを 1 枚作る。
#   そのペインを呼び出し元（`TAKO_PANE_ID`）にした `tako mcp serve` から、5 つの引数へ相対パスを渡す:
#     tako_open_dir {path: "."} / tako_file_op create_file {path: "."} / tako_file_op paths + dest /
#     tako_create_tab {cwd: "sub"} / tako_todo {attachments: ["out/demo.mp4"]}
#   開いたタブのツリーのフォルダ・作られたファイルの場所・保存された添付を読み、A 基準であることを見る。
#   呼び出し元の無いブリッジ（tako の外の MCP クライアント）の相対パスは日英の理由で断られる（GUI の cwd で
#   解かない）ことも見る。
#   A/B: `TAKO_3076_LEGACY=1` の GUI を別の置き場で起こし、同じ呼び出しが B 基準（= 修正前）になることを見る。
#
# 使い方:
#   bash scripts/test-mcp-relative-path-3076.sh
#   終了コード: 0 = 全部 PASS / 1 = どれか FAIL / 4 = 仮想ディスプレイを用意できない（未実測）
#
# 安全: 本番の GUI・本番の data dir には触らない（呼び手の env の制御プレーンを外し、置き場はすべて一時 dir。
#   落とすのは自分で起こした GUI の pid だけ）。ファイルを作るのは一時 dir の中だけ

set -uo pipefail

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO_ROOT" || exit 1
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL

TMP=${TAKO_3076_TMP:-$(mktemp -d "${TMPDIR:-/tmp}/tako-3076-XXXXXX")}
mkdir -p "$TMP/home" "$TMP/zdot"
PASS=0
FAIL=0
TAB=$'\t'
pass() { PASS=$((PASS+1)); printf '  OK   %s\n' "$1"; }
fail() { FAIL=$((FAIL+1)); printf '  NG   %s\n' "$1"; }

. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
isolated_gui_bins || exit 1
trap 'stop_isolated_gui' EXIT

printf "PROMPT='tako %%1~ %%%% '\nRPROMPT=''\n" > "$TMP/zdot/.zshrc"

# 物理パス（macOS の一時 dir は /var → /private/var のリンクの下）
real() { (cd "$1" 2>/dev/null && pwd -P); }

# MCP の 1 回の呼び出し。$1 = 腕・$2 = 呼び出し元のペイン（空 = 無し）・$3 = ツール名・$4 = arguments の JSON。
# tools/call の応答を「isError<TAB>text」の 1 行で出す
mcp_call() {
    local arm="$1" caller="$2" tool="$3" args="$4" sock token
    sock="$TMP/data-$arm/tako.sock"
    [ -f "$TMP/data-$arm/tako.sock.path" ] && sock="$(cat "$TMP/data-$arm/tako.sock.path")"
    token="$(cat "$TMP/data-$arm/token" 2>/dev/null)"
    if [ -z "$sock" ] || [ -z "$token" ]; then
        printf 'true\t隔離 GUI の socket / token が空（本番へ繋がないよう止めた）\n'
        return 0
    fi
    local -a pane_env=() drop_args=()
    local key
    [ -n "$caller" ] && pane_env=(TAKO_PANE_ID="$caller")
    # 本番 tako と呼び出し元の claude が配る env（役割の名乗り TAKO_ORCHESTRATOR_ROLE ほか）をブリッジへ渡さない
    # （iso_cli と同じ表。渡すと隔離の置き場のタスクに本番の名乗りが載る）
    for key in ${ISOLATED_GUI_DROP_ENV[@]+"${ISOLATED_GUI_DROP_ENV[@]}"}; do
        drop_args+=(-u "$key")
    done
    printf '%s\n' \
        '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3076","version":"0"}}}' \
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"$tool\",\"arguments\":$args}}" |
        env ${drop_args[@]+"${drop_args[@]}"} \
            TAKO_ISOLATED=1 TAKO_DISCOVERY_DIR="$TMP/disc-$arm" TAKO_DATA_DIR="$TMP/data-$arm" \
            TAKO_SOCKET="$sock" TAKO_TOKEN="$token" ${pane_env[@]+"${pane_env[@]}"} \
            "$TAKO_BIN" mcp serve 2>/dev/null |
        python3 -I -c '
import json, sys
for line in sys.stdin:
    try:
        msg = json.loads(line)
    except Exception:
        continue
    if msg.get("id") == 2:
        res = msg.get("result", {})
        text = "".join(c.get("text", "") for c in res.get("content", []) if c.get("type") == "text")
        print(("true" if res.get("isError") else "false") + "\t" + text.replace("\n", " "))
        break'
}

# JSON の欄（無ければ空）
field() { python3 -I -c 'import json,sys
try:
    v = json.loads(sys.argv[1])
    for k in sys.argv[2].split("."):
        v = v[int(k)] if isinstance(v, list) else v[k]
    print(v if v is not None else "")
except Exception:
    print("")' "$2" "$1"; }

run_arm() {
    local arm="$1" legacy="$2" a b out err text caller tab folders store
    a="$TMP/$arm/a"
    b="$TMP/$arm/b"
    mkdir -p "$a/sub" "$a/dst" "$b"
    printf 'x\n' > "$a/seed.txt"
    store="$TMP/user-tasks-$arm.yaml"
    echo "=== 隔離 GUI（${arm}・TAKO_3076_LEGACY=${legacy}・GUI のプロセスの cwd = B）==="
    # GUI はここの cwd を継ぐ（`--dir` を渡さない起動は起こした側の cwd のまま）
    cd "$b" || exit 1
    launch_isolated_gui "$TMP/run-$arm.log" \
        HOME="$TMP/home" ZDOTDIR="$TMP/zdot" \
        TAKO_PERSIST=0 TAKO_AUTORENAME=0 \
        TAKO_DATA_DIR="$TMP/data-$arm" TAKO_DISCOVERY_DIR="$TMP/disc-$arm" \
        TAKO_ORCHESTRATOR_DIR="$TMP/orch-$arm" TAKO_USER_TASKS_FILE="$store" \
        TAKO_SESSIONS_FILE="$TMP/sessions-$arm.yaml" TAKO_PANE_LOG_DIR="$TMP/panelogs-$arm" \
        TAKO_TMUX_SOCKET="tako-3076-$arm-$$" \
        TAKO_3076_LEGACY="$legacy" || exit $?   # 面を用意できない = 4（未実測）で止まる
    cd "$REPO_ROOT" || exit 1
    if ! wait_isolated_gui "$TMP/run-$arm.log"; then
        fail "[${arm}] GUI へ繋がらない（ログ: $TMP/run-$arm.log）"
        stop_isolated_gui
        return 1
    fi
    local gui_cwd
    gui_cwd=$(lsof -a -p "$ISOLATED_GUI_PID" -d cwd -Fn 2>/dev/null | sed -n 's/^n//p' | head -1)
    printf '  観測: GUI（pid %s）のプロセスの cwd = %s（B = %s）\n' "$ISOLATED_GUI_PID" "$gui_cwd" "$(real "$b")"

    # 呼び出し元 = cwd が A のペイン（絶対パスで作る = 基準は要らない）
    out=$(mcp_call "$arm" "" tako_create_tab "{\"cwd\":\"$a\",\"title\":\"caller3076\"}")
    caller=$(field pane "${out#*$TAB}")
    if [ -z "$caller" ]; then
        fail "[${arm}] 呼び出し元のペインを作れない: ${out}"
        stop_isolated_gui
        return 1
    fi
    printf '  観測: 呼び出し元のペイン = %s（cwd = A = %s）\n' "$caller" "$(real "$a")"

    # 1. tako_open_dir {path: "."} → 開いたタブのツリーのフォルダ
    out=$(mcp_call "$arm" "$caller" tako_open_dir '{"path":".","focus":false}')
    tab=$(field tab "${out#*$TAB}")
    folders=$(mcp_call "$arm" "" tako_tree_folder "{\"action\":\"list\",\"tab\":${tab:-0}}")
    printf '  観測: open_dir "." → %s / ツリー: %s\n' "$out" "$(printf '%s' "$folders" | cut -c1-240)"
    if [ "$legacy" = 1 ]; then
        case "$folders" in
            *"$(real "$b")"*) pass "[${arm}] open_dir \".\" は B（GUI のプロセスの cwd）を開いた = 修正前の形" ;;
            *) fail "[${arm}] open_dir \".\" が B を開いていない" ;;
        esac
    else
        case "$folders" in
            *"$(real "$a")"*) pass "[${arm}] open_dir \".\" は A（呼び出し元の cwd）を開いた" ;;
            *) fail "[${arm}] open_dir \".\" が A を開いていない" ;;
        esac
    fi

    # 2. tako_file_op create_file {path: "."} → どこにできたか
    out=$(mcp_call "$arm" "$caller" tako_file_op '{"op":"create_file","path":".","name":"made3076.txt"}')
    printf '  観測: create_file "." → %s / A に有る: %s / B に有る: %s\n' "$out" \
        "$([ -f "$a/made3076.txt" ] && echo yes || echo no)" "$([ -f "$b/made3076.txt" ] && echo yes || echo no)"
    if [ "$legacy" = 1 ]; then
        [ -f "$b/made3076.txt" ] && [ ! -f "$a/made3076.txt" ] && pass "[${arm}] create_file \".\" は B に作った = 修正前の形" \
            || fail "[${arm}] create_file \".\" が B に作っていない"
    else
        [ -f "$a/made3076.txt" ] && [ ! -f "$b/made3076.txt" ] && pass "[${arm}] create_file \".\" は A に作った" \
            || fail "[${arm}] create_file \".\" が A に作っていない"
    fi

    # 3. tako_file_op paths + dest（相対と絶対を混ぜる）
    out=$(mcp_call "$arm" "$caller" tako_file_op "{\"op\":\"copy\",\"paths\":[\"seed.txt\"],\"dest\":\"dst\"}")
    printf '  観測: copy paths=[seed.txt] dest=dst → %s\n' "$(printf '%s' "$out" | cut -c1-200)"
    if [ "$legacy" = 1 ]; then
        [ ! -f "$a/dst/seed.txt" ] && pass "[${arm}] paths の相対は A で解かれない（B に seed.txt が無いので失敗）= 修正前の形" \
            || fail "[${arm}] 修正前の腕なのに A の中で写した"
    else
        # コピーは background のジョブ。書き終わるまで少し待つ
        for _ in $(seq 1 50); do [ -f "$a/dst/seed.txt" ] && break; sleep 0.1; done
        [ -f "$a/dst/seed.txt" ] && pass "[${arm}] paths / dest の相対は A で解いた（A/dst/seed.txt）" \
            || fail "[${arm}] paths / dest が A で解かれていない"
    fi

    # 4. tako_create_tab {cwd: "sub"} → 応答の cwd
    out=$(mcp_call "$arm" "$caller" tako_create_tab '{"cwd":"sub"}')
    printf '  観測: create_tab cwd=sub → %s\n' "$out"
    text="${out#*$TAB}"
    if [ "$legacy" = 1 ]; then
        case "$out" in
            true*) pass "[${arm}] create_tab cwd=sub は断られた（B/sub が無い）= 修正前の形" ;;
            *) fail "[${arm}] 修正前の腕なのに create_tab cwd=sub が通った" ;;
        esac
    else
        [ "$(field cwd "$text")" = "$(real "$a/sub")" ] && pass "[${arm}] create_tab cwd=sub は A/sub で開いた" \
            || fail "[${arm}] create_tab cwd=sub が A/sub で開いていない"
    fi

    # 5. tako_todo の添付 → 置き場に保存された値
    out=$(mcp_call "$arm" "$caller" tako_todo '{"action":"add","title":"t3076","attachments":["out/demo.mp4"]}')
    local saved
    saved=$(grep -A2 'attachments:' "$store" 2>/dev/null | sed -n 's/^ *- //p' | tail -1)
    printf '  観測: todo add attachments=[out/demo.mp4] → %s / 保存された添付 = %s\n' "$(printf '%s' "$out" | cut -c1-120)" "$saved"
    if [ "$legacy" = 1 ]; then
        [ "$saved" = "out/demo.mp4" ] && pass "[${arm}] 添付は相対のまま保存された = 修正前の形" \
            || fail "[${arm}] 修正前の腕なのに添付が相対のままでない"
    else
        case "$saved" in
            "$a/out/demo.mp4" | "$(real "$a")/out/demo.mp4") pass "[${arm}] 添付は A 基準の絶対パスで保存した" ;;
            *) fail "[${arm}] 添付が A 基準の絶対パスで保存されていない" ;;
        esac
    fi

    # 6. 呼び出し元の無いブリッジ（tako の外の MCP クライアント）の相対パス
    out=$(mcp_call "$arm" "" tako_open_dir '{"path":".","focus":false}')
    printf '  観測: 呼び出し元なしの open_dir "." → %s\n' "$out"
    if [ "$legacy" = 1 ]; then
        case "$out" in
            false*) pass "[${arm}] 呼び出し元なしでも黙って GUI の cwd で開いた = 修正前の形" ;;
            *) fail "[${arm}] 修正前の腕なのに断った" ;;
        esac
    else
        case "$out" in
            "true${TAB}"*"基準（ペインの cwd）が分からない"* | "true${TAB}"*"(the pane's cwd) is unknown"*)
                pass "[${arm}] 呼び出し元なしの相対は理由つきで断った（GUI の cwd で解かない）" ;;
            *) fail "[${arm}] 呼び出し元なしの相対を断っていない" ;;
        esac
    fi

    # 7. 絶対パスは呼び出し元なしでも今までどおり
    out=$(mcp_call "$arm" "" tako_file_op "{\"op\":\"create_file\",\"path\":\"$a\",\"name\":\"abs3076.txt\"}")
    [ -f "$a/abs3076.txt" ] && pass "[${arm}] 絶対パスの create_file は呼び出し元なしでも作れる" \
        || fail "[${arm}] 絶対パスの create_file が通らない: $out"

    stop_isolated_gui
}

run_arm new 0 || exit $?
run_arm legacy 1 || exit $?

echo
printf '%s PASS / %s FAIL  （置き場: %s）\n' "$PASS" "$FAIL" "$TMP"
[ "$FAIL" -eq 0 ]
