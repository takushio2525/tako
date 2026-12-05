#!/usr/bin/env bash
# test-update-apply-offload-3023.sh — #3023: `tako update apply` / `apply-zip` / `repair` が GUI を止めず、
# ダウンロードの無通信に上限を持つことの実経路テスト
#
# 眠ってから答える偽の brew / gh・偽の GitHub API（`TAKO_3018_RELEASES_URL`）・ゆっくり配る偽の配布物（同じ偽の
# サーバーの `/d/…`）を置いた隔離 GUI に `tako update apply-zip` / `apply` / `repair` を投げ、適用の最中に別の IPC
# （`tako list`）が待たされるかと、perf.log の `メインスレッド専有: dispatch:Update` の有無を A/B で見る
# （番号は Issue #3023 の依頼の受け入れ条件）:
#   1. 修正後は適用の最中も `tako list` がすぐ返り、perf.log に dispatch:Update の専有が出ない。
#      修正前（`TAKO_3023_LEGACY=1`）は `tako list` が適用の終わりまで待たされ、perf.log に専有が出る
#   2. 差し替え先は検証プロセスだけが読む口（`TAKO_3023_APP_INSTALL_PATH`）で一時 dir の偽の tako.app へ向け、
#      本物の /Applications/tako.app は段の前後で時刻・inode・ハッシュが変わらない
#   3. 配布物の取得が無通信のまま止まったら、上限（注入で 3 秒）で理由つきで返り、途中のファイル（一時 dir の
#      `tako-update`）と子が残らない（修正前は止まったまま返らない）
#   4. repair は判別の brew が上限で打ち切られたら「確かめられなかった」で断り、「修復は不要」と言わない
#   境界: 取得が途中で切れる・展開に失敗する・同時に 2 回叩く・brew が無い。CLI と MCP（`tako_update`）は同じ答え
#
# **本物の brew / gh / GitHub / 配布物は使わない**: 偽物だけが居る PATH で起こした GUI が偽物を指すことを最初に
# 確かめる。**中身のある zip（差し替えまで進む配布物）は、走っている GUI が差し替え先の口を読んでいる
# （`tako update status` の `broken_brew.app_path` が一時 dir を指す）と確かめた段でだけ配る**。口を持たない版
# （#3023 より前の木）では壊れた zip と止まる取得だけを配る = 差し替えまで進まない。
# **本番の tako にも利用者の設定にも触らない**: data / discovery / HOME / TMPDIR は mktemp 配下。落とすのは自分で
# 起こした pid だけ。窓は常設の仮想ディスプレイ（tako-vd）へ出る。
#
# 選んで回す: ONLY=gui|legacy（既定は両方）。
# CI には登録しない（GUI が要る）。CI 側の担保は単体テスト（dispatch.rs / update_checker.rs の `issue3023_*`）と番犬
# （`crates/tako-control/tests/issue3018_update_offload_watchdog.rs` の #3023 の節）。
#
# 使い方: bash scripts/test-update-apply-offload-3023.sh
set -uo pipefail
# 人が読む出力は表示言語に従う（#2365）。判定は日本語の字面なので日本語表示へ固定する
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  CLAUDE_CODE_PLUGIN_DIRS TAKO_CLI TAKO_3018_LEGACY TAKO_3018_TIMEOUT_SECS TAKO_3018_RELEASES_URL \
  TAKO_3023_LEGACY TAKO_3023_APP_INSTALL_PATH TAKO_3023_DOWNLOAD_TIMEOUT_SECS \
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

TMP="$(mktemp -d /tmp/tako-3023-XXXXXX)"
APP_PID=""
MCP_PID=""
API_PID=""
FAKE_DIR="$TMP/fake"
REAL_APP=/Applications/tako.app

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
tako_exit_trap cleanup "tako update の適用を background で答えるかの実経路テスト"

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
caffeinate -d -u -w $$ >/dev/null 2>&1 &

# --- 本物の /Applications/tako.app の見張り（時刻・inode・ハッシュ） ------------------------
real_app_fingerprint() {
  if [ ! -e "$REAL_APP" ]; then
    echo "absent"
    return
  fi
  local m i h1 h2
  m="$(stat -f '%m' "$REAL_APP")"
  i="$(stat -f '%i' "$REAL_APP")"
  h1="$(shasum -a 256 "$REAL_APP/Contents/MacOS/tako-app" 2>/dev/null | cut -c1-16)"
  h2="$(shasum -a 256 "$REAL_APP/Contents/Info.plist" 2>/dev/null | cut -c1-16)"
  echo "mtime=$m inode=$i tako-app=$h1 Info.plist=$h2"
}
REAL_BEFORE="$(real_app_fingerprint)"
echo "  本物の ${REAL_APP}（始まり $(date '+%H:%M:%S')）: $REAL_BEFORE"
check_real_app() {
  local now
  now="$(real_app_fingerprint)"
  if [ "$now" = "$REAL_BEFORE" ]; then
    pass "$1: 本物の $REAL_APP は変わっていない（$(date '+%H:%M:%S')・${now}）"
  else
    fail "$1: 本物の $REAL_APP が変わった（前 ${REAL_BEFORE} / 今 ${now}）。直ちに止める"
    exit 1
  fi
}

