#!/usr/bin/env bash
# test-transcript-nonutf8-3050.sh — 会話ログの UTF-8 でない行（#3050）の実経路テストと計測
#
# 会話ログ（claude の transcript `.jsonl`）の読みは、#3050 から UTF-8 でない行で読みを打ち切らない
# （行は改行のバイトで区切り、UTF-8 でないバイトは U+FFFD へ直す・JSON として読めない行はその行だけ飛ぶ）。
# ここは架空の会話で、
#   ① CLI `tako remote messages` の応答を、修正前のバイナリ（`TAKO_3050_PRE_CLI=<tako>`）/ A/B
#      （`TAKO_3050_LEGACY=1`）/ 修正後で並べる。真ん中に壊れた行（JSON として読める = 文字列の中だけ壊れた・
#      読めない = 壊れたバイトだけ・書きかけで次の行とつながった）を置いた会話で、壊れた行より後ろの発話が
#      修正後だけに出ること、修正前と A/B がバイト一致すること、壊れた行の無い会話は 3 通りがバイト一致すること
#   ② 大きな架空の会話（既定 345 MB・壊れた行なし / 真ん中に 1 行）で、末尾 30 件の応答までの時間を修正前と
#      修正後で並べる（修正後は窓より前を UTF-8 として検査しない）
#   ③ 隔離 GUI（`TAKO_ISOLATED=1`・窓は仮想ディスプレイ tako-vd）へ MCP の stdio ブリッジで
#      `tako_remote_messages` を投げ、修正後と A/B で壊れた行より後ろの発話が出る / 出ないこと・CLI と同じ messages
# を確かめる。release で測るときは `TAKO_3050_PROFILE=release`（③ は飛ばす = CLI だけを release で建てる）。
#
# **本番の GUI / tmux / data dir / transcript には一切触らない**（置き場は mktemp 配下。HOME も一時 dir。
# `CLAUDE_CONFIG_DIR` は落とす = 本物の設定 dir を探さない）。会話はすべて架空の文で、本物の会話は読まない。
# 落とすのは自分で起こした GUI だけ。
#
# 使い方: bash scripts/test-transcript-nonutf8-3050.sh
#   TAKO_3050_PRE_CLI=<修正前の tako>  修正前のバイナリ（無ければ ① ② は A/B と修正後だけ）
#   TAKO_3050_PROFILE=release           CLI を release で建てて ① ② だけ測る
#   TAKO_3050_BIG_MB=<MB>               大きい会話の大きさ（既定 345）
#   TAKO_3050_REPS=<回>                 時間を測る回数（既定 5。中央値を出す）
#   TAKO_3050_EVIDENCE_DIR=<dir>        応答と時間の記録を写す先
set -uo pipefail

# 本番 tako のペインから回しても CLI が本番の GUI へ繋がないよう、本番が配る env を落とす（#1970）。
# `CLAUDE_CONFIG_DIR` も落とす（会話の所在の走査が本物の設定 dir を見ない）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL TMUX TAKO_3042_LEGACY TAKO_3050_LEGACY TAKO_3032_LEGACY
unset TAKO_OFFLOAD TAKO_ORCHESTRATOR_ROLE TAKO_PERF_VERBOSE TAKO_BACKEND_SOCKET TAKO_CLI CLAUDE_CONFIG_DIR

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

for bin in jq perl zsh tmux; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 4; }
done

PROFILE="${TAKO_3050_PROFILE:-debug}"
REPS="${TAKO_3050_REPS:-5}"
BIG_MB="${TAKO_3050_BIG_MB:-345}"
PRE_CLI="${TAKO_3050_PRE_CLI:-}"
# 会話 ID（transcript のファイル名）
SID_MID="30500000-0000-4000-8000-00000000003d"
SID_CLEAN="30500000-0000-4000-8000-0000000000c1"
SID_BIG="30500000-0000-4000-8000-000000000b19"
SID_BIG_BROKEN="30500000-0000-4000-8000-000000000bb0"
# 壊れた行より後ろにだけ出る印
MARK="壊れた行の後の架空の依頼"
# unix ソケットのパス長の上限に当たらないよう短い置き場にする
TMP="$(mktemp -d /tmp/t3050-XXXXXX)"
APP_PID=""
SOCKETS=""

. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
. "$REPO_ROOT/scripts/lib/fake-exec.sh"

cleanup() {
  if [ -n "$APP_PID" ]; then stop_isolated_gui "$APP_PID"; fi
  local s
  for s in $SOCKETS; do tmux -L "$s" kill-server >/dev/null 2>&1; done
  if [ -n "${KEEP:-}" ]; then echo "置き場を残した: $TMP"; else rm -rf "${TMP:?}"; fi
}
trap cleanup EXIT

# バイナリ: release（または TAKO_3050_SKIP_GUI=1）は CLI だけを建てて ③ を飛ばす。debug は GUI と CLI を建てる
SKIP_GUI="${TAKO_3050_SKIP_GUI:-}"
[ "$PROFILE" = release ] && SKIP_GUI=1
if [ -n "$SKIP_GUI" ]; then
  echo "CLI を ${PROFILE} で建てます（最新なら cargo は何もしない）…"
  CLI_BUILD_ARGS=(-p tako-cli --quiet)
  [ "$PROFILE" = release ] && CLI_BUILD_ARGS+=(--release)
  (cd "$REPO_ROOT" && HOME="$(iso_real_home)" run_heavy cargo build ${CLI_BUILD_ARGS[@]+"${CLI_BUILD_ARGS[@]}"}) \
    || { echo "cargo build ${CLI_BUILD_ARGS[*]+${CLI_BUILD_ARGS[*]}} が失敗した"; exit 1; }
  NEW_CLI_SRC="$REPO_ROOT/target/$PROFILE/tako"
else
  isolated_gui_bins || exit 1
  NEW_CLI_SRC="$TAKO_BIN"
  NEW_APP_SRC="$APP_BIN"
fi
[ -x "$NEW_CLI_SRC" ] || { echo "CLI が無い: $NEW_CLI_SRC"; exit 1; }
if [ -n "$PRE_CLI" ] && [ ! -x "$PRE_CLI" ]; then
  echo "修正前の CLI が無い: $PRE_CLI"
  exit 1
fi

mkdir -p "$TMP/bin" "$TMP/zdot" "$TMP/fixture"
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

