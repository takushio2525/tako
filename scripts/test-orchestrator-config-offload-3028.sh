#!/usr/bin/env bash
# test-orchestrator-config-offload-3028.sh — MCP の `tako_orchestrator_projects` / `tako_orchestrator_profiles` /
# `tako_orchestrator_accounts` と設定画面のプロファイルのタブが、GUI のメインスレッドで YAML を読み書きしないかの
# 実経路テスト（#3028）
#
# 隔離 GUI（`TAKO_ISOLATED=1`）の `TAKO_ORCHESTRATOR_DIR` に本番と同じ大きさの合成データ（profiles/*.yaml 101 件・
# projects.yaml 約 47 KB / 93 件・accounts.yaml 20 件）を置き、次を測る（負荷は作らない。遅さは置いたファイルの
# 件数と大きさだけ）:
#   ① MCP の list（projects / profiles / accounts）を繰り返す間の `tako list` の往復と perf.log の専有
#      （`dispatch:OrchestratorProjects|Profiles|Accounts`。修正後は出ない / A/B と修正前のバイナリは出る）
#   ② 設定画面のプロファイルのタブを開き直す（`tako settings --tab profiles` ↔ `general`）間の同じもの
#   ③ 応答の同値: 読み取り・書き込み・断りの全 action を同じ順で MCP から撃ち、修正後 = A/B = 修正前のバイナリ。
#      CLI（手元で処理）とも並べる（JSON を出す action は JSON・人向けの行の projects は書いた結果の YAML）。
#      書き込みの結果（projects.yaml・accounts.yaml・profiles/*.yaml）もバイト一致
#   ④ 境界: 同じプロファイルへ別々の項目の MCP の set を 8 本同時・projects add / accounts add を 8 本同時
#      （どれも消えない・YAML が壊れない・GUI が落ちない）
#   ⑤ 境界: 設定画面で項目を待たずに続けて変える（visual-test の節 `profiles-3028`。製品と同じ内部経路を叩き、
#      書き込みが消えない・古い値へ戻らない・着地の順序を確かめる）
#   修正前のバイナリ（`TAKO_3028_PRE_BIN_DIR=<dir>` に tako と tako-app）を渡すと、その回の ①②③④ も並べる
#
# **本番の GUI / tmux / data dir / orchestrator の設定には一切触らない**（置き場は mktemp 配下。GUI の HOME も一時 dir）。
# 窓は仮想ディスプレイ（tako-vd）へ出す。落とすのは自分で起こした GUI だけ。
#
# 使い方: bash scripts/test-orchestrator-config-offload-3028.sh
#   証拠は TAKO_3028_EVIDENCE_DIR=<dir> へ写す。⑤ を飛ばすなら TAKO_3028_SKIP_VISUAL=1
set -uo pipefail

# 本番 tako のペインから回しても CLI が本番の GUI へ繋がないよう、本番が配る env を落とす（#1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL TMUX TAKO_3028_LEGACY TAKO_OFFLOAD
unset TAKO_ORCHESTRATOR_ROLE TAKO_PERF_VERBOSE TAKO_ORCHESTRATOR_DIR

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

# list を何回繰り返すか（3 種それぞれ）・設定画面を何回開き直すか
REPS="${TAKO_3028_REPS:-6}"
# 「待たされていない」の上限（ms）。debug ビルドの CLI の起動と `tako list` の往復を含めて余裕を持たせる
QUICK_MS="${TAKO_3028_QUICK_MS:-100}"
# 合成データの件数（本番と同じ大きさ: profiles 101 = default + 100・projects 93・accounts 20）
NPROF="${TAKO_3028_PROFILES:-100}"
NPROJ=93
NACC=20
# unix ソケットのパス長の上限に当たらないよう短い置き場にする
TMP="$(mktemp -d /tmp/t3028-XXXXXX)"
APP_PID=""
SOCKETS=""

. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
# 後で visual-test の feature で建て直すと同じ置き場が上書きされるので、素のビルドを写しておく
mkdir -p "$TMP/newbin"
command cp -f "$TAKO_BIN" "$TMP/newbin/tako"
command cp -f "$APP_BIN" "$TMP/newbin/tako-app"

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

