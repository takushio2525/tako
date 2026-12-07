#!/usr/bin/env bash
# tako:run bash scripts/test-remote-recv-stall-3068.sh
#
# test-remote-recv-stall-3068.sh — remote daemon の受信の期限の実経路テスト（#3068）
#
# 本物の daemon（`tako remote start` → `tako remote serve`・偽の tailscale・ループバックの待ち受け）へ、要求を送らない
# 相手・止まった相手を作り、daemon の fd（`lsof` の ESTABLISHED の数）とスレッド（`ps -M`）が期限で戻るかを測る:
#   fixed  修正後（期限の注入 `TAKO_3068_RECV_STALL_MS`・既定 3000）:
#          1. 何も送らない接続 8 本（perl）→ その間も /api/health が答え、期限の後に fd 2 本ずつとスレッドが戻る。
#             audit.log に `http_recv_stall`（数だけ。相手の名前は載せない）
#          2. ヘッダを途中まで送って止まる相手（Node）→ 期限で畳まれる
#          3. keep-alive で 2 本目の要求を送らない相手（Node）→ 期限で畳まれる
#          4. `/ws` の購読（Node の WebSocket。PWA と同じ URL とサブプロトコル）→ 何も送らないまま期限の 3 倍待っても
#             切れず、その後ペインへ流した行が届く
#          5. 本文を止めた添付（Node。PWA と同じ `file` → `pane`・Content-Length つき）→ 408 と理由。audit.log に
#             `http_recv_stall`（phase body。パス・トークンは載せない）。置き場は作らない
#          6. ふつうの添付（curl -F）・Content-Length の無い添付（chunked）→ 保存される
#   ab     同じバイナリの `TAKO_3068_LEGACY=1`（修正前の形）: 1 の接続は期限の後も fd とスレッドを持ち続け、2 は畳まれず、
#          5 は期限の 3 倍待っても答えない
#   full   fd 表を埋める（`ulimit -S -n 64` の下で起こし、`TAKO_2359_LEGACY=1` で soft の引き上げを止める）:
#          何も送らない接続 40 本で daemon の fd 表を埋める → 修正後は見張りが畳んで /api/health が答える・
#          A/B は答えない
#
# daemon がペイン ID を器のセッションへ解く先（tako-app の IPC の `list`）は**偽の app**（perl の Unix ソケット）が
# 答える = GUI を立てない（仮想ディスプレイが要らない）。
#
# **本番の tako / tailscale / remote には触らない**: tailscale の呼び出しは偽物へ、HOME / state / data / discovery /
# tmux は mktemp 配下と専用ソケット。落とすのは自分で起こした pid とソケットだけ（pkill / killall は使わない）。
# 負荷は作らない（接続は多くて 40 本。fd 表は soft を下げて埋める）。
#
# 使い方: bash scripts/test-remote-recv-stall-3068.sh   （ONLY=fixed|ab|full で 1 段だけ・KEEP=1 で一時 dir を残す）
#         TAKO_BIN=<ビルド済みの tako> bash scripts/test-remote-recv-stall-3068.sh   （ビルドを飛ばす）
#         BEFORE=1 TAKO_BIN=<修正前の tako> bash scripts/test-remote-recv-stall-3068.sh   （修正前のバイナリで ab の期待）
# **CI には登録しない**（実 daemon・Node・tmux・lsof が要る）。CI 側の担保は単体 `remote::recv_stall_tests`
# （本番と同じ組み立ての daemon）と番犬 `issue3068_daemon_recv_stall_watchdog`。
set -uo pipefail

# 本番 GUI を指す env を最初に落とす（#1449 / #1450 / #1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL TAKO_CLI \
  TAKO_ORCHESTRATOR_DIR TAKO_DISCOVERY_DIR TMUX TAKO_3068_LEGACY TAKO_3068_RECV_STALL_MS \
  TAKO_3060_LEGACY TAKO_2359_LEGACY TAKO_3056_LEGACY TAKO_3047_LEGACY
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
check_eq() { if [ "$2" = "$3" ]; then pass "$1 → '${3}'"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi; }
want() { [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]; }

for bin in jq perl curl node tmux lsof; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 3; }
done

