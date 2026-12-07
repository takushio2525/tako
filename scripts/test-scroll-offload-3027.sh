#!/usr/bin/env bash
# test-scroll-offload-3027.sh — #3027: 器のペインへの `tako scroll` / MCP `tako_scroll_pane` が GUI を止めないことの実経路テスト
#
# 器あり（`TAKO_PERSIST=1`・隔離ソケット）の隔離 GUI に、器の問い合わせが返らない状態でスクロールを投げ、
# 答えを待っている間に別の IPC（`tako list`）が待たされるかと、perf.log の
# `メインスレッド専有: dispatch:Scroll` の有無を段ごとに見る（番号は依頼の受け入れ条件）:
#   1. 返らない `history_state`（`display-message … #{mouse_sgr_flag}`）と返らない `list-panes`（`pane_facts` の
#      `#{pane_tty}`）の 2 つ × MCP / CLI。修正後は `tako list` がすぐ返り、perf.log に専有が出ない。
#      修正前（`TAKO_3027_LEGACY=1` と、PRE_DIR で渡した修正前の木のバイナリ）は待たされる
#      （`history_state` は上限 5 秒・`list-panes` は上限なし = こちらで偽物を落とすまで）
#   2. 返る器で、スクロールの応答の JSON と、そのあと `--delta 0` で読み戻した位置（画面が使う位置）が修正前と一致する
#      （delta の正負・先頭と末尾を越える値・`--to`・器なしのペイン）
#   3. 境界: 続けて投げた 3 本（問い合わせの遅さを逆順にして、background の終わる順を受付と逆にする）が受付順に
#      着地する / 問い合わせの最中にペインを閉じても panic・ハングせず理由つきで返る
#
# 段（PHASES。既定は `gui legacy`、PRE_DIR を渡すと `pre` も）:
#   gui    = 今の木のバイナリ（修正後）
#   legacy = 今の木のバイナリ + `TAKO_3027_LEGACY=1`（修正前の同期の形）
#   pre    = PRE_DIR の木（修正前の origin/main を別 worktree で建てたもの）の target/debug のバイナリ
#
# 器（tmux）は本物を隔離ソケットで使い、`TAKO_TMUX_BIN` の包みが問い合わせの形を見て止まる / 遅れる。
# 包みは `-L` / `-S` の無い呼び出し（既定サーバー = 利用者の tmux）には「サーバーが無い」と答え、本物の既定サーバーへ
# 触らない。**本番の tako にも利用者の設定にも触らない**: data / discovery / HOME は mktemp 配下。GUI と CLI は砂場
# （一時 HOME・ログインシェルにしない SHELL）で動かす。落とすのは自分で起こした pid だけ。窓は常設の仮想ディスプレイ
# （tako-vd）へ出る。
#
# CI には登録しない（GUI が要る）。CI 側の担保は単体テスト（dispatch.rs の `issue3027_*`）と番犬
# （`crates/tako-control/tests/issue3027_scroll_offload_watchdog.rs`）。
#
# 使い方: bash scripts/test-scroll-offload-3027.sh
#         PRE_DIR=<修正前の木> PHASES="gui legacy pre" bash scripts/test-scroll-offload-3027.sh
set -uo pipefail
# 人が読む出力は表示言語に従う（#2365）。判定は日本語の字面なので日本語表示へ固定する
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  CLAUDE_CODE_PLUGIN_DIRS TAKO_CLI TAKO_3027_LEGACY TAKO_IPC_TIMEOUT_SECS TAKO_PERF_LOG CLAUDE_CONFIG_DIR \
  TAKO_TMUX_BIN TAKO_TMUX_SOCKET TAKO_OFFLOAD TAKO_1979_LEGACY
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PRE_DIR="${PRE_DIR:-}"
if [ -n "$PRE_DIR" ]; then
  PHASES="${PHASES:-gui legacy pre}"
else
  PHASES="${PHASES:-gui legacy}"
fi
PASS=0
FAIL=0
UNMEASURED=0

pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
unmeasured() { UNMEASURED=$((UNMEASURED + 1)); echo "  [未実測] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}
now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }

TMP="$(mktemp -d /tmp/tako-3027-XXXXXX)"
APP_PID=""
MCP_PID=""
SOCKETS=""
FAKE_DIR="$TMP/fake"

# 包みが止まった（自分で pid を書いた）ものだけを落とす
kill_fakes() {
  local f
  for f in "$FAKE_DIR/pids"/*; do
    [ -f "$f" ] || continue
    kill -KILL "${f##*/}" >/dev/null 2>&1 || true
    rm -f "$f"
  done
}
cleanup() {
  rm -f "${FAKE_DIR:?}"/hang-* "${FAKE_DIR:?}"/delays
  kill_fakes
  [ -n "$MCP_PID" ] && kill -KILL "$MCP_PID" >/dev/null 2>&1
  stop_isolated_gui "$APP_PID"
  local s
  # 器はソケットファイルまで消す（#2399）
  for s in $SOCKETS; do tmux_socket_kill "$s"; done
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "器のペインのスクロールを background で答えるかの実経路テスト（#3027）"

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/tmux-socket.sh
. "$REPO_ROOT/scripts/lib/tmux-socket.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
CUR_TAKO_BIN="$TAKO_BIN"
CUR_APP_BIN="$APP_BIN"
caffeinate -d -u -w $$ >/dev/null 2>&1 &

REAL_TMUX="$(command -v tmux || true)"
if [ -z "$REAL_TMUX" ]; then
  unmeasured "tmux が無い（器のペインを作れない）"
  exit 1
fi
HOME_DIR="$TMP/home"
mkdir -p "$HOME_DIR" "$TMP/stubs" "$FAKE_DIR/pids" "$TMP/out"

# 器の tmux の包み。止める / 遅らせるのは問い合わせの形で選ぶ:
#   hang-history … `history_state`（`#{mouse_sgr_flag}` を含む書式）を返さない
#   hang-facts   … `pane_facts`（`#{pane_tty}` を含む書式）を返さない
#   delays       … `history_state` を呼ばれた順に「1 行目の秒数」だけ遅らせる（使った行は消す。空なら遅らせない）
# 呼ばれた順と終わった時刻を calls.log へ残す（順序の境界で「background の終わる順が受付と逆だった」を確かめる）
cat > "$TMP/stubs/tmux-wrap" <<SH
#!/bin/sh
# 版の確かめ（tako が TAKO_TMUX_BIN を採る前に聞く）は本物へ
[ "\$1" = "-V" ] && exec "$REAL_TMUX" -V
kind=""
socketed=""
for a in "\$@"; do
  case "\$a" in
    -L | -S) socketed=1 ;;
    *'#{mouse_sgr_flag}'*) kind=history ;;
    *'#{pane_tty}'*) kind=facts ;;
  esac
done
# 既定サーバー（利用者の tmux）には触らない
if [ -z "\$socketed" ]; then
  echo "no server running on (fake #3027)" >&2
  exit 1
fi
hang() { : > "\$FAKE_DIR/pids/\$\$"; exec /bin/sleep 600; }
case "\$kind" in
  history)
    [ -e "\$FAKE_DIR/hang-history" ] && hang
    if [ -s "\$FAKE_DIR/delays" ]; then
      # 1 行ずつ取る（mkdir の錠で 2 本が同じ行を取らない）
      while ! mkdir "\$FAKE_DIR/delays.lock" 2>/dev/null; do /bin/sleep 0.01; done
      d="\$(/usr/bin/head -n 1 "\$FAKE_DIR/delays")"
      /usr/bin/tail -n +2 "\$FAKE_DIR/delays" > "\$FAKE_DIR/delays.tmp"
      /bin/mv -f "\$FAKE_DIR/delays.tmp" "\$FAKE_DIR/delays"
      n="\$(/usr/bin/wc -l < "\$FAKE_DIR/history.count" 2>/dev/null || echo 0)"
      echo x >> "\$FAKE_DIR/history.count"
      rmdir "\$FAKE_DIR/delays.lock"
      n=\$((n + 1))
      echo "start \$n \$d" >> "\$FAKE_DIR/calls.log"
      [ -n "\$d" ] && /bin/sleep "\$d"
      "$REAL_TMUX" "\$@"
      rc=\$?
      echo "end \$n" >> "\$FAKE_DIR/calls.log"
      exit \$rc
    fi
    ;;
  facts)
    [ -e "\$FAKE_DIR/hang-facts" ] && hang
    ;;
