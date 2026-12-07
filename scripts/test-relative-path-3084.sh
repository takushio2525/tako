#!/bin/bash
# test-relative-path-3084.sh — #3084 の実経路: CLI も MCP も相対パスを素通ししていた 8 欄の基準
#
# 何を確かめるか:
#   隔離 GUI（仮想ディスプレイ tako-vd）を**プロセスの cwd = B** で起こし、cwd = A のペイン（呼び出し元）を作る。
#   CLI は A から（呼び手のシェルの cwd = A・`TAKO_PANE_ID` = 呼び出し元）、MCP は呼び出し元を `TAKO_PANE_ID` にした
#   `tako mcp serve` から（ブリッジのプロセスの cwd = C）、同じ相対パスを 8 欄へ渡し、どの基準で解かれたかを読む:
#     split の cwd・links の cwd・projects の cwd・profiles の cwd・remote shortcuts の path・
#     config share の path / target・context-budget の cwd・task gate の cwd・send の添付
#   A / B / C の 3 つに同じ名前のもの（sub・share・repo・att3084.txt ほか）を置き、中身や種類を変えて見分ける。
#   A/B: `TAKO_3084_LEGACY=1` の GUI と CLI を別の置き場で起こし、同じ呼び出しが修正前の形になることを見る。
#
# 使い方:
#   bash scripts/test-relative-path-3084.sh
#   T3084_OBSERVE=1 bash scripts/test-relative-path-3084.sh   # 判定せず観測だけを出す（修正前の木で表を作る）
#   T3084_ARMS="new" bash scripts/test-relative-path-3084.sh  # 腕を絞る（既定は "new legacy"）
#   終了コード: 0 = 全部 PASS / 1 = どれか FAIL / 4 = 仮想ディスプレイを用意できない（未実測）
#
# 安全: 本番の GUI・本番の data dir・本物の HOME には触らない（CLI は env -i で必要な env だけを渡し、
#   HOME も置き場もすべて一時 dir。落とすのは自分で起こした GUI の pid だけ）。ファイルを作るのは一時 dir の中だけ

set -uo pipefail

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO_ROOT" || exit 1
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL

TMP=${TAKO_3084_TMP:-$(mktemp -d "${TMPDIR:-/tmp}/tako-3084-XXXXXX")}
mkdir -p "$TMP/home" "$TMP/zdot"
OBSERVE=${T3084_OBSERVE:-0}
ARMS=${T3084_ARMS:-"new legacy"}
PASS=0
FAIL=0
TAB=$'\t'
pass() { PASS=$((PASS+1)); printf '  OK   %s\n' "$1"; }
fail() { FAIL=$((FAIL+1)); printf '  NG   %s\n' "$1"; }
obs() { printf '  観測: %s\n' "$1"; }

. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
isolated_gui_bins || exit 1
trap 'stop_isolated_gui' EXIT

printf "PROMPT='tako %%1~ %%%% '\nRPROMPT=''\n" > "$TMP/zdot/.zshrc"

# 物理パス（macOS の一時 dir は /var → /private/var のリンクの下）
real() { (cd "$1" 2>/dev/null && pwd -P); }

# 値に含まれる基準の名前（A = 呼び出し元 / B = GUI のプロセスの cwd / C = ブリッジ・送り先の cwd）
# 物理パス（`pwd -P`）でも表記どおりのパス（/tmp ↔ /private/tmp）でも当てる
basis() {
    local v="$1"
    case "$v" in
        *"$RA"* | *"$A"*) echo "A" ;;
        *"$RB"* | *"$B"*) echo "B" ;;
        *"$RC"* | *"$C"*) echo "C" ;;
        *) echo "?" ;;
    esac
}

# 保存された値の形: 絶対パスなら「基準/末尾の名前」、相対なら「相対:値」（無ければ「無し」）
saved_form() {
    case "$1" in
        "") echo 無し ;;
        /*) echo "$(basis "$1")/${1##*/}" ;;
        *) echo "相対:$1" ;;
    esac
}

# 判定（観測だけのときは数えない）。$1 = 期待・$2 = 実際・$3 = 説明
expect() {
    [ "$OBSERVE" = 1 ] && return 0
    if [ "$1" = "$2" ]; then pass "$3（$2）"; else fail "$3（期待 $1・実際 $2）"; fi
}

