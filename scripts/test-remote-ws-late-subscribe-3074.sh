#!/usr/bin/env bash
# tako:run bash scripts/test-remote-ws-late-subscribe-3074.sh
#
# test-remote-ws-late-subscribe-3074.sh — remote daemon の `/ws` で、動いているペインへ後から来た購読
# （2 台目の端末・別のタブ・つなぎ直し）が最後の init（古い画面・抜けた履歴）ではなく今の画面と全履歴から
# 始まるかの実経路テスト（#3074）
#
# 本物の daemon（`tako remote start` → `tako remote serve`・偽の tailscale・ループバックの待ち受け）へ、Node の
# WebSocket で PWA と同じ `/ws?pane=<id>&client=<タブの印>`（サブプロトコル `tako-remote`）を 2 本張る:
#   1. 1 本目（client=tabA）を購読し、最初の init を受け取る
#   2. 隔離 tmux のペインへ 50 行流し、ペインが落ち着いて 1 本目が追いつくのを待つ
#   3. 2 本目（client=tabB = 別のタブ）を購読し、最初の 1 通の history / screen をペインの実物と比べる
#   4. さらに 10 行流し、両方の購読が init + 差分でペインの全履歴と画面に揃うか（重複・欠け）・1 本目に init が
#      重ねて届いていないかを見る
# daemon がペイン ID を器のセッションへ解く先（tako-app の IPC の `list`）は**偽の app**（perl の Unix ソケット）が
# 答える = GUI を立てない（仮想ディスプレイが要らない。配信の本体は daemon の中だけで走る）。
#
# 段:
#   fixed  修正後の daemon: 2 本目の最初の 1 通は init で、history に流した行（L3074-1…）が入り、screen は今の画面。
#          両方の購読がペインに揃い、1 本目の init は 1 回だけ
#   ab     同じバイナリの `TAKO_3074_LEGACY=1` の daemon: 2 本目の最初の 1 通は 1 本目の最初の init そのもの
#          （流す前）= history に流した行が無く、2 本目は最後までペインの全履歴に揃わない（= 修正前の挙動）
# `BEFORE=1` を付けると、`TAKO_BIN` に渡した修正前のバイナリ（origin/main）の daemon で fixed 段の測り方を回し、
# 修正前の挙動（ab と同じ答え）を期待する。
#
# **本番の tako / tailscale / remote には触らない**: tailscale の呼び出しは偽物へ、HOME / state / data / discovery /
# tmux は mktemp 配下と専用ソケット。落とすのは自分で起こした pid とソケットだけ（pkill / killall は使わない）。
# 負荷は作らない（ペインへ流すのは 60 行だけ）。
#
# 使い方: bash scripts/test-remote-ws-late-subscribe-3074.sh   （ONLY=fixed|ab で 1 段だけ・KEEP=1 で一時 dir を残す）
#         TAKO_BIN=<ビルド済みの tako> bash scripts/test-remote-ws-late-subscribe-3074.sh   （ビルドを飛ばす）
#         BEFORE=1 TAKO_BIN=<修正前の tako> bash scripts/test-remote-ws-late-subscribe-3074.sh
# **CI には登録しない**（実 daemon・Node・tmux が要る）。CI 側の担保は単体 `remote::ws_subscribe_tests`（偽のペインと
# 実の tmux で採取のループを回す）と番犬 `issue3074_ws_subscribe_fresh_init_watchdog`。
set -uo pipefail

# 本番 GUI を指す env を最初に落とす（#1449 / #1450 / #1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL TAKO_CLI \
  TAKO_ORCHESTRATOR_DIR TAKO_DISCOVERY_DIR TAKO_3074_LEGACY TMUX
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
want() { [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]; }

command -v jq >/dev/null 2>&1 || { echo "未実測: jq が無い"; exit 3; }
command -v perl >/dev/null 2>&1 || { echo "未実測: perl が無い（偽の app に使う）"; exit 3; }
command -v curl >/dev/null 2>&1 || { echo "未実測: curl が無い"; exit 3; }
command -v node >/dev/null 2>&1 || { echo "未実測: node が無い（WebSocket の相手に使う）"; exit 3; }
command -v tmux >/dev/null 2>&1 || { echo "未実測: tmux が無い（配信がペインを採る器）"; exit 3; }

