#!/usr/bin/env python3
"""夜間の検査・見張りが「人がやること」（tako todo）へ 1 件だけ載せる共通の 1 実装（#2023 / #3154）。

使う側は 2 つ: footprint の見張り（scripts/nightly-footprint-watch.sh）と、tako mod の検査
（scripts/lib/nightly_mod_todo.py）。載せるかどうか・題名・本文は使う側が決め、ここは
「題名の頭（prefix）が同じ未完了の 1 件があれば書き換え、無ければ足す」だけを行う。
標準ライブラリだけ・python 3.9 で動く（macOS 同梱の python3）。

  which   使う tako のパスを出す（/Applications の tako.app → PATH。無ければ空）
  put     1 件を載せる。結果を `result=` / `id=` / `error=` の行で出し、載せられなければ終了コード 1

一覧を読めない（GUI が居ない等）ときは足さない。読めないまま足すと、残っている 1 件と重なるため。
tako は 1 回ごとに上限（既定 20 秒。env TAKO_NIGHTLY_TODO_TIMEOUT）で打ち切る = 夜間リリースを待たせない。
"""
import argparse
import json
import os
import shutil
import signal
import subprocess
import sys

APP_TAKO = "/Applications/tako.app/Contents/MacOS/tako"


class TodoError(Exception):
    """載せられなかった理由（人が読む 1 行）"""


def resolve_tako(explicit=""):
    if explicit:
        return explicit
    if os.access(APP_TAKO, os.X_OK):
        return APP_TAKO
    return shutil.which("tako") or ""


def time_limit():
    try:
        return max(1, int(os.environ.get("TAKO_NIGHTLY_TODO_TIMEOUT", "")))
    except ValueError:
        return 20


def run_todo(tako, args):
    """`tako todo <args>` の標準出力。失敗・打ち切りは TodoError（理由は最初の 1 行）"""
    limit = time_limit()
    try:
        # 打ち切るときに子まで止められるよう、自分のプロセスグループで走らせる
        p = subprocess.Popen([tako, "todo"] + args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, start_new_session=True)
    except OSError as e:
        raise TodoError("tako を起動できない（%s）" % e.strerror)
    try:
        out, err = p.communicate(timeout=limit)
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        p.communicate()
        raise TodoError("tako todo %s が %d 秒で返らない" % (args[0], limit))
    out, err = (b.decode("utf-8", "replace") for b in (out, err))
    if p.returncode != 0:
        lines = [x.strip() for x in (err + "\n" + out).splitlines() if x.strip()]
        raise TodoError(lines[0] if lines else "tako todo %s が終了コード %d" % (args[0], p.returncode))
    return out


def find_open(data, prefix, prefer=""):
    """`tako todo list --json` の中身から、題名の頭が prefix の未完了の 1 件の id（prefer を優先。無ければ空）"""
    tasks = data.get("tasks") if isinstance(data, dict) else None
    ids = [t.get("id", "") for t in tasks or [] if isinstance(t, dict) and t.get("status") == "open"
           and str(t.get("title", "")).startswith(prefix)]
    return prefer if prefer and prefer in ids else (ids[0] if ids else "")


def put(tako, prefix, title, body, prefer="", kind="other", project="tako", attach="", only_open=False):
    """1 件を載せて (結果, id) を返す。結果は updated（未完了の 1 件を書き換えた）/ added（足した）/
    closed（only_open で、未完了の 1 件が無い = 人が閉じた。何もしていない）"""
    tako = resolve_tako(tako)
    if not tako:
        raise TodoError("tako が見つからないので tako todo へ載せられない")
    if not prefix:
        # 空の頭は全部の題名に当たり、無関係の 1 件を書き換えてしまう
        raise TodoError("題名の頭が空なので tako todo へ載せられない")
    extra = ["--attach", attach] if attach else []
    try:
        try:
            data = json.loads(run_todo(tako, ["list", "--json"]))
        except ValueError:
            raise TodoError("tako todo list の答えを読めない")
        tid = find_open(data, prefix, prefer)
        if not tid:
            if only_open:
                return "closed", ""
            out = run_todo(tako, ["add", title, "--body", body, "--kind", kind, "--project", project]
                           + extra + ["--json"])
    except TodoError as e:
        raise TodoError("tako todo へ載せられない（GUI が居ない等）: %s" % e)
    if tid:
        try:
            run_todo(tako, ["update", tid, "--title", title, "--body", body] + extra + ["--json"])
        except TodoError as e:
            raise TodoError("%s を書き換えられない: %s" % (tid, e))
        return "updated", tid
    try:
        return "added", str(json.loads(out).get("id") or "")
    except (ValueError, AttributeError):
        return "added", ""


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    sub.add_parser("which")
    a = sub.add_parser("put")
    a.add_argument("--tako", default="")
    a.add_argument("--prefix", required=True)
    a.add_argument("--prefer", default="")
    a.add_argument("--title", required=True)
    a.add_argument("--body-file", required=True)
    a.add_argument("--kind", default="other")
    a.add_argument("--project", default="tako")
    a.add_argument("--attach", default="")
    a = p.parse_args()
    if a.cmd == "which":
        print(resolve_tako())
        return 0
    with open(a.body_file, encoding="utf-8") as f:
        body = f.read().rstrip("\n")
    try:
        result, tid = put(a.tako, a.prefix, a.title, body, a.prefer, a.kind, a.project, a.attach)
    except TodoError as e:
        print("result=failed\nid=\nerror=%s" % e)
        return 1
    print("result=%s\nid=%s\nerror=" % (result, tid))
    return 0


if __name__ == "__main__":
    sys.exit(main())