# --- 偽の brew / gh -------------------------------------------------------------------
HOME_DIR="$TMP/home"
mkdir -p "$HOME_DIR" "$TMP/stubs" "$TMP/nobrew" "$FAKE_DIR/pids" "$FAKE_DIR/started" "$TMP/out" "$TMP/tmpdir"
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
# 偽の brew（#3023 の実測用）。本物の brew を一切呼ばない。判別の 2 つと修復の install --force だけに答える
. "$(dirname "$0")/fake-common.sh"
mark "brew $*"
case "$1" in
  --version)
    [ -e "$FAKE_DIR/hang-brew" ] && hang
    echo "Homebrew 4.9.99-fake3023"
    exit 0
    ;;
  list)
    [ -e "$FAKE_DIR/hang-brew" ] && hang
    [ -e "$FAKE_DIR/cask-missing" ] && exit 1
    exit 0
    ;;
  install)
    : > "$FAKE_DIR/pids/$$"
    delay brew-install
    echo "==> 偽の brew install（#3023）: $*"
    exit 0
    ;;
esac
echo "偽の brew は '$*' に答えない（#3023 のテスト）" >&2
exit 2
SH
cat > "$TMP/stubs/gh" <<'SH'
#!/bin/sh
# 偽の gh（#3023 の実測用）。トークンは偽物で、偽の GitHub API にだけ送られる
. "$(dirname "$0")/fake-common.sh"
mark "gh $*"
if [ "$1 $2" = "auth token" ]; then
  echo "gho_fake3023token"
  exit 0
