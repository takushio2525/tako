#!/usr/bin/env bash
# test-preview-watch-missing-dir-3016.sh — #3016: 親ディレクトリが消えたプレビューが 1 枚あっても、残りのプレビューのライブリロードが効くことの実経路テスト
#
# プレビュー 3 枚（親 dir は a / b / gone）を開いて GUI を落とし、gone を消してから起こし直す（layout の復元 =
# 監視の集合が空から始まる = 本番で失敗が始まった形）。そのあと a / b のファイルを書き換え、プレビューの見出し
# （`tako preview-outline`）が読み直されるかを見る。番号は Issue #3016 の受け入れ条件:
#   2. 修正後は a / b の 2 枚が読み直される。修正前（`TAKO_3016_LEGACY=1`）は 1 枚も読み直されない
#   3. persist.log の失敗の行に理由の種類（`理由=path_not_found:1`）が残り、パス（gone の dir 名）は残らない。
#      同期を重ねても（別のファイルを開く・`tako preview-reload on`）同じ行を積まない。修正前は開くたびに 1 行
#   + 状態: `tako preview-reload` の `watched` / `unwatched`（修正後は 2 / gone の 1 枚が path_not_found）
#   + 付け直し: gone を作り直して `tako preview-reload on` を打つと 3 枚とも監視され、gone の書き換えも読み直される
#
# **本番の tako には触らない**: data / discovery / HOME / tmux のソケットは mktemp 配下と自分の名前だけ。
# GUI は常設の仮想ディスプレイ（tako-vd）へ出す。落とすのは自分で起こした pid と自分の tmux ソケットだけ。
# CI には登録しない（GUI が要る）。CI 側の担保は単体テスト（`preview_watch::tests` の OS 結合テスト）と番犬
# （`crates/tako-control/tests/issue3016_preview_watch_partial_sync_watchdog.rs`）。
#
# 選んで回す: ONLY=fixed|legacy（既定は両方）。KEEP=1 で一時 dir を残す。
#
# 使い方: bash scripts/test-preview-watch-missing-dir-3016.sh
set -uo pipefail
# 判定は字面なので日本語表示へ固定する
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL \
  CLAUDE_CODE_PLUGIN_DIRS TAKO_CLI TAKO_3016_LEGACY TAKO_PERF_LOG CLAUDE_CONFIG_DIR \
  TAKO_TMUX_BIN TAKO_TMUX_SOCKET TAKO_IPC_TIMEOUT_SECS
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ONLY="${ONLY:-}"
PASS=0
FAIL=0
# 読み直しを待つ上限（秒。デバウンス 300ms + background の読み込み。余裕を見て）
RELOAD_WAIT=6

pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}
check_ne() {
  if [ "$2" != "$3" ]; then pass "$1"; else fail "$1（'${2}' になった）"; fi
}
check_has() {
  case "$3" in
    *"$2"*) pass "$1" ;;
    *) fail "$1（'${2}' が無い / 実際: ${3}）" ;;
  esac
}
check_not() {
  case "$3" in
    *"$2"*) fail "$1（'${2}' が出ている / 実際: ${3}）" ;;
    *) pass "$1" ;;
  esac
}
want() { [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]; }

