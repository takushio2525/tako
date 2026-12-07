#!/usr/bin/env bash
# test-remote-http-send-stall-3056.sh — remote daemon の `/ws` 以外の HTTP 応答の送信の期限の実経路テスト（#3056）
#
# 偽の tailscale CLI + 隔離した HOME / state / data で **実 daemon（tako remote start）+ 実 tako-app** を走らせ、
# 接続を閉じずに読むのをやめた相手（curl の出力先を、開いたまま一切読まない名前つきパイプにする）に大きいファイルを
# `/api/files/download` で取りに行かせたまま、別の curl で `/api/health` を投げて**答えが返るか・何秒で返るか**を測る。
# 負荷は作らない（読まない相手は 1 本か、既定のワーカー数と同じ 4 本だけ）:
#   ① ワーカー 1 本（`TAKO_REMOTE_HTTP_WORKERS=1`）+ 読まない相手 1 本
#   ② 既定のワーカー 4 本 + 読まない相手 4 本（スマホで動画を 4 本止めた形）
# を、修正後（期限の注入 `TAKO_3056_SEND_STALL_MS`・既定 3000）・A/B（`TAKO_3056_LEGACY=1`）・修正前のバイナリ
# （`TAKO_3056_PRE_BIN_DIR=<dir>` に tako と tako-app。渡さなければ飛ばす）で並べる。
# 修正後は本番の期限（30 秒・注入なし）の回も ① で測り、`curl --limit-rate 1`（平均 1 B/s でときどき読む相手 =
# 送信がときどき進むので期限は数え直される）が本番の期限で何秒後に見切られるかも測る。
# 修正後は audit.log の `http_send_stall` の行と畳み方（`close`）も数える。
#
# **本番の tailscale / serve 設定 / remote デーモン / tako 設定には一切触らない**（tailscale の呼び出しは偽物へ、
# HOME / state / data は mktemp 配下）。窓は仮想ディスプレイ（tako-vd）へ出す。落とすのは自分で起こした pid だけ。
#
# 使い方: bash scripts/test-remote-http-send-stall-3056.sh
#   修正前と並べる: TAKO_3056_PRE_BIN_DIR=<修正前の target/debug> bash scripts/test-remote-http-send-stall-3056.sh
#   証拠は TAKO_3056_EVIDENCE_DIR=<dir> へ写す
set -uo pipefail

# 本番 tako のペインから回しても CLI / daemon が本番の GUI へ繋がないよう、本番が配る env を落とす（#1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL TMUX TAKO_CLI CLAUDE_CONFIG_DIR
unset TAKO_3056_LEGACY TAKO_3056_SEND_STALL_MS TAKO_REMOTE_HTTP_WORKERS TAKO_ORCHESTRATOR_ROLE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }

for bin in curl jq perl; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 4; }
done

# 修正後の回の期限（ミリ秒）
STALL_MS="${TAKO_3056_SEND_STALL_MS_FOR_TEST:-3000}"
# 「答えない」を見る上限（秒）。本番の期限（30 秒）より長くする = 修正前の形は期限の後も答えない
CAP_S="${TAKO_3056_CAP_S:-40}"
# 本番の期限の回の上限（秒）。期限 30 秒 + 書き込み 1 回ぶんの数え直し（最大で期限の 2 倍）に余裕を足す
CAP_DEFAULT_S="${TAKO_3056_CAP_DEFAULT_S:-75}"
# ときどき読む相手（`--limit-rate 1`）の本番の期限の回の上限（秒）。単体の組み立ての実測で 93 秒
CAP_SLOW_S="${TAKO_3056_CAP_SLOW_S:-180}"
# 取りに行かせるファイルの大きさ（MB）。読まない相手へループバックが受け持つ量（約 0.8 MB）より十分大きい
FILE_MB="${TAKO_3056_FILE_MB:-32}"
PRE_DIR="${TAKO_3056_PRE_BIN_DIR:-}"

# `/tmp` 直下に取る（daemon の待ち受けと tmux が sun_path の上限に当たらない長さ。#1441）
TMP="$(mktemp -d /tmp/t3056-XXXXXX)"
APP_PID=""
STUCK_PIDS=""
SOCKETS=""
CLI=""

. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
. "$REPO_ROOT/scripts/lib/fake-exec.sh"

# 偽 claude（GUI 自身の問い合わせに答えるだけ。本物の claude は起こさない）を PATH の先頭へ置く
mkdir -p "$TMP/bin"
cat > "$TMP/bin/claude" <<'STUB'
#!/bin/sh
case "$1" in
  --version) echo "2.1.294 (Claude Code)"; exit 0 ;;
  agents) echo "[]"; exit 0 ;;
esac
exit 0
STUB
fake_exec_warm "$TMP/bin/claude"

stop_stuck() {
  local p
  for p in $STUCK_PIDS; do kill "$p" 2>/dev/null; done
  for p in $STUCK_PIDS; do wait "$p" 2>/dev/null; done
  STUCK_PIDS=""
}
stop_daemon() {
  if [ -n "$CLI" ] && [ -n "${TAKO_REMOTE_STATE_DIR:-}" ] && [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.pid" ]; then
    "$CLI" remote stop >/dev/null 2>&1 || true
  fi
}
cleanup() {
  stop_stuck
  stop_daemon
  # 明示 pid だけを落とす（pkill / killall は本番 GUI にも当たる）
  if [ -n "$APP_PID" ]; then stop_isolated_gui "$APP_PID"; fi
  local s
  for s in $SOCKETS; do tmux -L "$s" kill-server >/dev/null 2>&1; done
  if [ -n "${KEEP:-}" ]; then echo "置き場を残した: $TMP"; else rm -rf "${TMP:?}"; fi
}
trap cleanup EXIT

# --- 偽 tailscale CLI（#1451 と同じ形）-----------------------------------------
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
NODE="fake-3056.tailfake.ts.net"
case "${1:-}" in
  --version) echo "1.0.0-fake"; exit 0 ;;
  status)
    printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE"
    exit 0 ;;
  whois)
    printf '{"Node":{"StableID":"nFAKE3056","Name":"iphone.tailfake.ts.net.","Hostinfo":{"Hostname":"iPhone"}},"UserProfile":{"LoginName":"tester@example.com"}}\n'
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

# --- 対象バイナリ ---------------------------------------------------------------
isolated_gui_bins || exit 1
NEW_CLI="$TAKO_BIN"
NEW_APP="$APP_BIN"
if [ -n "$PRE_DIR" ]; then
  for b in tako tako-app; do
    [ -x "$PRE_DIR/$b" ] || { echo "修正前のバイナリが無い: $PRE_DIR/$b"; exit 1; }
  done
fi

# --- 隔離した環境（GUI のまとまりごとに作り直す）----------------------------------
HOST_HDR="fake-3056.tailfake.ts.net"
# #841: ループバック TCP は XFF を読む前に接続元プロセスを検証する。この隔離環境で serve の代わりに繋いでくるのは
# curl だと名前で宣言する（所有者ゲートは本番と同じ経路を通る）。#1452: 承認も curl を GUI 側として名乗る
export TAKO_TAILSCALE_BIN="$FAKE_TS"
export TAKO_REMOTE_TRUSTED_PEER_NAMES="curl"
export TAKO_REMOTE_TRUSTED_ADMIN_NAMES="curl"
export TAKO_PERSIST=0

