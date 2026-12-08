#!/usr/bin/env bash
# test-update-schedule-3107.sh — #3107: 自動更新確認の「24 時間ごと」がスリープした時間も数えることの実経路テスト
#
# 自動確認のループは期限を壁時計（unix 秒）で持ち、短い周期で起きて比べる（FR-2.21.13）。本物のスリープ・
# 時刻の変更はしない: 隔離 GUI に検証の口（すべて `is_verification_process()` の門の内側 = 本番の GUI では効かない）
# を渡し、「ループの開始から 8 秒後に壁時計を ±M 秒ずらす」（`TAKO_3107_CLOCK_JUMP`）でスリープ明け・時刻の変更を
# 模す。周期は注入で 1 秒（`TAKO_3107_POLL_SECS`）。確認の宛先は偽の GitHub API（`TAKO_3018_RELEASES_URL`）。
# 確かめること（番号は Issue #3107 の依頼の受け入れ条件 2）:
#   - 起動直後に 1 回確かめ、`tako update` の `auto_check` に直前の確認と次の期限（+24 時間）が出る
#   - 壁時計を 25 時間進めると、周期のうちに 2 回目が走る（persist.log に「スリープを挟んだ」の 1 行）。
#     A/B（`TAKO_3107_LEGACY=1` = 修正前の待ち方）は単調時計で 24 時間待つので走らない
#   - 壁時計を 1 時間戻すと、期限を待たずに確かめる（persist.log に「戻っていた」）。A/B は走らない
#   - 境界: 確認の失敗（500）の直後は期限が 1 時間後・レート制限（403）は解除時刻が期限。どちらも壁時計で過ぎたら走る
#   - 2 回目の後は次の期限まで確かめない（周期ごとに空回りでリクエストしない）
#
# **本物の GitHub・gh・brew は使わない**: 砂場の PATH に gh / brew が無いことを最初に確かめ、偽の API が
# Authorization を受けていない（トークンが送られていない）ことも見る。`tako update apply` は叩かない。
# **本番の tako にも利用者の設定にも触らない**: data / discovery / HOME は mktemp 配下。落とすのは自分で起こした pid だけ。
# 窓は常設の仮想ディスプレイ（tako-vd）へ出る。
#
# 選んで回す: ONLY=jump|jump-legacy|back|back-legacy|error|ratelimit（既定は全部）。
# CI には登録しない（GUI が要る）。CI 側の担保は update_checker.rs の単体テスト `issue3107_*` と番犬
# （`crates/tako-control/tests/issue3107_update_schedule_watchdog.rs`）。
#
# 使い方: bash scripts/test-update-schedule-3107.sh
set -uo pipefail
# 人が読む出力は表示言語に従う（#2365）。判定は日本語の字面なので日本語表示へ固定する
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  CLAUDE_CODE_PLUGIN_DIRS TAKO_CLI TAKO_3018_LEGACY TAKO_3018_TIMEOUT_SECS TAKO_3018_RELEASES_URL \
  TAKO_3107_LEGACY TAKO_3107_AUTO_CHECK TAKO_3107_POLL_SECS TAKO_3107_CLOCK_JUMP \
  TAKO_IPC_TIMEOUT_SECS TAKO_PERF_LOG CLAUDE_CONFIG_DIR TAKO_OFFLOAD
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ONLY="${ONLY:-}"
PASS=0
FAIL=0
UNMEASURED=0

pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
unmeasured() { UNMEASURED=$((UNMEASURED + 1)); echo "  [未実測] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}
want() { [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]; }
now_s() { date +%s; }

TMP="$(mktemp -d /tmp/tako-3107-XXXXXX)"
FIRST=""
LAST=""
NEXT=""
ENABLED=""
GAP=""
APP_PID=""
API_PID=""
FAKE_DIR="$TMP/fake"

stop_api() {
  if [ -n "$API_PID" ]; then
    kill -KILL "$API_PID" >/dev/null 2>&1
    wait "$API_PID" 2>/dev/null
  fi
  API_PID=""
}
cleanup() {
  stop_api
  stop_isolated_gui "$APP_PID"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "自動更新確認の期限を壁時計で比べるかの実経路テスト"

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
caffeinate -d -u -w $$ >/dev/null 2>&1 &

# --- 砂場（gh / brew の無い PATH）と偽の GitHub API ------------------------------------------
HOME_DIR="$TMP/home"
mkdir -p "$HOME_DIR" "$TMP/stubs" "$FAKE_DIR" "$TMP/out"
printf '#!/bin/sh\nif [ "$1" = "-l" ]; then shift; fi\nexec /bin/sh "$@"\n' > "$TMP/stubs/isosh"
# 実行権は空打ちの補助が付ける（素の chmod にしない = #2222 / #2228）
fake_exec_warm "$TMP/stubs/isosh" || exit 1
SANDBOX_PATH="$TMP/stubs:/usr/bin:/bin:/usr/sbin:/sbin"
for name in gh brew; do
  resolved="$(env -i PATH="$SANDBOX_PATH" /bin/sh -c "command -v $name")"
  if [ -z "$resolved" ]; then
    pass "砂場の PATH に $name が無い（本物のトークン・台帳を読まない）"
  else
    fail "砂場の PATH に $name が居る（${resolved}）"
    exit 1
  fi
done

# 偽の GitHub API。`mode` = ok（200）/ error（500）/ ratelimit（403 + x-ratelimit-reset = `reset` の中身）。
# 受けた GET を `api.log` に「unix 秒 auth=yes|no mode」で 1 行ずつ残す
ARCH="$(uname -m)"
cat > "$TMP/api.py" <<'PY'
import http.server, json, os, sys, time
fake_dir, port_file, log, arch = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
def release(tag, pre):
    name = "tako-%s-macos-%s.zip" % (tag, arch)
    return {"tag_name": tag, "prerelease": pre, "html_url": "https://example.invalid/r/" + tag,
            "body": "notes " + tag,
            "assets": [{"name": name, "browser_download_url": "https://example.invalid/d/" + name, "size": 1}]}
BODY = json.dumps([release("v99.0.1-test.1", True), release("v99.0.0", False)]).encode()
def read(name, default):
    try:
        return open(os.path.join(fake_dir, name)).read().strip()
    except Exception:
        return default
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        mode = read("mode", "ok")
        auth = "yes" if self.headers.get("Authorization") else "no"
        with open(log, "a") as f:
            f.write("%d auth=%s %s\n" % (int(time.time()), auth, mode))
        if mode == "error":
            self.send_response(500)
            self.send_header("content-length", "0")
            self.end_headers()
            return
        if mode == "ratelimit":
            self.send_response(403)
            self.send_header("x-ratelimit-reset", read("reset", "0"))
            self.send_header("content-length", "0")
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(BODY)))
        self.end_headers()
        self.wfile.write(BODY)
    def log_message(self, *a):
        pass
http.server.ThreadingHTTPServer.daemon_threads = True
srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
with open(port_file + ".tmp", "w") as f:
    f.write(str(srv.server_address[1]))
os.rename(port_file + ".tmp", port_file)
srv.serve_forever()
PY
/usr/bin/python3 -I "$TMP/api.py" "$FAKE_DIR" "$TMP/api.port" "$TMP/api.log" "$ARCH" \
  >/dev/null 2>"$TMP/api.err" &
API_PID=$!
for _ in $(seq 1 200); do
  [ -s "$TMP/api.port" ] && break
  sleep 0.05
done
if [ ! -s "$TMP/api.port" ]; then
  fail "偽の GitHub API が立たない: $(head -3 "$TMP/api.err")"
  exit 1
fi
API_URL="http://127.0.0.1:$(cat "$TMP/api.port")/repos/takushio2525/tako/releases"
echo "  偽の GitHub API: ${API_URL}"

# 砂場の env（GUI と CLI で同じ。ループの opt-in・周期 1 秒・宛先の上書き）
sandbox_env() {
  echo "HOME=$HOME_DIR" "SHELL=$TMP/stubs/isosh" "TAKO_ISOLATED=1" "PATH=$SANDBOX_PATH" \
    "TAKO_3018_RELEASES_URL=$API_URL" "TAKO_3107_AUTO_CHECK=1" "TAKO_3107_POLL_SECS=1"
}