# 合成データ（中身は合成。本番のデータは読まない）
GEN="$TMP/gen-fixtures.pl"
cat > "$GEN" <<'PL_EOF'
use strict; use warnings; use utf8;
my ($orch, $work, $acc, $nprof, $nproj, $nacc) = @ARGV;
sub wr { my ($p, $s) = @_; open my $f, '>:utf8', $p or die "$p: $!"; print $f $s; close $f; }
my $jp = "検証用の合成データの本文で同じ長さを再現するための文字列";
system("mkdir", "-p", "$orch/profiles", "$orch/solo-profiles", "$acc");
my $s = "version: 2\nprojects:\n";
for my $i (0..$nproj - 1) {
  $s .= "  p$i:\n    cwd: $work\n    description: $jp$jp$jp$jp$jp $i の説明。\n";
}
wr("$orch/projects.yaml", $s);
my $a = "accounts:\n";
for my $i (1..$nacc) {
  system("mkdir", "-p", "$acc/a$i");
  $a .= "  a$i:\n    config_dir: $acc/a$i\n    description: 合成アカウント $i\n    default_effort: high\n";
}
wr("$orch/accounts.yaml", $a);
# default + q001..q100（担当 5 プロジェクト・アカウント・env・閾値。うち 10 件は未登録の project で警告を出す）
for my $i (0..$nprof) {
  my $name = $i == 0 ? "default" : sprintf("q%03d", $i);
  my $p = "model: claude-opus-5-5\neffort: high\nworker_model_policy: inherit\n";
  $p .= "worker_agents:\n  claude:\n    effort: xhigh\n";
  $p .= "env:\n  T3028_A: \"$i\"\n  T3028_B: \"$jp\"\n";
  $p .= "master_account: a" . (1 + $i % $nacc) . "\nworker_account: a" . (1 + ($i + 1) % $nacc) . "\n";
  $p .= "ctx_threshold: 55\ntab_naming_convention: \"$jp $i\"\nprojects:\n";
  $p .= "  - p" . (($i * 5 + $_) % $nproj) . "\n" for 0..4;
  $p .= "  - unregistered$i\n" if $i % 10 == 1;
  wr("$orch/profiles/$name.yaml", $p);
}
wr("$orch/solo-profiles/default.yaml", "model: claude-opus-5-5\neffort: high\n");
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
CONFIG_TAGS='dispatch:OrchestratorProjects|dispatch:OrchestratorProfiles|dispatch:OrchestratorAccounts'

# `tako list` を 20ms おきに叩き続ける（$1 = 往復の ms を書くファイル・$2 = 止める印のファイル）。pid は $PROBE_PID
start_probe() {
  local out="$1" stop="$2" t0 t1
  : > "$out"
  rm -f "${stop:?}"
  (
    while [ ! -e "$stop" ]; do
      t0=$(now_ms)
      "$CLI" list > /dev/null 2>&1 && { t1=$(now_ms); echo $((t1 - t0)) >> "$out"; }
      sleep 0.02
    done
  ) &
  PROBE_PID=$!
}
stop_probe() {
  touch "$1"
  wait "$PROBE_PID"
}

