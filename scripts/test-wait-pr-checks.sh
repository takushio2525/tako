#!/usr/bin/env bash
# tako:run: bash scripts/test-wait-pr-checks.sh
# test-wait-pr-checks.sh — wait-pr-checks.sh / merge-pr.sh のモックテスト（#1333）
#
# PATH の先頭に偽 gh を挿し、一時ディレクトリに作った偽リポジトリ（.github/workflows つき）の
# 中で実物のスクリプトを走らせる。**本番の PR には一切触らない**（gh の呼び出しは全部この
# 偽物へ向き、merge が呼ばれたかどうかもファイルに記録するだけ）。
#
# 固定しているのは 5 点（#1333 の受け入れ条件）:
#   1. checks が 1 本しか登録されていない時点で「完了」と返さない（= #1313 の早すぎる merge）
#   2. 3 本 SUCCESS で 0
#   3. 1 本 FAILURE で 1
#   4. タイムアウトで 2
#   5. 揺れ（1 回 completed → 次 in_progress）で確定しない
#   6. base と衝突していて **run が作られない**状態は待たずに 4 で終わる（#1365）
#   7. skip されたチェック（docs だけの PR の macOS / Windows）は完了・緑として数える（#2084）
#   8. 上限に達した = 失敗ではない。最後にもう一度見て、そろっていれば緑・赤の結論を出す（#2047）
#   9. gh の一時的な接続エラーはやり直し、届かないままなら到達性の 5 で終わる（赤の 1 と分ける。#1704）
#  10. 書き込みの最中に子の SIGCHLD が届いても結論の行と終了コードが崩れない（bash 3.2 の EINTR。#2690）
#  11. 期待名は PR の head の workflow から導き、base にあって head に無い job がこの PR の CI で
#      走っていなければ既定では緑にしない（6）。head を読めないときだけ手元の木に落ちて 1 行で知らせる（#2883）。
#      ここだけは偽 gh に加えて実 git の origin（bare）と別の clone を作り、head を origin から取らせる
# 併せて期待名の導出（pull_request で起動する job のみ / name 無しは job id）と、
# merge-pr.sh が「揃っていないときに merge を呼ばない」ことも見る。
#
# 失敗時の手掛かり（#2690）: assert が落ちたら、直前の腕でまだ出していない実行（wait-pr-checks.sh /
# merge-pr.sh の 1 回）の出力と終了コード、偽 gh の 1 回ごとの呼ばれ方（時刻・終了コード・引数）、
# 偽 gh の応答ファイルの一覧をログへ出す（CI のログだけで「その腕のどこで何が起きたか」を追えるように）。
# CI の macOS の runner の `bash` は macOS 同梱の 3.2（Homebrew の bash が無い）なので、手元の再現は
# PATH の先頭の `bash` を /bin/bash にして回す。
#
# 待ちは仮想の時計で進める（#3133）: 偽の `sleep` は頼まれた秒数だけ腕の時計（mock/clock）を進めて
# すぐ返り、偽の `date +%s` は本物の時刻にその分を足して返す。wait-pr-checks.sh から見える経過は
# 本当に眠ったときと同じなので、間隔・上限・観測の回数と順序は変わらず、眠るぶん（計 140 秒）だけ消える。
# 本物の時刻も足すので、眠らずに回り続ける形へ壊れても上限で止まる。整数の秒と `+%s` 以外は本物へ渡す。
# ログの時刻（[HH:MM:SS]・手掛かりの開始と終了）は本物の時刻なので、「経過」より短く見える。
#
# 使い方: bash scripts/test-wait-pr-checks.sh
#   TAKO_2690_INJECT=<merge-rc|classify> を付けると、Test 39 の t39merge の腕の 1 回だけ、CI で出た
#   「5 のはずが 1・到達性の名指しが無い」と同じ 2 件の FAIL を起こす（手掛かりが出ることの確認用）:
#     merge-rc = 偽 gh が merge.rc を読めず、gh pr merge が 0 で終わったことになる
#     classify = merge-pr.sh が gh pr merge の言い分を読む接続エラーの判定（grep）が 1 回だけ一致しない
#   TAKO_2690_T41_RUNS=<回数>（既定 3）= Test 41（いつも満杯の FIFO）の腕ごとの回数。
#   TAKO_2690_SLOWPIPE_WIDE_US=<マイクロ秒> = Test 41 の詰め物を書く前の待ち（窓を広げても落ちないことを見る）
#   どれも、効かなかったときに PASS のまま終わらない（#3181）: 知らない値は何も走らせずに 1 で終わり、
#   注入が使われないか狙った 2 件が落ちなければ、そのことを FAIL にする。空文字は付けないのと同じ
set -uo pipefail
cd "$(dirname "$0")/.."
REPO_ROOT="$PWD"
# 実行した人の環境の上限・A/B の腕を持ち込まない（Test 35 が既定の上限を見る）
unset TAKO_WAIT_PR_CHECKS_TIMEOUT TAKO_2047_LEGACY TAKO_1704_LEGACY TAKO_GH_RETRY_ATTEMPTS
# gh のやり直しの待ち（既定 1, 2, 4, 8 秒）を 0 へ縮める。既定の値そのものは Test 40 が関数で見る
export TAKO_GH_RETRY_BASE=0
# 確認用の口（先頭の「使い方」）の知らない値を、何もしないまま PASS にしない（#3181）
bad_knob() {
  echo "FAIL: $1" >&2
  exit 1
}
case "${TAKO_2690_INJECT:-}" in
  "" | merge-rc | classify) ;;
  *) bad_knob "TAKO_2690_INJECT は merge-rc か classify: ${TAKO_2690_INJECT}" ;;
esac
[[ "${TAKO_2690_T41_RUNS:-3}" =~ ^[1-9][0-9]*$ ]] || bad_knob "TAKO_2690_T41_RUNS は 1 以上の整数: ${TAKO_2690_T41_RUNS}"
[[ "${TAKO_2690_SLOWPIPE_WIDE_US:-0}" =~ ^[0-9]+$ ]] || bad_knob "TAKO_2690_SLOWPIPE_WIDE_US は 0 以上の整数: ${TAKO_2690_SLOWPIPE_WIDE_US}"
WAIT_SH="${REPO_ROOT}/scripts/wait-pr-checks.sh"
MERGE_SH="${REPO_ROOT}/scripts/merge-pr.sh"
# shellcheck source=lib/fake-exec.sh
. "${REPO_ROOT}/scripts/lib/fake-exec.sh"

PASS=0
FAIL=0
ok() {
  echo "  PASS: $1"
  PASS=$((PASS + 1))
}
ng() {
  echo "  FAIL: $1 ($2)"
  FAIL=$((FAIL + 1))
  dump_case
}
assert_eq() { if [[ "$2" == "$3" ]]; then ok "$1"; else ng "$1" "期待 '$3' / 実際 '$2'"; fi; }
assert_has() { if grep -qF -- "$2" <<<"$3"; then ok "$1"; else ng "$1" "出力に無い: $2"; fi; }
assert_hasnt() { if grep -qF -- "$2" <<<"$3"; then ng "$1" "出力にあってはいけない: $2"; else ok "$1"; fi; }

TMP="$(mktemp -d)"
# 途中で止められたら、走っている組（末尾）を先に止めてから消す
cleanup() {
  local lanes
  lanes="$(jobs -pr)"
  # shellcheck disable=SC2086 # pid の並びを語に分けて渡す
  if [[ -n "${lanes}" ]]; then kill ${lanes} 2>/dev/null; wait; fi
  rm -rf "${TMP}"
}
trap cleanup EXIT
mkdir -p "${TMP}/bin"

# ---------------------------------------------------------------- 仮想の時計（#3133。先頭の説明を参照）
# 本物の置き場は PATH に偽物を挿す前に控える
TAKO_MOCK_REAL_DATE="$(command -v date)"
TAKO_MOCK_REAL_SLEEP="$(command -v sleep)"
export TAKO_MOCK_REAL_DATE TAKO_MOCK_REAL_SLEEP
cat > "${TMP}/bin/sleep" <<'SLEEP_EOF'
#!/bin/sh
# 0 以上の整数 1 つだけを引き受ける。それ以外（小数・単位つき・空・引数の数違い）は本物に判断させる
case "$#:${1:-}" in
  1: | 1:*[!0-9]* | 1:0?*) exec "${TAKO_MOCK_REAL_SLEEP}" "$@" ;;
  1:*) ;;
  *) exec "${TAKO_MOCK_REAL_SLEEP}" "$@" ;;
esac
skipped=0
if [ -f "${TAKO_GH_MOCK_DIR}/clock" ]; then read -r skipped < "${TAKO_GH_MOCK_DIR}/clock"; fi
echo "$((skipped + $1))" > "${TAKO_GH_MOCK_DIR}/clock"
SLEEP_EOF
cat > "${TMP}/bin/date" <<'DATE_EOF'
#!/bin/sh
if [ "$*" != "+%s" ] || [ ! -f "${TAKO_GH_MOCK_DIR}/clock" ]; then exec "${TAKO_MOCK_REAL_DATE}" "$@"; fi
read -r skipped < "${TAKO_GH_MOCK_DIR}/clock"
echo "$(($("${TAKO_MOCK_REAL_DATE}" +%s) + skipped))"
DATE_EOF
fake_exec_warm "${TMP}/bin/sleep" "${TMP}/bin/date"

# ---------------------------------------------------------------- 偽 gh
# checks.<n>.json を呼び出し回数の順に返す（足りなくなったら最後のものを返し続ける）。
# 中身が "ERR <終了コード> <本文>" で始まるファイルは gh のエラーを模す。
cat > "${TMP}/bin/gh" <<'GH_EOF'
#!/usr/bin/env bash
set -uo pipefail
M="${TAKO_GH_MOCK_DIR}"
echo "$*" >> "${M}/calls.log"
# 1 回ごとの呼ばれ方（時刻・終了コード・引数）を残す。落ちた腕の手掛かりに出す（#2690）
trap 'rc=$?; echo "$(date +%H:%M:%S) rc=${rc} gh $*" >> "${M}/trace.log"' EXIT

# -q / --jq が付いていればその式を適用して返す（本物と同じ見え方にする）
emit() {
  local file="$1" q="" prev="" a
  shift
  for a in "$@"; do
    if [[ "${prev}" == "-q" || "${prev}" == "--jq" ]]; then q="${a}"; fi
    prev="${a}"
  done
  if [[ -n "${q}" ]]; then jq -r "${q}" "${file}"; else cat "${file}"; fi
}

