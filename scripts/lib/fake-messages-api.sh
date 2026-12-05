# shellcheck shell=bash
# fake-messages-api.sh — 偽の Messages API（scripts/lib/fake-messages-api.mjs）でカードの判定を使う
# 検証スクリプトの共通の口（#2986）。source して使う。
#
# 偽 API の「Show this card: {JSON}」は、claude の MCP ツールの遅延読み込み（tool search。claude 2.1 系の既定）を
# 偽 API の側で吸収する: tools に無く遅延読み込みの一覧にだけ在るなら、先に ToolSearch を呼んで載せてから呼ぶ。
# claude の版が変わってその形を読めなくなった要求は、FAKE_LOG の card_route を shape_unknown にして
# CARD-SHAPE-UNKNOWN と答える。画面の上では「呼べない」（CARD-DONE が出ない）と見分けがつかないので、
# カードの判定を使うスクリプトは判定の節で必ず fake_api_card_shape_ok を通す
# （黙って「呼べない」に倒すと、修正前の腕の「呼べない」が偽の緑になる）。
# 番犬: crates/tako-control/tests/issue2986_fake_api_tool_search_watchdog.rs
#
# 使い方:
#   . "$REPO_ROOT/scripts/lib/fake-messages-api.sh"
#   FAKE_LOG="$TMP/fake.log" node "$REPO_ROOT/scripts/lib/fake-messages-api.mjs" 0 >"$TMP/fake.out" 2>&1 &
#   …（カードの判定）…
#   if msg="$(fake_api_card_shape_ok "$TMP/fake.log")"; then pass "$msg"; else fail "$msg"; fi

# fake_api_card_routes <FAKE_LOG> — カードの要求の経路の内訳を「経路=件数」の空白区切りで 1 行に出す
#   direct      … tools に最初から在った（`ENABLE_TOOL_SEARCH=false` の claude ほか）
#   search      … 遅延読み込みの一覧にだけ在った = 先に ToolSearch を呼んだ
#   tool_search … ToolSearch の後に tools へ載った = 呼んだ
#   unavailable … どこにも無い = 呼べない
#   shape_unknown … 偽 API が claude の形を読めなかった
fake_api_card_routes() {
  local log="${1:-}" route n out=""
  for route in direct search tool_search unavailable shape_unknown; do
    n=0
    if [ -n "$log" ] && [ -f "$log" ]; then
      n="$(grep -c "\"card_route\":\"${route}\"" "$log" || true)"
    fi
    out="${out:+$out }${route}=${n:-0}"
  done
  printf '%s\n' "$out"
}

# fake_api_card_shape_ok <FAKE_LOG> — 偽 API がカードの要求をすべて読めたか（読めたら 0・読めなければ理由を 1 行出して 1）
fake_api_card_shape_ok() {
  local log="${1:-}" n
  if [ -z "$log" ] || [ ! -f "$log" ]; then
    echo "偽 API の記録（FAKE_LOG）が無い: ${log:-<未指定>}"
    return 1
  fi
  n="$(grep -c '"card_route":"shape_unknown"' "$log" || true)"
  if [ "${n:-0}" != 0 ]; then
    echo "偽 API が claude の MCP ツールの読み込みの形を読めなかった要求が ${n} 件（#2986。今の claude の形は bash scripts/test-fake-api-tool-search-2986.sh で確かめる）: $(fake_api_card_routes "$log")"
    return 1
  fi
  echo "偽 API はカードの要求の形をすべて読めた: $(fake_api_card_routes "$log")"
  return 0
}
