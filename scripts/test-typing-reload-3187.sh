#!/usr/bin/env bash
# test-typing-reload-3187.sh — 打ち続けても自分の自動保存の読み直しで字が消えないかの実経路（#3187）
#
# 隔離した data / tmux で**実 tako-app** を立て、約 3,000 行のファイルを開いて CLI の打鍵の口
# （`tako edit type`。GUI の文字入力と同じ `TextBuffer::type_char`）から 1 文字ずつ打ち続ける。
# 自動保存・ライブリロード・OS の変更通知は既定のまま（本物）。外からは誰もファイルを書かない。
#
#   ① 直した後: 1 打鍵ごとの応答で、カーソルが打った分だけ進み、`conflict` が 1 度も載らない。
#      最後にディスクの中身が打った字とバイト単位で一致する
#   ② A/B: `TAKO_3187_LEGACY=1`（直す前）の GUI へ同じ手順を流し、巻き戻り・競合が起きた回数を並べる。
#      起きるかは保存と通知の前後しだいなので、0 回でも落とさず「この長さでは起きなかった」と出す
#      （起きる順番そのものは tako-core の単体が注入で固定している）
#
# **本番の tako / 設定には一切触らない**（data / HOME は mktemp 配下、tmux は専用ソケット、
# 落とすのは自分で起こした pid だけ）。窓は常設の仮想ディスプレイ（tako-vd）へ出る（#1141）。
#
# 使い方: bash scripts/test-typing-reload-3187.sh [1 腕あたりの秒数。既定 60]
#   ARMS="fixed legacy"（既定）/ LINES_3187=3000（ファイルの行数）/ KEYS_PER_SEC=5
#
# **CI には載せない**（実 GUI + 仮想ディスプレイが要る）。
# 終了コード: 0 = ① が通った / 1 = 落ちた / 4 = 仮想ディスプレイを用意できず未実測
set -uo pipefail

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DURATION="${1:-60}"
case "$DURATION" in
  ''|*[!0-9]*|0) echo "秒数は 1 以上の整数で渡す: ${DURATION}" >&2; exit 1 ;;
esac
ARMS="${ARMS:-fixed legacy}"
FILE_LINES="${LINES_3187:-3000}"
KEYS_PER_SEC="${KEYS_PER_SEC:-5}"

TMP="$(mktemp -d /tmp/tako-3187-XXXXXX)"
TMUX_SOCKET="tako-3187-$$"
cleanup() {
  stop_isolated_gui "${ISOLATED_GUI_PID:-}"
  tmux -L "$TMUX_SOCKET" kill-server >/dev/null 2>&1 || true
  rm -rf "${TMP:?}"
}
trap cleanup EXIT

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
isolated_gui_bins || exit 1

export HOME="$TMP/home"
mkdir -p "$HOME"
export TAKO_ISOLATED=1
export TAKO_TMUX_SOCKET="$TMUX_SOCKET"

# 1 腕ぶんの打鍵。応答を 1 打鍵ずつ見て、巻き戻りと競合を数える
cat > "$TMP/typing.py" <<'PY'
import json, os, subprocess, sys, time

tako, path, pane, duration, rate = sys.argv[1:4] + [float(v) for v in sys.argv[4:6]]
KEYS = "abcdefghijklmnopqrstuvwxyz0123456789"
LINE = int(os.environ["TYPING_LINE"])  # 0 始まり（CLI の行は 1 始まり）

def edit(*args):
    out = subprocess.run([tako, "edit", *args, "--pane", pane], capture_output=True, text=True)
    try:
        return json.loads(out.stdout)
    except ValueError:
        sys.exit(f"応答を読めない: tako edit {args[0]}: {out.stdout[:200]} {out.stderr[:200]}")

def disk_line():
    with open(path, encoding="utf-8") as f:
        return f.read().split("\n")[LINE]

typed, col, events, first, keys = "", 3, [], None, 0
begin = time.monotonic()
while time.monotonic() - begin < duration:
    due = begin + keys / rate
    time.sleep(max(0.0, due - time.monotonic()))
    key = KEYS[keys % len(KEYS)]
    reply = edit("type", key)
    keys += 1
    typed += key
    col += 1
    cursor = reply["document"]["cursor"]
    conflict = reply.get("conflict")
    if cursor["column"] == col and not conflict:
        continue
    at = time.monotonic() - begin
    first = round(at, 1) if first is None else first
    events.append(f"{at:.1f}s {'競合' if conflict else '巻き戻り'} 桁 {col} → {cursor['column']}")
    # 続きを数えられるよう、ディスクの姿へ揃えてから続きを打つ（消えた字は打ち直さない =
    # この腕の `saved` は「揃え直した後の本文がディスクに在る」だけを言う）
    edit("reload")
    typed = disk_line()[3:]
    col = 3 + len(typed)
    edit("cursor", f"{LINE + 1}:{col}")

