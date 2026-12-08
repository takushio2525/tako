#!/usr/bin/env bash
# tako:run bash scripts/test-remote-stop-intent-3112.sh
#
# test-remote-stop-intent-3112.sh — `tako remote stop` が「起動していた」の記録（state の置き場の
# `tako-remote.desired`）を消せなくても成功と答えないかの実経路テスト（#3112・FR-6.37）
#
# 本物の daemon（`tako remote start` → `tako remote serve`・`TAKO_REMOTE_TEST_MODE=1` で serve を張らない・
# 偽の tailscale・専用の tmux ソケット）を起こし、state の置き場を「読めるが書けない」（0555）にしてから
# ビルドした CLI で `tako remote stop` を叩き、終了コード・stdout・stderr・`tako remote status` の
# `running` / `desired` を出す。記録が残ると、次に GUI を起こしたとき自動復帰が daemon を起こし直す
# （`remote_autostart::autostart_decision` は `desired` が在り daemon が居なければ起こす）。
#
# 段:
#   fixed     修正後: 終了コード 1・stdout は空・stderr に記録のパスと消し方（日本語）・記録は残る。
#             置き場を戻してもう一度 stop すると記録が消える
#   en        修正後の英語表示: 断り（`error: ` から後ろ）に日本語が混ざらない
#   ab        同じバイナリの `TAKO_3112_LEGACY=1`（修正前の形）: 終了コード 0・`{"stopped": true}`・記録は残る
#   notfound  境界: 記録がもともと無い stop は終了コード 0（今までどおり）
#   nothing   境界: daemon も記録も無い stop は修正前と同じ断り（記録の断りを足さない）
# `BEFORE=1 TAKO_BIN=<修正前の tako>` を付けると fixed 段の測り方を修正前のバイナリで回し、
# 修正前の挙動（ab と同じ答え）を期待する。
#
# **本番の tako / tailscale / remote には触らない**: tailscale の呼び出しは偽物へ、HOME / state / data / discovery /
# tmux は mktemp 配下と専用ソケット。落とすのは自分で起こした pid とソケットだけ（pkill / killall は使わない）。
#
# 使い方: bash scripts/test-remote-stop-intent-3112.sh   （ONLY=fixed|en|ab|notfound|nothing で 1 段だけ・KEEP=1 で一時 dir を残す）
#         BEFORE=1 TAKO_BIN=<修正前の tako> bash scripts/test-remote-stop-intent-3112.sh
# **CI には登録しない**（実 daemon と tmux が要る）。CI 側の担保は `crates/tako-cli/tests/issue3112_remote_stop_intent_cli.rs`
# （同じ段を本物の daemon で）と `crates/tako-control/tests/issue3112_remote_stop_intent.rs`（挙動と番犬）。
set -uo pipefail

# 本番 GUI を指す env を最初に落とす（#1449 / #1450 / #1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL TAKO_CLI \
  TAKO_ORCHESTRATOR_DIR TAKO_DISCOVERY_DIR TAKO_3112_LEGACY
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$REPO_ROOT/scripts/lib/queue.sh" # run_heavy = 重い処理を順番待ちへ（#1994）
. "$REPO_ROOT/scripts/lib/fake-exec.sh" # fake_exec_warm = 作りたてのスタブに実行権を付けて空打ちする（#2222）
ONLY="${ONLY:-}"
BEFORE="${BEFORE:-}"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
# 通った行にも実際の値を出す = 実測の証拠として読める
check_eq() { if [ "$2" = "$3" ]; then pass "$1 → '${3}'"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi; }
check_contains() {
  case "$2" in
    *"$3"*) pass "$1" ;;
    *) fail "$1（'${3}' を含まない）" ;;
  esac
}
check_lacks() {
  case "$2" in
    *"$3"*) fail "$1（'${3}' を含む）" ;;
    *) pass "$1" ;;
  esac
}
want() { [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]; }

command -v jq >/dev/null 2>&1 || { echo "未実測: jq が無い"; exit 3; }
command -v tmux >/dev/null 2>&1 || { echo "未実測: tmux が無い（daemon の起動門が器を見る）"; exit 3; }
if [ "$(id -u)" = "0" ]; then
  echo "未実測: root は権限を越えて書けるので「書けない置き場」を作れない"; exit 3
fi

# --- 対象バイナリ（HOME を差し替える前にビルドする = ツールチェーンを本物の HOME で引く） ------------
TAKO_BIN="${TAKO_BIN:-$REPO_ROOT/target/debug/tako}"
if [ -z "$BEFORE" ]; then
  echo "tako CLI をビルドします（${TAKO_BIN}）…"
  (cd "$REPO_ROOT" && run_heavy cargo build -p tako-cli --quiet) || { echo "ビルドできない"; exit 1; }
