#!/usr/bin/env bash
# test-remote-accept-error-3060.sh — remote daemon が accept(2) の誤りで降りないことの実経路テスト（#3060）
#
# 偽の tailscale CLI + 隔離した HOME / state / data で **実 daemon（tako remote start）+ 実 tako-app** を走らせ、
# daemon の fd の soft 上限を小さくしたうえで（`ulimit -S -n` の下で起こし、`TAKO_2359_LEGACY=1` で引き上げを止める）、
# 何もしない接続を保持するだけの perl で daemon の fd 表を埋め、accept に EMFILE を返させる。負荷は作らない
# （接続は張ったまま何も送らない。daemon の soft は 64 本）。確かめること:
#   A. CLI から起きた daemon の soft の引き上げ（`ulimit -S -n 256` の下で起こし、audit.log の daemon_fd_limit）
#   B. 修正後: EMFILE で降りず（PID が生きたまま）audit.log に http_accept_rearm（errno）を残し、接続を閉じると
#      `/api/health` に答える（状態で待つ）
#   C. A/B（`TAKO_3060_LEGACY=1`）: 修正前の形は止まる（EMFILE 1 回で降りる・または受け入れのスレッドが panic で
#      居なくなり PID は生きたまま答えない = fd の空きの偶奇で分かれる）。どちらも理由を残さない
#   D. 誤りが続いて諦めて降りた daemon（`TAKO_3060_GIVE_UP_MS`）を、隔離 GUI の 2 秒の確認が起こし直す。
#      #3098: 降りた理由（audit.log の daemon_serve_exit）を見てから古い daemon のプロセスが消えるまでの秒を出す
#      （5 秒以内。監督の drop が張り直す前の Server を呼び手のスレッドで drop すると、埋まった待ち行列への
#      self-connect で止まり、後片付けの後も LISTEN のまま残りうる）。D の daemon へ足す env は
#      TAKO_3098_D_DAEMON_ENV（空白区切りの VAR=VAL。修正前の対照 = `TAKO_3098_LEGACY=1`・監督の drop を通る形 =
#      `TAKO_3068_LEGACY=1`（受信の見張りのスレッドが監督の参照を持たない）・諦めるまでの時間 =
#      `TAKO_3060_GIVE_UP_MS=<ミリ秒>`（既定 1500 を上書き。長くすると諦める前に待ち行列が埋まる））。
#      既定の daemon（unix のループバック）は #3068 の受信の見張りのスレッドが監督の参照を持ち続けるので、諦めて
#      `run_daemon` が返っても監督は drop されずにプロセスが終わる（2026-12-08 の実測: 修正前の形でも 0.0 秒）
#      起こし直した理由（`last_autostart.reason` = recovered-exit）は**書かれるまで待って**読む（#3083）:
#      記録は起こし終えた後に GUI が書くので、新しい PID が見えた直後の 1 回の読みは前の回の記録を返しうる。
#      隔離 GUI には記録の遅れ（`TAKO_3083_RECORD_DELAY_MS`・既定 2000）を注入し、読みが毎回この間を通る形にする
#   E. `tako remote stop` で止めた daemon は起こし直さない
#
# **本番の tailscale / serve 設定 / remote デーモン / tako 設定には一切触らない**（tailscale の呼び出しは偽物へ、
# HOME / state / data は mktemp 配下）。窓は仮想ディスプレイ（tako-vd）へ出す。落とすのは自分で起こした pid だけ。
#
# 使い方: bash scripts/test-remote-accept-error-3060.sh
#   証拠は TAKO_3060_EVIDENCE_DIR=<dir> へ写す
#   D の記録の遅れの注入は TAKO_3083_RECORD_DELAY_MS=<ミリ秒>（0 で注入しない = 素の間だけ。空・未設定は既定の 2000）
set -uo pipefail

# D の記録の遅れ（隔離 GUI へだけ渡す。CLI / daemon には渡さない）
RECORD_DELAY_MS="${TAKO_3083_RECORD_DELAY_MS:-2000}"
case "$RECORD_DELAY_MS" in
  *[!0-9]*) echo "TAKO_3083_RECORD_DELAY_MS はミリ秒の整数で渡す（いま: ${RECORD_DELAY_MS}）"; exit 2 ;;