# --- 対象バイナリ（HOME を差し替える前にビルドする = ツールチェーンを本物の HOME で引く） ------------
# `TAKO_BIN` を渡したらビルドしない（先に `tako queue cargo build -p tako-cli` で作ったものを使う。この script は
# 冒頭で役割の env を落とすので、中のビルドは順番待ちの low に並ぶ = 混んでいると長く待つ）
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
TMP="$(mktemp -d /tmp/tk3074-XXXXXX)"
TMP="$(cd "$TMP" && pwd -P)"
TMUX_SOCKET="tk3074-$$"
APP_PID=""

cleanup() {
  if [ -n "${TAKO_REMOTE_STATE_DIR:-}" ] && [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.pid" ]; then
    "$TAKO_BIN" remote stop >/dev/null 2>&1 || true
  fi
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
NODE="fake-3074.tailfake.ts.net"
case "${1:-}" in
  --version) echo "1.0.0-fake"; exit 0 ;;
  status)
    printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE"
    exit 0 ;;
  whois)
    printf '{"Node":{"StableID":"nFAKE3074","Name":"iphone.tailfake.ts.net.","Hostinfo":{"Hostname":"iPhone"}},"UserProfile":{"LoginName":"tester@example.com"}}\n'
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

# --- 隔離した tmux（ペイン = /bin/sh。利用者の設定・シェルの rc を読ませない） ------------------------
# 段ごとにセッションを分ける（ab 段の最初の init に fixed 段で流した行が入らないように）
tmux_new() {
  env SHELL=/bin/sh tmux -L "$TMUX_SOCKET" -f /dev/null new-session -d -x 80 -y 24 -s "$1" "env -u ENV PS1='\$ ' /bin/sh"
}

