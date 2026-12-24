#!/usr/bin/env bash
# test-stall-stack-2666.sh — 画面構成の変更の近くで塞がったとき、止まっている関数の並びと描き終わりまでの長さが
# perf.log に残るかの実経路テスト（#2666 段 2）
#
# 画面構成の変更は test-display-reconfig-2666.sh と同じ**通知の合成**（`TAKO_2666_INJECT_FILE`）で起こす。
# `present` の待ちは製品に口を足さず、検証のときだけ小さな dylib を隔離 GUI へ差し込み、合図のファイルに
# 書いた ms だけ `-[CAMetalLayer nextDrawable]` を遅らせて作る（負荷は作らない）。
# 画面のロック中・蓋を閉じている間は display link が止まり、GPUI はフレームを組まない。描き直しは同じ dylib が
# `-[GPUIView displayLayer:]`（AppKit が描き直しで呼ぶ入口。display link と同じコールバックが
# `draw` → `present` と進む）を呼んで起こすので、⑧ はロック中でも測れる。
#   対照: 注入なしの 20 秒は、スタックの行も描き終わりまでの行も出ない
#   ① begin → 外 1800ms → end: 1 回 1 行。塞いでいる関数（nanosleep）と呼び手が読める・パスが入らない
#   ② begin → 外 300ms → end: 0.5 秒に満たないので採らない
#   ③ 再構成なしで外 1800ms: UI ストールの行は出るが採らない
#   ④ 採っている間に次の再構成（begin 900ms end begin 900ms end）: 1 行のまま
#   ⑤ 採れない（nostack）: 理由の 1 行だけ・GUI は答え続ける
#   ⑥ 1 日の上限（10 回）まで流す: 11 回目からは採らずに理由の 1 行
#   ⑦ 子プロセスのゾンビが残らない・塞がりの最中に GUI を閉じても素直に終わる
#   ⑧ nextDrawable を 600ms 遅らせる: 描き終わりまでの行が出て、遅れは `render` の後に入る。戻せば出ない
#   A/B（`TAKO_2666_LEGACY=1`）: ① と ⑧ のどちらの行も出ない
# 窓は仮想ディスプレイ（tako-vd）へ出す。置き場は mktemp 配下で、落とすのは自分で起こした GUI だけ。
#
# 使い方: bash scripts/test-stall-stack-2666.sh
#   証拠（各場面の perf.log）は TAKO_2666_EVIDENCE_DIR=<dir> へ写す
#   GUI がフレームを組まず ⑧ を測れなければ、未実測として終了コード 4
set -uo pipefail

# 本番 tako のペインから回しても CLI が本番の GUI へ繋がないよう、本番が配る env を落とす（#1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_2666_LEGACY TAKO_2665_LEGACY TAKO_1968_LEGACY

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PASS=0
FAIL=0
UNMEASURED=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1（${3}）"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}
check_ge() {
  if [ "$3" -ge "$2" ]; then pass "$1（${3}）"; else fail "$1（${2} 以上のはずが ${3}）"; fi
}

# 1 日の上限（crates/tako-control/src/stall_stack.rs の CAPTURES_PER_DAY）
DAY_LIMIT=10
# unix ソケットのパス長の上限に当たらないよう短い置き場にする
TMP="$(mktemp -d /tmp/t2666s-XXXXXX)"
INJ="$TMP/inject"
SLOW="$TMP/slow-drawable"
KICK="$TMP/kick"
APP_PID=""

. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
isolated_gui_bins || exit 1

cleanup() {
  if [ -n "$APP_PID" ]; then stop_isolated_gui "$APP_PID"; fi
  rm -rf "${TMP:?}"
}
trap cleanup EXIT

