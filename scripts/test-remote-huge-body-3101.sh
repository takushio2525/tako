#!/usr/bin/env bash
# tako:run bash scripts/test-remote-huge-body-3101.sh
#
# test-remote-huge-body-3101.sh — 本文を読まずに捨てる要求の巨大な Content-Length の実経路テスト（#3101）
#
# 本物の daemon（`tako remote start` → `tako remote serve`・偽の tailscale・ループバックの待ち受け）へ、生の TCP（perl）で
# 要求の頭を 1 本ずつ送り、daemon が生きていて断り（または応答）を返し、続く `/api/health` に 200 で答えるかを見る:
#   fixed  修正後（tiny_http の写し `vendor/tiny_http/`。受信の期限の注入 `TAKO_3068_RECV_STALL_MS`・既定 3000）:
#          A. 接続元を信頼しない daemon（perl を信頼名に載せない）: Origin の不一致の 403・管理トークンの不一致の 401・
#             接続元の検証の 403（どれも認証の前）
#          B. perl を信頼名に載せた daemon: health の Content-Length 2^50 / isize::MAX / isize::MAX + 1・本文を送らずに
#             待つ相手（受信の期限の後に応答が届く）・添付の上限超え（413）・chunked の巨大な塊
#          どの回の後も pid が生きていて health が 200・audit.log に `http_worker_panic` が無い・降りた記録が無い
#   before `BEFORE=1 TAKO_BIN=<修正前の tako>`（main の木のビルド。/Applications の本体は使わない）: 認証の前の 403 と
#          health の 2^50 の 1 本で daemon が落ちる（pid が居ない・降りた記録が無い・`remote status` が running=false /
#          desired=true = GUI の 2 秒の確認は起こし直さない形）
#
# 使う値は仮想アドレス空間を超えるもの（2^50 以上）だけ（物理メモリに触れない）。負荷は作らない（接続は 1 本ずつ）。
# **本番の tako / tailscale / remote には触らない**: tailscale の呼び出しは偽物へ、HOME / state / data / discovery は
# mktemp 配下。落とすのは自分で起こした daemon だけ（`tako remote stop` と自分の pid。pkill / killall は使わない）。
#
# 使い方: bash scripts/test-remote-huge-body-3101.sh            （KEEP=1 で一時 dir を残す）
#         TAKO_BIN=<ビルド済みの tako> bash scripts/test-remote-huge-body-3101.sh   （ビルドを飛ばす）
#         BEFORE=1 TAKO_BIN=<修正前の tako> bash scripts/test-remote-huge-body-3101.sh
# **CI には登録しない**（実 daemon・perl・curl が要る）。CI 側の担保は単体 `remote::huge_body_tests`（本番と同じ組み立ての
# daemon）と番犬 `issue3101_tiny_http_drain_watchdog`。
set -uo pipefail

# 本番 GUI を指す env を最初に落とす（#1449 / #1450 / #1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL TAKO_CLI \
  TAKO_ORCHESTRATOR_DIR TAKO_DISCOVERY_DIR TMUX TAKO_3068_LEGACY TAKO_3068_RECV_STALL_MS \
  TAKO_3060_LEGACY TAKO_2359_LEGACY TAKO_3056_LEGACY TAKO_3047_LEGACY TAKO_841_LEGACY
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$REPO_ROOT/scripts/lib/queue.sh" # run_heavy = 重い処理を順番待ちへ（#1994）
. "$REPO_ROOT/scripts/lib/fake-exec.sh" # fake_exec_warm = 作りたてのスタブに実行権を付けて空打ちする（#2222）
BEFORE="${BEFORE:-}"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() { if [ "$2" = "$3" ]; then pass "$1 → '${3}'"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi; }

for bin in perl curl; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 3; }
done

# 受信の期限（ミリ秒）。本文を送らずに待つ相手の捨て読みはこれで終わる
STALL_MS="${TAKO_3101_STALL_MS_FOR_TEST:-3000}"
STALL_S=$(((STALL_MS + 999) / 1000))
P50=1125899906842624
ISIZE_MAX=9223372036854775807
ISIZE_MAX_PLUS_1=9223372036854775808