# 鮮度チェック（merge 直前に main が進んでいないか）と後始末（リモート head ブランチ）が使う口。
# 応答ファイルを置かないテストでは失敗して返る = 助言を諦めて merge へ進む経路になる
if [[ "$1" == "api" ]]; then
  path=""; method="GET"
  prev=""
  for a in "$@"; do
    case "${a}" in
      repos/*) [[ -z "${path}" ]] && path="${a}" ;;
    esac
    if [[ "${prev}" == "-X" || "${prev}" == "--method" ]]; then method="${a}"; fi
    prev="${a}"
  done
  case "${path}" in
    */git/ref/heads/* | */git/refs/heads/*)
      # リモートブランチの有無は ${M}/remote-branches が正（1 行 1 本）
      br="${path#*/git/ref}"; br="${br#s}"; br="${br#/heads/}"
      if [[ "${method}" == "DELETE" ]]; then
        grep -qxF "${br}" "${M}/remote-branches" 2>/dev/null || { echo "mock: 無いブランチの削除: ${br}" >&2; exit 1; }
        grep -vxF "${br}" "${M}/remote-branches" > "${M}/remote-branches.new" 2>/dev/null || true
        mv "${M}/remote-branches.new" "${M}/remote-branches"
        exit 0
      fi
      grep -qxF "${br}" "${M}/remote-branches" 2>/dev/null || { echo "mock: 404 ${br}" >&2; exit 1; }
      echo "{\"ref\":\"refs/heads/${br}\"}"
      exit 0
      ;;
    */commits/*) f="${M}/api-commit.json" ;;
    */compare/*) f="${M}/api-compare.json" ;;
    # PR の head の SHA と base の名前（wait-pr-checks.sh が期待名の出どころを決める。#2883）
    */pulls/*) f="${M}/api-pull.json" ;;
    *) f="" ;;
  esac
  [[ -n "${f}" && -f "${f}" ]] || { echo "mock: api の応答が無い: ${path}" >&2; exit 1; }
  # checks と同じく "ERR <終了コード> <本文>" で gh のエラーを模す（#2883 の届かない腕）
  if head -1 "${f}" | grep -q '^ERR '; then
    code="$(head -1 "${f}" | awk '{print $2}')"
    sed -e '1s/^ERR [0-9]* //' "${f}" >&2
    exit "${code}"
  fi
  emit "${f}" "$@"
  exit 0
fi
if [[ "$1 ${2:-}" == "run list" ]]; then
  [[ -f "${M}/runlist.json" ]] || { echo "mock: run list の応答が無い" >&2; exit 1; }
  emit "${M}/runlist.json" "$@"
  exit 0
fi

case "$1 ${2:-}" in
  "pr checks")
    n=$(( $(cat "${M}/checks.count" 2>/dev/null || echo 0) + 1 ))
    echo "${n}" > "${M}/checks.count"
    f="${M}/checks.${n}.json"
    if [[ ! -f "${f}" ]]; then
      f="$(ls "${M}"/checks.*.json 2>/dev/null | sort -t. -k2 -n | tail -1)"
    fi
    [[ -n "${f}" && -f "${f}" ]] || { echo "mock: 応答ファイルが無い" >&2; exit 1; }
    if head -1 "${f}" | grep -q '^ERR '; then
      code="$(head -1 "${f}" | awk '{print $2}')"
      sed -e '1s/^ERR [0-9]* //' "${f}" >&2
      exit "${code}"
    fi
    cat "${f}"
    if jq -e 'any(.[]; .bucket == "pending")' "${f}" >/dev/null; then exit 8; fi
    if jq -e 'any(.[]; .bucket == "fail" or .bucket == "cancel")' "${f}" >/dev/null; then exit 1; fi
    exit 0
    ;;
  "pr view")
    n=$(( $(cat "${M}/view.count" 2>/dev/null || echo 0) + 1 ))
    echo "${n}" > "${M}/view.count"
    f="${M}/view.${n}.json"
    [[ -f "${f}" ]] || f="${M}/view.json"
    [[ -f "${f}" ]] || { echo "mock: view の応答ファイルが無い" >&2; exit 1; }
    # checks と同じく "ERR <終了コード> <本文>" で gh のエラーを模す（#1704 の接続エラー）
    if head -1 "${f}" | grep -q '^ERR '; then
      code="$(head -1 "${f}" | awk '{print $2}')"
      sed -e '1s/^ERR [0-9]* //' "${f}" >&2
      exit "${code}"
    fi
    # merge 済みなら本物と同じく MERGED を返す（merge-pr.sh は状態で成否を決める）
    if [[ -f "${M}/merged" ]]; then jq '.state = "MERGED"' "${f}"; else cat "${f}"; fi
    exit 0
    ;;
  "pr merge")
    # merge.not-merged があるときは **merge 自体が成立しなかった**腕（#1430）。
    # pr view は OPEN のままになるので、merge-pr.sh は 1 で終わらなければならない
    [[ -f "${M}/merge.not-merged" ]] || echo "$*" >> "${M}/merged"
    rc="$(cat "${M}/merge.rc" 2>/dev/null || echo 0)"
    if [[ "${rc}" != "0" ]]; then
      # worktree 事故: ローカルの切り替えで落ちるので**リモートは消えない**（#1347 の実測）
      cat "${M}/merge.err" 2>/dev/null || echo "failed to run git" >&2
      exit "${rc}"
    fi
    # 成功したときは本物と同じくリモート head も消える
    if [[ -f "${M}/remote-branches" && -f "${M}/merge-head" ]]; then
      grep -vxF "$(cat "${M}/merge-head")" "${M}/remote-branches" > "${M}/remote-branches.new" 2>/dev/null || true
      mv "${M}/remote-branches.new" "${M}/remote-branches"
    fi
    echo "Merged pull request via mock"
    exit 0
    ;;
esac
echo "mock: 未対応の呼び出し: $*" >&2
exit 1
GH_EOF
chmod +x "${TMP}/bin/gh"
export PATH="${TMP}/bin:${PATH}"

# ---------------------------------------------------------------- 偽リポジトリと応答の道具

# 空のリポジトリはどの腕でも同じなので、1 回だけ作って腕ごとに写す（#3133。組を並べる前に作り終える）
mkdir -p "${TMP}/empty-repo"
git -C "${TMP}/empty-repo" init -q --template= >/dev/null

# $1 = リポジトリのパス, $2 = 追加の job（空可）
make_repo() {
  local root="$1" extra="${2:-}"
  mkdir -p "${root}/.github/workflows"
  {
    echo "name: CI"
    echo "on:"
    echo "  push:"
    echo "    branches: [main]"
    echo "  pull_request:"
    echo ""
    echo "jobs:"
    echo "  macos:"
    echo "    name: macOS（build + lint + test）"
    echo "    runs-on: macos-latest"
    echo "    steps:"
    echo "      - name: テスト"
    echo "        run: cargo test"
    echo "  windows:"
    echo "    name: Windows（build + test スモーク）"
    echo "    runs-on: windows-latest"
    echo "    steps:"
    echo "      - name: ビルド"
    echo "        run: cargo build"
    [[ -n "${extra}" ]] && printf '%s\n' "${extra}"
  } > "${root}/.github/workflows/ci.yml"
  # タグでしか起動しないワークフローは期待名に入ってはいけない
  {
    echo "name: Windows リリース配布物"
    echo "on:"
    echo "  push:"
    echo "    tags: ['v*']"
    echo "  workflow_dispatch:"
    echo ""
    echo "jobs:"
    echo "  build:"
    echo "    name: Windows 配布物のビルドと添付"
    echo "    runs-on: windows-latest"
    echo "    steps:"
    echo "      - run: echo hi"
  } > "${root}/.github/workflows/release-windows.yml"
  cp -R "${TMP}/empty-repo/.git" "${root}/.git"
}

# 応答 JSON を組み立てる。引数は "名前|bucket|完了時刻"（bucket=pending は完了時刻を捨てる）
checks_json() {
  local first=1 spec name bucket at state
  printf '['
  for spec in "$@"; do
    IFS='|' read -r name bucket at <<<"${spec}"
    case "${bucket}" in
      pending)
        state="IN_PROGRESS"
        at="0001-01-01T00:00:00Z"
        ;;
      fail) state="FAILURE" ;;
      cancel) state="CANCELLED" ;;
      skipping) state="SKIPPED" ;;
      *) state="SUCCESS" ;;
    esac
    [[ ${first} -eq 1 ]] || printf ','
    first=0
    printf '{"name":"%s","bucket":"%s","state":"%s","completedAt":"%s"}' "${name}" "${bucket}" "${state}" "${at}"
  done
  printf ']\n'
}

CF="Cloudflare Pages"
MAC="macOS（build + lint + test）"
WIN="Windows（build + test スモーク）"

# 2 つ以上の組で使う応答: GitHub に届かないときの gh の言い分（#1704）と、3 本とも緑
GH_DNS_ERR="ERR 1 error connecting to api.github.com
check your internet connection or https://githubstatus.com"
green_checks() {
  checks_json "${CF}|pass|2026-09-24T04:24:00Z" "${MAC}|pass|2026-09-24T04:56:50Z" "${WIN}|pass|2026-09-24T04:49:33Z"
}

# 新しいモック環境を用意して TAKO_GH_MOCK_DIR を設定する
new_case() {
  CASE_DIR="${TMP}/$1"
  mkdir -p "${CASE_DIR}/mock"
  make_repo "${CASE_DIR}/repo" "${2:-}"
  export TAKO_GH_MOCK_DIR="${CASE_DIR}/mock"
}

# ---------------------------------------------------------------- 落ちた腕の手掛かり（#2690）
# 腕の実行は $( ) の中で走り、親の変数を書けないので、出力・終了コード・コマンドを <腕>/runs/ へ
# 連番のファイルで残す（実行は 1 本ずつ順に走るので連番の読み書きは競合しない）。偽 gh の呼ばれ方
# （mock/trace.log）には実行の区切りを書き込む。assert が落ちたら dump_case が、直前の腕でまだ
# 出していない実行をまとめて出す（同じ実行を 2 度出さない。通った assert では何も出さない）
DUMPED_CASE=""
DUMPED_RUNS=0

# record_run <コマンド...>: コマンドを走らせて出力をそのまま返し、写しと終了コードを残す
# （tee で写すのは、腕の標準出力をこれまでどおりパイプのままにして、検査する条件を変えないため）
record_run() {
  local runs="${CASE_DIR}/runs" n rc
  mkdir -p "${runs}"
  n=$(($(cat "${runs}/seq" 2>/dev/null || echo 0) + 1))
  echo "${n}" > "${runs}/seq"
  printf '%s\n%s\n' "$*" "$(date +%H:%M:%S)" > "${runs}/${n}.meta"
  echo "== 実行 ${n}" >> "${CASE_DIR}/mock/trace.log"
  "$@" 2>&1 | tee "${runs}/${n}.out"
  rc=${PIPESTATUS[0]}
  printf '%s %s\n' "${rc}" "$(date +%H:%M:%S)" > "${runs}/${n}.rc"
  return "${rc}"
}

# 一時 dir とリポジトリの実パスは伏せる（ログを読みやすく。実ユーザー名を出さない）
mask_paths() { LC_ALL=C sed -e "s#/private${TMP}#<tmp>#g" -e "s#${TMP}#<tmp>#g" -e "s#${REPO_ROOT}#<repo>#g"; }

dump_case() {
  local runs n last rc_line
  [[ -n "${CASE_DIR:-}" && -d "${CASE_DIR}/runs" ]] || return 0
  runs="${CASE_DIR}/runs"
  if [[ "${DUMPED_CASE}" != "${CASE_DIR}" ]]; then
    DUMPED_CASE="${CASE_DIR}"
    DUMPED_RUNS=0
  fi
  last="$(cat "${runs}/seq" 2>/dev/null || echo 0)"
  if [[ ${last} -le ${DUMPED_RUNS} ]]; then
    echo "    （この腕の手掛かりは上に出した）"
    return 0
  fi
  echo "    ==== 手掛かり（#2690）: 腕 ${CASE_DIR##*/} の実行 $((DUMPED_RUNS + 1))〜${last} ===="
  n=$((DUMPED_RUNS + 1))
  while [[ ${n} -le ${last} ]]; do
    # .rc は「終了コード 終了時刻」。無い = 実行が終わる前に記録が途切れた
    rc_line="$(cat "${runs}/${n}.rc" 2>/dev/null || echo '? ?')"
    echo "    ---- 実行 ${n}: $(sed -n 1p "${runs}/${n}.meta" | mask_paths)"
    echo "         $(sed -n 2p "${runs}/${n}.meta") 開始 → ${rc_line#* } 終了 / 終了コード ${rc_line%% *}"
    sed -e 's/^/    | /' "${runs}/${n}.out" | mask_paths
    n=$((n + 1))
  done
  echo "    ---- 偽 gh の呼ばれ方（mock/trace.log = 時刻 終了コード 引数。「== 実行 N」は実行の区切り）"
  awk -v from="== 実行 $((DUMPED_RUNS + 1))" 'p || $0 == from { p = 1; print "    | " $0 }' \
    "${CASE_DIR}/mock/trace.log" | mask_paths
  echo "    ---- 偽 gh の応答ファイル: $(ls "${CASE_DIR}/mock" | tr '\n' ' ')"
  echo "    ==== 手掛かりここまで ===="
  DUMPED_RUNS="${last}"
}

run_wait() { (cd "${CASE_DIR}/repo" && record_run bash "${WAIT_SH}" "$@"); }
run_merge() { (cd "${CASE_DIR}/repo" && record_run bash "${MERGE_SH}" "$@"); }
# 専用 worktree から実行する形（#1430）。第 1 引数が作業ディレクトリ
run_merge_at() {
  local dir="$1"
  shift
  (cd "${dir}" && record_run bash "${MERGE_SH}" "$@")
}
# 実 git のコミット・ブランチ・作業ツリーを用意する（#1430 のローカル後始末は本当に git を触るので
# スタブではなく実物で見る）。$1 = head ブランチ名 / $2 = "worktree" なら別の作業ツリーが握る
seed_local_branch() {
  local repo="${CASE_DIR}/repo" br="$1" mode="${2:-}"
  git -C "${repo}" config user.email "probe@example.invalid"
  git -C "${repo}" config user.name "probe"
  git -C "${repo}" add -A >/dev/null 2>&1
  git -C "${repo}" commit -qm seed >/dev/null 2>&1
  git -C "${repo}" branch "${br}" >/dev/null 2>&1
  if [[ "${mode}" == "worktree" ]]; then
    git -C "${repo}" worktree add -q "${CASE_DIR}/wt" "${br}" >/dev/null 2>&1
  elif [[ "${mode}" == "current" ]]; then
    # 本体の作業ツリー（連結ではない）が head を握っている形
    git -C "${repo}" checkout -q "${br}" >/dev/null 2>&1
  fi
}
local_branch_exists() {
  git -C "${CASE_DIR}/repo" show-ref --verify --quiet "refs/heads/$1" && echo yes || echo no
}
calls_of() {
  local n
  n="$(grep -c "$1" "${TAKO_GH_MOCK_DIR}/calls.log" 2>/dev/null)" || n=0
  [[ -n "${n}" ]] || n=0
  printf '%s' "${n}"
}

# ---------------------------------------------------------------- 節（3 組。末尾で並べて走らせる = #3133）
# 組は続き番号の節をまとめた関数で、所要がそろう所で切っている。ヒアドキュメントが多いので中身は字下げしない。
# 節を足すときは最後の組へ書く。組をまたいで使う関数・変数はこの行より上に置く（別のシェルで走る）
tests_1_to_29() {
echo "== Test 1: 期待するチェック名をワークフローから導く =="
new_case t1
printf 'ERR 1 no checks reported on the %s branch\n' "'improve/x'" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1234 --timeout 0 --interval 1)"
rc=$?
assert_eq "チェックが 0 本のまま（run 未起動）はタイムアウト 2" "${rc}" "2"
assert_has "期待に macOS の job 名が入る" "期待: ${MAC}" "${out}"
assert_has "期待に Windows の job 名が入る" "期待: ${WIN}" "${out}"
assert_has "期待に外部連携の Cloudflare Pages が入る" "期待: ${CF}" "${out}"
assert_hasnt "タグでしか起動しない job は期待に入らない" "Windows 配布物のビルドと添付" "${out}"
assert_eq "期待は 3 本" "$(grep -c '^  期待: ' <<<"${out}")" "3"

new_case t1b "  extra:
    runs-on: ubuntu-latest
    steps:
      - run: echo hi"
printf 'ERR 1 no checks reported\n' > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1234 --timeout 0 --interval 1)"
assert_has "name: が無い job は job id が期待名になる" "期待: extra" "${out}"

echo "== Test 2: Cloudflare Pages しか登録されていない時点で完了と返さない（#1313 の再発防止）=="
new_case t2
checks_json "${CF}|pass|2026-09-11T04:24:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1328 --timeout 2 --interval 1)"
rc=$?
assert_eq "1 本だけ登録 = 完了ではない（タイムアウト 2）" "${rc}" "2"
assert_has "未登録の名前を出す（macOS）" "${MAC}" "${out}"
assert_has "未登録の名前を出す（Windows）" "${WIN}" "${out}"
assert_has "merge してはいけないと言う" "merge してはいけない" "${out}"
assert_hasnt "緑で揃ったとは言わない" "CI が全部緑で揃った" "${out}"

echo "== Test 3: 3 本 SUCCESS で 0 =="
new_case t3
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1328 --timeout 20 --interval 1)"
rc=$?
assert_eq "全部緑なら 0" "${rc}" "0"
assert_has "結論と完了時刻を出す（macOS）" "[pass] ${MAC} — 完了 2026-09-11T04:36:50Z" "${out}"
assert_has "結論と完了時刻を出す（Windows）" "[pass] ${WIN} — 完了 2026-09-11T04:39:33Z" "${out}"
assert_has "揃ったことを言う" "CI が全部緑で揃った（期待 3 本 / 報告 3 本）" "${out}"
assert_eq "確定には 2 回連続の観測が要る" "$(calls_of 'pr checks')" "2"

echo "== Test 4: 1 本 FAILURE で 1 =="
new_case t4
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|fail|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1328 --timeout 20 --interval 1)"
rc=$?
assert_eq "失敗があれば 1" "${rc}" "1"
assert_has "失敗の本数を出す" "失敗しているチェックが 1 本ある" "${out}"

echo "== Test 5: 実行中のままならタイムアウト 2 =="
new_case t5
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pending|" "${WIN}|pending|" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1328 --timeout 2 --interval 1)"
rc=$?
assert_eq "実行中が残ればタイムアウト 2" "${rc}" "2"
assert_has "実行中の本数を出す" "実行中: 2 本" "${out}"

echo "== Test 6: 揺れ（1 回 completed → 次 in_progress）では確定しない =="
new_case t6
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pending|" \
  > "${TAKO_GH_MOCK_DIR}/checks.2.json"
out="$(run_wait 1328 --timeout 3 --interval 1)"
rc=$?
assert_eq "1 回 completed を見ただけでは確定しない（タイムアウト 2）" "${rc}" "2"
assert_has "揺れを 1 行で出す" "揺れ: 完了の観測を取り消す" "${out}"
assert_hasnt "緑で揃ったとは言わない" "CI が全部緑で揃った" "${out}"