# `nextDrawable` を合図のファイルの ms だけ遅らせ、合図があれば描き直しの入口を呼ぶ dylib
# （tako-app にだけ効く）。GUI は起動の最初にペインの env を外して自分を exec し直す（`host_env::reexec`）ので、
# 差し込みの env をそこまで残し、main queue が動き出したら外す（子へ渡さない）。印もそこで出す
cat > "$TMP/slow.m" <<'OBJC'
#import <AppKit/AppKit.h>
#import <QuartzCore/CAMetalLayer.h>
#import <objc/runtime.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
static char path[1024];
static char kick[1024];
static id (*orig)(id, SEL);
static id slow_next_drawable(id self, SEL cmd) {
    FILE *f = fopen(path, "r");
    int ms = 0;
    if (f) { if (fscanf(f, "%d", &ms) != 1) ms = 0; fclose(f); }
    if (ms > 0) {
        usleep((useconds_t)ms * 1000);
        fprintf(stderr, "t2666: nextDrawable を遅らせた\n");
    }
    return orig(self, cmd);
}
static void redraw(NSView *view) {
    if ([view.layer isKindOfClass:[CAMetalLayer class]] && [view respondsToSelector:@selector(displayLayer:)]) {
        [(id<CALayerDelegate>)view displayLayer:view.layer];
        fprintf(stderr, "t2666: 描き直しの入口を呼んだ\n");
    }
    for (NSView *sub in view.subviews) redraw(sub);
}
static dispatch_source_t timer;
static int running;
__attribute__((constructor)) static void install(void) {
    const char *p = getenv("T2666_SLOW_DRAWABLE_FILE");
    const char *k = getenv("T2666_KICK_FILE");
    if (!p || !k || strcmp(getprogname(), "tako-app") != 0) return;
    strlcpy(path, p, sizeof path);
    strlcpy(kick, k, sizeof kick);
    timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
    dispatch_source_set_timer(timer, DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC, 10 * NSEC_PER_MSEC);
    dispatch_source_set_event_handler(timer, ^{
        if (!running) {
            running = 1;
            unsetenv("DYLD_INSERT_LIBRARIES");
            fprintf(stderr, "t2666: 動いている GUI に差し込んだ（nextDrawable の差し替え %s）\n", orig ? "済み" : "失敗");
        }
        if (unlink(kick) != 0) return;
        for (NSWindow *window in NSApp.windows) redraw(window.contentView);
    });
    dispatch_resume(timer);
    Method m = class_getInstanceMethod([CAMetalLayer class], @selector(nextDrawable));
    if (!m) return;
    orig = (id (*)(id, SEL))method_setImplementation(m, (IMP)slow_next_drawable);
}
OBJC
clang -dynamiclib -fobjc-arc -framework AppKit -framework QuartzCore \
  -o "$TMP/slow.dylib" "$TMP/slow.m" || { echo "ERROR: 検証用の dylib を作れない" >&2; exit 1; }

# 注入して `tako window list` を 1 回送る（$1 = 中身。例 `begin sleep=1800 end`）
inject() {
  printf '%s\n' "$1" > "$INJ"
  iso_cli window list > /dev/null 2>&1
  : > "$INJ"
}

perf_lines() {
  if [ -f "$PERF" ]; then wc -l < "$PERF" | tr -dc '0-9'; else echo 0; fi
}

# 区切り $1 行より後ろに足された行を $TMP/$2.txt へ
cut_from() {
  if [ -f "$PERF" ]; then sed -n "$(($1 + 1)),\$p" "$PERF" > "$TMP/$2.txt"; else : > "$TMP/$2.txt"; fi
}

# 場面を $2 回回して足された行を $TMP/$1.txt へ（$3 = 注入の中身）。
# 回の間は 4 秒より長く空ける（前の回の再構成の猶予 2 秒を越える）
scene() {
  local name="$1" n="$2" body="$3" a i
  a=$(perf_lines)
  for i in $(seq 1 "$n"); do
    inject "$body"
    sleep "$(awk -v k="$i" -v n="$n" 'BEGIN { printf "%.3f", 4 + k / n }')"
  done
  sleep 1
  cut_from "$a" "$name"
}

count() { grep -c -E -e "$1" | tr -dc '0-9'; }
STACK='塞がりの最中のスタック（画面構成の変更の近く）'
stacks() { grep -F "$STACK" "$TMP/$1.txt"; }
taken() { stacks "$1" | grep -F "$STACK: 期限の "; }
slow_frames() { grep -F '描き終わりまで長い: render の頭 → 画面の更新の終わり ' "$TMP/$1.txt"; }

# nextDrawable を $2 ms 遅らせて $3 回描き直させ、足された行を $TMP/$1.txt へ
slow_scene() {
  local name="$1" ms="$2" n="$3" a i
  a=$(perf_lines)
  if [ "$ms" -gt 0 ]; then echo "$ms" > "$SLOW"; else rm -f "$SLOW"; fi
  for i in $(seq 1 "$n"); do
    # 配置を変えない操作で「描き直しが要る」の印だけを立てる（theme などは応答の前に `draw` を済ませ、
    # 後は `present` だけのフレームになる = render の頭からの区間に遅れが入らない）
    iso_cli title "t2666-$name-$i" --pane "$PANE" > /dev/null 2>&1 || echo "ERROR: 題を変えられない" >&2
    : > "$KICK"
    sleep 2
  done
  rm -f "$SLOW"
  sleep 1
  cut_from "$a" "$name"
}

