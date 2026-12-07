#!/usr/bin/env bash
# test-transcript-tail-3042.sh — 会話ログの末尾の読み（#3042）の実経路テストと計測
#
# 会話の末尾を返す読み（MCP `tako_remote_messages`・スマホ・CLI `tako remote messages`・GUI モードのチャット）は、
# #3042 から末尾読みの 1 実装（`transcript_tail::read_tail`）を通る。ここは架空の会話（既定 100 MB）で、
#   ① CLI `tako remote messages`（1 実装を CLI のプロセスで呼ぶ）の応答までの時間を、修正前のバイナリ
#      （`TAKO_3042_PRE_CLI=<tako>`）/ A/B（`TAKO_3042_LEGACY=1`）/ 修正後で並べる。応答は cmp でバイト一致
#      （tail を変えた数通り・境界の形・空・壊れた行だけ・UTF-8 でない行を含む会話（#3050 から打ち切らない。#3050 より前のバイナリとは比べない）・送信待ちの印が密な会話・
#      無い会話・不正な ID）
#   ② 隔離 GUI（`TAKO_ISOLATED=1`・窓は仮想ディスプレイ tako-vd）へ MCP の stdio ブリッジで `tako_remote_messages` を
#      投げ、修正後と A/B の応答までの時間と応答のバイト一致（tail・境界・日英）を見る
# を測る。release で測るときは `TAKO_3042_PROFILE=release`（② は飛ばす = CLI だけを release で建てる）。
#
# **本番の GUI / tmux / data dir / transcript には一切触らない**（置き場は mktemp 配下。HOME も一時 dir。
# `CLAUDE_CONFIG_DIR` は落とす = 本物の設定 dir を探さない）。会話はすべて架空の文で、本物の会話は読まない。
# 落とすのは自分で起こした GUI だけ。
#
# 使い方: bash scripts/test-transcript-tail-3042.sh
#   TAKO_3042_PRE_CLI=<修正前の tako>  修正前のバイナリ（無ければ ① は A/B と修正後だけ）
#   TAKO_3042_PROFILE=release           CLI を release で建てて ① だけ測る
#   TAKO_3042_TRANSCRIPT_MB=<MB>        大きい会話の大きさ（既定 100）
#   TAKO_3042_REPS=<回>                 時間を測る回数（既定 5。中央値を出す）
#   TAKO_3042_EVIDENCE_DIR=<dir>        応答と時間の記録を写す先
set -uo pipefail

# 本番 tako のペインから回しても CLI が本番の GUI へ繋がないよう、本番が配る env を落とす（#1970）。
# `CLAUDE_CONFIG_DIR` も落とす（会話の所在の走査が本物の設定 dir を見ない）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL TMUX TAKO_3042_LEGACY TAKO_3032_LEGACY TAKO_OFFLOAD
unset TAKO_ORCHESTRATOR_ROLE TAKO_PERF_VERBOSE TAKO_BACKEND_SOCKET TAKO_CLI CLAUDE_CONFIG_DIR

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

PROFILE="${TAKO_3042_PROFILE:-debug}"
REPS="${TAKO_3042_REPS:-5}"
TRANSCRIPT_MB="${TAKO_3042_TRANSCRIPT_MB:-100}"
PRE_CLI="${TAKO_3042_PRE_CLI:-}"
# 会話 ID（transcript のファイル名）
SID_BIG="30420000-0000-4000-8000-000000003042"
SID_SMALL="30420000-0000-4000-8000-0000000005a1"
SID_EMPTY="30420000-0000-4000-8000-0000000000e0"
SID_BROKEN="30420000-0000-4000-8000-0000000000b0"
SID_INVALID_UTF8="30420000-0000-4000-8000-0000000000f8"
SID_DENSE="30420000-0000-4000-8000-0000000000de"
SID_MISSING="30420000-0000-4000-8000-00000000dead"
SID_BAD="not/a-session"
# unix ソケットのパス長の上限に当たらないよう短い置き場にする
TMP="$(mktemp -d /tmp/t3042-XXXXXX)"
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

