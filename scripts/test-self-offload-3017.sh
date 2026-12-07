#!/usr/bin/env bash
# test-self-offload-3017.sh — `orchestrator self`（CLI `tako orchestrator self` = MCP `tako_orchestrator_self`）が
# GUI のメインスレッドで workers.yaml・transcript・プロファイル・引き継ぎファイルを読まないかの実経路テスト（#3017）
#
# 隔離 GUI（`TAKO_ISOLATED=1`）へ大きめの合成データ（workers.yaml 約 220 KB・全走査へ落ちる transcript・
# 設定 dir の projects 配下 300 dir・管轄 15 プロジェクトの引き継ぎファイル）を置き、mod の報告（会話 ID だけ。
# ctx は載せない = transcript を読む経路）を送ってから self を繰り返す。その間に別の IPC（`tako list`）が
# 待たされないか・perf.log に `dispatch:OrchestratorSelf` の専有が出ないかを測る（負荷は作らない。遅さは
# 置いたファイルの大きさだけ）:
#   ① self の間の `tako list` の往復と perf.log の専有（修正後は出ない / A/B は出る）
#   ② 区間の内訳（`TAKO_PERF_VERBOSE=1` の span 統計の `self:*`。A/B はメインスレッド・修正後は `bg:self:*`）
#   ③ 応答 JSON は CLI と MCP で同じ・A/B と同じ（置き場のパスと mod の報告の経過 ms だけ揃えて比べる）
#   ④ 境界: transcript が無い・workers.yaml が壊れている / 無い・`--pane` で別のペインを名指す・
#      旧形式の運用メモを持つプロファイルへ同時に 6 本の self（移行は 1 回だけ・追記は二重にならない）
#   修正前のバイナリ（`TAKO_3017_PRE_BIN_DIR=<dir>` に tako と tako-app）を渡すと、その回の ①③ も並べる
#
# **本番の GUI / tmux / data dir / transcript には一切触らない**（置き場は mktemp 配下。GUI の HOME も一時 dir）。
# 窓は仮想ディスプレイ（tako-vd）へ出す。落とすのは自分で起こした GUI だけ。
#
# 使い方: bash scripts/test-self-offload-3017.sh
#   証拠は TAKO_3017_EVIDENCE_DIR=<dir> へ写す。transcript の大きさは TAKO_3017_TRANSCRIPT_MB（既定 48）
set -uo pipefail

# 本番 tako のペインから回しても CLI が本番の GUI へ繋がないよう、本番が配る env を落とす（#1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL TMUX TAKO_3017_LEGACY TAKO_OFFLOAD
unset TAKO_ORCHESTRATOR_ROLE TAKO_PERF_VERBOSE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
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

for bin in jq perl zsh tmux; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 4; }
done

# self を何回繰り返すか
REPS="${TAKO_3017_REPS:-12}"
# 「待たされていない」の上限（ms）。debug ビルドの CLI の起動と `tako list` の往復を含めて余裕を持たせる
QUICK_MS="${TAKO_3017_QUICK_MS:-100}"
# 全走査へ落ちる transcript の大きさ（MB）
TRANSCRIPT_MB="${TAKO_3017_TRANSCRIPT_MB:-48}"
# 会話 ID（transcript のファイル名）と、置かない会話 ID（transcript が無い境界）
SID="30170000-0000-4000-8000-000000003017"
SID_MISSING="30170000-0000-4000-8000-00000000dead"
# unix ソケットのパス長の上限に当たらないよう短い置き場にする
TMP="$(mktemp -d /tmp/t3017-XXXXXX)"
APP_PID=""
SOCKETS=""

. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
NEW_CLI_SRC="$TAKO_BIN"
NEW_APP_SRC="$APP_BIN"

cleanup() {
  if [ -n "$APP_PID" ]; then stop_isolated_gui "$APP_PID"; fi
  local s
  for s in $SOCKETS; do tmux -L "$s" kill-server >/dev/null 2>&1; done
  if [ -n "${KEEP:-}" ]; then echo "置き場を残した: $TMP"; else rm -rf "${TMP:?}"; fi
}
trap cleanup EXIT

mkdir -p "$TMP/bin" "$TMP/work" "$TMP/zdot"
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