# --- 対象バイナリ（HOME を差し替える前にビルドする = ツールチェーンを本物の HOME で引く） ------------
if [ -n "${TAKO_BIN:-}" ]; then
  BUILD=""
else
  BUILD=1
fi
TAKO_BIN="${TAKO_BIN:-$REPO_ROOT/target/debug/tako}"
if [ -n "$BEFORE" ] && [ -n "$BUILD" ]; then
  echo "BEFORE=1 には修正前の tako を TAKO_BIN で渡す（main の木のビルド）"; exit 2
fi
if [ -z "$BEFORE" ] && [ -n "$BUILD" ]; then
  echo "tako CLI をビルドします（${TAKO_BIN}）…"
  (cd "$REPO_ROOT" && run_heavy cargo build -p tako-cli --quiet) || { echo "ビルドできない"; exit 1; }
fi
[ -x "$TAKO_BIN" ] || { echo "tako CLI が見つからない: $TAKO_BIN"; exit 1; }
case "$TAKO_BIN" in
  /Applications/*) echo "/Applications の本体は使わない（修正前の対照は main の木のビルド）"; exit 2 ;;
esac

# `/tmp` 直下に短く取る（daemon の待ち受けのソケットが sun_path の上限に当たらない。#1441）
TMP="$(mktemp -d /tmp/tk3101-XXXXXX)"
TMP="$(cd "$TMP" && pwd -P)"
STATE_DIRS=""

cleanup() {
  local d
  for d in $STATE_DIRS; do
    if [ -s "$d/tako-remote.pid" ]; then
      TAKO_REMOTE_STATE_DIR="$d" "$TAKO_BIN" remote stop >/dev/null 2>&1 || true
    fi
  done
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
NODE="fake-3101.tailfake.ts.net"
case "${1:-}" in
  --version) echo "1.0.0-fake"; exit 0 ;;
  status)
    printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE"
    exit 0 ;;
  whois)
    printf '{"Node":{"StableID":"nFAKE3101","Name":"iphone.tailfake.ts.net.","Hostinfo":{"Hostname":"iPhone"}},"UserProfile":{"LoginName":"tester@example.com"}}\n'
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
mkdir -p "$HOME"
export TAKO_ISOLATED=1
export TAKO_DATA_DIR="$TMP/data"
export TAKO_DISCOVERY_DIR="$TMP/disc"
export TAKO_ORCHESTRATOR_DIR="$TMP/orch"
export TAKO_AUTORENAME=0
export TAKO_TAILSCALE_BIN="$FAKE_TS"
# #1452: 承認は「呼び出し元が tako-app か」も見る。この隔離環境では curl を GUI 側として名乗る
export TAKO_REMOTE_TRUSTED_ADMIN_NAMES="curl"
mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR"
for d in "$HOME" "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR"; do
  case "$d" in "$TMP"/*) : ;; *) echo "隔離されていない: $d"; exit 1 ;; esac
done
printf '{"language":"ja"}' > "$TAKO_DATA_DIR/settings.json"
if "$TAKO_BIN" list >/dev/null 2>&1; then
  echo "CLI が GUI へ繋がる（発見の置き場が隔離されていない。#2527）。中止する"; exit 1
fi

HOST_HDR="fake-3101.tailfake.ts.net"
PORT=""
DPID=""
# 「HTTP の状態」（上限で打ち切ったら 000）。curl は信頼名に載せてあるので層①を通る
health() {
  curl -s -o /dev/null -w '%{http_code}' --max-time 5 \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" "http://127.0.0.1:$PORT/api/health"
}
# 回ごとに state を分ける。$1 = 回の名前・$2 = 接続元の信頼名
start_daemon() {
  export TAKO_REMOTE_STATE_DIR="$TMP/remote-$1"
  mkdir -p "$TAKO_REMOTE_STATE_DIR"
  STATE_DIRS="$STATE_DIRS $TAKO_REMOTE_STATE_DIR"
  if ! env TAKO_REMOTE_TRUSTED_PEER_NAMES="$2" TAKO_3068_RECV_STALL_MS="$STALL_MS" \
    "$TAKO_BIN" remote start > "$TMP/daemon-$1.log" 2>&1; then
    echo "daemon を起動できない"; cat "$TMP/daemon-$1.log"; return 1
  fi
  for _ in $(seq 1 200); do
    [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.port" ] && break
    sleep 0.1
  done
  PORT="$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.port" 2>/dev/null || true)"
  [ -n "$PORT" ] || { echo "daemon の port が読めない"; return 1; }
  DPID="$(head -1 "$TAKO_REMOTE_STATE_DIR/tako-remote.pid" 2>/dev/null || true)"
  local code=""
  for _ in $(seq 1 100); do
    code="$(health)"
    [ "$code" = "200" ] && break
    sleep 0.1
  done
  [ "$code" = "200" ] || { echo "daemon の health が 200 にならない（${code}）"; return 1; }
  # 添付の受け口（層②）まで通す端末を承認する
  curl -s -o /dev/null -X POST "http://127.0.0.1:$PORT/api/pair" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" \
    -H 'Content-Type: application/json' -d '{"name":"iPhone","role":"interact"}'
  curl -s -o /dev/null -X POST "http://127.0.0.1:$PORT/api/admin/pair/approve" \
    -H "X-Tako-Admin: $(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.token")" -H 'Content-Type: application/json' \
    -d '{"device_id":"nFAKE3101","role":"interact"}'
  echo "  daemon（${1}・信頼名 ${2}）: pid ${DPID}・port ${PORT}"
}
alive() { if kill -0 "$DPID" 2>/dev/null; then echo alive; else echo dead; fi; }
panics() {
  local n
  n="$(grep -c '"http_worker_panic"' "$TAKO_REMOTE_STATE_DIR/audit.log" 2>/dev/null)"
  echo "${n:-0}"
}
exit_records() { find "$TAKO_REMOTE_STATE_DIR" -maxdepth 1 -name 'tako-remote.exit' | wc -l | tr -d ' '; }

# 生の TCP（perl）で要求の頭を送り、$2 秒まで応答を読んで状態コード（届かなければ none）を出す。
# $3 = half なら送り終えてから送信側を閉じる（本文を送らない相手が「もう送らない」と伝える形）
send_raw() {
  perl -MIO::Socket::INET -e '
    my ($port, $req, $wait, $half) = @ARGV;
    $req =~ s/\\r\\n/\r\n/g;
    my $s = IO::Socket::INET->new(PeerAddr => "127.0.0.1", PeerPort => $port, Timeout => 3) or do { print "connfail"; exit };
    print $s $req;
    shutdown($s, 1) if $half eq "half";
    my $buf = "";
    my $end = time + $wait;
    my $rin = ""; vec($rin, fileno($s), 1) = 1;
    while (time < $end && $buf !~ /\r\n\r\n/) {
      my $n = select(my $rout = $rin, undef, undef, 0.2);
      next unless $n > 0;
      my $r = sysread($s, my $chunk, 65536);
      last if !$r;
      $buf .= $chunk;
    }
    my ($code) = $buf =~ m{^HTTP/1\.\d (\d{3})};
    print $code // "none";
  ' "$PORT" "$1" "$2" "${3:-}"
}
AUTH="X-Forwarded-For: 100.64.0.7\\r\\nX-Forwarded-Host: ${HOST_HDR}\\r\\n"

# $1 = 回の名前・$2 = 期待する状態コード・$3 = 要求・$4 = 待つ秒・$5 = half か空
expect_round() {
  local got
  got="$(send_raw "$3" "$4" "${5:-}")"
  check_eq "$1: 応答" "$2" "$got"
  sleep 0.5
  check_eq "$1: daemon は生きている" alive "$(alive)"
  check_eq "$1: 続く health" 200 "$(health)"
}

if [ -n "$BEFORE" ]; then
  echo "=== before（修正前のバイナリ: 要求 1 本で落ちる）"
  for r in origin health; do
    if [ "$r" = origin ]; then
      start_daemon "before-$r" curl || exit 1
      req="GET /api/health HTTP/1.1\\r\\nHost: localhost\\r\\nOrigin: https://evil.example\\r\\nContent-Length: ${P50}\\r\\n\\r\\n"
    else
      start_daemon "before-$r" "curl,perl" || exit 1
      req="GET /api/health HTTP/1.1\\r\\nHost: localhost\\r\\n${AUTH}Content-Length: ${P50}\\r\\n\\r\\n"
    fi
    got="$(send_raw "$req" 3 half)"
    echo "  ${r}: 応答 ${got}"
    sleep 1
    check_eq "${r}: 修正前は daemon が落ちる" dead "$(alive)"
    check_eq "${r}: 降りた記録は残らない" 0 "$(exit_records)"
    status="$("$TAKO_BIN" remote status 2>&1 | tr -d ' \n')"
    case "$status" in
      *'"running":false'*'"desired":true'*) pass "${r}: remote status は running=false / desired=true（起こし直さない形）" ;;
      *) fail "${r}: remote status（${status}）" ;;
    esac
  done
else
  echo "=== A: 認証の前の断り（perl は信頼名に無い）"
  start_daemon fixed-a curl || exit 1
  expect_round "Origin の不一致" 403 \
    "GET /api/health HTTP/1.1\\r\\nHost: localhost\\r\\nOrigin: https://evil.example\\r\\nContent-Length: ${P50}\\r\\n\\r\\n" 10 half
  expect_round "管理トークンの不一致" 401 \
    "POST /api/admin/pair/approve HTTP/1.1\\r\\nHost: localhost\\r\\nX-Tako-Admin: wrong\\r\\nContent-Length: ${P50}\\r\\n\\r\\n" 10 half
  expect_round "接続元の検証" 403 \
    "GET /api/health HTTP/1.1\\r\\nHost: localhost\\r\\n${AUTH}Content-Length: ${P50}\\r\\n\\r\\n" 10 half
  check_eq "A: http_worker_panic" 0 "$(panics)"
  check_eq "A: 降りた記録" 0 "$(exit_records)"

  echo "=== B: 層①の後（perl を信頼名に載せる）"
  start_daemon fixed-b "curl,perl" || exit 1
  expect_round "health（2^50）" 200 \
    "GET /api/health HTTP/1.1\\r\\nHost: localhost\\r\\n${AUTH}Content-Length: ${P50}\\r\\n\\r\\n" 10 half
  expect_round "health（isize::MAX）" 200 \
    "GET /api/health HTTP/1.1\\r\\nHost: localhost\\r\\n${AUTH}Content-Length: ${ISIZE_MAX}\\r\\n\\r\\n" 10 half
  expect_round "health（isize::MAX + 1）" 200 \
    "GET /api/health HTTP/1.1\\r\\nHost: localhost\\r\\n${AUTH}Content-Length: ${ISIZE_MAX_PLUS_1}\\r\\n\\r\\n" 10 half
  # 本文を送らず送信側も閉じない相手: 捨て読みは受信の期限で終わり、その後に応答が届く
  expect_round "本文を送らずに待つ相手（期限 ${STALL_S} 秒）" 200 \
    "GET /api/health HTTP/1.1\\r\\nHost: localhost\\r\\n${AUTH}Content-Length: ${P50}\\r\\n\\r\\n" $((STALL_S * 3 + 5))
  expect_round "添付の上限超え" 413 \
    "POST /api/upload HTTP/1.1\\r\\nHost: localhost\\r\\n${AUTH}Content-Type: multipart/form-data; boundary=x\\r\\nContent-Length: ${P50}\\r\\n\\r\\n" 10
  expect_round "chunked の巨大な塊" 200 \
    "GET /api/health HTTP/1.1\\r\\nHost: localhost\\r\\n${AUTH}Transfer-Encoding: chunked\\r\\n\\r\\n4000000000000\\r\\n" 10 half
  check_eq "B: http_worker_panic（修正前は isize::MAX + 1 で capacity overflow）" 0 "$(panics)"
  check_eq "B: 降りた記録" 0 "$(exit_records)"
fi

echo "PASS ${PASS} / FAIL ${FAIL}"
[ "$FAIL" -eq 0 ]
