#!/usr/bin/env bash
# check-claude-mod.sh — tako mod（Claude Code の mod。crates/tako-core/claude-mod）を
# `claude plugin validate --strict` / `claude plugin test` にかけ、設定 dir の skills/tako に置いた写しが
# tako@skills-dir として読まれることを見る（Issue #1892 / #1959）
#
# 使い方:
#   scripts/check-claude-mod.sh                    # 作業ツリーの mod を検査する
#   scripts/check-claude-mod.sh --ref origin/main  # その ref の mod を検査する（夜間リリースはこれ）
#   scripts/check-claude-mod.sh --dir <path>       # 任意の dir の mod を検査する（壊した写しを試す）
#   scripts/check-claude-mod.sh --last             # 記録した直近の結果を出す
#   --record を足すと結果を状態ファイルへ記録する（夜間リリースが付ける）
#
# 背景: mod の API は early access で、Claude Code の更新で mod が読まれなくなっても tako は
# 画面の読み取りへ落ちるだけで壊れはしない（設計書 .agent/plans/2026-10-tako-mod.md §6）。
# 気づけないと「いつの間にか一次ソースが消えていた」になるので、夜間リリース
# （scripts/nightly-release.sh）が毎晩これを回し、落ちたら通知する。
#
# 終了コード: 0 = 合格 / 1 = 不合格（validate・test の失敗、上限での打ち切り、mod を取り出せない）/
#             2 = 引数の誤り / 3 = 未実測（claude が無い。#1879 の受け入れ 8 と同じ扱い）/
#             4 = 合格したが --record の記録を書けない（置き場か権限。#1969）
#
# 利用者の Claude Code の設定には触らない:
#   - 設定 dir（CLAUDE_CONFIG_DIR）は毎回作る使い捨て。claude が書く .claude.json もそこへ入る
#   - mod は一時 dir へ写してから検査する（validate / test が書く型定義をリポジトリへ落とさない）
#   - claude の作業 dir も一時 dir（プロジェクトの .claude/ を読ませない）
#   - 自動更新と不要な通信を止める（検査の途中で claude の実体が入れ替わらない）
#
# 上限: 各段（--version / validate / test）は TAKO_MOD_CHECK_TIMEOUT 秒（既定 60。実測は
# 1 段 1 秒前後）で打ち切り、プロセスグループごと止める（test は子プロセスでテストを走らせる）。
# 前の段で打ち切ったら後ろの段は走らせない。
#
# 落ちた項目（#3154）: 不合格なら `落ちた項目: <名前>` を 1 件 1 行で全部出す（テストは 1 本ずつ名前まで）。
# 段の出力は末尾 20 行しか出さないので、前の方で落ちたテストの名前はここにだけ残る。夜間リリースは
# この行を読んで tako todo（人がやること）へ載せるので、名前に版・コミット・時間を混ぜない
# （混ぜると毎晩「新しい項目が落ちた」に見える）。
#
# 文言一致の自己検査（#1903）: validate / test は終了コード 0 のまま問題を注記に出すことがあるので、
# 注記の文言でも落とす（`.catch` 抜け・テスト 0 本）。文言が Claude Code の更新で変わると
# 否定形の一致は黙って外れるので、**肯定形の行が出ていること**（validate の
# `gating hook with .catch:` = この mod のゲートになるフック・test の要約 `Ran N test(s)`）も
# 要求し、出ていなければ「文言が変わった」で落とす（追加の claude の呼び出しは要らない）。
#
# 記録（--record）: ~/.claude-orchestrator/state/tako-mod-check（夜間リリースの予約と同じ置き場）。
# 検査した claude の版・mod の出どころ・落ちた項目（failed_item= を 1 件 1 行）と、最後に合格した
# claude の版・mod の木を持つ。
# 不合格のときは前回の合格と比べて「Claude Code の更新で壊れた」「mod の変更で壊れた」を出し分ける。
# 記録が読めない（権限・種類）ときは前回と比べずに判定して書き直し、書けないときは結果の行に
# 理由を足す（どちらも結果の行は必ず出す。#1969）。
#
# 使う claude は TAKO_CLAUDE_BIN（自動リネームと同じ名前・同じ意味）、無ければ PATH の claude。
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MOD_PATH="crates/tako-core/claude-mod"
TIMEOUT="${TAKO_MOD_CHECK_TIMEOUT:-60}"
STATE_FILE="${HOME}/.claude-orchestrator/state/tako-mod-check"