# 1 回ぶんの GUI を起こす（$1 = 接頭辞・$2… = GUI へ渡す VAR=VAL）
start_gui() {
  local r="$1"
  shift
  PERF="$TMP/d-$r/perf.log"
  mkdir -p "$TMP/d-$r"
  : > "$INJ"
  rm -f "$SLOW" "$KICK"
  launch_isolated_gui "$TMP/app-$r.log" TAKO_DATA_DIR="$TMP/d-$r" TAKO_2666_INJECT_FILE="$INJ" \
    DYLD_INSERT_LIBRARIES="$TMP/slow.dylib" T2666_SLOW_DRAWABLE_FILE="$SLOW" \
    T2666_KICK_FILE="$KICK" "$@" || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$TMP/app-$r.log" 600 || exit 1
  # 起動直後の動きが落ち着くまで待つ
  sleep 15
  PANE=$(iso_cli list 2>/dev/null | jq -r '.tabs[0].panes[0].id')
}

finish_gui() {
  stop_isolated_gui "$APP_PID"
  APP_PID=""
  if [ -f "$PERF" ]; then command cp -f "$PERF" "$TMP/$1-perf.log"; fi
}

start_gui new
a=$(perf_lines)
sleep 20
cut_from "$a" new-control
slow_scene new-frame 600 4
slow_scene new-frame-off 0 4
scene new-1 3 "begin sleep=1800 end"
scene new-2 3 "begin sleep=300 end"
scene new-3 2 "sleep=1800"
scene new-4 1 "begin sleep=900 end begin sleep=900 end"
scene new-5 1 "begin nostack sleep=1800 end"
if iso_cli list > /dev/null 2>&1; then ALIVE=1; else ALIVE=0; fi
# ここまでに採ろうとしたのは ① 3 + ④ 1 + ⑤ 1 = 5 回
scene new-6 $((DAY_LIMIT - 5 + 2)) "begin sleep=1800 end"
ZOMBIES=$(ps -A -o ppid= -o stat= | awk -v p="$APP_PID" '$1 == p && $2 ~ /^Z/' | count .)
# 塞がりの最中に閉じる（注入は背景で送り、塞がってから TERM）
printf 'begin sleep=3000 end\n' > "$INJ"
iso_cli window list > /dev/null 2>&1 &
CLI_PID=$!
sleep 2
T0=$(date +%s)
kill "$APP_PID"
for _ in $(seq 1 100); do
  kill -0 "$APP_PID" 2>/dev/null || break
  sleep 0.1
done
if kill -0 "$APP_PID" 2>/dev/null; then CLOSED=0; else CLOSED=1; fi
CLOSE_SECS=$(($(date +%s) - T0))
wait "$CLI_PID" 2>/dev/null
finish_gui new

start_gui legacy TAKO_2666_LEGACY=1
scene legacy-1 2 "begin sleep=1800 end"
slow_scene legacy-frame 600 4
finish_gui legacy

echo
echo "== 対照（注入なし 20 秒）=="
check_eq "スタックの行が出ない" 0 "$(stacks new-control | count .)"
check_eq "描き終わりまでの行が出ない" 0 "$(slow_frames new-control | count .)"

echo
echo "== ① begin → 外 1800ms → end（3 回）=="
check_eq "1 回 1 行" 3 "$(stacks new-1 | count .)"
check_eq "塞いでいる関数（眠っている system call と nanosleep）が読める" 3 \
  "$(taken new-1 | count '\[1\] [0-9]+ 枚（[^）]*）: [^←]*\(libsystem_kernel\.dylib\) ← nanosleep ')"
check_eq "呼び手（tako-app の関数か、頭からの距離）が読める" 3 "$(taken new-1 | count 'tako-app\+0x[0-9a-f]+')"
check_eq "塞がりが終わるまで見届けた" 3 "$(taken new-1 | count '・塞がりが終わるまで・')"
check_eq "検証の合成と書く" 3 "$(taken new-1 | count '・検証の合成。')"

echo
echo "== ② 0.5 秒に満たない（3 回）・③ 再構成なし（2 回）=="
check_eq "② 採らない" 0 "$(stacks new-2 | count .)"
check_eq "③ UI ストールの行は出る" 2 "$(grep -c 'UI ストール' "$TMP/new-3.txt" | tr -dc '0-9')"
check_eq "③ 採らない" 0 "$(stacks new-3 | count .)"

echo
echo "== ④ 採っている間に次の再構成・⑤ 採れない =="
check_eq "④ 1 行のまま" 1 "$(stacks new-4 | count .)"
check_eq "⑤ 理由の 1 行だけ" 1 "$(stacks new-5 | count '採れなかった: 検証の注入。#2666$')"
check_eq "⑤ ほかの行は無い" 1 "$(stacks new-5 | count .)"
check_eq "⑤ の後も GUI は答える" 1 "$ALIVE"