fi
[ -x "$TAKO_BIN" ] || { echo "tako CLI が見つからない: $TAKO_BIN"; exit 1; }

# `/tmp` 直下に短く取る（daemon の待ち受けが sun_path の上限に当たらない。#1441）
TMP="$(mktemp -d /tmp/tk3112-XXXXXX)"
TMP="$(cd "$TMP" && pwd -P)"
TMUX_SOCKET="tk3112-$$"
STATE="$TMP/remote"

# 起こした daemon の pid（PID ファイルが消せずに残っても、覚えた pid だけを落とす）
DAEMON_PIDS=""
remember_daemon() {
  local pid
  pid="$(head -1 "$STATE/tako-remote.pid" 2>/dev/null)"
  if [ -n "$pid" ]; then DAEMON_PIDS="$DAEMON_PIDS $pid"; fi
}

cleanup() {
  # tako:chmod-ok state の置き場の権限を戻す（スタブではない = 一時 dir の後片付けが消せるように）
  chmod 755 "$STATE" 2>/dev/null
  if [ -s "$STATE/tako-remote.pid" ]; then
    "$TAKO_BIN" remote stop >/dev/null 2>&1 || true
  fi
  for pid in $DAEMON_PIDS; do
    kill "$pid" 2>/dev/null || true
  done
  tmux -L "$TMUX_SOCKET" kill-server >/dev/null 2>&1 || true
  rm -f "${TMUX_TMPDIR:-/tmp}/tmux-$(id -u)/${TMUX_SOCKET:?}"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# --- 偽の tailscale（status はノード名だけ・serve の設定は空。TEST_MODE は serve を張らない） ----------------
FAKE_TS="$TMP/fake-tailscale"
cat > "$FAKE_TS" <<'FAKE'
#!/bin/sh
case "$1 $2" in
  "--version "*) echo 1.0.0-fake ;;
  "status "*) echo '{"BackendState":"Running","Self":{"DNSName":"fake-3112.tailfake.ts.net."}}' ;;
  "serve status") echo '{}' ;;
  *) exit 1 ;;
esac
FAKE
fake_exec_warm "$FAKE_TS"

# --- 隔離した環境 ---------------------------------------------------------------------------
export HOME="$TMP/home"
export TAKO_ISOLATED=1
export TAKO_DATA_DIR="$TMP/data"
export TAKO_DISCOVERY_DIR="$TMP/disc"
export TAKO_ORCHESTRATOR_DIR="$TMP/orch"
export TAKO_TMUX_SOCKET="$TMUX_SOCKET"
export TAKO_REMOTE_STATE_DIR="$STATE"
export TAKO_REMOTE_TEST_MODE=1
export TAKO_AUTORENAME=0
export TAKO_TAILSCALE_BIN="$FAKE_TS"
mkdir -p "$HOME" "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR" "$STATE"
for d in "$HOME" "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR" "$STATE"; do
  case "$d" in "$TMP"/*) : ;; *) echo "隔離されていない: $d"; exit 1 ;; esac
done
set_lang() { printf '{"language":"%s"}' "$1" > "$TAKO_DATA_DIR/settings.json"; }
set_lang ja
tk() { "$TAKO_BIN" "$@"; }
if tk list >/dev/null 2>&1; then
  echo "CLI が GUI へ繋がる（発見の置き場が隔離されていない。#2527）。中止する"; exit 1
fi

DESIRED="$STATE/tako-remote.desired"
OUT="$TMP/out"
ERR="$TMP/err"
# stop を叩き、終了コードを CODE へ・stdout / stderr を OUT / ERR へ（叩いた結果をそのまま見せる）
stop_and_show() {
  local label="$1"
  shift
  "$@" remote stop >"$OUT" 2>"$ERR"
  CODE=$?
  echo "  --- ${label}: 終了コード ${CODE}"
  echo "  --- stdout"
  sed 's/^/    /' "$OUT"
  echo "  --- stderr"
  sed 's/^/    /' "$ERR"
}
status_of() { tk remote status 2>/dev/null | jq -r "$1"; }

start_daemon() {
  if ! tk remote start >"$TMP/start.log" 2>&1; then
    fail "daemon を起こせない"
    sed 's/^/    /' "$TMP/start.log"
    return 1
  fi
  remember_daemon
  check_eq "start: running" "true" "$(status_of .running)"
  check_eq "start: 「起動していた」の記録が在る" "true" "$(status_of .desired)"
}

# 書けない置き場で止める（$1 = 段の名前・$2 = 修正前の形を期待するか）
read_only_stop() {
  local stage="$1" legacy="$2"
  shift 2
  start_daemon || return
  # tako:chmod-ok state の置き場を読めるが書けない形にする（記録の削除の失敗の注入。スタブではない）
  chmod 555 "$STATE"
  stop_and_show "書けない置き場で stop（${stage}）" "$@"
  if [ "$legacy" = 1 ]; then
    check_eq "${stage}: 終了コード 0（修正前の嘘の成功）" "0" "$CODE"
    check_eq "${stage}: stdout は stopped: true" "true" "$(jq -r .stopped "$OUT" 2>/dev/null)"
  else
    check_eq "${stage}: 終了コード 1（成功と言わない）" "1" "$CODE"
    check_eq "${stage}: stdout は空" "" "$(cat "$OUT")"
    check_contains "${stage}: 記録を消せなかったと言う" "$(cat "$ERR")" "「起動していた」の記録"
    check_contains "${stage}: 次の起動で戻ると言う" "$(cat "$ERR")" "自動で起動し直します"
    check_contains "${stage}: 記録のパスを出す" "$(cat "$ERR")" "$DESIRED"
    check_contains "${stage}: 次の一手を出す" "$(cat "$ERR")" "tako remote stop"
  fi
  check_eq "${stage}: daemon は止まった（running）" "false" "$(status_of .running)"
  check_eq "${stage}: 記録は残る（desired = 次の GUI の起動で戻る）" "true" "$(status_of .desired)"
  if [ -e "$DESIRED" ]; then
    pass "${stage}: ${DESIRED##*/} が在る"
  else
    fail "${stage}: 記録が消えている"
  fi
  # tako:chmod-ok state の置き場の権限を戻す（スタブではない）
  chmod 755 "$STATE"
  # 書けるようになれば、もう一度の stop で消える（stop 自体は「もう止まっている」で非 0 = 修正前と同じ）
  stop_and_show "置き場を戻してもう一度 stop（${stage}）" tk
  check_eq "${stage}: もう一度の stop で記録が消える" "false" "$(status_of .desired)"
}