esac
# D の daemon へ足す env（#3098。空・未設定 = 足さない）。A/B の env だけを受ける
D_ENV=()
for kv in ${TAKO_3098_D_DAEMON_ENV:-}; do
  case "$kv" in
    TAKO_3098_LEGACY=* | TAKO_3068_LEGACY=*) D_ENV+=("$kv") ;;
    TAKO_3060_GIVE_UP_MS=*[!0-9]* | TAKO_3060_GIVE_UP_MS=)
      echo "TAKO_3098_D_DAEMON_ENV の TAKO_3060_GIVE_UP_MS はミリ秒の整数で渡す（いま: ${kv}）"; exit 2 ;;
    TAKO_3060_GIVE_UP_MS=*) D_ENV+=("$kv") ;;
    *) echo "TAKO_3098_D_DAEMON_ENV が受けるのは TAKO_3098_LEGACY=… / TAKO_3068_LEGACY=… / TAKO_3060_GIVE_UP_MS=… だけ（いま: ${kv}）"; exit 2 ;;
  esac
done
# 古い daemon が消えるまでを待つ上限（秒。#3098 の修正前の形は connect の期限 =
# macOS のループバックの実測で 1 本あたり約 8 秒 × 手放す本数止まりうる）
EXIT_CAP_S="${TAKO_3098_EXIT_CAP_S:-90}"
case "$EXIT_CAP_S" in
  '' | *[!0-9]*) echo "TAKO_3098_EXIT_CAP_S は秒の整数で渡す（いま: ${EXIT_CAP_S}）"; exit 2 ;;
esac

# 本番 tako のペインから回しても CLI / daemon が本番の GUI へ繋がないよう、本番が配る env を落とす（#1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL TMUX TAKO_CLI CLAUDE_CONFIG_DIR
unset TAKO_3060_LEGACY TAKO_3060_GIVE_UP_MS TAKO_2359_LEGACY TAKO_REMOTE_HTTP_WORKERS TAKO_ORCHESTRATOR_ROLE
unset TAKO_3083_RECORD_DELAY_MS TAKO_3098_D_DAEMON_ENV TAKO_3098_EXIT_CAP_S TAKO_3098_LEGACY TAKO_3068_LEGACY

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }

for bin in curl jq perl; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 4; }
done

# daemon の soft（EMFILE を起こす回）。daemon が起動直後に使う fd より十分大きく、接続数十本で届く値
NOFILE="${TAKO_3060_NOFILE:-64}"
# 状態を待つ上限（秒。満たせば待たない）
CAP_S="${TAKO_3060_CAP_S:-90}"

# `/tmp` 直下に取る（daemon の待ち受けと tmux が sun_path の上限に当たらない長さ。#1441）
TMP="$(mktemp -d /tmp/t3060-XXXXXX)"
APP_PID=""
HOLD_PID=""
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

stop_hold() {
  if [ -n "$HOLD_PID" ]; then
    kill "$HOLD_PID" 2>/dev/null
    wait "$HOLD_PID" 2>/dev/null
  fi
  HOLD_PID=""
}
daemon_pid() {
  head -1 "$TAKO_REMOTE_STATE_DIR/tako-remote.pid" 2>/dev/null || true
}
stop_daemon() {
  if [ -n "$CLI" ] && [ -n "${TAKO_REMOTE_STATE_DIR:-}" ]; then
    "$CLI" remote stop >/dev/null 2>&1 || true
  fi
}
cleanup() {
  stop_hold
  stop_daemon
  # 明示 pid だけを落とす（pkill / killall は本番 GUI にも当たる）
  if [ -n "$APP_PID" ]; then stop_isolated_gui "$APP_PID"; fi
  if [ -n "${TAKO_TMUX_SOCKET:-}" ]; then tmux -L "$TAKO_TMUX_SOCKET" kill-server >/dev/null 2>&1; fi
  if [ -n "${KEEP:-}" ]; then echo "置き場を残した: $TMP"; else rm -rf "${TMP:?}"; fi
}
trap cleanup EXIT