fi
exit 2
SH
printf '#!/bin/sh\nif [ "$1" = "-l" ]; then shift; fi\nexec /bin/sh "$@"\n' > "$TMP/stubs/isosh"
# 実行権は空打ちの補助が付ける（素の chmod にしない = #2222 / #2228）
fake_exec_warm "$TMP/stubs/brew" "$TMP/stubs/gh" "$TMP/stubs/isosh" || exit 1
# brew の居ない PATH（境界: brew が無い）。gh と対話のシェルだけ写す
command cp -f "$TMP/stubs/gh" "$TMP/stubs/fake-common.sh" "$TMP/nobrew/"
fake_exec_warm "$TMP/nobrew/gh" || exit 1
SANDBOX_PATH="$TMP/stubs:/usr/bin:/bin:/usr/sbin:/sbin"
NOBREW_PATH="$TMP/nobrew:/usr/bin:/bin:/usr/sbin:/sbin"
for name in brew gh; do
  resolved="$(env -i PATH="$SANDBOX_PATH" /bin/sh -c "command -v $name")"
  case "$resolved" in
    "$TMP"/*) pass "砂場の PATH の $name は偽物（${resolved}）" ;;
    *) fail "砂場の PATH の $name が偽物でない（${resolved}）"; exit 1 ;;
  esac
done
if env -i PATH="$NOBREW_PATH" /bin/sh -c "command -v brew" >/dev/null 2>&1; then
  fail "brew の居ない PATH に brew が見える"
  exit 1
fi

# --- 偽の配布物 --------------------------------------------------------------------------
# 中身のある zip（tako.app に印のファイル）と、zip として読めない塊
mkdir -p "$TMP/payload/tako.app/Contents/MacOS" "$TMP/payload/tako.app/Contents/Resources"
printf 'new-3023\n' > "$TMP/payload/tako.app/Contents/MacOS/marker"
# 圧縮の効かない詰め物（無通信の段で「頭と 1 KB だけ送って黙る」が本文の途中になる大きさにする）
head -c 262144 /dev/urandom > "$TMP/payload/tako.app/Contents/Resources/pad.bin"
printf '<?xml version="1.0"?><plist version="1.0"><dict/></plist>\n' > "$TMP/payload/tako.app/Contents/Info.plist"
(cd "$TMP/payload" && /usr/bin/ditto -c -k --keepParent tako.app "$TMP/good.zip") || {
  fail "偽の配布物（zip）を作れない"
  exit 1
}
/usr/bin/perl -e 'print "not a zip (#3023) " x 4000' > "$TMP/garbage.zip"
if [ "$(wc -c < "$TMP/good.zip")" -lt 65536 ]; then
  fail "偽の配布物（zip）が小さすぎる（無通信の段で本文の途中で黙れない）"
  exit 1
fi
# 差し替え先（検証プロセスだけが読む口 `TAKO_3023_APP_INSTALL_PATH`）の偽の tako.app
FAKE_APP="$TMP/apps/tako.app"
reset_fake_app() {
  rm -rf "${TMP:?}/apps"
  mkdir -p "$FAKE_APP/Contents/MacOS"
  printf 'old-3023\n' > "$FAKE_APP/Contents/MacOS/marker"
}
reset_fake_app
fake_app_marker() { cat "$FAKE_APP/Contents/MacOS/marker" 2>/dev/null || echo absent; }

# --- 偽の GitHub API + 配布物のサーバー ---------------------------------------------------
# API は `http-delay` 秒眠ってから答える。配布物（`/d/<名前>`）は `dl-body`（配るファイル）を `dl-secs` 秒かけて
# 少しずつ配る。`dl-hang` があれば頭と 1 KB だけ送って黙る（無通信）。`dl-cut` があれば半分で接続を切る
ARCH="$(uname -m)"
cat > "$TMP/api.py" <<'PY'
import http.server, json, os, sys, time
fake_dir, port_file, log, arch, port = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4], int(sys.argv[5])
def flag(name):
    return os.path.exists(os.path.join(fake_dir, name))
def num(name, default):
    try:
        return float(open(os.path.join(fake_dir, name)).read())
    except Exception:
        return default
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        host = self.headers.get("Host")
        if self.path.startswith("/d/"):
            return self.download()
        with open(log, "a") as f:
            f.write("GET api\n")
        def release(tag, pre):
            name = "tako-%s-macos-%s.zip" % (tag, arch)
            return {"tag_name": tag, "prerelease": pre, "html_url": "https://example.invalid/r/" + tag,
                    "body": "notes " + tag,
                    "assets": [{"name": name, "browser_download_url": "http://%s/d/%s" % (host, name), "size": 1}]}
        body = json.dumps([release("v99.0.1-test.1", True), release("v99.0.0", False)]).encode()
        time.sleep(num("http-delay", 0))
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.send_header("connection", "close")
        self.end_headers()
        self.wfile.write(body)
    def download(self):
        open(os.path.join(fake_dir, "started", "dl"), "w").close()
        with open(log, "a") as f:
            f.write("GET %s\n" % self.path)
        try:
            body = open(open(os.path.join(fake_dir, "dl-body")).read().strip(), "rb").read()
        except Exception:
            body = b"no body"
        self.send_response(200)
        self.send_header("content-type", "application/zip")
        self.send_header("content-length", str(len(body)))
        self.send_header("connection", "close")
        self.end_headers()
        if flag("dl-hang"):
            self.wfile.write(body[:1024])
            self.wfile.flush()
            time.sleep(600)
            return
        if flag("dl-cut"):
            self.wfile.write(body[: len(body) // 2])
            self.wfile.flush()
            self.close_connection = True
            return
        secs = num("dl-secs", 0)
        chunks = 20
        step = max(1, len(body) // chunks + 1)
        for i in range(0, len(body), step):
            self.wfile.write(body[i:i + step])
            self.wfile.flush()
            time.sleep(secs / chunks)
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
echo "  偽の GitHub API と配布物: 127.0.0.1:${API_PORT}"

# 砂場の env（GUI と CLI で同じ）。差し替え先と一時 dir は mktemp 配下
SANDBOX_PATH_NOW="$SANDBOX_PATH"
sandbox_env() {
  echo "HOME=$HOME_DIR" "SHELL=$TMP/stubs/isosh" "TAKO_ISOLATED=1" "PATH=$SANDBOX_PATH_NOW" "FAKE_DIR=$FAKE_DIR" \
    "TMPDIR=$TMP/tmpdir/" "TAKO_3018_RELEASES_URL=$API_URL" "TAKO_3023_APP_INSTALL_PATH=$FAKE_APP"
}

# 印を置き直す（前の段の偽物と pid の記録は先に片付ける）。引数は `名前` か `名前=中身`
set_flags() {
  rm -f "${FAKE_DIR:?}"/hang-* "${FAKE_DIR:?}"/*-delay "${FAKE_DIR:?}"/cask-missing "${FAKE_DIR:?}"/dl-*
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
# CLI の答え（成功は stdout の JSON・断りは stderr の文）を 1 つにまとめる
answer_of() { cat "$TMP/out/$1.out" "$TMP/out/$1.err" 2>/dev/null; }

# MCP の tools/call（`tako_update`）。本文は $TMP/out/<名前>.out
mcp_call() {
  printf '%s\n' \
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3023","version":"0"}}}' \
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
    print(($m->{result}{isError} ? "isError\n" : "ok\n"));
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
# JSON を正規化して比べる（欄の順を問わない）。JSON でなければ文字のまま比べる
json_same() {
  perl -MJSON::PP -e '
    my @v;
    for my $f (@ARGV) {
      local $/; open my $h, "<", $f or exit 1; my $t = <$h>;
      my $j = eval { JSON::PP->new->utf8->decode($t) };
      push @v, defined $j ? JSON::PP->new->canonical->encode($j) : $t;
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
  launch_isolated_gui "$TMP/app-${name}.log" $(sandbox_env) TAKO_PERSIST=0 TAKO_3018_TIMEOUT_SECS=3 ${@+"$@"} || rc=$?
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

# 偽物（偽の brew・配布物の取得）が起こされた（GUI が適用を始めた）のを状態で待つ（上限 20 秒）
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

# 適用の最中に `tako list` が待たされるか（期待 = fast / blocked）。LIST_ELAPSED に秒を残す
list_during() {
  local label="$1" expect="$2" limit="$3"
  if ! wait_fake_started; then
    fail "$label: 20 秒待っても偽物が起こされない（GUI が適用を始めていない）"
    return
  fi
  local saved_pid="$CASE_PID" saved_t0="$CASE_T0" saved_name="$CASE_NAME"
  run_case "list-$label" "$limit" -- list
  CASE_PID="$saved_pid"
  CASE_T0="$saved_t0"
  CASE_NAME="$saved_name"
  LIST_ELAPSED="$ELAPSED"
  echo "    適用の最中の tako list: ${ELAPSED} 秒（HUNG=${HUNG}）"
  case "$expect" in
    fast)
      if [ "$HUNG" = 0 ] && awk -v e="$ELAPSED" 'BEGIN { exit !(e < 1.0) }'; then
        pass "$label: 適用の最中も tako list がすぐ返る（${ELAPSED} 秒）"
      else
        fail "$label: 適用の最中に tako list が待たされた（${ELAPSED} 秒・HUNG=${HUNG}）"
      fi
      ;;
    blocked)
      if [ "$HUNG" = 1 ] || awk -v e="$ELAPSED" 'BEGIN { exit !(e >= 1.5) }'; then
        pass "$label: tako list が適用の終わりまで待たされる（${ELAPSED} 秒・HUNG=$HUNG = GUI が止まっている）"
      else
        fail "$label: tako list がすぐ返った（${ELAPSED} 秒。A/B なのに止まっていない）"
      fi
      ;;
  esac
}

# 一時 dir に途中のファイル（取得した zip・展開・差し替えの作業 dir）が残っていない
no_partial() {
  local label="$1" left
  left="$(cd "$TMP" && find tmpdir apps -name 'tako-update*' -o -name '*.tako-replace-*' -o -name 'tako.app.bak' 2>/dev/null | tr '\n' ' ')"
  if [ -z "$left" ]; then
    pass "$label: 途中のファイルが残っていない（一時 dir の tako-update・差し替えの作業 dir）"
  else
    fail "$label: 途中のファイルが残っている: $left"
  fi
}
# GUI の子に ditto / brew が残っていない
no_child_left() {
  local label="$1" kids
  kids="$(ps -A -o ppid= -o comm= | awk -v p="$APP_PID" '$1 == p && ($2 ~ /ditto|brew/) { print $2 }' | tr '\n' ' ')"
  if [ -z "$kids" ]; then
    pass "$label: GUI の子に ditto / brew が残っていない"
  else
    fail "$label: GUI の子が残っている: $kids"
  fi
}

# 走っている GUI が差し替え先の口を読んでいるか（broken-brew の診断の app_path が偽の tako.app を指す）。
# 読んでいなければ中身のある zip は配らない（本物の /Applications/tako.app を書き換えないため）
OVERRIDE_OK=0
probe_override() {
  set_flags cask-missing
  run_case "override-probe-$1" 30 -- update status
  local got
  got="$(jf broken_brew/app_path < "$TMP/out/override-probe-$1.out")"
  if [ "$got" = "$FAKE_APP" ]; then
    OVERRIDE_OK=1
    pass "$1: GUI は差し替え先の口を読んでいる（broken_brew.app_path = 一時 dir の tako.app）"
  else
    OVERRIDE_OK=0
    unmeasured "$1: GUI が差し替え先の口を読んでいない（app_path = ${got}）。中身のある zip は配らない"
  fi
  set_flags
}

# --- 修正後 -----------------------------------------------------------------------
phase_gui() {
  echo "== gui: 修正後（取得の上限は注入で 3 秒・brew / gh の上限 3 秒）"
  set_flags
  start_app gui TAKO_3023_DOWNLOAD_TIMEOUT_SECS=3 || return
  check_real_app "修正後・起動"
  probe_override gui
  if [ "$OVERRIDE_OK" != 1 ]; then
    fail "修正後の GUI が差し替え先の口を読まない"
    stop_app
    return
  fi

  # (1) apply-zip: 中身のある zip を 3 秒かけて配る → 差し替えまで進む
  reset_fake_app
  set_flags "dl-body=$TMP/good.zip" dl-secs=3
  case_start gui-applyzip -- update apply-zip
  list_during "修正後・apply-zip（取得 3 秒）" fast 10
  echo "$LIST_ELAPSED" > "$TMP/out/list-gui-applyzip.sec"
  case_wait 60
  echo "    tako update apply-zip: ${ELAPSED} 秒・RC=${RC}"
  check_eq "apply-zip が返る" "0/0" "${HUNG}/${RC}"
  check_eq "apply-zip: updated / version / install_method" "true/99.0.0/zip (fallback)" \
    "$(jf updated < "$TMP/out/gui-applyzip.out")/$(jf version < "$TMP/out/gui-applyzip.out")/$(jf install_method < "$TMP/out/gui-applyzip.out")"
  echo "    message: $(jf message < "$TMP/out/gui-applyzip.out")"
  check_eq "apply-zip: 偽の tako.app が配布物の中身へ差し替わった" "new-3023" "$(fake_app_marker)"
  no_partial "apply-zip（成功）"
  no_child_left "apply-zip（成功）"
  check_real_app "修正後・apply-zip"

  # (2) apply（配布系統に任せる = zip の判別なので zip で差し替える）
  reset_fake_app
  set_flags "dl-body=$TMP/good.zip" dl-secs=2
  case_start gui-apply -- update apply
  list_during "修正後・apply（取得 2 秒）" fast 10
  case_wait 60
  check_eq "apply が返る" "0/0" "${HUNG}/${RC}"
  check_eq "apply: updated / install_method" "true/zip" \
    "$(jf updated < "$TMP/out/gui-apply.out")/$(jf install_method < "$TMP/out/gui-apply.out")"
  check_eq "apply: 偽の tako.app が差し替わった" "new-3023" "$(fake_app_marker)"
  check_real_app "修正後・apply"

  # (3) repair: 台帳に無い（broken-brew）→ 偽の brew install --force が 3 秒
  set_flags cask-missing brew-install-delay=3
  case_start gui-repair -- update repair
  list_during "修正後・repair（brew install 3 秒）" fast 10
  echo "$LIST_ELAPSED" > "$TMP/out/list-gui-repair.sec"
  case_wait 60
  echo "    tako update repair: ${ELAPSED} 秒・RC=${RC}"
  check_eq "repair が返る" "0/0" "${HUNG}/${RC}"
  check_eq "repair: repaired / install_method" "true/broken-brew" \
    "$(jf repaired < "$TMP/out/gui-repair.out")/$(jf install_method < "$TMP/out/gui-repair.out")"

  # (4) CLI と MCP が同じ答え（repair・壊れた zip の断り）
  set_flags cask-missing
  run_case gui-repair-cli 30 -- update repair
  mcp_call tako_update '{"action":"repair"}' gui-mcp-repair 30
  if [ "$(head -1 "$TMP/out/gui-mcp-repair.out")" = ok ] \
    && json_same "$TMP/out/gui-repair-cli.out" <(tail -n +2 "$TMP/out/gui-mcp-repair.out"); then
    pass "repair: CLI と MCP（tako_update）の答えが同じ"
  else
    fail "repair: CLI と MCP の答えが違う"
    head -5 "$TMP/out/gui-mcp-repair.out" | sed 's/^/      /'
  fi
  reset_fake_app
  set_flags "dl-body=$TMP/garbage.zip"
  run_case gui-garbage 30 -- update apply-zip
  mcp_call tako_update '{"action":"apply-zip"}' gui-mcp-garbage 30
  local cli_err mcp_err
  cli_err="$(cat "$TMP/out/gui-garbage.err")"
  mcp_err="$(tail -n +2 "$TMP/out/gui-mcp-garbage.out")"
  echo "    壊れた zip の断り（CLI）: $cli_err"
  case "$cli_err" in
    *"ZIP の展開に失敗"*) pass "展開に失敗: 理由つきで断る" ;;
    *) fail "展開に失敗: 断りの文が違う: $cli_err" ;;
  esac
  case "$(head -1 "$TMP/out/gui-mcp-garbage.out")/$mcp_err" in
    isError/*"ZIP の展開に失敗"*) pass "展開に失敗: MCP も同じ断り（isError）" ;;
    *) fail "展開に失敗: MCP の断りが違う: $(head -3 "$TMP/out/gui-mcp-garbage.out")" ;;
  esac
  check_eq "展開に失敗: 偽の tako.app はそのまま" "old-3023" "$(fake_app_marker)"
  no_partial "展開に失敗"

  # (5) 無通信: 頭と 1 KB だけ送って黙る → 上限 3 秒で理由つき・途中のファイルが残らない
  reset_fake_app
  set_flags "dl-body=$TMP/good.zip" dl-hang
  case_start gui-dl-hang -- update apply-zip
  list_during "修正後・無通信の取得" fast 10
  case_wait 30
  echo "    無通信の tako update apply-zip: ${ELAPSED} 秒・RC=${RC}（上限 3 秒）"
  check_eq "無通信: 上限で返る（断り = 終了コード 1）" "0/1" "${HUNG}/${RC}"
  if awk -v e="$ELAPSED" 'BEGIN { exit !(e >= 2.9 && e < 8.0) }'; then
    pass "無通信: 上限の秒数（${ELAPSED} 秒）で返る"
  else
    fail "無通信: 上限の秒数で返らない（${ELAPSED} 秒）"
  fi
  echo "    理由: $(cat "$TMP/out/gui-dl-hang.err")"
  case "$(cat "$TMP/out/gui-dl-hang.err")" in
    *"3 秒"*"届かなかった"*) pass "無通信: 待った秒数と理由を言う" ;;
    *) fail "無通信: 理由の文が違う" ;;
  esac
  check_eq "無通信: 偽の tako.app はそのまま" "old-3023" "$(fake_app_marker)"
  no_partial "無通信"
  no_child_left "無通信"

  # (6) 取得が途中で切れる（半分で接続を閉じる）
  reset_fake_app
  set_flags "dl-body=$TMP/good.zip" dl-cut
  run_case gui-dl-cut 30 -- update apply-zip
  echo "    途中で切れる: ${ELAPSED} 秒・RC=${RC}・$(cat "$TMP/out/gui-dl-cut.err")"
  check_eq "途中で切れる: 断りで返る" "0/1" "${HUNG}/${RC}"
  check_eq "途中で切れる: 偽の tako.app はそのまま" "old-3023" "$(fake_app_marker)"
  no_partial "途中で切れる"

  # (7) 同時に 2 回: 2 本目は「別の更新が進行中」で断り、1 本目は差し替えまで進む
  reset_fake_app
  set_flags "dl-body=$TMP/good.zip" dl-secs=3
  case_start gui-twice-a -- update apply-zip
  local pid_a="$CASE_PID" t0_a="$CASE_T0"
  wait_fake_started || true
  run_case gui-twice-b 30 -- update apply-zip
  local b="${HUNG}/${RC}/${ELAPSED}"
  case_wait 60 "$pid_a" "$t0_a"
  check_eq "同時に 2 回: 1 本目は差し替えまで進む" "0/0/true" "${HUNG}/${RC}/$(jf updated < "$TMP/out/gui-twice-a.out")"
  echo "    2 本目: $b 秒・$(cat "$TMP/out/gui-twice-b.err")"
  case "${b%%/*}/$(cat "$TMP/out/gui-twice-b.err")" in
    0/*"別の更新"*"進行中"*) pass "同時に 2 回: 2 本目は待たずに「別の更新が進行中」で断る" ;;
    *) fail "同時に 2 回: 2 本目の答えが違う（${b}）" ;;
  esac
  check_eq "同時に 2 回: 偽の tako.app は 1 回だけ差し替わった" "new-3023" "$(fake_app_marker)"
  no_partial "同時に 2 回"

  # (8) repair の打ち切り: 判別の brew が答えない → 上限 3 秒で「確かめられなかった」（「修復は不要」と言わない）
  set_flags hang-brew
  case_start gui-repair-hang -- update repair
  list_during "修正後・答えない brew の repair" fast 10
  case_wait 30
  echo "    答えない brew の repair: ${ELAPSED} 秒・RC=${RC}・$(cat "$TMP/out/gui-repair-hang.err")"
  check_eq "repair の打ち切り: 断りで返る" "0/1" "${HUNG}/${RC}"
  case "$(cat "$TMP/out/gui-repair-hang.err")" in
    *"修復は不要"*) fail "repair の打ち切り: 「修復は不要」と言っている" ;;
    *"確かめられなかった"*"brew --version"*"3 秒"*) pass "repair の打ち切り: 確かめられなかったと理由・秒数つきで断る" ;;
    *) fail "repair の打ち切り: 断りの文が違う" ;;
  esac
  set_flags

  # (9) brew が無い: repair は「修復は不要（zip）」（brew が無ければ broken-brew ではない = 修正前と同じ）
  stop_app
  SANDBOX_PATH_NOW="$NOBREW_PATH"
  start_app gui-nobrew TAKO_3023_DOWNLOAD_TIMEOUT_SECS=3 || { SANDBOX_PATH_NOW="$SANDBOX_PATH"; return; }
  run_case gui-nobrew-repair 30 -- update repair
  echo "    brew が無い repair: RC=${RC}・$(cat "$TMP/out/gui-nobrew-repair.err")"
  case "$RC/$(cat "$TMP/out/gui-nobrew-repair.err")" in
    1/*"zip"*"修復は不要"*) pass "brew が無い: repair は zip として修復は不要（brew が無ければ broken-brew ではない）" ;;
    *) fail "brew が無い: repair の答えが違う" ;;
  esac
  reset_fake_app
  set_flags "dl-body=$TMP/good.zip"
  run_case gui-nobrew-applyzip 60 -- update apply-zip
  check_eq "brew が無い: apply-zip は zip で差し替える" "0/0/true/new-3023" \
    "${HUNG}/${RC}/$(jf updated < "$TMP/out/gui-nobrew-applyzip.out")/$(fake_app_marker)"
  SANDBOX_PATH_NOW="$SANDBOX_PATH"

  local u
  u="$(perf_hold_ms Update)"
  echo "    perf.log: dispatch:Update の専有の最大 ${u}ms（直前の GUI = brew の無い段）"
  check_eq "perf.log に dispatch:Update の専有が出ない（brew の無い段）" "0" "$u"
  u="$(TAKO_DATA_DIR="$TMP/gui/data" perf_hold_ms Update)"
  echo "    perf.log: dispatch:Update の専有の最大 ${u}ms（修正後の主な段）"
  grep -h "dispatch:Update" "$TMP/gui/data/perf.log" 2>/dev/null | sed 's/^/      /' | head -5
  check_eq "perf.log に dispatch:Update の専有が出ない" "0" "$u"
  check_real_app "修正後・終わり"
  stop_app
}

# --- 修正前（A/B） -----------------------------------------------------------------
phase_legacy() {
  echo "== legacy: TAKO_3023_LEGACY=1（UI スレッドで適用を待つ・取得に上限なし）"
  set_flags
  start_app legacy TAKO_3023_LEGACY=1 TAKO_3023_DOWNLOAD_TIMEOUT_SECS=3 || return
  check_real_app "修正前・起動"
  probe_override legacy

  # (1) apply-zip: 壊れた zip を 3 秒かけて配る（差し替えまで進まない）
  reset_fake_app
  set_flags "dl-body=$TMP/garbage.zip" dl-secs=3
  case_start legacy-garbage-slow -- update apply-zip
  list_during "修正前・apply-zip（取得 3 秒・壊れた zip）" blocked 10
  echo "$LIST_ELAPSED" > "$TMP/out/list-legacy-applyzip.sec"
  case_wait 60
  echo "    tako update apply-zip: ${ELAPSED} 秒・RC=${RC}・$(cat "$TMP/out/legacy-garbage-slow.err")"
  check_real_app "修正前・apply-zip（壊れた zip）"

  # (1') 中身のある zip は口を読んでいると確かめた GUI でだけ配る
  if [ "$OVERRIDE_OK" = 1 ]; then
    reset_fake_app
    set_flags "dl-body=$TMP/good.zip" dl-secs=3
    case_start legacy-applyzip -- update apply-zip
    list_during "修正前・apply-zip（取得 3 秒）" blocked 10
    case_wait 60
    check_eq "修正前・apply-zip: 差し替えまで進む" "0/0/new-3023" "${HUNG}/${RC}/$(fake_app_marker)"
    check_real_app "修正前・apply-zip"
  fi

  # (2) repair: broken-brew → 偽の brew install --force が 3 秒
  set_flags cask-missing brew-install-delay=3
  case_start legacy-repair -- update repair
  list_during "修正前・repair（brew install 3 秒）" blocked 10
  echo "$LIST_ELAPSED" > "$TMP/out/list-legacy-repair.sec"
  case_wait 60
  echo "    tako update repair: ${ELAPSED} 秒・RC=${RC}"
  set_flags cask-missing
  run_case legacy-repair-cli 30 -- update repair
  reset_fake_app
  set_flags "dl-body=$TMP/garbage.zip"
  run_case legacy-garbage 30 -- update apply-zip

  local pair
  for pair in repair repair-cli garbage; do
    if [ ! -f "$TMP/out/gui-$pair.out" ]; then
      unmeasured "修正後の $pair が無いので突き合わせない（ONLY=legacy）"
    elif [ "$pair" = garbage ]; then
      check_eq "同じ入力で修正前後の断りが一致: apply-zip（壊れた zip）" "$(cat "$TMP/out/gui-$pair.err")" \
        "$(cat "$TMP/out/legacy-$pair.err")"
    elif json_same "$TMP/out/gui-$pair.out" "$TMP/out/legacy-$pair.out"; then
      pass "同じ入力で修正前後の応答が一致: tako update $pair"
    else
      fail "修正前後の応答が違う: tako update $pair"
      diff "$TMP/out/gui-$pair.out" "$TMP/out/legacy-$pair.out" | head -10 | sed 's/^/      /'
    fi
  done
  if [ "$OVERRIDE_OK" = 1 ] && [ -f "$TMP/out/gui-applyzip.out" ]; then
    if json_same "$TMP/out/gui-applyzip.out" "$TMP/out/legacy-applyzip.out"; then
      pass "同じ入力で修正前後の応答が一致: tako update apply-zip（差し替えまで）"
    else
      fail "修正前後の応答が違う: tako update apply-zip"
      diff "$TMP/out/gui-applyzip.out" "$TMP/out/legacy-applyzip.out" | head -10 | sed 's/^/      /'
    fi
  fi

  # (3) repair の打ち切り（修正前）: 判別の brew が答えない → 「修復は不要」と言ってしまう
  set_flags hang-brew
  run_case legacy-repair-hang 30 -- update repair
  echo "    修正前・答えない brew の repair: ${ELAPSED} 秒・$(cat "$TMP/out/legacy-repair-hang.err")"
  case "$(cat "$TMP/out/legacy-repair-hang.err")" in
    *"修復は不要"*) pass "修正前・repair の打ち切り: 「修復は不要」と言う（#3023 の食い違い）" ;;
    *) fail "修正前・repair の打ち切り: 「修復は不要」と言わない（A/B が効いていない）" ;;
  esac

  # (4) 修正前は無通信の取得を上限なしで待つ（8 秒で見切り、偽のサーバーを止めて GUI を戻す）
  reset_fake_app
  set_flags "dl-body=$TMP/garbage.zip" dl-hang
  case_start legacy-dl-hang -- update apply-zip
  list_during "修正前・無通信の取得" blocked 4
  case_wait 8
  check_eq "修正前・無通信: 8 秒待っても返らない" "1" "$HUNG"
  # 偽のサーバーを止める = 接続が切れて GUI が戻る（壊れた zip なので差し替えまで進まない）
  stop_api
  run_case legacy-after-hang 30 -- list
  check_eq "修正前・無通信: 偽のサーバーを止めると GUI が戻る" "0/0" "${HUNG}/${RC}"
  start_api
  check_real_app "修正前・無通信"

  local u
  u="$(perf_hold_ms Update)"
  echo "    perf.log: dispatch:Update の専有の最大 ${u}ms"
  grep -h "メインスレッド専有: dispatch:Update" "$TAKO_DATA_DIR/perf.log" 2>/dev/null | sed 's/^/      /' | head -8
  if [ "$u" -ge 1500 ]; then pass "A/B: perf.log に dispatch:Update の専有（${u}ms）"; else fail "A/B: dispatch:Update の専有が出ない（${u}ms）"; fi
  stop_app
}

want gui && phase_gui
want legacy && phase_legacy

echo
echo "  tako list の待ち（秒）: apply-zip 修正後 $(cat "$TMP/out/list-gui-applyzip.sec" 2>/dev/null || echo -) / 修正前 $(cat "$TMP/out/list-legacy-applyzip.sec" 2>/dev/null || echo -)・repair 修正後 $(cat "$TMP/out/list-gui-repair.sec" 2>/dev/null || echo -) / 修正前 $(cat "$TMP/out/list-legacy-repair.sec" 2>/dev/null || echo -)"
check_real_app "終わり"
echo
echo "結果: PASS $PASS / FAIL $FAIL / 未実測 $UNMEASURED"
[ "$FAIL" -eq 0 ] || exit 1
tako_exit 0