# MCP の 1 回の呼び出し（ブリッジのプロセスの cwd = C）。$1 = 腕・$2 = 呼び出し元（空 = 無し）・$3 = ツール・
# $4 = arguments の JSON。応答を「isError<TAB>text」の 1 行で出す
mcp_call() {
    local arm="$1" caller="$2" tool="$3" args="$4" sock token
    sock="$TMP/data-$arm/tako.sock"
    [ -f "$TMP/data-$arm/tako.sock.path" ] && sock="$(cat "$TMP/data-$arm/tako.sock.path")"
    token="$(cat "$TMP/data-$arm/token" 2>/dev/null)"
    if [ -z "$sock" ] || [ -z "$token" ]; then
        printf 'true\t隔離 GUI の socket / token が空（本番へ繋がないよう止めた）\n'
        return 0
    fi
    local -a pane_env=()
    [ -n "$caller" ] && pane_env=(TAKO_PANE_ID="$caller")
    printf '%s\n' \
        '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3084","version":"0"}}}' \
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"$tool\",\"arguments\":$args}}" |
        (cd "$C" && env -i PATH="/usr/bin:/bin:/usr/sbin:/sbin" HOME="$TMP/home" LANG=ja_JP.UTF-8 \
            TAKO_ISOLATED=1 TAKO_DISCOVERY_DIR="$TMP/disc-$arm" TAKO_DATA_DIR="$TMP/data-$arm" \
            TAKO_ORCHESTRATOR_DIR="$TMP/orch-$arm" TAKO_3084_LEGACY="$LEGACY" \
            TAKO_SOCKET="$sock" TAKO_TOKEN="$token" ${pane_env[@]+"${pane_env[@]}"} \
            "$TAKO_BIN" mcp serve 2>/dev/null) |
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

# CLI の 1 回の呼び出し（呼び手のシェルの cwd = $CLI_CWD・既定 A。env -i で必要な env だけ）。stdout と stderr を 1 行へ
cli() {
    local caller="$1"
    shift
    (cd "${CLI_CWD:-$A}" && env -i PATH="/usr/bin:/bin:/usr/sbin:/sbin" HOME="$TMP/home" LANG=ja_JP.UTF-8 \
        TAKO_ISOLATED=1 TAKO_DISCOVERY_DIR="$TMP/disc-$ARM" TAKO_DATA_DIR="$TMP/data-$ARM" \
        TAKO_ORCHESTRATOR_DIR="$TMP/orch-$ARM" TAKO_3084_LEGACY="$LEGACY" \
        TAKO_PANE_ID="$caller" "$TAKO_BIN" "$@" 2>&1) | tr '\n' ' '
}

# JSON の欄（無ければ空）。$1 = ドット区切りの道・$2 = JSON
field() { python3 -I -c 'import json,sys
try:
    v = json.loads(sys.argv[1])
    for k in sys.argv[2].split("."):
        v = v[int(k)] if isinstance(v, list) else v[k]
    print(v if v is not None else "")
except Exception:
    print("")' "$2" "$1"; }

# remote shortcuts の remove の応答から、消えた方（A / B）か断りかを読む（MCP は isError<TAB>JSON・CLI は JSON）。
# 応答の一覧に A/sub と B/sub のどちらが残ったかで見る（`removed` は id）
removed_of() {
    local out="$1" body a=0 b=0
    case "$out" in
        *"絶対パス"* | *"absolute"*) echo 断り; return ;;
    esac
    body="${out#*$TAB}"
    case "$body" in *"\"$RA/sub\""*) a=1 ;; esac
    case "$body" in *"\"$RB/sub\""*) b=1 ;; esac
    case "$a$b" in
        01) echo A ;;
        10) echo B ;;
        *) echo "?" ;;
    esac
}

# 書かれるまで待って中身を読む（無ければ空）
wait_read() {
    local i
    for i in $(seq 1 60); do
        [ -s "$1" ] && break
        sleep 0.1
    done
    cat "$1" 2>/dev/null
}