# 隔離の data / discovery（段ごとに分ける = 前の段の器を拾わない。#2157）
use_dirs() {
  export TAKO_DATA_DIR="$TMP/$1/data"
  export TAKO_DISCOVERY_DIR="$TMP/$1/disc"
  export TAKO_ORCHESTRATOR_DIR="$TMP/$1/orch"
  export TAKO_SESSIONS_FILE="$TMP/$1/sessions.yaml"
  export TAKO_PANE_LOG_DIR="$TMP/$1/panelogs"
  export TAKO_WORKERS_FILE="$TMP/$1/workers.yaml"
  mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR"
}
gui_socket() {
  local sock="$TAKO_DATA_DIR/tako.sock"
  [ -f "$TAKO_DATA_DIR/tako.sock.path" ] && sock="$(cat "$TAKO_DATA_DIR/tako.sock.path")"
  echo "$sock"
}

start_app() {
  local name="$1"
  shift
  use_dirs "$name"
  : > "$TMP/api.log"
  local rc=0
  # shellcheck disable=SC2046
  launch_isolated_gui "$TMP/app-${name}.log" $(sandbox_env) TAKO_PERSIST=0 ${@+"$@"} || rc=$?
  if [ "$rc" -ne 0 ]; then
    unmeasured "GUI を立てられない（終了コード ${rc}。tako-vd が無い / 蓋が閉じている）: 未実測"
    return 1
  fi
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$TMP/app-${name}.log" || return 1
}
stop_app() {
  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

# 偽の API が受けた GET の数
gets() { awk 'END { print NR + 0 }' "$TMP/api.log" 2>/dev/null || echo 0; }
# n 本目の GET の unix 秒（無ければ空）
get_at() { awk -v n="$1" 'NR == n { print $1 }' "$TMP/api.log" 2>/dev/null; }
# GET が n 本になるのを LIMIT 秒まで待つ（届いたら 0）
wait_gets() {
  local n="$1" limit="$2" i
  for i in $(seq 1 $((limit * 10))); do
    [ "$(gets)" -ge "$n" ] && return 0
    sleep 0.1
  done
  return 1
}

# `tako update`（status）を砂場の env で叩き、出力を $TMP/out/<名前>.json へ
status_to() {
  # shellcheck disable=SC2046
  env $(sandbox_env) TAKO_SOCKET="$(gui_socket)" TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token")" \
    "$TAKO_BIN" update < /dev/null > "$TMP/out/$1.json" 2> "$TMP/out/$1.err"
}
# JSON の欄（`a/b`）。無ければ absent・null は null・真偽は小文字
jf() {
  perl -MJSON::PP -e '
    local $/; my $t = <STDIN>;
    my $v = eval { JSON::PP->new->utf8->decode($t) };
    defined $v or do { print "absent\n"; exit };
    for my $k (grep { length } split m{/}, $ARGV[0]) {
      if (ref $v eq "HASH") { exists $v->{$k} or do { print "absent\n"; exit }; $v = $v->{$k} } else { $v = undef }
      last unless defined $v;
    }
    if (!defined $v) { print "null\n" }
    elsif (JSON::PP::is_bool($v)) { print(($v ? "true" : "false"), "\n") }
    else { print "$v\n" }' "$1"
}
# persist.log の #3107 の行（無ければ空）
persist_3107() { grep -h "#3107" "$TAKO_DATA_DIR/persist.log" 2>/dev/null; }

# 起動直後の 1 回目（全ケース共通）。FIRST に 1 本目の GET の unix 秒
first_check() {
  local label="$1"
  if wait_gets 1 20; then
    FIRST="$(get_at 1)"
    pass "${label}: 起動直後に 1 回確かめた（偽の API へ GET・$(awk 'NR == 1 { print $2 }' "$TMP/api.log")）"
  else
    fail "${label}: 20 秒待っても起動直後の確認が来ない"
    FIRST=""
    return 1
  fi
  check_eq "${label}: トークンを送っていない（gh の無い砂場）" "auth=no" "$(awk 'NR == 1 { print $2 }' "$TMP/api.log")"
}

# status の auto_check を読み、次の期限 - 直前の確認（秒）を GAP に。確認の結果が載るまで（last_check_at が
# 数字で、前に読んだ値 = 第 2 引数と違うまで）5 秒まで読み直す（GET の記録は応答の前に書かれる）
read_schedule() {
  local name="$1" prev="${2:-}" i
  for i in $(seq 1 25); do
    status_to "$name"
    LAST="$(jf auto_check/last_check_at < "$TMP/out/$name.json")"
    NEXT="$(jf auto_check/next_check_at < "$TMP/out/$name.json")"
    ENABLED="$(jf auto_check/enabled < "$TMP/out/$name.json")"
    case "$LAST" in
      *[!0-9]*|"") ;;
      *) [ "$LAST" != "$prev" ] && break ;;
    esac
    sleep 0.2
  done
  GAP=""
  case "$LAST$NEXT" in
    *[!0-9]*|"") ;;
    *) GAP=$((NEXT - LAST)) ;;
  esac
  echo "    status（${name}）: enabled=${ENABLED} last_check_at=${LAST} next_check_at=${NEXT} 差=${GAP}"
}
# unix 秒 $1 まで眠る（過ぎていれば眠らない）
sleep_until() {
  local d=$(($1 - $(now_s)))
  [ "$d" -gt 0 ] && sleep "$d"
  return 0
}

