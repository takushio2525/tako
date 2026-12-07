#!/usr/bin/env bash
# tako:run: bash scripts/test-fake-api-tool-search-2986.sh
# test-fake-api-tool-search-2986.sh — #2986: 偽の Messages API（scripts/lib/fake-messages-api.mjs）の
# 「Show this card」が、今の claude の MCP ツールの読み込みの形を読めるかを、実物の claude で数秒で確かめる。
#
# 背景: claude 2.1 系は既定で MCP のツールを遅延読み込み（tool search）にし、要求の tools に載せない
# （載るのは ToolSearch と DeferredToolPlaceholder だけ。名前は発話の本文の一覧にだけ出る）。偽 API は
# 一覧にだけ在るときは先に ToolSearch を呼んで載せてから呼ぶ。claude の版が上がってこの形が変わると、
# カードを判定に使う実経路スクリプト（test-account-mcp-2912 / test-worker-mcp-scope-2412 /
# test-mod-command-cards-1963 / test-mod-card-click-2159 ほか）の結論が信用できなくなるので、
# **claude を上げたらまずこれを回す**（GUI も tako も要らない）。
#
# 腕（どれも `claude -p`・同じ偽 API・tako のツールを名乗る偽 MCP 1 本）:
#   default     … 既定（遅延読み込み）+ 偽 MCP あり → search → tool_search で呼べる（CARD-DONE）
#   eager       … `ENABLE_TOOL_SEARCH=false` + 偽 MCP あり → direct で呼べる
#   none        … 既定 + MCP なし → unavailable = 呼べない（修正前の腕に当たる形）
#   none-eager  … `ENABLE_TOOL_SEARCH=false` + MCP なし → unavailable
# どの腕でも偽 API の card_route に shape_unknown が出ない（= fake_api_card_shape_ok が 0）ことも見る。
#
# 砂場: 一時の HOME と CLAUDE_CONFIG_DIR（未ログイン・ダミーの API キー）、`env -i` で起こす
# （本物の ~/.claude*・本物の API・本物のアカウントに触らない）。MCP は `--strict-mcp-config` で偽 MCP だけ。
# **CI には登録しない**（実物の claude が要る）。CI 側の担保は番犬 issue2986_fake_api_tool_search_watchdog
# （同じ形の要求を偽 API へ直に送って経路を確かめる）。
#
# 使い方: bash scripts/test-fake-api-tool-search-2986.sh
#         ARMS="default none" KEEP=1 bash scripts/test-fake-api-tool-search-2986.sh
# 終了コード: 0 = PASS / 1 = FAIL / 4 = 未実測（claude / node / jq が無い）
set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=lib/fake-messages-api.sh
. "$REPO_ROOT/scripts/lib/fake-messages-api.sh"
ARMS="${ARMS:-default eager none none-eager}"

PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
bad() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check() { if [ "$1" = "1" ]; then pass "$2"; else bad "$2"; fi; }

for bin in claude node jq; do
  command -v "$bin" >/dev/null 2>&1 || { echo "未実測: ${bin} が無い"; exit 4; }
done
CLAUDE_PATH="$(command -v claude)"
NODE="$(command -v node)"
CLAUDE_VERSION="$(env -i PATH="$(dirname "$CLAUDE_PATH"):/usr/bin:/bin" DISABLE_AUTOUPDATER=1 "$CLAUDE_PATH" --version 2>/dev/null | head -1)"
echo "claude: ${CLAUDE_VERSION:-<版を読めない>}"

TMP="$(mktemp -d /tmp/t2986-XXXXXX)"
TMP="$(cd "$TMP" && pwd -P)"
FAKE_PID=""
cleanup() {
  if [ -n "$FAKE_PID" ]; then
    kill "$FAKE_PID" 2>/dev/null
    wait "$FAKE_PID" 2>/dev/null
  fi
  if [ -n "${KEEP:-}" ]; then
    echo "置き場を残した: $TMP"
  else
    case "$TMP" in /tmp/t2986-* | /private/tmp/t2986-*) rm -rf "${TMP:?}" ;; esac
  fi
}
trap cleanup EXIT

# tako のツールを名乗る偽 MCP（stdio。tools/call を受けたら MCP_LOG へ「call <名前>」を書く）
cat >"$TMP/fake-mcp.mjs" <<'JS'
import fs from 'node:fs'
let buf = ''
process.stdin.on('data', d => {
  buf += d
  let i
  while ((i = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, i); buf = buf.slice(i + 1)
    let msg; try { msg = JSON.parse(line) } catch { continue }
    if (msg.id === undefined) continue
    let result = {}
    if (msg.method === 'initialize') result = { protocolVersion: msg.params?.protocolVersion ?? '2024-11-05', capabilities: { tools: {} }, serverInfo: { name: 'tako', version: '0.0.1' } }
    else if (msg.method === 'tools/list') result = { tools: [
      { name: 'tako_show_command', description: 'Show a command card', inputSchema: { type: 'object', properties: { commands: { type: 'array', items: { type: 'string' } }, label: { type: 'string' } } } },
      { name: 'tako_list_panes', description: 'List panes', inputSchema: { type: 'object', properties: {} } } ] }
    else if (msg.method === 'tools/call') {
      if (process.env.MCP_LOG) fs.appendFileSync(process.env.MCP_LOG, `call ${msg.params?.name}\n`)
      result = { content: [{ type: 'text', text: 'shown' }] }
    }
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result }) + '\n')
  }
})
JS