# --- 隔離した環境 ---------------------------------------------------------------------------
export HOME="$TMP/home"
mkdir -p "$HOME"
export TAKO_ISOLATED=1
export TAKO_DATA_DIR="$TMP/data"
export TAKO_DISCOVERY_DIR="$TMP/disc"
export TAKO_ORCHESTRATOR_DIR="$TMP/orch"
export TAKO_TMUX_SOCKET="$TMUX_SOCKET"
export TAKO_REMOTE_STATE_DIR="$TMP/remote"
export TAKO_AUTORENAME=0
export TAKO_TAILSCALE_BIN="$FAKE_TS"
# #841: ループバック TCP では接続元プロセスを検証する。serve の代わりに繋ぐのは curl（HTTP）と node（WebSocket）
export TAKO_REMOTE_TRUSTED_PEER_NAMES="curl,node"
# #1452: 承認は「呼び出し元が tako-app か」も見る。この隔離環境では curl を GUI 側として名乗る
export TAKO_REMOTE_TRUSTED_ADMIN_NAMES="curl"
mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_REMOTE_STATE_DIR"
for d in "$HOME" "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_REMOTE_STATE_DIR"; do
  case "$d" in "$TMP"/*) : ;; *) echo "隔離されていない: $d"; exit 1 ;; esac
done
printf '{"language":"ja"}' > "$TAKO_DATA_DIR/settings.json"
tk() { "$TAKO_BIN" "$@"; }
if tk list >/dev/null 2>&1; then
  echo "CLI が GUI へ繋がる（発見の置き場が隔離されていない。#2527）。中止する"; exit 1
fi

# --- 偽の app（IPC の `list` だけに答える。ペイン 21 / 22 = 器のセッション s3074f / s3074a） --------------
APP_SOCK="$TMP/app.sock"
APP_TOKEN="fake-app-token-3074"
cat > "$TMP/fake-app.pl" <<'PERL'
use strict;
use warnings;
use IO::Socket::UNIX;
use Socket qw(SOCK_STREAM);
my ($sock, $token) = @ARGV;
unlink $sock;
my $srv = IO::Socket::UNIX->new(Type => SOCK_STREAM, Local => $sock, Listen => 16)
  or die "listen: $!";
my %session = (21 => 's3074f', 22 => 's3074a');
my $panes = join ',', map {
  my $id = $_;
  sprintf '{"id":%d,"title":"p%d","cwd":"/","focused":%s,"agent":null,"tmux_session":"%s"}', $id, $id,
    ($id == 21 ? 'true' : 'false'), $session{$id}
} (21, 22);
my $list = qq({"tabs":[{"id":1,"title":"t","active":true,"panes":[$panes]}]});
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
perl "$TMP/fake-app.pl" "$APP_SOCK" "$APP_TOKEN" > "$TMP/fake-app.log" 2>&1 &
APP_PID=$!
for _ in $(seq 1 50); do
  [ -S "$APP_SOCK" ] && break
  sleep 0.1
done
[ -S "$APP_SOCK" ] || { echo "偽の app が待ち受けない"; cat "$TMP/fake-app.log"; exit 1; }
printf '{"version":1,"pid":%d,"socket":"%s","token":"%s","mcp_url":null}' \
  "$APP_PID" "$APP_SOCK" "$APP_TOKEN" > "$TAKO_DISCOVERY_DIR/control.json"

# --- WebSocket の相手（Node。PWA と同じ URL・サブプロトコル・ヘッダ） ------------------------------------
cat > "$TMP/ws-late.mjs" <<'NODE'
// 1 本目を購読 → ペインへ 50 行 → 2 本目を購読 → さらに 10 行、の顛末を JSON で書き出す
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';

const [port, paneId, host, sock, session, out] = process.argv.slice(2);
const target = `=${session}:`;
const tmux = (...args) => execFileSync('tmux', ['-L', sock, ...args], { encoding: 'utf8' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// ペインの実物（daemon の採取と同じ capture-pane -e -p -S -2000。末尾の改行は行に数えない）
function truth() {
  const size = Number(tmux('display-message', '-p', '-t', target, '#{history_size}').trim());
  const raw = tmux('capture-pane', '-e', '-p', '-t', target, '-S', '-2000');
  const lines = raw.endsWith('\n') ? raw.slice(0, -1).split('\n') : raw.split('\n');
  const h = Math.min(size, 2000, lines.length);
  return { history: lines.slice(0, h), screen: lines.slice(h) };
}

function open(client) {
  const url = `ws://127.0.0.1:${port}/ws?pane=${paneId}&client=${client}`;
  const ws = new WebSocket(url, {
    protocols: ['tako-remote'],
    headers: { 'X-Forwarded-For': '100.64.0.7', 'X-Forwarded-Host': host },
  });
  const st = { ws, msgs: [], history: [], screen: [], inits: 0, updates: 0, closed: false };
  ws.onmessage = (ev) => {
    const m = JSON.parse(String(ev.data));
    if (m.type === 'keepalive') return;
    st.msgs.push(m);
    if (m.type === 'init') {
      st.inits += 1;
      st.history = [...m.history];
      st.screen = m.screen;
    } else if (m.type === 'update') {
      st.updates += 1;
      st.history.push(...m.pushed);
      st.screen = m.screen;
    }
  };
  ws.onclose = () => { st.closed = true; };
  ws.onerror = () => {};
  return st;
}

async function waitFor(pred, ms) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (pred()) return true;
    await sleep(50);
  }
  return false;
}

const quiet = (t, last) => t.screen.includes(last) && (t.screen[t.screen.length - 1] || '').startsWith('$');
const caughtUp = (st, t) => eq(st.history, t.history) && eq(st.screen, t.screen);
const result = {};
try {
  const a = open('tabA');
  if (!(await waitFor(() => a.inits >= 1, 10000))) throw new Error('1 本目に init が届かない');
  const aFirst = a.msgs[0];
  result.a_first_has_L1 = [...aFirst.history, ...aFirst.screen].includes('L3074-1');

  tmux('send-keys', '-t', target, 'i=1; while [ $i -le 50 ]; do echo L3074-$i; i=$((i+1)); done', 'Enter');
  if (!(await waitFor(() => { const t = truth(); return quiet(t, 'L3074-50') && caughtUp(a, t); }, 15000))) {
    throw new Error('1 本目が流した 50 行に追いつかない');
  }
  const at = truth();
  result.truth_history_len = at.history.length;

  const b = open('tabB');
  if (!(await waitFor(() => b.msgs.length >= 1 || b.closed, 10000))) throw new Error('2 本目に何も届かない');
  const bFirst = b.msgs[0] || {};
  result.b_first_type = bFirst.type || 'none';
  result.b_first_is_a_first = eq(bFirst, aFirst);
  result.b_history_len = (bFirst.history || []).length;
  result.b_history_has_L1 = (bFirst.history || []).includes('L3074-1');
  result.b_history_eq_truth = eq(bFirst.history || [], at.history);
  result.b_screen_eq_truth = eq(bFirst.screen || [], at.screen);

  // さらに流して、両方がペインに揃うか（重複・欠け）
  tmux('send-keys', '-t', target, 'i=1; while [ $i -le 10 ]; do echo M3074-$i; i=$((i+1)); done', 'Enter');
  await waitFor(() => quiet(truth(), 'M3074-10'), 15000);
  result.a_converged = await waitFor(() => caughtUp(a, truth()), 5000);
  result.b_converged = await waitFor(() => caughtUp(b, truth()), 3000);
  await sleep(1000);
  result.a_inits = a.inits;
  result.b_inits = b.inits;
  a.ws.close();
  b.ws.close();
} catch (e) {
  result.error = String(e && e.message ? e.message : e);
}
fs.writeFileSync(out, JSON.stringify(result));
process.exit(0);
NODE

# --- daemon -------------------------------------------------------------------------------
PORT=""
HOST_HDR="fake-3074.tailfake.ts.net"
api_get() {
  curl -s -o "$TMP/body" -w '%{http_code}' "http://127.0.0.1:$PORT$1" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR"
}
# $@ = daemon へ渡す env（VAR=VAL…。A/B の段だけ使う）
start_daemon() {
  if ! env ${@+"$@"} "$TAKO_BIN" remote start > "$TMP/daemon.log" 2>&1; then
    echo "daemon を起動できない"; cat "$TMP/daemon.log"; return 1
  fi
  for _ in $(seq 1 200); do
    [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.port" ] && break
    sleep 0.1
  done
  PORT="$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.port" 2>/dev/null || true)"
  [ -n "$PORT" ] || { echo "daemon の port が読めない"; return 1; }
  for _ in $(seq 1 100); do
    [ "$(api_get /api/health)" = "200" ] && break
    sleep 0.1
  done
  curl -s -o /dev/null -X POST "http://127.0.0.1:$PORT/api/pair" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" \
    -H 'Content-Type: application/json' -d '{"name":"iPhone","role":"observe"}'
  curl -s -o /dev/null -X POST "http://127.0.0.1:$PORT/api/admin/pair/approve" \
    -H "X-Tako-Admin: $(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.token")" -H 'Content-Type: application/json' \
    -d '{"device_id":"nFAKE3074","role":"observe"}'
  # PWA と同じくペイン一覧（v2）を先に読む（daemon が数値のペイン ID → 器のセッションを覚えるのはこの往復）。
  # v2 は app に繋がらなくても 200（器だけの一覧）を返すので、偽の app のペインが載るまで待つ
  # （daemon は app への接続に失敗すると 5 秒おきに張り直す = IPC_RECONNECT_INTERVAL）
  local code="" n=0
  for _ in $(seq 1 150); do
    code="$(api_get /api/v2/panes)"
    n="$(jq -r '[.panes[] | select(.id == 21 or .id == 22)] | length' "$TMP/body" 2>/dev/null || echo 0)"
    [ "$code" = "200" ] && [ "$n" -ge 2 ] && break
    sleep 0.1
  done
  [ "$code" = "200" ] && [ "$n" -ge 2 ] || { echo "偽の app のペインが一覧に載らない（${code}・${n} 件）: $(cat "$TMP/body")"; return 1; }
}
stop_daemon() { tk remote stop >/dev/null 2>&1 || true; }

# 1 段を測る。$1 = ラベル・$2 = ペイン ID・$3 = 器のセッション・$4 = 期待（new = 修正後 / old = 修正前）
measure() {
  local label="$1" pane="$2" session="$3" expect="$4" out r screen
  tmux_new "$session" || { fail "${label}: 器のセッションを作れない"; return; }
  # シェルのプロンプトが出るまで待つ（起動前の空の画面で 1 本目の init を作らない）。
  # 採ってから grep する（pipefail の下で早く抜ける読み手へパイプしない = #1633 / #2272）
  for _ in $(seq 1 100); do
    screen="$(tmux -L "$TMUX_SOCKET" capture-pane -p -t "=${session}:" 2>/dev/null || true)"
    grep -q '^\$' <<<"$screen" && break
    sleep 0.1
  done
  out="$TMP/result-$label.json"
  node "$TMP/ws-late.mjs" "$PORT" "$pane" "$HOST_HDR" "$TMUX_SOCKET" "$session" "$out"
  r="$(cat "$out" 2>/dev/null || echo '{}')"
  echo "  計測（${label}）: $r"
  check_eq "${label}: 相手の顛末にエラーが無い" "null" "$(jq -r '.error' <<<"$r")"
  check_eq "${label}: 1 本目の最初の init は流す前（L3074-1 が無い）" "false" "$(jq -r '.a_first_has_L1' <<<"$r")"
  check_eq "${label}: 1 本目に init が重ねて届かない" "1" "$(jq -r '.a_inits' <<<"$r")"
  check_eq "${label}: 1 本目は init + 差分でペインの全履歴と画面に揃う（重複・欠け無し）" "true" "$(jq -r '.a_converged' <<<"$r")"
  if [ "$expect" = new ]; then
    check_eq "${label}: 2 本目の最初の 1 通は init" "init" "$(jq -r '.b_first_type' <<<"$r")"
    check_eq "${label}: 2 本目の最初の 1 通は 1 本目の最初の init（古い init）ではない" "false" "$(jq -r '.b_first_is_a_first' <<<"$r")"
    check_eq "${label}: 2 本目の最初の init の history に流した行（L3074-1）が入る" "true" "$(jq -r '.b_history_has_L1' <<<"$r")"
    check_eq "${label}: 2 本目の最初の init の history = 購読した時点のペインの履歴" "true" "$(jq -r '.b_history_eq_truth' <<<"$r")"
    check_eq "${label}: 2 本目の最初の init の screen = 今の画面" "true" "$(jq -r '.b_screen_eq_truth' <<<"$r")"
    check_eq "${label}: 2 本目も init + 差分でペインの全履歴と画面に揃う" "true" "$(jq -r '.b_converged' <<<"$r")"
    check_eq "${label}: 2 本目の init は 1 回だけ" "1" "$(jq -r '.b_inits' <<<"$r")"
  else
    check_eq "${label}: 2 本目の最初の 1 通は 1 本目の最初の init そのもの（修正前 = 最後の init）" "true" "$(jq -r '.b_first_is_a_first' <<<"$r")"
    check_eq "${label}: 2 本目の最初の init の history に流した行が無い（修正前）" "false" "$(jq -r '.b_history_has_L1' <<<"$r")"
    check_eq "${label}: 2 本目は最後までペインの全履歴に揃わない（修正前 = 抜けたまま）" "false" "$(jq -r '.b_converged' <<<"$r")"
  fi
}

if [ -n "$BEFORE" ]; then
  echo "=== 修正前のバイナリ（${TAKO_BIN}）の daemon ==="
  start_daemon || exit 1
  measure before 21 s3074f old
  stop_daemon
else
  if want fixed; then
    echo "=== fixed: 修正後の daemon ==="
    start_daemon || exit 1
    measure fixed 21 s3074f new
    stop_daemon
  fi
  if want ab; then
    echo "=== ab: 同じバイナリの TAKO_3074_LEGACY=1 の daemon（修正前の形） ==="
    start_daemon TAKO_3074_LEGACY=1 || exit 1
    measure ab 22 s3074a old
    stop_daemon
  fi
fi

echo
echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