MODE="worktree"
SOURCE_ARG=""
RECORD=0

usage() {
  sed -n '5,10p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

while [ $# -gt 0 ]; do
  case "$1" in
    --ref | --dir)
      if [ "$MODE" != worktree ]; then
        echo "エラー: --ref と --dir は 1 つだけ指定する" >&2
        exit 2
      fi
      if [ $# -lt 2 ] || [ -z "$2" ]; then
        echo "エラー: $1 に値が無い" >&2
        exit 2
      fi
      MODE="${1#--}"
      SOURCE_ARG="$2"
      shift 2
      ;;
    --record) RECORD=1; shift ;;
    --last)
      if [ ! -e "$STATE_FILE" ]; then
        echo "記録なし（${STATE_FILE}）"
      elif ! cat "$STATE_FILE" 2> /dev/null; then
        echo "記録が読めない（${STATE_FILE}。権限か種類を確かめる）" >&2
        exit 1
      fi
      exit 0
      ;;
    -h | --help) usage; exit 0 ;;
    *)
      echo "不明な引数: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

case "$TIMEOUT" in
  '' | *[!0-9]* | 0)
    echo "エラー: TAKO_MOD_CHECK_TIMEOUT は 1 以上の整数（秒）: ${TIMEOUT}" >&2
    exit 2
    ;;
esac
if [ "$MODE" = dir ] && [ ! -d "$SOURCE_ARG" ]; then
  echo "エラー: --dir の dir が無い: ${SOURCE_ARG}" >&2
  exit 2
fi

# --- 後始末 -------------------------------------------------------------------
WORK=""
JOB_PID=""

kill_job() {
  [ -n "$JOB_PID" ] || return 0
  { kill -TERM -- "-$JOB_PID" || true; sleep 1; kill -KILL -- "-$JOB_PID" || true; wait "$JOB_PID" || true; } 2>/dev/null
  JOB_PID=""
}

