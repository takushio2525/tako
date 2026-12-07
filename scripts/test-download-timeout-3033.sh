#!/bin/bash
# test-download-timeout-3033.sh — 言語サーバの取得の上限（#3033）の実経路テスト（GUI なし・`tako lsp install`）
#
# 何を確かめるか:
#   ① 届き続ける取得（8 個を 0.4 秒おき = 約 3.2 秒）は、上限 1 秒（検証専用の上書き）でも切られずに入る
#   ② A/B（TAKO_3033_LEGACY=1）は同じ取得を応答の頭から 1 秒で切る（修正前の形 = 30 秒の上限の縮図）
#   ③ 本文の途中で黙った取得は、無通信の上限（1 秒）で理由つき（error_kind=stalled）で打ち切る
#   ④ 応答の頭を返さない取得も、同じ上限で理由つきで打ち切る
#   ⑤ 打ち切った取得は置き場に版の段も途中の段も残さない
#   ⑥（TAKO_3033_LONG=1 のときだけ）上書き無しの本番の上限で、35 秒かけて届く取得が入る / A/B は 30 秒で切る
#
# 配布元は 127.0.0.1 の偽物（`TAKO_LSP_FETCH_BASE`）。本物の配布元へは出ない。中身は npm のキャッシュに
# pyright の取得物（表のハッシュと同じ物）があり Node.js 20 以上が手元にあればそれを配り（→ installed）、
# 無ければ偽のバイト列を配る（→ 全部受け取った後のハッシュ不一致 = error_kind=digest を「切られずに受け取り
# 切った」証拠にする）。置き場は一時 dir（TAKO_DATA_DIR）、GUI へは繋がない（発見の置き場を空にする）。
# CLI のログインシェルは偽物（HOME も一時 dir）: 利用者の rc を読まず、PATH には手元の node だけを置く
# （PATH の pyright-langserver を「グローバル」と読んで取りに行かない形を避ける）。
# 落とすのは自分で起こした pid だけ。macOS の bash 3.2 で通す（#1499 / #1518）。
#
# 使い方: bash scripts/test-download-timeout-3033.sh
#   TAKO_BIN=<path>      使う tako CLI（無ければこの木を cargo build する）
#   TAKO_3033_LONG=1     ⑥ も走らせる（約 70 秒）
set -uo pipefail

unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$REPO_ROOT/scripts/lib/queue.sh" # run_heavy = 重い処理を順番待ちへ（#1994）
. "$REPO_ROOT/scripts/lib/fake-exec.sh" # fake_exec_warm = 作りたてのスタブを空打ちしてから使う（#2222）
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}

TMP="$(mktemp -d /tmp/tk3033.XXXXXX)"
SERVER_PID=""
stop_server() {
  if [ -n "$SERVER_PID" ]; then
    kill "$SERVER_PID" 2>/dev/null
    wait "$SERVER_PID" 2>/dev/null
    SERVER_PID=""
  fi
}
cleanup() {
  stop_server
  rm -rf "${TMP:?}"
}
trap cleanup EXIT

if [ -z "${TAKO_BIN:-}" ]; then
  (cd "$REPO_ROOT" && run_heavy cargo build -p tako-cli --quiet) || exit 1
  TAKO_BIN="$REPO_ROOT/target/debug/tako"
fi

json() { python3 -c "import json,sys; d=json.load(sys.stdin); print(eval(sys.argv[1]))" "$1" 2>/dev/null; }
ms_now() { python3 -c 'import time; print(int(time.time() * 1000))'; }

