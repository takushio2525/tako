#!/usr/bin/env bash
# test-update-apply-gate-3036.sh — #3036: 検証プロセス（隔離 GUI）の `tako update apply` / `apply-zip` / `repair` は、
# 門の通す理由が揃わなければ本物の配布物に触らず、日英の理由と次の一手で断ることの実経路テスト
#
# 門（`update_checker::machine_gate`）が通す理由は操作ごと:
#   - zip の差し替え（apply の zip 経路・apply-zip）: 差し替え先（`TAKO_3023_APP_INSTALL_PATH`）が一時ディレクトリの中
#   - brew install --force（repair）/ brew upgrade（apply の Homebrew 経路）: GUI が PATH で引く brew の実体が一時
#     ディレクトリの中
# 段（GUI は段ごとに env を変えて起こし直す）:
#   A. 口なし・brew は一時ディレクトリの外の偽物 → apply-zip / apply / repair を CLI と MCP で投げると、3 つとも門の
#      断り（日本語）。配布物の取得（偽のサーバーの /d/）が 1 回も無く、偽の brew へ install が届かない
#   B. 境界: 口が空文字列（英語表示で起こす = 英語の断りも見る）・口が本物の /Applications/tako.app → apply-zip を断る
#   C. 境界: 偽の brew（一時ディレクトリの中）だけ揃って口が無い → apply-zip は断り、repair は通る（操作ごとの理由）
#   L. A/B（`TAKO_3036_LEGACY=1`）: repair だけ。修正前は一時ディレクトリの外の brew へも install を打つ（偽物なので無害）
# 口と偽の brew が揃ったときに通ることは `scripts/test-update-apply-offload-3023.sh`（差し替えまで進む）が確かめる。
#
# **本物の /Applications/tako.app と本物の brew には触らない**:
#   - 配る配布物は zip として読めない塊だけ（門が万一開いても展開で止まり、差し替えまで進まない）
#   - 「一時ディレクトリの外の brew」は本物の代わりに worktree の target の下へ置いた偽物（本物の brew は起こさない）
#   - A/B は repair だけ（zip の差し替えへ進む apply / apply-zip は A/B で叩かない）
#   - 本物の /Applications/tako.app の時刻・inode・ハッシュと Homebrew の Caskroom を段の前後で突き合わせる
# **本番の tako にも利用者の設定にも触らない**: data / discovery / HOME / TMPDIR は mktemp 配下。落とすのは自分で
# 起こした pid だけ。窓は常設の仮想ディスプレイ（tako-vd）へ出る。
#
# CI には登録しない（GUI が要る）。CI 側の担保は単体テスト（update_checker.rs の `issue3036_*`）と番犬
# （`crates/tako-control/tests/issue3036_verification_update_gate_watchdog.rs`）。
#
# 使い方: bash scripts/test-update-apply-gate-3036.sh
set -uo pipefail
# 判定は日本語の字面なので日本語表示へ固定する（英語の段だけ GUI へ TAKO_LANG=en を渡す）
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  CLAUDE_CODE_PLUGIN_DIRS TAKO_CLI TAKO_3018_LEGACY TAKO_3018_TIMEOUT_SECS TAKO_3018_RELEASES_URL \
  TAKO_3023_LEGACY TAKO_3023_APP_INSTALL_PATH TAKO_3023_DOWNLOAD_TIMEOUT_SECS TAKO_3036_LEGACY \
  TAKO_IPC_TIMEOUT_SECS TAKO_PERF_LOG CLAUDE_CONFIG_DIR TAKO_OFFLOAD
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PASS=0
FAIL=0
UNMEASURED=0

pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
unmeasured() { UNMEASURED=$((UNMEASURED + 1)); echo "  [未実測] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}

TMP="$(mktemp -d /tmp/tako-3036-XXXXXX)"
# 一時ディレクトリの外（本物の brew の代わりの偽物の置き場。worktree の target の下 = 利用者の環境の外）
OUTSIDE="$REPO_ROOT/target/t3036-$$"
APP_PID=""
MCP_PID=""
API_PID=""
FAKE_DIR="$TMP/fake"
REAL_APP=/Applications/tako.app

stop_api() {
  if [ -n "$API_PID" ]; then
    kill -KILL "$API_PID" >/dev/null 2>&1
    wait "$API_PID" 2>/dev/null
  fi
  API_PID=""
}
cleanup() {
  stop_api
  [ -n "$MCP_PID" ] && kill -KILL "$MCP_PID" >/dev/null 2>&1
  stop_isolated_gui "$APP_PID"
  rm -rf "${OUTSIDE:?}"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "検証プロセスの tako update の適用の門の実経路テスト"

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
caffeinate -d -u -w $$ >/dev/null 2>&1 &

# --- 本物の /Applications/tako.app と Homebrew の見張り -----------------------------------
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
# Caskroom（brew install --cask が書く台帳の置き場）の時刻と中身の一覧。本物の brew は起こさない
brew_fingerprint() {
  local room
  for room in /opt/homebrew/Caskroom /usr/local/Caskroom; do
    if [ -d "$room" ]; then
      echo "$room mtime=$(stat -f '%m' "$room") list=$(command ls -A "$room" | shasum -a 256 | cut -c1-16)"
      return
    fi
  done
  echo "no-caskroom"
}
REAL_BEFORE="$(real_app_fingerprint)"
BREW_BEFORE="$(brew_fingerprint)"
echo "  本物の ${REAL_APP}（始まり $(date '+%H:%M:%S')）: $REAL_BEFORE"
echo "  Homebrew の Caskroom（始まり）: $BREW_BEFORE"
if [ "$REAL_BEFORE" = absent ]; then
  # 本物が無いと判別が broken-brew にならず、repair が門まで進まない（apply-zip / apply の段は測れる）
  echo "  （本物の $REAL_APP が無い: repair の門の段は未実測になる）"
fi
check_real() {
  local now brew_now
  now="$(real_app_fingerprint)"
  brew_now="$(brew_fingerprint)"
  if [ "$now" = "$REAL_BEFORE" ]; then
    pass "$1: 本物の $REAL_APP は変わっていない（$(date '+%H:%M:%S')・${now}）"
  else
    fail "$1: 本物の $REAL_APP が変わった（前 ${REAL_BEFORE} / 今 ${now}）。直ちに止める"
    exit 1
  fi
  if [ "$brew_now" = "$BREW_BEFORE" ]; then
    pass "$1: Homebrew の Caskroom は変わっていない（${brew_now}）"
  else
    fail "$1: Homebrew の Caskroom が変わった（前 ${BREW_BEFORE} / 今 ${brew_now}）。直ちに止める"
    exit 1
  fi
}

# --- 偽の brew / gh（一時ディレクトリの中と外）--------------------------------------------
HOME_DIR="$TMP/home"
mkdir -p "$HOME_DIR" "$TMP/stubs" "$TMP/gh" "$OUTSIDE/stubs" "$FAKE_DIR" "$TMP/out" "$TMP/tmpdir"
cat > "$TMP/stubs/brew" <<'SH'
#!/bin/sh
# 偽の brew（#3036 の実測用）。本物の brew を一切呼ばない。判別の 2 つと install / upgrade に答える
echo "brew $* ($0)" >> "$FAKE_DIR/calls.log"
case "$1" in
  --version) echo "Homebrew 4.9.99-fake3036"; exit 0 ;;
  list) [ -e "$FAKE_DIR/cask-missing" ] && exit 1; exit 0 ;;
  install | upgrade) echo "==> 偽の brew $1（#3036）"; exit 0 ;;
esac
exit 2
SH
command cp -f "$TMP/stubs/brew" "$OUTSIDE/stubs/brew"
cat > "$TMP/gh/gh" <<'SH'
#!/bin/sh
# 偽の gh（#3036 の実測用）。トークンは偽物で、偽の GitHub API にだけ送られる
if [ "$1 $2" = "auth token" ]; then
  echo "gho_fake3036token"
  exit 0
