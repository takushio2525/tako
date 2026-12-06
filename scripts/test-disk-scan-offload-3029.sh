#!/usr/bin/env bash
# test-disk-scan-offload-3029.sh — MCP `tako_test_residue` / `tako_migrate` と `tako logs list`（MCP `tako_logs`）が
# GUI のメインスレッドでディスクを走査・削除しないかの実経路テスト（#3029）
#
# 隔離 GUI（`TAKO_ISOLATED=1`）の置き場へ合成データを置き、要求の最中に別の IPC（`tako list`）が待たされるかと、
# perf.log の `メインスレッド専有: dispatch:<要求>` の有無を測る（負荷は作らない。遅さは置いたデータの量だけ）:
#   - 残骸: GUI の TMPDIR（砂場）へ死んだ pid の `tako-test-scratch-<pid>` を 30 dir × 500 ファイル（= 15,000 ファイル）
#   - ペインログ: `TAKO_PANE_LOG_DIR`（砂場）へ 10,600 本 × 6 KB
#   - 移行: プロファイル 100 件（最新形式）+ sessions.yaml 約 455 KB
#   ① 要求の最中の `tako list` の往復の最大と perf.log の専有（修正後は出ない / A/B と修正前のバイナリは出る）
#   ② 応答と削除・移行の結果が修正前（A/B・修正前のバイナリ）と同じ（置き場のパスと GUI 自身の置き場は揃えて比べる）
#   ③ 境界: apply を 2 本同時 + その最中に新しい残骸（死んだ pid と生きた pid）ができる・migrate run を 2 本同時
#      （移行は 1 回だけ・退避は 1 件ずつ）・閉じたペイン / 会話 ID でのログの読み・読む対象の無い read の断り
#   修正前のバイナリ（`TAKO_3029_PRE_BIN_DIR=<dir>` に tako と tako-app）を渡すと、その回も並べる
#
# **本番の GUI / tmux / data dir / TMPDIR / ペインログには一切触らない**（置き場は mktemp 配下。GUI の HOME・TMPDIR・
# ペインログ・オーケストレーターの置き場も一時 dir）。残骸の名前の pid は `ps -p` で居ないと確かめた pid だけを使う。
# 窓は仮想ディスプレイ（tako-vd）へ出す。落とすのは自分で起こした GUI だけ。
#
# 使い方: bash scripts/test-disk-scan-offload-3029.sh
#   証拠は TAKO_3029_EVIDENCE_DIR=<dir> へ写す。量は TAKO_3029_RESIDUE_DIRS / TAKO_3029_RESIDUE_FILES /
#   TAKO_3029_LOG_FILES / TAKO_3029_PROFILES で変えられる。ONLY=pre|new|legacy で回を選ぶ（既定は全部）
set -uo pipefail

# 本番 tako のペインから回しても CLI が本番の GUI へ繋がないよう、本番が配る env を落とす（#1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL TMUX TAKO_3029_LEGACY TAKO_OFFLOAD
unset TAKO_ORCHESTRATOR_ROLE TAKO_PERF_VERBOSE TAKO_PANE_LOG_DIR TAKO_SESSIONS_FILE
# 判定は日本語の字面なので表示言語を固定する（#2365）
export TAKO_LANG=ja

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ONLY="${ONLY:-}"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}
check_lt() {
  if [ "$3" -lt "$2" ]; then pass "$1（${3}）"; else fail "$1（${2} 未満のはずが ${3}）"; fi
}
check_ge() {
  if [ "$3" -ge "$2" ]; then pass "$1（${3}）"; else fail "$1（${2} 以上のはずが ${3}）"; fi
}
want() { [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]; }

for bin in jq perl zsh; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 4; }
done