# --- 壁時計を 25 時間進める（眠っていた）--------------------------------------------------
phase_jump() {
  local legacy="$1" name="jump"
  [ "$legacy" = 1 ] && name="jump-legacy"
  echo "== ${name}: 8 秒後に壁時計を 25 時間進める（周期 1 秒）"
  echo ok > "$FAKE_DIR/mode"
  local extra=""
  [ "$legacy" = 1 ] && extra="TAKO_3107_LEGACY=1"
  start_app "$name" TAKO_3107_CLOCK_JUMP=8:90000 $extra || return
  first_check "$name" || { stop_app; return; }
  read_schedule "${name}-first"
  check_eq "${name}: auto_check.enabled" "true" "$ENABLED"
  check_eq "${name}: 次の期限は直前の確認の 24 時間後" "86400" "$GAP"
  if [ "$legacy" = 1 ]; then
    # 修正前の待ち方: 単調時計で 24 時間待つ = ずらしの後 10 秒経っても 2 回目は来ない
    sleep_until $((FIRST + 18))
    check_eq "${name}（A/B）: 壁時計を 25 時間進めても 2 回目は走らない" "1" "$(gets)"
    check_eq "${name}（A/B）: persist.log に #3107 の行は無い" "" "$(persist_3107)"
  else
    if wait_gets 2 20; then
      local second
      second="$(get_at 2)"
      echo "    2 回目の GET: 1 回目の $((second - FIRST)) 秒後"
      if [ $((second - FIRST)) -ge 6 ] && [ $((second - FIRST)) -le 12 ]; then
        pass "${name}: 壁時計を進めた後、周期のうちに 2 回目が走った（$((second - FIRST)) 秒後）"
      else
        fail "${name}: 2 回目の時刻がずらし（8 秒後）+ 周期（1 秒）と合わない（$((second - FIRST)) 秒後）"
      fi
    else
      fail "${name}: 壁時計を 25 時間進めても 2 回目が走らない"
    fi
    local first_last="$LAST"
    read_schedule "${name}-second" "$first_last"
    local real
    real="$(now_s)"
    if [ -n "$LAST" ] && [ "$LAST" != null ] && [ "$LAST" -ge $((real + 90000 - 30)) ]; then
      pass "${name}: last_check_at が進めた壁時計（実時刻 + 約 90000 秒）"
    else
      fail "${name}: last_check_at が進めた壁時計でない（${LAST} / 実時刻 ${real}）"
    fi
    check_eq "${name}: 2 回目の後の次の期限も 24 時間後" "86400" "$GAP"
    local line
    line="$(persist_3107)"
    echo "    persist.log: ${line}"
    case "$line" in
      *"スリープを挟んだ"*) pass "${name}: persist.log に「スリープを挟んだ」の 1 行" ;;
      *) fail "${name}: persist.log に #3107 の行が無い" ;;
    esac
    # 空回りしない: 4 秒待っても 3 回目は来ない
    sleep 4
    check_eq "${name}: 2 回目の後は次の期限まで確かめない（GET は 2 本のまま）" "2" "$(gets)"
  fi
  stop_app
}