new_case t6b
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pending|" \
  > "${TAKO_GH_MOCK_DIR}/checks.2.json"
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:48:24Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.3.json"
out="$(run_wait 1328 --timeout 20 --interval 1)"
rc=$?
assert_eq "揺れが収まれば 0" "${rc}" "0"
assert_has "揺れを記録している" "揺れ: 完了の観測を取り消す" "${out}"
assert_eq "揺れの後は観測を取り直す（4 回）" "$(calls_of 'pr checks')" "4"

echo "== Test 7: 引数と gh のエラーは 3 =="
new_case t7
printf 'ERR 4 gh: To use GitHub CLI in a GitHub Actions workflow, set the GH_TOKEN environment variable.\n' \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1328 --timeout 5 --interval 1)"
assert_eq "gh 未ログイン（認証エラー）は 3" "$?" "3"
assert_has "gh の言い分をそのまま出す" "GH_TOKEN" "${out}"
out="$(run_wait)"
assert_eq "PR 番号なしは 3" "$?" "3"
out="$(run_wait abc)"
assert_eq "PR 番号が数値でなければ 3" "$?" "3"
out="$(run_wait 1328 --interval 0)"
assert_eq "間隔 0 は 3" "$?" "3"
out="$(run_wait 1328 --unknown)"
assert_eq "不明なオプションは 3" "$?" "3"

echo "== Test 8: merge-pr.sh は CI が緑で揃ったときだけ merge する =="
new_case t8
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":1334,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"improve/1333-wait-pr-checks","title":"[改善] テスト用","url":"https://example.invalid/pr/1334"}
JSON
out="$(run_merge 1334 --timeout 20 --interval 1)"
rc=$?
assert_eq "緑で揃えば 0" "${rc}" "0"
assert_eq "squash + ブランチ削除で merge する" "$(cat "${TAKO_GH_MOCK_DIR}/merged" 2>/dev/null)" "pr merge 1334 --squash --delete-branch"
assert_has "merge 後に PR の状態を見て成否を決める" "PR #1334 は MERGED" "${out}"
assert_hasnt "鮮度の情報が取れないときは黙って通す" "警告: CI が緑になった後に" "${out}"

echo "== Test 9: CONFLICTING なら CI を待たずに merge しない =="
new_case t9
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":1334,"state":"OPEN","isDraft":false,"mergeable":"CONFLICTING","mergeStateStatus":"DIRTY",
 "headRefName":"improve/1333-wait-pr-checks","title":"[改善] テスト用","url":"https://example.invalid/pr/1334"}
JSON
out="$(run_merge 1334 --timeout 20 --interval 1)"
rc=$?
assert_eq "衝突していれば 4（#1365 で待ち側と共通の値になった）" "${rc}" "4"
assert_has "理由を出す" "main と衝突している" "${out}"
assert_has "run が作られないことまで言う" "pull_request の run を作らない" "${out}"
assert_has "取り込み方を案内する" "git fetch origin && git merge origin/main && git push" "${out}"
assert_eq "merge を呼ばない" "$(cat "${TAKO_GH_MOCK_DIR}/merged" 2>/dev/null)" ""
assert_eq "CI も待たない" "$(calls_of 'pr checks')" "0"

echo "== Test 10: BEHIND なら merge しない =="
new_case t10
cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":1334,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"BEHIND",
 "headRefName":"improve/1333-wait-pr-checks","title":"[改善] テスト用","url":"https://example.invalid/pr/1334"}
JSON
out="$(run_merge 1334 --timeout 20 --interval 1)"
rc=$?
assert_eq "main より古ければ 1" "${rc}" "1"
assert_has "取り込み方を案内する" "git merge origin/main" "${out}"
assert_eq "merge を呼ばない" "$(cat "${TAKO_GH_MOCK_DIR}/merged" 2>/dev/null)" ""

echo "== Test 11: CI が 1 本だけの時点では merge しない（#1313 そのもの）=="
new_case t11
checks_json "${CF}|pass|2026-09-11T04:24:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":1328,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"fix/1313-config-io-tmp","title":"[修正] テスト用","url":"https://example.invalid/pr/1328"}
JSON
out="$(run_merge 1328 --timeout 2 --interval 1)"
rc=$?
assert_eq "揃わなければタイムアウトの 2 をそのまま返す" "${rc}" "2"
assert_eq "merge を呼ばない" "$(cat "${TAKO_GH_MOCK_DIR}/merged" 2>/dev/null)" ""
assert_has "merge しない理由を出す" "merge しない: CI が揃っていない" "${out}"

echo "== Test 12: CI が赤なら merge しない =="
new_case t12
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|fail|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":1334,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"improve/1333-wait-pr-checks","title":"[改善] テスト用","url":"https://example.invalid/pr/1334"}
JSON
out="$(run_merge 1334 --timeout 20 --interval 1)"
rc=$?
assert_eq "赤なら 1" "${rc}" "1"
assert_eq "merge を呼ばない" "$(cat "${TAKO_GH_MOCK_DIR}/merged" 2>/dev/null)" ""

echo "== Test 13: 修正前の判定（TAKO_1333_LEGACY=1）では 1 本だけで完了と返る（検出力）=="
new_case t13
checks_json "${CF}|pass|2026-09-11T04:24:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(TAKO_1333_LEGACY=1 run_wait 1328 --timeout 20 --interval 1)"
rc=$?
assert_eq "旧判定は Cloudflare Pages 1 本で 0 を返す（= #1313 の穴）" "${rc}" "0"
assert_eq "旧判定は 1 回の観測で確定する" "$(calls_of 'pr checks')" "1"

echo "== Test 14: 修正前の判定では揺れの 1 回目で確定してしまう（検出力）=="
new_case t14
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pending|" \
  > "${TAKO_GH_MOCK_DIR}/checks.2.json"
out="$(TAKO_1333_LEGACY=1 run_wait 1328 --timeout 20 --interval 1)"
rc=$?
assert_eq "旧判定は揺れを見ずに 0 を返す" "${rc}" "0"
assert_eq "旧判定は 1 回の観測で確定する" "$(calls_of 'pr checks')" "1"

echo "== Test 15: 緑になった後に main が進んでいたら警告する（#1343 の事故クラス）=="
new_case t15
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":1334,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"improve/1333-wait-pr-checks","headRefOid":"deadbeef","baseRefName":"main",
 "title":"[改善] テスト用","url":"https://example.invalid/pr/1334"}
JSON
echo '[{"headSha":"deadbeef","createdAt":"2026-09-11T04:20:00Z"}]' > "${TAKO_GH_MOCK_DIR}/runlist.json"
echo '{"commit":{"committer":{"date":"2026-09-11T05:00:00Z"}}}' > "${TAKO_GH_MOCK_DIR}/api-commit.json"
echo '{"behind_by":2}' > "${TAKO_GH_MOCK_DIR}/api-compare.json"
out="$(run_merge 1334 --timeout 20 --interval 1)"
rc=$?
assert_eq "警告は出しても merge は止めない" "${rc}" "0"
assert_has "run の後に main が進んだことを名指しする" "警告: CI が緑になった後に main が進んでいる（未取り込み 2 本" "${out}"
assert_has "取り込み方を案内する" "git merge origin/main" "${out}"

new_case t15b
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":1334,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"improve/1333-wait-pr-checks","headRefOid":"deadbeef","baseRefName":"main",
 "title":"[改善] テスト用","url":"https://example.invalid/pr/1334"}
JSON
echo '[{"headSha":"deadbeef","createdAt":"2026-09-11T06:00:00Z"}]' > "${TAKO_GH_MOCK_DIR}/runlist.json"
echo '{"commit":{"committer":{"date":"2026-09-11T05:00:00Z"}}}' > "${TAKO_GH_MOCK_DIR}/api-commit.json"
echo '{"behind_by":2}' > "${TAKO_GH_MOCK_DIR}/api-compare.json"
out="$(run_merge 1334 --timeout 20 --interval 1)"
assert_eq "run より古い main の先頭では警告しない（run の merge 結果に入っている）" "$?" "0"
assert_hasnt "余計な警告を出さない" "警告: CI が緑になった後に" "${out}"

echo "== Test 16: worktree 事故で gh が落ちてもリモート head ブランチを消し切る（#1347）=="
BR="fix/1347-delete-remote-branch"
setup_1347() { # $1 = ケース名
  new_case "$1"
  checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
    > "${TAKO_GH_MOCK_DIR}/checks.1.json"
  cat > "${TAKO_GH_MOCK_DIR}/view.json" <<JSON
{"number":1348,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"${BR}","headRefOid":"cafebabe","baseRefName":"main","isCrossRepository":false,
 "title":"[修正] テスト用","url":"https://example.invalid/pr/1348"}
JSON
  printf '%s\n' "${BR}" > "${TAKO_GH_MOCK_DIR}/remote-branches"
  printf '%s' "${BR}" > "${TAKO_GH_MOCK_DIR}/merge-head"
}
remote_has() { grep -qxF "${BR}" "${TAKO_GH_MOCK_DIR}/remote-branches" 2>/dev/null && echo yes || echo no; }
remote_has_1430() { grep -qxF "${BR30}" "${TAKO_GH_MOCK_DIR}/remote-branches" 2>/dev/null && echo yes || echo no; }

setup_1347 t16
echo 1 > "${TAKO_GH_MOCK_DIR}/merge.rc"
printf "failed to run git: fatal: 'main' is already used by worktree at '/tmp/shared'\n" > "${TAKO_GH_MOCK_DIR}/merge.err"
out="$(run_merge 1348 --timeout 20 --interval 1)"
rc=$?
assert_eq "merge 自体が済んでいれば 0 で終わる" "${rc}" "0"
assert_has "消したことを 1 行で言う" "リモートブランチ ${BR} を削除した" "${out}"
assert_eq "リモート head ブランチが残らない" "$(remote_has)" "no"

setup_1347 t16legacy
echo 1 > "${TAKO_GH_MOCK_DIR}/merge.rc"
printf "failed to run git: fatal: 'main' is already used by worktree at '/tmp/shared'\n" > "${TAKO_GH_MOCK_DIR}/merge.err"
out="$(TAKO_1347_LEGACY=1 run_merge 1348 --timeout 20 --interval 1)"
assert_eq "修正前（gh 任せ）はリモートに残る = 検出力" "$(remote_has)" "yes"
assert_hasnt "修正前は削除の行も出ない" "を削除した" "${out}"

echo "== Test 17: gh が消せていれば何もしない（冪等）=="
setup_1347 t17
out="$(run_merge 1348 --timeout 20 --interval 1)"
rc=$?
assert_eq "正常な merge も 0" "${rc}" "0"
assert_has "削除済みと言う" "リモートブランチ ${BR} は削除済み" "${out}"
assert_eq "DELETE は呼ばない" "$(grep -c 'X DELETE' "${TAKO_GH_MOCK_DIR}/calls.log" 2>/dev/null || true)" "0"
assert_eq "リモートにも残っていない" "$(remote_has)" "no"

echo "== Test 18: head と base が同じときは触らない（main を消す経路を作らない）=="
new_case t18
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":1348,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"main","headRefOid":"cafebabe","baseRefName":"main","isCrossRepository":false,
 "title":"[修正] テスト用","url":"https://example.invalid/pr/1348"}
JSON
printf 'main\n' > "${TAKO_GH_MOCK_DIR}/remote-branches"
echo 1 > "${TAKO_GH_MOCK_DIR}/merge.rc"
printf 'failed to run git\n' > "${TAKO_GH_MOCK_DIR}/merge.err"
out="$(run_merge 1348 --timeout 20 --interval 1)"
assert_has "head と base が同じなら後始末をしない" "head と base が同じ" "${out}"
assert_eq "既定ブランチは消さない" "$(grep -c 'X DELETE' "${TAKO_GH_MOCK_DIR}/calls.log" 2>/dev/null || true)" "0"
assert_eq "main はリモートに残る" "$(grep -cxF main "${TAKO_GH_MOCK_DIR}/remote-branches")" "1"

echo "== Test 19: fork からの PR の head には触らない =="
new_case t19
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":1348,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"patch-1","headRefOid":"cafebabe","baseRefName":"main","isCrossRepository":true,
 "title":"[修正] テスト用","url":"https://example.invalid/pr/1348"}
JSON
printf 'patch-1\n' > "${TAKO_GH_MOCK_DIR}/remote-branches"
echo 1 > "${TAKO_GH_MOCK_DIR}/merge.rc"
printf 'failed to run git\n' > "${TAKO_GH_MOCK_DIR}/merge.err"
out="$(run_merge 1348 --timeout 20 --interval 1)"
assert_has "fork の head には触らないと言う" "fork からの PR なので head ブランチには触らない" "${out}"
assert_eq "DELETE は呼ばない" "$(grep -c 'X DELETE' "${TAKO_GH_MOCK_DIR}/calls.log" 2>/dev/null || true)" "0"

echo "== Test 20: 衝突で run が作られない状態は待たずに 4 で終わる（#1365）=="
setup_1365_conflict() { # $1 = ケース名, $2 = view.json の中身を足す（空可）
  new_case "$1"
  # 症状: 外部連携の Cloudflare Pages だけが並び、macOS / Windows は永久に登録されない
  checks_json "${CF}|pass|2026-09-11T04:24:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
  cat > "${TAKO_GH_MOCK_DIR}/view.json" <<JSON
{"number":1359,"state":"OPEN","isDraft":${2:-false},"mergeable":"CONFLICTING","mergeStateStatus":"DIRTY",
 "headRefName":"fix/775-close-origin","headRefOid":"cafebabe","baseRefName":"main","isCrossRepository":false,
 "title":"[修正] テスト用","url":"https://example.invalid/pr/1359"}
JSON
}

setup_1365_conflict t20
out="$(run_wait 1359 --timeout 60 --interval 1)"
rc=$?
assert_eq "衝突していれば 4（タイムアウトの 2 ではない）" "${rc}" "4"
assert_has "衝突を名指しする" "PR #1359 は base の main と衝突している（mergeable=CONFLICTING / mergeStateStatus=DIRTY）" "${out}"
assert_has "run が作られない理由を言う" "GitHub は merge コミットを作れないので pull_request の run を作らない" "${out}"
assert_has "次の一手を最簡形で出す" "git fetch origin && git merge origin/main && git push" "${out}"
assert_has "未登録のまま残っている名前も出す" "未登録のまま: ${MAC}, ${WIN}" "${out}"
assert_hasnt "タイムアウトとは言わない" "タイムアウト（" "${out}"
assert_eq "確定には 2 回連続の観測が要る（= ポーリング 2 回で終わる）" "$(calls_of 'pr checks')" "2"
assert_eq "mergeable は未登録が残っている間だけ引く" "$(calls_of 'pr view')" "2"
assert_has "1 回目は保留すると言う" "衝突を観測（mergeable=CONFLICTING / DIRTY）" "${out}"

