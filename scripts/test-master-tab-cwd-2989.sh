#!/bin/bash
# test-master-tab-cwd-2989.sh — `tako master --tab` の新しいタブがプロファイルの cwd で開くかの実経路（#2989）
#
# 何を見るか（同じバイナリ・同じ隔離 GUI の 1 本で A/B）:
#   1. cwd を持つプロファイルの `tako master -p2989 --tab`: 新しいタブのペインの cwd（`tako list`）と、
#      そのペインで起きた偽 claude の `$PWD` がプロファイルの cwd
#   2. 同じものを `TAKO_2989_LEGACY=1`（修正前）で: アプリの既定のフォルダ（プロファイルの cwd ではない）
#   3. cwd の無いプロファイル（`-n2989`）: 修正の前後でアプリの既定（2 と同じフォルダ）
#   4. `tako solo -p2989 --tab`: プロファイルの cwd（master と揃った）
#   5. 無いフォルダを cwd に持つプロファイル（`-m2989`）: master / solo ともタブを作らずに断る
#
# 本物の claude は起こさない: 偽の claude を砂場の bin（絶対パス）に置き、GUI と CLI の PATH の先頭へ。
#   HOME も砂場なので、本物の claude（利用者のホームの `.local/bin`）はペインの PATH に載らない。
#   自動リネームは止める（isolated-gui.sh の既定）。本番の tako・/Applications・本物のプロファイルには触らない
#   （プロファイルは砂場の TAKO_DATA_DIR の下）。
#
# 使い方: bash scripts/test-master-tab-cwd-2989.sh（KEEP=1 で置き場を残す）
# 終了コード: 0 = 全部 OK / 1 = NG あり / 4 = 未実測（仮想ディスプレイを用意できない等）
set -u

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"

PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
bad() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check() { if [ "$1" = "1" ]; then pass "$2"; else bad "$2"; fi; }

command -v jq >/dev/null 2>&1 || { echo "未実測: jq が無い"; exit 4; }

# 本番 GUI を指す env・呼び出し元の claude の印を落とす（#1449 / #1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  CLAUDE_CODE_PLUGIN_DIRS TAKO_CLI TAKO_ORCHESTRATOR_DIR TAKO_DISCOVERY_DIR TMUX TAKO_2989_LEGACY
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE CLAUDE_CODE_ENTRYPOINT
unset CLAUDE_CONFIG_DIR ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN ANTHROPIC_BASE_URL

isolated_gui_bins || exit 1

# 置き場（偽の GUI の socket が sun_path に収まるよう /tmp の短い名前）
TMP="$(mktemp -d /tmp/t2989-XXXXXX)"
TMP="$(cd "$TMP" && pwd -P)"
cleanup() {
  [ -n "${ISOLATED_GUI_PID:-}" ] && stop_isolated_gui "$ISOLATED_GUI_PID"
  if [ -n "${KEEP:-}" ]; then
    echo "置き場を残した: $TMP"
  else
    rm -rf "${TMP:?}"
  fi
}
trap cleanup EXIT

GHOME="$TMP/home"
BIN="$TMP/bin"
PROJ="$TMP/proj"
MISSING="$TMP/nope"
mkdir -p "$GHOME" "$BIN" "$PROJ" "$TMP/data" "$TMP/disc"
export TAKO_DATA_DIR="$TMP/data"
export TAKO_DISCOVERY_DIR="$TMP/disc"
export TAKO_PERSIST=0

# 偽 claude: master / solo の起動の行（`TAKO_ORCHESTRATOR_ROLE` 付き）で起きたら、起きたフォルダを 1 行残して
# 終わる。GUI の版の問い合わせ（`claude --version`）も偽物が受けるので、role の無い呼び出しは記録しない。
# 場所は `pwd -P`（実際の cwd。env の PWD は親から受け継いだ古い値のことがある）
cat >"$BIN/claude" <<SH
#!/bin/sh
[ -n "\${TAKO_ORCHESTRATOR_ROLE:-}" ] || exit 0
printf '%s %s\n' "\$TAKO_ORCHESTRATOR_ROLE" "\$(pwd -P)" >> "$TMP/claude-cwd.log"
exit 0
SH
fake_exec_warm "$BIN/claude" || exit 1
PANE_PATH="$BIN:/usr/bin:/bin:/usr/sbin:/sbin"