# 実体のパスで持つ（`/tmp` は `/private/tmp` の別名。GUI はプレビューのパスを実体で持つので、
# 別名のままだと `tako list` のパスと突き合わない）
TMP="$(cd "$(mktemp -d /tmp/tako-3016-XXXXXX)" && pwd -P)"
APP_PID=""
TMUX_SOCKET="tako-3016-$$"
cleanup() {
  stop_isolated_gui "$APP_PID"
  tmux -L "$TMUX_SOCKET" kill-server >/dev/null 2>&1 || true
  # サーバーが落ちてもソケットファイルが残ることがある（自分の名前の 1 本だけ消す）
  rm -f "${TMUX_TMPDIR:-/tmp}/tmux-$(id -u)/${TMUX_SOCKET:?}"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "プレビューの監視の同期の実経路テスト（#3016）"

# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
isolated_gui_bins || exit 1

export HOME="$TMP/home"
mkdir -p "$HOME"
export TAKO_TMUX_SOCKET="$TMUX_SOCKET"
# layout の復元は器の永続化が ON のときだけ走る
export TAKO_PERSIST=1

# 隔離の data / discovery（段ごとに分ける = 前の段の器を拾わない。#2157）
use_dirs() {
  export TAKO_DATA_DIR="$TMP/$1/data"
  export TAKO_DISCOVERY_DIR="$TMP/$1/disc"
  export TAKO_ORCHESTRATOR_DIR="$TMP/$1/orch"
  export TAKO_SESSIONS_FILE="$TMP/$1/sessions.yaml"
  export TAKO_PANE_LOG_DIR="$TMP/$1/panelogs"
  export TAKO_WORKERS_FILE="$TMP/$1/workers.yaml"
  mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR"
  local d
  for d in "$HOME" "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR"; do
    case "$d" in
      "$TMP"/*) : ;;
      *) echo "隔離されていないディレクトリ: $d"; exit 1 ;;
    esac
  done
}

start_app() {
  local name="$1"
  shift
  launch_isolated_gui "$TMP/app-${name}.log" ${@+"$@"} || exit $?
  APP_PID="$ISOLATED_GUI_PID"
  wait_isolated_gui "$TMP/app-${name}.log" || exit 1
}
stop_app() {
  stop_isolated_gui "$APP_PID"
  APP_PID=""
}

# `tako list` から、プレビューのパスが一致するペインの id（無ければ空）
pane_for() {
  iso_cli list 2>/dev/null | /usr/bin/perl -MJSON::PP -e '
    my $want = shift;
    local $/; my $d = eval { decode_json(<STDIN>) } or exit 0;
    for my $t (@{ $d->{tabs} || [] }) {
      for my $p (@{ $t->{panes} || [] }) {
        my $pv = $p->{preview} or next;
        if (($pv->{path} // "") eq $want) { print $p->{id}; exit 0; }
      }
    }' "$1"
}

# 最初のペインの id（`tako open --new-tab` の基準。CLI はペインの外から叩くので明示する）
first_pane() {
  iso_cli list 2>/dev/null | /usr/bin/perl -MJSON::PP -e '
    local $/; my $d = eval { decode_json(<STDIN>) } or exit 0;
    for my $t (@{ $d->{tabs} || [] }) {
      for my $p (@{ $t->{panes} || [] }) { print $p->{id}; exit 0; }
    }'
}

# プレビューの最初の見出し（読めなければ空）
outline_title() {
  iso_cli preview-outline --pane "$1" 2>/dev/null | /usr/bin/perl -MJSON::PP -e '
    local $/; my $d = eval { decode_json(<STDIN>) } or exit 0;
    my $o = $d->{outline} || [];
    print $o->[0]{title} if @$o;'
}

# 見出しが <want> になるまで待つ（上限 RELOAD_WAIT 秒）。最後に読んだ見出しを出す
wait_title() {
  local pane="$1" want="$2" title="" i
  for i in $(seq 1 $((RELOAD_WAIT * 5))); do
    title="$(outline_title "$pane")"
    [ "$title" = "$want" ] && break
    sleep 0.2
  done
  echo "$title"
}

# `tako preview-reload` の要約: `watched=<数> unwatched=<理由>@<ファイル名>,…`
reload_status() {
  iso_cli preview-reload 2>/dev/null | /usr/bin/perl -MJSON::PP -e '
    local $/; my $d = eval { decode_json(<STDIN>) } or do { print "unreadable"; exit 0 };
    my @u = map { my $p = $_->{path}; $p =~ s{.*/}{}; "$_->{reason}\@$p" } @{ $d->{unwatched} || [] };
    printf "enabled=%s watched=%s unwatched=%s", ($d->{enabled} ? "true" : "false"),
      ($d->{watched} // "none"), join(",", @u);'
}

# layout.json に 3 つのパスが載るまで待つ（上限 10 秒）
wait_layout_has() {
  local layout="$TAKO_DATA_DIR/layout.json" i f ok
  for i in $(seq 1 50); do
    ok=1
    for f in "$@"; do
      grep -qF "$f" "$layout" 2>/dev/null || ok=0
    done
    [ "$ok" = 1 ] && return 0
    sleep 0.2
  done
  return 1
}

# 監視の同期の失敗の行
sync_lines() {
  grep 'op=preview-watch-sync' "$TAKO_DATA_DIR/persist.log" 2>/dev/null || true
}
sync_count() {
  sync_lines | grep -c . | tr -d ' '
}