setup_1365_conflict t20legacy
out="$(TAKO_1365_LEGACY=1 run_wait 1359 --timeout 3 --interval 1)"
rc=$?
assert_eq "修正前（衝突を見ない）はタイムアウトまで待つ = 検出力" "${rc}" "2"
assert_hasnt "修正前は衝突を名指しできない" "と衝突している" "${out}"
assert_eq "修正前は mergeable を引かない" "$(calls_of 'pr view')" "0"

setup_1365_conflict t20merge
out="$(run_merge 1359 --timeout 60 --interval 1)"
rc=$?
assert_eq "merge-pr.sh も同じ 4 で止まる" "${rc}" "4"
assert_has "同じ案内を出す（1 実装）" "GitHub は merge コミットを作れないので pull_request の run を作らない" "${out}"
assert_eq "merge を呼ばない" "$(cat "${TAKO_GH_MOCK_DIR}/merged" 2>/dev/null)" ""

echo "== Test 21: UNKNOWN（計算中）は待ち続け、MERGEABLE に遷移すれば従来どおり緑判定へ進む =="
new_case t21
checks_json "${CF}|pass|2026-09-11T04:24:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
checks_json "${CF}|pass|2026-09-11T04:24:00Z" > "${TAKO_GH_MOCK_DIR}/checks.2.json"
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.3.json"
cat > "${TAKO_GH_MOCK_DIR}/view.1.json" <<'JSON'
{"number":1360,"state":"OPEN","isDraft":false,"mergeable":"UNKNOWN","mergeStateStatus":"UNKNOWN",
 "headRefName":"improve/x","baseRefName":"main","title":"[改善] テスト用","url":"https://example.invalid/pr/1360"}
JSON
cat > "${TAKO_GH_MOCK_DIR}/view.2.json" <<'JSON'
{"number":1360,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"improve/x","baseRefName":"main","title":"[改善] テスト用","url":"https://example.invalid/pr/1360"}
JSON
out="$(run_wait 1360 --timeout 60 --interval 1)"
rc=$?
assert_eq "UNKNOWN では打ち切らず、揃えば 0" "${rc}" "0"
assert_hasnt "UNKNOWN を衝突と決めつけない" "と衝突している" "${out}"
assert_hasnt "UNKNOWN で保留の行も出さない" "衝突を観測" "${out}"
assert_has "揃ったことを言う" "CI が全部緑で揃った（期待 3 本 / 報告 3 本）" "${out}"
assert_eq "未登録が残っている 2 回だけ引く" "$(calls_of 'pr view')" "2"

echo "== Test 22: 待っている間に生まれた衝突は merge 直前の門で 4 になる =="
new_case t22
checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
cat > "${TAKO_GH_MOCK_DIR}/view.1.json" <<'JSON'
{"number":1348,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"improve/x","headRefOid":"cafebabe","baseRefName":"main","isCrossRepository":false,
 "title":"[改善] テスト用","url":"https://example.invalid/pr/1348"}
JSON
cat > "${TAKO_GH_MOCK_DIR}/view.2.json" <<'JSON'
{"number":1348,"state":"OPEN","isDraft":false,"mergeable":"CONFLICTING","mergeStateStatus":"DIRTY",
 "headRefName":"improve/x","headRefOid":"cafebabe","baseRefName":"main","isCrossRepository":false,
 "title":"[改善] テスト用","url":"https://example.invalid/pr/1348"}
JSON
out="$(run_merge 1348 --timeout 60 --interval 1)"
rc=$?
assert_eq "CI は緑でも衝突していれば 4" "${rc}" "4"
assert_has "衝突を名指しする" "merge しない: PR #1348 は base の main と衝突している" "${out}"
assert_eq "merge を呼ばない" "$(cat "${TAKO_GH_MOCK_DIR}/merged" 2>/dev/null)" ""
assert_has "CI 自体は緑だったことも残る" "CI が全部緑で揃った" "${out}"

echo "== Test 23: 判定材料が無いときは既存の扱いを壊さない（#1365 の縁）=="
new_case t23a
checks_json "${CF}|pass|2026-09-11T04:24:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
# view の応答ファイルを置かない = gh pr view が失敗する（ネットワーク断・権限不足）
out="$(run_wait 1361 --timeout 3 --interval 1)"
rc=$?
assert_eq "gh pr view が取れなくても待ちは続く（従来どおり 2）" "${rc}" "2"
assert_eq "警告は 1 回だけ出す" "$(grep -c '衝突の判定を省く' <<<"${out}")" "1"
assert_hasnt "衝突と決めつけない" "と衝突している" "${out}"

new_case t23b
checks_json "${CF}|pass|2026-09-11T04:24:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":1362,"state":"OPEN","isDraft":false,"mergeable":"","mergeStateStatus":"",
 "headRefName":"improve/x","baseRefName":"main","title":"[改善] テスト用","url":"https://example.invalid/pr/1362"}
JSON
out="$(run_wait 1362 --timeout 3 --interval 1)"
rc=$?
assert_eq "mergeable が空文字でも衝突にしない（従来どおり 2）" "${rc}" "2"
assert_hasnt "空文字を衝突と読まない" "と衝突している" "${out}"

setup_1365_conflict t23c true
out="$(run_wait 1359 --timeout 60 --interval 1)"
assert_eq "draft でも run は作られないので待ち側は 4" "$?" "4"
out="$(run_merge 1359 --timeout 60 --interval 1)"
rc=$?
assert_eq "merge 側は draft の門が先（従来どおり 1）" "${rc}" "1"
assert_has "draft だと言う" "draft のまま" "${out}"

echo "== Test 24: worktree から merge しても 0 で終わり、ローカル head は理由つきで残る（#1430）=="
# 実測（使い捨てリポ + 実 gh 2.88.1）: `gh pr merge --squash --delete-branch` を専用 worktree から
# 叩くと merge は成立（MERGED）するのに gh は 1 で終わり、リモートもローカルも消え残る。
# その「gh が 1」を merge の失敗と読ませないのが本 Issue
BR30="fix/1430-merge-pr-exit-code"
setup_1430() { # $1 = ケース名, $2 = seed_local_branch の第 2 引数（worktree / 空）
  new_case "$1"
  checks_json "${CF}|pass|2026-09-11T04:24:00Z" "${MAC}|pass|2026-09-11T04:36:50Z" "${WIN}|pass|2026-09-11T04:39:33Z" \
    > "${TAKO_GH_MOCK_DIR}/checks.1.json"
  cat > "${TAKO_GH_MOCK_DIR}/view.json" <<JSON
{"number":1431,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"${BR30}","headRefOid":"cafebabe","baseRefName":"main","isCrossRepository":false,
 "title":"[改善] テスト用","url":"https://example.invalid/pr/1431"}
JSON
  printf '%s\n' "${BR30}" > "${TAKO_GH_MOCK_DIR}/remote-branches"
  printf '%s' "${BR30}" > "${TAKO_GH_MOCK_DIR}/merge-head"
  seed_local_branch "${BR30}" "${2:-}"
}
# 実 gh の事故をそのまま再現する（rc=1・リモートもローカルも残す）
worktree_accident() {
  echo 1 > "${TAKO_GH_MOCK_DIR}/merge.rc"
  printf "failed to run git: fatal: 'main' is already used by worktree at '/tmp/shared'\n" \
    > "${TAKO_GH_MOCK_DIR}/merge.err"
}

setup_1430 t24 worktree
worktree_accident
out="$(run_merge_at "${CASE_DIR}/wt" 1431 --timeout 20 --interval 1)"
rc=$?
# git は作業ツリーのパスをシンボリックリンク解決後で持つ（macOS の /var → /private/var）ので、
# 期待値もスクリプトとは独立に pwd -P で取る
WT24="$(cd "${CASE_DIR}/wt" && pwd -P)"
assert_eq "merge が成立していれば worktree から実行しても 0" "${rc}" "0"
assert_has "gh の非ゼロは merge の失敗ではないと言い切る" "gh は 1 で終わったが merge は成立している" "${out}"
assert_hasnt "「merge は済んだが gh が」という誤読を招く言い方は残っていない" "merge は済んだが gh が" "${out}"
assert_has "リモート head は消す" "リモートブランチ ${BR30} を削除した" "${out}"
assert_has "ローカル head を消せない理由を名指しする" "ローカルブランチ ${BR30} は残す（作業ツリー ${WT24} が握っているので消せない）" "${out}"
assert_has "外し方まで出す" "git worktree remove ${WT24} && git branch -D ${BR30}" "${out}"
assert_has "最後の 1 行で終了コードの意味を言い切る" "merge 成立: PR #1431 は MERGED（https://example.invalid/pr/1431）/ 終了コード 0" "${out}"
assert_eq "握られているローカル head は残る（正当な例外）" "$(local_branch_exists "${BR30}")" "yes"

echo "== Test 25: どこも握っていないローカル head は自分で消す（#1430）=="
setup_1430 t25
worktree_accident
out="$(run_merge 1431 --timeout 20 --interval 1)"
rc=$?
assert_eq "0 で終わる" "${rc}" "0"
assert_has "消したことを 1 行で言う" "ローカルブランチ ${BR30} を削除した" "${out}"
assert_eq "ローカル head が消えている" "$(local_branch_exists "${BR30}")" "no"

echo "== Test 25b: 本体の作業ツリーが head を握っているときは「畳め」と言わない（#1430）=="
# 連結された作業ツリーは畳めばブランチが解放されるが、**本体は畳めない**ので
# `git worktree remove` を案内すると実行できないコマンドを渡すことになる
setup_1430 t25b current
worktree_accident
out="$(run_merge 1431 --timeout 20 --interval 1)"
rc=$?
REPO25B="$(cd "${CASE_DIR}/repo" && pwd -P)"
assert_eq "0 で終わる" "${rc}" "0"
assert_has "握っているのが本体だと分かる形で残す" "ローカルブランチ ${BR30} は残す（作業ツリー ${REPO25B} が握っているので消せない）" "${out}"
assert_has "本体には「別のブランチへ移れ」と言う" "別のブランチへ移れば消せる: git -C ${REPO25B} switch main && git branch -D ${BR30}" "${out}"
assert_hasnt "本体に「畳め」とは言わない" "git worktree remove ${REPO25B}" "${out}"
assert_eq "ローカル head は残る" "$(local_branch_exists "${BR30}")" "yes"

echo "== Test 26: すでに MERGED の PR への再実行は 0（冪等・#1430 の実在した 1）=="
# 実測: 修正前は「merge しない: PR #N は OPEN ではない（MERGED）」で 1 を返していた。
# merge 済みは**望んだ終わり方に到達している**ので、自動化には 0 を返す
setup_1430 t26 worktree
printf 'x' > "${TAKO_GH_MOCK_DIR}/merged" # 偽 gh の pr view が MERGED を返す
out="$(run_merge_at "${CASE_DIR}/wt" 1431 --timeout 20 --interval 1)"
rc=$?
assert_eq "再実行は 0" "${rc}" "0"
assert_has "すでに merge 済みだと言う" "PR #1431 はすでに merge 済み（待つ前）" "${out}"
assert_eq "merge を呼び直さない" "$(calls_of 'pr merge')" "0"
assert_has "後始末は再実行でも閉じる" "リモートブランチ ${BR30} を削除した" "${out}"
assert_has "終了コードの意味を言い切る" "/ 終了コード 0" "${out}"

echo "== Test 27: merge されずに閉じられた PR は従来どおり 1 =="
setup_1430 t27
jq '.state = "CLOSED"' "${TAKO_GH_MOCK_DIR}/view.json" > "${TAKO_GH_MOCK_DIR}/view.json.new"
mv "${TAKO_GH_MOCK_DIR}/view.json.new" "${TAKO_GH_MOCK_DIR}/view.json"
out="$(run_merge 1431 --timeout 20 --interval 1)"
rc=$?
assert_eq "CLOSED は 1（望んだ状態ではない）" "${rc}" "1"
assert_has "理由を名指しする" "OPEN ではない（CLOSED）" "${out}"
assert_eq "merge を呼ばない" "$(calls_of 'pr merge')" "0"

echo "== Test 28: merge 自体が成立しなかったら 1 で理由を名指しする =="
setup_1430 t28
echo 1 > "${TAKO_GH_MOCK_DIR}/merge.rc"
printf 'failed to merge: base branch was modified\n' > "${TAKO_GH_MOCK_DIR}/merge.err"
: > "${TAKO_GH_MOCK_DIR}/merge.not-merged" # 状態は OPEN のまま
out="$(run_merge 1431 --timeout 20 --interval 1)"
rc=$?
assert_eq "merge が成立していなければ 1" "${rc}" "1"
assert_has "PR の状態と gh の終了コードを両方出す" "merge に失敗した（PR の状態 OPEN / gh の終了コード 1）" "${out}"
assert_eq "成立していないので後始末はしない" "$(remote_has_1430)" "yes"
assert_eq "ローカル head にも触らない" "$(local_branch_exists "${BR30}")" "yes"

echo "== Test 29: 修正前（TAKO_1430_LEGACY=1）はローカルが残り、再実行が 1 になる（検出力）=="
setup_1430 t29 worktree
worktree_accident
out="$(TAKO_1430_LEGACY=1 run_merge_at "${CASE_DIR}/wt" 1431 --timeout 20 --interval 1)"
assert_hasnt "修正前はローカル head に一切触れない" "ローカルブランチ" "${out}"

setup_1430 t29b worktree
printf 'x' > "${TAKO_GH_MOCK_DIR}/merged"
out="$(TAKO_1430_LEGACY=1 run_merge_at "${CASE_DIR}/wt" 1431 --timeout 20 --interval 1)"
rc=$?
assert_eq "修正前は merge 済みへの再実行が 1" "${rc}" "1"
assert_has "修正前は「OPEN ではない」で拒む" "OPEN ではない（MERGED）" "${out}"
}