# 自動保存と通知が済むまで待つ（状態で待つ。30 秒は壊れているときの打ち切り）
limit = time.monotonic() + 30
while time.monotonic() < limit:
    if not edit("status")["dirty"] and disk_line() == "// " + typed:
        break
    time.sleep(0.2)
status = edit("status")
saved = disk_line() == "// " + typed
print(json.dumps({
    "keys": keys, "events": len(events), "first": first, "saved": saved,
    "dirty": status["dirty"], "conflict": status.get("conflict"), "detail": events[:10],
}, ensure_ascii=False))
PY

field() { python3 -c 'import json, sys; print(json.dumps(json.loads(sys.argv[1])[sys.argv[2]], ensure_ascii=False))' "$1" "$2"; }

FAIL=0
SUMMARY=""
for arm in $ARMS; do
  legacy=0
  [ "$arm" = legacy ] && legacy=1
  # 腕ごとに置き場を分ける（同じ data dir を使い回すと 2 回目が前のレイアウトを拾う）
  export TAKO_DATA_DIR="$TMP/$arm/data" TAKO_DISCOVERY_DIR="$TMP/$arm/disc"
  export TAKO_ORCHESTRATOR_DIR="$TMP/$arm/orch" TAKO_SESSIONS_FILE="$TMP/$arm/sessions.yaml"
  export TAKO_PANE_LOG_DIR="$TMP/$arm/panelogs" TAKO_WORKERS_FILE="$TMP/$arm/workers.yaml"
  mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR"

  # 打つ行（`// ` だけの行）を真ん中に置いた、色分けの重さが実物に近い Rust のファイル
  FILE="$TMP/$arm/typing.rs"
  export TYPING_LINE=$((FILE_LINES / 2))
  python3 - "$FILE" "$FILE_LINES" "$TYPING_LINE" <<'PY'
import sys
path, lines, at = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
rows = [f'pub fn item_{i}(value: &str) -> Option<usize> {{ value.find("k{i}").map(|n| n + {i}) }}' for i in range(lines)]
rows[at] = "// "
with open(path, "w", encoding="utf-8") as f:
    f.write("\n".join(rows) + "\n")
PY

  echo "== ${arm}: ${FILE_LINES} 行のファイルへ ${DURATION} 秒打ち続ける（毎秒 ${KEYS_PER_SEC} 打）=="
  launch_isolated_gui "$TMP/$arm/app.log" "TAKO_3187_LEGACY=$legacy" || exit $?
  wait_isolated_gui "$TMP/$arm/app.log" || exit 1
  ROOT_PANE="$("$TAKO_BIN" list | python3 -c 'import json, sys; print(json.load(sys.stdin)["tabs"][0]["panes"][0]["id"])')"
  PANE="$("$TAKO_BIN" open "$FILE" --pane "$ROOT_PANE" --new-tab | python3 -c 'import json, sys; print(json.load(sys.stdin)["pane"])')"
  "$TAKO_BIN" edit start --pane "$PANE" >/dev/null || exit 1
  "$TAKO_BIN" edit cursor "$((TYPING_LINE + 1)):3" --pane "$PANE" >/dev/null || exit 1
  RESULT="$(python3 "$TMP/typing.py" "$TAKO_BIN" "$FILE" "$PANE" "$DURATION" "$KEYS_PER_SEC")" || { echo "$RESULT"; exit 1; }
  echo "  $RESULT"
  EVENTS="$(field "$RESULT" events)"
  SUMMARY="${SUMMARY}  ${arm}: 打鍵 $(field "$RESULT" keys)・起きた回数 ${EVENTS}・最初 $(field "$RESULT" first) 秒・最後の本文とディスクが一致 $(field "$RESULT" saved)
"
  if [ "$arm" = fixed ] && { [ "$EVENTS" != 0 ] || [ "$(field "$RESULT" saved)" != true ]; }; then
    echo "  [NG] 打った字が消えたか、競合が出た"
    FAIL=1
  fi
  if [ "$arm" = legacy ] && [ "$EVENTS" = 0 ]; then
    echo "  （直す前の腕でも、この長さでは起きなかった）"
  fi
  stop_isolated_gui "$ISOLATED_GUI_PID"
done

echo
echo "== 結果 =="
printf '%s' "$SUMMARY"
exit "$FAIL"