cleanup() {
  kill_job
  if [ -n "$WORK" ]; then rm -rf "$WORK"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "tako mod の検査"
trap 'exit 130' INT TERM

WORK="$(mktemp -d "${TMPDIR:-/tmp}/tako-mod-check-XXXXXX")"
# TMPDIR の末尾の / で `//` が混ざると、claude が出す正規化したパスと一致せず伏せられない
WORK="$(cd "$WORK" && pwd)"
WORK_REAL="$(cd "$WORK" && pwd -P)"
mkdir -p "$WORK/config" "$WORK/cwd"

# 出力に出るパスを短くする（一時 dir とホームを伏せる。ログに実ユーザー名を残さない）
mask() {
  sed -e "s#${WORK}/mod#<mod>#g" -e "s#${WORK_REAL}/mod#<mod>#g" \
    -e "s#${WORK}#<work>#g" -e "s#${WORK_REAL}#<work>#g" -e "s#${HOME}#~#g"
}

# run_step <秒> <出力ファイル> <コマンド...>
#   上限つきで走らせる。打ち切ったら 124。set -m で自分のプロセスグループに入れるので、
#   claude が起こした子（test のテストランナー）までまとめて止められる（launchd の
#   制御端末なしでも効くことを実測済み）
run_step() {
  local secs="$1" out="$2" i=0 rc=0
  shift 2
  set -m
  (cd "$WORK/cwd" && "$@") < /dev/null > "$out" 2>&1 &
  JOB_PID=$!
  set +m
  while kill -0 "$JOB_PID" 2>/dev/null; do
    if [ "$i" -ge $((secs * 5)) ]; then
      kill_job
      return 124
    fi
    sleep 0.2
    i=$((i + 1))
  done
  wait "$JOB_PID" || rc=$?
  JOB_PID=""
  return "$rc"
}

# 利用者の設定から切り離した claude（設定 dir は使い捨て。tako のペインの印も渡さない）
isolated_claude() {
  env -u CLAUDECODE -u CLAUDE_CODE_SESSION_ID -u CLAUDE_CODE_CHILD_SESSION \
    -u CLAUDE_CODE_ENTRYPOINT -u CLAUDE_CODE_PLUGIN_DIRS \
    -u TAKO_PANE_ID -u TAKO_CLI -u TAKO_SOCKET -u TAKO_TOKEN \
    CLAUDE_CONFIG_DIR="$WORK/config" DISABLE_AUTOUPDATER=1 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 \
    "$CLAUDE" "$@"
}

# 記録は 1 回だけ読む。読めない（権限・種類）なら前回の合格と比べずに判定し、理由を結果の行へ足す
# （#1969。旧版は sed が読めずに set -e で死に、結果の行が無いまま exit 1 = 夜間の通知の本文が空だった）
STATE_TEXT=""
STATE_NOTE=""
if [ -e "$STATE_FILE" ] && ! STATE_TEXT="$(cat "$STATE_FILE" 2> /dev/null)"; then
  STATE_TEXT=""
  STATE_NOTE="前回の記録が読めない（権限か種類。前回の合格と比べていない）"
fi

state_get() {
  printf '%s\n' "$STATE_TEXT" | sed -n "s/^$1=//p" | tail -1
}

# --- 結果の組み立てと記録 ---------------------------------------------------------
CLAUDE=""
CLAUDE_VERSION=""
MOD_SOURCE=""
MOD_TREE=""
VALIDATE="skipped"
TEST="skipped"
SKILLS_DIR="skipped"
FAILED=""
FAILED_ITEMS="$WORK/failed-items"
: > "$FAILED_ITEMS"
PREV_PASS_VERSION="$(state_get last_pass_claude_version)"
PREV_PASS_TREE="$(state_get last_pass_mod_tree)"
PREV_PASS_AT="$(state_get last_pass_at)"

# 不合格のとき、前回の合格と比べて何が変わったかを 1 句で言う
cause_hint() {
  [ -n "$PREV_PASS_VERSION" ] || return 0
  local tree_changed=unknown
  if [ -n "$MOD_TREE" ] && [ -n "$PREV_PASS_TREE" ]; then
    if [ "$MOD_TREE" = "$PREV_PASS_TREE" ]; then tree_changed=no; else tree_changed=yes; fi
  fi
  if [ "$CLAUDE_VERSION" != "$PREV_PASS_VERSION" ]; then
    if [ "$tree_changed" = yes ]; then
      printf '%s' "前回合格は claude ${PREV_PASS_VERSION}（${PREV_PASS_AT}）。Claude Code の更新と mod の変更が重なった"
    else
      printf '%s' "前回合格は claude ${PREV_PASS_VERSION}（${PREV_PASS_AT}）= Claude Code の更新で壊れた可能性"
    fi
  elif [ "$tree_changed" = yes ]; then
    printf '%s' "claude は前回合格と同じ ${CLAUDE_VERSION} = mod の変更で壊れた可能性"
  elif [ "$tree_changed" = no ]; then
    printf '%s' "前回合格と同じ claude・同じ mod（検査環境の揺れの可能性）"
  fi
}

# write_state <result> <結果の本文>: 記録を書く。書けなければ 1（呼び手が結果の行に理由を足す。#1969）
write_state() {
  local result="$1" summary="$2" now pass_at pass_ver pass_tree tmp
  now="$(date '+%Y-%m-%dT%H:%M:%S%z')"
  pass_at="$PREV_PASS_AT"
  pass_ver="$PREV_PASS_VERSION"
  pass_tree="$PREV_PASS_TREE"
  if [ "$result" = pass ]; then
    pass_at="$now"
    pass_ver="$CLAUDE_VERSION"
    pass_tree="$MOD_TREE"
  fi
  mkdir -p "$(dirname "$STATE_FILE")" 2> /dev/null || return 1
  tmp="${STATE_FILE}.tmp.$$"
  if ! {
    echo "# tako mod の検査（scripts/check-claude-mod.sh --record。Issue #1892）の直近の結果。手で書き換えない"
    echo "checked_at=${now}"
    echo "result=${result}"
    echo "claude_version=${CLAUDE_VERSION}"
    echo "claude_path=$(printf '%s' "$CLAUDE" | mask)"
    echo "mod_source=${MOD_SOURCE}"
    echo "mod_tree=${MOD_TREE}"
    echo "validate=${VALIDATE}"
    echo "test=${TEST}"
    echo "skills_dir=${SKILLS_DIR}"
    sed 's/^/failed_item=/' "$FAILED_ITEMS"
    echo "summary=${summary}"
    echo "last_pass_at=${pass_at}"
    echo "last_pass_claude_version=${pass_ver}"
    echo "last_pass_mod_tree=${pass_tree}"
  } 2> /dev/null > "$tmp" || ! mv -f "$tmp" "$STATE_FILE" 2> /dev/null; then
    rm -f "$tmp" 2> /dev/null || true
    return 1
  fi
}

# failed_stage <段の名前> [落ちた項目 …]: 落ちた段を控える。段の名前は結果の行（FAILED）へ、
# 落ちた項目は 1 行 1 件で FAILED_ITEMS へ（省けば段の名前がそのまま項目）
failed_stage() {
  FAILED="${FAILED:+${FAILED}・}$1"
  if [ $# -gt 1 ]; then shift; fi
  printf '%s\n' "$@" >> "$FAILED_ITEMS"
}

# finish <result: pass|fail|unmeasured> <結果の本文> [落ちた項目]
finish() {
  local result="$1" summary="$2" record_failed=0 item
  if [ -n "${3:-}" ]; then printf '%s\n' "$3" >> "$FAILED_ITEMS"; fi
  while IFS= read -r item; do echo "落ちた項目: ${item}"; done < "$FAILED_ITEMS"
  if [ -n "$STATE_NOTE" ]; then
    summary="${summary}。${STATE_NOTE}"
  fi
  if [ "$RECORD" = 1 ] && ! write_state "$result" "$summary"; then
    record_failed=1
    summary="${summary}。記録を書けない（$(printf '%s' "$STATE_FILE" | mask) の置き場か権限）"
  fi
  echo "結果: ${summary}"
  case "$result" in
    pass)
      if [ "$record_failed" = 1 ]; then exit 4; fi
      tako_exit 0
      ;;
    unmeasured) exit 3 ;;
    *) exit 1 ;;
  esac
}