run_arm() {
    ARM="$1"
    LEGACY="$2"
    A="$TMP/$ARM/a"
    B="$TMP/$ARM/b"
    C="$TMP/$ARM/c"
    local d out caller dest v
    for d in "$A" "$B" "$C"; do
        mkdir -p "$d/sub" "$d/share" "$d/repo"
        printf 'x\n' > "$d/share/keep"
    done
    RA=$(real "$A")
    RB=$(real "$B")
    RC=$(real "$C")
    # links: A/sub/x3084.d はファイル・B/sub/x3084.d はフォルダ（応答の is_dir で見分ける。材料は `./x3084.d`）
    printf 'a\n' > "$A/sub/x3084.d"
    mkdir -p "$B/sub/x3084.d" "$C/sub/x3084.d"
    # context-budget: AGENTS.md の大きさで見分ける（A = 300 B・B = 20 B・C = 50 B）
    head -c 300 /dev/zero | tr '\0' 'a' > "$A/sub/AGENTS.md"
    head -c 20 /dev/zero | tr '\0' 'b' > "$B/sub/AGENTS.md"
    head -c 50 /dev/zero | tr '\0' 'c' > "$C/sub/AGENTS.md"
    # task gate: 印は A/sub にだけ置く
    : > "$A/sub/marker3084"
    # 添付: 中身で見分ける
    printf 'A' > "$A/att3084.txt"
    printf 'B' > "$B/att3084.txt"
    printf 'C' > "$C/att3084.txt"

    echo "=== 隔離 GUI（${ARM}・TAKO_3084_LEGACY=${LEGACY}・GUI のプロセスの cwd = B）==="
    cd "$B" || exit 1
    launch_isolated_gui "$TMP/run-$ARM.log" \
        HOME="$TMP/home" ZDOTDIR="$TMP/zdot" \
        TAKO_PERSIST=0 TAKO_AUTORENAME=0 \
        TAKO_DATA_DIR="$TMP/data-$ARM" TAKO_DISCOVERY_DIR="$TMP/disc-$ARM" \
        TAKO_ORCHESTRATOR_DIR="$TMP/orch-$ARM" \
        TAKO_SESSIONS_FILE="$TMP/sessions-$ARM.yaml" TAKO_PANE_LOG_DIR="$TMP/panelogs-$ARM" \
        TAKO_TMUX_SOCKET="tako-3084-$ARM-$$" \
        TAKO_3084_LEGACY="$LEGACY" || exit $?   # 面を用意できない = 4（未実測）で止まる
    cd "$REPO_ROOT" || exit 1
    if ! wait_isolated_gui "$TMP/run-$ARM.log"; then
        fail "[${ARM}] GUI へ繋がらない（ログ: $TMP/run-$ARM.log）"
        stop_isolated_gui
        return 1
    fi
    obs "GUI（pid ${ISOLATED_GUI_PID}）のプロセスの cwd = $(lsof -a -p "$ISOLATED_GUI_PID" -d cwd -Fn 2>/dev/null | sed -n 's/^n//p' | head -1)（B = ${RB}）"

    out=$(mcp_call "$ARM" "" tako_create_tab "{\"cwd\":\"$A\",\"title\":\"caller3084\"}")
    caller=$(field pane "${out#*$TAB}")
    if [ -z "$caller" ]; then
        fail "[${ARM}] 呼び出し元のペインを作れない: ${out}"
        stop_isolated_gui
        return 1
    fi
    out=$(mcp_call "$ARM" "" tako_split_pane "{\"pane\":$caller,\"cwd\":\"$C\"}")
    dest=$(field pane "${out#*$TAB}")
    obs "呼び出し元のペイン = ${caller}（cwd = A = ${RA}）・送り先のペイン = ${dest}（cwd = C = ${RC}）"

    # 1. split の cwd（新しいペインで pwd を書かせる）
    mcp_call "$ARM" "$caller" tako_split_pane "{\"cwd\":\"sub\",\"command\":[\"/bin/sh\",\"-c\",\"pwd -P > $TMP/$ARM/split-mcp.txt\"]}" >/dev/null
    v=$(wait_read "$TMP/$ARM/split-mcp.txt")
    obs "[MCP] split cwd=sub → 新しいペインの pwd = ${v:-（起きない）}"
    expect "$([ "$LEGACY" = 1 ] && echo B || echo A)" "$(basis "$v")" "[${ARM}] MCP split の相対 cwd の基準"
    cli "$caller" split --cwd sub -- /bin/sh -c "pwd -P > $TMP/$ARM/split-cli.txt" >/dev/null
    v=$(wait_read "$TMP/$ARM/split-cli.txt")
    obs "[CLI] split --cwd sub → 新しいペインの pwd = ${v:-（起きない）}"
    expect "$([ "$LEGACY" = 1 ] && echo B || echo A)" "$(basis "$v")" "[${ARM}] CLI split の相対 cwd の基準"

    # 1b. `..` を含む相対（sub/.. は呼び出し元なら A・GUI のプロセスの cwd なら B）
    mcp_call "$ARM" "$caller" tako_split_pane "{\"cwd\":\"sub/..\",\"command\":[\"/bin/sh\",\"-c\",\"pwd -P > $TMP/$ARM/split-up.txt\"]}" >/dev/null
    v=$(wait_read "$TMP/$ARM/split-up.txt")
    obs "[MCP] split cwd=sub/.. → 新しいペインの pwd = ${v:-（起きない）}"
    expect "$([ "$LEGACY" = 1 ] && echo B || echo A)" "$(basis "$v")" "[${ARM}] MCP split の .. を含む相対 cwd の基準"

    # 2. links の cwd（x3084.d が A ではファイル・B / C ではフォルダ）
    out=$(mcp_call "$ARM" "$caller" tako_links '{"text":"see ./x3084.d here","cwd":"sub"}')
    v="cwd=$(field cwd "${out#*$TAB}") is_dir=$(field links.0.is_dir "${out#*$TAB}")"
    obs "[MCP] links cwd=sub → $v"
    if [ "$LEGACY" = 1 ]; then
        expect "sub/True" "$(field cwd "${out#*$TAB}")/$(field links.0.is_dir "${out#*$TAB}")" "[${ARM}] MCP links は相対のまま GUI の cwd で is_dir を見る"
    else
        expect "A/False" "$(basis "$(field cwd "${out#*$TAB}")")/$(field links.0.is_dir "${out#*$TAB}")" "[${ARM}] MCP links の相対 cwd の基準"
    fi
    out=$(cli "$caller" links --text "see ./x3084.d here" --cwd sub)
    v="cwd=$(field cwd "$out") is_dir=$(field links.0.is_dir "$out")"
    obs "[CLI] links --cwd sub → $v"
    if [ "$LEGACY" = 1 ]; then
        expect "sub/True" "$(field cwd "$out")/$(field links.0.is_dir "$out")" "[${ARM}] CLI links は相対のまま GUI の cwd で is_dir を見る"
    else
        expect "A/False" "$(basis "$(field cwd "$out")")/$(field links.0.is_dir "$out")" "[${ARM}] CLI links の相対 cwd の基準"
    fi

    # 3. orchestrator projects add の cwd（projects.yaml に保存された値）
    out=$(mcp_call "$ARM" "$caller" tako_orchestrator_projects '{"action":"add","key":"p3084m","cwd":"sub"}')
    v=$(grep -A1 '^  p3084m:' "$TMP/orch-$ARM/projects.yaml" 2>/dev/null | sed -n 's/^ *cwd: *//p' | tr -d "'\"")
    obs "[MCP] projects add cwd=sub → 応答 $(printf '%s' "$out" | cut -c1-120) / 保存 = ${v:-（無し）}"
    expect "$([ "$LEGACY" = 1 ] && echo 相対:sub || echo A/sub)" "$(saved_form "$v")" "[${ARM}] MCP projects add が保存した cwd"
    out=$(cli "$caller" orchestrator projects add --key p3084c --cwd sub)
    v=$(grep -A1 '^  p3084c:' "$TMP/orch-$ARM/projects.yaml" 2>/dev/null | sed -n 's/^ *cwd: *//p' | tr -d "'\"")
    obs "[CLI] projects add --cwd sub → $(printf '%s' "$out" | cut -c1-120) / 保存 = ${v:-（無し）}"
    expect "$([ "$LEGACY" = 1 ] && echo 相対:sub || echo A/sub)" "$(saved_form "$v")" "[${ARM}] CLI projects add が保存した cwd"
    # `~/` の形は今までどおりそのまま保存する（読む側が展開する。デバイス間共有の形）
    out=$(cli "$caller" orchestrator projects add --key p3084t --cwd '~/proj3084')
    v=$(grep -A1 '^  p3084t:' "$TMP/orch-$ARM/projects.yaml" 2>/dev/null | sed -n 's/^ *cwd: *//p' | tr -d "'\"")
    obs "[CLI] projects add --cwd '~/proj3084' → 保存 = ${v:-（無し）}"
    expect "~/proj3084" "$v" "[${ARM}] CLI projects add の ~/ はそのまま保存する"
    out=$(mcp_call "$ARM" "$caller" tako_orchestrator_projects '{"action":"add","key":"p3084u","cwd":"~/proj3084"}')
    v=$(grep -A1 '^  p3084u:' "$TMP/orch-$ARM/projects.yaml" 2>/dev/null | sed -n 's/^ *cwd: *//p' | tr -d "'\"")
    obs "[MCP] projects add cwd=~/proj3084 → 保存 = ${v:-（無し）}"
    expect "~/proj3084" "$v" "[${ARM}] MCP projects add の ~/ はそのまま保存する"

    # 4. orchestrator profiles set の cwd（#1056 から相対は断る）
    out=$(mcp_call "$ARM" "$caller" tako_orchestrator_profiles '{"action":"set","name":"p3084m","cwd":"sub"}')
    obs "[MCP] profiles set cwd=sub → $(printf '%s' "$out" | cut -c1-160)"
    case "$out" in true*"絶対パス"* | true*"absolute"*) v=断り ;; *) v=通った ;; esac
    expect 断り "$v" "[${ARM}] MCP profiles set の相対 cwd"
    out=$(cli "$caller" orchestrator profiles set p3084c --cwd sub)
    obs "[CLI] profiles set --cwd sub → $(printf '%s' "$out" | cut -c1-160)"
    case "$out" in *"絶対パス"* | *"absolute"*) v=断り ;; *) v=通った ;; esac
    expect 断り "$v" "[${ARM}] CLI profiles set の相対 cwd"

    # 5. remote shortcuts の path（add は相対を断る・remove は相対をどこで解くか）
    out=$(mcp_call "$ARM" "$caller" tako_remote_shortcuts '{"action":"add","path":"sub"}')
    obs "[MCP] remote shortcuts add path=sub → $(printf '%s' "$out" | cut -c1-120)"
    case "$out" in true*"絶対パス"* | true*"absolute"*) v=断り ;; *) v=通った ;; esac
    expect 断り "$v" "[${ARM}] MCP remote shortcuts add の相対"
    out=$(cli "$caller" remote shortcuts add sub)
    obs "[CLI] remote shortcuts add sub → $(printf '%s' "$out" | cut -c1-120)"
    case "$out" in *"絶対パス"* | *"absolute"*) v=断り ;; *) v=通った ;; esac
    expect 断り "$v" "[${ARM}] CLI remote shortcuts add の相対"
    cli "$caller" remote shortcuts add "$A/sub" >/dev/null
    cli "$caller" remote shortcuts add "$B/sub" >/dev/null
    out=$(mcp_call "$ARM" "$caller" tako_remote_shortcuts '{"action":"remove","path":"sub"}')
    v=$(removed_of "$out")
    obs "[MCP] remote shortcuts remove path=sub → 消えた方 = ${v}（$(printf '%s' "$out" | cut -c1-80)）"
    expect "$([ "$LEGACY" = 1 ] && echo B || echo 断り)" "$v" "[${ARM}] MCP remote shortcuts remove の相対"
    cli "$caller" remote shortcuts add "$A/sub" >/dev/null
    cli "$caller" remote shortcuts add "$B/sub" >/dev/null
    out=$(cli "$caller" remote shortcuts remove sub)
    v=$(removed_of "$out")
    obs "[CLI] remote shortcuts remove sub → 消えた方 = ${v}（$(printf '%s' "$out" | cut -c1-80)）"
    expect "$([ "$LEGACY" = 1 ] && echo A || echo 断り)" "$v" "[${ARM}] CLI remote shortcuts remove の相対"

    # 6. config share の path / target（断りの文に解いたパスが出る = 何も書かずに基準を見る）
    out=$(mcp_call "$ARM" "$caller" tako_config_share '{"action":"init","path":"share"}')
    obs "[MCP] config init path=share → $(printf '%s' "$out" | cut -c1-200)"
    expect "$([ "$LEGACY" = 1 ] && echo B || echo A)" "$(basis "$out")" "[${ARM}] MCP config init の相対 path の基準"
    out=$(cli "$caller" config init --path share)
    obs "[CLI] config init --path share → $(printf '%s' "$out" | cut -c1-200)"
    expect A "$(basis "$out")" "[${ARM}] CLI config init の相対 path の基準"
    out=$(mcp_call "$ARM" "$caller" tako_config_share '{"action":"link","target":"repo"}')
    obs "[MCP] config link target=repo → $(printf '%s' "$out" | cut -c1-200)"
    expect "$([ "$LEGACY" = 1 ] && echo B || echo A)" "$(basis "$out")" "[${ARM}] MCP config link の相対 target の基準"
    out=$(cli "$caller" config link repo)
    obs "[CLI] config link repo → $(printf '%s' "$out" | cut -c1-200)"
    expect A "$(basis "$out")" "[${ARM}] CLI config link の相対 target の基準"

    # 7. context-budget の cwd（AGENTS.md の大きさ: A = 300・B = 20・C = 50）
    out=$(mcp_call "$ARM" "$caller" tako_context_budget '{"cwd":"sub"}')
    v=$(python3 -I -c 'import json,sys
try:
    d = json.loads(sys.argv[1])
    print(next((str(i.get("bytes")) for i in d.get("items", []) if str(i.get("path","")).endswith("AGENTS.md")), ""))
except Exception:
    print("")' "${out#*$TAB}")
    obs "[MCP] context_budget cwd=sub → AGENTS.md の大きさ = ${v:-（無し）}（$(printf '%s' "$out" | cut -c1-100)）"
    expect "$([ "$LEGACY" = 1 ] && echo 20 || echo 300)" "$v" "[${ARM}] MCP context_budget の相対 cwd が読んだ AGENTS.md"
    out=$(cli "$caller" context-budget --cwd sub --json)
    v=$(python3 -I -c 'import json,sys
try:
    d = json.loads(sys.argv[1])
    print(next((str(i.get("bytes")) for i in d.get("items", []) if str(i.get("path","")).endswith("AGENTS.md")), ""))
except Exception:
    print("")' "$out")
    obs "[CLI] context-budget --cwd sub → AGENTS.md の大きさ = ${v:-（無し）}"
    expect 300 "$v" "[${ARM}] CLI context-budget の相対 cwd が読んだ AGENTS.md"

    # 8. task gate の cwd（保存された値と、C から check したときに印 A/sub/marker3084 が見えるか）
    out=$(mcp_call "$ARM" "$caller" tako_task_gate '{"task_id":"g3084m","criteria":[{"id":"m","kind":{"type":"command","cmd":"test -f marker3084"}}],"cwd":"sub"}')
    v=$(field cwd "${out#*$TAB}")
    obs "[MCP] task gate set cwd=sub → 保存 = ${v:-（無し）}"
    expect "$([ "$LEGACY" = 1 ] && echo 相対:sub || echo A/sub)" "$(saved_form "$v")" "[${ARM}] MCP task gate が保存した cwd"
    out=$(mcp_call "$ARM" "$caller" tako_task_gate_check '{"task_id":"g3084m"}')
    v=$(field overall "${out#*$TAB}")
    obs "[MCP] task gate check（ブリッジの cwd = C）→ overall = ${v:-（無し）}"
    expect "$([ "$LEGACY" = 1 ] && echo failed || echo passed)" "$v" "[${ARM}] MCP task gate check が印を見つけたか"
    out=$(cli "$caller" task gate set g3084c --command "test -f marker3084" --cwd sub --json)
    v=$(field cwd "$out")
    obs "[CLI] task gate set --cwd sub → 保存 = ${v:-（無し）}"
    expect "$([ "$LEGACY" = 1 ] && echo 相対:sub || echo A/sub)" "$(saved_form "$v")" "[${ARM}] CLI task gate が保存した cwd"
    out=$(CLI_CWD="$C" cli "$caller" task gate check g3084c --json)
    # 前置きの診断（`[gate check] …`）の後ろの JSON を読む
    v=$(field overall "{${out#*\{}")
    obs "[CLI] task gate check（シェルの cwd = C）→ overall = ${v:-（無し）}（$(printf '%s' "$out" | cut -c1-160)）"
    expect "$([ "$LEGACY" = 1 ] && echo failed || echo passed)" "$v" "[${ARM}] CLI task gate check が印を見つけたか"

    # 9. send の添付（送り先 = cwd が C のペイン。基準は送り先ではなく呼び出し元）
    out=$(mcp_call "$ARM" "$caller" tako_send_input "{\"pane\":$dest,\"text\":\"x\",\"newline\":false,\"attachments\":[\"att3084.txt\"]}")
    v=$(field attachments.0.path "${out#*$TAB}")
    [ -z "$v" ] && v=$(field attachments.0 "${out#*$TAB}")
    obs "[MCP] send attachments=[att3084.txt] → $(printf '%s' "$out" | cut -c1-200) / 写した中身 = $(cat "$v" 2>/dev/null)"
    if [ "$LEGACY" = 1 ]; then
        case "$out" in true*) v=断り ;; *) v="$(cat "$v" 2>/dev/null)" ;; esac
        expect 断り "$v" "[${ARM}] MCP send の相対の添付"
    else
        expect A "$(cat "$v" 2>/dev/null)" "[${ARM}] MCP send の相対の添付の基準"
    fi
    out=$(cli "$caller" send --pane "$dest" --no-newline --attach att3084.txt x)
    v=$(printf '%s\n' "$out" | sed -n 's/.*path=\([^ ]*att3084[^ ]*\).*/\1/p' | tail -1)
    obs "[CLI] send --attach att3084.txt → $(printf '%s' "$out" | cut -c1-200) / 写した中身 = $(cat "$v" 2>/dev/null)"
    expect A "$(cat "$v" 2>/dev/null)" "[${ARM}] CLI send の相対の添付の基準"

    # 10. 呼び出し元の無い MCP の相対（GUI の cwd で解かずに日英の理由で断る）・絶対パスは今までどおり
    out=$(mcp_call "$ARM" "" tako_context_budget '{"cwd":"sub"}')
    obs "[MCP] 呼び出し元なしの context_budget cwd=sub → $(printf '%s' "$out" | cut -c1-160)"
    if [ "$LEGACY" = 1 ]; then
        case "$out" in false*) v=通った ;; *) v=断り ;; esac
        expect 通った "$v" "[${ARM}] 呼び出し元なしでも黙って GUI の cwd で測った = 修正前の形"
    else
        case "$out" in "true${TAB}"*"基準（ペインの cwd）が分からない"* | "true${TAB}"*"(the pane's cwd) is unknown"*) v=断り ;; *) v=通った ;; esac
        expect 断り "$v" "[${ARM}] 呼び出し元なしの相対は理由つきで断る"
    fi
    out=$(mcp_call "$ARM" "" tako_orchestrator_projects "{\"action\":\"add\",\"key\":\"p3084abs\",\"cwd\":\"$A\"}")
    v=$(grep -A1 '^  p3084abs:' "$TMP/orch-$ARM/projects.yaml" 2>/dev/null | sed -n 's/^ *cwd: *//p' | tr -d "'\"")
    expect "$A" "$v" "[${ARM}] 絶対パスの projects add は呼び出し元なしでもそのまま保存する"

    stop_isolated_gui
}

for arm in $ARMS; do
    case "$arm" in
        new) run_arm new 0 || exit $? ;;
        legacy) run_arm legacy 1 || exit $? ;;
    esac
done

echo
if [ "$OBSERVE" = 1 ]; then
    printf '観測のみ（置き場: %s）\n' "$TMP"
    exit 0
fi
printf '%s PASS / %s FAIL  （置き場: %s）\n' "$PASS" "$FAIL" "$TMP"
[ "$FAIL" -eq 0 ]