# 1 段: 3 枚を開く → 落とす → gone を消す → 起こし直す → a / b を書き換える
#   run_phase <名前> [VAR=VAL …]
run_phase() {
  local name="$1"
  shift
  echo "== ${name}: プレビュー 3 枚のうち 1 枚の親を消して起こし直す"
  # 判定が読む結果（途中で止まっても未定義で落ちない）
  T1="" T2="" T3="" STATUS_RESTORED="" STATUS_BACK="" LINE_TEXT=""
  LINES_AFTER_RESTORE="" LINES_AFTER_MORE=""
  use_dirs "$name"
  local files="$TMP/$name/files"
  ONE="$files/a/one.md"
  TWO="$files/b/two.md"
  GONE="$files/gone/three.md"
  FOUR="$files/c/four.md"
  mkdir -p "$files/a" "$files/b" "$files/gone" "$files/c"
  printf '# a-before\n' > "$ONE"
  printf '# b-before\n' > "$TWO"
  printf '# gone-before\n' > "$GONE"
  printf '# c-before\n' > "$FOUR"

  start_app "${name}-1" ${@+"$@"}
  local f base
  base="$(first_pane)"
  for f in "$ONE" "$TWO" "$GONE"; do
    iso_cli open --pane "$base" "$f" --new-tab >/dev/null 2>&1 || fail "開けない: ${f##*/}"
  done
  if wait_layout_has "$ONE" "$TWO" "$GONE"; then
    pass "layout.json に 3 枚が載った"
  else
    fail "layout.json に 3 枚が載らない"
  fi
  stop_app
  rm -rf "${files:?}/gone"
  : > "$TAKO_DATA_DIR/persist.log"

  start_app "${name}-2" ${@+"$@"}
  P1="$(pane_for "$ONE")"
  P2="$(pane_for "$TWO")"
  P3="$(pane_for "$GONE")"
  if [ -n "$P1" ] && [ -n "$P2" ] && [ -n "$P3" ]; then
    pass "3 枚とも復元した（pane ${P1} / ${P2} / ${P3}）"
  else
    fail "復元できなかった（pane '${P1}' / '${P2}' / '${P3}'）"
    # 次の段の起動が APP_PID を上書きする前に、この段の GUI を落とす（後始末の trap から外れて残る）
    stop_app
    return
  fi
  check_eq "復元直後の a の見出し" "a-before" "$(wait_title "$P1" a-before)"
  STATUS_RESTORED="$(reload_status)"
  echo "  状態（復元直後）: $STATUS_RESTORED"

  printf '# a-after\n' > "$ONE"
  printf '# b-after\n' > "$TWO"
  T1="$(wait_title "$P1" a-after)"
  T2="$(wait_title "$P2" b-after)"
  echo "  書き換え後の見出し: a='${T1}' b='${T2}'"
  LINES_AFTER_RESTORE="$(sync_count)"
  LINE_TEXT="$(sync_lines | head -1)"
  echo "  persist.log の同期の行（${LINES_AFTER_RESTORE} 行）: $LINE_TEXT"

  # 同期を重ねる: 別のファイルを開く + 既に ON の on
  iso_cli open --pane "$(first_pane)" "$FOUR" --new-tab >/dev/null 2>&1 || fail "開けない: ${FOUR##*/}"
  iso_cli preview-reload on >/dev/null 2>&1 || fail "preview-reload on が通らない"
  sleep 1
  LINES_AFTER_MORE="$(sync_count)"
  echo "  同期を重ねた後の行数: $LINES_AFTER_MORE"

  # 親が戻る → on → 付け直す
  mkdir -p "$files/gone"
  printf '# gone-back\n' > "$GONE"
  iso_cli preview-reload on >/dev/null 2>&1 || fail "preview-reload on が通らない"
  STATUS_BACK="$(reload_status)"
  echo "  状態（親を戻して on の後）: $STATUS_BACK"
  sleep 0.5
  printf '# gone-after\n' > "$GONE"
  T3="$(wait_title "$P3" gone-after)"
  echo "  付け直した後の gone の見出し: '${T3}'"
  stop_app
}

if want fixed; then
  run_phase fixed
  check_eq "2: 修正後は a が読み直される" "a-after" "$T1"
  check_eq "2: 修正後は b が読み直される" "b-after" "$T2"
  check_eq "状態: 監視中は 2 枚・外れたのは gone の 1 枚だけ（path_not_found）" \
    "enabled=true watched=2 unwatched=path_not_found@three.md" "$STATUS_RESTORED"
  check_eq "3: 失敗の行は 1 行" "1" "$LINES_AFTER_RESTORE"
  check_has "3: 失敗の行に理由の種類が残る" "分類=watcher_sync 理由=path_not_found:1" "$LINE_TEXT"
  check_not "3: 失敗の行に消えた dir のパスが残らない" "/gone" "$LINE_TEXT"
  check_not "3: 失敗の行に一時 dir のパスが残らない" "$TMP" "$LINE_TEXT"
  check_eq "3: 同期を重ねても同じ行を積まない" "1" "$LINES_AFTER_MORE"
  check_eq "付け直し: 親を戻して on で 4 枚とも監視" "enabled=true watched=4 unwatched=" "$STATUS_BACK"
  check_eq "付け直し: gone の書き換えも読み直される" "gone-after" "$T3"
fi

if want legacy; then
  run_phase legacy TAKO_3016_LEGACY=1
  check_ne "2: 修正前は a が読み直されない" "a-after" "$T1"
  check_ne "2: 修正前は b が読み直されない" "b-after" "$T2"
  check_has "3: 修正前の行は理由なし" "分類=watcher_sync" "$LINE_TEXT"
  check_not "3: 修正前の行は理由なし（理由= が無い）" "理由=" "$LINE_TEXT"
  if [ "${LINES_AFTER_MORE:-0}" -gt "${LINES_AFTER_RESTORE:-0}" ]; then
    pass "3: 修正前は開くたびに同じ行を積む（${LINES_AFTER_RESTORE} → ${LINES_AFTER_MORE}）"
  else
    fail "3: 修正前に同じ行が積まれない（${LINES_AFTER_RESTORE} → ${LINES_AFTER_MORE}）"
  fi
fi

echo
echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" = 0 ] || exit 1
tako_exit 0