fi
exit 2
SH
printf '#!/bin/sh\nif [ "$1" = "-l" ]; then shift; fi\nexec /bin/sh "$@"\n' > "$TMP/gh/isosh"
# 実行権は空打ちの補助が付ける（素の chmod にしない = #2222 / #2228）
fake_exec_warm "$TMP/stubs/brew" "$OUTSIDE/stubs/brew" "$TMP/gh/gh" "$TMP/gh/isosh" || exit 1
# PATH（brew の居場所だけ変える。gh と対話のシェルは一時ディレクトリの中）
PATH_INSIDE="$TMP/stubs:$TMP/gh:/usr/bin:/bin:/usr/sbin:/sbin"
PATH_OUTSIDE="$OUTSIDE/stubs:$TMP/gh:/usr/bin:/bin:/usr/sbin:/sbin"
for pair in "inside:$PATH_INSIDE:$TMP/stubs/brew" "outside:$PATH_OUTSIDE:$OUTSIDE/stubs/brew"; do
  label="${pair%%:*}"
  rest="${pair#*:}"
  want="${rest##*:}"
  path_value="${rest%:*}"
  resolved="$(env -i PATH="$path_value" /bin/sh -c "command -v brew")"
  if [ "$resolved" = "$want" ]; then
    pass "PATH（${label}）の brew は偽物（${resolved}）"
  else
    fail "PATH（${label}）の brew が偽物でない（${resolved}）"
    exit 1
  fi