# MCP の stdio ブリッジで tools/call を順に撃つ。stdin は 1 行 1 呼び出し「ツール名<TAB>引数の JSON」。
# stdout は呼び出しごとに 1 行: {"ok": 応答の JSON（文字列なら解釈して）, "err": 断りの文}（id 順）
mcp_calls() {
  local ctl="$TAKO_DISCOVERY_DIR/control.json" i=10 name args
  {
    printf '%s\n' \
      '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3028","version":"0"}}}' \
      '{"jsonrpc":"2.0","method":"notifications/initialized"}'
    while IFS='	' read -r name args; do
      i=$((i + 1))
      printf '{"jsonrpc":"2.0","id":%d,"method":"tools/call","params":{"name":"%s","arguments":%s}}\n' "$i" "$name" "$args"
    done
  } | TAKO_SOCKET="$(jq -r .socket "$ctl")" TAKO_TOKEN="$(jq -r .token "$ctl")" "$CLI" mcp serve 2>/dev/null \
    | jq -c -s '[.[] | select(.id != null and .id > 10)] | sort_by(.id)[]
        | (.result.content[0].text // .error.message // "") as $t
        | if (.result.isError // false) or (.error != null) then {err: $t}
          else {ok: ($t | (try fromjson catch $t))} end'
}

# ③ で撃つ要求の並び（読み取り・書き込み・断り）。MCP と CLI に同じものを渡す
# 1 行 = 「ツール名<TAB>MCP の引数<TAB>CLI の引数（空白区切り。人向けの行を出すものは - ）」
SEQ="$TMP/seq.tsv"
{
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"list"}' 'profiles list'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"list","kind":"solo"}' 'profiles list --solo'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"show","name":"q001"}' 'profiles show q001'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"show","name":"nope"}' 'profiles show nope'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"set","name":"q002","model":"m-3028","effort":"low","env_set":["T3028_C=1"],"projects":["p1","p2"]}' 'profiles set q002 --model m-3028 --effort low --env-set T3028_C=1 --projects p1,p2'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"set","name":"q002","model":"x","clear_model":true}' 'profiles set q002 --model x --clear-model'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"set","name":"q002","cwd":"relative/path"}' 'profiles set q002 --cwd relative/path'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"create","name":"t3028new"}' 'profiles create t3028new'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"create","name":"t3028new"}' 'profiles create t3028new'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"copy","name":"t3028copy","from":"q003"}' 'profiles copy q003 t3028copy'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"delete","name":"t3028new"}' 'profiles delete t3028new'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"delete","name":"default"}' 'profiles delete default'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"bogus"}' '-'
  printf '%s\t%s\t%s\n' tako_orchestrator_accounts '{"action":"list"}' 'accounts list'
  printf '%s\t%s\t%s\n' tako_orchestrator_accounts '{"action":"show","name":"a3"}' 'accounts show a3'
  printf '%s\t%s\t%s\n' tako_orchestrator_accounts '{"action":"add","name":"t3028acc","inherit":true,"description":"合成"}' 'accounts add t3028acc --inherit --description 合成'
  printf '%s\t%s\t%s\n' tako_orchestrator_accounts '{"action":"add","name":"t3028bad"}' 'accounts add t3028bad'
  printf '%s\t%s\t%s\n' tako_orchestrator_accounts '{"action":"remove","name":"a20"}' 'accounts remove a20'
  printf '%s\t%s\t%s\n' tako_orchestrator_accounts '{"action":"remove","name":"nope"}' 'accounts remove nope'
  printf '%s\t%s\t%s\n' tako_orchestrator_projects '{"action":"list"}' '-'
  printf '%s\t%s\t%s\n' tako_orchestrator_projects '{"action":"add","key":"t3028p","cwd":"__WORK__","description":"合成"}' '-'
  printf '%s\t%s\t%s\n' tako_orchestrator_projects '{"action":"add","key":"t3028q"}' '-'
  printf '%s\t%s\t%s\n' tako_orchestrator_projects '{"action":"mcp","key":"p5"}' '-'
  printf '%s\t%s\t%s\n' tako_orchestrator_projects '{"action":"mcp_add","key":"p5","servers":["t3028srv"]}' '-'
  printf '%s\t%s\t%s\n' tako_orchestrator_projects '{"action":"mcp_remove","key":"p5","servers":["t3028srv"]}' '-'
  printf '%s\t%s\t%s\n' tako_orchestrator_projects '{"action":"remove","key":"p0"}' '-'
  printf '%s\t%s\t%s\n' tako_orchestrator_projects '{"action":"remove","key":"nope"}' '-'
  printf '%s\t%s\t%s\n' tako_orchestrator_projects '{"action":"list"}' '-'
  printf '%s\t%s\t%s\n' tako_orchestrator_profiles '{"action":"show","name":"t3028copy"}' 'profiles show t3028copy'
} > "$SEQ"