# 合成データ（中身は合成。本番のデータは読まない）:
#   projects.yaml（60 件）・master のプロファイル t3017（担当 p0〜p9）と t3017m（旧形式の運用メモ = 移行の材料）・
#   引き継ぎ（運用メモ + p0〜p14 のプロジェクト）・GUI の HOME の .claude/projects 配下 300 dir と transcript
GEN="$TMP/gen-fixtures.pl"
cat > "$GEN" <<'PL_EOF'
use strict; use warnings; use utf8;
my ($orch, $home, $work, $sid, $mb) = @ARGV;
sub wr { my ($p, $s) = @_; open my $f, '>:utf8', $p or die "$p: $!"; print $f $s; close $f; }
my $jp = "検証用の合成データの本文で同じ長さを再現するための文字列";
system("mkdir", "-p", "$orch/profiles", "$orch/handoff/projects", "$home/.claude/projects");
my $s = "version: 2\nprojects:\n";
for my $i (0..59) { $s .= "  p$i:\n    cwd: $work\n    description: $jp $i の説明。\n"; }
wr("$orch/projects.yaml", $s);
my $profile = "env:\n  PATH: \"$work/../bin:/usr/bin:/bin\"\nctx_threshold: 55\nprojects:\n";
$profile .= "  - p$_\n" for 0..9;
wr("$orch/profiles/t3017.yaml", $profile);
wr("$orch/profiles/t3017m.yaml", "env:\n  PATH: \"/usr/bin:/bin\"\nprojects:\n  - p20\n  - p21\n");
# 運用メモ（新形式の番地つき・2 節）
my $memo = "# プロファイル運用メモ（t3017）\n<!-- tako:handoff-format: projects -->\n\n## 知識（マシン非依存）\n\n";
$memo .= "- $jp $_\n" for 1..30;
$memo .= "\n## 実行状態（このマシン限定）\n\n";
$memo .= "- $jp $_\n" for 1..20;
wr("$orch/handoff/t3017.md", $memo);
# プロジェクトの引き継ぎ（p0〜p14。1 本 約 10 KB）
for my $i (0..14) {
  my $b = "# 引き継ぎ: p$i\n<!-- tako:project: p$i -->\n\n## 知識（マシン非依存）\n\n";
  $b .= "- $jp $i-$_\n" for 1..120;
  $b .= "\n## 実行状態（このマシン限定）\n\n- worker なし\n";
  wr("$orch/handoff/projects/p$i.md", $b);
}
# 設定 dir の projects 配下（所在の走査の材料）と transcript（先頭だけ usage・後ろは usage を含まない行 = 全走査）
for my $i (1..300) { system("mkdir", "-p", "$home/.claude/projects/-synthetic-project-$i"); }
my $tp = "$home/.claude/projects/-synthetic-project-150/$sid.jsonl";
open my $t, '>:utf8', $tp or die "$tp: $!";
print $t '{"type":"assistant","isSidechain":false,"message":{"model":"claude-opus-5-5","usage":{"input_tokens":1200,"cache_creation_input_tokens":3000,"cache_read_input_tokens":95800,"output_tokens":10}}}' . "\n";
my $line = '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"' . ("x" x 4000) . '"}]}}' . "\n";
my $n = int($mb * 1024 * 1024 / length($line));
print $t $line for 1..$n;
close $t;
PL_EOF

# workers.yaml（約 220 KB = 本番と同じ大きさ。master のペインに載った active の worker 5 本 = 管轄 p10〜p14）
GEN_WORKERS="$TMP/gen-workers.pl"
cat > "$GEN_WORKERS" <<'PL_EOF'
use strict; use warnings; use utf8;
my ($path, $work, $master) = @ARGV;
my $jp = "検証用の合成データの本文で同じ長さを再現するための文字列";
my $s = "workers:\n";
for my $i (1..205) {
  my $id = 1529 + $i;
  my $active = $i <= 5;
  my $pane = $active ? $master : 90000 + $i;
  my $proj = $active ? "p" . (9 + $i) : "p" . ($i % 60);
  $s .= "  '$id':\n    label: 合成 worker $i\n    project: $proj\n    agent: claude\n"
      . "    model: claude-opus-5-5\n    effort: xhigh\n    pane: $pane\n    tab: 344\n"
      . "    tmux_session: tako-synth-$i\n    session_id: 00000000-0000-0000-0000-" . sprintf('%012d', $i) . "\n"
      . "    cwd: $work\n    prompt_head: $jp$jp$jp$jp$jp$jp$i\n    spawned_at: 2026-10-08T10:14:15Z\n";
  if ($active) {
    $s .= "    status: active\n";
  } else {
    $s .= "    status: closed\n    closed_at: 2026-10-08T12:14:15Z\n    close_reason: superseded\n";
  }
}
$s .= "next_id: 1800\n";
open my $f, '>:utf8', $path or die "$path: $!"; print $f $s; close $f;
PL_EOF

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
median_of() {
  if [ -s "$1" ]; then sort -n "$1" | awk '{a[NR]=$1} END {print a[int((NR+1)/2)]}'; else echo 999999; fi
}