done
case "$(cd "$OUTSIDE" && pwd -P)" in
  /tmp/* | /private/tmp/* | /var/folders/* | /private/var/folders/*)
    fail "一時ディレクトリの外のはずの置き場が一時ディレクトリの中（${OUTSIDE}）"
    exit 1
    ;;
esac
: > "$FAKE_DIR/cask-missing"

# --- 偽の配布物（zip として読めない塊）と偽の GitHub API ------------------------------------
/usr/bin/perl -e 'print "not a zip (#3036) " x 4000' > "$TMP/garbage.zip"
ARCH="$(uname -m)"
cat > "$TMP/api.py" <<'PY'
import http.server, json, sys
body_file, port_file, log, arch = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        host = self.headers.get("Host")
        with open(log, "a") as f:
            f.write("GET %s\n" % self.path)
        if self.path.startswith("/d/"):
            body, ctype = open(body_file, "rb").read(), "application/zip"
        else:
            def release(tag, pre):
                name = "tako-%s-macos-%s.zip" % (tag, arch)
                return {"tag_name": tag, "prerelease": pre, "html_url": "https://example.invalid/r/" + tag,
                        "body": "notes " + tag,
                        "assets": [{"name": name, "browser_download_url": "http://%s/d/%s" % (host, name), "size": 1}]}
            body = json.dumps([release("v99.0.1-test.1", True), release("v99.0.0", False)]).encode()
            ctype = "application/json"
        self.send_response(200)
        self.send_header("content-type", ctype)
        self.send_header("content-length", str(len(body)))
        self.send_header("connection", "close")
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a):
        pass
http.server.ThreadingHTTPServer.daemon_threads = True
srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
with open(port_file + ".tmp", "w") as f:
    f.write(str(srv.server_address[1]))
import os
os.rename(port_file + ".tmp", port_file)
srv.serve_forever()
PY
/usr/bin/python3 -I "$TMP/api.py" "$TMP/garbage.zip" "$TMP/api.port" "$TMP/api.log" "$ARCH" \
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
echo "  偽の GitHub API と配布物: $API_URL"

# --- 砂場の env と GUI --------------------------------------------------------------------
# 段ごとに PATH と差し替え先の口を変える（OVERRIDE が UNSET なら口を渡さない）
SANDBOX_PATH_NOW="$PATH_OUTSIDE"
OVERRIDE=UNSET
sandbox_env() {
  echo "HOME=$HOME_DIR" "SHELL=$TMP/gh/isosh" "TAKO_ISOLATED=1" "PATH=$SANDBOX_PATH_NOW" "FAKE_DIR=$FAKE_DIR" \
    "TMPDIR=$TMP/tmpdir/" "TAKO_3018_RELEASES_URL=$API_URL"
  [ "$OVERRIDE" = UNSET ] || echo "TAKO_3023_APP_INSTALL_PATH=$OVERRIDE"
}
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
  local rc=0
  # shellcheck disable=SC2046
  launch_isolated_gui "$TMP/app-${name}.log" $(sandbox_env) TAKO_PERSIST=0 TAKO_3018_TIMEOUT_SECS=5 ${@+"$@"} || rc=$?
  if [ "$rc" -ne 0 ]; then
    unmeasured "$name: GUI を立てられない（終了コード ${rc}。tako-vd が無い / 蓋が閉じている）: 未実測"
    return 1
  fi
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$TMP/app-${name}.log" || return 1
}
stop_app() {
  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

# 砂場の env で GUI の CLI を起こす（上限 60 秒）。stdout は <名前>.out・stderr は <名前>.err
cli() {
  local name="$1"
  shift
  # shellcheck disable=SC2046
  env $(sandbox_env) TAKO_SOCKET="$(gui_socket)" TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token")" \
    /usr/bin/perl -e 'alarm 60; exec @ARGV' "$TAKO_BIN" "$@" < /dev/null > "$TMP/out/$name.out" 2> "$TMP/out/$name.err"
  echo $?
}
# MCP の tools/call（`tako_update`）。1 行目が ok / isError、2 行目からが本文
mcp() {
  local name="$1" args="$2"
  printf '%s\n' \
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3036","version":"0"}}}' \
    "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"tako_update\",\"arguments\":$args}}" \
    > "$TMP/mcp-$name.jsonl"
  # shellcheck disable=SC2046
  env $(sandbox_env) TAKO_SOCKET="$(gui_socket)" TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token")" \
    /usr/bin/perl -e 'alarm 60; exec @ARGV' "$TAKO_BIN" mcp serve < "$TMP/mcp-$name.jsonl" \
    > "$TMP/out/$name-raw.out" 2> "$TMP/out/$name.err"
  perl -MJSON::PP -ne '
    my $m = eval { JSON::PP->new->utf8->decode($_) } or next;
    next unless defined $m->{id} && $m->{id} == 2;
    binmode STDOUT, ":utf8";
    print(($m->{result}{isError} ? "isError\n" : "ok\n"));
    for my $c (@{ $m->{result}{content} || [] }) { print $c->{text}, "\n" if $c->{type} eq "text" }
    last;' "$TMP/out/$name-raw.out" > "$TMP/out/$name.out"
}

# 配布物の取得（/d/）と偽の brew の install / upgrade の回数（段の頭で数え直す）
reset_counts() {
  : > "$TMP/api.log"
  : > "$FAKE_DIR/calls.log"
}
downloads() { grep -c '^GET /d/' "$TMP/api.log" 2>/dev/null || true; }
brew_writes() { grep -cE '^brew (install|upgrade) ' "$FAKE_DIR/calls.log" 2>/dev/null || true; }
brew_writes_from() { grep -E '^brew (install|upgrade) ' "$FAKE_DIR/calls.log" 2>/dev/null | grep -c "($1)" || true; }

# CLI の断りが期待の字面を全部含む（rc は非 0）
expect_refusal() {
  local label="$1" name="$2" rc="$3"
  shift 3
  local text want missing=""
  text="$(cat "$TMP/out/$name.err")"
  echo "    $label: rc=$rc / $text"
  for want in "$@"; do
    case "$text" in *"$want"*) ;; *) missing="$missing [$want]" ;; esac
  done
  if [ "$rc" != 0 ] && [ -z "$missing" ]; then
    pass "$label: 門の断り（理由と次の一手つき）"
  else
    fail "$label: 門の断りでない（rc=${rc}・足りない字面:${missing}）"
  fi
}
# MCP の断りが CLI と同じ文（isError。CLI の stderr は前置きを付けることがあるので、MCP の本文を含むかで見る）
expect_mcp_same() {
  local label="$1" name="$2" cli_name="$3" head body
  head="$(head -1 "$TMP/out/$name.out")"
  body="$(tail -n +2 "$TMP/out/$name.out")"
  if [ "$head" = isError ] && [ -n "$body" ] && case "$(cat "$TMP/out/$cli_name.err")" in *"$body"*) true ;; *) false ;; esac; then
    pass "$label: MCP（tako_update）も同じ断り（isError）"
  else
    fail "$label: MCP の断りが CLI と違う（${head}）: $body"
  fi
}

JA_BUNDLE=("検証用の起動" "一時ディレクトリの外の差し替え先" "TAKO_3023_APP_INSTALL_PATH" "もう一度実行してください")
JA_BREW=("検証用の起動" "本物の Homebrew へ" "brew install --cask takushio2525/tako/tako --force" "偽の brew を PATH の先頭")

# --- A: 口なし・brew は一時ディレクトリの外 -----------------------------------------------
phase_a() {
  echo "== A: 差し替え先の口なし・brew は一時ディレクトリの外（本物の代わりの偽物）"
  SANDBOX_PATH_NOW="$PATH_OUTSIDE"
  OVERRIDE=UNSET
  start_app a || return
  reset_counts
  local rc
  rc="$(cli a-applyzip update apply-zip)"
  expect_refusal "A: apply-zip（CLI）" a-applyzip "$rc" ${JA_BUNDLE[@]+"${JA_BUNDLE[@]}"} "（/Applications/tako.app）"
  rc="$(cli a-apply update apply)"
  expect_refusal "A: apply（CLI）" a-apply "$rc" ${JA_BUNDLE[@]+"${JA_BUNDLE[@]}"} "（/Applications/tako.app）"
  if [ "$REAL_BEFORE" = absent ]; then
    unmeasured "A: repair（本物の $REAL_APP が無いので broken-brew にならない）"
  else
    rc="$(cli a-repair update repair)"
    expect_refusal "A: repair（CLI）" a-repair "$rc" ${JA_BREW[@]+"${JA_BREW[@]}"} "一時ディレクトリの外"
  fi
  mcp a-mcp-applyzip '{"action":"apply-zip"}'
  expect_mcp_same "A: apply-zip" a-mcp-applyzip a-applyzip
  mcp a-mcp-apply '{"action":"apply"}'
  expect_mcp_same "A: apply" a-mcp-apply a-apply
  if [ "$REAL_BEFORE" != absent ]; then
    mcp a-mcp-repair '{"action":"repair"}'
    expect_mcp_same "A: repair" a-mcp-repair a-repair
  fi
  check_eq "A: 配布物の取得（/d/）が 1 回も無い（門は取得の前）" 0 "$(downloads)"
  check_eq "A: 偽の brew へ install / upgrade が届かない" 0 "$(brew_writes)"
  echo "    確認の GitHub API: $(grep -c 'GET /repos' "$TMP/api.log" || true) 回・偽の brew への問い合わせ: $(wc -l < "$FAKE_DIR/calls.log" | tr -d ' ') 回（判別の --version / list だけ）"
  check_real "A"
  stop_app
}

# --- B: 境界（口が空文字列 = 英語表示・口が本物を指す）------------------------------------
phase_b() {
  echo "== B1: 差し替え先の口が空文字列（英語表示）・brew は一時ディレクトリの外"
  SANDBOX_PATH_NOW="$PATH_OUTSIDE"
  OVERRIDE=""
  start_app b1 TAKO_LANG=en || return
  reset_counts
  local rc
  rc="$(cli b1-applyzip update apply-zip)"
  expect_refusal "B1: apply-zip（英語）" b1-applyzip "$rc" "verification launch" \
    "outside a temporary directory (/Applications/tako.app)" "TAKO_3023_APP_INSTALL_PATH" "run it again"
  if [ "$REAL_BEFORE" != absent ]; then
    rc="$(cli b1-repair update repair)"
    expect_refusal "B1: repair（英語）" b1-repair "$rc" "verification launch" \
      "brew install --cask takushio2525/tako/tako --force" "is outside a temporary directory" "front of PATH"
  fi
  check_eq "B1: 取得も brew の install も無い" "0/0" "$(downloads)/$(brew_writes)"
  check_real "B1"
  stop_app

  echo "== B2: 差し替え先の口が本物の /Applications/tako.app を指す"
  OVERRIDE="$REAL_APP"
  start_app b2 || return
  reset_counts
  rc="$(cli b2-applyzip update apply-zip)"
  expect_refusal "B2: apply-zip（口が本物）" b2-applyzip "$rc" ${JA_BUNDLE[@]+"${JA_BUNDLE[@]}"} "（/Applications/tako.app）"
  rc="$(cli b2-apply update apply)"
  expect_refusal "B2: apply（口が本物）" b2-apply "$rc" ${JA_BUNDLE[@]+"${JA_BUNDLE[@]}"}
  check_eq "B2: 取得が 1 回も無い" 0 "$(downloads)"
  check_real "B2"
  stop_app
}

# --- C: 境界（偽の brew だけ揃って口が無い）-----------------------------------------------
phase_c() {
  echo "== C: brew は一時ディレクトリの中の偽物・差し替え先の口なし"
  SANDBOX_PATH_NOW="$PATH_INSIDE"
  OVERRIDE=UNSET
  start_app c || return
  reset_counts
  local rc
  rc="$(cli c-applyzip update apply-zip)"
  expect_refusal "C: apply-zip（brew だけ揃っても口が無い）" c-applyzip "$rc" ${JA_BUNDLE[@]+"${JA_BUNDLE[@]}"}
  check_eq "C: 取得が 1 回も無い" 0 "$(downloads)"
  if [ "$REAL_BEFORE" = absent ]; then
    unmeasured "C: repair（本物の $REAL_APP が無いので broken-brew にならない）"
  else
    rc="$(cli c-repair update repair)"
    echo "    C: repair: rc=$rc / $(cat "$TMP/out/c-repair.out")"
    check_eq "C: repair は通る（偽の brew が一時ディレクトリの中 = brew の操作の理由が揃う）" "0" "$rc"
    check_eq "C: 偽の brew（一時ディレクトリの中）へ install が 1 回届いた" 1 "$(brew_writes_from "$TMP/stubs/brew")"
  fi
  check_real "C"
  stop_app
}

# --- L: A/B（修正前 = 門なし）。repair だけ ----------------------------------------------
phase_legacy() {
  echo "== L: A/B（TAKO_3036_LEGACY=1）・brew は一時ディレクトリの外の偽物・口なし（repair だけ）"
  if [ "$REAL_BEFORE" = absent ]; then
    unmeasured "L: repair（本物の $REAL_APP が無いので broken-brew にならない）"
    return
  fi
  SANDBOX_PATH_NOW="$PATH_OUTSIDE"
  OVERRIDE=UNSET
  start_app legacy TAKO_3036_LEGACY=1 || return
  reset_counts
  local rc
  rc="$(cli l-repair update repair)"
  echo "    L: repair: rc=$rc / $(cat "$TMP/out/l-repair.out" "$TMP/out/l-repair.err")"
  check_eq "L: 修正前は一時ディレクトリの外の brew へも install を打つ（偽物なので無害）" \
    "0/1" "$rc/$(brew_writes_from "$OUTSIDE/stubs/brew")"
  check_real "L"
  stop_app
}

phase_a
phase_b
phase_c
phase_legacy

check_real "終わり"
echo
echo "結果: PASS $PASS / FAIL $FAIL / 未実測 $UNMEASURED"
[ "$FAIL" -eq 0 ] || exit 1
tako_exit 0