tests_30_to_41() {
echo "== Test 30: skip（docs だけの PR の macOS / Windows）は完了・緑として数える（#2084）=="
new_case t30
checks_json "${CF}|pass|2026-10-15T01:02:00Z" "${MAC}|skipping|2026-10-15T01:00:30Z" "${WIN}|skipping|2026-10-15T01:00:30Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2084 --timeout 20 --interval 1)"
rc=$?
assert_eq "skip が混ざっても全部そろえば 0" "${rc}" "0"
assert_has "skip の結論をそのまま出す（macOS）" "[skipping] ${MAC}" "${out}"
assert_has "揃ったことを言う" "CI が全部緑で揃った（期待 3 本 / 報告 3 本）" "${out}"
assert_has "skip の本数を言う" "うち 2 本は skip（成功扱い" "${out}"
assert_eq "skip でも確定には 2 回連続の観測が要る" "$(calls_of 'pr checks')" "2"

new_case t30b
checks_json "${CF}|pass|2026-10-15T01:02:00Z" "${MAC}|pass|2026-10-15T01:40:00Z" "${WIN}|pass|2026-10-15T01:35:00Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2084 --timeout 20 --interval 1)"
assert_hasnt "skip が無ければ skip の行を出さない" "は skip（成功扱い" "${out}"

echo "== Test 31: 判定ジョブが落ちて Rust のジョブが skip になった形は 1（#2084）=="
new_case t31 "  changes:
    name: 変更範囲の判定（#2084）
    runs-on: ubuntu-latest
    steps:
      - run: echo hi"
CHG="変更範囲の判定（#2084）"
checks_json "${CF}|pass|2026-10-15T01:02:00Z" "${CHG}|fail|2026-10-15T01:00:20Z" \
  "${MAC}|skipping|2026-10-15T01:00:30Z" "${WIN}|skipping|2026-10-15T01:00:30Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2084 --timeout 20 --interval 1)"
rc=$?
assert_eq "判定が落ちていれば skip が緑でも 1" "${rc}" "1"
assert_has "期待に判定ジョブが入る" "期待: ${CHG}" "${out}"
assert_has "失敗の本数を出す" "失敗しているチェックが 1 本ある" "${out}"

echo "== Test 32: Rust のジョブが判定待ち（未登録）のあいだは skip を待つ（#2084）=="
new_case t32 "  changes:
    name: 変更範囲の判定（#2084）
    runs-on: ubuntu-latest
    steps:
      - run: echo hi"
checks_json "${CF}|pass|2026-10-15T01:02:00Z" "${CHG}|pending|" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
checks_json "${CF}|pass|2026-10-15T01:02:00Z" "${CHG}|pass|2026-10-15T01:00:20Z" > "${TAKO_GH_MOCK_DIR}/checks.2.json"
checks_json "${CF}|pass|2026-10-15T01:02:00Z" "${CHG}|pass|2026-10-15T01:00:20Z" \
  "${MAC}|skipping|2026-10-15T01:00:30Z" "${WIN}|skipping|2026-10-15T01:00:30Z" > "${TAKO_GH_MOCK_DIR}/checks.3.json"
printf '{"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN","baseRefName":"main"}\n' > "${TAKO_GH_MOCK_DIR}/view.json"
out="$(run_wait 2084 --timeout 20 --interval 1)"
rc=$?
assert_eq "判定の後に skip が登録されて 0" "${rc}" "0"
assert_hasnt "判定だけ緑の時点では揃ったと言わない（1 回目の観測は 3 本目以降）" "全 2 本が完了" "${out}"
assert_has "skip の本数を言う" "うち 2 本は skip（成功扱い" "${out}"

# 上限に達した時点ではまだ macOS が走っている形（#2040 = 上限 2400 秒を 19 秒超えた macOS）。
# 1 回目の応答だけを置くので、2 回目以降はケースごとに書く。上限は環境変数で 0 秒へ縮めて注入する
setup_2047_late() {
  new_case "$1"
  checks_json "${CF}|pass|2026-10-15T19:30:00Z" "${MAC}|pending|" "${WIN}|pass|2026-10-15T20:03:55Z" \
    > "${TAKO_GH_MOCK_DIR}/checks.1.json"
  cat > "${TAKO_GH_MOCK_DIR}/view.json" <<'JSON'
{"number":2141,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"fix/2047-wait-pr-checks-timeout","title":"[修正] テスト用","url":"https://example.invalid/pr/2141"}
JSON
}
# 上限の直後の応答（$1 = 何回目, $2 = macOS の結論, $3 = Windows の結論）
late_reply() {
  local mac_at="2026-10-15T20:22:57Z" win_at="2026-10-15T20:03:55Z"
  [[ "$2" == "pending" ]] && mac_at=""
  [[ "$3" == "pending" ]] && win_at=""
  checks_json "${CF}|pass|2026-10-15T19:30:00Z" "${MAC}|$2|${mac_at}" "${WIN}|$3|${win_at}" \
    > "${TAKO_GH_MOCK_DIR}/checks.$1.json"
}

echo "== Test 33: 上限の直後に緑がそろったら緑で終わる = 時間切れを失敗にしない（#2047）=="
setup_2047_late t33
late_reply 2 pass pass
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=0 run_wait 2141 --interval 1)"
rc=$?
assert_eq "上限を縮めても、直後に緑がそろえば 0" "${rc}" "0"
assert_has "上限の出どころを言う" "上限 0 秒 = TAKO_WAIT_PR_CHECKS_TIMEOUT" "${out}"
assert_has "上限に達したことを言い、最後にもう一度見る" "上限 0 秒に達した。時間切れ = 失敗とはせず、最後にもう一度状態を確かめる" "${out}"
assert_has "揃ったことを言う" "CI が全部緑で揃った（期待 3 本 / 報告 3 本）" "${out}"
assert_has "結論と完了時刻を出す（macOS）" "[pass] ${MAC} — 完了 2026-10-15T20:22:57Z" "${out}"
assert_hasnt "タイムアウトとは言わない" "タイムアウト（" "${out}"
assert_hasnt "merge してはいけないとは言わない" "merge してはいけない" "${out}"
assert_eq "最後の確認も 2 回連続の観測で確定する（上限の 1 回 + 2 回）" "$(calls_of 'pr checks')" "3"

setup_2047_late t33legacy
late_reply 2 pass pass
out="$(TAKO_2047_LEGACY=1 TAKO_WAIT_PR_CHECKS_TIMEOUT=0 run_wait 2141 --interval 1)"
rc=$?
assert_eq "修正前（最後の確認をしない）は緑の直前で 2 = 検出力" "${rc}" "2"
assert_has "修正前は merge してはいけないと誤判定する" "merge してはいけない（CI の結論が出ていない）" "${out}"
assert_eq "修正前は上限の 1 回で打ち切る" "$(calls_of 'pr checks')" "1"

setup_2047_late t33merge
late_reply 2 pass pass
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=0 run_merge 2141 --interval 1)"
rc=$?
assert_eq "merge-pr.sh も環境変数の上限を受け取り、上限の直後の緑で merge する" "${rc}" "0"
assert_has "merge-pr.sh 経由でも上限の出どころが見える" "上限 0 秒 = TAKO_WAIT_PR_CHECKS_TIMEOUT" "${out}"
assert_eq "squash + ブランチ削除で merge する" "$(cat "${TAKO_GH_MOCK_DIR}/merged" 2>/dev/null)" "pr merge 2141 --squash --delete-branch"

setup_2047_late t33ready
# 上限に達したのが「1 回目の完了を見た」その観測だった形 = 足す観測は 1 回で確定する
checks_json "${CF}|pass|2026-10-15T19:30:00Z" "${MAC}|pass|2026-10-15T20:22:57Z" "${WIN}|pass|2026-10-15T20:03:55Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=0 run_wait 2141 --interval 1)"
rc=$?
assert_eq "上限の観測が 1 回目の完了なら、確認の 1 回で 0" "${rc}" "0"
assert_eq "足す観測は 1 回だけ（計 2 回）" "$(calls_of 'pr checks')" "2"

echo "== Test 34: 最後の確認でも未完了・赤・揺れなら従来どおり merge してはいけない（#2047）=="
setup_2047_late t34pending
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=0 run_wait 2141 --interval 1)"
rc=$?
assert_eq "最後の確認でも実行中ならタイムアウト 2" "${rc}" "2"
assert_has "最後の確認をしたうえでの結論だと言う" "タイムアウト（0 秒 + 最後の確認 1 回 / 2 回確認）: CI が揃わなかった" "${out}"
assert_has "実行中の本数を出す" "実行中: 1 本" "${out}"
assert_has "merge してはいけないと言う" "merge してはいけない（CI の結論が出ていない）" "${out}"
assert_has "上限の伸ばし方を出す" "上限は TAKO_WAIT_PR_CHECKS_TIMEOUT=<秒> か --timeout <秒> で伸ばせる（既定 6600 秒）" "${out}"
assert_hasnt "緑で揃ったとは言わない" "CI が全部緑で揃った" "${out}"
assert_eq "完了でないと分かった時点で打ち切る（足す観測は 1 回）" "$(calls_of 'pr checks')" "2"

new_case t34missing
checks_json "${CF}|pass|2026-10-15T19:30:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=0 run_wait 2141 --interval 1)"
rc=$?
assert_eq "最後の確認でも未登録が残ればタイムアウト 2" "${rc}" "2"
assert_has "未登録の名前を出す" "未登録: ${MAC}, ${WIN}" "${out}"

setup_2047_late t34red
late_reply 2 fail pass
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=0 run_wait 2141 --interval 1)"
rc=$?
assert_eq "最後の確認で赤がそろえば 1（タイムアウトの 2 ではない）" "${rc}" "1"
assert_has "失敗の本数を出して merge してはいけないと言う" "失敗しているチェックが 1 本ある。merge してはいけない" "${out}"
assert_has "赤の結論を出す" "[fail] ${MAC}" "${out}"
assert_eq "赤も 2 回連続の観測で確定する" "$(calls_of 'pr checks')" "3"

setup_2047_late t34redmerge
late_reply 2 fail pass
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=0 run_merge 2141 --interval 1)"
rc=$?
assert_eq "merge-pr.sh も最後の確認の赤で 1" "${rc}" "1"
assert_has "merge しない理由を言う" "merge しない: CI が揃っていない（wait-pr-checks.sh の終了コード 1）" "${out}"
assert_eq "merge を呼ばない" "$(calls_of 'pr merge')" "0"

setup_2047_late t34wobble
late_reply 2 pass pass
late_reply 3 pass pending
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=0 run_wait 2141 --interval 1)"
rc=$?
assert_eq "最後の確認で揺れたら確定しない（タイムアウト 2）" "${rc}" "2"
assert_has "揺れを 1 行で出す" "揺れ: 完了の観測を取り消す" "${out}"
assert_hasnt "緑で揃ったとは言わない" "CI が全部緑で揃った" "${out}"
assert_eq "足す観測は最大 2 回（計 3 回）" "$(calls_of 'pr checks')" "3"

setup_2047_late t34flip
late_reply 2 pass pass
late_reply 3 fail pass
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=0 run_wait 2141 --interval 1)"
rc=$?
assert_eq "完了どうしでも結論が食い違えば確定しない（タイムアウト 2）" "${rc}" "2"
assert_has "結論が揺れたと言う" "完了の結論が観測ごとに揺れて確定しなかった" "${out}"
assert_eq "足す観測は最大 2 回で止まる（計 3 回）" "$(calls_of 'pr checks')" "3"

echo "== Test 35: 上限は --timeout > TAKO_WAIT_PR_CHECKS_TIMEOUT > 既定（#2047）=="
new_case t35
checks_json "${CF}|pass|2026-10-15T19:30:00Z" "${MAC}|pass|2026-10-15T20:22:57Z" "${WIN}|pass|2026-10-15T20:03:55Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2141 --interval 1)"
assert_has "既定は 6600 秒" "上限 6600 秒 = 既定" "${out}"
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=7 run_wait 2141 --interval 1)"
assert_has "環境変数で変えられる" "上限 7 秒 = TAKO_WAIT_PR_CHECKS_TIMEOUT" "${out}"
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=7 run_wait 2141 --timeout 9 --interval 1)"
assert_has "--timeout が環境変数より優先" "上限 9 秒 = --timeout" "${out}"
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT='' run_wait 2141 --interval 1)"
assert_has "空の環境変数は未設定と同じ（既定）" "上限 6600 秒 = 既定" "${out}"
out="$(TAKO_WAIT_PR_CHECKS_TIMEOUT=40m run_wait 2141 --interval 1)"
rc=$?
assert_eq "数値でない環境変数は 3" "${rc}" "3"
assert_has "どこの値が駄目かを名指しする" "TAKO_WAIT_PR_CHECKS_TIMEOUT が数値ではない: 40m" "${out}"
out="$(run_wait 2141 --timeout 40m --interval 1)"
assert_has "--timeout の誤りは従来どおり --timeout を名指しする" "--timeout が数値ではない: 40m" "${out}"
out="$(TAKO_2047_LEGACY=1 run_wait 2141 --interval 1)"
assert_has "修正前の既定は 2400 秒" "上限 2400 秒 = 既定" "${out}"

# 既定の上限は、緑になり得る macOS の run を CI 自身より先に諦めない値であること
# （実物の ci.yml の macOS job の timeout-minutes 以上 = wait-pr-checks.sh の DEFAULT_TIMEOUT の根拠）。
# job の上限を伸ばしたのに待ちを据え置くと、ここで落ちる
MAC_LIMIT_MIN="$(awk '
  /^  [A-Za-z0-9_-]+:[ \t]*$/ { in_mac = ($0 ~ /^  macos:/) }
  in_mac && /^    timeout-minutes:/ { sub(/^    timeout-minutes:[ \t]*/, ""); print; exit }
' "${REPO_ROOT}/.github/workflows/ci.yml")"
DEFAULT_SEC="$(sed -n 's/^DEFAULT_TIMEOUT=\([0-9][0-9]*\)$/\1/p' "${WAIT_SH}")"
if [[ "${MAC_LIMIT_MIN}" =~ ^[0-9]+$ && "${DEFAULT_SEC}" =~ ^[0-9]+$ ]]; then
  if [[ ${DEFAULT_SEC} -ge $((MAC_LIMIT_MIN * 60)) ]]; then
    ok "既定の上限 ${DEFAULT_SEC} 秒は macOS の job の上限 ${MAC_LIMIT_MIN} 分以上"
  else
    ng "既定の上限が macOS の job の上限より短い" "DEFAULT_TIMEOUT=${DEFAULT_SEC} 秒 / timeout-minutes: ${MAC_LIMIT_MIN}"
  fi
else
  ng "既定の上限と macOS の job の上限を読めない" "DEFAULT_TIMEOUT='${DEFAULT_SEC}' / timeout-minutes='${MAC_LIMIT_MIN}'"
fi

# ---------------------------------------------------------------- #1704: gh に届かない
# 9/24 に PR #1669 / #1630 の worker が踏んだ形: CI は全緑なのに gh pr checks が 1 回だけ
# `error connecting to api.github.com` で落ち、待ちが 3（gh のエラー）で終わった。
# 呼び手は 3 と 1（赤）をどちらも「merge してはいけない」と読むので、ネットの瞬断が赤に化ける
VIEW_OK='{"number":1669,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"fix/1704-x","baseRefName":"main","title":"[修正] テスト用","url":"https://example.invalid/pr/1669"}'

