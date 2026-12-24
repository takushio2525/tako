#!/usr/bin/env bash
# test-bom-edit-3190.sh — BOM 付きのファイルをどう編集しても BOM が先頭に 1 つだけ残るかの実経路（#3190）
#
# 隔離した data / tmux で**実 tako-app** を立て、CLI の編集の口（GUI の打鍵と同じ `TextBuffer`）と
# 本物の自動保存・ライブリロードを通して、**保存されたファイルのバイト列**と `python3` で判定する。
#
#   ① `.py` / `.json` の先頭で打つ（保存は自動保存）→ `python3` で動く・読める
#   ② 先頭の Delete・全選択して打ち直し・全部消す・undo / redo
#   ③ 全文の差し替え（`tako edit apply`）を BOM 付き・無しの本文で
#   ④ 1 行目の桁: `tako edit search` のヒット・`replace-range`・開いたままの横断置換と取り消し
#   ⑤ 外で BOM だけが付いた / 消えたファイルへの追従と、その後の保存
#   ⑥ 同じファイルを 2 つのペインで編集・BOM の無いファイル
#
# 既定は 2 つの腕（fixed = 直した後 / legacy = `TAKO_3190_LEGACY=1` = 直す前）。legacy では ① が
# 落ちるはずで、落ちなければこの検査に検出力が無いので失敗にする。
#
# **本番の tako / 設定には一切触らない**（data / HOME は mktemp 配下、tmux は専用ソケット、
# 落とすのは自分で起こした pid だけ）。窓は常設の仮想ディスプレイ（tako-vd）へ出る（#1141）。
#
# 使い方: bash scripts/test-bom-edit-3190.sh
#   ARMS="fixed legacy"（既定）
#
# **CI には載せない**（実 GUI + 仮想ディスプレイが要る）。
# 終了コード: 0 = 全部通った / 1 = どれか落ちた / 4 = 仮想ディスプレイを用意できず未実測
set -uo pipefail

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ARMS="${ARMS:-fixed legacy}"

TMP="$(mktemp -d /tmp/tako-3190-XXXXXX)"
TMUX_SOCKET="tako-3190-$$"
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

cat > "$TMP/drive.py" <<'PY'
import json, os, subprocess, sys, time

tako, work, arm = sys.argv[1:4]
BOM = b"\xef\xbb\xbf"
results = []

def run(*args):
    out = subprocess.run([tako, *args], capture_output=True, text=True)
    try:
        return json.loads(out.stdout)
    except ValueError:
        sys.exit(f"応答を読めない: tako {' '.join(args)}: {out.stdout[:200]} {out.stderr[:300]}")

ROOT = str(run("list")["tabs"][0]["panes"][0]["id"])

def check(group, name, actual, expected):
    ok = actual == expected
    results.append((group, ok))
    print(f"  [{'OK' if ok else 'NG'}] {group} {name}")
    if not ok:
        print(f"        実際 {actual!r}\n        期待 {expected!r}")

class File:
    """1 つのファイルを開いて編集を始めたペイン"""
    def __init__(self, name, content, autosave=False):
        self.path = os.path.join(work, name)
        if content is not None:
            self.write(content)
        self.pane = str(run("open", self.path, "--pane", ROOT, "--new-tab")["pane"])
        self.edit("start")
        self.edit("autosave", "true" if autosave else "false")
    def edit(self, *args):
        return run("edit", *args, "--pane", self.pane)
    def write(self, content):
        with open(self.path, "wb") as f:
            f.write(content)
    def disk(self):
        with open(self.path, "rb") as f:
            return f.read()
    def saved(self):
        self.edit("save")
        return self.disk()
    def wait(self, what, done):
        # 状態で待つ。30 秒は壊れているときの打ち切り
        limit = time.monotonic() + 30
        while time.monotonic() < limit:
            status = self.edit("status")
            if done(status):
                return status
            time.sleep(0.1)
        return f"{what} が 30 秒で起きなかった"

def python(path, *code):
    out = subprocess.run([sys.executable, *code, path], capture_output=True, text=True)
    return out.stdout.strip() if out.returncode == 0 else out.stderr.strip().splitlines()[-1]

READ_JSON = ("-c", "import json, sys; print(json.load(open(sys.argv[1], encoding='utf-8-sig')))")

# ① 先頭で打つ（保存は自動保存に任せる = 利用者の手順）
py = File("typed.py", BOM + b"print(a)\n", autosave=True)
py.edit("cursor", "1:0")
py.edit("type", "a=1;")
py.wait("自動保存", lambda s: not s["dirty"])
check("①", ".py の先頭で打って自動保存", py.disk(), BOM + b"a=1;print(a)\n")
check("①", ".py を python3 で動かす", python(py.path), "1")
js = File("typed.json", BOM + b'{"a": 1}\r\n', autosave=True)
js.edit("cursor", "1:0")
js.edit("type", " ")
js.wait("自動保存", lambda s: not s["dirty"])
check("①", ".json の先頭で打って自動保存", js.disk(), BOM + b' {"a": 1}\r\n')
check("①", ".json を python3 で読む", python(js.path, *READ_JSON), "{'a': 1}")