# プロファイル（master / solo とも、cwd あり / なし / 無いフォルダ）
for kind in profiles solo-profiles; do
  dir="$TAKO_DATA_DIR/orchestrator/$kind"
  mkdir -p "$dir"
  printf "cwd: '%s'\n" "$PROJ" >"$dir/p2989.yaml"
  printf 'effort: high\n' >"$dir/n2989.yaml"
  printf "cwd: '%s'\n" "$MISSING" >"$dir/m2989.yaml"
done

# CLI（この木のビルド）。HOME と発見の置き場は砂場、PATH の先頭は偽 claude
cli() {
  env -u TAKO_SOCKET -u TAKO_PANE_ID TAKO_ISOLATED=1 HOME="$GHOME" SHELL=/bin/zsh \
    TAKO_DATA_DIR="$TAKO_DATA_DIR" TAKO_DISCOVERY_DIR="$TAKO_DISCOVERY_DIR" \
    PATH="$PANE_PATH" "$TAKO_BIN" "$@"
}

launch_isolated_gui "$TMP/app.log" "HOME=$GHOME" "SHELL=/bin/zsh" "TAKO_PERSIST=0" \
  "PATH=$PANE_PATH" || exit $?
if ! wait_isolated_gui "$TMP/app.log"; then
  echo "未実測: 隔離 GUI が起動しない（$TMP/app.log）"
  exit 4
fi
if [ "$(cli list | jq '.tabs | length')" != "1" ]; then
  echo "繋がった先が隔離インスタンスではない。中止する"
  exit 1
fi

# launch = CLI を砂場の HOME から叩く / newest_pane_cwd = 最後のタブ（作った新しいタブ）のペインの cwd /
# wait_claude_lines = 偽 claude の記録が N 行になるまで待つ（起動の行は作りたてのシェルの準備を待って届く = #2826）
LAUNCHED=0
launch() {
  local label="$1"
  shift
  (cd "$GHOME" && cli "$@") >"$TMP/out-$label.txt" 2>&1
  echo "$?" >"$TMP/code-$label.txt"
}
newest_pane_cwd() {
  cli list | jq -r '.tabs[-1].panes[0].cwd // "null"'
}
tab_count() {
  cli list | jq '.tabs | length'
}
wait_claude_lines() {
  local want="$1" i=0
  while [ "$i" -lt 90 ]; do
    [ -f "$TMP/claude-cwd.log" ] && [ "$(wc -l <"$TMP/claude-cwd.log" | tr -d ' ')" -ge "$want" ] && return 0
    sleep 1
    i=$((i + 1))
  done
  return 1
}

echo "== 1. master -p2989 --tab（修正後）"
launch new master -p2989 --tab
LAUNCHED=$((LAUNCHED + 1))
NEW_CWD="$(newest_pane_cwd)"
wait_claude_lines "$LAUNCHED" || bad "偽 claude が起きない（1）"
NEW_PWD="$(sed -n "${LAUNCHED}p" "$TMP/claude-cwd.log" | cut -d' ' -f2-)"
echo "  tako list の新しいタブのペインの cwd: $NEW_CWD / 偽 claude の PWD: $NEW_PWD"
check "$([ "$(cat "$TMP/code-new.txt")" = 0 ] && echo 1 || echo 0)" "master --tab が成功する"
check "$([ "$NEW_CWD" = "$PROJ" ] && echo 1 || echo 0)" "新しいタブのペインの cwd がプロファイルの cwd"
check "$([ "$NEW_PWD" = "$PROJ" ] && echo 1 || echo 0)" "master（偽 claude）がプロファイルの cwd で起きた"

