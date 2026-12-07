#!/usr/bin/env bash
# test-update-offload-3018.sh — #3018: `tako update`（status / check）が GUI を止めず、外部の待ちに上限を持つことの実経路テスト
#
# 眠ってから答える偽の brew / gh と、眠ってから答える偽の GitHub API（`TAKO_3018_RELEASES_URL` = 検証プロセスだけが読む
# 宛先の上書き）を置いた隔離 GUI に `tako update` / `tako update check` を投げ、答えを待っている間に別の IPC
# （`tako list`）が待たされるかと、perf.log の `メインスレッド専有: dispatch:Update` の有無を A/B で見る
# （番号は Issue #3018 の依頼の受け入れ条件）:
#   1. 修正後は問い合わせの間も `tako list` がすぐ返り、perf.log に dispatch:Update の専有が出ない。
#      修正前（`TAKO_3018_LEGACY=1`）は `tako list` が問い合わせの終わりまで待たされ、perf.log に専有が出る
#   2. brew / gh / GitHub API が答えないとき、`tako update` は上限（注入で 3 秒）で理由つきで返り、孫が残らない
#      （修正前は答えないまま返らない）
#   3. 同じ入力（同じ偽物）に対して `tako update` / `tako update check` の応答が修正前後で一致し、
#      CLI と MCP（`tako_update`）も同じ答えを返す
#   境界: gh が未認証・同時に 2 回叩く・回線が無い（偽の GitHub API を止める）
#
# **本物の brew / gh / GitHub は使わない**: 偽物だけが居る PATH で起こした GUI が、偽物を指すことを最初に確かめる。
# `tako update apply` / `repair` は叩かない（/Applications を書き換えない）。
# **本番の tako にも利用者の設定にも触らない**: data / discovery / HOME は mktemp 配下。落とすのは自分で起こした pid だけ。
# 窓は常設の仮想ディスプレイ（tako-vd）へ出る。
#
# 選んで回す: ONLY=gui|legacy（既定は両方）。
# CI には登録しない（GUI が要る）。CI 側の担保は単体テスト（dispatch.rs / update_checker.rs の `issue3018_*`）と番犬
# （`crates/tako-control/tests/issue3018_update_offload_watchdog.rs`）。
#
# 使い方: bash scripts/test-update-offload-3018.sh
set -uo pipefail
# 人が読む出力は表示言語に従う（#2365）。判定は日本語の字面なので日本語表示へ固定する
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  CLAUDE_CODE_PLUGIN_DIRS TAKO_CLI TAKO_3018_LEGACY TAKO_3018_TIMEOUT_SECS TAKO_3018_RELEASES_URL \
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
now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }

TMP="$(mktemp -d /tmp/tako-3018-XXXXXX)"
APP_PID=""
MCP_PID=""
API_PID=""
FAKE_DIR="$TMP/fake"