if want fixed; then
  echo "== fixed: 書けない置き場で止めると成功と答えない =="
  if [ -n "$BEFORE" ]; then
    read_only_stop "fixed（BEFORE）" 1 tk
  else
    read_only_stop fixed 0 tk
  fi
fi

if [ -z "$BEFORE" ] && want en; then
  echo "== en: 英語表示の断り =="
  set_lang en
  start_daemon
  # tako:chmod-ok state の置き場を読めるが書けない形にする（記録の削除の失敗の注入。スタブではない）
  chmod 555 "$STATE"
  stop_and_show "書けない置き場で stop（en）" tk
  check_eq "en: 終了コード 1" "1" "$CODE"
  REFUSAL="$(sed -n '/^error: /,$p' "$ERR")"
  check_contains "en: 英語の断り" "$REFUSAL" "could not be removed"
  # かな・漢字・全角の記号の UTF-8 の頭のバイト（0xE3〜0xEF）が 1 つでもあれば日本語が混ざっている
  # here-string で渡す（pipefail の下の printf | grep -q は SIGPIPE で取りこぼす = #1933）
  if LC_ALL=C grep -q $'[\xe3-\xef]' <<<"$REFUSAL"; then
    fail "en: 断りに日本語が混ざる"
  else
    pass "en: 断りに日本語が混ざらない"
  fi
  # tako:chmod-ok state の置き場の権限を戻す（スタブではない）
  chmod 755 "$STATE"
  tk remote stop >/dev/null 2>&1
  set_lang ja
fi

if [ -z "$BEFORE" ] && want ab; then
  echo "== ab: 同じバイナリの TAKO_3112_LEGACY=1（修正前の形） =="
  read_only_stop ab 1 env TAKO_3112_LEGACY=1 "$TAKO_BIN"
fi

if [ -z "$BEFORE" ] && want notfound; then
  echo "== notfound: 記録がもともと無い stop は今までどおり成功 =="
  start_daemon
  rm -f "${DESIRED:?}"
  stop_and_show "記録が無い stop" tk
  check_eq "notfound: 終了コード 0" "0" "$CODE"
  check_eq "notfound: stopped: true" "true" "$(jq -r .stopped "$OUT" 2>/dev/null)"
  check_lacks "notfound: 記録の断りを出さない" "$(cat "$ERR")" "「起動していた」の記録"
fi

if [ -z "$BEFORE" ] && want nothing; then
  echo "== nothing: daemon も記録も無い stop は修正前と同じ断り =="
  stop_and_show "何も無い stop" tk
  check_eq "nothing: 終了コード 1（修正前と同じ）" "1" "$CODE"
  check_contains "nothing: 修正前と同じ断り" "$(cat "$ERR")" "リモートサーバーが起動していない（PID ファイルが無い）"
  check_lacks "nothing: 記録の断りを足さない" "$(cat "$ERR")" "「起動していた」の記録"
fi

echo
echo "結果: PASS ${PASS} / FAIL ${FAIL}"
[ "$FAIL" -eq 0 ]