RESIDUE_DIRS="${TAKO_3029_RESIDUE_DIRS:-30}"
RESIDUE_FILES="${TAKO_3029_RESIDUE_FILES:-500}"
LOG_FILES="${TAKO_3029_LOG_FILES:-10600}"
PROFILES="${TAKO_3029_PROFILES:-100}"
# 「待たされていない」の上限（ms）。debug ビルドの CLI の起動と `tako list` の往復を含めて余裕を持たせる
QUICK_MS="${TAKO_3029_QUICK_MS:-100}"
# 閉じたペイン（ログだけが残っている）と、その会話 ID（sessions.yaml に載せる）
CLOSED_PANE=7777
SID="30290000-0000-4000-8000-000000007777"
# unix ソケットのパス長の上限に当たらないよう短い置き場にする
TMP="$(mktemp -d /tmp/t3029-XXXXXX)"
APP_PID=""
# 合成のペインログの元（回ごとの置き場へ APFS のクローンで写す = GUI 自身のログが回をまたいで混ざらない）
LOGS_SRC="$TMP/logs-src"

. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
NEW_CLI_SRC="$TAKO_BIN"
NEW_APP_SRC="$APP_BIN"

cleanup() {
  if [ -n "$APP_PID" ]; then stop_isolated_gui "$APP_PID"; fi
  if [ -n "${KEEP:-}" ]; then echo "置き場を残した: $TMP"; else rm -rf "${TMP:?}"; fi
}
trap cleanup EXIT

mkdir -p "$TMP/bin" "$TMP/work" "$TMP/zdot" "$LOGS_SRC"
printf '%s\n' 'PS1="[test@host:%1~]\$ "' > "$TMP/zdot/.zshrc"
# 偽 claude（GUI 自身の問い合わせに答えるだけ。実の claude は起こさない）
cat > "$TMP/bin/claude" <<'STUB'
#!/bin/sh
case "$1" in
  --version) echo "2.1.294 (Claude Code)"; exit 0 ;;
  agents) echo "[]"; exit 0 ;;
esac
exit 0
STUB
fake_exec_warm "$TMP/bin/claude"

# 残骸の名前に使う pid（`ps -p` で居ないと確かめたもの。+1 本は掃除の最中に現れる残骸）
DEAD_PIDS=""
pick_dead_pids() {
  local want=$(( RESIDUE_DIRS + 1 )) p=99990 n=0
  DEAD_PIDS=""
  while [ "$n" -lt "$want" ] && [ "$p" -gt 90000 ]; do
    if ! ps -p "$p" >/dev/null 2>&1; then
      DEAD_PIDS="$DEAD_PIDS $p"
      n=$((n + 1))
    fi
    p=$((p - 1))
  done
  [ "$n" -eq "$want" ] || { echo "未実測: 居ない pid を ${want} 個選べない"; exit 4; }
}
pick_dead_pids
# 最後の 1 本は掃除の最中に現れる残骸、残りが最初から置く残骸
LATE_PID="${DEAD_PIDS##* }"
EARLY_PIDS="${DEAD_PIDS% *}"
# 回ごとに pid がまだ居ないことを確かめる（使っている間に再利用されたら測り直す）
assert_dead() {
  local p
  for p in $DEAD_PIDS; do
    if ps -p "$p" >/dev/null 2>&1; then echo "未実測: 残骸の pid ${p} が使われ始めた（測り直す）"; exit 4; fi
  done
}
# 死んだ pid の残骸のうち、まだ在る数（$1 = 置き場）
dead_left() {
  local p n=0
  for p in $DEAD_PIDS; do
    [ -d "$1/tako-test-scratch-$p" ] && n=$((n + 1))
  done
  echo "$n"
}

