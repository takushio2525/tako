#!/usr/bin/env bash
# test-remote-messages-offload-3032.sh — MCP `tako_remote_messages`（会話ログの末尾の正規化）が GUI のメインスレッドで
# 会話ファイル（claude の transcript `.jsonl`）を読まないかの実経路テスト（#3032）
#
# 隔離 GUI（`TAKO_ISOLATED=1`）の一時 HOME の `.claude/projects/<dir>/` へ架空の会話（既定 100 MB・user / assistant を
# 交互・末尾に正規化の分岐 = キュー・通知の集約・requestId の統合・サイドチェーン・壊れた行・書きかけの行）を置き、
# MCP の stdio ブリッジ（`tako mcp serve`）で `tako_remote_messages` を投げる。その最中に 20ms おきに別の IPC
# （`tako list`）を叩き、待たされないか・perf.log に `dispatch:RemoteMessages` の専有が出ないかを測る
# （負荷は作らない。遅さは置いたファイルの大きさだけ）:
#   ① 読みの最中の `tako list` の往復と perf.log の専有（修正後は出ない / A/B と修正前は出る）
#   ② 応答はバイト一致（修正後 = A/B = 修正前のバイナリ）: tail を変えた数通り・tail=0・省略・
#      transcript が無い・空・壊れた行だけ・不正な session_id。日本語表示と英語表示の両方
#   ③ 境界: 同じ会話を 2 本同時に読む（どちらも 1 本のときと同じ応答）・読んでいる最中に transcript へ追記する
#      （応答は壊れず、追記の後の読みは各回で一致）
#   修正前のバイナリ（`TAKO_3032_PRE_BIN_DIR=<dir>` に tako と tako-app）を渡すと、その回の ①② も並べる
#
# **本番の GUI / tmux / data dir / transcript には一切触らない**（置き場は mktemp 配下。GUI の HOME も一時 dir。
# `CLAUDE_CONFIG_DIR` は落とす = 本物の設定 dir を探さない）。窓は仮想ディスプレイ（tako-vd）へ出す。
# 落とすのは自分で起こした GUI だけ。
#
# 使い方: bash scripts/test-remote-messages-offload-3032.sh
#   証拠は TAKO_3032_EVIDENCE_DIR=<dir> へ写す。transcript の大きさは TAKO_3032_TRANSCRIPT_MB（既定 100）
set -uo pipefail

# 本番 tako のペインから回しても CLI が本番の GUI へ繋がないよう、本番が配る env を落とす（#1970）。
# `CLAUDE_CONFIG_DIR` も落とす（会話の所在の走査が本物の設定 dir を見ない）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL TMUX TAKO_3032_LEGACY TAKO_OFFLOAD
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
check_ge() {
  if [ "$3" -ge "$2" ]; then pass "$1（${3}）"; else fail "$1（${2} 以上のはずが ${3}）"; fi
}

for bin in jq perl zsh tmux; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 4; }
done

# 読みを何回繰り返すか
REPS="${TAKO_3032_REPS:-3}"
# 「待たされていない」の上限（ms）。debug ビルドの CLI の起動と `tako list` の往復を含めて余裕を持たせる
QUICK_MS="${TAKO_3032_QUICK_MS:-100}"
# 大きい会話の大きさ（MB）
TRANSCRIPT_MB="${TAKO_3032_TRANSCRIPT_MB:-100}"
# 会話 ID（transcript のファイル名）。大きい会話・小さい会話・空・壊れた行だけ・置かない（無い）・不正な ID
SID_BIG="30320000-0000-4000-8000-000000003032"
SID_SMALL="30320000-0000-4000-8000-0000000005a1"
SID_EMPTY="30320000-0000-4000-8000-0000000000e0"
SID_BROKEN="30320000-0000-4000-8000-0000000000b0"
SID_MISSING="30320000-0000-4000-8000-00000000dead"
SID_INVALID="not/a-session"
# unix ソケットのパス長の上限に当たらないよう短い置き場にする
TMP="$(mktemp -d /tmp/t3032-XXXXXX)"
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