# 偽物を落とす（止まる前に自分で書いた pid だけ）
kill_fakes() {
  local f
  for f in "$FAKE_DIR/pids"/*; do
    [ -f "$f" ] || continue
    kill -KILL "${f##*/}" >/dev/null 2>&1 || true
    rm -f "$f"
  done
}
stop_api() {
  if [ -n "$API_PID" ]; then
    kill -KILL "$API_PID" >/dev/null 2>&1
    wait "$API_PID" 2>/dev/null
  fi
  API_PID=""
}
cleanup() {
  kill_fakes
  stop_api
  [ -n "$MCP_PID" ] && kill -KILL "$MCP_PID" >/dev/null 2>&1
  stop_isolated_gui "$APP_PID"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "tako update を background で答えるかの実経路テスト"

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
caffeinate -d -u -w $$ >/dev/null 2>&1 &

# 判別が brew を問い合わせるのは `/Applications/tako.app` が在り、GUI が Caskroom の外で動くときだけ
if [ ! -e /Applications/tako.app ]; then
  unmeasured "/Applications/tako.app が無いので GUI が brew を問い合わせない（status の経路を測れない）"
  exit 1
fi

# --- 偽の brew / gh / GitHub API -----------------------------------------------------
HOME_DIR="$TMP/home"
mkdir -p "$HOME_DIR" "$TMP/stubs" "$FAKE_DIR/pids" "$FAKE_DIR/started" "$TMP/out"
# 偽物の共通部: 起こされたら started に印・答えないときは孫（sleep）を残して待つ = 打ち切りが孫まで止めるかを見る
cat > "$TMP/stubs/fake-common.sh" <<'SH'
mark() { : > "$FAKE_DIR/started/$$"; echo "$*" >> "$FAKE_DIR/calls.log"; }
hang() {
  : > "$FAKE_DIR/pids/$$"
  /bin/sleep 600 &
  : > "$FAKE_DIR/pids/$!"
  wait
  exit 1
}
delay() { /bin/sleep "$(cat "$FAKE_DIR/$1-delay" 2>/dev/null || echo 0)"; }
SH
cat > "$TMP/stubs/brew" <<'SH'
#!/bin/sh
# 偽の brew（#3018 の実測用）。本物の brew を一切呼ばない。答えるのは判別の 2 つだけ
. "$(dirname "$0")/fake-common.sh"
mark "brew $*"
case "$1" in
  --version)
    [ -e "$FAKE_DIR/hang-brew" ] && hang
    delay brew
    echo "Homebrew 4.9.99-fake3018"
    exit 0
    ;;
  list)
    [ -e "$FAKE_DIR/hang-brew-list" ] && hang
    delay brew
    [ -e "$FAKE_DIR/cask-missing" ] && exit 1
    exit 0
    ;;
esac
echo "偽の brew は '$*' に答えない（#3018 のテスト）" >&2
exit 2
SH
cat > "$TMP/stubs/gh" <<'SH'
#!/bin/sh
# 偽の gh（#3018 の実測用）。トークンは偽物で、偽の GitHub API にだけ送られる
. "$(dirname "$0")/fake-common.sh"
mark "gh $*"
if [ "$1 $2" = "auth token" ]; then
  [ -e "$FAKE_DIR/hang-gh" ] && hang
  delay gh
  if [ -e "$FAKE_DIR/gh-logged-out" ]; then
    echo "no oauth token found for github.com" >&2
    exit 1
  fi
  echo "gho_fake3018token"
  exit 0