# --- 壁時計を 1 時間戻す（時刻の変更）-----------------------------------------------------
phase_back() {
  local legacy="$1" name="back"
  [ "$legacy" = 1 ] && name="back-legacy"
  echo "== ${name}: 8 秒後に壁時計を 1 時間戻す（周期 1 秒）"
  echo ok > "$FAKE_DIR/mode"
  local extra=""
  [ "$legacy" = 1 ] && extra="TAKO_3107_LEGACY=1"
  start_app "$name" TAKO_3107_CLOCK_JUMP=8:-3600 $extra || return
  first_check "$name" || { stop_app; return; }
  read_schedule "${name}-first"
  check_eq "${name}: 次の期限は直前の確認の 24 時間後" "86400" "$GAP"
  if [ "$legacy" = 1 ]; then
    sleep_until $((FIRST + 18))
    check_eq "${name}（A/B）: 時計が戻っても 2 回目は走らない" "1" "$(gets)"
  else
    if wait_gets 2 20; then
      pass "${name}: 時計が戻ったら期限を待たずに確かめた（1 回目の $(($(get_at 2) - FIRST)) 秒後）"
    else
      fail "${name}: 時計が戻っても 2 回目が走らない"
    fi
    read_schedule "${name}-second" "$LAST"
    case "$(persist_3107)" in
      *"戻っていた"*) pass "${name}: persist.log に「戻っていた」の 1 行" ;;
      *) fail "${name}: persist.log に時計の戻りの行が無い（$(persist_3107)）" ;;
    esac
    check_eq "${name}: 戻った時計で確かめた後の次の期限は 24 時間後" "86400" "$GAP"
    sleep 4
    check_eq "${name}: 戻った後も空回りしない（GET は 2 本のまま）" "2" "$(gets)"
  fi
  stop_app
}

# --- 失敗（500）の直後: 期限は 1 時間後。眠って 1 時間を過ぎたら走る ---------------------------
phase_error() {
  echo "== error: 1 回目は 500・8 秒後に壁時計を 3700 秒進める"
  echo error > "$FAKE_DIR/mode"
  start_app error TAKO_3107_CLOCK_JUMP=8:3700 || return
  first_check error || { stop_app; return; }
  echo ok > "$FAKE_DIR/mode"
  read_schedule error-first
  check_eq "error: 失敗の直後の次の期限は 1 時間後" "3600" "$GAP"
  if wait_gets 2 20; then
    pass "error: 壁時計で 1 時間を過ぎたら再試行した（1 回目の $(($(get_at 2) - FIRST)) 秒後）"
  else
    fail "error: 壁時計で 1 時間を過ぎても再試行しない"
  fi
  read_schedule error-second "$LAST"
  check_eq "error: 成功した後の次の期限は 24 時間後" "86400" "$GAP"
  stop_app
}

# --- レート制限（403）: 期限は解除時刻。眠って解除時刻を過ぎたら走る ------------------------------
phase_ratelimit() {
  echo "== ratelimit: 1 回目は 403（解除は実時刻の 1 時間後）・8 秒後に壁時計を 3700 秒進める"
  local reset=$(($(now_s) + 3600))
  echo "$reset" > "$FAKE_DIR/reset"
  echo ratelimit > "$FAKE_DIR/mode"
  start_app ratelimit TAKO_3107_CLOCK_JUMP=8:3700 || return
  first_check ratelimit || { stop_app; return; }
  echo ok > "$FAKE_DIR/mode"
  read_schedule ratelimit-first
  check_eq "ratelimit: 次の期限は解除時刻（x-ratelimit-reset）" "$reset" "$NEXT"
  if wait_gets 2 20; then
    pass "ratelimit: 壁時計で解除時刻を過ぎたら確かめた（1 回目の $(($(get_at 2) - FIRST)) 秒後）"
  else
    fail "ratelimit: 解除時刻を過ぎても確かめない"
  fi
  stop_app
}

want jump && phase_jump 0
want jump-legacy && phase_jump 1
want back && phase_back 0
want back-legacy && phase_back 1
want error && phase_error
want ratelimit && phase_ratelimit

echo
echo "結果: PASS $PASS / FAIL $FAIL / 未実測 $UNMEASURED"
[ "$FAIL" -eq 0 ] || exit 1
tako_exit 0