# 合成データの作り手（中身は合成。本番のデータは読まない）
GEN="$TMP/gen.pl"
cat > "$GEN" <<'PL_EOF'
use strict; use warnings;
my ($what, @a) = @ARGV;
sub wr { my ($p, $s) = @_; open my $f, '>', $p or die "$p: $!"; print $f $s; close $f; }
if ($what eq 'residue') {
  # residue <置き場> <ファイル数> <pid...> = `tako-test-scratch-<pid>/f<i>`
  my ($dir, $files, @pids) = @a;
  for my $pid (@pids) {
    my $d = "$dir/tako-test-scratch-$pid";
    mkdir $d or die "$d: $!";
    wr("$d/f$_", ("r" x 63) . "\n") for 1..$files;
  }
} elsif ($what eq 'logs') {
  # logs <置き場> <本数> <閉じたペイン> = 1 本 6 KB・更新時刻は 1 本ずつずらす（並びを決める）
  my ($dir, $n, $closed) = @a;
  my $body = ("synthetic pane log line for tako 3029 " x 2) . "\n";
  $body = $body x int(6144 / length($body));
  my $t0 = 1600000000;
  for my $i (1..$n) {
    my $name = sprintf("20200101-%06d_tab9%03d_pane%d.log", $i, $i % 1000, 50000 + $i);
    wr("$dir/$name", $body);
    utime($t0 + $i, $t0 + $i, "$dir/$name");
  }
  # 閉じたペインのログ 2 本（新しい方を読む = latest_for_pane）
  my @lines = map { "pane $closed old line $_\n" } 1..20;
  wr("$dir/20200101-000001_tab9001_pane${closed}_old.log", join('', @lines));
  utime($t0 + 10, $t0 + 10, "$dir/20200101-000001_tab9001_pane${closed}_old.log");
  @lines = map { "pane $closed newest line $_\n" } 1..20;
  wr("$dir/20200101-000002_tab9001_pane${closed}_new.log", join('', @lines));
  utime($t0 + $n + 100, $t0 + $n + 100, "$dir/20200101-000002_tab9001_pane${closed}_new.log");
} elsif ($what eq 'orch') {
  # orch <オーケストレーターの置き場> <data dir> <件数> <閉じたペイン> <会話 ID>
  my ($orch, $data, $n, $closed, $sid) = @a;
  mkdir "$orch/profiles";
  wr("$orch/projects.yaml", "version: 2\nprojects: {}\n");
  for my $i (1..$n) {
    wr(sprintf("%s/profiles/p3029-%03d.yaml", $orch, $i),
       "description: 合成のプロファイル $i\nbypass_sandbox: true\nctx_threshold: 55\nenv:\n  PATH: \"/usr/bin:/bin\"\n");
  }
  # sessions.yaml（約 455 KB。カタログは保存のたびに 500 件へ刈られるので 450 件 × 約 1 KB にする。
  # 閉じたペインの会話は log_file を持たない = ファイル名から探す）
  my $s = "entries:\n";
  $s .= "  $sid:\n    kind: pane\n    pane: $closed\n    tab: 9001\n    cwd: /tmp\n";
  for my $i (1..450) {
    my $id = sprintf("30290000-0000-4000-8000-%012d", $i);
    $s .= "  $id:\n    kind: worker\n    label: 合成の worker $i\n    project: synth\n    agent: claude\n"
        . "    model: claude-opus-5-5\n    prompt_head: " . ("x" x 850) . "\n    cwd: /tmp/synthetic/$i\n"
        . "    pane: " . (60000 + $i) . "\n    tab: 9002\n";
  }
  wr("$data/sessions.yaml", $s);
} elsif ($what eq 'v2profiles') {
  # v2profiles <オーケストレーターの置き場> <件数> = bypass_sandbox を持たない v2（移行の材料）
  my ($orch, $n) = @a;
  for my $i (1..$n) {
    wr(sprintf("%s/profiles/m3029-%03d.yaml", $orch, $i),
       "description: 移行の材料 $i\nctx_threshold: 55\nenv:\n  PATH: \"/usr/bin:/bin\"\n");
  }
}
PL_EOF
echo "合成のペインログ（${LOG_FILES} 本）を置く…"
perl "$GEN" logs "$LOGS_SRC" "$LOG_FILES" "$CLOSED_PANE"