esac
exec "$REAL_TMUX" "\$@"
SH
printf '#!/bin/sh\nif [ "$1" = "-l" ]; then shift; fi\nexec /bin/sh "$@"\n' > "$TMP/stubs/isosh"
# 実行権は空打ちの補助が付ける（素の chmod にしない = #2222 / #2228）
fake_exec_warm "$TMP/stubs/tmux-wrap" "$TMP/stubs/isosh" || exit 1
SANDBOX_PATH="/usr/bin:/bin:/usr/sbin:/sbin"

# 砂場の env（GUI と CLI で同じ）
sandbox_env() {
  echo "HOME=$HOME_DIR" "SHELL=$TMP/stubs/isosh" "TAKO_ISOLATED=1" "PATH=$SANDBOX_PATH" "FAKE_DIR=$FAKE_DIR" \
    "TAKO_TMUX_BIN=$TMP/stubs/tmux-wrap"
}

# 印を置き直す（前の要求の偽物と pid の記録は先に片付ける）
set_flags() {
  rm -f "${FAKE_DIR:?}"/hang-* "${FAKE_DIR:?}"/delays
  kill_fakes
  local name
  for name in "$@"; do : > "$FAKE_DIR/$name"; done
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

# MCP の tools/call を背景で起こす（`mcp_wait` で終わりを待つ）。
#   mcp_start <ツール> <引数の JSON> <名前>
mcp_start() {
  printf '%s\n' \
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3027","version":"0"}}}' \
    "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" \
    > "$TMP/mcp-$3.jsonl"
  MCP_NAME="$3"
  MCP_T0="$(now_ms)"
  # shellcheck disable=SC2046
  env $(sandbox_env) TAKO_SOCKET="$(gui_socket)" TAKO_TOKEN="$(cat "$TAKO_DATA_DIR/token")" \
    "$TAKO_BIN" mcp serve < "$TMP/mcp-$3.jsonl" > "$TMP/out/$3-raw.out" 2> "$TMP/out/$3.err" &
  MCP_PID=$!
}
# 背景の MCP の終わりを LIMIT 秒まで待つ。結果: MCP_HUNG・MCP_ELAPSED。本文は $TMP/out/<名前>.out
mcp_wait() {
  local limit="$1"
  MCP_HUNG=0
  while kill -0 "$MCP_PID" 2>/dev/null; do
    if [ $(($(now_ms) - MCP_T0)) -ge $((limit * 1000)) ]; then
      MCP_HUNG=1
      kill -KILL "$MCP_PID" 2>/dev/null
      break
    fi
    sleep 0.05
  done
  wait "$MCP_PID" 2>/dev/null
  MCP_PID=""
  MCP_ELAPSED="$(awk -v ms=$(($(now_ms) - MCP_T0)) 'BEGIN { printf "%.1f", ms / 1000 }')"
  # tools/call（id 2）の本文だけを取り出す
  perl -MJSON::PP -ne '
    my $m = eval { JSON::PP->new->utf8->decode($_) } or next;
    next unless defined $m->{id} && $m->{id} == 2;
    binmode STDOUT, ":utf8";
    for my $c (@{ $m->{result}{content} || [] }) { print $c->{text}, "\n" if $c->{type} eq "text" }
    last;' "$TMP/out/$MCP_NAME-raw.out" > "$TMP/out/$MCP_NAME.out"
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
# JSON を正規化した 1 行（JSON でなければ中身そのまま）
canon() {
  perl -MJSON::PP -e '
    local $/; my $t = <STDIN>;
    my $j = eval { JSON::PP->new->utf8->decode($t) };
    if ($j) { print JSON::PP->new->canonical->encode($j), "\n" } else { $t =~ s/\s+$//; print "$t\n" }' < "$1"
}

# perf.log の「メインスレッド専有: dispatch:<要求> が Nms」の最大の N（無ければ 0）
perf_hold_ms() {
  local log="$TAKO_DATA_DIR/perf.log"
  [ -f "$log" ] || { echo 0; return; }
  perl -ne 'BEGIN { $m = 0 } $m = $1 if /メインスレッド専有: dispatch:'"$1"' が (\d+)ms/ && $1 > $m; END { print "$m\n" }' "$log"
}

start_app() {
  local name="$1" persist="$2"
  shift 2
  use_dirs "$name"
  local socket="t3027-$name-$$"
  SOCKETS="$SOCKETS $socket"
  local rc=0
  # shellcheck disable=SC2046
  launch_isolated_gui "$TMP/app-${name}.log" $(sandbox_env) TAKO_PERSIST="$persist" TAKO_TMUX_SOCKET="$socket" \
    ${@+"$@"} || rc=$?
  if [ "$rc" -ne 0 ]; then
    unmeasured "GUI を立てられない（終了コード ${rc}。tako-vd が無い / 蓋が閉じている）: 未実測"
    return 1
  fi
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$TMP/app-${name}.log" || return 1
}
stop_app() {
  set_flags
  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

# 包みが止まった（GUI が問い合わせを起こした）のを状態で待つ（上限 20 秒）
wait_fake_started() {
  local i f
  for i in $(seq 1 400); do
    for f in "$FAKE_DIR/pids"/*; do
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
    fail "$label: 20 秒待っても包みが止まらない（GUI が問い合わせを起こしていない）"
    return
  fi
  local saved_pid="${CASE_PID:-}" saved_t0="${CASE_T0:-}"
  run_case "list-$label" "$limit" -- list
  CASE_PID="$saved_pid"
  CASE_T0="$saved_t0"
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
      if [ "$HUNG" = 1 ] || awk -v e="$ELAPSED" 'BEGIN { exit !(e >= 2.0) }'; then
        pass "$label: tako list が問い合わせの終わりまで待たされる（${ELAPSED} 秒・HUNG=$HUNG = GUI が止まっている）"
      else
        fail "$label: tako list がすぐ返った（${ELAPSED} 秒。修正前なのに止まっていない）"
      fi
      ;;
  esac
}

# 最初のタブの最初のペインの ID
first_pane() {
  run_case "$1" 30 -- list
  jf tabs/0/panes/0/id < "$TMP/out/$1.out"
}

# ペインの画面に `want` が出るまで待つ（上限 20 秒）
wait_screen() {
  local pane="$1" want="$2" name="$3" i
  for i in $(seq 1 100); do
    run_case "$name" 10 -- read --pane "$pane" --lines 400
    grep -q "$want" "$TMP/out/$name.out" 2>/dev/null && return 0
    sleep 0.2
  done
  return 1
}

# 新しいペインを分ける（器のペインは起動直後の `pane_facts` の問い合わせが済むまで待つ）
new_pane() {
  local from="$1" name="$2" pane
  run_case "$name" 30 -- split --pane "$from" --down
  # `tako split` は新しいペインの ID だけを出す
  pane="$(tr -d '[:space:]' < "$TMP/out/$name.out")"
  wait_screen "$pane" '\$' "$name-ready" || true
  # 起動直後の `pane_facts` の繰り返し（250ms 刻み）が tty と pid を取り終える間
  sleep 1.5
  echo "$pane"
}

# 2. 返る器で応答と読み戻しの位置（`ops` の順に投げ、各応答と `--delta 0` の読み戻しを 1 行ずつ残す）
SCROLL_OPS="--delta=3 --delta=-1 --delta=100000 --delta=-100000 --to=50 --to=999999 --delta=7 --to=0"
equivalence_run() {
  local phase="$1" pane="$2" kind="$3" i=0 op arg
  : > "$TMP/out/$phase-$kind-eq.txt"
  for op in $SCROLL_OPS; do
    i=$((i + 1))
    arg="${op#*=}"
    run_case "$phase-$kind-eq-$i" 30 -- scroll --pane "$pane" "${op%%=*}" "$arg"
    echo "$op $(canon "$TMP/out/$phase-$kind-eq-$i.out")" >> "$TMP/out/$phase-$kind-eq.txt"
    run_case "$phase-$kind-eq-$i-rb" 30 -- scroll --pane "$pane" --delta 0
    echo "  読み戻し $(canon "$TMP/out/$phase-$kind-eq-$i-rb.out")" >> "$TMP/out/$phase-$kind-eq.txt"
  done
  # MCP も同じ答え（同じ dispatch）
  mcp_call_sync tako_scroll_pane "{\"pane\":$pane,\"delta\":4}" "$phase-$kind-eq-mcp"
  echo "mcp delta=4 $(canon "$TMP/out/$phase-$kind-eq-mcp.out")" >> "$TMP/out/$phase-$kind-eq.txt"
  run_case "$phase-$kind-eq-reset" 30 -- scroll --pane "$pane" --to 0
  sed 's/^/    /' "$TMP/out/$phase-$kind-eq.txt"
}
mcp_call_sync() {
  mcp_start "$1" "$2" "$3"
  mcp_wait 30
}

# 1. 返らない history_state（MCP と CLI）
hang_history() {
  local phase="$1" expect="$2" pane="$3"
  set_flags hang-history
  mcp_start tako_scroll_pane "{\"pane\":$pane,\"delta\":-3}" "$phase-hist-mcp"
  list_during "${phase}・返らない history_state（MCP）" "$expect" 15
  mcp_wait 30
  echo "    MCP の応答: ${MCP_ELAPSED} 秒・$(canon "$TMP/out/$phase-hist-mcp.out")"
  check_eq "$phase: 返らない history_state: 上限で MCP が返る" "0" "$MCP_HUNG"

  set_flags hang-history
  case_start "$phase-hist-cli" -- scroll --pane "$pane" --delta 2
  local cli_pid="$CASE_PID" cli_t0="$CASE_T0"
  list_during "${phase}・返らない history_state（CLI）" "$expect" 15
  case_wait 30 "$cli_pid" "$cli_t0"
  echo "    CLI の応答: ${ELAPSED} 秒・RC=${RC}・$(canon "$TMP/out/$phase-hist-cli.out")"
  check_eq "$phase: 返らない history_state: 上限で CLI が返る" "0" "$HUNG"
  set_flags
}

# 1. 返らない list-panes（`pane_facts`。対象の解決が要る = まだスクロールしていないペインで）
hang_facts() {
  local phase="$1" expect="$2" pane="$3" via="$4" t0 waited
  set_flags hang-facts
  t0="$(now_ms)"
  if [ "$via" = mcp ]; then
    mcp_start tako_scroll_pane "{\"pane\":$pane,\"delta\":3}" "$phase-facts-mcp"
  else
    case_start "$phase-facts-cli" -- scroll --pane "$pane" --delta 3
  fi
  local req_pid
  if [ "$via" = mcp ]; then req_pid="$MCP_PID"; else req_pid="$CASE_PID"; fi
  local cli_t0="${CASE_T0:-}"
  list_during "${phase}・返らない list-panes（${via}）" "$expect" 12
  # 修正前は上限が無いので、包みを落とすまで返らない。要求から 15 秒たっても返らなければ落とし、その秒数を残す
  FACTS_CUT=""
  while kill -0 "$req_pid" 2>/dev/null && [ $(($(now_ms) - t0)) -lt 15000 ]; do
    sleep 0.1
  done
  if kill -0 "$req_pid" 2>/dev/null; then
    waited="$(awk -v ms=$(($(now_ms) - t0)) 'BEGIN { printf "%.1f", ms / 1000 }')"
    FACTS_CUT="$waited"
    echo "    ${via}: ${waited} 秒たっても返らない（上限なし）→ 包みを落とす"
    kill_fakes
  fi
  if [ "$via" = mcp ]; then
    mcp_wait 30
    echo "    MCP の応答: 要求から ${MCP_ELAPSED} 秒（HUNG=${MCP_HUNG}）・$(canon "$TMP/out/$phase-facts-mcp.out")"
    FACTS_HUNG="$MCP_HUNG"
  else
    case_wait 30 "$req_pid" "$cli_t0"
    echo "    CLI の応答: 要求から ${ELAPSED} 秒（HUNG=${HUNG}）・$(canon "$TMP/out/$phase-facts-cli.out")"
    FACTS_HUNG="$HUNG"
  fi
  if [ "$expect" = fast ]; then
    check_eq "$phase: 返らない list-panes（${via}）: 包みを落とさずに上限で返る" "" "$FACTS_CUT"
  elif [ -n "$FACTS_CUT" ]; then
    pass "$phase: 返らない list-panes（${via}）: 上限が無く ${FACTS_CUT} 秒たっても返らない（包みを落とすまで GUI が止まる）"
  else
    fail "$phase: 返らない list-panes（${via}）: 修正前なのに 15 秒の内に返った"
  fi
  set_flags
  # 包みを落とした後に GUI が戻ること
  run_case "$phase-facts-$via-after" 20 -- list
  check_eq "$phase: 返らない list-panes（${via}）の後も GUI が答える" "0" "$HUNG"
}

# 3. 続けて投げた 3 本が受付順に着地する（問い合わせの遅さを逆順 = 2 / 1 / 0 秒にして、background の終わる順を
# 受付と逆にする）。受付順なら A=--to 20 → 20・B=+5 → 25・C=-3 → 22（逆順なら C=0・B=5・A=20）
ordering() {
  local phase="$1" pane="$2"
  run_case "$phase-ord-reset" 30 -- scroll --pane "$pane" --to 0
  set_flags
  rm -f "${FAKE_DIR:?}/calls.log" "${FAKE_DIR:?}/history.count"
  printf '2\n1\n0\n' > "$FAKE_DIR/delays"
  case_start "$phase-ord-a" -- scroll --pane "$pane" --to 20
  local pa="$CASE_PID" ta="$CASE_T0"
  sleep 0.3
  case_start "$phase-ord-b" -- scroll --pane "$pane" --delta 5
  local pb="$CASE_PID" tb="$CASE_T0"
  sleep 0.3
  case_start "$phase-ord-c" -- scroll --pane "$pane" --delta -3
  local pc="$CASE_PID" tc="$CASE_T0"
  case_wait 30 "$pa" "$ta"
  case_wait 30 "$pb" "$tb"
  case_wait 30 "$pc" "$tc"
  rm -f "${FAKE_DIR:?}/delays"
  local a b c rb
  a="$(jf offset < "$TMP/out/$phase-ord-a.out")"
  b="$(jf offset < "$TMP/out/$phase-ord-b.out")"
  c="$(jf offset < "$TMP/out/$phase-ord-c.out")"
  run_case "$phase-ord-rb" 30 -- scroll --pane "$pane" --delta 0
  rb="$(jf offset < "$TMP/out/$phase-ord-rb.out")"
  echo "    応答: A(--to 20)=${a} B(+5)=${b} C(-3)=${c} / 読み戻し=${rb}"
  echo "    包みの記録: $(cat "$FAKE_DIR/calls.log" 2>/dev/null | tr '\n' ' ')"
  check_eq "$phase: 続けて投げた 3 本が受付順に着地する（A / B / C / 読み戻し）" "20/25/22/22" "$a/$b/$c/$rb"
  # 終わる順が受付と逆だった（= 順序づけが試された）ことを包みの記録で確かめる（修正後の段だけ意味がある）
  if [ "$phase" = gui ]; then
    local end1 end3
    end1="$(grep -n '^end 1$' "$FAKE_DIR/calls.log" | cut -d: -f1)"
    end3="$(grep -n '^end 3$' "$FAKE_DIR/calls.log" | cut -d: -f1)"
    if [ -n "$end1" ] && [ -n "$end3" ] && [ "$end3" -lt "$end1" ]; then
      pass "$phase: 3 本目の問い合わせが 1 本目より先に終わった（background の終わる順は受付と逆）"
    else
      fail "$phase: 問い合わせの終わる順が受付と逆にならなかった（順序の境界を試せていない: end1=${end1:-無} end3=${end3:-無}）"
    fi
  fi
}

# 3. 問い合わせの最中にペインを閉じる
close_during() {
  local phase="$1" expect="$2" pane="$3"
  set_flags hang-history
  mcp_start tako_scroll_pane "{\"pane\":$pane,\"delta\":3}" "$phase-close-mcp"
  if ! wait_fake_started; then
    fail "$phase: 閉じる境界: 包みが止まらない"
    return
  fi
  run_case "$phase-close" 20 -- close --pane "$pane" --force
  echo "    問い合わせの最中の close: ${ELAPSED} 秒（HUNG=${HUNG}・RC=${RC}）"
  if [ "$expect" = fast ]; then
    if [ "$HUNG" = 0 ] && awk -v e="$ELAPSED" 'BEGIN { exit !(e < 1.5) }'; then
      pass "$phase: 問い合わせの最中も close がすぐ通る（${ELAPSED} 秒）"
    else
      fail "$phase: 問い合わせの最中の close が待たされた（${ELAPSED} 秒）"
    fi
  fi
  mcp_wait 30
  echo "    スクロールの応答: ${MCP_ELAPSED} 秒（HUNG=${MCP_HUNG}）・$(canon "$TMP/out/$phase-close-mcp.out")"
  check_eq "$phase: 閉じたペインのスクロールも上限の内に返る（ハングしない）" "0" "$MCP_HUNG"
  if [ "$expect" = fast ]; then
    if grep -q "見つからない\|not found" "$TMP/out/$phase-close-mcp.out"; then
      pass "$phase: 閉じたペインのスクロールは理由つきで断る"
    else
      fail "$phase: 閉じたペインのスクロールの応答に理由が無い: $(head -c 300 "$TMP/out/$phase-close-mcp.out")"
    fi
  fi
  set_flags
  run_case "$phase-close-after" 20 -- list
  check_eq "$phase: 閉じた後も GUI が答える" "0" "$HUNG"
  if grep -q "panicked" "$TMP/app-${phase}.log" 2>/dev/null; then
    fail "$phase: GUI のログに panic がある: $(grep -m1 panicked "$TMP/app-${phase}.log")"
  else
    pass "$phase: GUI のログに panic が無い"
  fi
}

# 器なしのペイン（`TAKO_PERSIST=0`）の同値
direct_phase() {
  local phase="$1" name="$1-direct" pane
  start_app "$name" 0 ${PHASE_ENV[@]+"${PHASE_ENV[@]}"} || return 0
  pane="$(first_pane "$name-list0")"
  run_case "$name-seq" 30 -- send --pane "$pane" "seq 1 300"
  wait_screen "$pane" '^300' "$name-seq-wait" || fail "$name: seq の出力が画面に出ない"
  equivalence_run "$phase" "$pane" direct
  stop_app
}

run_phase() {
  local phase="$1" expect pane p_facts_mcp p_facts_cli p_close
  echo "== 段: ${phase} =="
  PHASE_ENV=()
  case "$phase" in
    gui)
      expect=fast
      TAKO_BIN="$CUR_TAKO_BIN"
      APP_BIN="$CUR_APP_BIN"
      ;;
    legacy)
      expect=blocked
      TAKO_BIN="$CUR_TAKO_BIN"
      APP_BIN="$CUR_APP_BIN"
      PHASE_ENV=(TAKO_3027_LEGACY=1)
      ;;
    pre)
      expect=blocked
      # 置き場の相対パスはヘルパの 1 か所（ISOLATED_GUI_*_REL）を通す（#1490）
      TAKO_BIN="$PRE_DIR/$ISOLATED_GUI_CLI_REL"
      APP_BIN="$PRE_DIR/$ISOLATED_GUI_APP_REL"
      if [ ! -x "$TAKO_BIN" ] || [ ! -x "$APP_BIN" ]; then
        unmeasured "pre: 修正前のバイナリが無い（${TAKO_BIN} / ${APP_BIN}。PRE_DIR の木で先に cargo build -p tako-cli -p tako-app）"
        return 0
      fi
      ;;
    *)
      fail "知らない段: ${phase}"
      return 0
      ;;
  esac
  start_app "$phase" 1 ${PHASE_ENV[@]+"${PHASE_ENV[@]}"} || return 0
  pane="$(first_pane "$phase-list0")"
  echo "  器のペイン: ${pane}"
  run_case "$phase-seq" 30 -- send --pane "$pane" "seq 1 300"
  wait_screen "$pane" '^300' "$phase-seq-wait" || fail "$phase: seq の出力が画面に出ない"
  # 対象の解決が要る（まだスクロールしていない）ペインを先に分けておく
  p_facts_mcp="$(new_pane "$pane" "$phase-split-fm")"
  p_facts_cli="$(new_pane "$pane" "$phase-split-fc")"
  p_close="$(new_pane "$pane" "$phase-split-cl")"
  echo "  分けたペイン: list-panes（MCP）=${p_facts_mcp}・list-panes（CLI）=${p_facts_cli}・close=${p_close}"

  # 2. 同値
  equivalence_run "$phase" "$pane" backend
  # 1. 返らない history_state
  hang_history "$phase" "$expect" "$pane"
  local hold
  hold="$(perf_hold_ms Scroll)"
  echo "    perf.log の dispatch:Scroll の専有: ${hold}ms"
  if [ "$expect" = fast ]; then
    check_eq "$phase: perf.log に dispatch:Scroll の専有が出ない" "0" "$hold"
  elif [ "$hold" -ge 4000 ]; then
    pass "$phase: perf.log に dispatch:Scroll の専有が出る（${hold}ms）"
  else
    fail "$phase: perf.log に dispatch:Scroll の専有が出ない（${hold}ms。修正前なのに）"
  fi
  # 1. 返らない list-panes
  hang_facts "$phase" "$expect" "$p_facts_mcp" mcp
  check_eq "$phase: 返らない list-panes（MCP）: 応答が返る" "0" "$FACTS_HUNG"
  hang_facts "$phase" "$expect" "$p_facts_cli" cli
  check_eq "$phase: 返らない list-panes（CLI）: 応答が返る" "0" "$FACTS_HUNG"
  # 3. 順序と close
  ordering "$phase" "$pane"
  close_during "$phase" "$expect" "$p_close"
  stop_app
  # 器なしのペイン（修正後と修正前の木で比べる。A/B の env は器なしの経路に効かない）
  case "$phase" in
    gui | pre) direct_phase "$phase" ;;
  esac
}

for phase in $PHASES; do
  run_phase "$phase"
done

# 2. 段の間の同値（修正後 = gui を、修正前の形 = legacy / pre と突き合わせる）
compare_eq() {
  local a="$1" b="$2" kind="$3"
  [ -f "$TMP/out/$a-$kind-eq.txt" ] && [ -f "$TMP/out/$b-$kind-eq.txt" ] || return 0
  if cmp -s "$TMP/out/$a-$kind-eq.txt" "$TMP/out/$b-$kind-eq.txt"; then
    pass "同値（${kind}）: ${a} と ${b} の応答と読み戻しが一致する"
  else
    fail "同値（${kind}）: ${a} と ${b} の応答が違う"
    diff "$TMP/out/$a-$kind-eq.txt" "$TMP/out/$b-$kind-eq.txt" | sed 's/^/    /'
  fi
}
echo "== 段の間の同値 =="
compare_eq gui legacy backend
compare_eq gui pre backend
compare_eq gui pre direct

echo
echo "結果: PASS $PASS / FAIL $FAIL / 未実測 $UNMEASURED"
[ "$FAIL" -eq 0 ] || exit 1
[ "$UNMEASURED" -eq 0 ] || exit 4
tako_exit 0