fi
exit 2
SH
printf '#!/bin/sh\nif [ "$1" = "-l" ]; then shift; fi\nexec /bin/sh "$@"\n' > "$TMP/stubs/isosh"
# 実行権は空打ちの補助が付ける（素の chmod にしない = #2222 / #2228）
fake_exec_warm "$TMP/stubs/brew" "$TMP/stubs/gh" "$TMP/stubs/isosh" || exit 1
SANDBOX_PATH="$TMP/stubs:/usr/bin:/bin:/usr/sbin:/sbin"
for name in brew gh; do
  resolved="$(env -i PATH="$SANDBOX_PATH" /bin/sh -c "command -v $name")"
  case "$resolved" in
    "$TMP"/*) pass "砂場の PATH の $name は偽物（${resolved}）" ;;
    *) fail "砂場の PATH の $name が偽物でない（${resolved}）"; exit 1 ;;
  esac
done

# 偽の GitHub API（`http-delay` 秒眠ってから答える・`hang-http` があれば答えない・Authorization の有無を記録）
ARCH="$(uname -m)"
cat > "$TMP/api.py" <<'PY'
import http.server, json, os, sys, time
fake_dir, port_file, log, arch, port = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4], int(sys.argv[5])
def release(tag, pre):
    name = "tako-%s-macos-%s.zip" % (tag, arch)
    return {"tag_name": tag, "prerelease": pre, "html_url": "https://example.invalid/r/" + tag,
            "body": "notes " + tag,
            "assets": [{"name": name, "browser_download_url": "https://example.invalid/d/" + name, "size": 1}]}
BODY = json.dumps([release("v99.0.1-test.1", True), release("v99.0.0", False)]).encode()
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        auth = "yes" if self.headers.get("Authorization") else "no"
        with open(log, "a") as f:
            f.write("GET auth=%s\n" % auth)
        if os.path.exists(os.path.join(fake_dir, "hang-http")):
            time.sleep(600)
            return
        try:
            d = float(open(os.path.join(fake_dir, "http-delay")).read())
        except Exception:
            d = 0
        time.sleep(d)
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(BODY)))
        self.end_headers()
        self.wfile.write(BODY)
    def log_message(self, *a):
        pass
http.server.ThreadingHTTPServer.daemon_threads = True
srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), H)
with open(port_file + ".tmp", "w") as f:
    f.write(str(srv.server_address[1]))
os.rename(port_file + ".tmp", port_file)
srv.serve_forever()
PY
API_PORT=0
start_api() {
  rm -f "${TMP:?}/api.port"
  /usr/bin/python3 -I "$TMP/api.py" "$FAKE_DIR" "$TMP/api.port" "$TMP/api.log" "$ARCH" "$API_PORT" \
    >/dev/null 2>"$TMP/api.err" &
  API_PID=$!
  local i
  for i in $(seq 1 200); do
    [ -s "$TMP/api.port" ] && break
    sleep 0.05
  done
  if [ ! -s "$TMP/api.port" ]; then
    fail "偽の GitHub API が立たない: $(head -3 "$TMP/api.err")"
    exit 1
  fi
  API_PORT="$(cat "$TMP/api.port")"
}
start_api
API_URL="http://127.0.0.1:${API_PORT}/repos/takushio2525/tako/releases"
echo "  偽の GitHub API: 127.0.0.1:${API_PORT}"

# 砂場の env（GUI と CLI で同じ）
sandbox_env() {
  echo "HOME=$HOME_DIR" "SHELL=$TMP/stubs/isosh" "TAKO_ISOLATED=1" "PATH=$SANDBOX_PATH" "FAKE_DIR=$FAKE_DIR" \
    "TAKO_3018_RELEASES_URL=$API_URL"
}

# 印を置き直す（前の問い合わせの偽物と pid の記録は先に片付ける）。引数は `名前` か `名前=中身`
set_flags() {
  # 印を先に消してから偽物を落とす（落とした直後に GUI の次の問い合わせが同じ印を読んで止まらないように）
  rm -f "${FAKE_DIR:?}"/hang-* "${FAKE_DIR:?}"/*-delay "${FAKE_DIR:?}"/gh-logged-out "${FAKE_DIR:?}"/cask-missing
  kill_fakes
  rm -f "${FAKE_DIR:?}"/started/*
  local arg
  for arg in "$@"; do
    case "$arg" in
      *=*) printf '%s\n' "${arg#*=}" > "$FAKE_DIR/${arg%%=*}" ;;
      *) : > "$FAKE_DIR/$arg" ;;
    esac
  done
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

# 砂場の env で GUI の CLI を背景で起こす（`case_wait` で終わりを待つ）。
#   case_start <名前> -- <引数…>   → CASE_PID / CASE_T0
case_start() {
  local name="$1"
  shift
  [ "${1:-}" = "--" ] && shift
  CASE_NAME="$name"
  CASE_T0="$(now_ms)"
  # shellcheck disable=SC2046
  env $(sandbox_env) TAKO_SOCKET="$(gui_socket)" TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token")" \
    "$TAKO_BIN" "$@" < /dev/null > "$TMP/out/$name.out" 2> "$TMP/out/$name.err" &
  CASE_PID=$!
}
# 背景の CLI の終わりを LIMIT 秒まで待つ。結果: RC・ELAPSED（秒・小数 1 桁）・HUNG（1 = 上限まで返らず落とした）
case_wait() {
  local limit="$1" pid="${2:-$CASE_PID}" t0="${3:-$CASE_T0}"
  HUNG=0
  RC=""
  while kill -0 "$pid" 2>/dev/null; do
    if [ $(($(now_ms) - t0)) -ge $((limit * 1000)) ]; then
      HUNG=1
      kill -KILL "$pid" 2>/dev/null
      break
    fi
    sleep 0.05
  done
  wait "$pid" 2>/dev/null
  local rc=$?
  [ "$HUNG" = 1 ] || RC="$rc"
  ELAPSED="$(awk -v ms=$(($(now_ms) - t0)) 'BEGIN { printf "%.1f", ms / 1000 }')"
}
run_case() {
  local name="$1" limit="$2"
  shift 2
  case_start "$name" "$@"
  case_wait "$limit"
}

# MCP の tools/call（`tako_update`）。本文は $TMP/out/<名前>.out
mcp_call() {
  printf '%s\n' \
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3018","version":"0"}}}' \
    "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" \
    > "$TMP/mcp-$3.jsonl"
  local t0
  t0="$(now_ms)"
  # shellcheck disable=SC2046
  env $(sandbox_env) TAKO_SOCKET="$(gui_socket)" TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token")" \
    "$TAKO_BIN" mcp serve < "$TMP/mcp-$3.jsonl" > "$TMP/out/$3-raw.out" 2> "$TMP/out/$3.err" &
  MCP_PID=$!
  case_wait "$4" "$MCP_PID" "$t0"
  MCP_PID=""
  perl -MJSON::PP -ne '
    my $m = eval { JSON::PP->new->utf8->decode($_) } or next;
    next unless defined $m->{id} && $m->{id} == 2;
    binmode STDOUT, ":utf8";
    for my $c (@{ $m->{result}{content} || [] }) { print $c->{text}, "\n" if $c->{type} eq "text" }
    last;' "$TMP/out/$3-raw.out" > "$TMP/out/$3.out"
}

# JSON の欄（`a/b/0/c`）。無ければ absent・null は null・真偽は小文字
jf() {
  perl -MJSON::PP -e '
    local $/; my $t = <STDIN>;
    my $v = eval { JSON::PP->new->utf8->decode($t) };
    defined $v or do { print "absent\n"; exit };
    for my $k (grep { length } split m{/}, $ARGV[0]) {
      if (ref $v eq "HASH") { exists $v->{$k} or do { print "absent\n"; exit }; $v = $v->{$k} }
      elsif (ref $v eq "ARRAY" && $k =~ /^\d+$/) { $v = $v->[$k] }
      else { $v = undef }
      last unless defined $v;
    }
    binmode STDOUT, ":utf8";
    if (!defined $v) { print "null\n" }
    elsif (JSON::PP::is_bool($v)) { print(($v ? "true" : "false"), "\n") }
    elsif (ref $v) { print JSON::PP->new->canonical->encode($v), "\n" }
    else { print "$v\n" }' "$1"
}
# JSON を正規化して比べる（欄の順を問わない）。どちらかが JSON でなければ違う扱い
json_same() {
  perl -MJSON::PP -e '
    my @v;
    for my $f (@ARGV) {
      local $/; open my $h, "<", $f or exit 1; my $t = <$h>;
      my $j = eval { JSON::PP->new->utf8->decode($t) } or exit 1;
      push @v, JSON::PP->new->canonical->encode($j);
    }
    exit($v[0] eq $v[1] ? 0 : 1)' "$1" "$2"
}

# perf.log の「メインスレッド専有: dispatch:<要求> が Nms」の最大の N（無ければ 0）
perf_hold_ms() {
  local log="$TAKO_DATA_DIR/perf.log"
  [ -f "$log" ] || { echo 0; return; }
  perl -ne 'BEGIN { $m = 0 } $m = $1 if /メインスレッド専有: dispatch:'"$1"' が (\d+)ms/ && $1 > $m; END { print "$m\n" }' "$log"
}

start_app() {
  local name="$1"
  shift
  use_dirs "$name"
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
  kill_fakes
  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

# 偽の brew が起こされた回数（calls.log の `brew …` の行）
brew_calls() {
  awk '/^brew /{ n++ } END { print n + 0 }' "$FAKE_DIR/calls.log" 2>/dev/null || echo 0
}

# 偽物が起こされた（GUI が問い合わせを始めた）のを状態で待つ（上限 20 秒）
wait_fake_started() {
  local i f
  for i in $(seq 1 400); do
    for f in "$FAKE_DIR/started"/*; do
      [ -f "$f" ] && return 0
    done
    sleep 0.05
  done
  return 1
}

# 問い合わせの最中に `tako list` が待たされるか（期待 = fast / blocked）
list_during() {
  local label="$1" expect="$2" limit="$3"
  if ! wait_fake_started; then
    fail "$label: 20 秒待っても偽物が起こされない（GUI が問い合わせを起こしていない）"
    return
  fi
  local saved_pid="$CASE_PID" saved_t0="$CASE_T0" saved_name="$CASE_NAME"
  run_case "list-$label" "$limit" -- list
  CASE_PID="$saved_pid"
  CASE_T0="$saved_t0"
  CASE_NAME="$saved_name"
  echo "    問い合わせの最中の tako list: ${ELAPSED} 秒（HUNG=${HUNG}）"
  case "$expect" in
    fast)
      if [ "$HUNG" = 0 ] && awk -v e="$ELAPSED" 'BEGIN { exit !(e < 1.0) }'; then
        pass "$label: 問い合わせの最中も tako list がすぐ返る（${ELAPSED} 秒）"
      else
        fail "$label: 問い合わせの最中に tako list が待たされた（${ELAPSED} 秒・HUNG=${HUNG}）"
      fi
      ;;
    blocked)
      if [ "$HUNG" = 1 ] || awk -v e="$ELAPSED" 'BEGIN { exit !(e >= 1.5) }'; then
        pass "$label: tako list が問い合わせの終わりまで待たされる（${ELAPSED} 秒・HUNG=$HUNG = GUI が止まっている）"
      else
        fail "$label: tako list がすぐ返った（${ELAPSED} 秒。A/B なのに止まっていない）"
      fi
      ;;
  esac
}

# 打ち切った偽物（直接の子と孫）が残っていないこと（記録した pid が 1 つも生きていない）
no_leftover() {
  local label="$1" f alive=""
  sleep 1.5 # 打ち切りの猶予（GROUP_TERM_GRACE = 1 秒）の後に SIGKILL で畳む
  for f in "$FAKE_DIR/pids"/*; do
    [ -f "$f" ] || continue
    kill -0 "${f##*/}" 2>/dev/null && alive="$alive ${f##*/}"
  done
  local n
  n="$(find "$FAKE_DIR/pids" -type f | wc -l | tr -d ' ')"
  if [ "$n" -lt 2 ]; then
    fail "$label: 偽物が直接の子と孫を記録していない（${n} 件）"
  elif [ -z "$alive" ]; then
    pass "$label: 打ち切った偽物（直接の子と孫 = ${n} 本）が残っていない"
  else
    fail "$label: 打ち切った偽物が残っている（pid${alive}）"
  fi
}

