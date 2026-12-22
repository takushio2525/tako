#!/usr/bin/env python3
"""夜間の tako mod の検査（#1892）の結果を tako todo（人がやること）の 1 件へ反映する（#3154）。

`scripts/nightly-release.sh` の run_mod_check が、検査（scripts/check-claude-mod.sh）の出力を
標準入力へ渡して呼ぶ。39 晩続けて不合格だったのに朝 5 時の OS の通知しか無く、誰も気づけなかった。

  - 不合格の初日に 1 件足し、続く晩は同じ 1 件を書き換える（最初に落ちた日・晩数・Claude Code の版・
    落ちた項目）。載せる処理は footprint の見張りと共通（nightly_todo.py）
  - 載せられなかった晩も、最初に落ちた日と晩数は数える。次の晩に正しい晩数で載る
  - 人が閉じた後も落ち続けているとき: **閉じてから 7 晩目**に新しい 1 件を載せ直す。閉じた後に
    **それまで落ちていなかった項目**が落ちたら、その晩に載せ直す。閉じる = 知った、なので翌朝に
    また積むことはしない。それでも閉じたまま忘れると 39 晩と同じことが起きるので、週に 1 回は知らせる
  - 合格に戻ったら、残っている 1 件を「合格に戻った」へ書き換えて状態を消す（閉じるのは人）。
    書き換えられなかった晩は状態に passed=1 を残し、次の合格の晩にもう一度書き換える

状態（--state。落ち続けている間だけある）は `キー=値` の行と、`item=<最初に落ちた日>\t<項目>` の行。
項目はこの一続きの不合格で 1 度でも落ちたものを全部持つ（落ちたり通ったりする項目を毎回
「新しく落ちた」と数えない）。無い・空・壊れているときは数え直す（未完了の 1 件は題名の頭で見つける）。

標準出力は夜間のログへ流す行。`notice=` の行だけは通知の文へ足す（nightly-release.sh が読む）。
終了コード: 0 = 反映した・することが無い / 1 = tako todo へ載せられなかった
"""
import argparse
import datetime
import os
import re
import sys

sys.dont_write_bytecode = True  # scripts/lib に __pycache__ を作らない
import nightly_todo  # noqa: E402

# 題名の頭。**同じ不合格を重ねて積まない**ための目印でもある（nightly_todo.py がこれで探す）
PREFIX = "[tako mod の検査]"
MOD = "tako mod（tako が Claude Code に入れる拡張）"
# 人が閉じてから、同じ項目が落ち続けているときに載せ直すまでの晩数
REPOST_NIGHTS = 7


def is_date(s):
    try:
        return bool(re.match(r"\d{4}-\d{2}-\d{2}\Z", s, re.ASCII)) and bool(datetime.date.fromisoformat(s))
    except ValueError:
        return False


def count(s):
    return int(s) if re.match(r"\d{1,6}\Z", s or "", re.ASCII) else 0


def md(date):
    """2026-12-03 → 12/3"""
    return "%d/%d" % (int(date[5:7]), int(date[8:10]))


def parse_kv(text):
    kv = {}
    for line in text.splitlines():
        k, sep, v = line.partition("=")
        if sep and not line.startswith("#"):
            kv[k] = v
    return kv