# 合成の会話（中身はすべて架空の文。本番の会話は読まない）。
#   $1 = 書き先・$2 = 本体の大きさ（MB。0 なら 60 往復だけ）・$3 = 形
#   形: clean = 壊れた行なし / broken = 本体の真ん中に壊れた行 3 種（JSON として読める・読めない・書きかけで
#       次の行とつながった）と、その後ろに印つきの発話
GEN="$TMP/gen-transcript.pl"
cat > "$GEN" <<'PL_EOF'
use strict; use warnings; use utf8;
my ($path, $mb, $shape, $mark) = @ARGV;
utf8::decode($mark);
open my $t, '>:utf8', $path or die "$path: $!";
my $body = "架空の会話の本文で、検証のために同じ長さの文を繰り返している。" x 6;
my $target = $mb * 1024 * 1024;
my $rounds = $mb > 0 ? 0 : 60;
my $i = 0;
my $broken_done = 0;
sub ts { my $n = shift; sprintf("2026-12-07T%02d:%02d:%02d.%03dZ", int($n / 3600) % 24, int($n / 60) % 60, $n % 60, $n % 1000) }
while ($mb > 0 ? tell($t) < $target : $i < $rounds) {
  $i++;
  my $ts = ts($i);
  my $after = $broken_done ? "$mark " : "";
  print $t qq({"type":"user","timestamp":"$ts","message":{"role":"user","content":"${after}利用者の架空の発話 $i: $body"}}\n);
  if ($i % 5 == 0) {
    print $t qq({"type":"assistant","requestId":"req_$i","timestamp":"$ts","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"echo $i"}}]}}\n);
    print $t qq({"type":"user","timestamp":"$ts","message":{"content":[{"type":"tool_result","content":"架空の出力 $i $body"}]}}\n);
  }
  print $t qq({"type":"assistant","requestId":"req_$i","timestamp":"$ts","message":{"role":"assistant","content":[{"type":"text","text":"${after}架空の応答 $i: $body"}]}}\n);
  my $half = $mb > 0 ? tell($t) > $target / 2 : $i >= $rounds / 2;
  if ($shape eq 'broken' && !$broken_done && $half) {
    # 壊れた行 3 種（書き込みの途中で落ちた形）。修正前の全行の読みはここで打ち切る
    close $t;
    open my $raw, '>>:raw', $path or die "$path: $!";
    # JSON として読める（文字列の中の多バイト文字が途中で切れた）= U+FFFD で出る
    print $raw qq({"type":"user","timestamp":"$ts","message":{"content":"\xe3\x81"}}\n);
    # JSON として読めない（壊れたバイトだけ）= その行だけ飛ぶ
    print $raw "\xff\xfe\n";
    # 書きかけで落ち、次の起動の行が改行なしでつながった = その行だけ飛ぶ
    print $raw qq({"type":"assistant","message":{"content":[{"type":"text","text":"\xe3\x81);
    close $raw;
    open $t, '>>:utf8', $path or die "$path: $!";
    print $t qq({"type":"user","message":{"content":"つながって消える架空の発話"}}\n);
    $broken_done = 1;
  }
}
close $t;
PL_EOF

echo "合成の会話を作ります（小 2 本・大 ${BIG_MB} MB を 2 本）…"
perl "$GEN" "$TMP/fixture/mid.jsonl" 0 broken "$MARK" || { echo "合成の会話を作れない"; exit 1; }
perl "$GEN" "$TMP/fixture/clean.jsonl" 0 clean "$MARK" || { echo "合成の会話を作れない"; exit 1; }
perl "$GEN" "$TMP/fixture/big.jsonl" "$BIG_MB" clean "$MARK" || { echo "合成の会話を作れない"; exit 1; }
perl "$GEN" "$TMP/fixture/big-broken.jsonl" "$BIG_MB" broken "$MARK" || { echo "合成の会話を作れない"; exit 1; }
for f in mid clean big big-broken; do
  echo "  ${f}: $(wc -c < "$TMP/fixture/$f.jsonl" | tr -d ' ') バイト / $(wc -l < "$TMP/fixture/$f.jsonl" | tr -d ' ') 行"
done
# 壊れた行が本当に UTF-8 でない（perl の正規表現で UTF-8 として読めない並びを探す）
check_eq "合成の会話の真ん中に UTF-8 でない行がある" 1 \
  "$(perl -ne 'BEGIN{$n=0} $n++ unless utf8::decode(my $c = $_); END{print $n ? 1 : 0}' "$TMP/fixture/mid.jsonl")"

now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time() * 1000'; }
median_of() {
  if [ -s "$1" ]; then sort -n "$1" | awk '{a[NR]=$1} END {print a[int((NR+1)/2)]}'; else echo 999999; fi
}

# 会話の置き場（一時 HOME の既定の設定 dir）を作る（$1 = HOME）
place_fixtures() {
  local P="$1/.claude/projects"
  mkdir -p "$P/-fictional-project-a" "$P/-fictional-project-b"
  # APFS は複製が即時（大きい会話を回ごとに写しても重くない）
  command cp -c -f "$TMP/fixture/big.jsonl" "$P/-fictional-project-b/$SID_BIG.jsonl" 2>/dev/null \
    || command cp -f "$TMP/fixture/big.jsonl" "$P/-fictional-project-b/$SID_BIG.jsonl"
  command cp -c -f "$TMP/fixture/big-broken.jsonl" "$P/-fictional-project-b/$SID_BIG_BROKEN.jsonl" 2>/dev/null \
    || command cp -f "$TMP/fixture/big-broken.jsonl" "$P/-fictional-project-b/$SID_BIG_BROKEN.jsonl"
  command cp -f "$TMP/fixture/mid.jsonl" "$P/-fictional-project-a/$SID_MID.jsonl"
  command cp -f "$TMP/fixture/clean.jsonl" "$P/-fictional-project-a/$SID_CLEAN.jsonl"
}

# 比べる読みの一覧（名前|会話 ID|tail）
CASES="
mid-3|$SID_MID|3
mid-30|$SID_MID|30
mid-200|$SID_MID|200
clean-30|$SID_CLEAN|30
big-30|$SID_BIG|30
big-broken-30|$SID_BIG_BROKEN|30
"

# ① ② CLI の 1 回ぶん（$1 = 接頭辞・$2 = CLI・$3… = VAR=VAL）
cli_round() {
  local r="$1" cli_src="$2" line name sid tail t0 t1 i
  shift 2
  local D="$TMP/cli-$r"
  mkdir -p "$D/data" "$D/disc" "$D/orch" "$D/home" "$D/ctl" "$D/out"
  for p in "$D/data" "$D/disc" "$D/orch" "$D/home"; do
    case "$p" in "$TMP"/*) : ;; *) echo "隔離されていない: $p"; exit 1 ;; esac
  done
  command cp -f "$cli_src" "$D/ctl/tako"
  place_fixtures "$D/home"
  # 本番へ繋がない置き場（#2531 / #2694）。会話は一時 HOME の既定の設定 dir だけを探す
  run_cli() {
    env HOME="$D/home" TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
      TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_LANG=ja "$@" "$D/ctl/tako" remote messages "$sid" --tail "$tail"
  }
  echo
  echo "== ①② [$r] CLI =="
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    name="${line%%|*}"
    sid="${line#*|}"
    tail="${sid#*|}"
    sid="${sid%%|*}"
    run_cli "$@" > "$D/out/$name.txt" 2>&1
    echo "exit=$?" >> "$D/out/$name.txt"
  done <<< "$CASES"
  for name in big big-broken; do
    if [ "$name" = big ]; then sid="$SID_BIG"; else sid="$SID_BIG_BROKEN"; fi
    tail=30
    # 1 回目は数えない（実行ファイルの初回の起動とページキャッシュを温める）
    run_cli "$@" > /dev/null 2>&1
    : > "$D/$name-ms.txt"
    for i in $(seq 1 "$REPS"); do
      t0=$(now_ms)
      run_cli "$@" > /dev/null 2>&1
      t1=$(now_ms)
      echo $((t1 - t0)) >> "$D/$name-ms.txt"
    done
    echo "    ${name}（${BIG_MB} MB）の末尾 30 件の応答まで: 中央 $(median_of "$D/$name-ms.txt")ms（$(tr '\n' ' ' < "$D/$name-ms.txt")）"
  done
}

# 印（壊れた行より後ろにだけある文）が messages に何件出たか
marks_in() { jq -r '.messages[].text // empty' "$1" 2>/dev/null | grep -c "$MARK"; }
# JSON として読める壊れた行（U+FFFD だけの発話）が何件出たか
replaced_in() { jq -r '.messages[] | select(.text == "�") | .role' "$1" 2>/dev/null | grep -c user; }

if [ -n "$PRE_CLI" ]; then
  cli_round pre "$PRE_CLI"
fi
cli_round new "$NEW_CLI_SRC"
cli_round legacy "$NEW_CLI_SRC" TAKO_3050_LEGACY=1

echo
echo "== ① 壊れた行より後ろの発話（印「${MARK}」の件数。${PROFILE}）=="
ROUNDS="new legacy"
[ -n "$PRE_CLI" ] && ROUNDS="pre legacy new"
for r in $ROUNDS; do
  echo "    [$r] mid-3: $(marks_in "$TMP/cli-$r/out/mid-3.txt") 件 / mid-30: $(marks_in "$TMP/cli-$r/out/mid-30.txt") 件 / big-broken-30: $(marks_in "$TMP/cli-$r/out/big-broken-30.txt") 件 / U+FFFD の発話（mid-200）: $(replaced_in "$TMP/cli-$r/out/mid-200.txt") 件"
done
check_eq "① 修正後の mid-3 は末尾 3 件がすべて壊れた行より後ろ" 3 "$(marks_in "$TMP/cli-new/out/mid-3.txt")"
check_eq "① 修正後の big-broken-30 は末尾 30 件がすべて壊れた行より後ろ" 30 "$(marks_in "$TMP/cli-new/out/big-broken-30.txt")"
check_eq "① 修正後は JSON として読める壊れた行を U+FFFD の発話で出す（mid-200）" 1 "$(replaced_in "$TMP/cli-new/out/mid-200.txt")"
if grep -q "つながって消える" "$TMP/cli-new/out/mid-200.txt"; then
  fail "① 書きかけとつながった行（JSON として読めない）が出た"
else
  pass "① 書きかけとつながった行（JSON として読めない）はその行だけ飛ぶ"
fi
check_eq "① A/B（TAKO_3050_LEGACY=1）は壊れた行より後ろを出さない（mid-30）" 0 "$(marks_in "$TMP/cli-legacy/out/mid-30.txt")"
check_eq "① A/B は壊れた行より後ろを出さない（big-broken-30）" 0 "$(marks_in "$TMP/cli-legacy/out/big-broken-30.txt")"
if [ -n "$PRE_CLI" ]; then
  check_eq "① 修正前は壊れた行より後ろを出さない（mid-30）" 0 "$(marks_in "$TMP/cli-pre/out/mid-30.txt")"
  n_same=0
  n_all=0
  for f in "$TMP/cli-pre/out/"*.txt; do
    name=$(basename "$f")
    n_all=$((n_all + 1))
    if cmp -s "$f" "$TMP/cli-legacy/out/$name"; then n_same=$((n_same + 1)); else fail "① ${name}（修正前 ≠ A/B）"; fi
  done
  check_eq "① 修正前と A/B で応答がバイト一致した件数（全 ${n_all} 件）" "$n_all" "$n_same"
fi
# 壊れた行の無い会話は 3 通りとも同じ（応答が変わるのは UTF-8 でない行を含む会話だけ）
for name in clean-30 big-30; do
  for base in $ROUNDS; do
    [ "$base" = new ] && continue
    if cmp -s "$TMP/cli-new/out/$name.txt" "$TMP/cli-$base/out/$name.txt"; then
      pass "① ${name}: 修正後と ${base} がバイト一致"
    else
      fail "① ${name}: 修正後と ${base} が違う"
    fi
  done
done

echo
echo "== ② 大きな会話の末尾 30 件の応答までの時間（中央・ms。${PROFILE}・${BIG_MB} MB）=="
NEW_BIG=$(median_of "$TMP/cli-new/big-ms.txt")
NEW_BROKEN=$(median_of "$TMP/cli-new/big-broken-ms.txt")
LEGACY_BIG=$(median_of "$TMP/cli-legacy/big-ms.txt")
if [ -n "$PRE_CLI" ]; then
  PRE_BIG=$(median_of "$TMP/cli-pre/big-ms.txt")
  PRE_BROKEN=$(median_of "$TMP/cli-pre/big-broken-ms.txt")
  echo "    壊れた行なし: 修正前 ${PRE_BIG} / A/B ${LEGACY_BIG} / 修正後 ${NEW_BIG}"
  echo "    真ん中に壊れた行: 修正前 ${PRE_BROKEN} / A/B $(median_of "$TMP/cli-legacy/big-broken-ms.txt") / 修正後 ${NEW_BROKEN}"
  check_lt "② 壊れた行なしの会話で修正後は修正前より速い" "$PRE_BIG" "$NEW_BIG"
  check_lt "② 真ん中に壊れた行がある会話で修正後は修正前の半分より速い" $((PRE_BROKEN / 2)) "$NEW_BROKEN"
else
  echo "    壊れた行なし: A/B ${LEGACY_BIG} / 修正後 ${NEW_BIG}・真ん中に壊れた行: 修正後 ${NEW_BROKEN}"
fi

# ③ 隔離 GUI の 1 回ぶん（$1 = 接頭辞・$2 = CLI・$3 = GUI・$4… = GUI へ渡す VAR=VAL）
gui_round() {
  local r="$1" cli_src="$2" app_src="$3" line name sid tail
  shift 3
  local D="$TMP/gui-$r"
  mkdir -p "$D/data" "$D/disc" "$D/orch" "$D/tmpd" "$D/home" "$D/ctl" "$D/out"
  export TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
    TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_TMUX_SOCKET="t3050-$r-$$" TAKO_LANG=ja
  SOCKETS="$SOCKETS $TAKO_TMUX_SOCKET"
  for p in "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR" "$D/home"; do
    case "$p" in "$TMP"/*) : ;; *) echo "隔離されていない: $p"; exit 1 ;; esac
  done
  command cp -f "$cli_src" "$D/ctl/tako"
  CLI="$D/ctl/tako"
  place_fixtures "$D/home"

  APP_BIN="$app_src"
  launch_isolated_gui "$D/app.log" "HOME=$D/home" "SHELL=/bin/zsh" "ZDOTDIR=$TMP/zdot" \
    "PATH=$TMP/bin:$PATH" "TMPDIR=$D/tmpd/" "$@" || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$D/app.log" || { fail "③ [$r] 隔離 GUI が起動しない"; return; }
  "$CLI" autorename off >/dev/null 2>&1
  sleep 2

  # MCP の stdio ブリッジで `tako_remote_messages` を 1 回呼び、id 2 の応答の行をそのまま出す（$1 = arguments の JSON）
  mcp_messages() {
    local ctl="$TAKO_DISCOVERY_DIR/control.json"
    printf '%s\n' \
      '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3050","version":"0"}}}' \
      '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
      "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"tako_remote_messages\",\"arguments\":$1}}" \
      | TAKO_SOCKET="$(jq -r .socket "$ctl")" TAKO_TOKEN="$(jq -r .token "$ctl")" "$CLI" mcp serve 2>/dev/null \
      | perl -ne 'print if /"id":2[,}]/'
  }

  echo
  echo "== ③ [$r] MCP =="
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    name="${line%%|*}"
    sid="${line#*|}"
    tail="${sid#*|}"
    sid="${sid%%|*}"
    case "$name" in big*) continue ;; esac
    mcp_messages "{\"session_id\":\"$sid\",\"tail\":$tail}" > "$D/out/$name.json"
    jq -r '.result.content[0].text' "$D/out/$name.json" > "$D/out/$name.txt" 2>/dev/null
  done <<< "$CASES"
  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

if [ -z "$SKIP_GUI" ]; then
  gui_round new "$NEW_CLI_SRC" "$NEW_APP_SRC"
  gui_round legacy "$NEW_CLI_SRC" "$NEW_APP_SRC" TAKO_3050_LEGACY=1

  echo
  echo "== ③ MCP の判定 =="
  for r in legacy new; do
    echo "    [$r] mid-3: $(marks_in "$TMP/gui-$r/out/mid-3.txt") 件 / mid-30: $(marks_in "$TMP/gui-$r/out/mid-30.txt") 件 / U+FFFD の発話（mid-200）: $(replaced_in "$TMP/gui-$r/out/mid-200.txt") 件"
  done
  check_eq "③ 修正後の MCP は壊れた行より後ろの発話を出す（mid-3）" 3 "$(marks_in "$TMP/gui-new/out/mid-3.txt")"
  check_eq "③ A/B の MCP は壊れた行より後ろを出さない（mid-30）" 0 "$(marks_in "$TMP/gui-legacy/out/mid-30.txt")"
  # CLI と MCP は同じ 1 実装（MCP は応答を JSON の文字列で包むので、中身の messages を比べる）
  for r in new legacy; do
    n_same=0
    n_all=0
    for name in mid-3 mid-30 mid-200 clean-30; do
      n_all=$((n_all + 1))
      a=$(jq -c '.messages' "$TMP/cli-$r/out/$name.txt" 2>/dev/null | head -1)
      b=$(jq -c '.messages' "$TMP/gui-$r/out/$name.txt" 2>/dev/null | head -1)
      if [ -n "$a" ] && [ "$a" = "$b" ]; then n_same=$((n_same + 1)); else fail "③ [$r] ${name}（CLI ≠ MCP）"; fi
    done
    check_eq "③ [$r] CLI と MCP の messages が一致した件数（全 ${n_all} 件）" "$n_all" "$n_same"
  done
fi

if [ -n "${TAKO_3050_EVIDENCE_DIR:-}" ]; then
  mkdir -p "$TAKO_3050_EVIDENCE_DIR"
  for d in "$TMP"/cli-* "$TMP"/gui-*; do
    [ -d "$d" ] || continue
    r=$(basename "$d")
    mkdir -p "$TAKO_3050_EVIDENCE_DIR/$PROFILE-$r"
    command cp -f "$d"/*-ms.txt "$TAKO_3050_EVIDENCE_DIR/$PROFILE-$r/" 2>/dev/null
    command cp -R "$d/out" "$TAKO_3050_EVIDENCE_DIR/$PROFILE-$r/"
  done
fi

echo
echo "=========================================="
echo " PASS: $PASS / FAIL: ${FAIL}（${PROFILE}）"
echo "=========================================="
[ "$FAIL" -eq 0 ]
