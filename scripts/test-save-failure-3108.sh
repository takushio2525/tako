#!/usr/bin/env bash
# test-save-failure-3108.sh — 隔離 GUI へ CLI を通し、保存できないときに `tako confirm-close` /
# `tako panel --sidebar-width` / `--show-hidden` / `tako recent clear` が成功と言わないことを確かめる（#3108）
#
# 入口は CLI（dispatch の ConfirmClose / Panel / RecentItems = MCP の tako_confirm_close / tako_panel /
# tako_recent と同じ 1 実装）。保存できない状態は 2 つ作る:
#
#   - config.yaml に読めない YAML を置く（`mutate_config` は壊れた config.yaml を上書きせずに断る設計）
#   - data dir を読めるが書けない（0555）にする（settings.json / recent.json の書き出しが作れない）
#
#   修正後の腕（`TAKO_3108_LEGACY=0`）: 3 本とも「設定の保存に失敗」で非 0 に終わり、GUI の状態も変えない
#   A/B の腕（`TAKO_3108_LEGACY=1`）  : 修正前の形 = 成功（終了コード 0）を返し、GUI の状態だけ変わる。
#                                     ファイルは変わらない（履歴は残ったまま cleared: true）
#
#   bash scripts/test-save-failure-3108.sh      （両方の腕を順に回す。1 回の起動で 1 つの腕）
#
# 境界も見る: 書けるように戻すと 3 本とも成功してファイルに残る・config.yaml が無い（初回）の切り替え。
#
# CI には登録しない（実ディスプレイが要る）。窓は常設の仮想ディスプレイ `tako-vd` へ出す（#1141 / #1150）。
# 落とすのは自分で起こしたプロセスだけ。
set -uo pipefail

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO_ROOT" || exit 1
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL

TMP=${TAKO_3108_TMP:-$(mktemp -d "${TMPDIR:-/tmp}/tako-3108-XXXXXX")}
mkdir -p "$TMP/home" "$TMP/zdot" "$TMP/opened-3108"
PASS=0; FAIL=0
pass() { PASS=$((PASS+1)); printf '  OK   %s\n' "$1"; }
fail() { FAIL=$((FAIL+1)); printf '  NG   %s\n' "$1"; }

# 起動は必ずヘルパ経由（#1490）
# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
isolated_gui_bins || exit 1
# 0555 にした置き場を戻してから GUI を落とす（一時 dir の後片付けが消せるように）
cleanup() {
    local d
    for d in "$TMP"/data-*; do
        # tako:chmod-ok 置き場の権限を戻す（スタブではない = 一時 dir の後片付けが消せるように）
        [ -d "$d" ] && chmod 755 "$d"
    done
    stop_isolated_gui
}
trap 'cleanup' EXIT

# ペインのプロンプトに実ユーザー名・実ホスト名を出さない（#927）
printf "PROMPT='tako %%1~ %%%% '\nRPROMPT=''\n" > "$TMP/zdot/.zshrc"

BROKEN='confirm_close: [unclosed'

# CLI を 1 回叩き、出力を $OUT・終了コードを $RC へ置く（出力は 1 行で見せる）
run() {
    OUT=$(iso_cli "$@" 2>&1)
    RC=$?
    printf '    $ tako %s\n      rc=%s %s\n' "$*" "$RC" "$(printf '%s' "$OUT" | tr '\n' ' ' | cut -c1-220)"
}

expect_refused() {
    local arm="$1" what="$2"
    if [ "$arm" = fixed ]; then
        if [ "$RC" -ne 0 ] && grep -q '設定の保存に失敗\|failed to save the settings' <<<"$OUT"; then
            pass "[${arm}] ${what}: 断る（rc=${RC}）"
        else
            fail "[${arm}] ${what}: 断らない（rc=${RC}）: ${OUT}"
        fi
    else
        if [ "$RC" -eq 0 ]; then
            pass "[${arm}] ${what}: 修正前の形 = 保存できないのに成功を返す（rc=0）"
        else
            fail "[${arm}] ${what}: 旧アームなのに断った（rc=${RC}）: ${OUT}"
        fi
    fi
}