# 1 回ぶんの GUI を起こして ①〜④ を回す（$1 = 接頭辞・$2 = CLI・$3 = GUI・$4… = GUI へ渡す VAR=VAL）
run_round() {
  local r="$1" cli_src="$2" app_src="$3" i t0 t1 probe_pid
  shift 3
  local D="$TMP/$r"
  mkdir -p "$D/data" "$D/disc" "$D/orch" "$D/tmpd" "$D/home" "$D/ctl"
  export TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
    TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_TMUX_SOCKET="t3017-$r-$$" TAKO_LANG=ja
  SOCKETS="$SOCKETS $TAKO_TMUX_SOCKET"
  for p in "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR" "$D/home"; do
    case "$p" in "$TMP"/*) : ;; *) echo "隔離されていない: $p"; exit 1 ;; esac
  done
  command cp -f "$cli_src" "$D/ctl/tako"
  CLI="$D/ctl/tako"
  perl "$GEN" "$D/orch" "$D/home" "$TMP/work" "$SID" "$TRANSCRIPT_MB"
  local PERF="$D/data/perf.log"

  APP_BIN="$app_src"
  launch_isolated_gui "$D/app.log" "HOME=$D/home" "SHELL=/bin/zsh" "ZDOTDIR=$TMP/zdot" \
    "PATH=$TMP/bin:$PATH" "TMPDIR=$D/tmpd/" "TAKO_PERF_VERBOSE=1" "$@" || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$D/app.log" || { fail "[$r] 隔離 GUI が起動しない"; return; }
  "$CLI" autorename off >/dev/null 2>&1
  sleep 2
  MASTER="$("$CLI" list | jq -r '.tabs[0].panes[0].id')"
  perl "$GEN_WORKERS" "$D/data/workers.yaml" "$TMP/work" "$MASTER"

  # mod の報告（会話 ID だけ・ctx なし = transcript を読む経路。報告は 45 秒で古くなるので self の前に毎回送る）
  report_body() {
    printf '{"schema":1,"mod_version":"t","claude_version":"2.1.300","session_id":"%s","at":1,"model":"claude-opus","rate_limits":[{"kind":"five_hour","percent_used":42.5,"resets_at":"2026-11-02T20:00:00Z","observed_at":1}],"turn":"idle","ended":false}' "$1"
  }
  report_body "$SID" > "$D/body.json"
  report_body "$SID_MISSING" > "$D/body-missing.json"
  send_report() { TAKO_PANE_ID="$MASTER" "$CLI" mod report < "$1" > /dev/null 2>&1; }
  self_cli() {
    TAKO_PANE_ID="$MASTER" TAKO_ORCHESTRATOR_ROLE=master:t3017 "$CLI" orchestrator self "$@"
  }
  # MCP の stdio ブリッジで self を 1 回呼ぶ（呼び出し元は CLI と同じペイン・role）
  self_mcp() {
    local ctl="$TAKO_DISCOVERY_DIR/control.json"
    printf '%s\n' \
      '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3017","version":"0"}}}' \
      '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
      '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"tako_orchestrator_self","arguments":{}}}' \
      | TAKO_SOCKET="$(jq -r .socket "$ctl")" TAKO_TOKEN="$(jq -r .token "$ctl")" TAKO_PANE_ID="$MASTER" \
        TAKO_ORCHESTRATOR_ROLE=master:t3017 "$CLI" mcp serve 2>/dev/null \
      | jq -r 'select(.id == 2) | .result.content[0].text // ""'
  }

  echo
  echo "== [$r] ① self を ${REPS} 回（transcript ${TRANSCRIPT_MB}MB の全走査・workers.yaml $(wc -c < "$D/data/workers.yaml" | tr -d ' ') バイト）の間の tako list =="
  send_report "$D/body.json"
  self_cli > "$D/warm.json" 2>&1
  sleep 1
  : > "$PERF"
  : > "$D/self-ms.txt"
  : > "$D/list-ms.txt"
  rm -f "${D:?}/stop"
  (
    while [ ! -e "$D/stop" ]; do
      t0=$(now_ms)
      "$CLI" list > /dev/null 2>&1 && { t1=$(now_ms); echo $((t1 - t0)) >> "$D/list-ms.txt"; }
      sleep 0.03
    done
  ) &
  probe_pid=$!
  sleep 0.3
  for i in $(seq 1 "$REPS"); do
    send_report "$D/body.json"
    t0=$(now_ms)
    self_cli > "$D/self-$i.json" 2>&1
    t1=$(now_ms)
    echo $((t1 - t0)) >> "$D/self-ms.txt"
    sleep 0.2
  done
  touch "$D/stop"
  wait "$probe_pid"
  echo "    self の往復: 中央 $(median_of "$D/self-ms.txt") / 最大 $(max_of "$D/self-ms.txt")ms・その間の tako list（$(wc -l < "$D/list-ms.txt" | tr -d ' ') 回）: 中央 $(median_of "$D/list-ms.txt") / 最大 $(max_of "$D/list-ms.txt")ms"
  # verbose の span 統計（10 秒ごと）が出るまで待つ
  sleep 11
  command cp -f "$PERF" "$D/self-perf.log"
  echo "    perf.log の専有（dispatch:OrchestratorSelf / finish_offload / ipc_turn）: $(perf_hits_over 'dispatch:OrchestratorSelf|dispatch:finish_offload|ipc_turn' 32 "$PERF") 行・最大 $(perf_max 'dispatch:OrchestratorSelf' "$PERF")ms"
  grep -E "span 統計 \[(bg:)?(self:|dispatch:OrchestratorSelf|dispatch:finish_offload|ipc_turn)" "$PERF" | sed -E 's/^\[[^]]*\] /    /'
  # 入力 100000 トークン / 文脈窓 1M（claude-opus-5-5）= 10%
  check_eq "[$r] ① transcript から ctx% を読んだ（ctx_source）" "transcript/10" \
    "$(jq -r '"\(.ctx_source)/\(.ctx_percent)"' "$D/self-1.json" 2>/dev/null)"
  check_eq "[$r] ① 管轄はプロファイルの 10 + worker の 5 = 15 プロジェクト" 15 \
    "$(jq -r '.project_handoffs | length' "$D/self-1.json" 2>/dev/null)"

  # ③ CLI と MCP の応答（置き場のパスと mod の報告の経過 ms を揃える）
  norm() { jq -S -c 'if .mod_turn then .mod_turn.age_ms = 0 else . end' 2>/dev/null | sed "s|$D|<D>|g"; }
  send_report "$D/body.json"
  self_cli 2>&1 | norm > "$D/self-cli.norm"
  send_report "$D/body.json"
  self_mcp | norm > "$D/self-mcp.norm"

  echo
  echo "== [$r] ④ 境界 =="
  # transcript が無い会話 ID
  send_report "$D/body-missing.json"
  self_cli 2>&1 | norm > "$D/edge-notranscript.norm"
  check_eq "[$r] ④ transcript が無い会話は ctx% を null で返す（理由つき）" "none/null" \
    "$(jq -r '"\(.ctx_source)/\(.ctx_percent)"' "$D/edge-notranscript.norm")"
  send_report "$D/body.json"
  # workers.yaml が壊れている
  command cp -f "$D/data/workers.yaml" "$D/workers.good"
  printf 'workers: [\n  - {broken\n' > "$D/data/workers.yaml"
  send_report "$D/body.json"
  self_cli 2>&1 | norm > "$D/edge-brokenworkers.norm"
  check_eq "[$r] ④ 壊れた workers.yaml でも self は答える（管轄はプロファイルの 10）" 10 \
    "$(jq -r '.project_handoffs | length' "$D/edge-brokenworkers.norm")"
  check_eq "[$r] ④ 壊れた workers.yaml を書き換えない" "$(printf 'workers: [\n  - {broken')" "$(cat "$D/data/workers.yaml")"
  # workers.yaml が無い
  rm -f "${D:?}/data/workers.yaml"
  send_report "$D/body.json"
  self_cli 2>&1 | norm > "$D/edge-noworkers.norm"
  check_eq "[$r] ④ workers.yaml が無くても self は答える（管轄はプロファイルの 10）" 10 \
    "$(jq -r '.project_handoffs | length' "$D/edge-noworkers.norm")"
  command cp -f "$D/workers.good" "$D/data/workers.yaml"
  # `--pane` で別のペイン（master ではない）を名指す
  local other
  other=$("$CLI" split --pane "$MASTER" 2>/dev/null)
  # 新ペイン ID だけを出す（JSON で返る版なら pane_id を読む）
  case "$other" in *[!0-9]*) other=$(printf '%s' "$other" | jq -r '.pane_id // empty' 2>/dev/null) ;; esac
  sleep 1
  # ペイン ID は毎回新しい GUI で同じ番号になるので揃えない
  self_cli --pane "$other" 2>&1 | norm > "$D/edge-named.norm"
  check_eq "[$r] ④ 名指しした別のペインについて答える（profile は既定へ落ちて warnings で知らせる）" "default/1" \
    "$(jq -r '"\(.profile)/\(.warnings | length)"' "$D/edge-named.norm")"
  # 旧形式の運用メモを持つプロファイルへ同時に 6 本（移行は 1 回・プロジェクトの引き継ぎへの追記は二重にならない）。
  # メモは GUI が立った後に置く（起動時の自動移行 = #916 が先に移すと、self は移行の材料を見ない）。
  # 形式の番地なし・断片ごとにプロジェクトの番地（見出しの p20 は p2 にも当たるので番地で割り当てる）
  printf '%s\n' '# 引き継ぎ（t3017m）' '' '## 検証の続き' '<!-- tako:project: p20 -->' '- p20 の残り: 検証の続き' '' \
    '## 文書の直し' '<!-- tako:project: p21 -->' '- p21 の残り: 文書の直し' > "$D/orch/handoff/t3017m.md"
  # 待つのは自分が起こした 6 本だけ（引数なしの wait は隔離 GUI まで待つ）
  local conc_pids=""
  for i in 1 2 3 4 5 6; do
    TAKO_PANE_ID="$MASTER" TAKO_ORCHESTRATOR_ROLE=master:t3017m "$CLI" orchestrator self > "$D/conc-$i.json" 2>&1 &
    conc_pids="$conc_pids $!"
  done
  for i in $conc_pids; do wait "$i"; done
  local ok=0
  for i in 1 2 3 4 5 6; do jq -e '.profile == "t3017m"' "$D/conc-$i.json" > /dev/null 2>&1 && ok=$((ok + 1)); done
  check_eq "[$r] ④ 同時の self 6 本がすべて答えた" 6 "$ok"
  check_eq "[$r] ④ 移行したと答えた self は 1 本だけ" 1 \
    "$(cat "$D"/conc-*.json | jq -s '[.[] | select(.handoff_migration.migrated == true)] | length' 2>/dev/null)"
  check_eq "[$r] ④ 退避した原本は 1 本" 1 "$(find "$D/orch/handoff/archive" -type f 2>/dev/null | wc -l | tr -d ' ')"
  check_eq "[$r] ④ p20 の引き継ぎに移した断片は 1 回だけ" 1 \
    "$(grep -c 'p20 の残り' "$D/orch/handoff/projects/p20.md" 2>/dev/null)"
  # 移行の後の 1 本は移行しない（冪等）
  TAKO_PANE_ID="$MASTER" TAKO_ORCHESTRATOR_ROLE=master:t3017m "$CLI" orchestrator self 2>&1 | norm > "$D/conc-after.norm"
  check_eq "[$r] ④ 移行の後の self は移行しない" false "$(jq -r '.handoff_migration.migrated' "$D/conc-after.norm")"

  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

# 内訳（span 統計の 1 行から「タグ count p50 p95 max」を抜く。$1 = perf.log）
breakdown() {
  perl -ne 'if (/span 統計 \[((?:bg:)?self:\S+)\] count=(\d+) p50=(\d+)ms p95=(\d+)ms p99=\d+ms max=(\d+)ms/) { print "$1 count=$2 p50=$3ms p95=$4ms max=$5ms\n" }' "$1"
}

if [ -n "${TAKO_3017_PRE_BIN_DIR:-}" ]; then
  run_round pre "$TAKO_3017_PRE_BIN_DIR/tako" "$TAKO_3017_PRE_BIN_DIR/tako-app"
fi
run_round new "$NEW_CLI_SRC" "$NEW_APP_SRC"
run_round legacy "$NEW_CLI_SRC" "$NEW_APP_SRC" TAKO_3017_LEGACY=1

echo
echo "== 修正後（既定）の判定 =="
check_lt "① self の間の tako list の最長の往復（ms）" "$QUICK_MS" "$(max_of "$TMP/new/list-ms.txt")"
check_eq "① perf.log に dispatch:OrchestratorSelf / finish_offload / ipc_turn の専有（32ms 以上）が出ない" 0 \
  "$(perf_hits_over 'dispatch:OrchestratorSelf|dispatch:finish_offload|ipc_turn' 32 "$TMP/new/self-perf.log")"
check_ge "② 読みの区間は background で測られている（bg:self:*）" 4 \
  "$(breakdown "$TMP/new/self-perf.log" | grep -c '^bg:self:')"
check_eq "② メインスレッドに self の読みの区間が無い（self:*）" 0 \
  "$(breakdown "$TMP/new/self-perf.log" | grep -c '^self:')"

echo
echo "== A/B（TAKO_3017_LEGACY=1）の判定: 修正前と同じく UI スレッドで読む =="
check_ge "A/B ① self の間の tako list は待たされる（ms）" "$QUICK_MS" "$(max_of "$TMP/legacy/list-ms.txt")"
check_ge "A/B ① perf.log に dispatch:OrchestratorSelf の専有が出る" "$((REPS / 2))" \
  "$(perf_hits_over 'dispatch:OrchestratorSelf' 32 "$TMP/legacy/self-perf.log")"
check_ge "A/B ② 読みの区間はメインスレッドで測られている（self:*）" 4 \
  "$(breakdown "$TMP/legacy/self-perf.log" | grep -c '^self:')"
if [ -n "${TAKO_3017_PRE_BIN_DIR:-}" ]; then
  check_ge "修正前のバイナリ ① self の間の tako list は待たされる（ms）" "$QUICK_MS" "$(max_of "$TMP/pre/list-ms.txt")"
  check_ge "修正前のバイナリ ① perf.log に dispatch:OrchestratorSelf の専有が出る" "$((REPS / 2))" \
    "$(perf_hits_over 'dispatch:OrchestratorSelf' 32 "$TMP/pre/self-perf.log")"
fi

echo
echo "== 区間の内訳（span 統計）=="
for r in legacy new; do
  echo "  [$r]"
  breakdown "$TMP/$r/self-perf.log" | sed 's/^/    /'
done

echo
echo "== ③ 応答は CLI と MCP で同じ・修正前（A/B / 修正前のバイナリ）と同じ =="
check_eq "③ CLI と MCP の self（修正後）" "$(cat "$TMP/new/self-cli.norm")" "$(cat "$TMP/new/self-mcp.norm")"
check_eq "③ CLI と MCP の self（A/B）" "$(cat "$TMP/legacy/self-cli.norm")" "$(cat "$TMP/legacy/self-mcp.norm")"
ROUNDS="legacy"
[ -n "${TAKO_3017_PRE_BIN_DIR:-}" ] && ROUNDS="pre legacy"
for base in $ROUNDS; do
  for f in self-cli self-mcp edge-notranscript edge-brokenworkers edge-noworkers edge-named conc-after; do
    check_eq "③ ${f}（修正後 = ${base}）" "$(cat "$TMP/$base/$f.norm" 2>/dev/null)" "$(cat "$TMP/new/$f.norm" 2>/dev/null)"
  done
done

if [ -n "${TAKO_3017_EVIDENCE_DIR:-}" ]; then
  mkdir -p "$TAKO_3017_EVIDENCE_DIR"
  for r in pre new legacy; do
    [ -d "$TMP/$r" ] || continue
    mkdir -p "$TAKO_3017_EVIDENCE_DIR/$r"
    for f in "$TMP/$r"/*.norm "$TMP/$r"/*-perf.log "$TMP/$r"/*-ms.txt "$TMP/$r"/self-1.json "$TMP/$r"/conc-*.json; do
      [ -f "$f" ] && command cp -f "$f" "$TAKO_3017_EVIDENCE_DIR/$r/"
    done
  done
fi

echo
echo "=========================================="
echo " PASS: $PASS / FAIL: $FAIL"
echo "=========================================="
[ "$FAIL" -eq 0 ]