FAKE_LOG="$TMP/fake.log"
: >"$FAKE_LOG"
FAKE_LOG="$FAKE_LOG" "$NODE" "$REPO_ROOT/scripts/lib/fake-messages-api.mjs" 0 >"$TMP/fake.out" 2>&1 &
FAKE_PID=$!
API_PORT=""
for _ in $(seq 1 50); do
  API_PORT="$(sed -n 's/^FAKE_API_PORT=//p' "$TMP/fake.out" 2>/dev/null)"
  [ -n "$API_PORT" ] && break
  sleep 0.1
done
[ -n "$API_PORT" ] || { echo "偽 API が立たない: $(head -c 300 "$TMP/fake.out")"; exit 1; }
API_KEY="sk-ant-api03-fake2986fake2986fake2986fake2986fake2986fake2986AAAA"

# 1 腕: claude -p で 1 回カードを頼み、出力・偽 MCP の呼び出し・偽 API の経路を ARM_* に残す
run_arm() {
  local arm="$1" d mcp_json tool_search_env=""
  d="$TMP/$arm"
  mkdir -p "$d/home" "$d/ccd" "$d/work"
  jq -n --arg key "$(printf '%s' "$API_KEY" | tail -c 20)" --arg w "$d/work" '{
      hasCompletedOnboarding: true, theme: "dark",
      customApiKeyResponses: { approved: [$key], rejected: [] },
      projects: { ($w): { hasTrustDialogAccepted: true, hasCompletedProjectOnboarding: true } } }' >"$d/ccd/.claude.json"
  mcp_json='{"mcpServers":{}}'
  case "$arm" in default | eager)
    mcp_json="$(jq -n --arg node "$NODE" --arg f "$TMP/fake-mcp.mjs" '{mcpServers: {tako: {type: "stdio", command: $node, args: [$f]}}}')" ;;
  esac
  printf '%s\n' "$mcp_json" >"$d/mcp.json"
  case "$arm" in eager | none-eager) tool_search_env="ENABLE_TOOL_SEARCH=false" ;; esac
  : >"$d/mcp.log"
  local before
  before="$(wc -l <"$FAKE_LOG" | tr -d ' ')"
  (cd "$d/work" && env -i HOME="$d/home" CLAUDE_CONFIG_DIR="$d/ccd" TERM=xterm-256color \
    PATH="$(dirname "$CLAUDE_PATH"):$(dirname "$NODE"):/usr/bin:/bin" \
    ANTHROPIC_BASE_URL="http://127.0.0.1:$API_PORT" ANTHROPIC_API_KEY="$API_KEY" \
    DISABLE_AUTOUPDATER=1 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 MCP_LOG="$d/mcp.log" \
    ${tool_search_env:+"$tool_search_env"} \
    "$CLAUDE_PATH" -p --model haiku --mcp-config "$d/mcp.json" --strict-mcp-config \
    --allowedTools mcp__tako__tako_show_command \
    >"$d/out.txt" 2>&1 <<<"Show this card: {\"commands\":[\"echo 2986\"],\"label\":\"t2986-${arm}\"}")
  ARM_RC=$?
  ARM_OUT="$(tr '\n' ' ' <"$d/out.txt" | cut -c1-160)"
  ARM_CALLED="$(grep -c '^call tako_show_command$' "$d/mcp.log" || true)"
  tail -n "+$((before + 1))" "$FAKE_LOG" >"$d/fake.log"
  ARM_ROUTES="$(fake_api_card_routes "$d/fake.log")"
  echo
  echo "=== 腕: ${arm}${tool_search_env:+（${tool_search_env}）} ==="
  echo "  claude の終了コード ${ARM_RC}・出力: ${ARM_OUT}"
  echo "  偽 MCP が受けた tako_show_command: ${ARM_CALLED} 回・偽 API の経路: ${ARM_ROUTES}"
}

route_n() { printf '%s\n' "$ARM_ROUTES" | tr ' ' '\n' | sed -n "s/^$1=//p"; }

for arm in $ARMS; do
  run_arm "$arm"
  case "$arm" in
    default)
      check "$([ "$(route_n search)" = 1 ] && [ "$(route_n tool_search)" = 1 ] && echo 1 || echo 0)" \
        "既定（遅延読み込み）: 一覧にだけ在るツールを ToolSearch で載せてから呼んだ（search=1・tool_search=1）"
      check "$([ "$ARM_CALLED" = 1 ] && [[ "$ARM_OUT" == *CARD-DONE* ]] && echo 1 || echo 0)" \
        "既定（遅延読み込み）: 偽 MCP の tako_show_command が呼ばれ CARD-DONE（呼べる）"
      ;;
    eager)
      check "$([ "$(route_n direct)" = 1 ] && [ "$(route_n search)" = 0 ] && echo 1 || echo 0)" \
        "ENABLE_TOOL_SEARCH=false: tools に最初から在り ToolSearch を挟まずに呼んだ（direct=1）"
      check "$([ "$ARM_CALLED" = 1 ] && [[ "$ARM_OUT" == *CARD-DONE* ]] && echo 1 || echo 0)" \
        "ENABLE_TOOL_SEARCH=false: CARD-DONE（呼べる）"
      ;;
    none | none-eager)
      check "$([ "$(route_n unavailable)" = 1 ] && [ "$ARM_CALLED" = 0 ] && [[ "$ARM_OUT" != *CARD-DONE* ]] && echo 1 || echo 0)" \
        "${arm}: MCP が無ければ呼ばない（unavailable=1・CARD-DONE なし = 呼べない）"
      ;;
    *)
      bad "知らない腕: ${arm}"
      ;;
  esac
  if msg="$(fake_api_card_shape_ok "$TMP/$arm/fake.log")"; then pass "${arm}: $msg"; else bad "${arm}: $msg"; fi
done

echo
echo "claude: ${CLAUDE_VERSION:-<版を読めない>}"
echo "PASS=${PASS} FAIL=${FAIL}"
[ "$FAIL" = 0 ]