# test の出力から落ちたテストの名前を 1 行 1 本で取り出す（`(fail) 名前 [13.33ms]` の時間は落とす。
# 時間は毎晩変わるので、残すと同じテストが別の項目に見える）
failed_tests() {
  mask < "$1" | sed -n 's/^ *(fail) //p' | sed -E 's/ \[[0-9.]+ *[a-z]+\]$//' | awk 'NF && !seen[$0]++ { print "test: " $0 }'
}

# 失敗した段の出力の末尾を字下げして出す
show_tail() {
  mask < "$1" | grep -v '^[[:space:]]*$' | tail -n "${2:-20}" | sed 's/^/    /' || true
}

# --- 1. claude を探す（無ければ未実測）---------------------------------------------
if [ -n "${TAKO_CLAUDE_BIN:-}" ]; then
  if [ -x "$TAKO_CLAUDE_BIN" ] && [ ! -d "$TAKO_CLAUDE_BIN" ]; then CLAUDE="$TAKO_CLAUDE_BIN"; fi
  WHERE="TAKO_CLAUDE_BIN=$(printf '%s' "$TAKO_CLAUDE_BIN" | mask)"
else
  CLAUDE="$(command -v claude 2>/dev/null || true)"
  WHERE="PATH に claude が無い"
fi

