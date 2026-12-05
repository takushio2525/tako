# before-arm.sh — 「修正前」の腕に入れてある本体（既定は /Applications/tako.app）を使う検証の、版の門（#2999）
#
# 修正が配布物に入った時点から、入れてある本体は「修正前」の対照にならない。旧の腕が新と同じ答えを返し、
# 正しい修正でも FAIL が出る（#2997 / #2999）。製品に A/B の env（`TAKO_<N>_LEGACY=1`）がある検証は
# そちらへ寄せる（この木のビルドで旧の腕を起こす = 入れた本体の版に左右されない。例は
# test-worker-mcp-scope-2412.sh）。env が無い検証だけ、旧の腕の頭でこの門を通し、修正を含む版なら
# 未実測で止める（FAIL にも黙った PASS にもしない。理由は BEFORE_ARM_REASON に 1 行で置く）。
#
#   before_arm_version <tako CLI>
#     → 版（X.Y.Z）を 1 行。読めなければ何も出さない
#   before_arm_gate <tako CLI> <修正が最初に入ったリリースの版> <Issue 番号>
#     0 = 対照になる（版が修正より前）/ 1 = 対照にならない・本体が無い・版を読めない。
#     どちらも BEFORE_ARM_VERSION（読めた版。読めなければ空）と BEFORE_ARM_REASON（日本語 1 行）を置く
#
# 版は CLI（`tako --version`）で読む。GUI 本体（tako-app）は `--version` を解釈せず、そのまま GUI が立つ
# （本番の data dir でセカンダリの GUI が立った = 2026-12-05）ので叩かない。GUI と CLI は同じ置き場
# （同じ版）から渡す前提。版は Cargo.toml の版なので、修正の後・次のリリースの前の木のビルドは
# 修正前と区別できない（渡すのは修正前のリリースから入れた本体か、修正より前の commit のビルド）。
# 版の比べ方は nightly-reserve.sh の nightly_version_gt（版の比較の 1 実装）を使う。
# macOS の bash 3.2 で通す（#1499 / #1518）。

# shellcheck source=nightly-reserve.sh
. "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/nightly-reserve.sh"

before_arm_version() {
  local out=""
  [ -x "${1:-}" ] || return 0
  # 版の表示は clap がその場で返す（GUI へも data dir へも行かない）。本番の制御プレーンの env は渡さない
  out="$(env -u TAKO_SOCKET -u TAKO_TOKEN -u TAKO_PANE_ID "$1" --version 2>/dev/null)" || out=""
  printf '%s\n' "$out" | sed -n '1s/^tako \([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\).*/\1/p'
}

before_arm_gate() {
  local cli="${1:-}" fixed="${2:-}" issue="${3:-}"
  BEFORE_ARM_VERSION=""
  BEFORE_ARM_REASON=""
  if ! nightly_version_is_stable "$fixed"; then
    BEFORE_ARM_REASON="修正の入った版の書き方の誤り（X.Y.Z ではない: '${fixed}'）"
    return 1
  fi
  if [ ! -x "$cli" ]; then
    BEFORE_ARM_REASON="修正前の本体が無い（${cli}）"
    return 1
  fi
  BEFORE_ARM_VERSION="$(before_arm_version "$cli")"
  if [ -z "$BEFORE_ARM_VERSION" ]; then
    BEFORE_ARM_REASON="修正前の本体の版を読めない（${cli} --version）= 対照になるか分からない"
    return 1
  fi
  if nightly_version_gt "$fixed" "$BEFORE_ARM_VERSION"; then
    BEFORE_ARM_REASON="本体 ${BEFORE_ARM_VERSION} は #${issue} の入った ${fixed} より前 = 修正前の対照になる"
    return 0
  fi
  BEFORE_ARM_REASON="対照にならない: 本体 ${BEFORE_ARM_VERSION}（${cli}）は #${issue} の入った ${fixed} 以降 = 修正を含む"
  return 1
}