echo "== Test 36: gh が 1 回だけ届かなくても、やり直して緑なら 0（#1704）=="
new_case t36
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.2.json"
out="$(run_wait 1669 --timeout 20 --interval 1)"
rc=$?
assert_eq "1 回失敗 → 2 回目成功は 0" "${rc}" "0"
assert_has "やり直したことを 1 行で出す" "gh pr checks が GitHub に届かない（1/5 回目: error connecting to api.github.com）" "${out}"
assert_has "緑で揃ったと言う" "CI が全部緑で揃った（期待 3 本 / 報告 3 本）" "${out}"
assert_eq "やり直しの 1 回 + 確定の 2 回連続の観測" "$(calls_of 'pr checks')" "3"

# A/B: 修正前の腕（やり直さない）は同じ応答で 3 = gh のエラーになる。これが #1704 の症状そのもの
new_case t36legacy
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.2.json"
out="$(TAKO_1704_LEGACY=1 run_wait 1669 --timeout 20 --interval 1)"
rc=$?
assert_eq "修正前の腕は CI が全緑でも 3 で終わる" "${rc}" "3"
assert_eq "修正前の腕はやり直さない" "$(calls_of 'pr checks')" "1"

# 接続エラーの言い方は 1 つではない（gh は DNS だけを整形し、ほかは Go の原文のまま出す）
i=0
for msg in \
  'Get "https://api.github.com/graphql": dial tcp: lookup api.github.com: no such host' \
  'Post "https://api.github.com/graphql": read tcp 192.0.2.10:50000->198.51.100.7:443: read: connection reset by peer' \
  'Post "https://api.github.com/graphql": net/http: TLS handshake timeout' \
  'non-200 OK status code: 502 Bad Gateway body: ""' \
  'HTTP 503: Service Unavailable (https://api.github.com/repos/o/r/commits/x)' \
  'GraphQL: Something went wrong while executing your query. This may be the result of a timeout'; do
  i=$((i + 1))
  new_case "t36form${i}"
  printf 'ERR 1 %s\n' "${msg}" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
  green_checks > "${TAKO_GH_MOCK_DIR}/checks.2.json"
  out="$(run_wait 1669 --timeout 20 --interval 1)"
  assert_eq "接続エラーの形 ${i} もやり直して 0（${msg:0:40}…）" "$?" "0"
done

echo "== Test 37: 届かないまま使い切ったら到達性の 5（赤の 1・gh のエラーの 3 と分ける。#1704）=="
new_case t37
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1669 --timeout 20 --interval 1)"
rc=$?
assert_eq "届かないままなら 5" "${rc}" "5"
assert_eq "既定は 5 回試す" "$(calls_of 'pr checks')" "5"
assert_has "到達性を名指しした 1 行の理由" "到達不能: GitHub API に届かない（gh pr checks を 5 回試して全部が接続エラー / 最後: error connecting to api.github.com）" "${out}"
assert_has "CI の結論ではないと言い切る" "CI の結論ではない（赤でも時間切れでもない）" "${out}"
assert_eq "理由は 1 行（到達不能の行は 1 本）" "$(grep -c '^到達不能: ' <<<"${out}")" "1"
assert_hasnt "失敗のチェックがあるとは言わない" "失敗しているチェック" "${out}"
assert_hasnt "gh のエラー（3）の言い方をしない" "gh pr checks が失敗した" "${out}"

new_case t37n
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(TAKO_GH_RETRY_ATTEMPTS=3 run_wait 1669 --timeout 20 --interval 1)"
assert_eq "回数を変えても届かなければ 5" "$?" "5"
assert_eq "TAKO_GH_RETRY_ATTEMPTS=3 なら 3 回で諦める" "$(calls_of 'pr checks')" "3"

# 待っている途中の瞬断: 1 回目の観測が緑 → 2 回目の呼び出しが落ちる → やり直しで緑。
# やり直しは 1 回の観測の内側なので、2 回連続の観測による確定はそのまま効く
new_case t37mid
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/checks.2.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.3.json"
out="$(run_wait 1669 --timeout 20 --interval 1)"
assert_eq "待ちの途中の瞬断もやり直して 0" "$?" "0"
assert_eq "観測 2 回 + やり直し 1 回" "$(calls_of 'pr checks')" "3"

echo "== Test 38: 既存の結論は届かなかったことに化けない（#1704）=="
new_case t38red
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
checks_json "${CF}|pass|2026-09-24T04:24:00Z" "${MAC}|fail|2026-09-24T04:56:50Z" "${WIN}|pass|2026-09-24T04:49:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.2.json"
out="$(run_wait 1669 --timeout 20 --interval 1)"
assert_eq "やり直した先が赤なら従来どおり 1" "$?" "1"
assert_has "失敗の本数を出す" "失敗しているチェックが 1 本ある。merge してはいけない" "${out}"

new_case t38auth
printf 'ERR 1 HTTP 401: Bad credentials (https://api.github.com/graphql)\nTry authenticating with:  gh auth login\n' \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1669 --timeout 20 --interval 1)"
assert_eq "認証切れは接続エラーではない = 従来どおり 3" "$?" "3"
assert_eq "認証切れはやり直さない" "$(calls_of 'pr checks')" "1"
assert_has "gh の言い分をそのまま出す" "Bad credentials" "${out}"

new_case t38nopr
printf 'ERR 1 GraphQL: Could not resolve to a PullRequest with the number of 99999. (repository.pullRequest)\n' \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 99999 --timeout 20 --interval 1)"
assert_eq "存在しない PR（could not resolve to …）は名前解決の失敗と取り違えず 3" "$?" "3"
assert_eq "存在しない PR はやり直さない" "$(calls_of 'pr checks')" "1"

new_case t38empty
: > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1669 --timeout 20 --interval 1)"
assert_eq "応答が空（終了コード 0）は 3" "$?" "3"
assert_has "空だったと言う" "gh pr checks の応答が空" "${out}"
assert_eq "空の応答はやり直さない" "$(calls_of 'pr checks')" "1"

new_case t38json
printf '[{"name":"Cloudflare Pages","bucket":\n' > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 1669 --timeout 20 --interval 1)"
assert_eq "JSON が壊れていれば 3" "$?" "3"
assert_has "JSON として読めないと言う" "gh pr checks の応答を JSON として読めない" "${out}"
assert_eq "壊れた JSON はやり直さない" "$(calls_of 'pr checks')" "1"

echo "== Test 39: merge-pr.sh も届かないことを 5 で返し、merge を呼ばない（#1704）=="
new_case t39wait
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
printf '%s\n' "${VIEW_OK}" > "${TAKO_GH_MOCK_DIR}/view.json"
out="$(run_merge 1669 --timeout 20 --interval 1)"
rc=$?
assert_eq "待ち側が 5 なら merge-pr.sh も 5" "${rc}" "5"
assert_has "CI が揃っていないとは言わず、届かないと言う" "merge しない: GitHub API に届かない（wait-pr-checks.sh の終了コード 5。CI の結論ではない）" "${out}"
assert_hasnt "CI が揃っていないとは言わない" "merge しない: CI が揃っていない" "${out}"
assert_eq "merge を呼ばない" "$(calls_of 'pr merge')" "0"

new_case t39view
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/view.1.json"
printf '%s\n' "${VIEW_OK}" > "${TAKO_GH_MOCK_DIR}/view.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_merge 1669 --timeout 20 --interval 1)"
assert_eq "gh pr view の 1 回の瞬断はやり直して merge まで進む（0）" "$?" "0"
assert_has "やり直したことを出す" "gh pr view が GitHub に届かない（1/5 回目" "${out}"
assert_eq "merge を 1 回呼ぶ" "$(calls_of 'pr merge')" "1"

new_case t39viewdown
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/view.json"
out="$(run_merge 1669 --timeout 20 --interval 1)"
assert_eq "gh pr view が届かないままなら 5" "$?" "5"
assert_has "merge しない理由に到達性を名指しする" "merge しない: GitHub API に届かない（gh pr view を 5 回試して全部が接続エラー" "${out}"
assert_eq "CI を待たない" "$(calls_of 'pr checks')" "0"
assert_eq "merge を呼ばない" "$(calls_of 'pr merge')" "0"

# merge の後で状態を確かめられない = merge は成立しているかもしれない。打ち直せば
# MERGED の再実行として 0 で終わる（#1430）ので、そう案内する
new_case t39after
printf '%s\n' "${VIEW_OK}" > "${TAKO_GH_MOCK_DIR}/view.1.json"
printf '%s\n' "${VIEW_OK}" > "${TAKO_GH_MOCK_DIR}/view.2.json"
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/view.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_merge 1669 --timeout 20 --interval 1)"
assert_eq "merge の後に状態を確かめられなければ 5" "$?" "5"
assert_has "merge の成否が分からないと言う" "merge の成否を確かめられない: GitHub API に届かない" "${out}"
assert_has "打ち直しで MERGED なら 0 と案内する" "MERGED なら後始末だけ確かめて 0 で終わる" "${out}"
assert_eq "merge は呼んでいる" "$(calls_of 'pr merge')" "1"

new_case t39merge
printf '%s\n' "${VIEW_OK}" > "${TAKO_GH_MOCK_DIR}/view.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
: > "${TAKO_GH_MOCK_DIR}/merge.not-merged"
echo 1 > "${TAKO_GH_MOCK_DIR}/merge.rc"
printf 'error connecting to api.github.com\ncheck your internet connection or https://githubstatus.com\n' \
  > "${TAKO_GH_MOCK_DIR}/merge.err"
# 注入（#2690。手掛かりが出ることの確認用）: CI で出た 2 件の FAIL をこの腕の 1 回だけ起こす
t39_path="${PATH}"
t39_fail="${FAIL}"
case "${TAKO_2690_INJECT:-}" in
  merge-rc) chmod 000 "${TAKO_GH_MOCK_DIR}/merge.rc" ;;
  classify)
    # 接続エラーの判定の grep（引数に判定の式が入る）のうち、gh pr merge の言い分を読ませた 1 回だけを落とす。
    # 「最初の 1 回」で選ばない: 同じ判定は待ち側（wait-pr-checks.sh の gh_retry）も通り、#2883 から先に来る（#3181）
    mkdir -p "${CASE_DIR}/inject"
    cat > "${CASE_DIR}/inject/grep" <<'INJECT_EOF'
#!/bin/sh
case "$*" in
  *"error connecting to|"*) ;;
  *) exec "${TAKO_MOCK_REAL_GREP}" "$@" ;;
esac
used="${0%/*}/used"
said="$(cat)"
case "${said}" in
  *"error connecting to api.github.com"*) [ -f "${used}" ] || { : > "${used}"; exit 1; } ;;
esac
printf '%s\n' "${said}" | "${TAKO_MOCK_REAL_GREP}" "$@"
INJECT_EOF
    chmod +x "${CASE_DIR}/inject/grep"
    TAKO_MOCK_REAL_GREP="$(command -v grep)"
    export TAKO_MOCK_REAL_GREP
    t39_path="${CASE_DIR}/inject:${PATH}"
    ;;
esac
out="$(PATH="${t39_path}" run_merge 1669 --timeout 20 --interval 1)"
assert_eq "gh pr merge が届かず merge されていなければ 5" "$?" "5"
assert_has "merge しない理由に到達性を名指しする" "merge しない: gh pr merge が GitHub API に届かなかった" "${out}"
# 注入が狙った所に当たったか（#3181）。使われた跡は merge-rc = 偽 gh の merge が 0 で終わった記録、classify = 印。
# 別の判定で使い切ると跡は残っても結果が変わらないので、落ちた件数も見る
if [[ -n "${TAKO_2690_INJECT:-}" ]]; then
  t39_fail=$((FAIL - t39_fail))
  t39_used="使われなかった"
  if grep -q ' rc=0 gh pr merge ' "${TAKO_GH_MOCK_DIR}/trace.log" || [[ -f "${CASE_DIR}/inject/used" ]]; then t39_used="使われた"; fi
  if [[ "${t39_used}" != "使われた" || ${t39_fail} -ne 2 ]]; then
    ng "注入 ${TAKO_2690_INJECT} が t39merge の 2 件を落とす" "注入は${t39_used} / 落ちたのは ${t39_fail} 件"
  fi
fi

new_case t39mergefail
printf '%s\n' "${VIEW_OK}" > "${TAKO_GH_MOCK_DIR}/view.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
: > "${TAKO_GH_MOCK_DIR}/merge.not-merged"
echo 1 > "${TAKO_GH_MOCK_DIR}/merge.rc"
printf 'GraphQL: Pull Request is not mergeable (mergePullRequest)\n' > "${TAKO_GH_MOCK_DIR}/merge.err"
out="$(run_merge 1669 --timeout 20 --interval 1)"
assert_eq "接続エラーではない merge の失敗は従来どおり 1" "$?" "1"
assert_has "従来の言い方のまま" "merge に失敗した（PR の状態 OPEN" "${out}"

echo "== Test 40: 接続エラーの判定とやり直しの間隔（lib/gh-retry.sh の関数。#1704）=="
(
  # shellcheck source=lib/gh-retry.sh
  . "${REPO_ROOT}/scripts/lib/gh-retry.sh"
  for e in "error connecting to api.github.com" "dial tcp: lookup api.github.com: no such host" \
    "connect: connection refused" "read: connection reset by peer" "i/o timeout" \
    "net/http: TLS handshake timeout" "context deadline exceeded (Client.Timeout exceeded while awaiting headers)" \
    "unexpected EOF" "HTTP 502: Bad Gateway" "HTTP 504: Gateway Timeout" "connect: network is unreachable"; do
    if gh_unreachable_error "${e}"; then echo "PASS 接続エラー: ${e}"; else echo "FAIL 接続エラーと読めない: ${e}"; fi
  done
  for e in "HTTP 401: Bad credentials" "To get started with GitHub CLI, please run:  gh auth login" \
    "GraphQL: Could not resolve to a PullRequest with the number of 1. (repository.pullRequest)" \
    "no checks reported on the 'x' branch" "HTTP 404: Not Found" "API rate limit exceeded for user ID 1." \
    "HTTP 500: Internal Server Error" ""; do
    if gh_unreachable_error "${e}"; then echo "FAIL 接続エラーと取り違える: ${e}"; else echo "PASS 接続エラーではない: ${e}"; fi
  done
  # 指数バックオフ: 既定は 1, 2, 4, 8 秒（5 回試す = 待ちは 4 回で計 15 秒 = 数十秒以内）。
  # このテストは TAKO_GH_RETRY_BASE=0 で走るので、lib の既定値そのものから組み立てる
  delays="" total=0 a=1
  while [[ ${a} -lt ${GH_RETRY_DEFAULT_ATTEMPTS} ]]; do
    d="$(gh_retry_delay "${GH_RETRY_DEFAULT_BASE}" "${a}")"
    a=$((a + 1))
    delays="${delays}${d} "
    total=$((total + d))
  done
  echo "DELAYS ${delays}"
  echo "TOTAL ${total}"
) > "${TMP}/t40.out" 2>&1
while IFS= read -r line; do
  case "${line}" in
    "PASS "*) ok "${line#PASS }" ;;
    "FAIL "*) ng "${line#FAIL }" "判定の取り違え" ;;
  esac