# --- 2. mod を一時 dir へ取り出す ---------------------------------------------------
case "$MODE" in
  ref)
    if ! git -C "$REPO_ROOT" rev-parse --verify --quiet "${SOURCE_ARG}^{commit}" > /dev/null; then
      MOD_SOURCE="$SOURCE_ARG"
      echo "tako mod の検査: ${SOURCE_ARG} が解決できない"
      finish fail "不合格 — ${SOURCE_ARG} が解決できない（mod を取り出せない）" "mod の取り出し"
    fi
    MOD_SOURCE="${SOURCE_ARG}@$(git -C "$REPO_ROOT" rev-parse --short "${SOURCE_ARG}^{commit}")"
    if ! MOD_TREE="$(git -C "$REPO_ROOT" rev-parse --verify --quiet "${SOURCE_ARG}:${MOD_PATH}")"; then
      MOD_TREE=""
      echo "tako mod の検査: ${MOD_SOURCE} に ${MOD_PATH} が無い"
      finish fail "不合格 — ${MOD_SOURCE} に ${MOD_PATH} が無い（置き場が変わったならこのスクリプトの MOD_PATH を直す）" "mod の取り出し"
    fi
    mkdir -p "$WORK/mod"
    # git archive と tar はパイプで繋がず、ファイルを挟む（#1933）。tar（bsdtar）は終端の印（ゼロの
    # レコード 2 つ）を読んだ時点で、git がその後ろへ書くゼロ詰めを読まずに抜ける。git の最後の書き込みが
    # それより遅れると、git は SIGPIPE で何も言わずに 141 で終わり、pipefail で「取り出せない」になっていた
    # （CI の macOS で間欠。mod の tar はパイプの容量より大きいので、最後の書き込みは途中で待たされうる）。
    # A/B: TAKO_1933_LEGACY=1 でパイプの形（修正前）
    if [ "${TAKO_1933_LEGACY:-}" = 1 ]; then
      if ! git -C "$REPO_ROOT" archive --format=tar "$MOD_TREE" | tar -x -C "$WORK/mod"; then
        echo "tako mod の検査: ${MOD_SOURCE} の mod を取り出せない（git archive / tar が失敗）"
        finish fail "不合格 — ${MOD_SOURCE} の mod を取り出せない" "mod の取り出し"
      fi
    else
      rc=0
      git -C "$REPO_ROOT" archive --format=tar "$MOD_TREE" > "$WORK/mod.tar" 2> "$WORK/archive.err" || rc=$?
      if [ "$rc" -ne 0 ]; then
        echo "tako mod の検査: ${MOD_SOURCE} の mod を取り出せない（git archive が exit ${rc}）"
        show_tail "$WORK/archive.err" 5
        finish fail "不合格 — ${MOD_SOURCE} の mod を取り出せない（git archive が exit ${rc}）" "mod の取り出し"
      fi
      tar -x -C "$WORK/mod" -f "$WORK/mod.tar" 2> "$WORK/tar.err" || rc=$?
      if [ "$rc" -ne 0 ]; then
        echo "tako mod の検査: ${MOD_SOURCE} の mod を取り出せない（tar が exit ${rc}）"
        show_tail "$WORK/tar.err" 5
        finish fail "不合格 — ${MOD_SOURCE} の mod を取り出せない（tar が exit ${rc}）" "mod の取り出し"
      fi
    fi
    ;;
  dir)
    MOD_SOURCE="$(cd "$SOURCE_ARG" && pwd | mask)"
    cp -R "$SOURCE_ARG" "$WORK/mod"
    ;;
  *)
    MOD_SOURCE="作業ツリー（HEAD $(git -C "$REPO_ROOT" rev-parse --short HEAD 2>/dev/null || echo '?')）"
    if [ ! -d "$REPO_ROOT/$MOD_PATH" ]; then
      echo "tako mod の検査: ${REPO_ROOT}/${MOD_PATH} が無い" | mask
      finish fail "不合格 — 作業ツリーに ${MOD_PATH} が無い" "mod の取り出し"
    fi
    cp -R "$REPO_ROOT/$MOD_PATH" "$WORK/mod"
    ;;
esac

if [ -z "$CLAUDE" ]; then
  echo "tako mod の検査: mod = ${MOD_SOURCE}"
  echo "  claude: 見つからない（${WHERE}）"
  finish unmeasured "未実測 — claude が無いので validate / test を飛ばした（${WHERE}）"
fi

# --- 3. 版を控える ------------------------------------------------------------------
rc=0
run_step "$TIMEOUT" "$WORK/version.out" isolated_claude --version || rc=$?
if [ "$rc" -eq 124 ]; then
  CLAUDE_VERSION="不明"
  echo "tako mod の検査: mod = ${MOD_SOURCE}"
  echo "  claude --version: ${TIMEOUT} 秒で返らないので打ち切った（validate / test は飛ばした）"
  finish fail "不合格 — claude --version が ${TIMEOUT} 秒で返らない（打ち切り）" "claude の起動"