# バイナリ: release（または TAKO_3042_SKIP_GUI=1）は CLI だけを建てて ② を飛ばす。debug は GUI と CLI を建てる
SKIP_GUI="${TAKO_3042_SKIP_GUI:-}"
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
#   $1 = 書き先・$2 = 本体の大きさ（MB。0 なら本体なし = 末尾の分岐だけ）・$3 = 印・$4 = 形
#   形: plain = 本体の途中にもキュー・通知・統合を散らす / dense = 1 巡ごとに届かない送信待ちの印 /
#       invalid = 本体の真ん中に UTF-8 でない行（#3050 から全行の読みも打ち切らない）
GEN="$TMP/gen-transcript.pl"
cat > "$GEN" <<'PL_EOF'
use strict; use warnings; use utf8;
my ($path, $mb, $mark, $shape) = @ARGV;
utf8::decode($mark);
open my $t, '>:utf8', $path or die "$path: $!";
my $body = "架空の会話の本文で、検証のために同じ長さの文を繰り返している。" x 6;
my $target = $mb * 1024 * 1024;
my $i = 0;
my $invalid_done = 0;
sub ts { my $n = shift; sprintf("2026-12-07T%02d:%02d:%02d.%03dZ", int($n / 3600) % 24, int($n / 60) % 60, $n % 60, $n % 1000) }
while (tell($t) < $target) {
  $i++;
  my $ts = ts($i);
  print $t qq({"type":"user","isSidechain":false,"timestamp":"$ts","message":{"role":"user","content":"利用者の架空の発話 $i: $body"}}\n);
  # 道具の往復（同じ requestId の思考・道具・結果・本文）
  if ($i % 5 == 0) {
    print $t qq({"type":"assistant","requestId":"req_$i","timestamp":"$ts","message":{"content":[{"type":"thinking","thinking":"架空の思考 $i"}]}}\n);
    print $t qq({"type":"assistant","requestId":"req_$i","timestamp":"$ts","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"echo $i","description":"架空のコマンド $i"}}]}}\n);
    print $t qq({"type":"user","timestamp":"$ts","message":{"content":[{"type":"tool_result","content":"架空の出力 $i $body"}]}}\n);
  }
  if ($shape eq 'plain' && $i % 50 == 0) {
    # 本体の途中のキューと通知（突き合う送信待ち・集約される通知）
    print $t qq({"type":"queue-operation","operation":"enqueue","timestamp":"$ts","content":"架空のキューの発話 $i"}\n);
    print $t qq({"type":"queue-operation","operation":"dequeue","timestamp":"$ts"}\n);
    print $t qq({"type":"user","timestamp":"$ts","message":{"content":"架空のキューの発話 $i"}}\n);
    print $t qq({"type":"user","timestamp":"$ts","message":{"content":"<task-notification>架空の通知 $i-a</task-notification>"}}\n);
    print $t qq({"type":"user","timestamp":"$ts","message":{"content":"<task-notification>架空の通知 $i-b</task-notification>"}}\n);
  }
  if ($shape eq 'dense') {
    # 届かない送信待ちの印（ターン内へ差し込まれて user 行にならない形）が 1 巡ごとに積まれる
    print $t qq({"type":"queue-operation","operation":"enqueue","timestamp":"$ts","content":"架空の送信待ち $i"}\n);
  }
  if ($shape eq 'invalid' && !$invalid_done && tell($t) > $target / 2) {
    # 途中で切れた多バイト文字（書き込みの途中で落ちた形）。#3050 より前の全行の読みはここで打ち切っていた
    close $t;
    open my $raw, '>>:raw', $path or die "$path: $!";
    print $raw qq({"type":"user","message":{"content":"\xe3\x81"}}\n);
    close $raw;
    open $t, '>>:utf8', $path or die "$path: $!";
    $invalid_done = 1;
  }
  print $t qq({"type":"assistant","requestId":"req_$i","timestamp":"$ts","message":{"role":"assistant","content":[{"type":"text","text":"架空の応答 $i: $body"}]}}\n);
}
# 末尾の分岐（tail を変えると窓の境界がここを横切る）。3 巡させて同じ形を別の位置に置く
for my $k (1..3) {
  my $n = $i + $k * 100;
  my $ts = ts($n);
  my @lines = (
    qq({"type":"assistant","requestId":"req_m$k","timestamp":"$ts","message":{"content":[{"type":"text","text":"$mark 統合の前半 $k"}]}}),
    qq({"type":"assistant","requestId":"req_m$k","timestamp":"$ts","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/tmp/fictional-$k.txt"}}]}}),
    qq({"type":"assistant","requestId":"req_m$k","timestamp":"$ts","message":{"content":[{"type":"text","text":"$mark 統合の後半 $k"}]}}),
    qq({"type":"user","timestamp":"$ts","message":{"content":"<task-notification>架空の通知 $k-a</task-notification>"}}),
    qq({"type":"user","timestamp":"$ts","message":{"content":"<task-notification>架空の通知 $k-b</task-notification>"}}),
    qq({"type":"queue-operation","operation":"enqueue","timestamp":"$ts","content":"$mark キューの発話 $k"}),
    qq({"type":"assistant","requestId":"req_q$k","timestamp":"$ts","message":{"content":[{"type":"text","text":"$mark キューの間の応答 $k"}]}}),
    qq({"type":"queue-operation","operation":"dequeue","timestamp":"$ts"}),
    qq({"type":"user","timestamp":"$ts","message":{"content":"$mark キューの発話 $k"}}),
    qq({"type":"user","isSidechain":true,"timestamp":"$ts","message":{"content":"サイドチェーンの架空の発話 $k"}}),
    qq({"type":"user","message":{"content":"閉じていない $k"),
    qq(これは JSON ではない行 $k),
    qq({"type":"user","timestamp":"$ts","message":{"content":[{"type":"text","text":"$mark 画像つきの発話 $k"},{"type":"image","source":{"type":"base64","data":"AAAA"}}]}}),
    qq({"type":"assistant","requestId":"req_t$k","timestamp":"$ts","message":{"content":[{"type":"thinking","thinking":"$mark 架空の思考だけ $k"}]}}),
    qq({"type":"summary","summary":"架空の要約 $k"}),
    qq({"type":"assistant","requestId":"req_c$k","timestamp":"$ts","message":{"content":[{"type":"text","text":"$mark 選んでください\\n1. 架空の案 A\\n2. 架空の案 B"}]}}),
  );
  print $t "$_\n" for @lines;
}
# 書きかけの最後の行（改行なし）
print $t qq({"type":"assistant","requestId":"req_partial","message":{"content":[{"type":"text","text":"書きかけ);
close $t;
PL_EOF

echo "合成の会話を作ります（大 ${TRANSCRIPT_MB} MB・UTF-8 でない行つき 10 MB・送信待ちの印が密な 40 MB）…"
perl "$GEN" "$TMP/fixture/big.jsonl" "$TRANSCRIPT_MB" "大" plain || { echo "合成の会話を作れない"; exit 1; }
perl "$GEN" "$TMP/fixture/small.jsonl" 0 "小" plain || { echo "合成の会話を作れない"; exit 1; }
perl "$GEN" "$TMP/fixture/invalid.jsonl" 10 "壊" invalid || { echo "合成の会話を作れない"; exit 1; }
perl "$GEN" "$TMP/fixture/dense.jsonl" 40 "密" dense || { echo "合成の会話を作れない"; exit 1; }
printf '%s\n' '{"type":"user","message":' 'これは JSON ではない' '{"type":"assistant","message":{"content":[{"type":"text","text":"閉じていない"' \
  > "$TMP/fixture/broken.jsonl"
printf '%s' '{"type":"user","message":{"content":"書きかけ' >> "$TMP/fixture/broken.jsonl"
for f in big invalid dense; do
  echo "  ${f}: $(wc -c < "$TMP/fixture/$f.jsonl" | tr -d ' ') バイト / $(wc -l < "$TMP/fixture/$f.jsonl" | tr -d ' ') 行"
done

now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time() * 1000'; }
median_of() {
  if [ -s "$1" ]; then sort -n "$1" | awk '{a[NR]=$1} END {print a[int((NR+1)/2)]}'; else echo 999999; fi
}
max_of() {
  if [ -s "$1" ]; then sort -n "$1" | tail -1 | tr -dc '0-9'; else echo 999999; fi
}

# 会話の置き場（一時 HOME の既定の設定 dir）を作る（$1 = HOME）
place_fixtures() {
  local P="$1/.claude/projects" i
  mkdir -p "$P/-fictional-project-a" "$P/-fictional-project-b"
  for i in 1 2 3 4 5 6 7 8; do mkdir -p "$P/-fictional-project-pad-$i"; done
  # APFS は複製が即時（大きい会話を回ごとに写しても重くない）
  command cp -c -f "$TMP/fixture/big.jsonl" "$P/-fictional-project-b/$SID_BIG.jsonl" 2>/dev/null \
    || command cp -f "$TMP/fixture/big.jsonl" "$P/-fictional-project-b/$SID_BIG.jsonl"
  command cp -c -f "$TMP/fixture/dense.jsonl" "$P/-fictional-project-b/$SID_DENSE.jsonl" 2>/dev/null \
    || command cp -f "$TMP/fixture/dense.jsonl" "$P/-fictional-project-b/$SID_DENSE.jsonl"
  command cp -f "$TMP/fixture/invalid.jsonl" "$P/-fictional-project-a/$SID_INVALID_UTF8.jsonl"
  command cp -f "$TMP/fixture/small.jsonl" "$P/-fictional-project-a/$SID_SMALL.jsonl"
  command cp -f "$TMP/fixture/broken.jsonl" "$P/-fictional-project-a/$SID_BROKEN.jsonl"
  : > "$P/-fictional-project-a/$SID_EMPTY.jsonl"
}

# 比べる読みの一覧（名前|会話 ID|tail。tail が空なら省略）
CASES="
big-omit|$SID_BIG|
big-0|$SID_BIG|0
big-1|$SID_BIG|1
big-7|$SID_BIG|7
big-30|$SID_BIG|30
big-50|$SID_BIG|50
big-77|$SID_BIG|77
big-400|$SID_BIG|400
small-omit|$SID_SMALL|
small-1|$SID_SMALL|1
small-3|$SID_SMALL|3
small-1000|$SID_SMALL|1000
empty|$SID_EMPTY|30
broken|$SID_BROKEN|30
invalid-1|$SID_INVALID_UTF8|1
invalid-30|$SID_INVALID_UTF8|30
dense-1|$SID_DENSE|1
dense-30|$SID_DENSE|30
missing|$SID_MISSING|30
bad-id|$SID_BAD|30
"

# ① CLI の 1 回ぶん（$1 = 接頭辞・$2 = CLI・$3… = VAR=VAL）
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
      TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_LANG=ja "$@" "$D/ctl/tako" remote messages "$sid" ${tail:+--tail "$tail"}
  }
  echo
  echo "== ① [$r] CLI: ${TRANSCRIPT_MB} MB の会話の末尾 30 件を ${REPS} 回 =="
  sid="$SID_BIG"
  tail=30
  # 1 回目は数えない（実行ファイルの初回の起動とページキャッシュを温める）
  run_cli "$@" > /dev/null 2>&1
  : > "$D/read-ms.txt"
  for i in $(seq 1 "$REPS"); do
    t0=$(now_ms)
    run_cli "$@" > "$D/read-$i.json" 2>&1
    t1=$(now_ms)
    echo $((t1 - t0)) >> "$D/read-ms.txt"
  done
  echo "    応答まで: 中央 $(median_of "$D/read-ms.txt") / 最大 $(max_of "$D/read-ms.txt")ms（$(tr '\n' ' ' < "$D/read-ms.txt")）"
  check_eq "① [$r] 末尾 30 件を返した" 30 "$(jq -r '.messages | length' "$D/read-1.json" 2>/dev/null)"
  # 比べる読み（標準出力・標準エラー・終了コードをまとめて写す）
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    name="${line%%|*}"
    sid="${line#*|}"
    tail="${sid#*|}"
    sid="${sid%%|*}"
    run_cli "$@" > "$D/out/$name.txt" 2>&1
    echo "exit=$?" >> "$D/out/$name.txt"
  done <<< "$CASES"
}

if [ -n "$PRE_CLI" ]; then
  cli_round pre "$PRE_CLI"
fi
cli_round new "$NEW_CLI_SRC"
cli_round legacy "$NEW_CLI_SRC" TAKO_3042_LEGACY=1

echo
echo "== ① CLI の判定（${PROFILE}）=="
check_eq "① 修正後の big-30 は末尾 30 件" 30 "$(jq -r '.messages | length' "$TMP/cli-new/out/big-30.txt" 2>/dev/null | head -1)"
check_eq "① 無い会話は断る（終了コードが 0 でない）" 1 "$(grep -c '^exit=[1-9]' "$TMP/cli-new/out/missing.txt")"
check_eq "① tail=0 は 1 件（normalize の下限）" 1 "$(jq -r '.messages | length' "$TMP/cli-new/out/big-0.txt" 2>/dev/null | head -1)"
# #3050 から全行の読みも UTF-8 でない行で打ち切らない（壊れた行より後ろの末尾の分岐が出る）
INVALID_TAIL=$(grep -c '壊 キューの発話' "$TMP/cli-new/out/invalid-30.txt")
if [ "$INVALID_TAIL" -gt 0 ]; then
  pass "① UTF-8 でない行の後ろも出す（#3050。${INVALID_TAIL} 行）"
else
  fail "① UTF-8 でない行の後ろが出ない（#3050 より前の打ち切り）"
fi
NEW_MS=$(median_of "$TMP/cli-new/read-ms.txt")
LEGACY_MS=$(median_of "$TMP/cli-legacy/read-ms.txt")
check_lt "① 修正後の応答までの時間（中央・ms）は A/B（${LEGACY_MS}ms）の半分より短い" $((LEGACY_MS / 2)) "$NEW_MS"
ROUNDS="legacy"
[ -n "$PRE_CLI" ] && ROUNDS="pre legacy"
for base in $ROUNDS; do
  n_same=0
  n_all=0
  for f in "$TMP/cli-new/out/"*.txt; do
    name=$(basename "$f")
    # #3050 より前のバイナリは UTF-8 でない行で打ち切るので、その会話（invalid-*）だけは比べない
    # （#3050 で意図して変えた応答。A/B `TAKO_3042_LEGACY=1` の全行の読みとは一致する）
    case "$base:$name" in pre:invalid-*) continue ;; esac
    n_all=$((n_all + 1))
    if cmp -s "$f" "$TMP/cli-$base/out/$name"; then
      n_same=$((n_same + 1))
    else
      fail "① ${name}（修正後 ≠ ${base}）"
    fi
  done
  check_eq "① 修正後と ${base} で応答がバイト一致した件数（全 ${n_all} 件）" "$n_all" "$n_same"
done
if [ -n "$PRE_CLI" ]; then
  echo "    時間（中央）: 修正前 $(median_of "$TMP/cli-pre/read-ms.txt")ms / A/B ${LEGACY_MS}ms / 修正後 ${NEW_MS}ms"
else
  echo "    時間（中央）: A/B ${LEGACY_MS}ms / 修正後 ${NEW_MS}ms"
fi

# ② 隔離 GUI の 1 回ぶん（$1 = 接頭辞・$2 = CLI・$3 = GUI・$4… = GUI へ渡す VAR=VAL）
gui_round() {
  local r="$1" cli_src="$2" app_src="$3" i t0 t1 lang line name sid tail args
  shift 3
  local D="$TMP/gui-$r"
  mkdir -p "$D/data" "$D/disc" "$D/orch" "$D/tmpd" "$D/home" "$D/ctl" "$D/out"
  export TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
    TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_TMUX_SOCKET="t3042-$r-$$" TAKO_LANG=ja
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
  wait_isolated_gui "$D/app.log" || { fail "② [$r] 隔離 GUI が起動しない"; return; }
  "$CLI" autorename off >/dev/null 2>&1
  sleep 2

  # MCP の stdio ブリッジで `tako_remote_messages` を 1 回呼び、id 2 の応答の行をそのまま出す（$1 = arguments の JSON）
  mcp_messages() {
    local ctl="$TAKO_DISCOVERY_DIR/control.json"
    printf '%s\n' \
      '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3042","version":"0"}}}' \
      '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
      "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"tako_remote_messages\",\"arguments\":$1}}" \
      | TAKO_SOCKET="$(jq -r .socket "$ctl")" TAKO_TOKEN="$(jq -r .token "$ctl")" "$CLI" mcp serve 2>/dev/null \
      | perl -ne 'print if /"id":2[,}]/'
  }

  echo
  echo "== ② [$r] MCP: ${TRANSCRIPT_MB} MB の会話の末尾 30 件を ${REPS} 回 =="
  : > "$D/read-ms.txt"
  for i in $(seq 1 "$REPS"); do
    t0=$(now_ms)
    mcp_messages "{\"session_id\":\"$SID_BIG\",\"tail\":30}" > "$D/out/read-$i.json"
    t1=$(now_ms)
    echo $((t1 - t0)) >> "$D/read-ms.txt"
  done
  echo "    MCP の応答まで: 中央 $(median_of "$D/read-ms.txt") / 最大 $(max_of "$D/read-ms.txt")ms（$(tr '\n' ' ' < "$D/read-ms.txt")）"
  check_eq "② [$r] 末尾 30 件を返した" 30 \
    "$(jq -r '.result.content[0].text | fromjson | .messages | length' "$D/out/read-1.json" 2>/dev/null)"

  for lang in ja en; do
    "$CLI" lang "$lang" > /dev/null 2>&1
    while IFS= read -r line; do
      [ -n "$line" ] || continue
      name="${line%%|*}"
      sid="${line#*|}"
      tail="${sid#*|}"
      sid="${sid%%|*}"
      if [ -n "$tail" ]; then
        args="{\"session_id\":\"$sid\",\"tail\":$tail}"
      else
        args="{\"session_id\":\"$sid\"}"
      fi
      mcp_messages "$args" > "$D/out/cmp-$lang-$name.json"
    done <<< "$CASES"
  done
  "$CLI" lang ja > /dev/null 2>&1
  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

if [ -z "$SKIP_GUI" ]; then
  gui_round new "$NEW_CLI_SRC" "$NEW_APP_SRC"
  gui_round legacy "$NEW_CLI_SRC" "$NEW_APP_SRC" TAKO_3042_LEGACY=1

  echo
  echo "== ② MCP の判定 =="
  G_NEW=$(median_of "$TMP/gui-new/read-ms.txt")
  G_LEGACY=$(median_of "$TMP/gui-legacy/read-ms.txt")
  check_lt "② 修正後の MCP の応答までの時間（中央・ms）は A/B（${G_LEGACY}ms）の半分より短い" $((G_LEGACY / 2)) "$G_NEW"
  check_eq "② 無い会話は断る（isError）" true "$(jq -r '.result.isError' "$TMP/gui-new/out/cmp-ja-missing.json" 2>/dev/null)"
  if cmp -s "$TMP/gui-new/out/cmp-ja-missing.json" "$TMP/gui-new/out/cmp-en-missing.json"; then
    fail "② 断りの文が表示言語で変わらない（日英が同じ）"
  else
    pass "② 断りの文は表示言語で変わる（日 / 英）"
  fi
  n_same=0
  n_all=0
  for f in "$TMP/gui-new/out/"*.json; do
    name=$(basename "$f")
    n_all=$((n_all + 1))
    if cmp -s "$f" "$TMP/gui-legacy/out/$name"; then
      n_same=$((n_same + 1))
    else
      fail "② ${name}（修正後 ≠ A/B）"
    fi
  done
  check_eq "② 修正後と A/B で MCP の応答がバイト一致した件数（全 ${n_all} 件）" "$n_all" "$n_same"
  # CLI と MCP は同じ 1 実装（MCP は応答を JSON の文字列で包むので、中身の messages を比べる）
  n_same=0
  n_all=0
  for name in big-omit big-1 big-30 big-400 small-1000 invalid-30 dense-30; do
    n_all=$((n_all + 1))
    a=$(jq -c '.messages' "$TMP/cli-new/out/$name.txt" 2>/dev/null | head -1)
    b=$(jq -r '.result.content[0].text | fromjson | .messages' "$TMP/gui-new/out/cmp-ja-$name.json" 2>/dev/null | jq -c . 2>/dev/null)
    if [ -n "$a" ] && [ "$a" = "$b" ]; then n_same=$((n_same + 1)); else fail "② ${name}（CLI ≠ MCP）"; fi
  done
  check_eq "② CLI と MCP の messages が一致した件数（全 ${n_all} 件）" "$n_all" "$n_same"
  echo "    MCP の時間（中央）: A/B ${G_LEGACY}ms / 修正後 ${G_NEW}ms"
fi

if [ -n "${TAKO_3042_EVIDENCE_DIR:-}" ]; then
  mkdir -p "$TAKO_3042_EVIDENCE_DIR"
  for d in "$TMP"/cli-* "$TMP"/gui-*; do
    [ -d "$d" ] || continue
    r=$(basename "$d")
    mkdir -p "$TAKO_3042_EVIDENCE_DIR/$PROFILE-$r"
    command cp -f "$d/read-ms.txt" "$TAKO_3042_EVIDENCE_DIR/$PROFILE-$r/" 2>/dev/null
    command cp -R "$d/out" "$TAKO_3042_EVIDENCE_DIR/$PROFILE-$r/"
  done
fi

echo
echo "=========================================="
echo " PASS: $PASS / FAIL: ${FAIL}（${PROFILE}）"
echo "=========================================="
[ "$FAIL" -eq 0 ]