# GUI を 1 つ起こす（$1 = 名前・$2 = CLI・$3 = GUI）。以後の CLI と daemon はこの GUI の置き場を使う
start_gui() {
  local g="$1" cli_src="$2" app_src="$3"
  local G="$TMP/$g"
  mkdir -p "$G/data" "$G/disc" "$G/orch" "$G/home/media" "$G/ctl"
  export TAKO_ISOLATED=1 TAKO_DATA_DIR="$G/data" TAKO_DISCOVERY_DIR="$G/disc" \
    TAKO_ORCHESTRATOR_DIR="$G/orch" TAKO_TMUX_SOCKET="t3056-$g-$$" HOME="$G/home"
  SOCKETS="$SOCKETS $TAKO_TMUX_SOCKET"
  local p
  for p in "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR" "$HOME"; do
    case "$p" in "$TMP"/*) : ;; *) echo "隔離されていない: $p"; exit 1 ;; esac
  done
  command cp -f "$cli_src" "$G/ctl/tako"
  CLI="$G/ctl/tako"
  # 取りに行かせるファイル（中身は 0 埋め。大きさだけが要る）
  dd if=/dev/zero of="$HOME/media/movie.bin" bs=1048576 count="$FILE_MB" 2>/dev/null
  # 全体閲覧（root=fs）の相対パス（`/` から。/tmp は /private/tmp の別名なので実体のパスにする）
  REL="$(cd "$HOME/media" && pwd -P)/movie.bin"
  REL="${REL#/}"
  APP_BIN="$app_src"
  launch_isolated_gui "$G/app.log" "HOME=$HOME" "PATH=$TMP/bin:$PATH" || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$G/app.log" || { echo "隔離 GUI が起動しない"; exit 1; }
  local tabs
  tabs="$("$CLI" list | jq '.tabs | length')"
  if [ "$tabs" != "1" ]; then
    echo "繋がった先が隔離インスタンスではない（タブ ${tabs} 枚）。本番 GUI を触る恐れがあるので中止する"
    exit 1
  fi
  echo "  隔離 GUI（${g}）を起こした: pid ${APP_PID}"
}

stop_gui() {
  stop_stuck
  stop_daemon
  if [ -n "$APP_PID" ]; then stop_isolated_gui "$APP_PID"; fi
  APP_PID=""
}

api() {
  if [ -n "${3:-}" ]; then
    curl -s -o "$TMP/body" -w '%{http_code}' -X "$1" "$BASE$2" \
      -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" \
      -H 'Content-Type: application/json' -d "$3"
  else
    curl -s -o "$TMP/body" -w '%{http_code}' -X "$1" "$BASE$2" \
      -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR"
  fi
}

# daemon を起こして端末を manage でペアリングする（$1 = 回の名前・$2… = daemon へ渡す VAR=VAL）
start_daemon() {
  local r="$1"
  shift
  export TAKO_REMOTE_STATE_DIR="$TMP/state-$r"
  mkdir -p "$TAKO_REMOTE_STATE_DIR"
  if ! env ${@+"$@"} "$CLI" remote start > "$TMP/daemon-$r.log" 2>&1; then
    echo "daemon を起動できなかった:"; cat "$TMP/daemon-$r.log"; exit 1
  fi
  local i port=""
  for i in $(seq 1 200); do
    [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.port" ] && break
    sleep 0.1
  done
  port="$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.port" 2>/dev/null || true)"
  [ -n "$port" ] || { echo "daemon の port が読めない:"; cat "$TMP/daemon-$r.log"; exit 1; }
  BASE="http://127.0.0.1:$port"
  ADMIN_TOKEN="$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.token")"
  for i in $(seq 1 100); do
    [ "$(api GET /api/health)" = "200" ] && break
    sleep 0.1
  done
  # 全体閲覧（root=fs）は manage の端末だけ（#1451）
  api POST /api/pair '{"name":"iPhone","role":"manage"}' >/dev/null
  curl -s -o /dev/null -X POST "$BASE/api/admin/pair/approve" -H "X-Tako-Admin: $ADMIN_TOKEN" \
    -H 'Content-Type: application/json' -d '{"device_id":"nFAKE3056","role":"manage"}'
  curl -s -o /dev/null -X POST "$BASE/api/admin/devices/role" -H "X-Tako-Admin: $ADMIN_TOKEN" \
    -H 'Content-Type: application/json' -d '{"device_id":"nFAKE3056","role":"manage"}'
  api GET /api/me >/dev/null
  if [ "$(jq -r .role "$TMP/body")" != "manage" ]; then
    echo "端末を manage に据えられなかった: $(cat "$TMP/body")"; exit 1
  fi
}

# 識別のヘッダ（偽 tailscale の whois が端末を名乗る）つきで `/api/health` を投げる（$1 = 上限の秒）。
# 「HTTP の状態 所要秒」を出す（上限で打ち切ったら状態は 000）
health() {
  curl -s -o /dev/null -w '%{http_code} %{time_total}' --max-time "$1" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" "$BASE/api/health"
}

# 読まない相手を 1 本作る（$1 = 種類・$2 = 番号）。
#   noread: curl の出力先を「開いたまま一切読まない」名前つきパイプにする。パイプが埋まると curl は書けずに止まり、
#           ソケットを一切読まなくなる（スマホが動画を止め、中継が daemon から読むのをやめた形）
#   slow:   `curl --limit-rate 1`（平均 1 B/s でときどき読む相手 = 送信がときどき進むので期限は数え直される）
start_stuck_one() {
  local url="$BASE/api/files/download?root=fs&path=$REL"
  if [ "$1" = slow ]; then
    curl -s -o /dev/null --limit-rate 1 --max-time 600 \
      -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" "$url" &
    STUCK_PIDS="$STUCK_PIDS $!"
    return
  fi
  local fifo="$TMP/noread-$2.fifo"
  rm -f "${fifo:?}"
  mkfifo "$fifo"
  # 読み口を開いたまま一切読まない
  sleep 600 < "$fifo" &
  STUCK_PIDS="$STUCK_PIDS $!"
  curl -s -o "$fifo" --max-time 600 \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" "$url" &
  STUCK_PIDS="$STUCK_PIDS $!"
}

stall_lines() {
  grep -c '"http_send_stall"' "$TAKO_REMOTE_STATE_DIR/audit.log" 2>/dev/null || true
}

# 1 回ぶん（$1 = 回の名前・$2 = 読まない相手の種類（noread / slow）・$3 = 本数・$4 = health を待つ上限（秒）・
# $5 = 期待（answer / stuck）・$6… = daemon へ渡す VAR=VAL）
run_round() {
  local r="$1" kind="$2" n="$3" cap="$4" expect="$5" i out code secs stalls closes
  shift 5
  echo
  echo "== [$r] 読まない相手（${kind}）${n} 本 / ${*:-（既定の env）} =="
  start_daemon "$r" ${@+"$@"}
  echo "    基準: /api/health → $(health 10)"
  # ファイルが全部届くことの確かめ（読む相手）
  local whole
  whole="$(curl -s -o "$TMP/whole-$r.bin" -w '%{http_code} %{size_download}' --max-time 60 \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" \
    "$BASE/api/files/download?root=fs&path=$REL")"
  if [ "$whole" = "200 $((FILE_MB * 1048576))" ] && cmp -s "$TMP/whole-$r.bin" "$HOME/media/movie.bin"; then
    pass "[$r] 読む相手には ${FILE_MB} MB が全部届く（${whole}）"
  else
    fail "[$r] 読む相手へのダウンロード（${whole}）"
  fi
  rm -f "${TMP:?}/whole-$r.bin"
  for i in $(seq 1 "$n"); do start_stuck_one "$kind" "$i"; done
  # 読まない相手の応答をワーカーが書き始めるまで待つ
  sleep 2
  out="$(health "$cap")"
  code="${out%% *}"
  secs="${out#* }"
  if [ "$expect" = answer ]; then
    # 1 本目が空いた時点で health は答えるので、残りの見切りを上限つきで待ってから数える
    for i in $(seq 1 600); do
      [ "$(stall_lines)" -ge "$n" ] 2>/dev/null && break
      sleep 0.1
    done
  fi
  stalls="$(stall_lines)"
  closes="$(grep '"http_send_stall"' "$TAKO_REMOTE_STATE_DIR/audit.log" 2>/dev/null \
    | perl -ne 'print "$1\n" if /"close":"([^"]*)"/' | sort | uniq -c | awk '{printf "%s×%s ", $2, $1}')"
  echo "    読まない相手 ${n} 本の最中の /api/health → HTTP ${code}・${secs} 秒（上限 ${cap} 秒）・audit の http_send_stall ${stalls:-0} 行 ${closes}"
  echo "$r kind=$kind stuck=$n env=${*:-default} health=$code secs=$secs cap=$cap stall_lines=${stalls:-0} ${closes}" >> "$TMP/summary.txt"
  case "$expect" in
    answer)
      if [ "$code" = "200" ]; then pass "[$r] /api/health が答えた（${secs} 秒）"; else fail "[$r] /api/health が答えない（HTTP ${code}・${secs} 秒）"; fi
      if [ "${stalls:-0}" -ge "$n" ]; then pass "[$r] audit.log に http_send_stall が ${stalls} 行"; else fail "[$r] audit.log の http_send_stall が ${stalls:-0} 行（${n} 行以上のはず）"; fi
      if [ "$closes" = "closed×${n} " ]; then pass "[$r] 見切った接続をすべて畳んだ（${closes}）"; else fail "[$r] 畳めていない接続がある（${closes}）"; fi
      # 記録にクエリ（ファイルのパス）を載せない
      local stall_log
      stall_log="$(grep '"http_send_stall"' "$TAKO_REMOTE_STATE_DIR/audit.log" 2>/dev/null)"
      if [[ "$stall_log" == *movie.bin* ]]; then
        fail "[$r] audit.log の http_send_stall にファイルのパスが載っている"
      else
        pass "[$r] audit.log の http_send_stall は経路だけ（ファイルのパスを載せない）"
      fi
      ;;
    stuck)
      if [ "$code" = "000" ]; then pass "[$r] /api/health は ${cap} 秒答えない（修正前の形の再現）"; else fail "[$r] /api/health が答えた（HTTP ${code}・${secs} 秒）= 再現していない"; fi
      ;;
  esac
  grep '"http_send_stall"' "$TAKO_REMOTE_STATE_DIR/audit.log" 2>/dev/null | head -1 | sed 's/^/    audit: /'
  # 後片付け: 読まない相手を閉じてから daemon を止める（修正前の形はワーカーが相手の終わりを待っている）
  stop_stuck
  echo "    読まない相手を閉じた後: /api/health → $(health 10)"
  stop_daemon
}

echo "=== 修正後のバイナリ ==="
start_gui new "$NEW_CLI" "$NEW_APP"
run_round fix-w1 noread 1 "$CAP_S" answer TAKO_REMOTE_HTTP_WORKERS=1 TAKO_3056_SEND_STALL_MS="$STALL_MS"
run_round ab-w1 noread 1 "$CAP_S" stuck TAKO_REMOTE_HTTP_WORKERS=1 TAKO_3056_LEGACY=1
run_round fix-w4 noread 4 "$CAP_S" answer TAKO_3056_SEND_STALL_MS="$STALL_MS"
run_round ab-w4 noread 4 "$CAP_S" stuck TAKO_3056_LEGACY=1
run_round fix-default-w1 noread 1 "$CAP_DEFAULT_S" answer TAKO_REMOTE_HTTP_WORKERS=1
run_round slow-default-w1 slow 1 "$CAP_SLOW_S" answer TAKO_REMOTE_HTTP_WORKERS=1
stop_gui

if [ -n "$PRE_DIR" ]; then
  echo
  echo "=== 修正前のバイナリ（${PRE_DIR}）==="
  start_gui pre "$PRE_DIR/tako" "$PRE_DIR/tako-app"
  run_round pre-w1 noread 1 "$CAP_S" stuck TAKO_REMOTE_HTTP_WORKERS=1
  run_round pre-w4 noread 4 "$CAP_S" stuck
  stop_gui
else
  echo
  echo "未実測: 修正前のバイナリ（TAKO_3056_PRE_BIN_DIR を渡していない）"
fi

echo
echo "=== まとめ ==="
cat "$TMP/summary.txt"
if [ -n "${TAKO_3056_EVIDENCE_DIR:-}" ]; then
  mkdir -p "$TAKO_3056_EVIDENCE_DIR"
  command cp -f "$TMP/summary.txt" "$TAKO_3056_EVIDENCE_DIR/summary.txt"
  for f in "$TMP"/state-*/audit.log; do
    [ -f "$f" ] && grep '"http_send_stall"' "$f" > "$TAKO_3056_EVIDENCE_DIR/$(basename "$(dirname "$f")")-stall.log"
  done
fi
echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