# --- 配る中身 -------------------------------------------------------------------------------------
ASSET="registry.npmjs.org/pyright/-/pyright-1.1.414.tgz"
INTEGRITY="FPZZb51jepDX4eP7TEYDeNFtmE3WgwkkEcJpvH3/QmUSsj0EAy3LXu+xB4T/FWDejtsXlCfFr/rbWFjwuwuXww=="
BODY="$TMP/body.bin"
CACHED="$(python3 -I - "$INTEGRITY" <<'PY'
import base64, os, sys
hexd = base64.b64decode(sys.argv[1]).hex()
path = os.path.expanduser("~/.npm/_cacache/content-v2/sha512/%s/%s/%s" % (hexd[:2], hexd[2:4], hexd[4:]))
print(path if os.path.isfile(path) else "")
PY
)"
# 偽のログインシェル: ログインの印（-l / -i / --login）を読み捨て、node だけを置いた PATH で -c の中身を走らせる
mkdir -p "$TMP/bin" "$TMP/home"
NODE="$(command -v node 2>/dev/null || true)"
NODE_MAJOR="$([ -n "$NODE" ] && "$NODE" --version 2>/dev/null | sed -n 's/^v\([0-9]*\).*/\1/p')"
[ -n "$NODE" ] && ln -s "$NODE" "$TMP/bin/node"
FAKE_SHELL="$TMP/bin/fake-login-shell"
cat >"$FAKE_SHELL" <<SH
#!/bin/sh
while [ \$# -gt 0 ]; do case "\$1" in -l|-i|--login) shift ;; *) break ;; esac; done
PATH="$TMP/bin:/usr/bin:/bin" exec /bin/sh "\$@"
SH
fake_exec_warm "$FAKE_SHELL"
if [ -n "$CACHED" ] && [ "${NODE_MAJOR:-0}" -ge 20 ]; then
  command cp -f "$CACHED" "$BODY"
  WANT_OK="installed"
  echo "配る中身: npm のキャッシュの pyright 1.1.414（表のハッシュと同じ物）・node v$NODE_MAJOR → 受け取り切れば installed"
else
  python3 -c 'import sys; open(sys.argv[1], "wb").write(bytes(i % 251 for i in range(4_200_000)))' "$BODY"
  WANT_OK="digest"
  echo "配る中身: 偽のバイト列（npm のキャッシュの pyright 1.1.414 か Node.js 20 以上が無い）→ 受け取り切れば digest"
fi

# 偽の配布元: 頭を返して本文を CHUNKS 個に分け GAP 秒おきに送る。stall = 2 個送ったら黙る・
# head-stall = 頭も返さずに黙る。送り終えた / 切られたことを LOG に 1 行ずつ書く
cat >"$TMP/fake.py" <<'PY'
import http.server, socketserver, sys, time
mode, body_path, port_file, log_path, chunks, gap = sys.argv[1:7]
body = open(body_path, "rb").read()
chunks = int(chunks)
gap = float(gap)

def note(line):
    with open(log_path, "a") as f:
        f.write(line + "\n")

class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_GET(self):
        started = time.time()
        if mode == "head-stall":
            note("head-stall")
            time.sleep(600)
            return
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Connection", "close")
        self.end_headers()
        step = (len(body) + chunks - 1) // chunks
        sent = 0
        for i in range(chunks):
            if mode == "stall" and i == 2:
                note("stall %d" % sent)
                time.sleep(600)
                return
            part = body[i * step:(i + 1) * step]
            try:
                self.wfile.write(part)
                self.wfile.flush()
            except OSError as e:
                note("cut %d %.1f %s" % (sent, time.time() - started, type(e).__name__))
                return
            sent += len(part)
            if i + 1 < chunks:
                time.sleep(gap)
        note("sent %d %.1f" % (sent, time.time() - started))

class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True

server = Server(("127.0.0.1", 0), Handler)
with open(port_file, "w") as f:
    f.write(str(server.server_address[1]))
server.serve_forever()
PY

# 偽の配布元を起こす（mode chunks gap）。BASE に向け先を残す
start_server() {
  stop_server
  rm -f "${TMP:?}/port"
  : >"$TMP/server.log"
  python3 -I "$TMP/fake.py" "$1" "$BODY" "$TMP/port" "$TMP/server.log" "$2" "$3" >/dev/null 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 100); do [ -s "$TMP/port" ] && break; sleep 0.05; done
  BASE="http://127.0.0.1:$(cat "$TMP/port")"
}

mkdir -p "$TMP/nodisc"
# 回ごとの置き場（$( … ) のサブシェルの中で振ると親へ戻らないので、呼ぶ前に親で振る）
RUN=0
DATA=""
next_data() {
  RUN=$((RUN + 1))
  DATA="$TMP/data-$RUN"
}
# GUI へ届かない状態（発見の置き場を空にする）で、$DATA へ取る。上書きの秒数は第 2 引数（空 = 本番の上限）
install_once() {
  local legacy="$1" secs="$2"
  env -u TAKO_SOCKET -u TAKO_TOKEN -u TAKO_PANE_ID TAKO_ISOLATED=1 TAKO_DATA_DIR="$DATA" \
    TAKO_DISCOVERY_DIR="$TMP/nodisc" HOME="$TMP/home" SHELL="$FAKE_SHELL" \
    TAKO_LSP_FETCH_BASE="$BASE" TAKO_LSP_AUTO_FETCH=1 \
    TAKO_3033_LEGACY="$legacy" TAKO_3033_DOWNLOAD_TIMEOUT_SECS="$secs" \
    "$TAKO_BIN" lsp install --name pyright --json 2>/dev/null
}
leftovers() {
  find "$DATA/lsp-servers" -mindepth 2 -maxdepth 2 2>/dev/null | grep -c . | tr -d ' '
}