done < "${TMP}/t40.out"
assert_eq "既定の間隔は倍々（1, 2, 4, 8 秒）" "$(sed -n 's/^DELAYS //p' "${TMP}/t40.out")" "1 2 4 8 "
assert_eq "既定の待ちの合計は 15 秒" "$(sed -n 's/^TOTAL //p' "${TMP}/t40.out")" "15"

echo "== Test 41: 書き込みの最中に子の SIGCHLD が届いても結論の行と終了コードが崩れない（#2690）=="
# CI の macOS の /bin/bash 3.2 は SIGCHLD を SA_RESTART なしで受ける（4.2 から付く）。待たずに
# 走らせた子（プロセス置換・背景の &）が終わった瞬間にシェルが stdout / stderr への write の中で
# 待っていると、echo が `write error: Interrupted system call` で落ち、set -e でそこから先が走らない
# （割り込まれるのは本体で書いていた一覧の行で、その文字は libc が持っていて終わるときに出る）。CI では読み手の tee と同じパイプを取り合った
# 一瞬だけなので間欠だった（t38red の結論の行・t39merge の 5 が 1）。ここでは腕の stdout / stderr を
# 「いつも満杯」の FIFO（scripts/lib/slowpipe.pl。仕組みと罠はその先頭）にして write を毎回待たせ、
# その一瞬を毎回にする（負荷は生成しない）。修正前の形（`done < <( … )`）は 3.2 で毎回落ちる
# （結果の行は出て、結論の行だけが消えて 1）。
#   TAKO_2690_T41_RUNS=<回数>（既定 3）で腕ごとの回数を、TAKO_2690_SLOWPIPE_WIDE_US=<マイクロ秒> で
#   詰め物を書く前の待ちを足せる（窓を広げても腕が落ちないことを手元で確かめる用）
SLOWPIPE="${REPO_ROOT}/scripts/lib/slowpipe.pl"
run_wait_slow() { (cd "${CASE_DIR}/repo" && record_run perl "${SLOWPIPE}" "${TMP}" bash "${WAIT_SH}" "$@"); }
run_merge_slow() { (cd "${CASE_DIR}/repo" && record_run perl "${SLOWPIPE}" "${TMP}" bash "${MERGE_SH}" "$@"); }
T41_RUNS="${TAKO_2690_T41_RUNS:-3}"
t41=0
while [[ ${t41} -lt ${T41_RUNS} ]]; do
  t41=$((t41 + 1))
  new_case "t41red${t41}"
  checks_json "${CF}|pass|2026-09-24T04:24:00Z" "${MAC}|fail|2026-09-24T04:56:50Z" "${WIN}|pass|2026-09-24T04:49:33Z" \
    > "${TAKO_GH_MOCK_DIR}/checks.1.json"
  out="$(run_wait_slow 1669 --timeout 20 --interval 1)"
  assert_eq "赤は 1（${t41} 回目）" "$?" "1"
  assert_has "赤の結論の行が欠けない（${t41} 回目）" "失敗しているチェックが 1 本ある。merge してはいけない" "${out}"
  assert_has "赤の一覧の行が欠けない（${t41} 回目）" "[pass] ${CF} — 完了" "${out}"
  assert_hasnt "赤で書き込みが割り込まれない（${t41} 回目）" "write error" "${out}"

  new_case "t41green${t41}"
  green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
  out="$(run_wait_slow 1669 --timeout 20 --interval 1)"
  assert_eq "緑は 0（${t41} 回目）" "$?" "0"
  assert_has "緑の結論の行が欠けない（${t41} 回目）" "CI が全部緑で揃った" "${out}"
  assert_hasnt "緑で書き込みが割り込まれない（${t41} 回目）" "write error" "${out}"

  # #2690 の最初の観測（t39merge）と同じ腕: 待ちの子（wait-pr-checks.sh）の結論が化けると 5 が 1 になる
  new_case "t41merge${t41}"
  printf '%s\n' "${VIEW_OK}" > "${TAKO_GH_MOCK_DIR}/view.json"
  green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
  : > "${TAKO_GH_MOCK_DIR}/merge.not-merged"
  echo 1 > "${TAKO_GH_MOCK_DIR}/merge.rc"
  printf 'error connecting to api.github.com\ncheck your internet connection or https://githubstatus.com\n' \
    > "${TAKO_GH_MOCK_DIR}/merge.err"
  out="$(run_merge_slow 1669 --timeout 20 --interval 1)"
  assert_eq "merge が届かなければ 5（${t41} 回目）" "$?" "5"
  assert_has "merge しない理由に到達性を名指しする（${t41} 回目）" "merge しない: gh pr merge が GitHub API に届かなかった" "${out}"
  assert_hasnt "merge で書き込みが割り込まれない（${t41} 回目）" "write error" "${out}"
done
}

tests_42_to_46() {
echo "== Test 42: CI に job が増えた後の main から、それより前に分かれた PR を待つ（#2883）=="
# 再現の形（2026-11-10）: PR #2862 が windows-clippy を足して main に入った後、それより前の main から
# 分かれた PR #2878（CI 7 本とも緑）を、main に追従した共有ツリーから merge-pr.sh したら返らなかった。
# 実 git の origin（bare）に base（main = job を足した後）と PR の head（refs/pull/<PR>/head = 足す前）を
# 置き、手元の木は main に追従させる。head のコミットは別の clone で作る = 手元に無い（origin から取らせる）
GATE="Windows（clippy の指摘 0 件のゲート。#2850）"
GATE_JOB="  windows-clippy:
    name: ${GATE}
    runs-on: windows-latest
    steps:
      - run: cargo clippy"
ADDED="この PR が足した job（#2883）"
ADDED_JOB="  added:
    name: ${ADDED}
    runs-on: ubuntu-latest
    steps:
      - run: echo added"

# 実 git の操作に利用者の hooks・署名の設定を持ち込まない
tgit() { git -c core.hooksPath=/dev/null -c commit.gpgsign=false -c user.email=probe@example.invalid -c user.name=probe "$@"; }

# $1 = PR 番号, $2 = head に足す job（空可）, $3 = base（と手元の木）に足す job（空可）,
# $4 = no-workflows なら head から .github を消す。head の SHA を HEAD_SHA_T に置き、api-pull.json を書く。
# 手元の木・origin・worker は git を十数回起こして作るので、引数と元の workflow が同じなら 1 回だけ作って
# 写す（#3133）。腕が使うのはいつも自分の写しで、origin の置き場は相対パスなので写し先を指す
seed_pr_repos() {
  local made
  made="${TMP}/seeded/$({ printf '%s\n' "$@"; cat "${CASE_DIR}"/repo/.github/workflows/*.yml; } | cksum | tr ' ' '-')"
  if [[ ! -d "${made}" ]]; then
    mkdir -p "${made}"
    cp -R "${CASE_DIR}/repo" "${made}/repo"
    build_pr_repos "${made}" "$@"
  fi
  rm -rf "${CASE_DIR:?}/repo"
  cp -R "${made}/repo" "${made}/origin.git" "${made}/worker" "${CASE_DIR}/"
  HEAD_SHA_T="$(<"${made}/head-sha")"
  printf '{"head":{"sha":"%s"},"base":{"ref":"main"}}\n' "${HEAD_SHA_T}" > "${TAKO_GH_MOCK_DIR}/api-pull.json"
}
# $1 = 置き場（repo はできている）, $2 以降 = seed_pr_repos の引数
build_pr_repos() {
  local repo="$1/repo" origin="$1/origin.git" worker="$1/worker"
  local pr="$2" head_extra="${3:-}" base_extra="${4:-}" mode="${5:-}"
  tgit -C "${repo}" add -A >/dev/null 2>&1
  tgit -C "${repo}" commit -qm "分かれる前の main" >/dev/null 2>&1
  tgit -C "${repo}" branch -M main >/dev/null 2>&1
  tgit init -q --bare "${origin}" >/dev/null 2>&1
  tgit -C "${repo}" remote add origin ../origin.git
  tgit -C "${repo}" push -q origin main >/dev/null 2>&1
  tgit clone -q -b main "${origin}" "${worker}" >/dev/null 2>&1
  echo "PR の変更" > "${worker}/change.txt"
  if [[ -n "${head_extra}" ]]; then printf '%s\n' "${head_extra}" >> "${worker}/.github/workflows/ci.yml"; fi
  if [[ "${mode}" == "no-workflows" ]]; then rm -rf "${worker:?}/.github"; fi
  tgit -C "${worker}" add -A >/dev/null 2>&1
  tgit -C "${worker}" commit -qm "PR の head" >/dev/null 2>&1
  tgit -C "${worker}" push -q origin "HEAD:refs/pull/${pr}/head" >/dev/null 2>&1
  tgit -C "${worker}" remote set-url origin ../origin.git
  git -C "${worker}" rev-parse HEAD > "$1/head-sha"
  # head が分かれた後に base が job を足して進み、手元の木（共有ツリー）もそれに追従する
  if [[ -n "${base_extra}" ]]; then
    printf '%s\n' "${base_extra}" >> "${repo}/.github/workflows/ci.yml"
    tgit -C "${repo}" commit -qam "base に job を足す" >/dev/null 2>&1
    tgit -C "${repo}" push -q origin main >/dev/null 2>&1
  fi
}
view_json() { # $1 = PR 番号
  printf '{"number":%s,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
 "headRefName":"docs/2869-x","baseRefName":"main","title":"[ドキュメント] テスト用","url":"https://example.invalid/pr/%s"}\n' "$1" "$1"
}
expect_count() { grep -c '^  期待: ' <<<"$1"; }

new_case t42legacy
seed_pr_repos 2878 "" "${GATE_JOB}"
assert_eq "前提: head のコミットは手元の木に無い" "$(git -C "${CASE_DIR}/repo" cat-file -e "${HEAD_SHA_T}^{commit}" 2>/dev/null && echo yes || echo no)" "no"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(TAKO_2883_LEGACY=1 run_wait 2878 --timeout 3 --interval 1)"
assert_eq "修正前（手元の木から導く）は走らない job を待ち、上限でタイムアウト 2" "$?" "2"
assert_has "修正前は手元の木にだけある job を期待に入れる" "期待: ${GATE}" "${out}"
assert_has "修正前は上限に達する" "上限 3 秒に達した" "${out}"
assert_has "修正前は未登録のまま終わる" "未登録: ${GATE}" "${out}"

new_case t42
seed_pr_repos 2878 "" "${GATE_JOB}"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2878 --timeout 20 --interval 1)"
assert_eq "既定: head の集合は緑でも、base にだけある job が走っていなければ 6" "$?" "6"
assert_has "期待名の出どころは PR の head" "期待名の出どころ: PR の head（${HEAD_SHA_T:0:7}）の workflow / 比べた base: main（origin の" "${out}"
assert_hasnt "この PR では走らない job を期待に入れない" "期待: ${GATE}" "${out}"
assert_eq "期待は head の 3 本" "$(expect_count "${out}")" "3"
assert_has "最初に base との差を名指す" "注意: base にあって head に無い job（head が古い）: ${GATE}" "${out}"
assert_has "既定の動きを最初に言う" "この PR の CI で走っていなければ緑にしない" "${out}"
assert_has "結論で走っていない job を名指す" "緑にしない: base の main にある job がこの PR の CI で走っていない（head ${HEAD_SHA_T:0:7} が古い。#2883）: ${GATE}" "${out}"
assert_has "取り込んで回し直す案内" "git fetch origin && git merge origin/main && git push" "${out}"
assert_has "head の集合で判定する打ち直し方" "TAKO_WAIT_PR_CHECKS_SET=head bash scripts/wait-pr-checks.sh 2878" "${out}"
assert_hasnt "緑で揃ったとは言わない" "CI が全部緑で揃った" "${out}"
assert_hasnt "上限まで待たない" "上限 20 秒に達した" "${out}"
assert_eq "確定の 2 回だけ見て終わる" "$(calls_of 'pr checks')" "2"
assert_hasnt "head を読めた = 手元の木に落ちない" "手元の木の workflow から導く" "${out}"
assert_eq "head のコミットを origin から取った" "$(git -C "${CASE_DIR}/repo" cat-file -e "${HEAD_SHA_T}^{commit}" 2>/dev/null && echo yes || echo no)" "yes"

new_case t42head
seed_pr_repos 2878 "" "${GATE_JOB}"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(TAKO_WAIT_PR_CHECKS_SET=head run_wait 2878 --timeout 20 --interval 1)"
assert_eq "TAKO_WAIT_PR_CHECKS_SET=head なら head の集合で緑 0" "$?" "0"
assert_has "head の集合で緑と言う" "CI が全部緑で揃った（期待 3 本 / 報告 3 本）" "${out}"
assert_has "選んだ動きを最初に言う" "TAKO_WAIT_PR_CHECKS_SET=head なので、この PR の CI で走っていなくても head の集合で判定する" "${out}"
assert_has "緑でも走っていない job は注記で残す" "注記: base にあって head に無い次の job はこの PR の CI で走っていない（TAKO_WAIT_PR_CHECKS_SET=head = head の集合で判定した。#2883）: ${GATE}" "${out}"

new_case t42tree
seed_pr_repos 2878 "" "${GATE_JOB}"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
# PR の head を握った作業ツリー（worker の clone）から待つ = 手元の木と head が同じ
out="$(cd "${CASE_DIR}/worker" && record_run bash "${WAIT_SH}" 2878 --timeout 20 --interval 1)"
assert_eq "head の作業ツリーから待っても答えは同じ 6（実行した木に依らない）" "$?" "6"
assert_has "head の作業ツリーからでも同じ job を名指す" "緑にしない: base の main にある job がこの PR の CI で走っていない" "${out}"
out="$(cd "${CASE_DIR}/worker" && TAKO_2883_LEGACY=1 record_run bash "${WAIT_SH}" 2878 --timeout 20 --interval 1)"
assert_eq "修正前は head の作業ツリーからだと 0（木で答えが変わっていた）" "$?" "0"

new_case t42merge
seed_pr_repos 2878 "" "${GATE_JOB}"
view_json 2878 > "${TAKO_GH_MOCK_DIR}/view.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_merge 2878 --timeout 20 --interval 1)"
assert_eq "merge-pr.sh も既定で 6 を返す" "$?" "6"
assert_eq "merge を呼ばない" "$(calls_of 'pr merge')" "0"
assert_has "merge しない理由を名指す" "merge しない: base にある job がこの PR の CI で走っていない（wait-pr-checks.sh の終了コード 6。head が古い）" "${out}"
assert_has "打ち直しは merge-pr.sh の形で案内する" "TAKO_WAIT_PR_CHECKS_SET=head bash scripts/merge-pr.sh 2878" "${out}"
assert_hasnt "wait-pr-checks.sh の打ち直しを案内しない" "TAKO_WAIT_PR_CHECKS_SET=head bash scripts/wait-pr-checks.sh" "${out}"
assert_hasnt "CI が揃っていないとは言わない" "CI が揃っていない" "${out}"