fi
CLAUDE_VERSION="$(grep -Eo '[0-9]+\.[0-9]+\.[0-9]+' "$WORK/version.out" | head -1 || true)"
if [ "$rc" -ne 0 ] || [ -z "$CLAUDE_VERSION" ]; then
  CLAUDE_VERSION="${CLAUDE_VERSION:-不明}"
  echo "tako mod の検査: mod = ${MOD_SOURCE}"
  echo "  claude --version: 失敗（exit ${rc}）"
  show_tail "$WORK/version.out" 5
  finish fail "不合格 — claude --version が失敗した（exit ${rc}。claude 自体が壊れている）" "claude の起動"
fi
echo "tako mod の検査: claude ${CLAUDE_VERSION}（$(printf '%s' "$CLAUDE" | mask)）/ mod = ${MOD_SOURCE}"

# --- 4. validate --strict -----------------------------------------------------------
# --strict は警告も落とす（Claude Code が非推奨にした書き方を、読まれなくなる前に拾う）。
# ゲートになるフックの .catch 抜け（validate は注記に出すだけで合格させる）は設計書 §5 の
# 規約違反（mod が壊れると tool call と権限ダイアログを止める）なので不合格にする
rc=0
run_step "$TIMEOUT" "$WORK/validate.out" isolated_claude plugin validate --strict "$WORK/mod" || rc=$?
if [ "$rc" -eq 124 ]; then
  VALIDATE="timeout"
  echo "  validate --strict: ${TIMEOUT} 秒で返らないので打ち切った（test は飛ばした）"
  finish fail "不合格 — claude ${CLAUDE_VERSION} の validate が ${TIMEOUT} 秒で返らない（打ち切り）" "validate（打ち切り）"
elif [ "$rc" -ne 0 ]; then
  VALIDATE="fail"
  failed_stage "validate"
  echo "  validate --strict: 不合格（exit ${rc}）"
  show_tail "$WORK/validate.out"
elif grep -q 'gating hook without .catch' "$WORK/validate.out"; then
  VALIDATE="fail"
  failed_stage "validate"
  echo "  validate --strict: 不合格（ゲートになるフックに .catch の無いものがある = 設計書 §5）"
  grep 'gating hook without .catch' "$WORK/validate.out" | mask | sed 's/^/    /'
elif ! grep -q 'gating hook with .catch: ' "$WORK/validate.out"; then
  # この mod にはゲートになるフック（tool.call 等）が必ずあるので、肯定形の行が 1 つも無いのは
  # 文言が変わった（= 上の .catch 抜けの一致が黙って外れている）しるし
  VALIDATE="fail"
  failed_stage "validate（注記の文言が変わった）"
  echo "  validate --strict: 不合格（注記に『gating hook with .catch:』の行が無い = Claude Code の出力の"
  echo "    文言が変わり、.catch 抜けの検出が効いていない可能性。scripts/check-claude-mod.sh の文言一致を直す）"
  grep -i 'gating\|catch' "$WORK/validate.out" | mask | sed 's/^/    /' || true
else
  VALIDATE="pass"
  echo "  validate --strict: 合格"
fi

# --- 5. test ------------------------------------------------------------------------
rc=0
run_step "$TIMEOUT" "$WORK/test.out" isolated_claude plugin test "$WORK/mod" || rc=$?
COUNTS="$(grep -Eo '^ *[0-9]+ (pass|fail)' "$WORK/test.out" | tr -s ' ' | sed 's/^ //' | paste -sd '/' - || true)"
# 要約行 `Ran N tests across M files.`（1 本なら `Ran 1 test`）の N。読めなければ空 = 文言が変わった
RAN="$(grep -Eo '^Ran [0-9]+ test' "$WORK/test.out" | grep -Eo '[0-9]+' | head -1 || true)"
if [ "$rc" -eq 124 ]; then
  TEST="timeout"
  failed_stage "test（${TIMEOUT} 秒で打ち切り）" "test（打ち切り）"
  failed_tests "$WORK/test.out" >> "$FAILED_ITEMS"
  echo "  test: ${TIMEOUT} 秒で返らないので打ち切った"