echo
echo "== ① 届き続ける取得は上限 1 秒でも切らない =="
start_server trickle 8 0.4
T0="$(ms_now)"
next_data
out="$(install_once 0 1)"
took=$(($(ms_now) - T0))
echo "    観測: ${took} ms・配る側: $(tail -1 "$TMP/server.log")"
check_eq "受け取り切る（status / error_kind）" "$WANT_OK" \
  "$(echo "$out" | json 'd["servers"][0].get("error_kind") or d["servers"][0]["status"]')"
check_eq "上限の 3 倍近くかけて届いた（3000 ms 以上）" "True" "$([ "$took" -ge 3000 ] && echo True || echo False)"
check_eq "配る側は最後まで送った" "sent" "$(tail -1 "$TMP/server.log" | cut -d' ' -f1)"

echo
echo "== ② A/B（TAKO_3033_LEGACY=1）は同じ取得を応答の頭から 1 秒で切る =="
start_server trickle 8 0.4
T0="$(ms_now)"
next_data
out="$(install_once 1 1)"
took=$(($(ms_now) - T0))
echo "    観測: ${took} ms・理由: $(echo "$out" | json 'd["servers"][0]["reason"]')"
check_eq "修正前の形は network で切る" "('failed', 'network')" \
  "$(echo "$out" | json '(d["servers"][0]["status"], d["servers"][0]["error_kind"])')"
check_eq "理由は ureq の打ち切り（timeout）" "True" \
  "$(echo "$out" | json '"timeout" in d["servers"][0]["reason"]')"
check_eq "届き終わる前（3000 ms 未満）に切った" "True" "$([ "$took" -lt 3000 ] && echo True || echo False)"
check_eq "置き場に何も残さない" "0" "$(leftovers)"

echo
echo "== ③ 本文の途中で黙った取得は無通信の上限で理由つきで打ち切る =="
start_server stall 8 0.05
T0="$(ms_now)"
next_data
out="$(install_once 0 1)"
took=$(($(ms_now) - T0))
echo "    観測: ${took} ms・理由: $(echo "$out" | json 'd["servers"][0]["reason"]')"
echo "    次の一手: $(echo "$out" | json 'd["servers"][0]["next_step"]')"
check_eq "stalled で打ち切る" "('failed', 'stalled')" \
  "$(echo "$out" | json '(d["servers"][0]["status"], d["servers"][0]["error_kind"])')"
check_eq "理由に秒数（1 秒）が入る" "True" \
  "$(echo "$out" | json '" 1 " in d["servers"][0]["reason"]')"
check_eq "上限の近くで返る（4000 ms 未満）" "True" "$([ "$took" -lt 4000 ] && echo True || echo False)"
check_eq "置き場に何も残さない" "0" "$(leftovers)"

echo
echo "== ④ 応答の頭を返さない取得も同じ上限で打ち切る =="
start_server head-stall 8 0.05
T0="$(ms_now)"
next_data
out="$(install_once 0 1)"
took=$(($(ms_now) - T0))
echo "    観測: ${took} ms・理由: $(echo "$out" | json 'd["servers"][0]["reason"]')"
check_eq "stalled で打ち切る" "('failed', 'stalled')" \
  "$(echo "$out" | json '(d["servers"][0]["status"], d["servers"][0]["error_kind"])')"
check_eq "上限の近くで返る（4000 ms 未満）" "True" "$([ "$took" -lt 4000 ] && echo True || echo False)"
check_eq "置き場に何も残さない" "0" "$(leftovers)"

if [ "${TAKO_3033_LONG:-}" = "1" ]; then
  echo
  echo "== ⑥ 本番の上限（上書き無し）: 35 秒かけて届く取得 =="
  start_server trickle 8 5
  T0="$(ms_now)"
  next_data
  out="$(install_once 0 "")"
  took=$(($(ms_now) - T0))
  echo "    観測: ${took} ms・配る側: $(tail -1 "$TMP/server.log")"
  check_eq "新しい形は受け取り切る" "$WANT_OK" \
    "$(echo "$out" | json 'd["servers"][0].get("error_kind") or d["servers"][0]["status"]')"
  start_server trickle 8 5
  T0="$(ms_now)"
  next_data
  out="$(install_once 1 "")"
  took=$(($(ms_now) - T0))
  echo "    観測（A/B）: ${took} ms・理由: $(echo "$out" | json 'd["servers"][0]["reason"]')"
  check_eq "A/B（修正前の形）は network で切る" "('failed', 'network')" \
    "$(echo "$out" | json '(d["servers"][0]["status"], d["servers"][0]["error_kind"])')"
  check_eq "A/B は応答の頭から約 30 秒で切る（29〜34 秒）" "True" \
    "$([ "$took" -ge 29000 ] && [ "$took" -lt 34000 ] && echo True || echo False)"
fi
stop_server

echo
echo "結果: PASS $PASS / FAIL $FAIL"
[ "$FAIL" -eq 0 ]