echo
echo "== ⑥ 1 日の上限（計 $((DAY_LIMIT + 2)) 回流す）=="
check_eq "上限まで採る" $((DAY_LIMIT - 5)) "$(taken new-6 | count .)"
check_eq "超えた 2 回は採らずに理由の 1 行" 2 "$(stacks new-6 | count "採らなかった: 直近 24 時間の上限 $DAY_LIMIT 回に達した")"

echo
echo "== 秘匿（スタックの行の全部）=="
grep -h -F "$STACK" "$TMP"/new-?.txt > "$TMP/all-stacks.txt"
check_ge "調べる行がある" 10 "$(count . < "$TMP/all-stacks.txt")"
check_eq "パスの区切りが無い" 0 "$(count '/' < "$TMP/all-stacks.txt")"
check_eq "利用者名が無い" 0 "$(grep -c -F "$(id -un)" "$TMP/all-stacks.txt" | tr -dc '0-9')"

echo
echo "== ⑦ 後始末 =="
check_eq "ゾンビが無い" 0 "$ZOMBIES"
check_eq "塞がりの最中に閉じても終わる（${CLOSE_SECS} 秒）" 1 "$CLOSED"

echo
echo "== ⑧ nextDrawable を 600ms 遅らせる =="
if ! grep -q 't2666: 動いている GUI に差し込んだ（nextDrawable の差し替え 済み）' "$TMP/app-new.log"; then
  fail "dylib が効いていない（GUI のログに印が無い）"
elif ! grep -q 't2666: nextDrawable を遅らせた' "$TMP/app-new.log"; then
  UNMEASURED=1
  echo "  [未実測] GUI がフレームを組んでいない"
else
  # 遅れあり 4 回 + 遅れなし 4 回（描き直しは main queue の 100ms の時計で拾う）
  check_ge "描き直しを起こした" 8 "$(count 't2666: 描き直しの入口を呼んだ' < "$TMP/app-new.log")"
  check_ge "4 回とも描き終わりまでの行が出る" 4 "$(slow_frames new-frame | count .)"
  check_eq "どの行も遅れ（600ms 以上）が render の後に入っている" "$(slow_frames new-frame | count .)" \
    "$(slow_frames new-frame | count 'その後のレイアウト / 塗り / present ([6-9][0-9][0-9]|[0-9]{4,})ms）')"
  check_eq "遅れを戻せば出ない" 0 "$(slow_frames new-frame-off | count .)"
fi

echo
echo "== A/B（TAKO_2666_LEGACY=1）=="
check_eq "UI ストールの行は出る" 2 "$(grep -c 'UI ストール' "$TMP/legacy-1.txt" | tr -dc '0-9')"
check_eq "スタックの行が出ない" 0 "$(stacks legacy-1 | count .)"
check_eq "描き終わりまでの行が出ない" 0 "$(slow_frames legacy-frame | count .)"
if [ "$UNMEASURED" = 0 ]; then
  check_ge "（遅れは 4 回とも入っていた）" 4 "$(count 't2666: nextDrawable を遅らせた' < "$TMP/app-legacy.log")"
fi

echo
echo "== 実測（主スレッドを止めた時間）=="
taken new-1 | sed -E 's/^.*(期限の [^ ]+ 後から [0-9]+ 枚).*(主スレッドを止めたのは[^）]*）).*$/  \1・\2/'
taken new-6 | sed -E 's/^.*(期限の [^ ]+ 後から [0-9]+ 枚).*(主スレッドを止めたのは[^）]*）).*$/  \1・\2/'
echo "== 実測（600ms 遅らせたときの描き終わりまで）=="
slow_frames new-frame | sed -E 's/^\[[^]]*\] /  /'

if [ -n "${TAKO_2666_EVIDENCE_DIR:-}" ]; then
  mkdir -p "$TAKO_2666_EVIDENCE_DIR"
  for f in "$TMP"/new-*.txt "$TMP"/legacy-*.txt "$TMP"/*-perf.log; do
    if [ -e "$f" ]; then command cp -f "$f" "$TAKO_2666_EVIDENCE_DIR/"; fi
  done
fi

echo
echo "=========================================="
echo " PASS: $PASS / FAIL: $FAIL / 未実測: $UNMEASURED"
echo "=========================================="
[ "$FAIL" -eq 0 ] || exit 1
[ "$UNMEASURED" -eq 0 ] || exit 4