elif [ "$rc" -ne 0 ]; then
  TEST="fail"
  failed_tests "$WORK/test.out" > "$WORK/failed-tests"
  if [ -s "$WORK/failed-tests" ]; then
    failed_stage "test" "$(cat "$WORK/failed-tests")"
  else
    failed_stage "test" "test（落ちたテストの名前を読めない）"
  fi
  echo "  test: 不合格（exit ${rc}${COUNTS:+・${COUNTS}}）"
  show_tail "$WORK/test.out"
elif [ -z "$RAN" ]; then
  TEST="fail"
  failed_stage "test（要約行の文言が変わった）"
  echo "  test: 不合格（要約行『Ran N tests』が読めない = Claude Code の出力の文言が変わり、"
  echo "    0 本の検出が効いていない可能性。scripts/check-claude-mod.sh の文言一致を直す）"
  show_tail "$WORK/test.out" 5
elif [ "$RAN" -eq 0 ]; then
  TEST="fail"
  failed_stage "test（1 本も走らなかった）"
  echo "  test: 不合格（テストが 1 本も走らなかった）"
else
  TEST="pass"
  echo "  test: 合格${COUNTS:+（${COUNTS}）}"
fi

# --- 6. skills-dir から読まれる（#1959）-----------------------------------------------
# tako setup は設定 dir の skills/tako へ管理印つきの写しを置く。Claude Code の更新で skills-dir
# という置き場が読まれなくなると、setup で入れた mod が黙って効かなくなる（env の注入は効き続けるので
# tako のペインでは気づけない）。使い捨ての設定 dir に写しを置き、`claude plugin list --json` に
# tako@skills-dir が読み込み済み（enabled: true・errors なし）で出ることを見る
mkdir -p "$WORK/config/skills"
rm -rf "${WORK:?}/config/skills/tako"
cp -R "$WORK/mod" "$WORK/config/skills/tako"
rm -rf "${WORK:?}/config/skills/tako/tests"
printf '%s\n' '{"schema":1,"managed_by":"tako","tako_version":"check","content_hash":"","files":[]}' \
  > "$WORK/config/skills/tako/.tako-managed"
rc=0
run_step "$TIMEOUT" "$WORK/skills.out" isolated_claude plugin list --json || rc=$?
# 整形された JSON を 1 行へ畳み、tako@skills-dir の項目（最初の `}` まで）を取り出す
SKILLS_ENTRY="$(tr -d ' \n\r\t' < "$WORK/skills.out" | grep -o '{"id":"tako@skills-dir"[^}]*' | head -1 || true)"
if [ "$rc" -eq 124 ]; then
  SKILLS_DIR="timeout"
  failed_stage "skills-dir（${TIMEOUT} 秒で打ち切り）"
  echo "  skills-dir: plugin list が ${TIMEOUT} 秒で返らないので打ち切った"
elif [ "$rc" -ne 0 ]; then
  SKILLS_DIR="fail"
  failed_stage "skills-dir（plugin list が失敗）"
  echo "  skills-dir: 不合格（plugin list が exit ${rc}）"
  show_tail "$WORK/skills.out" 5
elif [ -z "$SKILLS_ENTRY" ]; then
  SKILLS_DIR="fail"
  failed_stage "skills-dir（読まれない）"
  echo "  skills-dir: 不合格（skills/tako に置いた写しが plugin list に tako@skills-dir として出ない ="
  echo "    tako setup で入れた mod が効かない。置き場の仕様が変わった可能性。設計書 §9.4）"
  show_tail "$WORK/skills.out" 10
elif ! grep -q '"enabled":true' <<<"$SKILLS_ENTRY" \
  || grep -q '"errors"' <<<"$SKILLS_ENTRY"; then
  SKILLS_DIR="fail"
  failed_stage "skills-dir（読み込みに失敗）"
  echo "  skills-dir: 不合格（tako@skills-dir は見えるが enabled ではないか errors がある）"
  show_tail "$WORK/skills.out" 10
else
  SKILLS_DIR="pass"
  echo "  skills-dir: 合格（tako@skills-dir が読み込まれる）"
fi

if [ -z "$FAILED" ]; then
  finish pass "合格 — claude ${CLAUDE_VERSION}（validate --strict・test${COUNTS:+ ${COUNTS}}・skills-dir）"
fi
HINT="$(cause_hint)"
finish fail "不合格 — claude ${CLAUDE_VERSION} で ${FAILED} が落ちた${HINT:+。${HINT}}"