# --- 修正後 -----------------------------------------------------------------------
phase_gui() {
  echo "== gui: 修正後（上限は注入で 3 秒・偽物は 1 秒眠ってから答える）"
  set_flags
  start_app gui TAKO_3018_TIMEOUT_SECS=3 || return

  # (1) status: 偽の brew が 1 秒ずつ眠る（判別 = --version + list）
  set_flags brew-delay=1
  case_start gui-status -- update status
  list_during "修正後・status（brew 1 秒 × 2）" fast 10
  case_wait 30
  echo "    tako update（status）: ${ELAPSED} 秒・RC=${RC}"
  check_eq "status が返る" "0/0" "${HUNG}/${RC}"
  check_eq "status: 配布系統（偽の brew の台帳あり = zip）" "zip" "$(jf install_method < "$TMP/out/gui-status.out")"
  check_eq "status: 打ち切りの印は無い" "absent" "$(jf probe_timeout < "$TMP/out/gui-status.out")"
  check_eq "status: brew は判別の 1 回ぶん（--version + list = 2 本）だけ起こされる" "2" \
    "$(brew_calls)"
  : > "$FAKE_DIR/calls.log"

  # (1') status: 台帳に無い（broken-brew）
  set_flags cask-missing
  run_case gui-status-broken 30 -- update status
  check_eq "status: 台帳に無ければ broken-brew" "broken-brew/true" \
    "$(jf install_method < "$TMP/out/gui-status-broken.out")/$(jf broken_brew/brew_available < "$TMP/out/gui-status-broken.out")"
  check_eq "status（broken-brew）: brew は 2 本だけ（判別をやり直さない）" "2" \
    "$(brew_calls)"
  : > "$FAKE_DIR/calls.log"

  # (2) check: 偽の gh が 1 秒・偽の GitHub API が 1 秒
  set_flags gh-delay=1 http-delay=1
  : > "$TMP/api.log"
  case_start gui-check -- update check
  list_during "修正後・check（gh 1 秒 + API 1 秒）" fast 10
  case_wait 30
  echo "    tako update check: ${ELAPSED} 秒・RC=${RC}"
  check_eq "check が返る" "0/0" "${HUNG}/${RC}"
  check_eq "check: 偽の API の新しい版（stable / test）" "99.0.0/99.0.1-test.1" \
    "$(jf stable/version < "$TMP/out/gui-check.out")/$(jf test/version < "$TMP/out/gui-check.out")"
  check_eq "check: gh のトークンで認証して引いた" "GET auth=yes" "$(tail -1 "$TMP/api.log")"
  set_flags
  run_case gui-check-stable 30 -- update check --channel stable

  # (3) CLI と MCP が同じ答え
  set_flags
  mcp_call tako_update '{}' gui-mcp-status 30
  mcp_call tako_update '{"action":"check"}' gui-mcp-check 30
  if json_same "$TMP/out/gui-status.out" "$TMP/out/gui-mcp-status.out"; then
    pass "status: CLI と MCP（tako_update）の答えが同じ"
  else
    fail "status: CLI と MCP の答えが違う"
    diff "$TMP/out/gui-status.out" "$TMP/out/gui-mcp-status.out" | head -10 | sed 's/^/      /'
  fi
  if json_same "$TMP/out/gui-check.out" "$TMP/out/gui-mcp-check.out"; then
    pass "check: CLI と MCP（tako_update）の答えが同じ"
  else
    fail "check: CLI と MCP の答えが違う"
    diff "$TMP/out/gui-check.out" "$TMP/out/gui-mcp-check.out" | head -10 | sed 's/^/      /'
  fi

  # (4) 境界: 同時に 2 回叩く（どちらも返り、その間も GUI は答える）
  set_flags brew-delay=1
  case_start gui-twice-a -- update status
  local pid_a="$CASE_PID" t0_a="$CASE_T0"
  case_start gui-twice-b -- update status
  local pid_b="$CASE_PID" t0_b="$CASE_T0"
  list_during "修正後・status を同時に 2 回" fast 10
  case_wait 30 "$pid_a" "$t0_a"
  local a="${HUNG}/${RC}"
  case_wait 30 "$pid_b" "$t0_b"
  check_eq "同時に 2 回: どちらも返る" "0/0 0/0" "$a ${HUNG}/${RC}"
  if json_same "$TMP/out/gui-twice-a.out" "$TMP/out/gui-twice-b.out"; then
    pass "同時に 2 回: 同じ答え"
  else
    fail "同時に 2 回: 答えが違う"
  fi

  # (5) 境界: gh が未認証（トークンなし = 認証なしで引く。打ち切りの印は出ない）
  set_flags gh-logged-out
  : > "$TMP/api.log"
  run_case gui-check-loggedout 30 -- update check
  check_eq "gh 未認証: check が返る" "0/0" "${HUNG}/${RC}"
  check_eq "gh 未認証: 認証なしで引いた" "GET auth=no" "$(tail -1 "$TMP/api.log")"
  check_eq "gh 未認証: 答えは同じ版・打ち切りの印は無い" "99.0.0/absent" \
    "$(jf stable/version < "$TMP/out/gui-check-loggedout.out")/$(jf probe_timeout < "$TMP/out/gui-check-loggedout.out")"

  # (6) 打ち切り: brew が答えない → 上限 3 秒で理由つき・孫が残らない
  set_flags hang-brew
  case_start gui-hang-brew -- update status
  list_during "修正後・答えない brew" fast 10
  case_wait 30
  echo "    答えない brew の tako update: ${ELAPSED} 秒（上限 3 秒）"
  check_eq "答えない brew: 上限で返る" "0/0" "${HUNG}/${RC}"
  if awk -v e="$ELAPSED" 'BEGIN { exit !(e >= 2.9 && e < 6.0) }'; then
    pass "答えない brew: 上限の秒数（${ELAPSED} 秒）で返る"
  else
    fail "答えない brew: 上限の秒数で返らない（${ELAPSED} 秒）"
  fi
  check_eq "答えない brew: probe_timeout（brew / 3 秒）" "brew/3/brew --version" \
    "$(jf probe_timeout/probe < "$TMP/out/gui-hang-brew.out")/$(jf probe_timeout/waited_secs < "$TMP/out/gui-hang-brew.out")/$(jf probe_timeout/command < "$TMP/out/gui-hang-brew.out")"
  echo "    理由: $(jf probe_timeout/message < "$TMP/out/gui-hang-brew.out")"
  check_eq "答えない brew: 配布系統は zip として答える" "zip" "$(jf install_method < "$TMP/out/gui-hang-brew.out")"
  no_leftover "答えない brew"

  # gh が答えない → 認証なしで引いて答える（打ち切りの印つき）
  set_flags hang-gh
  : > "$TMP/api.log"
  run_case gui-hang-gh 30 -- update check
  echo "    答えない gh の tako update check: ${ELAPSED} 秒"
  check_eq "答えない gh: 上限で返る" "0/0" "${HUNG}/${RC}"
  check_eq "答えない gh: probe_timeout（gh / 3 秒）・認証なしで引いた" "gh/3/GET auth=no" \
    "$(jf probe_timeout/probe < "$TMP/out/gui-hang-gh.out")/$(jf probe_timeout/waited_secs < "$TMP/out/gui-hang-gh.out")/$(tail -1 "$TMP/api.log")"
  check_eq "答えない gh: 版は引けている" "99.0.0" "$(jf stable/version < "$TMP/out/gui-hang-gh.out")"
  no_leftover "答えない gh"

  # GitHub API が答えない → 上限 3 秒で理由つき
  set_flags hang-http
  run_case gui-hang-http 30 -- update check
  echo "    答えない GitHub API の tako update check: ${ELAPSED} 秒"
  check_eq "答えない API: 上限で返る" "0/0" "${HUNG}/${RC}"
  check_eq "答えない API: error（network / timed_out / 3 秒）" "network/true/3" \
    "$(jf error/type < "$TMP/out/gui-hang-http.out")/$(jf error/timed_out < "$TMP/out/gui-hang-http.out")/$(jf error/waited_secs < "$TMP/out/gui-hang-http.out")"
  echo "    理由: $(jf error_message < "$TMP/out/gui-hang-http.out")"
  set_flags

  # (7) 境界: 回線が無い（偽の API を止める = 接続を断られる）
  stop_api
  run_case gui-no-network 30 -- update check
  check_eq "回線が無い: 返る（打ち切りではなく接続の失敗）" "0/0/network/absent" \
    "${HUNG}/${RC}/$(jf error/type < "$TMP/out/gui-no-network.out")/$(jf error/timed_out < "$TMP/out/gui-no-network.out")"
  echo "    回線が無い: ${ELAPSED} 秒・$(jf error_message < "$TMP/out/gui-no-network.out")"
  start_api

  local u
  u="$(perf_hold_ms Update)"
  echo "    perf.log: dispatch:Update の専有の最大 ${u}ms"
  grep -h "dispatch:Update" "$TAKO_DATA_DIR/perf.log" 2>/dev/null | sed 's/^/      /' | head -5
  check_eq "perf.log に dispatch:Update の専有が出ない" "0" "$u"
  stop_app
}