# --- 偽 tailscale CLI（#3056 と同じ形）-----------------------------------------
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
NODE="fake-3060.tailfake.ts.net"
case "${1:-}" in
  --version) echo "1.0.0-fake"; exit 0 ;;
  status)
    printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE"
    exit 0 ;;
  whois)
    printf '{"Node":{"StableID":"nFAKE3060","Name":"iphone.tailfake.ts.net.","Hostinfo":{"Hostname":"iPhone"}},"UserProfile":{"LoginName":"tester@example.com"}}\n'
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

# --- 対象バイナリと隔離した環境 ------------------------------------------------------
isolated_gui_bins || exit 1
HOST_HDR="fake-3060.tailfake.ts.net"
# #841: ループバック TCP は XFF を読む前に接続元プロセスを検証する。この隔離環境で serve の代わりに繋いでくるのは
# curl だと名前で宣言する（所有者ゲートは本番と同じ経路を通る）
export TAKO_TAILSCALE_BIN="$FAKE_TS"
export TAKO_REMOTE_TRUSTED_PEER_NAMES="curl"
export TAKO_REMOTE_TRUSTED_ADMIN_NAMES="curl"
export TAKO_PERSIST=0
G="$TMP/g"
mkdir -p "$G/data" "$G/disc" "$G/orch" "$G/home" "$G/ctl" "$G/state"
export TAKO_ISOLATED=1 TAKO_DATA_DIR="$G/data" TAKO_DISCOVERY_DIR="$G/disc" \
  TAKO_ORCHESTRATOR_DIR="$G/orch" TAKO_TMUX_SOCKET="t3060-$$" HOME="$G/home"