now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time() * 1000'; }
# perf.log の「メインスレッド専有: <タグ> が N ms」のうち N が $2 以上の行数（$1 = タグの正規表現・$3 = perf.log）
perf_hits_over() {
  perl -ne 'if (/メインスレッド専有: (\S+) が (\d+)ms/) { my ($tag, $ms) = ($1, $2); $n++ if $tag =~ /^(?:'"$1"')$/ && $ms >= '"$2"' } END { print $n + 0, "\n" }' "$3" 2>/dev/null
}
# 同じ行の最大の ms（無ければ 0）
perf_max() {
  perl -ne 'if (/メインスレッド専有: (\S+) が (\d+)ms/) { my ($tag, $ms) = ($1, $2); $m = $ms if $tag =~ /^(?:'"$1"')$/ && $ms > $m } END { print $m + 0, "\n" }' "$2" 2>/dev/null
}
max_of() {
  if [ -s "$1" ]; then sort -n "$1" | tail -1 | tr -dc '0-9'; else echo 999999; fi
}
count_of() {
  if [ -s "$1" ]; then wc -l < "$1" | tr -d ' '; else echo 0; fi
}

# 1 回ぶんの GUI を起こして測る（$1 = 接頭辞・$2 = CLI・$3 = GUI・$4… = GUI へ渡す VAR=VAL）
run_round() {
  local r="$1" cli_src="$2" app_src="$3" p
  shift 3
  local D="$TMP/$r"
  local LOGS="$D/logs"
  mkdir -p "$D/data" "$D/disc" "$D/orch" "$D/tmpd" "$D/home" "$D/ctl" "$D/stage" "$D/out"
  export TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
    TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_PANE_LOG_DIR="$LOGS" TAKO_SESSIONS_FILE="$D/data/sessions.yaml"
  for p in "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR" "$D/home" "$D/tmpd" "$TAKO_PANE_LOG_DIR" "$TAKO_SESSIONS_FILE"; do
    case "$p" in "$TMP"/*) : ;; *) echo "隔離されていない: $p"; exit 1 ;; esac
  done
  command cp -Rpc "$LOGS_SRC" "$LOGS" 2>/dev/null || command cp -Rp "$LOGS_SRC" "$LOGS"
  command cp -f "$cli_src" "$D/ctl/tako"
  CLI="$D/ctl/tako"
  perl "$GEN" orch "$D/orch" "$D/data" "$PROFILES" "$CLOSED_PANE" "$SID"
  local PERF="$D/data/perf.log"

  APP_BIN="$app_src"
  launch_isolated_gui "$D/app.log" "HOME=$D/home" "SHELL=/bin/zsh" "ZDOTDIR=$TMP/zdot" \
    "PATH=$TMP/bin:$PATH" "TMPDIR=$D/tmpd/" "TAKO_PANE_LOG_DIR=$LOGS" \
    "TAKO_SESSIONS_FILE=$TAKO_SESSIONS_FILE" "$@" || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$D/app.log" || { fail "[$r] 隔離 GUI が起動しない"; return; }
  "$CLI" autorename off >/dev/null 2>&1
  sleep 2

  # MCP の stdio ブリッジで 1 回呼ぶ（$1 = ツール名・$2 = 引数の JSON）。応答の本文（text）を出す
  mcp_call() {
    local ctl="$TAKO_DISCOVERY_DIR/control.json"
    printf '%s\n' \
      '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3029","version":"0"}}}' \
      '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
      '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"'"$1"'","arguments":'"$2"'}}' \
      | TAKO_SOCKET="$(jq -r .socket "$ctl")" TAKO_TOKEN="$(jq -r .token "$ctl")" "$CLI" mcp serve 2>/dev/null \
      | jq -r 'select(.id == 2) | .result.content[0].text // ""'
  }
  # 要求の最中に `tako list` を 20ms 間隔で叩く（$1 = 名前。往復は $D/out/<名前>-list.txt）
  local poll_pid=""
  poll_start() {
    : > "$D/out/$1-list.txt"
    rm -f "${D:?}/stop"
    (
      local t0 t1
      while [ ! -e "$D/stop" ]; do
        t0=$(now_ms)
        "$CLI" list > /dev/null 2>&1 && { t1=$(now_ms); echo $((t1 - t0)) >> "$D/out/$1-list.txt"; }
        sleep 0.02
      done
    ) &
    poll_pid=$!
    sleep 0.3
  }
  poll_stop() {
    touch "$D/stop"
    wait "$poll_pid"
  }
  # 1 つの要求を測る（$1 = 名前・$2 = 測る perf のタグ・$3… = 要求を出すコマンド。応答は $D/out/<名前>.json）
  measure() {
    local name="$1" tag="$2" t0 t1
    shift 2
    : > "$PERF"
    poll_start "$name"
    t0=$(now_ms)
    "$@" > "$D/out/$name.json" 2>&1
    t1=$(now_ms)
    sleep 0.3
    poll_stop
    sleep 0.5
    command cp -f "$PERF" "$D/out/$name-perf.log"
    echo $((t1 - t0)) > "$D/out/$name-ms.txt"
    printf '    %-18s 要求 %5sms・その間の tako list（%3s 回）最大 %5sms・専有 %s %s 行（最大 %sms）・offload_prepare 最大 %sms\n' \
      "$name" "$((t1 - t0))" "$(count_of "$D/out/$name-list.txt")" "$(max_of "$D/out/$name-list.txt")" \
      "dispatch:$tag" "$(perf_hits_over "dispatch:$tag" 32 "$D/out/$name-perf.log")" \
      "$(perf_max "dispatch:$tag" "$D/out/$name-perf.log")" "$(perf_max "offload_prepare:$tag" "$D/out/$name-perf.log")"
  }
  cli_logs_list() { "$CLI" logs list; }
  cli_logs_show() { "$CLI" logs show "$CLOSED_PANE" --lines 5; }

  echo
  echo "== [$r] ① 要求の最中の tako list と perf.log の専有 =="
  # 基準（要求なし）
  : > "$PERF"
  poll_start base
  sleep 1
  poll_stop
  echo "    基準（要求なし）    tako list（$(count_of "$D/out/base-list.txt") 回）最大 $(max_of "$D/out/base-list.txt")ms"

  assert_dead
  # shellcheck disable=SC2086
  perl "$GEN" residue "$D/stage" "$RESIDUE_FILES" $EARLY_PIDS
  command mv -f "$D/stage"/tako-test-scratch-* "$D/tmpd/"
  measure residue-dry TestResidue mcp_call tako_test_residue '{}'
  measure residue-apply TestResidue mcp_call tako_test_residue '{"apply":true}'
  check_eq "[$r] ① apply で死んだ pid の残骸は全部消えた" 0 "$(dead_left "$D/tmpd")"
  measure logs-list-cli Logs cli_logs_list
  measure logs-list-mcp Logs mcp_call tako_logs '{"action":"list"}'
  measure logs-read-mcp Logs mcp_call tako_logs '{"action":"read","pane":'"$CLOSED_PANE"',"lines":5}'
  measure logs-read-cli Logs cli_logs_show
  measure migrate-status Migrate mcp_call tako_migrate '{"action":"status"}'

  echo
  echo "== [$r] ③ 境界 =="
  # ログの読み: 会話 ID から（log_file を持たない = ファイル名から探す）・載っていないペイン・対象の指定なし
  mcp_call tako_logs '{"action":"read","session_id":"'"$SID"'","lines":3}' > "$D/out/logs-read-session.json"
  mcp_call tako_logs '{"action":"read","pane":424242}' > "$D/out/logs-read-missing.json"
  mcp_call tako_logs '{"action":"read"}' > "$D/out/logs-read-none.json"
  mcp_call tako_logs '{"action":"nope"}' > "$D/out/logs-unknown.json"
  check_eq "[$r] ③ 閉じたペインのログは新しい方の末尾" "pane $CLOSED_PANE newest line 20" \
    "$(jq -r '.content' "$D/out/logs-read-mcp.json" 2>/dev/null | tail -1)"
  check_eq "[$r] ③ 会話 ID からも同じファイル" "$(jq -r '.path' "$D/out/logs-read-mcp.json" 2>/dev/null)" \
    "$(jq -r '.path' "$D/out/logs-read-session.json" 2>/dev/null)"
  # ライブのペインは GUI のペインログの書き手が持つ現行ファイル（UI スレッドで名前だけを写す経路）を読む
  # （置き場は回ごと = 前の回の GUI のログは無い。ペインログは画面から流れた行を書くので、ライブのペインに
  # 400 行を出させ、GUI がファイルを作るまで最大 20 秒待つ）
  local live live_file="" i
  live="$("$CLI" list | jq -r '.tabs[0].panes[0].id')"
  "$CLI" send --pane "$live" "seq 1 400" > /dev/null 2>&1
  for i in $(seq 1 100); do
    live_file="$(find "$LOGS" -maxdepth 1 \( -name "*_pane${live}_*" -o -name "*_pane${live}.log*" \) | head -1)"
    [ -n "$live_file" ] && break
    sleep 0.2
  done
  mcp_call tako_logs '{"action":"read","pane":'"$live"',"lines":1}' > "$D/out/logs-read-live.json"
  check_eq "[$r] ③ ライブのペインは GUI のペインログの書き手の現行ファイルを読む" "$live/$live_file" \
    "$(jq -r '"\(.pane)/\(.path)"' "$D/out/logs-read-live.json" 2>/dev/null)"
  jq -S -c '{pane, lines, live_file: (.path | test("_pane[0-9]+[_.]"))}' "$D/out/logs-read-live.json" > "$D/out/logs-read-live.norm" 2>/dev/null

  # apply を 2 本同時。その最中に死んだ pid の残骸（名前の付け替えで一度に現れる）と、生きた pid（このスクリプト）の
  # 置き場が現れる。死んだ方は 3 本目までに 1 回だけ消え、生きた方は 1 ファイルも消えない
  assert_dead
  # shellcheck disable=SC2086
  perl "$GEN" residue "$D/stage" "$RESIDUE_FILES" $EARLY_PIDS
  command mv -f "$D/stage"/tako-test-scratch-* "$D/tmpd/"
  perl "$GEN" residue "$D/stage" "$RESIDUE_FILES" "$LATE_PID" $$
  mcp_call tako_test_residue '{"apply":true}' > "$D/out/conc-apply-1.json" &
  local c1=$!
  mcp_call tako_test_residue '{"apply":true}' > "$D/out/conc-apply-2.json" &
  local c2=$!
  sleep 0.15
  command mv -f "$D/stage/tako-test-scratch-$LATE_PID" "$D/stage/tako-test-scratch-$$" "$D/tmpd/"
  wait "$c1"
  wait "$c2"
  mcp_call tako_test_residue '{"apply":true}' > "$D/out/conc-apply-3.json"
  check_eq "[$r] ③ 同時の apply 2 本 + 後の 1 本で消えた数の合計は残骸の数（二重に数えない）" "$(( RESIDUE_DIRS + 1 ))" \
    "$(cat "$D"/out/conc-apply-[123].json | jq -s '[.[].summary.removed] | add' 2>/dev/null)"
  check_eq "[$r] ③ 同時の apply は 1 件も失敗しない" 0 \
    "$(cat "$D"/out/conc-apply-[123].json | jq -s '[.[].summary.failed] | add' 2>/dev/null)"
  check_eq "[$r] ③ 死んだ pid の残骸は残っていない" 0 "$(dead_left "$D/tmpd")"
  check_eq "[$r] ③ 生きた pid の置き場は 1 ファイルも消えない" "$RESIDUE_FILES" \
    "$(find "$D/tmpd/tako-test-scratch-$$" -type f | wc -l | tr -d ' ')"
  rm -rf "${D:?}/tmpd/tako-test-scratch-$$"

  # migrate run を 2 本同時（移行の材料 = v2 のプロファイルは GUI が立った後に置く = 起動時の自動移行が先に移さない）
  perl "$GEN" v2profiles "$D/orch" "$PROFILES"
  mcp_call tako_migrate '{"action":"status"}' > "$D/out/migrate-status-pending.json"
  mcp_call tako_migrate '{"action":"run"}' > "$D/out/conc-run-1.json" &
  c1=$!
  mcp_call tako_migrate '{"action":"run"}' > "$D/out/conc-run-2.json" &
  c2=$!
  wait "$c1"
  wait "$c2"
  check_eq "[$r] ③ 同時の run 2 本: 移したのは片方だけ（0 と ${PROFILES}）" "0 $PROFILES" \
    "$(cat "$D"/out/conc-run-[12].json | jq -s -r '[.[].migrated] | sort | map(tostring) | join(" ")' 2>/dev/null)"
  check_eq "[$r] ③ 旧内容の退避は 1 件ずつ" "$PROFILES" \
    "$(find "$D/orch/profiles" -name 'm3029-*.bak' | wc -l | tr -d ' ')"
  check_eq "[$r] ③ 移した後のプロファイルは最新形式" "$PROFILES" \
    "$(grep -l '^bypass_sandbox:' "$D"/orch/profiles/m3029-*.yaml | wc -l | tr -d ' ')"
  mcp_call tako_migrate '{"action":"status"}' > "$D/out/migrate-status-after.json"

  stop_isolated_gui "$APP_PID"
  APP_PID=""

  # 比べる形へ揃える（置き場のパス = 回ごとに違う・GUI 自身の置き場 = 回ごとに pid と中身が違う）
  local f
  for f in residue-dry residue-apply conc-apply-1 conc-apply-2 conc-apply-3; do
    jq -S -c '{applied, summary: (.summary | del(.total, .bytes)),
               kinds: [.kinds[] | del(.total, .bytes)],
               entries: [.entries[] | select(.verdict == "stale")]}' "$D/out/$f.json" 2>/dev/null \
      | sed "s|$D|<D>|g" > "$D/out/$f.norm"
  done
  for f in logs-list-cli logs-list-mcp; do
    jq -S -c '{dir, files: [.files[] | select(.path | test("_tab9[0-9]{3}_"))]}' "$D/out/$f.json" 2>/dev/null \
      | sed -e "s|$D|<D>|g" -e "s|$TMP|<T>|g" > "$D/out/$f.norm"
  done
  for f in logs-read-mcp logs-read-cli logs-read-session logs-read-missing logs-read-none logs-unknown \
    migrate-status migrate-status-pending migrate-status-after; do
    { jq -S -c . "$D/out/$f.json" 2>/dev/null || cat "$D/out/$f.json"; } | sed -e "s|$D|<D>|g" -e "s|$TMP|<T>|g" > "$D/out/$f.norm"
  done
  # 同時の run の 2 本は順が決まらないので、並べ替えて 1 つにする
  cat "$D"/out/conc-run-[12].json | jq -S -c -s 'sort_by(.migrated)' 2>/dev/null | sed "s|$D|<D>|g" > "$D/out/conc-run.norm"
}

if [ -n "${TAKO_3029_PRE_BIN_DIR:-}" ] && want pre; then
  run_round pre "$TAKO_3029_PRE_BIN_DIR/tako" "$TAKO_3029_PRE_BIN_DIR/tako-app"
fi
if want new; then run_round new "$NEW_CLI_SRC" "$NEW_APP_SRC"; fi
if want legacy; then run_round legacy "$NEW_CLI_SRC" "$NEW_APP_SRC" TAKO_3029_LEGACY=1; fi

MEASURED="residue-apply:TestResidue logs-list-cli:Logs logs-list-mcp:Logs logs-read-mcp:Logs logs-read-cli:Logs migrate-status:Migrate"
judge_round() {
  local r="$1" mode="$2" item name tag
  [ -d "$TMP/$r/out" ] || return 0
  for item in $MEASURED; do
    name="${item%%:*}"
    tag="${item##*:}"
    if [ "$mode" = fixed ]; then
      check_lt "[$r] ① ${name} の最中の tako list の最長の往復（ms）" "$QUICK_MS" "$(max_of "$TMP/$r/out/$name-list.txt")"
      check_eq "[$r] ① ${name} で perf.log に dispatch:${tag} の専有（32ms 以上）が出ない" 0 \
        "$(perf_hits_over "dispatch:$tag" 32 "$TMP/$r/out/$name-perf.log")"
    fi
  done
  if [ "$mode" = before ]; then
    # 修正前は UI スレッドで走査する。量が大きい 3 つ（削除・ログの一覧）で専有が出ることを見る
    for item in residue-apply:TestResidue logs-list-cli:Logs logs-list-mcp:Logs; do
      name="${item%%:*}"
      tag="${item##*:}"
      check_ge "[$r] ① ${name} で perf.log に dispatch:${tag} の専有が出る（修正前の形）" 1 \
        "$(perf_hits_over "dispatch:$tag" 32 "$TMP/$r/out/$name-perf.log")"
    done
    check_ge "[$r] ① residue-apply の最中の tako list は待たされる（ms）" "$QUICK_MS" \
      "$(max_of "$TMP/$r/out/residue-apply-list.txt")"
  fi
}

echo
echo "== 修正後（既定）の判定 =="
judge_round new fixed
echo
echo "== A/B（TAKO_3029_LEGACY=1）と修正前のバイナリの判定: 修正前と同じく UI スレッドで走査する =="
judge_round legacy before
judge_round pre before

echo
echo "== ② 応答と結果は修正前（A/B・修正前のバイナリ）と同じ =="
for base in pre legacy; do
  [ -d "$TMP/$base/out" ] && [ -d "$TMP/new/out" ] || continue
  for f in residue-dry residue-apply logs-list-cli logs-list-mcp logs-read-mcp logs-read-cli logs-read-session \
    logs-read-live logs-read-missing logs-read-none logs-unknown migrate-status migrate-status-pending \
    migrate-status-after conc-run; do
    check_eq "② ${f}（修正後 = ${base}）" "$(cat "$TMP/$base/out/$f.norm" 2>/dev/null)" "$(cat "$TMP/new/out/$f.norm" 2>/dev/null)"
  done
done
if [ -d "$TMP/new/out" ]; then
  check_eq "② CLI と MCP の logs list（修正後）" "$(cat "$TMP/new/out/logs-list-cli.norm")" "$(cat "$TMP/new/out/logs-list-mcp.norm")"
  check_eq "② 合成のログは全部載る（修正後）" "$((LOG_FILES + 2))" \
    "$(jq -r '.files | length' "$TMP/new/out/logs-list-mcp.norm" 2>/dev/null)"
fi

if [ -n "${TAKO_3029_EVIDENCE_DIR:-}" ]; then
  mkdir -p "$TAKO_3029_EVIDENCE_DIR"
  for r in pre new legacy; do
    [ -d "$TMP/$r/out" ] || continue
    mkdir -p "$TAKO_3029_EVIDENCE_DIR/$r"
    for f in "$TMP/$r"/out/*.norm "$TMP/$r"/out/*-perf.log "$TMP/$r"/out/*-list.txt "$TMP/$r"/out/*-ms.txt; do
      [ -f "$f" ] && command cp -f "$f" "$TAKO_3029_EVIDENCE_DIR/$r/"
    done
  done
fi

echo
echo "=========================================="
echo " PASS: $PASS / FAIL: $FAIL"
echo "=========================================="
[ "$FAIL" -eq 0 ]