run_arm() {
    local arm="$1" legacy="$2" data
    data="$TMP/data-$arm"
    mkdir -p "$data/orchestrator"
    printf '%s\n' "$BROKEN" > "$data/orchestrator/config.yaml"
    echo "=== 隔離 GUI（${arm}・TAKO_3108_LEGACY=${legacy}）==="
    # 腕ごとに置き場と器のソケットを分ける（前の腕の残りを拾わない）
    launch_isolated_gui "$TMP/run-$arm.log" \
        HOME="$TMP/home" ZDOTDIR="$TMP/zdot" \
        TAKO_PERSIST=0 TAKO_AUTORENAME=0 \
        TAKO_DATA_DIR="$data" TAKO_DISCOVERY_DIR="$TMP/disc-$arm" \
        TAKO_SESSIONS_FILE="$TMP/sessions-$arm.yaml" TAKO_PANE_LOG_DIR="$TMP/panelogs-$arm" \
        TAKO_TMUX_SOCKET="tako-3108-$arm-$$" \
        TAKO_3108_LEGACY="$legacy" || exit $?   # 面を用意できない = 4（未実測）で止まる
    if ! wait_isolated_gui "$TMP/run-$arm.log"; then
        fail "[${arm}] GUI へ繋がらない（ログ: $TMP/run-$arm.log）"
        stop_isolated_gui
        return 1
    fi

    echo "  -- 1. 閉じる確認: 壊れた config.yaml"
    run confirm-close
    run confirm-close off
    expect_refused "$arm" "confirm-close off（壊れた config.yaml）"
    run confirm-close
    if [ "$arm" = fixed ]; then
        grep -q '"enabled":true' <<<"$OUT" \
            && pass "[${arm}] 断ったので GUI の値は on のまま" \
            || fail "[${arm}] 断ったのに GUI の値が変わった: ${OUT}"
    else
        grep -q '"enabled":false' <<<"$OUT" \
            && pass "[${arm}] 修正前の形 = GUI のメモリだけ off（再起動で on へ戻る）" \
            || fail "[${arm}] 旧アームの GUI の値: ${OUT}"
    fi
    [ "$(cat "$data/orchestrator/config.yaml")" = "$BROKEN" ] \
        && pass "[${arm}] 壊れた config.yaml は上書きしない" \
        || fail "[${arm}] config.yaml が変わった"

    echo "  -- 2. 履歴を 1 件残してから、置き場を読めるが書けない（0555）にする"
    run open-in dir "$TMP/opened-3108"
    run recent list
    grep -q 'opened-3108' <<<"$OUT" \
        && pass "[${arm}] 履歴に 1 件ある" || fail "[${arm}] 履歴が残らない: ${OUT}"
    # tako:chmod-ok 置き場を読めるが書けない形にする（保存の失敗の注入。スタブではない）
    chmod 555 "$data"
    run panel
    local width_before
    width_before=$(printf '%s' "$OUT" | sed -n 's/.*"sidebar_width":\([0-9.]*\).*/\1/p')
    run panel --sidebar-width 300 --show-hidden on
    expect_refused "$arm" "panel --sidebar-width 300 --show-hidden on（書けない置き場）"
    run panel
    if [ "$arm" = fixed ]; then
        grep -q "\"sidebar_width\":${width_before}[,}]" <<<"$OUT" \
            && grep -q '"show_hidden":false' <<<"$OUT" \
            && pass "[${arm}] 断ったので幅（${width_before}）も隠しファイルも変わらない" \
            || fail "[${arm}] 断ったのに画面が変わった: ${OUT}"
    else
        grep -q '"sidebar_width":300' <<<"$OUT" \
            && pass "[${arm}] 修正前の形 = 画面にだけ当たる（settings.json に残らない）" \
            || fail "[${arm}] 旧アームの画面: ${OUT}"
    fi
    [ ! -e "$data/settings.json" ] || ! grep -q '"sidebar_width": 300' "$data/settings.json" \
        && pass "[${arm}] settings.json に 300 は残っていない" \
        || fail "[${arm}] 書けない置き場なのに settings.json に残った"
    run recent clear
    expect_refused "$arm" "recent clear（書けない置き場）"
    run recent list
    grep -q 'opened-3108' <<<"$OUT" \
        && pass "[${arm}] 履歴は消えずに残っている（修正後は断り・修正前は cleared: true と答えた）" \
        || fail "[${arm}] 書けない置き場なのに履歴が消えた: ${OUT}"

    echo "  -- 3. 書けるように戻す（境界: 3 本とも成功してファイルに残る・config.yaml が無い初回）"
    # tako:chmod-ok 置き場の権限を戻す（スタブではない）
    chmod 755 "$data"
    run recent clear
    [ "$RC" -eq 0 ] && pass "[${arm}] recent clear が通る" || fail "[${arm}] recent clear: rc=${RC}"
    run recent list
    grep -q 'opened-3108' <<<"$OUT" \
        && fail "[${arm}] 消したのに履歴が残る: ${OUT}" || pass "[${arm}] 履歴が消えた"
    run panel --sidebar-width 300 --show-hidden on
    [ "$RC" -eq 0 ] && grep -q '"sidebar_width": 300' "$data/settings.json" \
        && grep -q '"show_hidden_files": true' "$data/settings.json" \
        && pass "[${arm}] panel が通り settings.json に残る" \
        || fail "[${arm}] panel: rc=${RC} ${OUT}"
    rm -f "${data:?}/orchestrator/config.yaml"
    run confirm-close off
    [ "$RC" -eq 0 ] && grep -q 'confirm_close: false' "$data/orchestrator/config.yaml" \
        && pass "[${arm}] 初回（config.yaml が無い）の confirm-close off が通り config.yaml に残る" \
        || fail "[${arm}] confirm-close off（初回）: rc=${RC} ${OUT}"
    run confirm-close off
    [ "$RC" -eq 0 ] && pass "[${arm}] 同じ値をもう一度でも通る" || fail "[${arm}] 同じ値: rc=${RC}"

    stop_isolated_gui
}

run_arm fixed 0
run_arm legacy 1

echo "=== 結果: OK ${PASS} / NG ${FAIL}（置き場: ${TMP}）==="
[ "$FAIL" -eq 0 ]