# ② 消す・打ち直す・戻す
f = File("delete.txt", BOM + b"abc\r\nx\r\n")
f.edit("cursor", "1:0")
f.edit("delete", "char-forward")
check("②", "先頭の Delete", f.saved(), BOM + b"bc\r\nx\r\n")
f.edit("undo")
check("②", "undo", f.saved(), BOM + b"abc\r\nx\r\n")
f.edit("move", "right")
f.edit("delete", "char-backward")
check("②", "→ の後の Backspace", f.saved(), BOM + b"bc\r\nx\r\n")
f.edit("cursor", "1:0", "--select-to", "3:0")
f.edit("type", "new")
check("②", "全部選んで打ち直す", f.saved(), BOM + b"new")
f.edit("cursor", "1:0", "--select-to", "1:3")
f.edit("delete", "char-backward")
check("②", "全部消す", f.saved(), BOM)
f.edit("undo")
check("②", "全部消した後の undo", f.saved(), BOM + b"new")
f.edit("redo")
check("②", "redo", f.saved(), BOM)

# ③ 全文の差し替え
f = File("apply.txt", BOM + b"old\n")
for text in ["one\n", "\ufefftwo\n"]:
    f.edit("apply", text)
    check("③", f"apply {text!r}", f.saved(), BOM + text.lstrip("\ufeff").encode())

# ④ 1 行目の桁
os.makedirs(os.path.join(work, "tree"))
f = File("tree/first.txt", BOM + b"needle needle x\r\n")
f.edit("cursor", "1:0")
f.edit("search", "x")
check("④", "検索のヒットの桁", f.edit("status")["document"]["cursor"]["column"], 14)
f.edit("replace-range", "1:0", "1:6", "NEEDLE")
check("④", "replace-range", f.saved(), BOM + b"NEEDLE needle x\r\n")
f.edit("undo")
f.saved()
search = ("search", "needle", "--path", os.path.dirname(f.path))
out = run(*search, "--replace", "pin", "--yes", "--json")
check("④", "開いたままの横断置換", [row["status"] for row in out["files"]], ["replaced"])
check("④", "横断置換の後の保存", f.saved(), BOM + b"pin pin x\r\n")
f.edit("undo")
check("④", "undo 1 回で戻る", f.saved(), BOM + b"needle needle x\r\n")

# ⑤ 外で BOM だけが変わる（監視の読み直しが追従する）
for name, before, after in [
    ("gained.txt", b"a\n", BOM + b"a\n"),
    ("lost.txt", BOM + b"a\n", b"a\n"),
]:
    f = File(name, before)
    f.write(after)
    # 本文は同じなので画面では見分けられない。差分が消える = 基準が今の中身へ進んだ、を待つ
    f.wait("追従", lambda s: f.edit("diff")["diff"]["state"] == "unchanged" and not s.get("conflict"))
    f.edit("cursor", "1:0")
    f.edit("type", "x")
    check("⑤", f"{name}: 追従した後に打って保存", f.saved(), after.replace(b"a", b"xa"))

# ⑥ 2 つのペイン・BOM の無いファイル
a = File("two.txt", BOM + b"base\n", autosave=True)
b = File("two.txt", None, autosave=True)
for turn in range(3):
    for me, other in [(a, b), (b, a)]:
        me.edit("cursor", "1:0")
        me.edit("type", "x")
        me.wait("自動保存", lambda s: not s["dirty"])
        size = me.edit("status")["document"]["bytes"]
        other.wait("追従", lambda s: s["document"]["bytes"] == size)
check("⑥", "2 つのペインで交互に打つ", a.disk(), BOM + b"xxxxxxbase\n")
f = File("plain.txt", b"abc\n")
f.edit("cursor", "1:0")
f.edit("type", "x")
check("⑥", "BOM の無いファイルには付かない", f.saved(), b"xabc\n")

bad = [group for group, ok in results if not ok]
print(f"  {arm}: OK={len(results) - len(bad)} NG={len(bad)}")
if arm == "legacy":
    if "①" not in bad:
        sys.exit("  直す前の腕で ① が落ちない = この検査に検出力が無い")
elif bad:
    sys.exit(1)
PY

FAIL=0
for arm in $ARMS; do
  legacy=0
  [ "$arm" = legacy ] && legacy=1
  # 腕ごとに置き場を分ける（同じ data dir を使い回すと 2 回目が前のレイアウトを拾う）
  export TAKO_DATA_DIR="$TMP/$arm/data" TAKO_DISCOVERY_DIR="$TMP/$arm/disc"
  export TAKO_ORCHESTRATOR_DIR="$TMP/$arm/orch" TAKO_SESSIONS_FILE="$TMP/$arm/sessions.yaml"
  export TAKO_PANE_LOG_DIR="$TMP/$arm/panelogs" TAKO_WORKERS_FILE="$TMP/$arm/workers.yaml"
  mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TMP/$arm/work"

  echo "== ${arm} =="
  launch_isolated_gui "$TMP/$arm/app.log" "TAKO_3190_LEGACY=$legacy" || exit $?
  wait_isolated_gui "$TMP/$arm/app.log" || exit 1
  python3 "$TMP/drive.py" "$TAKO_BIN" "$TMP/$arm/work" "$arm" || FAIL=1
  stop_isolated_gui "$ISOLATED_GUI_PID"
done
exit "$FAIL"