echo "== 2. master -p2989 --tab（TAKO_2989_LEGACY=1 = 修正前）"
TAKO_2989_LEGACY=1 launch legacy master -p2989 --tab
LAUNCHED=$((LAUNCHED + 1))
OLD_CWD="$(newest_pane_cwd)"
wait_claude_lines "$LAUNCHED" || bad "偽 claude が起きない（2）"
OLD_PWD="$(sed -n "${LAUNCHED}p" "$TMP/claude-cwd.log" | cut -d' ' -f2-)"
echo "  tako list の新しいタブのペインの cwd: $OLD_CWD / 偽 claude の PWD: $OLD_PWD"
check "$([ "$OLD_CWD" != "$PROJ" ] && [ "$OLD_CWD" != null ] && echo 1 || echo 0)" \
  "修正前は新しいタブのペインの cwd がプロファイルの cwd ではない（${OLD_CWD}）"
check "$([ "$OLD_PWD" != "$PROJ" ] && [ -n "$OLD_PWD" ] && echo 1 || echo 0)" \
  "修正前はプロファイルの cwd で起きない（アプリの既定 = ${OLD_PWD}）"

echo "== 3. cwd の無いプロファイル（master -n2989 --tab）"
launch none master -n2989 --tab
LAUNCHED=$((LAUNCHED + 1))
NONE_CWD="$(newest_pane_cwd)"
wait_claude_lines "$LAUNCHED" || bad "偽 claude が起きない（3）"
NONE_PWD="$(sed -n "${LAUNCHED}p" "$TMP/claude-cwd.log" | cut -d' ' -f2-)"
echo "  tako list の新しいタブのペインの cwd: $NONE_CWD / 偽 claude の PWD: $NONE_PWD"
check "$([ "$NONE_CWD" = "$OLD_CWD" ] && [ "$NONE_PWD" = "$OLD_PWD" ] && echo 1 || echo 0)" \
  "cwd の無いプロファイルは今と同じアプリの既定（タブも master も）"

echo "== 4. solo -p2989 --tab"
launch solo solo -p2989 --tab
LAUNCHED=$((LAUNCHED + 1))
SOLO_CWD="$(newest_pane_cwd)"
wait_claude_lines "$LAUNCHED" || bad "偽 claude が起きない（4）"
SOLO_PWD="$(sed -n "${LAUNCHED}p" "$TMP/claude-cwd.log" | cut -d' ' -f2-)"
echo "  tako list の新しいタブのペインの cwd: $SOLO_CWD / 偽 claude の PWD: $SOLO_PWD"
check "$([ "$SOLO_CWD" = "$PROJ" ] && [ "$SOLO_PWD" = "$PROJ" ] && echo 1 || echo 0)" \
  "solo もプロファイルの cwd（タブも solo も。master と揃った）"

echo "== 5. 無いフォルダを cwd に持つプロファイル（master / solo）"
before="$(tab_count)"
launch mm master -m2989 --tab
launch sm solo -m2989 --tab
after="$(tab_count)"
check "$([ "$before" = "$after" ] && echo 1 || echo 0)" "どちらもタブを作らない（${before} → ${after}）"
for label in mm sm; do
  check "$([ "$(cat "$TMP/code-$label.txt")" != 0 ] && grep -q "プロファイルの cwd が存在しない" "$TMP/out-$label.txt" && echo 1 || echo 0)" \
    "$label: 理由を言って断る（$(grep -m1 "プロファイルの cwd が存在しない" "$TMP/out-$label.txt" | sed "s#$TMP#<TMP>#g")）"
done

echo
echo "偽 claude の記録（role と PWD）:"
sed "s#$TMP#<TMP>#g" "$TMP/claude-cwd.log" | sed 's/^/  /'
echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" = 0 ]