mkdir -p "$TMP/bin" "$TMP/work" "$TMP/zdot" "$TMP/fixture"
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
#   $1 = 書き先・$2 = 本体の大きさ（MB。0 なら本体なし = 末尾の分岐だけ）・$3 = 印（分岐の文に入れる）
GEN="$TMP/gen-transcript.pl"
cat > "$GEN" <<'PL_EOF'
use strict; use warnings; use utf8;
my ($path, $mb, $mark) = @ARGV;
# 引数はバイト列で届くので文字へ戻す（戻さないと :utf8 の出力で二重に符号化される）
utf8::decode($mark);
open my $t, '>:utf8', $path or die "$path: $!";
my $body = "架空の会話の本文で、検証のために同じ長さの文を繰り返している。" x 6;
my $target = $mb * 1024 * 1024;
my $i = 0;
sub ts { my $n = shift; sprintf("2026-12-06T%02d:%02d:%02d.%03dZ", int($n / 3600) % 24, int($n / 60) % 60, $n % 60, $n % 1000) }
while (tell($t) < $target) {
  $i++;
  my $ts = ts($i);
  print $t qq({"type":"user","isSidechain":false,"timestamp":"$ts","message":{"role":"user","content":"利用者の架空の発話 $i: $body"}}\n);
  if ($i % 40 == 0) {
    # 道具の呼び出しと結果（結果の user 行は会話に出ない）
    print $t qq({"type":"assistant","isSidechain":false,"requestId":"req_$i","timestamp":"$ts","message":{"role":"assistant","content":[{"type":"thinking","thinking":"架空の思考 $i"},{"type":"tool_use","name":"Bash","input":{"command":"echo $i","description":"架空のコマンド $i"}}]}}\n);
    print $t qq({"type":"user","isSidechain":false,"timestamp":"$ts","message":{"role":"user","content":[{"type":"tool_result","content":"架空の出力 $i"}]}}\n);
  }
  print $t qq({"type":"assistant","isSidechain":false,"requestId":"req_$i","timestamp":"$ts","message":{"role":"assistant","content":[{"type":"text","text":"架空の応答 $i: $body"}]}}\n);
}
# 末尾の分岐（tail を変えると窓の境界がここを横切る）。3 巡させて同じ形を別の位置に置く
for my $k (1..3) {
  my $n = $i + $k * 100;
  my $ts = ts($n);
  my @lines = (
    # 同じ requestId の 3 行は 1 件へまとまる
    qq({"type":"assistant","requestId":"req_m$k","timestamp":"$ts","message":{"content":[{"type":"text","text":"$mark 統合の前半 $k"}]}}),
    qq({"type":"assistant","requestId":"req_m$k","timestamp":"$ts","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/tmp/fictional-$k.txt"}}]}}),
    qq({"type":"assistant","requestId":"req_m$k","timestamp":"$ts","message":{"content":[{"type":"text","text":"$mark 統合の後半 $k"}]}}),
    # 連続する通知は 1 件へまとまる（count）
    qq({"type":"user","timestamp":"$ts","message":{"content":"<task-notification>架空の通知 $k-a</task-notification>"}}),
    qq({"type":"user","timestamp":"$ts","message":{"content":"<task-notification>架空の通知 $k-b</task-notification>"}}),
    # キューの発話（送信待ち → 送信 → 本物の user 行と突き合わせ）
    qq({"type":"queue-operation","operation":"enqueue","timestamp":"$ts","content":"$mark キューの発話 $k"}),
    qq({"type":"assistant","requestId":"req_q$k","timestamp":"$ts","message":{"content":[{"type":"text","text":"$mark キューの間の応答 $k"}]}}),
    qq({"type":"queue-operation","operation":"dequeue","timestamp":"$ts"}),
    qq({"type":"user","timestamp":"$ts","message":{"content":"$mark キューの発話 $k"}}),
    # サイドチェーン（会話に混ぜない）
    qq({"type":"user","isSidechain":true,"timestamp":"$ts","message":{"content":"サイドチェーンの架空の発話 $k"}}),
    # 壊れた行（JSON でない）
    qq({"type":"user","message":{"content":"閉じていない $k"),
    qq(これは JSON ではない行 $k),
    # 画像つきの発話
    qq({"type":"user","timestamp":"$ts","message":{"content":[{"type":"text","text":"$mark 画像つきの発話 $k"},{"type":"image","source":{"type":"base64","data":"AAAA"}}]}}),
    # 思考だけの応答・知らない種類の行
    qq({"type":"assistant","requestId":"req_t$k","timestamp":"$ts","message":{"content":[{"type":"thinking","thinking":"$mark 架空の思考だけ $k"}]}}),
    qq({"type":"summary","summary":"架空の要約 $k"}),
  );
  print $t "$_\n" for @lines;
}
# 書きかけの最後の行（改行なし）
print $t qq({"type":"assistant","requestId":"req_partial","message":{"content":[{"type":"text","text":"書きかけ);
close $t;
PL_EOF

# 読んでいる最中の追記（決まった中身を少しずつ足す = 各回で同じ最終形になる）。$1 = 書き先・$2 = 行数
APPEND="$TMP/append.pl"
cat > "$APPEND" <<'PL_EOF'
use strict; use warnings; use utf8; use Time::HiRes qw(sleep);
my ($path, $n) = @ARGV;
open my $t, '>>:utf8', $path or die "$path: $!";
for my $i (1..$n) {
  print $t qq({"type":"user","timestamp":"2026-12-06T23:00:00.000Z","message":{"content":"追記した架空の発話 $i"}}\n);
  print $t qq({"type":"assistant","requestId":"req_app$i","timestamp":"2026-12-06T23:00:00.000Z","message":{"content":[{"type":"text","text":"追記した架空の応答 $i"}]}}\n);
  $t->flush;
  sleep(0.0005) if $i % 20 == 0;
}
close $t;
PL_EOF

echo "合成の会話を作ります（${TRANSCRIPT_MB} MB）…"
perl "$GEN" "$TMP/fixture/big.jsonl" "$TRANSCRIPT_MB" "大" || { echo "合成の会話を作れない"; exit 1; }
perl "$GEN" "$TMP/fixture/small.jsonl" 0 "小" || { echo "合成の会話を作れない"; exit 1; }
printf '%s\n' '{"type":"user","message":' 'これは JSON ではない' '{"type":"assistant","message":{"content":[{"type":"text","text":"閉じていない"' \
  > "$TMP/fixture/broken.jsonl"
printf '%s' '{"type":"user","message":{"content":"書きかけ' >> "$TMP/fixture/broken.jsonl"
echo "  大: $(wc -c < "$TMP/fixture/big.jsonl" | tr -d ' ') バイト / $(wc -l < "$TMP/fixture/big.jsonl" | tr -d ' ') 行"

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

# 1 回ぶんの GUI を起こして ①〜③ を回す（$1 = 接頭辞・$2 = CLI・$3 = GUI・$4… = GUI へ渡す VAR=VAL）
run_round() {
  local r="$1" cli_src="$2" app_src="$3" i t0 t1 probe_pid
  shift 3
  local D="$TMP/$r"
  mkdir -p "$D/data" "$D/disc" "$D/orch" "$D/tmpd" "$D/home" "$D/ctl" "$D/out"
  export TAKO_ISOLATED=1 TAKO_DATA_DIR="$D/data" TAKO_DISCOVERY_DIR="$D/disc" \
    TAKO_ORCHESTRATOR_DIR="$D/orch" TAKO_TMUX_SOCKET="t3032-$r-$$" TAKO_LANG=ja
  SOCKETS="$SOCKETS $TAKO_TMUX_SOCKET"
  for p in "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR" "$D/home"; do
    case "$p" in "$TMP"/*) : ;; *) echo "隔離されていない: $p"; exit 1 ;; esac
  done
  command cp -f "$cli_src" "$D/ctl/tako"
  CLI="$D/ctl/tako"
  # 会話の置き場（一時 HOME の既定の設定 dir）。大きい会話は回ごとに複製する（③ で追記するため。APFS は複製が即時）
  local P="$D/home/.claude/projects"
  mkdir -p "$P/-fictional-project-a" "$P/-fictional-project-b"
  for i in 1 2 3 4 5 6 7 8; do mkdir -p "$P/-fictional-project-pad-$i"; done
  command cp -c -f "$TMP/fixture/big.jsonl" "$P/-fictional-project-b/$SID_BIG.jsonl" 2>/dev/null \
    || command cp -f "$TMP/fixture/big.jsonl" "$P/-fictional-project-b/$SID_BIG.jsonl"
  command cp -f "$TMP/fixture/small.jsonl" "$P/-fictional-project-a/$SID_SMALL.jsonl"
  command cp -f "$TMP/fixture/broken.jsonl" "$P/-fictional-project-a/$SID_BROKEN.jsonl"
  : > "$P/-fictional-project-a/$SID_EMPTY.jsonl"
  local PERF="$D/data/perf.log"

  APP_BIN="$app_src"
  launch_isolated_gui "$D/app.log" "HOME=$D/home" "SHELL=/bin/zsh" "ZDOTDIR=$TMP/zdot" \
    "PATH=$TMP/bin:$PATH" "TMPDIR=$D/tmpd/" "$@" || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$D/app.log" || { fail "[$r] 隔離 GUI が起動しない"; return; }
  "$CLI" autorename off >/dev/null 2>&1
  sleep 2

  # MCP の stdio ブリッジで `tako_remote_messages` を 1 回呼び、id 2 の応答の行をそのまま出す（$1 = arguments の JSON）
  mcp_messages() {
    local ctl="$TAKO_DISCOVERY_DIR/control.json"
    printf '%s\n' \
      '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t3032","version":"0"}}}' \
      '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
      "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"tako_remote_messages\",\"arguments\":$1}}" \
      | TAKO_SOCKET="$(jq -r .socket "$ctl")" TAKO_TOKEN="$(jq -r .token "$ctl")" "$CLI" mcp serve 2>/dev/null \
      | perl -ne 'print if /"id":2[,}]/'
  }
  # 20ms おきの `tako list` の往復（ms）を $1 へ溜める。止めるのは $1.stop を置いたとき
  start_probe() {
    rm -f "${1:?}.stop"
    : > "$1"
    (
      while [ ! -e "$1.stop" ]; do
        t0=$(now_ms)
        "$CLI" list > /dev/null 2>&1 && { t1=$(now_ms); echo $((t1 - t0)) >> "$1"; }
        sleep 0.02
      done
    ) &
    probe_pid=$!
  }
  stop_probe() {
    touch "$1.stop"
    wait "$probe_pid"
  }

  echo
  echo "== [$r] 基準: 何もしない 1 秒の tako list =="
  start_probe "$D/base-ms.txt"
  sleep 1
  stop_probe "$D/base-ms.txt"
  echo "    tako list（$(wc -l < "$D/base-ms.txt" | tr -d ' ') 回）: 中央 $(median_of "$D/base-ms.txt") / 最大 $(max_of "$D/base-ms.txt")ms"

  echo
  echo "== [$r] ① ${TRANSCRIPT_MB} MB の会話の末尾 30 件を ${REPS} 回読む間の tako list =="
  # 1 回目は温めない（会話の所在の走査も含めて測る）
  : > "$PERF"
  : > "$D/read-ms.txt"
  start_probe "$D/list-ms.txt"
  sleep 0.3
  for i in $(seq 1 "$REPS"); do
    t0=$(now_ms)
    mcp_messages "{\"session_id\":\"$SID_BIG\",\"tail\":30}" > "$D/out/read-$i.json"
    t1=$(now_ms)
    echo $((t1 - t0)) >> "$D/read-ms.txt"
    sleep 0.2
  done
  stop_probe "$D/list-ms.txt"
  sleep 0.5
  command cp -f "$PERF" "$D/read-perf.log"
  echo "    MCP の応答まで: 中央 $(median_of "$D/read-ms.txt") / 最大 $(max_of "$D/read-ms.txt")ms・その間の tako list（$(wc -l < "$D/list-ms.txt" | tr -d ' ') 回）: 中央 $(median_of "$D/list-ms.txt") / 最大 $(max_of "$D/list-ms.txt")ms"
  echo "    perf.log の専有（dispatch:RemoteMessages / offload_prepare:RemoteMessages）: $(perf_hits_over 'dispatch:RemoteMessages|offload_prepare:RemoteMessages' 32 "$PERF") 行・最大 $(perf_max 'dispatch:RemoteMessages|offload_prepare:RemoteMessages' "$PERF")ms"
  grep -E "メインスレッド専有: (dispatch|offload_prepare):RemoteMessages" "$PERF" | sed -E 's/^\[[^]]*\] /    /' | head -5
  check_eq "[$r] ① 末尾 30 件を返した" 30 \
    "$(jq -r '.result.content[0].text | fromjson | .messages | length' "$D/out/read-1.json" 2>/dev/null)"
  local same=1
  for i in $(seq 2 "$REPS"); do cmp -s "$D/out/read-1.json" "$D/out/read-$i.json" || same=0; done
  check_eq "[$r] ① ${REPS} 回の応答はどれも同じ" 1 "$same"

  echo
  echo "== [$r] ② 応答のバイト一致の材料（tail・境界・日英）=="
  local lang name args
  for lang in ja en; do
    "$CLI" lang "$lang" > /dev/null 2>&1
    for spec in \
      "big-omit|{\"session_id\":\"$SID_BIG\"}" \
      "big-0|{\"session_id\":\"$SID_BIG\",\"tail\":0}" \
      "big-1|{\"session_id\":\"$SID_BIG\",\"tail\":1}" \
      "big-7|{\"session_id\":\"$SID_BIG\",\"tail\":7}" \
      "big-77|{\"session_id\":\"$SID_BIG\",\"tail\":77}" \
      "big-400|{\"session_id\":\"$SID_BIG\",\"tail\":400}" \
      "small-omit|{\"session_id\":\"$SID_SMALL\"}" \
      "small-1|{\"session_id\":\"$SID_SMALL\",\"tail\":1}" \
      "small-3|{\"session_id\":\"$SID_SMALL\",\"tail\":3}" \
      "small-1000|{\"session_id\":\"$SID_SMALL\",\"tail\":1000}" \
      "empty|{\"session_id\":\"$SID_EMPTY\",\"tail\":30}" \
      "broken|{\"session_id\":\"$SID_BROKEN\",\"tail\":30}" \
      "missing|{\"session_id\":\"$SID_MISSING\",\"tail\":30}" \
      "invalid|{\"session_id\":\"$SID_INVALID\",\"tail\":30}"; do
      name="${spec%%|*}"
      args="${spec#*|}"
      mcp_messages "$args" > "$D/out/cmp-$lang-$name.json"
    done
  done
  "$CLI" lang ja > /dev/null 2>&1
  check_eq "[$r] ② 無い会話は断る（isError）" true "$(jq -r '.result.isError' "$D/out/cmp-ja-missing.json" 2>/dev/null)"
  check_eq "[$r] ② 空の会話は 0 件" 0 \
    "$(jq -r '.result.content[0].text | fromjson | .messages | length' "$D/out/cmp-ja-empty.json" 2>/dev/null)"
  check_eq "[$r] ② tail=0 は 1 件（normalize の下限）" 1 \
    "$(jq -r '.result.content[0].text | fromjson | .messages | length' "$D/out/cmp-ja-big-0.json" 2>/dev/null)"
  if cmp -s "$D/out/cmp-ja-missing.json" "$D/out/cmp-en-missing.json"; then
    fail "[$r] ② 断りの文が表示言語で変わらない（日英が同じ）"
  else
    pass "[$r] ② 断りの文は表示言語で変わる（日 / 英）"
  fi

  echo
  echo "== [$r] ③ 境界 =="
  # (a) 同じ会話を 2 本同時に読む
  : > "$PERF"
  start_probe "$D/conc-list-ms.txt"
  sleep 0.2
  mcp_messages "{\"session_id\":\"$SID_BIG\",\"tail\":30}" > "$D/out/conc-1.json" &
  local c1=$!
  mcp_messages "{\"session_id\":\"$SID_BIG\",\"tail\":30}" > "$D/out/conc-2.json" &
  local c2=$!
  wait "$c1"
  wait "$c2"
  stop_probe "$D/conc-list-ms.txt"
  command cp -f "$PERF" "$D/conc-perf.log"
  echo "    同時 2 本の間の tako list: 最大 $(max_of "$D/conc-list-ms.txt")ms・専有 $(perf_hits_over 'dispatch:RemoteMessages|offload_prepare:RemoteMessages' 32 "$PERF") 行"
  check_eq "[$r] ③ 同時の 1 本目は 1 本のときと同じ応答" "$(cat "$D/out/read-1.json")" "$(cat "$D/out/conc-1.json")"
  check_eq "[$r] ③ 同時の 2 本目は 1 本のときと同じ応答" "$(cat "$D/out/read-1.json")" "$(cat "$D/out/conc-2.json")"
  # (b) 読んでいる最中に追記する（決まった 6000 行を少しずつ）
  : > "$PERF"
  start_probe "$D/append-list-ms.txt"
  sleep 0.2
  mcp_messages "{\"session_id\":\"$SID_BIG\",\"tail\":30}" > "$D/out/during-append.json" &
  local m1=$!
  sleep 0.1
  perl "$APPEND" "$P/-fictional-project-b/$SID_BIG.jsonl" 3000 &
  local a1=$!
  wait "$m1"
  wait "$a1"
  stop_probe "$D/append-list-ms.txt"
  command cp -f "$PERF" "$D/append-perf.log"
  echo "    追記の最中の tako list: 最大 $(max_of "$D/append-list-ms.txt")ms・専有 $(perf_hits_over 'dispatch:RemoteMessages|offload_prepare:RemoteMessages' 32 "$PERF") 行"
  check_eq "[$r] ③ 追記の最中の読みも 30 件を返す（壊れない）" "false/30" \
    "$(jq -r '"\(.result.isError // false)/\(.result.content[0].text | fromjson | .messages | length)"' "$D/out/during-append.json" 2>/dev/null)"
  mcp_messages "{\"session_id\":\"$SID_BIG\",\"tail\":30}" > "$D/out/after-append.json"
  check_eq "[$r] ③ 追記の後の末尾は追記した最後の応答" "追記した架空の応答 3000" \
    "$(jq -r '.result.content[0].text | fromjson | .messages[-1].text' "$D/out/after-append.json" 2>/dev/null)"

  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

if [ -n "${TAKO_3032_PRE_BIN_DIR:-}" ]; then
  run_round pre "$TAKO_3032_PRE_BIN_DIR/tako" "$TAKO_3032_PRE_BIN_DIR/tako-app"
fi
run_round new "$NEW_CLI_SRC" "$NEW_APP_SRC"
run_round legacy "$NEW_CLI_SRC" "$NEW_APP_SRC" TAKO_3032_LEGACY=1

echo
echo "== 修正後（既定）の判定 =="
check_lt "① 読みの最中の tako list の最長の往復（ms）" "$QUICK_MS" "$(max_of "$TMP/new/list-ms.txt")"
check_eq "① perf.log に dispatch:RemoteMessages / offload_prepare:RemoteMessages の専有（32ms 以上）が出ない" 0 \
  "$(perf_hits_over 'dispatch:RemoteMessages|offload_prepare:RemoteMessages' 32 "$TMP/new/read-perf.log")"
check_lt "③ 同時 2 本の最中の tako list の最長の往復（ms）" "$QUICK_MS" "$(max_of "$TMP/new/conc-list-ms.txt")"
check_lt "③ 追記の最中の tako list の最長の往復（ms）" "$QUICK_MS" "$(max_of "$TMP/new/append-list-ms.txt")"

echo
echo "== A/B（TAKO_3032_LEGACY=1）の判定: 修正前と同じく UI スレッドで読む =="
check_ge "A/B ① 読みの最中の tako list は待たされる（ms）" "$QUICK_MS" "$(max_of "$TMP/legacy/list-ms.txt")"
check_ge "A/B ① perf.log に dispatch:RemoteMessages の専有が出る" "$REPS" \
  "$(perf_hits_over 'dispatch:RemoteMessages' 32 "$TMP/legacy/read-perf.log")"
if [ -n "${TAKO_3032_PRE_BIN_DIR:-}" ]; then
  check_ge "修正前のバイナリ ① 読みの最中の tako list は待たされる（ms）" "$QUICK_MS" "$(max_of "$TMP/pre/list-ms.txt")"
  check_ge "修正前のバイナリ ① perf.log に dispatch:RemoteMessages の専有が出る" "$REPS" \
    "$(perf_hits_over 'dispatch:RemoteMessages' 32 "$TMP/pre/read-perf.log")"
fi

echo
echo "== ② 応答のバイト一致（修正後 = A/B / 修正前のバイナリ）=="
ROUNDS="legacy"
[ -n "${TAKO_3032_PRE_BIN_DIR:-}" ] && ROUNDS="pre legacy"
for base in $ROUNDS; do
  n_same=0
  n_all=0
  for f in "$TMP/new/out/"*.json; do
    name=$(basename "$f")
    # 追記の最中の読みは追記の進み具合で末尾が変わる（③ で壊れないことだけを見る）
    [ "$name" = during-append.json ] && continue
    n_all=$((n_all + 1))
    if cmp -s "$f" "$TMP/$base/out/$name"; then
      n_same=$((n_same + 1))
    else
      fail "② ${name}（修正後 ≠ ${base}）"
    fi
  done
  check_eq "② 修正後と ${base} で応答がバイト一致した件数（全 ${n_all} 件）" "$n_all" "$n_same"
done

if [ -n "${TAKO_3032_EVIDENCE_DIR:-}" ]; then
  mkdir -p "$TAKO_3032_EVIDENCE_DIR"
  for r in pre new legacy; do
    [ -d "$TMP/$r" ] || continue
    mkdir -p "$TAKO_3032_EVIDENCE_DIR/$r"
    for f in "$TMP/$r"/*-perf.log "$TMP/$r"/*-ms.txt; do
      [ -f "$f" ] && command cp -f "$f" "$TAKO_3032_EVIDENCE_DIR/$r/"
    done
    command cp -R "$TMP/$r/out" "$TAKO_3032_EVIDENCE_DIR/$r/"
  done
fi

echo
echo "=========================================="
echo " PASS: $PASS / FAIL: $FAIL"
echo "=========================================="
[ "$FAIL" -eq 0 ]