def read_text(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read()
    except OSError:
        return ""


class State:
    def __init__(self, since, nights, exact):
        self.since = since          # 最初に落ちた日
        self.exact = exact          # False = それより前から落ちていたかもしれない（途中から数え始めた）
        self.nights = nights        # 続けて落ちた晩数（同じ日の 2 回目は数えない）
        self.last = since           # 最後に数えた日
        self.todo = ""              # 載せた 1 件の id（まだ載せていなければ空）
        self.closed_nights = 0      # 人が閉じてからの晩数
        self.pending = False        # 新しい項目が落ちたのに載せられていない
        self.passed = False         # 合格に戻ったのに、載せてある 1 件を書き換えられていない
        self.items = {}             # 項目 → 最初に落ちた日

    @classmethod
    def load(cls, path):
        text = read_text(path)
        kv = parse_kv(text)
        since, last, nights = kv.get("since", ""), kv.get("last", ""), count(kv.get("nights"))
        if not (is_date(since) and is_date(last) and nights):
            return None
        st = cls(since, nights, kv.get("exact") != "0")
        st.last = last
        st.todo = kv.get("todo", "")
        st.closed_nights = count(kv.get("closed_nights"))
        st.pending = kv.get("pending") == "1"
        st.passed = kv.get("passed") == "1"
        for line in text.splitlines():
            date, sep, name = line[len("item="):].partition("\t") if line.startswith("item=") else ("", "", "")
            if sep and name and is_date(date):
                st.items[name] = date
        return st

    def save(self, path):
        lines = ["# tako mod の夜間の検査が落ち続けている間だけある状態（scripts/lib/nightly_mod_todo.py。#3154）。手で書き換えない",
                 "since=" + self.since, "exact=%d" % self.exact, "nights=%d" % self.nights, "last=" + self.last,
                 "todo=" + self.todo, "closed_nights=%d" % self.closed_nights, "pending=%d" % self.pending,
                 "passed=%d" % self.passed]
        lines += ["item=%s\t%s" % (d, name) for name, d in self.items.items()]
        tmp = "%s.tmp.%d" % (path, os.getpid())
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(tmp, "w", encoding="utf-8", errors="replace") as f:
                f.write("\n".join(lines) + "\n")
            os.replace(tmp, path)
        except OSError as e:
            if os.path.exists(tmp):
                os.remove(tmp)
            print("WARN: 続けて落ちた晩数の記録を書けない（%s）。次の晩は数え直す" % e.strerror)


class Check:
    """検査の出力から読んだ今夜の結果"""

    def __init__(self, out, rc):
        def last(pattern):
            found = re.findall(pattern, out, re.M)
            return found[-1].strip() if found else ""
        self.version = last(r"^tako mod の検査: claude ([0-9.]+)（")
        self.source = last(r"^tako mod の検査: .*mod = (.+)$")
        self.summary = last(r"^結果: (.+)$")
        self.stopped = not self.summary
        self.items = list(dict.fromkeys(re.findall(r"^落ちた項目: (.+)$", out, re.M)))
        if not self.items:
            self.items = ["検査が途中で止まった（終了コード %d）" % rc if self.stopped else "検査（落ちた項目を読めない）"]

    def cause(self):
        """検査の見立て（check-claude-mod.sh の cause_hint）を、人が読む文にする"""
        for key, text in (
            ("Claude Code の更新で壊れた", "最後に合格した後で Claude Code が新しくなっているので、その更新が原因かもしれません。"),
            ("mod の変更で壊れた", "Claude Code は最後に合格したときと同じ版なので、tako mod の変更が原因かもしれません。"),
            ("更新と mod の変更が重なった", "最後に合格した後で Claude Code と tako mod の両方が変わっていて、どちらが原因かは分かりません。"),
            ("検査環境の揺れ", "Claude Code も tako mod も最後に合格したときから変わっていないので、検査の側の問題かもしれません。"),
        ):
            if key in self.summary:
                return text
        return ""


def streak(st):
    """「12/23 から 2 晩続けて」（1 晩目は「12/23 に」）"""
    if st.nights == 1:
        return "%s に" % md(st.since)
    if st.exact:
        return "%s から %d 晩続けて" % (md(st.since), st.nights)
    return "%s 以前から %d 晩以上続けて" % (md(st.since), st.nights)


def fail_title(st, chk):
    version = "（Claude Code %s）" % chk.version if chk.version else ""
    if chk.stopped:
        what = ("%s の検査が途中で止まりました" % md(st.last) if st.nights == 1
                else "%s合格していません（今回は検査が途中で止まりました）" % streak(st))
    else:
        what = streak(st) + ("不合格になりました" if st.nights == 1 else "不合格です")
    return "%s %s%s" % (PREFIX, what, version)


def fail_lead(st, chk):
    if st.nights > 1:
        lead = "%s、%sが夜間の自動検査に合格していません。" % (streak(st), MOD)
        if chk.stopped:
            lead += "%s の検査は途中で止まり、結果を出せませんでした。" % md(st.last)
    elif chk.stopped:
        lead = "%s の夜間の自動検査が途中で止まり、%sの結果を出せませんでした。" % (md(st.last), MOD)
    else:
        lead = "%s の夜間の自動検査で、%sが不合格になりました。" % (md(st.last), MOD)
    return lead + chk.cause()


def fail_body(st, chk, record, why):
    """人が朝に一度読んで、起きていることとすることが分かる文を先に、記録を後に置く"""
    lines = [why, ""] if why else []
    lines += [
        fail_lead(st, chk),
        "",
        "Claude Code の画面に出る tako の帯やボタンが、出なかったり崩れたりするおそれがあります。"
        "ターミナルとしての tako は今までどおり使えます。この検査に落ちても夜間のリリースは止まりません。",
        "",
        "**してほしいこと**",
        "",
        "1. tako の master に「tako mod の夜間の検査が落ちているので直して」と頼む",
        "2. 直って検査に合格すると、このタスクの題名が「合格に戻りました」に変わるので、それを見て閉じる",
        "",
        "**直す人向けの記録**",
        "",
        "- 最初に落ちた日: %s%s" % (st.since, "" if st.exact else "（それより前から落ちていた可能性あり）"),
        "- 最後に検査した日: %s（%d 晩目）" % (st.last, st.nights),
        "- 検査に使った Claude Code: %s" % (chk.version or "不明"),
    ]
    if record.get("last_pass_at"):
        lines.append("- 最後に合格した日: %s（Claude Code %s）" % (
            record["last_pass_at"][:10], record.get("last_pass_claude_version") or "不明"))
    if chk.source:
        lines.append("- 検査した tako mod: %s" % chk.source)
    lines += ["- 手元で同じ検査をする: `bash scripts/check-claude-mod.sh --ref origin/main`",
              "", "落ちた項目（%d 件）:" % len(chk.items), ""]
    for name in chk.items:
        # 途中から落ち始めた項目にだけ、いつからかを添える
        since = st.items.get(name, st.since)
        lines.append("- `%s`%s" % (name.replace("`", "'"), "（%s から）" % md(since) if since != st.since else ""))
    return "\n".join(lines)


def pass_text(st, chk, today):
    was = "%s不合格だった" % streak(st) if st else "不合格だった"
    title = "%s %s の検査で合格に戻りました。閉じてください" % (PREFIX, md(today))
    body = ("%s %sが、%s の自動検査に合格しました%s。\n\n"
            "することはもうありません。このタスクを閉じてください。また落ちたら改めて知らせます。" % (
                was, MOD, md(today), "（Claude Code %s）" % chk.version if chk.version else ""))
    return title, body


def on_pass(a, chk):
    if not os.path.lexists(a.state):
        return 0  # 合格が続いている晩は tako を呼ばない
    st = State.load(a.state)
    if st is None or st.todo:
        title, body = pass_text(st, chk, a.date)
        try:
            result, tid = nightly_todo.put(a.tako, PREFIX, title, body, st.todo if st else "", only_open=True)
            if result == "updated":
                print("合格に戻ったので tako todo の %s を書き換えた（閉じるのは人）: %s" % (tid, title))
        except nightly_todo.TodoError as e:
            print("WARN: 合格に戻ったが、載せてある 1 件を書き換えられない: %s。次の晩にもう一度書き換える" % e)
            if st:
                st.passed = True
                st.save(a.state)
            return 0
    try:
        os.remove(a.state)
        print("合格に戻ったので、続けて落ちた晩数の記録を消した")
    except OSError as e:
        print("WARN: 続けて落ちた晩数の記録を消せない（%s）" % e.strerror)
    return 0


def on_fail(a, chk):
    prev = parse_kv(a.prev_record)
    st = State.load(a.state)
    passed = st is not None and st.passed
    if passed:
        st = None  # 間に合格を挟んだので、新しい不合格として 1 晩目から数える
    if st is None:
        if os.path.lexists(a.state) and not passed:
            print("WARN: 続けて落ちた晩数の記録を読めないので数え直す")
        # 前の晩の検査の記録も不合格なら、数え始める前から落ちていた（この仕組みが入る前・記録の紛失）
        before = prev.get("checked_at", "")[:10]
        if prev.get("result") == "fail" and is_date(before) and before < a.date:
            st = State(before, 1, False)
        else:
            st = State(a.date, 1, True)
            st.items = dict.fromkeys(chk.items, a.date)
    advanced = st.last != a.date
    if advanced:
        st.nights += 1
        st.last = a.date
    fresh = [i for i in chk.items if i not in st.items]
    if fresh and not st.items:
        # 途中から数え始めた晩は、どの項目がいつから落ちているか分からない
        st.items = dict.fromkeys(fresh, st.since)
        fresh = []
    st.items.update(dict.fromkeys(fresh, a.date))
    if fresh:
        print("前の晩まで落ちていなかった項目が %d 件落ちた" % len(fresh))
    want = bool(fresh) or st.pending

    record = parse_kv(read_text(a.record))
    title = fail_title(st, chk)
    notice = "%d 晩目" % st.nights
    rc = 0
    try:
        why, result, tid = "", "closed", ""
        if st.todo:
            result, tid = nightly_todo.put(a.tako, PREFIX, title, fail_body(st, chk, record, ""), st.todo, only_open=True)
            if result == "closed":
                st.closed_nights += 1 if advanced or not st.closed_nights else 0
                if want:
                    why = "前に閉じたタスク（%s）には無かった項目が落ちたので、新しく載せました。" % st.todo
                elif st.closed_nights >= REPOST_NIGHTS:
                    why = "前に閉じたタスク（%s）の後も落ち続けているので、もう一度載せました。" % st.todo
        if not st.todo or why:
            result, tid = nightly_todo.put(a.tako, PREFIX, title, fail_body(st, chk, record, why), kind="other")
        if result == "closed":
            print("%s は閉じられているので載せ直さない（閉じてから %d 晩目。%d 晩目か、新しい項目が落ちた晩に載せ直す）" % (
                st.todo, st.closed_nights, REPOST_NIGHTS))
            notice += "・tako todo の %s は閉じられている" % st.todo
        else:
            print("%s（%s・%d 晩目）: %s" % (
                "tako todo の 1 件を書き換えた" if result == "updated" else "tako todo へ載せた",
                tid or "id 不明", st.nights, title))
            st.todo, st.closed_nights = tid or "不明", 0
            notice += "・tako todo の %s" % (tid or "一覧")
        st.pending = False
    except nightly_todo.TodoError as e:
        # 晩数だけは進めて残す。次の晩にもう一度載せる
        print("ERROR: %s。次の晩にもう一度載せる" % e)
        notice += "・tako todo へ載せられなかった"
        st.pending = want
        rc = 1
    st.save(a.state)
    print("notice=" + notice)
    return rc


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--date", required=True, help="今夜の日付（YYYY-MM-DD）")
    p.add_argument("--rc", type=int, required=True, help="検査の終了コード（0 / 4 = 合格）")
    p.add_argument("--record", required=True, help="検査の記録（tako-mod-check）")
    p.add_argument("--prev-record", default="", help="検査の前に読んでおいた記録の中身")
    p.add_argument("--state", required=True, help="続けて落ちた晩数の記録")
    p.add_argument("--tako", default="")
    a = p.parse_args()
    if not is_date(a.date):
        p.error("--date は YYYY-MM-DD: %s" % a.date)
    chk = Check(sys.stdin.buffer.read().decode("utf-8", "replace"), a.rc)
    return on_pass(a, chk) if a.rc in (0, 4) else on_fail(a, chk)


if __name__ == "__main__":
    sys.exit(main())