# GUI と CLI の daemon が同じ置き場を見る（GUI の起こし直しを確かめるため）
export TAKO_REMOTE_STATE_DIR="$G/state"
for p in "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR" "$HOME" "$TAKO_REMOTE_STATE_DIR"; do
  case "$p" in "$TMP"/*) : ;; *) echo "隔離されていない: $p"; exit 1 ;; esac
done
command cp -f "$TAKO_BIN" "$G/ctl/tako"
CLI="$G/ctl/tako"
AUDIT="$TAKO_REMOTE_STATE_DIR/audit.log"

launch_isolated_gui "$G/app.log" "HOME=$HOME" "PATH=$TMP/bin:$PATH" \
  "TAKO_3083_RECORD_DELAY_MS=$RECORD_DELAY_MS" || exit $?
APP_PID="$ISOLATED_GUI_PID"
wait_isolated_gui "$G/app.log" || { echo "隔離 GUI が起動しない"; exit 1; }
tabs="$("$CLI" list | jq '.tabs | length')"
if [ "$tabs" != "1" ]; then
  echo "繋がった先が隔離インスタンスではない（タブ ${tabs} 枚）。本番 GUI を触る恐れがあるので中止する"
  exit 1
fi
echo "隔離 GUI を起こした: pid ${APP_PID}"

health() {
  curl -s -o /dev/null -w '%{http_code}' --max-time 3 \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" "$BASE/api/health"
}

# 状態を待つ（$1 = 上限の秒・残りは条件のコマンド）。満たせば 0
wait_for() {
  local cap="$1" i
  shift
  for i in $(seq 1 $((cap * 10))); do
    if "$@"; then return 0; fi
    sleep 0.1
  done
  return 1
}
audit_has() { grep -q "\"$1\"" "$AUDIT" 2>/dev/null; }
pid_gone() { local p="$1"; ! kill -0 "$p" 2>/dev/null; }
# 今の時刻（ミリ秒）
now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time() * 1000'; }
# $1 秒が $2 秒以下か（小数で比べる）
secs_le() { perl -e 'exit(($ARGV[0] <= $ARGV[1]) ? 0 : 1)' "$1" "$2"; }
# pid（$1）が消えるまでの秒（#3098。呼んだ時点から測る）。$2 = 上限の秒。GONE_SECS へ置く（上限まで消えなければ空）
GONE_SECS=""
measure_gone() {
  local p="$1" cap="$2" t0 now
  t0="$(now_ms)"
  GONE_SECS=""
  while :; do
    now="$(now_ms)"
    if pid_gone "$p"; then
      GONE_SECS="$(perl -e 'printf "%.1f", ($ARGV[1] - $ARGV[0]) / 1000' "$t0" "$now")"
      return 0
    fi
    if [ $((now - t0)) -ge $((cap * 1000)) ]; then return 1; fi
    sleep 0.1
  done
}
pid_alive() { kill -0 "$1" 2>/dev/null; }
health_ok() { [ "$(health)" = "200" ]; }
running_with_new_pid() {
  local old="$1" now
  now="$("$CLI" remote status 2>/dev/null | jq -r 'if .running then (.pid|tostring) else "" end')"
  [ -n "$now" ] && [ "$now" != "$old" ]
}
# status の last_autostart.reason が $1 か（#3083: 記録は起こし終えた後に書かれるので、状態で待つ）
autostart_reason_is() {
  [ "$("$CLI" remote status 2>/dev/null | jq -r '.last_autostart.reason // ""')" = "$1" ]
}

# daemon を起こす（$1 = soft の上限・$2… = daemon へ渡す VAR=VAL）。PORT / BASE / DPID を置く
start_daemon() {
  local nofile="$1"
  shift
  if ! ( ulimit -S -n "$nofile" && env ${@+"$@"} "$CLI" remote start ) > "$TMP/start.log" 2>&1; then
    echo "daemon を起動できなかった:"; cat "$TMP/start.log"; exit 1
  fi
  wait_for 20 test -s "$TAKO_REMOTE_STATE_DIR/tako-remote.port" || { echo "port が読めない"; exit 1; }
  PORT="$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.port")"
  BASE="http://127.0.0.1:$PORT"
  DPID="$(daemon_pid)"
  wait_for 20 health_ok || { echo "daemon が答えない"; exit 1; }
}

# 何もしない接続を張ったまま保持する（$1 = 本数・$2 = 新しく繋ぎ続けるか（1 = 50ms ごとに繋ぎ足す））。
# perl 自身の soft は広げる（daemon が受けない接続も perl 側の fd は残る）
hold_connections() {
  local n="$1" keep="${2:-0}"
  (
    ulimit -S -n 4096
    exec perl -MIO::Socket::INET -e '
      my ($port, $n, $keep) = @ARGV;
      my @s;
      my $i = 0;
      while (1) {
        if ($i < $n || $keep) {
          my $c = IO::Socket::INET->new(PeerAddr => "127.0.0.1", PeerPort => $port, Timeout => 2);
          push @s, $c if $c;
          $i++;
          last if $i > 3000;
        }
        select(undef, undef, undef, $i < $n ? 0.01 : 0.05);
        last if !$keep && $i >= $n;
      }
      sleep 600;
    ' "$PORT" "$n" "$keep"
  ) &
  HOLD_PID=$!
}

audit_lines() {
  grep -E "\"($(echo "$1" | sed 's/,/|/g'))\"" "$AUDIT" 2>/dev/null || true
}

# 回ごとの audit.log を証拠として控える（$1 = 回の名前）
save_audit() {
  command cp -f "$AUDIT" "$TMP/audit-$1.log" 2>/dev/null || true
}

# --- A. CLI から起きた daemon の soft の引き上げ ------------------------------------------
echo
echo "== A. CLI から起きた daemon の fd の soft（ulimit -S -n 256 の下で起こす）=="
: > "$AUDIT"
start_daemon 256
line="$(audit_lines daemon_fd_limit | tail -1)"
echo "    audit: $line"
at_launch="$(printf '%s' "$line" | perl -ne 'print $1 if /"soft_at_launch":(\d+)/')"
soft="$(printf '%s' "$line" | perl -ne 'print $1 if /"soft":(\d+)/')"
outcome="$(printf '%s' "$line" | perl -ne 'print $1 if /"outcome":"([a-z_]+)"/')"
if [ "$at_launch" = "256" ] && [ -n "$soft" ] && [ "$soft" -gt 256 ] && [ "$outcome" = "raised" ]; then
  pass "A. daemon は soft 256 で起き、${soft} へ引き上げた（outcome=${outcome}）"
else
  fail "A. soft の引き上げ（起動時 ${at_launch:-?} → ${soft:-?}・${outcome:-?}）"
fi
save_audit A
stop_daemon
wait_for 20 pid_gone "$DPID" || fail "A. daemon が止まらない"

# --- B. 修正後: EMFILE で降りず、接続を閉じると答える ---------------------------------------
echo
echo "== B. 修正後: soft ${NOFILE} の daemon の fd 表を接続で埋める =="
: > "$AUDIT"
# 待ち行列に残る接続ごとに EMFILE が起き（XNU は 1 本ずつ捨てる）張り直しが続くので、ここでは諦めるまでの
# 時間を長くして「張り直しの最中も降りない」を見る（諦めて降りる形は D で見る）
start_daemon "$NOFILE" TAKO_2359_LEGACY=1 TAKO_3060_GIVE_UP_MS=600000
hold_connections 120
if wait_for "$CAP_S" audit_has http_accept_rearm; then
  pass "B. accept の誤りで待ち受けを張り直した（PID ${DPID}）"
else
  fail "B. 張り直しの記録が出ない"
fi
audit_lines http_accept_rearm | sed -n '1,3p' | sed 's/^/    audit: /'
if pid_alive "$DPID" && [ "$("$CLI" remote status | jq -r .running)" = "true" ]; then
  pass "B. 誤りの最中も daemon は生きている（running: true）"
else
  fail "B. daemon が降りた"
fi
rearm_out="$(audit_lines http_accept_rearm)"
if grep -qE '"errno":"EMFILE"|"cause":"accept_thread_gone"' <<<"$rearm_out"; then
  pass "B. 張り直しの記録に原因（EMFILE / 受け入れのスレッドの消失）がある"
else
  fail "B. 張り直しの記録に原因が無い"
fi
stop_hold
if wait_for "$CAP_S" health_ok; then
  pass "B. 接続を閉じた後に /api/health が 200 を返した（同じポート ${PORT}）"
else
  fail "B. 接続を閉じても /api/health が答えない"
fi
if wait_for "$CAP_S" audit_has http_accept_recovered; then
  pass "B. 立ち直りを audit.log に残した"
else
  fail "B. http_accept_recovered が出ない"
fi
audit_lines http_accept_recovered | sed -n '1p' | sed 's/^/    audit: /'
token="$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.token" 2>/dev/null || true)"
# audit.log の全行に付く `exe`（書いた daemon の実行ファイル。#1049）は除いて、#3060 が足した欄だけを見る
recorded="$(audit_lines "http_accept_rearm,http_accept_recovered,http_accept_rearm_failed" | sed 's/"exe":"[^"]*"//')"
if [[ "$recorded" == *"$TMP"* ]] || { [ -n "$token" ] && [[ "$recorded" == *"$token"* ]]; }; then
  fail "B. 張り直しの記録にパス・トークンが載っている"
else
  pass "B. 張り直しの記録にパス・トークンを載せない"
fi
rearms_b="$(audit_lines http_accept_rearm | wc -l | tr -d ' ')"
# 張り直した回数（立ち直りの行の rearms）と、audit.log に届いた張り直しの行の数が一致する
# （fd 表が満杯の間も予備の fd を手放して書く。予備が無い形は 6 回中 2 行しか残らなかった）
rearms_said="$(audit_lines http_accept_recovered | perl -ne 'print "$1\n" if /"rearms":(\d+)/' | tail -1)"
if [ -n "$rearms_said" ] && [ "$rearms_b" = "$rearms_said" ]; then
  pass "B. 張り直した ${rearms_said} 回すべての理由が audit.log に届いた"
else
  fail "B. 張り直しの行 ${rearms_b} 本・張り直した回数 ${rearms_said:-?}（fd 表が満杯の間の行が消えた）"
fi
causes_b="$(audit_lines http_accept_rearm | perl -ne 'print "$1/" . ($2 // "-") . "\n" if /"cause":"([a-z_]+)","errno":(?:"([A-Z]+)"|null)/' | sort | uniq -c | tr -s ' ' | tr '\n' ' ')"
echo "    張り直しの原因の内訳: ${causes_b}"
save_audit B
stop_daemon
wait_for 20 pid_gone "$DPID" || fail "B. daemon が止まらない"

# --- C. A/B: 修正前の形は EMFILE で止まる ------------------------------------------------------
echo
echo "== C. A/B（TAKO_3060_LEGACY=1）: soft ${NOFILE} の daemon の fd 表を接続で埋める =="
: > "$AUDIT"
start_daemon "$NOFILE" TAKO_2359_LEGACY=1 TAKO_3060_LEGACY=1
hold_connections 120
# 修正前の止まり方は fd の空きの偶奇で 2 つに分かれる（どちらも Issue の症状）:
#   ・accept が EMFILE を返す → 全ワーカーが降りて daemon が終わる（根拠 1〜3）
#   ・accept の直後の tiny_http の try_clone が EMFILE で panic → 受け入れのスレッドが居なくなり、
#     PID は生きたまま何も受けない（根拠 5 と同じ形）
c_form=""
if wait_for 20 pid_gone "$DPID"; then
  c_form="accept の誤りで daemon が降りた"
fi
stop_hold
if [ -z "$c_form" ] && pid_alive "$DPID" && ! health_ok && ! health_ok; then
  c_form="受け入れのスレッドが居なくなり、PID は生きたまま /api/health に答えない"
fi
if [ -n "$c_form" ]; then
  pass "C. 修正前の形は止まる: ${c_form}（PID ${DPID}）"
else
  fail "C. 修正前の形なのに止まらない（再現していない）"
fi
if audit_has http_accept_rearm || audit_has daemon_serve_exit || [ -e "$TAKO_REMOTE_STATE_DIR/tako-remote.exit" ]; then
  fail "C. 修正前の形が理由を残している"
else
  pass "C. 修正前の形は理由を残さない（audit.log・降りた記録ともに無し）"
fi
save_audit C
# 「起動していた」の記録は残ったまま = 修正前は GUI を再起動するまで戻らない。後片付けに stop で消す
# （生きたまま答えない形の daemon もここで止める）
"$CLI" remote stop >/dev/null 2>&1 || true
wait_for 20 pid_gone "$DPID" || fail "C. daemon が止まらない"

# --- D. 諦めて降りた daemon を GUI の 2 秒の確認が起こし直す ---------------------------------
echo
echo "== D. 誤りが続いて諦めた daemon（TAKO_3060_GIVE_UP_MS=1500）を隔離 GUI が起こし直す =="
if [ ${#D_ENV[@]} -gt 0 ]; then echo "    D の daemon へ足す env: ${D_ENV[*]+${D_ENV[*]}}"; fi
: > "$AUDIT"
start_daemon "$NOFILE" TAKO_2359_LEGACY=1 TAKO_3060_GIVE_UP_MS=1500 ${D_ENV[@]+"${D_ENV[@]}"}
old_pid="$DPID"
hold_connections 120 1
# #3098: 降りた理由（daemon_serve_exit）を見てから、古い daemon のプロセスが消えるまで
GONE_SECS=""
if wait_for "$CAP_S" audit_has daemon_serve_exit; then
  measure_gone "$old_pid" "$EXIT_CAP_S" || true
fi
if pid_gone "$old_pid"; then
  pass "D. 誤りが続いた daemon は諦めて降りた（PID ${old_pid}）"
else
  fail "D. 諦めない（または降りた理由を書いた後もプロセスが残る）"
  /usr/sbin/lsof -nP -a -p "$old_pid" -iTCP -sTCP:LISTEN 2>/dev/null | sed 's/^/    lsof: /'
fi
if ! audit_has daemon_serve_exit; then
  fail "D. daemon_serve_exit が audit.log に出ない（古い daemon が消えるまでを測れない）"
elif [ -z "$GONE_SECS" ]; then
  fail "D. daemon_serve_exit を見てから ${EXIT_CAP_S} 秒たっても古い daemon（PID ${old_pid}）が残る"
elif secs_le "$GONE_SECS" 5; then
  pass "D. daemon_serve_exit を見てから古い daemon（PID ${old_pid}）が消えるまで ${GONE_SECS} 秒"
else
  fail "D. daemon_serve_exit を見てから古い daemon（PID ${old_pid}）が消えるまで ${GONE_SECS} 秒（5 秒を超えた）"
fi
stop_hold
save_audit D
audit_lines daemon_serve_exit | tail -1 | sed 's/^/    audit: /'
exit_out="$(audit_lines daemon_serve_exit)"
if [[ "$exit_out" == *'"reason":"accept_failed"'* ]]; then
  pass "D. 降りた理由（accept_failed）を audit.log に残した"
else
  fail "D. 降りた理由が audit.log に無い"
fi
if wait_for "$CAP_S" running_with_new_pid "$old_pid"; then
  status="$("$CLI" remote status)"
  pass "D. 隔離 GUI が daemon を起こし直した（PID $(printf '%s' "$status" | jq -r .pid)）"
  # #3083: last_autostart は GUI が起こし終えた後（spawn_daemon が返り、起動中の印 starting が消えた後）に
  # 書く記録なので、新しい PID が見えた直後の読みは前の回の記録を返しうる（注入はこの間を延ばす）。
  # 書かれるまで状態で待つ（上限 = 注入した遅れ + 20 秒）
  echo "    新しい PID が見えた直後の status.last_autostart: $(printf '%s' "$status" | jq -c '.last_autostart | if . then {result, reason} else null end')"
  reason_cap=$((RECORD_DELAY_MS / 1000 + 20))
  if wait_for "$reason_cap" autostart_reason_is recovered-exit; then
    status="$("$CLI" remote status)"
    echo "    status.last_exit: $(printf '%s' "$status" | jq -c '.last_exit | {reason, cause, errno, why, streak}')"
    echo "    status.last_autostart: $(printf '%s' "$status" | jq -c '.last_autostart | {result, reason}')"
    pass "D. 起こし直した理由（recovered-exit）を status に残した"
  else
    status="$("$CLI" remote status)"
    echo "    status.last_autostart: $(printf '%s' "$status" | jq -c '.last_autostart | if . then {result, reason} else null end')"
    fail "D. status の last_autostart.reason が ${reason_cap} 秒たっても recovered-exit にならない"
  fi
  if grep -q "daemon が自分で降りたので起こし直します" "$TAKO_DATA_DIR/persist.log" 2>/dev/null; then
    pass "D. persist.log に起こし直しの 1 行がある"
  else
    fail "D. persist.log に起こし直しの行が無い"
  fi
  PORT="$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.port")"
  BASE="http://127.0.0.1:$PORT"
  DPID="$(daemon_pid)"
  if wait_for 20 health_ok; then
    pass "D. 起こし直した daemon が /api/health に答える"
  else
    fail "D. 起こし直した daemon が答えない"
  fi
else
  fail "D. GUI が daemon を起こし直さない（${CAP_S} 秒）"
fi

# --- E. tako remote stop で止めた daemon は起こし直さない ------------------------------------
echo
echo "== E. tako remote stop の後は起こし直さない =="
if [ -n "$(daemon_pid)" ]; then
  stopped_pid="$(daemon_pid)"
  "$CLI" remote stop >/dev/null 2>&1 || true
  wait_for 20 pid_gone "$stopped_pid" || fail "E. daemon が止まらない"
  # 起こさないことは時間の窓で見るしかない: GUI の確認 2 秒 + 起こし直しの最初の待ち 2 秒 + 余裕
  sleep 10
  if [ "$("$CLI" remote status | jq -r .running)" = "false" ]; then
    pass "E. stop の後 10 秒、daemon は止まったまま（起こし直さない）"
  else
    fail "E. stop したのに起こし直した"
  fi
else
  echo "  （D で起こし直せなかったので飛ばす）"
fi

echo
echo "=== まとめ ==="
echo "B の張り直し: ${rearms_b:-0} 行"
if [ -n "${TAKO_3060_EVIDENCE_DIR:-}" ]; then
  mkdir -p "$TAKO_3060_EVIDENCE_DIR"
  command cp -f "$AUDIT" "$TAKO_3060_EVIDENCE_DIR/audit-last.log" 2>/dev/null || true
  for f in "$TMP"/audit-*.log; do
    [ -f "$f" ] && command cp -f "$f" "$TAKO_3060_EVIDENCE_DIR/"
  done
  grep "リモート自動復帰" "$TAKO_DATA_DIR/persist.log" > "$TAKO_3060_EVIDENCE_DIR/persist-autostart.log" 2>/dev/null || true
fi
echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