# 修正後の回の期限（ミリ秒）
STALL_MS="${TAKO_3068_STALL_MS_FOR_TEST:-3000}"
STALL_S=$(((STALL_MS + 999) / 1000))
# 「畳まれない / 答えない」を見る窓（期限の 3 倍）
QUIET_S=$((STALL_S * 3))

# --- 対象バイナリ（HOME を差し替える前にビルドする = ツールチェーンを本物の HOME で引く） ------------
if [ -n "${TAKO_BIN:-}" ]; then
  BUILD=""
else
  BUILD=1
fi
TAKO_BIN="${TAKO_BIN:-$REPO_ROOT/target/debug/tako}"
if [ -z "$BEFORE" ] && [ -n "$BUILD" ]; then
  echo "tako CLI をビルドします（${TAKO_BIN}）…"
  (cd "$REPO_ROOT" && run_heavy cargo build -p tako-cli --quiet) || { echo "ビルドできない"; exit 1; }
fi
[ -x "$TAKO_BIN" ] || { echo "tako CLI が見つからない: $TAKO_BIN"; exit 1; }

# `/tmp` 直下に短く取る（daemon の待ち受けと偽の app のソケットが sun_path の上限に当たらない。#1441）
TMP="$(mktemp -d /tmp/tk3068-XXXXXX)"
TMP="$(cd "$TMP" && pwd -P)"
TMUX_SOCKET="tk3068-$$"
APP_PID=""
HOLD_PID=""

stop_hold() {
  if [ -n "$HOLD_PID" ]; then
    kill "$HOLD_PID" 2>/dev/null || true
    wait "$HOLD_PID" 2>/dev/null || true
  fi
  HOLD_PID=""
}
stop_daemon() {
  if [ -n "${TAKO_REMOTE_STATE_DIR:-}" ] && [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.pid" ]; then
    "$TAKO_BIN" remote stop >/dev/null 2>&1 || true
  fi
}
cleanup() {
  stop_hold
  stop_daemon
  if [ -n "$APP_PID" ]; then
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
  fi
  tmux -L "$TMUX_SOCKET" kill-server >/dev/null 2>&1 || true
  rm -f "${TMUX_TMPDIR:-/tmp}/tmux-$(id -u)/${TMUX_SOCKET:?}"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# --- 偽の tailscale -------------------------------------------------------------------------
FAKE_TS="$TMP/fake-tailscale"
echo '{}' > "$TMP/serve.json"
cat > "$FAKE_TS" <<'FAKE'
#!/usr/bin/env bash
set -u
STATE="$(dirname "$0")"
while [ $# -gt 0 ]; do
  case "$1" in
    --socket) shift 2 ;;
    *) break ;;
  esac
done
NODE="fake-3068.tailfake.ts.net"
case "${1:-}" in
  --version) echo "1.0.0-fake"; exit 0 ;;
  status)
    printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE"
    exit 0 ;;
  whois)
    printf '{"Node":{"StableID":"nFAKE3068","Name":"iphone.tailfake.ts.net.","Hostinfo":{"Hostname":"iPhone"}},"UserProfile":{"LoginName":"tester@example.com"}}\n'
    exit 0 ;;
  serve)
    shift
    case "${1:-}" in
      status) cat "$STATE/serve.json"; exit 0 ;;
      --bg)
        printf '{"TCP":{"443":{"HTTPS":true}},"Web":{"%s:443":{"Handlers":{"/":{"Proxy":"%s"}}}}}\n' "$NODE" "${3:-}" > "$STATE/serve.json"
        exit 0 ;;
      --https=443) echo '{}' > "$STATE/serve.json"; exit 0 ;;
      *) exit 1 ;;
    esac ;;
  *) exit 1 ;;
esac
FAKE
fake_exec_warm "$FAKE_TS"