# 書き込みの結果の写し（主ファイルだけ。世代バックアップは日時を名前に持つので比べない）
snapshot_files() {
  local orch="$1" out="$2" f
  : > "$out"
  for f in projects.yaml accounts.yaml; do
    printf '=== %s\n' "$f" >> "$out"
    cat "$orch/$f" >> "$out" 2>/dev/null
  done
  for f in $(cd "$orch" && command ls profiles/*.yaml solo-profiles/*.yaml 2>/dev/null | sort); do
    printf '=== %s\n' "$f" >> "$out"
    cat "$orch/$f" >> "$out"
  done
}

# 1 回ぶんの GUI を起こして ①〜④ を回す（$1 = 接頭辞・$2 = CLI・$3 = GUI・$4… = GUI へ渡す VAR=VAL）
run_round() {
  local r="$1" cli_src="$2" app_src="$3" i
  shift 3
  local D="$TMP/$r"
  mkdir -p "$D/data" "$D/disc" "$D/orch" "$D/tmpd" "$D/home" "$D/ctl" "$D/acc"
  export TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
    TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_TMUX_SOCKET="t3028-$r-$$" TAKO_LANG=ja
  SOCKETS="$SOCKETS $TAKO_TMUX_SOCKET"
  for p in "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR" "$D/home"; do
    case "$p" in "$TMP"/*) : ;; *) echo "隔離されていない: $p"; exit 1 ;; esac
  done
  command cp -f "$cli_src" "$D/ctl/tako"
  CLI="$D/ctl/tako"
  perl "$GEN" "$D/orch" "$TMP/work" "$D/acc" "$NPROF" "$NPROJ" "$NACC"
  local PERF="$D/data/perf.log"

  APP_BIN="$app_src"
  launch_isolated_gui "$D/app.log" "HOME=$D/home" "SHELL=/bin/zsh" "ZDOTDIR=$TMP/zdot" \
    "PATH=$TMP/bin:$PATH" "TMPDIR=$D/tmpd/" "$@" || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$D/app.log" || { fail "[$r] 隔離 GUI が起動しない"; return; }
  "$CLI" autorename off >/dev/null 2>&1
  sleep 2

  echo
  echo "== [$r] 基準（操作なし 1 秒）の tako list =="
  start_probe "$D/base-ms.txt" "$D/stop"
  sleep 1
  stop_probe "$D/stop"
  echo "    中央 $(median_of "$D/base-ms.txt") / 最大 $(max_of "$D/base-ms.txt")ms（$(wc -l < "$D/base-ms.txt" | tr -d ' ') 回）"
  echo "    profiles $(command ls "$D/orch/profiles" | grep -c '\.yaml$') 件（起動時の自動移行でプロジェクト専用のプロファイルが足される）・projects.yaml $(wc -c < "$D/orch/projects.yaml" | tr -d ' ') バイト"

  echo
  echo "== [$r] ① MCP の list（projects / profiles / accounts を ${REPS} 回ずつ）の間の tako list =="
  : > "$D/mcp-list.tsv"
  for i in $(seq 1 "$REPS"); do
    printf '%s\t%s\n' tako_orchestrator_projects '{"action":"list"}' >> "$D/mcp-list.tsv"
    printf '%s\t%s\n' tako_orchestrator_profiles '{"action":"list"}' >> "$D/mcp-list.tsv"
    printf '%s\t%s\n' tako_orchestrator_accounts '{"action":"list"}' >> "$D/mcp-list.tsv"
  done
  : > "$PERF"
  start_probe "$D/list-ms.txt" "$D/stop"
  sleep 0.3
  mcp_calls < "$D/mcp-list.tsv" > "$D/mcp-list.out"
  sleep 0.3
  stop_probe "$D/stop"
  command cp -f "$PERF" "$D/mcp-perf.log"
  echo "    応答 $(grep -c '"ok"' "$D/mcp-list.out") / $((REPS * 3)) 件・その間の tako list（$(wc -l < "$D/list-ms.txt" | tr -d ' ') 回）: 中央 $(median_of "$D/list-ms.txt") / 最大 $(max_of "$D/list-ms.txt")ms"
  for t in Projects Profiles Accounts; do
    echo "    perf.log の専有 dispatch:Orchestrator$t: $(perf_hits_over "dispatch:Orchestrator$t" 32 "$PERF") 行・最大 $(perf_max "dispatch:Orchestrator$t" "$PERF")ms"
  done
  check_eq "[$r] ① MCP の list はすべて答えた" "$((REPS * 3))" "$(grep -c '"ok"' "$D/mcp-list.out")"
  check_eq "[$r] ① profiles list は置き場の件数と同じ" "$(command ls "$D/orch/profiles" | grep -c '\.yaml$')" \
    "$(sed -n 2p "$D/mcp-list.out" | jq '.ok.profiles | length')"

  echo
  echo "== [$r] ② 設定画面のプロファイルのタブを ${REPS} 回開き直す間の tako list =="
  "$CLI" settings --tab general >/dev/null 2>&1
  sleep 1.5
  : > "$PERF"
  start_probe "$D/settings-ms.txt" "$D/stop"
  sleep 0.3
  for i in $(seq 1 "$REPS"); do
    "$CLI" settings --tab profiles >/dev/null 2>&1
    sleep 0.8
    "$CLI" settings --tab general >/dev/null 2>&1
    sleep 0.3
  done
  stop_probe "$D/stop"
  command cp -f "$PERF" "$D/settings-perf.log"
  echo "    その間の tako list（$(wc -l < "$D/settings-ms.txt" | tr -d ' ') 回）: 中央 $(median_of "$D/settings-ms.txt") / 最大 $(max_of "$D/settings-ms.txt")ms"
  echo "    perf.log の専有（${CONFIG_TAGS}）: $(perf_hits_over "$CONFIG_TAGS" 32 "$PERF") 行・最大 $(perf_max "$CONFIG_TAGS" "$PERF")ms"
  grep 'メインスレッド専有' "$PERF" | sed -E 's/^\[[^]]*\] //' | sort | uniq -c | sort -rn | head -5 | sed 's/^/      /'

  echo
  echo "== [$r] ③ 全 action を MCP で（読み取り・書き込み・断り）=="
  # CLI の側は撃つ直前のこの置き場の写しで回す（GUI の起動時の自動移行 = #916 が書き換えた後の形で比べる）
  command cp -R "$D/orch" "$D/orch-pre-seq"
  sed "s|__WORK__|$TMP/work|g" "$SEQ" | cut -f1,2 | mcp_calls > "$D/seq-mcp.raw"
  sed -e "s|$D|<D>|g" -e "s|$TMP/work|<W>|g" "$D/seq-mcp.raw" > "$D/seq-mcp.norm"
  check_eq "[$r] ③ 全 action が答えた（断りも 1 行）" "$(wc -l < "$SEQ" | tr -d ' ')" "$(wc -l < "$D/seq-mcp.norm" | tr -d ' ')"
  snapshot_files "$D/orch" "$D/files.raw"
  sed -e "s|$D|<D>|g" -e "s|$TMP/work|<W>|g" "$D/files.raw" > "$D/files.norm"

  echo
  echo "== [$r] ④ 並んだ書き込み（MCP を 8 本同時）=="
  local pids=""
  for i in 1 2 3 4 5 6 7 8; do
    printf '%s\t%s\n' tako_orchestrator_profiles "{\"action\":\"set\",\"name\":\"q010\",\"env_set\":[\"T3028_P$i=v$i\"]}" \
      | mcp_calls > "$D/conc-set-$i.out" &
    pids="$pids $!"
    printf '%s\t%s\n' tako_orchestrator_projects "{\"action\":\"add\",\"key\":\"t3028c$i\",\"cwd\":\"$TMP/work\"}" \
      | mcp_calls > "$D/conc-proj-$i.out" &
    pids="$pids $!"
    printf '%s\t%s\n' tako_orchestrator_accounts "{\"action\":\"add\",\"name\":\"t3028c$i\",\"inherit\":true}" \
      | mcp_calls > "$D/conc-acc-$i.out" &
    pids="$pids $!"
  done
  for i in $pids; do wait "$i"; done
  local ok_set=0 ok_proj=0 ok_acc=0
  for i in 1 2 3 4 5 6 7 8; do
    jq -e '.ok' "$D/conc-set-$i.out" > /dev/null 2>&1 && ok_set=$((ok_set + 1))
    jq -e '.ok' "$D/conc-proj-$i.out" > /dev/null 2>&1 && ok_proj=$((ok_proj + 1))
    jq -e '.ok' "$D/conc-acc-$i.out" > /dev/null 2>&1 && ok_acc=$((ok_acc + 1))
  done
  check_eq "[$r] ④ 24 本がすべて答えた（set / projects add / accounts add）" "8/8/8" "$ok_set/$ok_proj/$ok_acc"
  printf '%s\t%s\n' tako_orchestrator_profiles '{"action":"show","name":"q010"}' | mcp_calls > "$D/conc-show.out"
  check_eq "[$r] ④ 同じプロファイルへの 8 本の set が 1 つも消えない（env の T3028_P*）" 8 \
    "$(jq -r '.ok.env // {} | keys[]' "$D/conc-show.out" 2>/dev/null | grep -c '^T3028_P')"
  printf '%s\t%s\n' tako_orchestrator_projects '{"action":"list"}' | mcp_calls > "$D/conc-plist.out"
  check_eq "[$r] ④ 8 本の projects add が 1 つも消えない" 8 \
    "$(jq -r '.ok.projects[].key' "$D/conc-plist.out" 2>/dev/null | grep -c '^t3028c')"
  printf '%s\t%s\n' tako_orchestrator_accounts '{"action":"list"}' | mcp_calls > "$D/conc-alist.out"
  check_eq "[$r] ④ 8 本の accounts add が 1 つも消えない" 8 \
    "$(jq -r '.ok.accounts[].name' "$D/conc-alist.out" 2>/dev/null | grep -c '^t3028c')"
  check_eq "[$r] ④ 並んだ書き込みの後も YAML は読める（3 種の list が断らない）" "ok/ok/ok" \
    "$(jq -r 'if .ok then "ok" else "err" end' "$D/conc-show.out" "$D/conc-plist.out" "$D/conc-alist.out" | paste -sd/ -)"
  check_eq "[$r] ④ GUI は生きている（tako list が通る）" 0 "$("$CLI" list > /dev/null 2>&1; echo $?)"

  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

# ③ の CLI の側（GUI は要らない = 手元で処理する。修正後の回の ③ の直前の置き場の写しへ同じ並びを撃つ）
run_cli_seq() {
  local D="$TMP/cli" tool margs cargs out
  mkdir -p "$D/data" "$D/disc"
  command cp -R "$TMP/new/orch-pre-seq" "$D/orch"
  : > "$D/seq-cli.raw"
  while IFS='	' read -r tool margs cargs; do
    if [ "$cargs" = "-" ]; then
      # 人向けの行を出す action は応答を比べず、書いた結果（YAML）を比べる。書き込みは同じ dispatch を通す
      case "$margs" in
        *'"add"'*)
          # MCP の引数に無い cwd は CLI でも渡さない（`--cwd ""` は空のパスとして通ってしまう）
          if printf '%s' "$margs" | jq -e 'has("cwd")' > /dev/null; then
            out=$(env -i PATH=/usr/bin:/bin HOME="$D" TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
              TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_LANG=ja "$TMP/newbin/tako" orchestrator projects add \
              --key "$(printf '%s' "$margs" | jq -r '.key')" --cwd "$(printf '%s' "$margs" | jq -r '.cwd' | sed "s|__WORK__|$TMP/work|")" \
              --description "$(printf '%s' "$margs" | jq -r '.description // ""')" 2>&1)
          else
            out=$(env -i PATH=/usr/bin:/bin HOME="$D" TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
              TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_LANG=ja "$TMP/newbin/tako" orchestrator projects add \
              --key "$(printf '%s' "$margs" | jq -r '.key')" 2>&1)
          fi ;;
        *'"remove"'*) out=$(env -i PATH=/usr/bin:/bin HOME="$D" TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
          TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_LANG=ja "$TMP/newbin/tako" orchestrator projects remove \
          --key "$(printf '%s' "$margs" | jq -r '.key')" 2>&1) ;;
        *'"mcp_add"'*|*'"mcp_remove"'*) out=$(env -i PATH=/usr/bin:/bin HOME="$D" TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
          TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_LANG=ja "$TMP/newbin/tako" orchestrator projects mcp \
          "$(printf '%s' "$margs" | jq -r '.key')" "$(printf '%s' "$margs" | jq -r '.action | sub("mcp_"; "")')" \
          "$(printf '%s' "$margs" | jq -r '.servers[0]')" 2>&1) ;;
        *) out="" ;;
      esac
      echo "-" >> "$D/seq-cli.raw"
      continue
    fi
    # shellcheck disable=SC2086
    out=$(env -i PATH=/usr/bin:/bin HOME="$D" TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
      TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_LANG=ja "$TMP/newbin/tako" orchestrator $cargs 2>/dev/null)
    if [ -n "$out" ] && printf '%s' "$out" | jq -e . > /dev/null 2>&1; then
      printf '%s' "$out" | jq -c '{ok: .}' >> "$D/seq-cli.raw"
    else
      echo '{"err":"(CLI の断り)"}' >> "$D/seq-cli.raw"
    fi
  done < "$SEQ"
  # 写した置き場の中身はアカウントの置き場を修正後の回（$TMP/new）で指している
  sed -e "s|$D|<D>|g" -e "s|$TMP/new|<D>|g" -e "s|$TMP/work|<W>|g" "$D/seq-cli.raw" > "$D/seq-cli.norm"
  snapshot_files "$D/orch" "$D/files.raw"
  sed -e "s|$D|<D>|g" -e "s|$TMP/new|<D>|g" -e "s|$TMP/work|<W>|g" "$D/files.raw" > "$D/files.norm"
}

ROUNDS=""
if [ -n "${TAKO_3028_PRE_BIN_DIR:-}" ]; then
  run_round pre "$TAKO_3028_PRE_BIN_DIR/tako" "$TAKO_3028_PRE_BIN_DIR/tako-app"
  ROUNDS="pre"
fi
run_round new "$TMP/newbin/tako" "$TMP/newbin/tako-app"
run_round legacy "$TMP/newbin/tako" "$TMP/newbin/tako-app" TAKO_3028_LEGACY=1
ROUNDS="$ROUNDS legacy"
run_cli_seq

echo
echo "== 修正後（既定）の判定 =="
check_lt "① MCP の list の間の tako list の最長の往復（ms）" "$QUICK_MS" "$(max_of "$TMP/new/list-ms.txt")"
check_eq "① perf.log に ${CONFIG_TAGS} の専有（32ms 以上）が出ない" 0 \
  "$(perf_hits_over "$CONFIG_TAGS" 32 "$TMP/new/mcp-perf.log")"
check_lt "② 設定画面を開き直す間の tako list の最長の往復（ms）" "$QUICK_MS" "$(max_of "$TMP/new/settings-ms.txt")"
check_eq "② perf.log に ${CONFIG_TAGS} の専有（32ms 以上）が出ない" 0 \
  "$(perf_hits_over "$CONFIG_TAGS" 32 "$TMP/new/settings-perf.log")"

echo
echo "== A/B（TAKO_3028_LEGACY=1）と修正前のバイナリ: 修正前と同じく UI スレッドで読む =="
for r in $ROUNDS; do
  check_ge "[$r] ① MCP の list の間の tako list は待たされる（ms）" "$QUICK_MS" "$(max_of "$TMP/$r/list-ms.txt")"
  check_ge "[$r] ① perf.log に ${CONFIG_TAGS} の専有が出る" "$REPS" \
    "$(perf_hits_over "$CONFIG_TAGS" 32 "$TMP/$r/mcp-perf.log")"
  check_ge "[$r] ② 設定画面を開き直す間の tako list は待たされる（ms）" "$QUICK_MS" "$(max_of "$TMP/$r/settings-ms.txt")"
  check_ge "[$r] ② perf.log に ${CONFIG_TAGS} の専有が出る" "$REPS" \
    "$(perf_hits_over "$CONFIG_TAGS" 32 "$TMP/$r/settings-perf.log")"
done

echo
echo "== ③ 応答と書き込みの結果は修正前と同じ・CLI と MCP で同じ =="
for base in $ROUNDS; do
  check_eq "③ MCP の全 action の応答（修正後 = ${base}）" "$(cat "$TMP/$base/seq-mcp.norm")" "$(cat "$TMP/new/seq-mcp.norm")"
  check_eq "③ 書き込みの結果の YAML（修正後 = ${base}）" "$(cat "$TMP/$base/files.norm")" "$(cat "$TMP/new/files.norm")"
done
# CLI は JSON を出す action だけ応答を比べる（`-` の行は比べない）。断りは「断った」ことだけを比べる
CLI_VS_MCP_OK=0
CLI_VS_MCP_NG=""
n=0
while IFS= read -r cli_line <&3 && IFS= read -r mcp_line <&4; do
  n=$((n + 1))
  [ "$cli_line" = "-" ] && continue
  case "$cli_line" in
    '{"err"'*) case "$mcp_line" in '{"err"'*) CLI_VS_MCP_OK=$((CLI_VS_MCP_OK + 1)); continue ;; esac ;;
  esac
  if [ "$(printf '%s' "$cli_line" | jq -S -c .)" = "$(printf '%s' "$mcp_line" | jq -S -c .)" ]; then
    CLI_VS_MCP_OK=$((CLI_VS_MCP_OK + 1))
  else
    CLI_VS_MCP_NG="$CLI_VS_MCP_NG $n"
  fi
done 3< "$TMP/cli/seq-cli.norm" 4< "$TMP/new/seq-mcp.norm"
check_eq "③ CLI と MCP の応答が一致しない行（JSON を出す action）" "" "$CLI_VS_MCP_NG"
echo "    一致した行: $CLI_VS_MCP_OK"
check_eq "③ 書き込みの結果の YAML（CLI = MCP の修正後）" "$(cat "$TMP/cli/files.norm")" "$(cat "$TMP/new/files.norm")"

if [ -z "${TAKO_3028_SKIP_VISUAL:-}" ]; then
  echo
  echo "== ⑤ 設定画面で項目を待たずに続けて変える（visual-test の節 profiles-3028）=="
  TAKO_BIN="" APP_BIN=""
  unset TAKO_BIN APP_BIN
  isolated_gui_bins visual-test || exit 1
  for r in vnew vlegacy; do
    D="$TMP/$r"
    mkdir -p "$D/data" "$D/disc" "$D/orch" "$D/tmpd" "$D/home" "$D/acc"
    export TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
      TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_TMUX_SOCKET="t3028-$r-$$" TAKO_LANG=ja
    SOCKETS="$SOCKETS $TAKO_TMUX_SOCKET"
    perl "$GEN" "$D/orch" "$TMP/work" "$D/acc" "$NPROF" "$NPROJ" "$NACC"
    extra=""
    [ "$r" = vlegacy ] && extra="TAKO_3028_LEGACY=1"
    launch_isolated_gui "$D/app.log" "HOME=$D/home" "SHELL=/bin/zsh" "ZDOTDIR=$TMP/zdot" \
      "PATH=$TMP/bin:$PATH" "TMPDIR=$D/tmpd/" TAKO_VISUAL_TEST=1 TAKO_VISUAL_ONLY=profiles-3028 \
      ${extra:+"$extra"} || exit $?
    APP_PID="$ISOLATED_GUI_PID"
    # 節が終わる（プロセスが消える）まで状態で待つ（上限 180 秒）
    for _ in $(seq 1 1800); do
      kill -0 "$APP_PID" 2>/dev/null || break
      sleep 0.1
    done
    stop_isolated_gui "$APP_PID"
    APP_PID=""
    grep -E '^TAKO_3028_|^\[visual 3028\]' "$D/app.log" | sed 's/^/    /'
    if grep -q "TAKO_VISUAL_TEST_OK" "$D/app.log"; then
      pass "[$r] ⑤ visual-test の節 profiles-3028 が緑（TAKO_VISUAL_TEST_OK）"
    else
      fail "[$r] ⑤ visual-test の節 profiles-3028 が緑にならない"
      grep -E "FAILED|panicked|ERROR" "$D/app.log" | tail -5 | sed 's/^/    /'
    fi
  done
fi

if [ -n "${TAKO_3028_EVIDENCE_DIR:-}" ]; then
  mkdir -p "$TAKO_3028_EVIDENCE_DIR"
  for r in pre new legacy cli vnew vlegacy; do
    [ -d "$TMP/$r" ] || continue
    mkdir -p "$TAKO_3028_EVIDENCE_DIR/$r"
    for f in "$TMP/$r"/*.norm "$TMP/$r"/*-perf.log "$TMP/$r"/*-ms.txt "$TMP/$r"/conc-*.out "$TMP/$r"/app.log; do
      [ -f "$f" ] && command cp -f "$f" "$TAKO_3028_EVIDENCE_DIR/$r/"
    done
  done
fi

echo
echo "=========================================="
echo " PASS: $PASS / FAIL: $FAIL"
echo "=========================================="
[ "$FAIL" -eq 0 ]