# --- 修正前（A/B） -----------------------------------------------------------------
phase_legacy() {
  echo "== legacy: TAKO_3018_LEGACY=1（UI スレッドで答える・上限なし・素の名前）"
  set_flags
  start_app legacy TAKO_3018_LEGACY=1 TAKO_3018_TIMEOUT_SECS=3 || return

  set_flags brew-delay=1
  : > "$FAKE_DIR/calls.log"
  case_start legacy-status -- update status
  list_during "修正前・status（brew 1 秒 × 2 × 2 回の判別）" blocked 10
  case_wait 30
  echo "    tako update（status）: ${ELAPSED} 秒"
  check_eq "修正前の status: brew を判別 2 回ぶん（4 本）起こす" "4" \
    "$(brew_calls)"
  set_flags cask-missing
  run_case legacy-status-broken 30 -- update status

  set_flags gh-delay=1 http-delay=1
  case_start legacy-check -- update check
  list_during "修正前・check（gh 1 秒 + API 1 秒）" blocked 10
  case_wait 30
  set_flags
  run_case legacy-check-stable 30 -- update check --channel stable
  set_flags gh-logged-out
  run_case legacy-check-loggedout 30 -- update check

  local pair
  for pair in status status-broken check check-stable check-loggedout; do
    if [ ! -f "$TMP/out/gui-$pair.out" ]; then
      unmeasured "修正後の $pair が無いので突き合わせない（ONLY=legacy）"
    elif json_same "$TMP/out/gui-$pair.out" "$TMP/out/legacy-$pair.out"; then
      pass "同じ入力で修正前後の応答が一致: tako update $pair"
    else
      fail "修正前後の応答が違う: tako update $pair"
      diff "$TMP/out/gui-$pair.out" "$TMP/out/legacy-$pair.out" | head -10 | sed 's/^/      /'
    fi
  done

  # 修正前は答えない brew を上限なしで待つ（6 秒で見切り、偽物を落として GUI を戻す）
  set_flags hang-brew
  case_start legacy-hang-brew -- update status
  list_during "修正前・答えない brew" blocked 4
  case_wait 6
  check_eq "修正前・答えない brew: 6 秒待っても返らない" "1" "$HUNG"
  # 偽物を落として GUI を戻す（印を先に消す = 修正前の 2 回目の判別が止まらない）
  set_flags
  run_case legacy-after-hang 30 -- list
  check_eq "修正前・答えない brew: 偽物を落とすと GUI が戻る" "0/0" "${HUNG}/${RC}"

  local u
  u="$(perf_hold_ms Update)"
  echo "    perf.log: dispatch:Update の専有の最大 ${u}ms"
  grep -h "メインスレッド専有: dispatch:Update" "$TAKO_DATA_DIR/perf.log" 2>/dev/null | sed 's/^/      /' | head -6
  if [ "$u" -ge 1500 ]; then pass "A/B: perf.log に dispatch:Update の専有（${u}ms）"; else fail "A/B: dispatch:Update の専有が出ない（${u}ms）"; fi
  stop_app
}

want gui && phase_gui
want legacy && phase_legacy

echo
echo "結果: PASS $PASS / FAIL $FAIL / 未実測 $UNMEASURED"
[ "$FAIL" -eq 0 ] || exit 1
tako_exit 0