# --- 隔離した環境 ---------------------------------------------------------------------------
export HOME="$TMP/home"
WORK="$TMP/work"
mkdir -p "$HOME" "$WORK"
export TAKO_ISOLATED=1
export TAKO_DATA_DIR="$TMP/data"
export TAKO_DISCOVERY_DIR="$TMP/disc"
export TAKO_ORCHESTRATOR_DIR="$TMP/orch"
export TAKO_TMUX_SOCKET="$TMUX_SOCKET"
export TAKO_AUTORENAME=0
export TAKO_TAILSCALE_BIN="$FAKE_TS"
# #841: ループバック TCP では接続元プロセスを検証する。serve の代わりに繋ぐのは curl（HTTP）と node（生の TCP・WebSocket）
export TAKO_REMOTE_TRUSTED_PEER_NAMES="curl,node"
# #1452: 承認は「呼び出し元が tako-app か」も見る。この隔離環境では curl を GUI 側として名乗る
export TAKO_REMOTE_TRUSTED_ADMIN_NAMES="curl"
mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR"
for d in "$HOME" "$WORK" "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR"; do
  case "$d" in "$TMP"/*) : ;; *) echo "隔離されていない: $d"; exit 1 ;; esac
done
printf '{"language":"ja"}' > "$TAKO_DATA_DIR/settings.json"
tk() { "$TAKO_BIN" "$@"; }
if tk list >/dev/null 2>&1; then
  echo "CLI が GUI へ繋がる（発見の置き場が隔離されていない。#2527）。中止する"; exit 1
fi

# --- 隔離した tmux（ペイン = /bin/sh。利用者の設定・シェルの rc を読ませない） ------------------------
env SHELL=/bin/sh tmux -L "$TMUX_SOCKET" -f /dev/null new-session -d -x 80 -y 24 -s s3068 "env -u ENV PS1='\$ ' /bin/sh" \
  || { echo "器のセッションを作れない"; exit 1; }

# --- 偽の app（IPC の `list` だけに答える。ペイン 21 = 器のセッション s3068・作業ディレクトリ $WORK） -------
APP_SOCK="$TMP/app.sock"
APP_TOKEN="fake-app-token-3068"
cat > "$TMP/fake-app.pl" <<'PERL'
use strict;
use warnings;
use IO::Socket::UNIX;
use Socket qw(SOCK_STREAM);
my ($sock, $token, $work) = @ARGV;
unlink $sock;
my $srv = IO::Socket::UNIX->new(Type => SOCK_STREAM, Local => $sock, Listen => 16)
  or die "listen: $!";
my $list = sprintf '{"tabs":[{"id":1,"title":"t","active":true,"panes":[{"id":21,"title":"p21","cwd":"%s","focused":true,"agent":null,"tmux_session":"s3068"}]}]}', $work;
$SIG{TERM} = sub { exit 0 };
while (my $c = $srv->accept) {
  my $line = <$c>;
  if (defined $line) {
    my ($id) = $line =~ /"id"\s*:\s*(\d+)/;
    $id = 1 unless defined $id;
    if (index($line, qq("token":"$token")) < 0) {
      print $c qq({"jsonrpc":"2.0","id":$id,"error":{"code":-32001,"message":"unauthorized"}}\n);
    } elsif ($line =~ /"method"\s*:\s*"list"/) {
      print $c qq({"jsonrpc":"2.0","id":$id,"result":$list}\n);
    } else {
      print $c qq({"jsonrpc":"2.0","id":$id,"error":{"code":-32601,"message":"fake app: not supported"}}\n);
    }
  }
  close $c;
}
PERL
perl "$TMP/fake-app.pl" "$APP_SOCK" "$APP_TOKEN" "$WORK" > "$TMP/fake-app.log" 2>&1 &
APP_PID=$!
for _ in $(seq 1 50); do
  [ -S "$APP_SOCK" ] && break
  sleep 0.1
done
[ -S "$APP_SOCK" ] || { echo "偽の app が待ち受けない"; cat "$TMP/fake-app.log"; exit 1; }
printf '{"version":1,"pid":%d,"socket":"%s","token":"%s","mcp_url":null}' \
  "$APP_PID" "$APP_SOCK" "$APP_TOKEN" > "$TAKO_DISCOVERY_DIR/control.json"

# --- Node の相手（生の TCP と WebSocket） ------------------------------------------------------
cat > "$TMP/peer.mjs" <<'NODE'
// op: partialhead / keepalive / slowbody / ws。結果を JSON で書き出す
import net from 'node:net';
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';

const [op, port, host, out, capMs, extra] = process.argv.slice(2);
const cap = Number(capMs);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const t0 = Date.now();
const result = { op };
const auth = `X-Forwarded-For: 100.64.0.7\r\nX-Forwarded-Host: ${host}\r\n`;

// 繋いで書き、相手が閉じるか上限まで読む（届いたもの・閉じたか・閉じた時刻）
function run(writes) {
  return new Promise((resolve) => {
    const s = net.connect({ host: '127.0.0.1', port: Number(port) });
    const st = { data: Buffer.alloc(0), closed: false, closedAt: 0, firstDataAt: 0 };
    s.on('connect', () => { for (const w of writes) s.write(w); });
    s.on('data', (d) => {
      if (!st.firstDataAt) st.firstDataAt = Date.now();
      st.data = Buffer.concat([st.data, d]);
    });
    const done = () => { if (!st.closed) { st.closed = true; st.closedAt = Date.now(); } };
    s.on('end', done);
    s.on('close', done);
    s.on('error', done);
    const timer = setTimeout(() => { s.destroy(); resolve({ ...st, capped: !st.closed }); }, cap);
    s.on('close', () => { clearTimeout(timer); resolve({ ...st, capped: false }); });
  });
}
function status(buf) {
  const m = /^HTTP\/1\.1 (\d{3})/.exec(buf.toString('latin1'));
  return m ? Number(m[1]) : 0;
}
function errorOf(buf) {
  const text = buf.toString('utf8');
  const body = text.split('\r\n\r\n').slice(1).join('\r\n\r\n');
  try { return JSON.parse(body).error ?? null; } catch { return null; }
}

try {
  if (op === 'partialhead') {
    // ヘッダを途中まで送って止まる
    const r = await run([`GET /api/health HTTP/1.1\r\nHost: localhost\r\n${auth}`]);
    result.closed = !r.capped;
    result.close_ms = r.closed ? r.closedAt - t0 : null;
  } else if (op === 'keepalive') {
    // 1 本目の要求を送って応答を読み、2 本目を送らない
    const r = await run([`GET /api/health HTTP/1.1\r\nHost: localhost\r\n${auth}\r\n`]);
    result.status = status(r.data);
    result.closed = !r.capped;
    result.close_after_response_ms = r.closed && r.firstDataAt ? r.closedAt - r.firstDataAt : null;
  } else if (op === 'slowbody') {
    // PWA と同じ形の添付（file → pane・Content-Length つき）の本文を途中で止める
    const boundary = '----tako3068peer';
    const data = Buffer.alloc(64 * 1024, 7);
    const body = Buffer.concat([
      Buffer.from(`--${boundary}\r\nContent-Disposition: form-data; name="file"; filename="photo.jpg"\r\nContent-Type: image/jpeg\r\n\r\n`),
      data,
      Buffer.from(`\r\n--${boundary}\r\nContent-Disposition: form-data; name="pane"\r\n\r\n21\r\n--${boundary}--\r\n`),
    ]);
    const head = `POST /api/upload HTTP/1.1\r\nHost: localhost\r\n${auth}Content-Type: multipart/form-data; boundary=${boundary}\r\nContent-Length: ${body.length}\r\n\r\n`;
    const r = await run([head, body.subarray(0, 4096)]);
    result.status = status(r.data);
    result.error = errorOf(r.data);
    result.answered = r.data.length > 0;
    result.answer_ms = r.firstDataAt ? r.firstDataAt - t0 : null;
  } else if (op === 'ws') {
    // PWA と同じ /ws の購読。何も送らないまま idle ミリ秒待ち、その後ペインへ流した行が届くか
    const [sock, session, idleMs] = extra.split(',');
    const ws = new WebSocket(`ws://127.0.0.1:${port}/ws?pane=21&client=tab3068`, {
      protocols: ['tako-remote'],
      headers: { 'X-Forwarded-For': '100.64.0.7', 'X-Forwarded-Host': host },
    });
    const st = { inits: 0, text: '', closed: false };
    ws.onmessage = (ev) => {
      const m = JSON.parse(String(ev.data));
      if (m.type === 'init') st.inits += 1;
      if (m.type === 'init' || m.type === 'update') st.text += JSON.stringify(m);
    };
    ws.onclose = () => { st.closed = true; };
    ws.onerror = () => {};
    const until = async (pred, ms) => { const end = Date.now() + ms; while (Date.now() < end) { if (pred()) return true; await sleep(50); } return false; };
    result.init = await until(() => st.inits >= 1, 10000);
    await sleep(Number(idleMs));
    result.closed_during_idle = st.closed;
    execFileSync('tmux', ['-L', sock, 'send-keys', '-t', `=${session}:`, 'echo L3068-after-idle', 'Enter']);
    result.got_line_after_idle = await until(() => st.text.includes('L3068-after-idle'), 10000);
    result.closed_at_end = st.closed;
    ws.close();
  }
} catch (e) {
  result.exception = String(e && e.message ? e.message : e);
}
fs.writeFileSync(out, JSON.stringify(result));
process.exit(0);
NODE

# --- daemon -------------------------------------------------------------------------------
PORT=""
DPID=""
HOST_HDR="fake-3068.tailfake.ts.net"
api_get() {
  curl -s -o "$TMP/body" -w '%{http_code}' --max-time "${2:-10}" "http://127.0.0.1:$PORT$1" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR"
}
# 「HTTP の状態 所要秒」（上限で打ち切ったら状態は 000）
health() {
  curl -s -o /dev/null -w '%{http_code} %{time_total}' --max-time "$1" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" "http://127.0.0.1:$PORT/api/health"
}
# 回ごとに state を分ける（audit.log を回ごとに読む）。$1 = 回の名前・$2 = fd の soft（空 = そのまま）・$3… = env
start_daemon() {
  local r="$1" nofile="$2"
  shift 2
  export TAKO_REMOTE_STATE_DIR="$TMP/remote-$r"
  mkdir -p "$TAKO_REMOTE_STATE_DIR"
  if [ -n "$nofile" ]; then
    if ! ( ulimit -S -n "$nofile" && env ${@+"$@"} "$TAKO_BIN" remote start ) > "$TMP/daemon-$r.log" 2>&1; then
      echo "daemon を起動できない"; cat "$TMP/daemon-$r.log"; return 1
    fi
  elif ! env ${@+"$@"} "$TAKO_BIN" remote start > "$TMP/daemon-$r.log" 2>&1; then
    echo "daemon を起動できない"; cat "$TMP/daemon-$r.log"; return 1
  fi
  for _ in $(seq 1 200); do
    [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.port" ] && break
    sleep 0.1
  done
  PORT="$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.port" 2>/dev/null || true)"
  [ -n "$PORT" ] || { echo "daemon の port が読めない"; return 1; }
  DPID="$(head -1 "$TAKO_REMOTE_STATE_DIR/tako-remote.pid" 2>/dev/null || true)"
  for _ in $(seq 1 100); do
    [ "$(api_get /api/health)" = "200" ] && break
    sleep 0.1
  done
  curl -s -o /dev/null -X POST "http://127.0.0.1:$PORT/api/pair" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" \
    -H 'Content-Type: application/json' -d '{"name":"iPhone","role":"interact"}'
  curl -s -o /dev/null -X POST "http://127.0.0.1:$PORT/api/admin/pair/approve" \
    -H "X-Tako-Admin: $(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.token")" -H 'Content-Type: application/json' \
    -d '{"device_id":"nFAKE3068","role":"interact"}'
  # ペイン一覧（v2）を先に読む（daemon がペイン → 器のセッション・作業ディレクトリを覚えるのはこの往復）
  local code="" n=0
  for _ in $(seq 1 150); do
    code="$(api_get /api/v2/panes)"
    n="$(jq -r '[.panes[] | select(.id == 21)] | length' "$TMP/body" 2>/dev/null || echo 0)"
    [ "$code" = "200" ] && [ "$n" -ge 1 ] && break
    sleep 0.1
  done
  [ "$code" = "200" ] && [ "$n" -ge 1 ] || { echo "偽の app のペインが一覧に載らない（${code}・${n} 件）: $(cat "$TMP/body")"; return 1; }
  echo "  daemon（${r}）: pid ${DPID}・port ${PORT}${nofile:+・soft ${nofile}}"
}

# daemon が持つ、待ち受けのポートの ESTABLISHED のソケットの fd の数（tiny_http は 1 接続に 2 本）
est_fds() {
  local n
  n="$(lsof -nP -a -p "$DPID" -iTCP:"$PORT" -sTCP:ESTABLISHED 2>/dev/null | tail -n +2 | wc -l)"
  echo $((n + 0))
}
# daemon のスレッドの数
threads() {
  local n
  n="$(ps -M -p "$DPID" 2>/dev/null | tail -n +2 | wc -l)"
  echo $((n + 0))
}
# 上限（秒）のうちに「$1 の出力 $2 $3」になるのを待つ（$2 = -eq / -le / -ge）
wait_value() {
  local fn="$1" op="$2" want="$3" cap="$4" v
  for _ in $(seq 1 $((cap * 5))); do
    v="$("$fn")"
    [ "$v" "$op" "$want" ] && return 0
    sleep 0.2
  done
  return 1
}

# 何も送らない接続を張ったまま保持する（$1 = 本数）。perl 自身の soft は広げる
hold_silent() {
  local n="$1"
  (
    ulimit -S -n 4096
    exec perl -MIO::Socket::INET -e '
      my ($port, $n) = @ARGV;
      my @s;
      for (1 .. $n) {
        my $c = IO::Socket::INET->new(PeerAddr => "127.0.0.1", PeerPort => $port, Timeout => 2);
        push @s, $c if $c;
        select(undef, undef, undef, 0.01);
      }
      sleep 600;
    ' "$PORT" "$n"
  ) &
  HOLD_PID=$!
}

audit_lines() { grep "\"$1\"" "$TAKO_REMOTE_STATE_DIR/audit.log" 2>/dev/null || true; }
# http_recv_stall（phase head）の first_head の合計
reaped_first_head() {
  audit_lines http_recv_stall | perl -ne '$s += $1 if /"first_head":(\d+)/; END { print $s + 0 }'
}

peer() {
  local op="$1" cap_ms="$2" extra="${3:-}" out="$TMP/peer-$1-$$.json"
  rm -f "${out:?}"
  node "$TMP/peer.mjs" "$op" "$PORT" "$HOST_HDR" "$out" "$cap_ms" "$extra" >/dev/null 2>&1
  cat "$out" 2>/dev/null || echo '{}'
}

# --- 1〜3・5: 何も送らない接続・止まった相手（fixed / ab の両方で使う）------------------------------
silent_round() {
  local label="$1" expect="$2" base_fds base_threads during_fds during_threads code
  base_fds="$(est_fds)"
  base_threads="$(threads)"
  hold_silent 8
  wait_value est_fds -ge 16 10 || true
  during_fds="$(est_fds)"
  during_threads="$(threads)"
  echo "  ${label}: 何も送らない接続 8 本 → daemon の ESTABLISHED の fd ${base_fds} → ${during_fds}・スレッド ${base_threads} → ${during_threads}"
  check_eq "${label}: 何も送らない接続 8 本を受け入れて fd を 16 本（1 接続 2 本）持つ" "16" "$during_fds"
  code="$(health 10)"
  check_eq "${label}: 何も送らない接続の最中も /api/health が答える" "200" "${code%% *}"
  if [ "$expect" = new ]; then
    if wait_value est_fds -eq 0 $((STALL_S + 10)); then
      pass "${label}: 期限（${STALL_MS}ms）の後に畳まれ、ESTABLISHED の fd が 0 本へ戻る"
    else
      fail "${label}: 期限の後も fd が戻らない（$(est_fds) 本）"
    fi
    if wait_value threads -le "$base_threads" 15; then
      pass "${label}: スレッドが ${during_threads} → $(threads) 本へ戻る（tiny_http の接続ごとのスレッドが抜けた）"
    else
      fail "${label}: スレッドが戻らない（${base_threads} → $(threads) 本）"
    fi
    local reaped line
    reaped="$(reaped_first_head)"
    if [ "$reaped" -ge 8 ]; then pass "${label}: audit.log の http_recv_stall の first_head の合計 ${reaped}"; else fail "${label}: audit.log の http_recv_stall の first_head の合計 ${reaped}（8 以上のはず）"; fi
    line="$(audit_lines http_recv_stall | head -1)"
    echo "    audit: ${line}"
    case "$line" in
      *127.0.0.1*) fail "${label}: audit.log に相手の名前（127.0.0.1:…）が載っている" ;;
      *) pass "${label}: audit.log の行は数だけ（相手の名前を載せない）" ;;
    esac
  else
    sleep $((STALL_S + 3))
    check_eq "${label}: 期限の後も fd を持ち続ける（修正前の形）" "16" "$(est_fds)"
    echo "    スレッド: ${base_threads} → ${during_threads} → $(threads)"
    check_eq "${label}: audit.log に http_recv_stall が無い" "0" "$(audit_lines http_recv_stall | wc -l | tr -d ' ')"
  fi
  stop_hold
  wait_value est_fds -eq 0 10 || true
}

stuck_peers_round() {
  local label="$1" expect="$2" r
  r="$(peer partialhead $(((QUIET_S + 2) * 1000)))"
  echo "    ヘッダの途中で止まる相手: $r"
  if [ "$expect" = new ]; then
    check_eq "${label}: ヘッダを途中まで送って止まる相手は期限で畳まれる" "true" "$(jq -r '.closed' <<<"$r")"
  else
    check_eq "${label}: ヘッダを途中まで送って止まる相手は期限の 3 倍を過ぎても畳まれない（修正前）" "false" "$(jq -r '.closed' <<<"$r")"
  fi
  r="$(peer slowbody $(((QUIET_S + 2) * 1000)))"
  echo "    本文を止めた添付: $r"
  if [ "$expect" = new ]; then
    check_eq "${label}: 本文を止めた添付は 408" "408" "$(jq -r '.status' <<<"$r")"
    check_eq "${label}: 断りの理由" "ファイルが ${STALL_S} 秒届かなかったので受け取りをやめました（通信を確かめて送り直してください）" "$(jq -r '.error' <<<"$r")"
    local line
    line="$(audit_lines http_recv_stall | grep '"phase":"body"' | head -1)"
    echo "    audit: ${line}"
    if [ -n "$line" ] && [[ "$line" == *'"route":"/api/upload"'* ]]; then
      pass "${label}: audit.log に本文の期限切れの 1 行（route /api/upload）"
    else
      fail "${label}: audit.log に本文の期限切れの行が無い"
    fi
    case "$line" in
      *"$WORK"*|*photo.jpg*|*"$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.token")"*) fail "${label}: audit.log の行にパス・ファイル名・トークンが載っている" ;;
      *) pass "${label}: audit.log の行にパス・ファイル名・トークンを載せない" ;;
    esac
    if [ -d "$WORK/.tako-remote-uploads" ] && [ -n "$(command ls -A "$WORK/.tako-remote-uploads" 2>/dev/null | grep -v '^\.gitignore$')" ]; then
      fail "${label}: 止まった添付を保存した"
    else
      pass "${label}: 止まった添付は保存しない"
    fi
  else
    check_eq "${label}: 本文を止めた添付は期限の 3 倍を過ぎても答えない（修正前 = ワーカーが止まる）" "false" "$(jq -r '.answered' <<<"$r")"
  fi
}

uploads_round() {
  local label="$1" f code
  f="$TMP/photo-3068.bin"
  head -c 300000 /dev/urandom > "$f"
  code="$(curl -s -o "$TMP/body" -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/api/upload" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" -F "file=@$f" -F "pane=21")"
  check_eq "${label}: PWA と同じ形（file → pane・Content-Length つき）のふつうの添付は 200" "200" "$code"
  local saved
  saved="$(jq -r '.path // empty' "$TMP/body")"
  if [ -n "$saved" ] && cmp -s "$f" "$WORK/$saved"; then pass "${label}: 保存した中身が送ったものと一致（${saved}）"; else fail "${label}: 保存した中身が違う（$(cat "$TMP/body")）"; fi
  code="$(curl -s -o "$TMP/body" -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/api/upload" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" -H 'Transfer-Encoding: chunked' \
    -F "file=@$f" -F "pane=21")"
  check_eq "${label}: Content-Length の無い添付（chunked）も 200" "200" "$code"
  saved="$(jq -r '.path // empty' "$TMP/body")"
  if [ -n "$saved" ] && cmp -s "$f" "$WORK/$saved"; then pass "${label}: chunked で保存した中身も一致（${saved}）"; else fail "${label}: chunked で保存した中身が違う（$(cat "$TMP/body")）"; fi
}

if want fixed && [ -z "$BEFORE" ]; then
  echo
  echo "=== fixed: 修正後の daemon（期限 ${STALL_MS}ms の注入） ==="
  start_daemon fixed "" TAKO_3068_RECV_STALL_MS="$STALL_MS" || exit 1
  silent_round fixed new
  stuck_peers_round fixed new
  r="$(peer keepalive $(((QUIET_S + 2) * 1000)))"
  echo "    keep-alive で 2 本目を送らない相手: $r"
  check_eq "fixed: keep-alive の 1 本目は答える" "200" "$(jq -r '.status' <<<"$r")"
  check_eq "fixed: keep-alive で 2 本目の要求を送らない相手は期限で畳まれる" "true" "$(jq -r '.closed' <<<"$r")"
  r="$(peer ws $(((QUIET_S + 25) * 1000)) "$TMUX_SOCKET,s3068,$((QUIET_S * 1000))")"
  echo "    /ws の購読: $r"
  check_eq "fixed: /ws の購読に init が届く" "true" "$(jq -r '.init' <<<"$r")"
  check_eq "fixed: 何も送らない /ws の購読は期限の 3 倍待っても切れない" "false" "$(jq -r '.closed_during_idle' <<<"$r")"
  check_eq "fixed: その後ペインへ流した行が /ws に届く（配信が続く）" "true" "$(jq -r '.got_line_after_idle' <<<"$r")"
  uploads_round fixed
  stop_daemon
fi

if want ab; then
  echo
  if [ -n "$BEFORE" ]; then
    echo "=== before: 修正前のバイナリ（${TAKO_BIN}）の daemon ==="
    start_daemon before "" || exit 1
  else
    echo "=== ab: 同じバイナリの TAKO_3068_LEGACY=1 の daemon（修正前の形） ==="
    start_daemon ab "" TAKO_3068_LEGACY=1 TAKO_3068_RECV_STALL_MS="$STALL_MS" || exit 1
  fi
  silent_round ab old
  stuck_peers_round ab old
  stop_daemon
fi

# --- full: fd 表を何も送らない接続で埋める -------------------------------------------------------
full_round() {
  local label="$1" expect="$2" code
  shift 2
  start_daemon "$label" 64 TAKO_2359_LEGACY=1 TAKO_3068_RECV_STALL_MS="$STALL_MS" ${@+"$@"} || return 1
  hold_silent 40
  sleep 2
  echo "  ${label}: 何も送らない接続 40 本 → ESTABLISHED の fd $(est_fds) 本（soft 64）"
  code="$(health 3)"
  echo "    埋めた直後の /api/health: ${code}"
  # 修正後は見張りが期限で畳み、空いた fd で監督が待ち受けを張り直す。待ち行列の接続も同じく畳まれていく
  code="$(health $((STALL_S * 4 + 10)))"
  echo "    埋めたまま待った /api/health: ${code}（上限 $((STALL_S * 4 + 10)) 秒・接続は閉じない）"
  if [ "$expect" = new ]; then
    check_eq "${label}: fd 表が埋まっても見張りが畳み、/api/health が答える" "200" "${code%% *}"
    local reaped
    reaped="$(reaped_first_head)"
    if [ "$reaped" -ge 1 ]; then pass "${label}: fd 表が満杯の間も畳めて audit.log に残る（first_head の合計 ${reaped}）"; else fail "${label}: audit.log に http_recv_stall が無い"; fi
  else
    check_eq "${label}: fd 表が埋まったまま /api/health は答えない（修正前）" "000" "${code%% *}"
  fi
  stop_hold
  stop_daemon
}

if want full; then
  echo
  echo "=== full: fd 表を何も送らない接続で埋める（soft 64） ==="
  if [ -n "$BEFORE" ]; then
    full_round full-before old
  else
    full_round full-fixed new
    full_round full-ab old TAKO_3068_LEGACY=1
  fi
fi

echo
echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