new_case t42mergehead
seed_pr_repos 2878 "" "${GATE_JOB}"
view_json 2878 > "${TAKO_GH_MOCK_DIR}/view.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(TAKO_WAIT_PR_CHECKS_SET=head run_merge 2878 --timeout 20 --interval 1)"
assert_eq "head の集合を選べば merge する" "$?" "0"
assert_eq "squash で merge した" "$(cat "${TAKO_GH_MOCK_DIR}/merged" 2>/dev/null)" "pr merge 2878 --squash --delete-branch"

new_case t42ran
seed_pr_repos 2878 "" "${GATE_JOB}"
# run が base の追加の後に作られた（merge コミットに job が入っていた）= この PR でも走った
checks_json "${CF}|pass|2026-11-10T04:24:00Z" "${MAC}|pass|2026-11-10T04:56:50Z" "${WIN}|pass|2026-11-10T04:49:33Z" \
  "${GATE}|pass|2026-11-10T04:50:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2878 --timeout 20 --interval 1)"
assert_eq "base にだけある job でも、この PR で走って緑なら 0" "$?" "0"
assert_has "報告されたぶんも数える" "CI が全部緑で揃った（期待 3 本 / 報告 4 本）" "${out}"
assert_hasnt "走った job は名指さない" "緑にしない: base の" "${out}"
assert_hasnt "走った job は注記しない" "注記: base にあって head に無い" "${out}"

new_case t42ranred
seed_pr_repos 2878 "" "${GATE_JOB}"
checks_json "${CF}|pass|2026-11-10T04:24:00Z" "${MAC}|pass|2026-11-10T04:56:50Z" "${WIN}|pass|2026-11-10T04:49:33Z" \
  "${GATE}|fail|2026-11-10T04:50:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2878 --timeout 20 --interval 1)"
assert_eq "走った base の job が赤なら 1" "$?" "1"
assert_has "赤の本数を出す" "失敗しているチェックが 1 本ある" "${out}"

new_case t42ranpending
seed_pr_repos 2878 "" "${GATE_JOB}"
checks_json "${CF}|pass|2026-11-10T04:24:00Z" "${MAC}|pass|2026-11-10T04:56:50Z" "${WIN}|pass|2026-11-10T04:49:33Z" \
  "${GATE}|pending|" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2878 --timeout 2 --interval 1)"
assert_eq "走っている base の job が実行中なら待つ（タイムアウト 2）" "$?" "2"
assert_has "実行中の本数を出す" "実行中: 1 本" "${out}"

new_case t42red
seed_pr_repos 2878 "" "${GATE_JOB}"
checks_json "${CF}|pass|2026-11-10T04:24:00Z" "${MAC}|fail|2026-11-10T04:56:50Z" "${WIN}|pass|2026-11-10T04:49:33Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2878 --timeout 20 --interval 1)"
assert_eq "head の集合に赤があれば、差があっても赤の 1" "$?" "1"
assert_has "赤に差を添える" "あわせて base にあって head に無い job がこの PR の CI で走っていない（#2883）: ${GATE}" "${out}"

new_case t42skip
seed_pr_repos 2878 "" "${GATE_JOB}"
# docs だけの PR（#2084）: Rust のジョブは skip。skip は従来どおり成功扱いで、差の扱いは変えない
checks_json "${CF}|pass|2026-11-10T04:24:00Z" "${MAC}|skipping|2026-11-10T04:25:00Z" "${WIN}|skipping|2026-11-10T04:25:00Z" \
  > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2878 --timeout 20 --interval 1)"
assert_eq "docs だけの古い head でも、既定は 6（skip で済むかは名指して選ばせる）" "$?" "6"
assert_has "skip の本数と選び方を添える" "この PR は 2 本が skip = docs だけの変更（#2084）" "${out}"
out="$(TAKO_WAIT_PR_CHECKS_SET=head run_wait 2878 --timeout 20 --interval 1)"
assert_eq "head の集合を選べば skip は従来どおり緑 0" "$?" "0"
assert_has "skip の行は従来どおり" "うち 2 本は skip（成功扱い" "${out}"

echo "== Test 43: 手元の木・head・base の workflow が同じなら答えは #2883 の前と変わらない =="
# 時刻・経過・確認回数・期待名の出どころの行を除けば、修正前と同じ出力
norm43() { grep -v -e '期待名の出どころ' -e '^\[' -e '^結果（' -e '^タイムアウト（' <<<"$1"; }
for t43 in green:0 red:1 pending:2; do
  arm="${t43%%:*}"
  new_case "t43${arm}"
  seed_pr_repos 2900 "" ""
  case "${arm}" in
    green) green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json" ;;
    red) checks_json "${CF}|pass|2026-11-10T04:24:00Z" "${MAC}|pass|2026-11-10T04:56:50Z" "${WIN}|fail|2026-11-10T04:49:33Z" \
      > "${TAKO_GH_MOCK_DIR}/checks.1.json" ;;
    pending) checks_json "${CF}|pass|2026-11-10T04:24:00Z" "${MAC}|pending|" "${WIN}|pass|2026-11-10T04:49:33Z" \
      > "${TAKO_GH_MOCK_DIR}/checks.1.json" ;;
  esac
  new_out="$(run_wait 2900 --timeout 2 --interval 1)"
  new_rc=$?
  old_out="$(TAKO_2883_LEGACY=1 run_wait 2900 --timeout 2 --interval 1)"
  old_rc=$?
  assert_eq "${arm}: 終了コードは ${t43#*:}" "${new_rc}" "${t43#*:}"
  assert_eq "${arm}: 終了コードが修正前と同じ" "${new_rc}" "${old_rc}"
  assert_eq "${arm}: 期待・結論の行が修正前と同じ" "$(norm43 "${new_out}")" "$(norm43 "${old_out}")"
  assert_has "${arm}: head から導いた" "期待名の出どころ: PR の head（${HEAD_SHA_T:0:7}）の workflow" "${new_out}"
  assert_hasnt "${arm}: 差が無ければ注意を出さない" "注意: base にあって" "${new_out}"
  assert_hasnt "${arm}: head を読めた = 警告を出さない" "警告: PR の head" "${new_out}"
done

echo "== Test 44: head にだけある job（この PR が足した）は期待に入れて待つ（#2883）=="
new_case t44
seed_pr_repos 2901 "${ADDED_JOB}" ""
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2901 --timeout 2 --interval 1)"
assert_eq "足した job が未登録のあいだは緑にしない（タイムアウト 2）" "$?" "2"
assert_has "足した job を名指す" "head にだけある job（この PR が足した。待つ）: ${ADDED}" "${out}"
assert_has "足した job を期待に入れる" "期待: ${ADDED}" "${out}"
assert_has "未登録として残る" "未登録: ${ADDED}" "${out}"
out="$(TAKO_2883_LEGACY=1 run_wait 2901 --timeout 2 --interval 1)"
assert_eq "修正前は足した job を待たずに緑 0（早すぎる）" "$?" "0"
new_case t44done
seed_pr_repos 2901 "${ADDED_JOB}" ""
checks_json "${CF}|pass|2026-11-10T04:24:00Z" "${MAC}|pass|2026-11-10T04:56:50Z" "${WIN}|pass|2026-11-10T04:49:33Z" \
  "${ADDED}|pass|2026-11-10T04:30:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2901 --timeout 20 --interval 1)"
assert_eq "足した job も緑で揃えば 0" "$?" "0"
assert_has "期待は 4 本" "CI が全部緑で揃った（期待 4 本 / 報告 4 本）" "${out}"

new_case t44rename
# job の改名: head は新しい名前・base は古い名前 = 古い名前は base にだけある（既定は 6 で選ばせる）
seed_pr_repos 2902 "${ADDED_JOB}" "${GATE_JOB}"
checks_json "${CF}|pass|2026-11-10T04:24:00Z" "${MAC}|pass|2026-11-10T04:56:50Z" "${WIN}|pass|2026-11-10T04:49:33Z" \
  "${ADDED}|pass|2026-11-10T04:30:00Z" > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2902 --timeout 20 --interval 1)"
assert_eq "両側に差があれば既定は 6" "$?" "6"
assert_has "改名かもしれないことを添える" "（head にだけある job: ${ADDED}。名前を変えた job なら head の集合で構わない）" "${out}"

echo "== Test 45: head を読めないときだけ手元の木に落ち、そのことを 1 行で知らせる（#2883）=="
new_case t45api
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2903 --timeout 20 --interval 1)"
assert_eq "gh で PR を引けなくても従来どおりの判定（緑 0）" "$?" "0"
assert_has "手元の木に落ちたことを 1 行で知らせる（gh で引けない）" "警告: PR の head の workflow を読めないので、期待名を手元の木の workflow から導く（gh api で PR を引けない（終了コード 1: mock: api の応答が無い" "${out}"
assert_eq "知らせるのは 1 行" "$(grep -c '手元の木の workflow から導く' <<<"${out}")" "1"

new_case t45unreach
printf '%s\n' "${GH_DNS_ERR}" > "${TAKO_GH_MOCK_DIR}/api-pull.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(TAKO_GH_RETRY_ATTEMPTS=2 run_wait 2903 --timeout 20 --interval 1)"
assert_eq "PR を引く口だけ届かなくても、checks が届けば従来どおり 0" "$?" "0"
assert_has "届かなかったことを理由に添える" "GitHub API に届かない（gh api repos/{owner}/{repo}/pulls/2903 を 2 回試して全部が接続エラー" "${out}"

new_case t45fetch
seed_pr_repos 2904 "" "${GATE_JOB}"
printf '{"head":{"sha":"%s"},"base":{"ref":"main"}}\n' "0123456789abcdef0123456789abcdef01234567" > "${TAKO_GH_MOCK_DIR}/api-pull.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2904 --timeout 2 --interval 1)"
assert_eq "head を origin から取れなければ手元の木で待つ（修正前と同じタイムアウト 2）" "$?" "2"
assert_has "取れないことを知らせる" "（head 0123456 を origin から取れない。#2883 の前と同じ導出" "${out}"
assert_has "手元の木の job を期待に入れる" "期待: ${GATE}" "${out}"

new_case t45noorigin
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
printf '{"head":{"sha":"%s"},"base":{"ref":"main"}}\n' "0123456789abcdef0123456789abcdef01234567" > "${TAKO_GH_MOCK_DIR}/api-pull.json"
out="$(run_wait 2905 --timeout 20 --interval 1)"
assert_eq "origin が無くても従来どおり 0" "$?" "0"
assert_has "origin が無いことも取れないとして知らせる" "（head 0123456 を origin から取れない" "${out}"

new_case t45nowf
seed_pr_repos 2906 "" "${GATE_JOB}" no-workflows
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2906 --timeout 2 --interval 1)"
assert_eq "head に workflow が無ければ手元の木で待つ（タイムアウト 2）" "$?" "2"
assert_has "workflow が無いことを知らせる" "（head ${HEAD_SHA_T:0:7} に .github/workflows の yml が無い。" "${out}"

new_case t45base
seed_pr_repos 2907 "" "${GATE_JOB}"
printf '{"head":{"sha":"%s"},"base":{"ref":"no-such-base"}}\n' "${HEAD_SHA_T}" > "${TAKO_GH_MOCK_DIR}/api-pull.json"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(run_wait 2907 --timeout 20 --interval 1)"
assert_eq "base を読めなければ手元の木を base の代わりにして比べる（差があれば 6）" "$?" "6"
assert_has "base の代わりにしたことを言う" "比べた base: 手元の木（origin/no-such-base を読めないので base の代わりにした）" "${out}"

echo "== Test 46: 選び方の env と上書きの扱い（#2883）=="
new_case t46
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(TAKO_WAIT_PR_CHECKS_SET=base run_wait 2908 --timeout 20 --interval 1)"
assert_eq "TAKO_WAIT_PR_CHECKS_SET の知らない値は 3" "$?" "3"
assert_has "受け付ける値を言う" "TAKO_WAIT_PR_CHECKS_SET は auto か head: base" "${out}"

new_case t46expect
seed_pr_repos 2909 "" "${GATE_JOB}"
green_checks > "${TAKO_GH_MOCK_DIR}/checks.1.json"
out="$(TAKO_WAIT_PR_CHECKS_EXPECT="${CF},${MAC},${WIN}" run_wait 2909 --timeout 20 --interval 1)"
assert_eq "TAKO_WAIT_PR_CHECKS_EXPECT は従来どおり書いた名前だけで判定する" "$?" "0"
assert_eq "上書きでは PR を引かない" "$(calls_of 'pulls/')" "0"
assert_has "出どころを言う" "期待名の出どころ: TAKO_WAIT_PR_CHECKS_EXPECT" "${out}"
}

# ---------------------------------------------------------------- 3 組を並べて走らせる（#3133）
# 同時に走るのは 3 本まで（1 本は短い子プロセスを順に起こすだけ。CI の macOS の runner は 3 コア）。
# 腕の置き場・偽 gh の応答・時計は腕ごとの dir、件数は組ごとのシェルにあり、組の間で共有しない。
# 出力は組ごとに溜め、節の番号の順に、書かれた端から出す（固まっても、どの節まで進んだかがログに残る）
LANES="tests_1_to_29 tests_30_to_41 tests_42_to_46"
LANE_PIDS=""
for lane in ${LANES}; do
  : > "${TMP}/${lane}.out"
  (
    "${lane}"
    echo "${PASS} ${FAIL}" > "${TMP}/${lane}.count"
  ) >> "${TMP}/${lane}.out" 2>&1 &
  LANE_PIDS="${LANE_PIDS} $!"
done
# shellcheck disable=SC2086 # pid の並びを語に分ける
set -- ${LANE_PIDS}
for lane in ${LANES}; do
  # 書くのは cat に任せる（組が終わった SIGCHLD が、親のシェルの書き込みに重ならない = #2690）。
  # 同じ fd を渡すので、次の cat は前の続きから読む
  exec 3< "${TMP}/${lane}.out"
  while kill -0 "$1" 2>/dev/null; do
    cat <&3
    "${TAKO_MOCK_REAL_SLEEP}" 0.2
  done
  cat <&3
  exec 3<&-
  shift
  if [[ -f "${TMP}/${lane}.count" ]]; then
    read -r lane_pass lane_fail < "${TMP}/${lane}.count"
    PASS=$((PASS + lane_pass))
    FAIL=$((FAIL + lane_fail))
  else
    ng "${lane} が最後の節まで走る" "途中で止まった。上の出力の最後の節を見る"
  fi
done

echo
echo "=== 結果: PASS=${PASS} FAIL=${FAIL} ==="
[[ ${FAIL} -eq 0 ]] || exit 1
