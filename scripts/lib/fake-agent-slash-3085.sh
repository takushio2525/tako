#!/bin/bash
# fake-agent-slash-3085.sh — 送達確認が開いた窓へ Enter を打ち込まないこと（#3085）の検証用の偽の claude
#
# claude 2.x の画面の**形だけ**を描く（会話・罫線に挟まれた入力欄・フッター）。API には繋がない。
# 改行つきの送信でスラッシュコマンドを受けると、Claude Code のローカルの窓を描く（窓の形は
# Claude Code 2.1.323 の写しと同じ: 打った行のエコー `❯ /名前` → 空行 → 罫線 → 窓。窓の中に
# プロンプト記号の行は無い）。**窓の中で受けたキーを記録するだけ**で、窓は閉じない
# （会話 0 件の `/resume` の窓は Enter で何も起きない = 送り直しの回数がそのまま記録に残る）。
#
# 使い方: fake-agent-slash-3085.sh <mode> <name> <log>
#   mode:
#     resume  `/resume` の窓（写し `20-resume` の形）
#     login   `/login` で方法を選んだ後の「Paste code here if prompted >」の画面（推定の形）
#     slow    `/resume` の窓を 1.5 秒遅れて描く（Enter の直後はエコーだけで窓も入力欄も無い）
#     drop    最初の Enter を捨てる（入力欄に本文が残る = 本当の取りこぼし）。次の Enter で送る
#   name: 記録に書く名前 / log: 記録の置き場
#
# 記録の行: `<name> SUBMIT <本文>`（送信を受けた）・`<name> WINDOW_KEY Enter|other`（窓の中で受けたキー）・
# `<name> DROPPED_ENTER`（drop が捨てた Enter）。
#
# 全画面の TUI と読まれるよう代替画面へ入る（tako の改行つき送信は代替画面のペインを送達フローへ積む）。
# macOS 同梱の bash 3.2 で動く（#1499 / #1518）。

MODE="$1"
NAME="$2"
LOG="$3"

# 入力はバイト単位で読む（UTF-8 の文字を途中で割っても、つなげれば元のバイト列に戻る）
export LC_ALL=C

buf=""
state=input
dropped=""
in_paste=""
RULE="────────────────────────────────────────────────────────────────────────"
conv=(" ▐▛███▛█   fake claude (#3085 $NAME)" "" "❯ /plugin" "" "❯ /ide" "  ⎿  IDE selection cancelled" "")

window() {
  case "$MODE" in
    login)
      printf '%s\n  Login\n\n' "$RULE"
      printf "  Browser didn't open? Use the url below to sign in (c to copy)\n\n"
      printf '  https://claude.ai/oauth/authorize?code=true&client_id=example\n\n'
      printf '  Paste code here if prompted >\n'
      ;;
    *)
      printf '%s\n  Resume session\n' "$RULE"
      printf '  ╭──────────────────────────────────────────────────────────────────╮\n'
      printf '  │ ⌕ Search…                                                        │\n'
      printf '  ╰──────────────────────────────────────────────────────────────────╯\n'
      printf '    proj\n\n   No conversations found in this project.\n   Ctrl+A to show all projects\n\n'
      printf '    Ctrl+A to show all projects · Type to search · Esc to cancel\n'
      ;;
  esac
}

draw() {
  local l
  printf '\033[H\033[2J'
  for l in ${conv[@]+"${conv[@]}"}; do
    printf '%s\n' "$l"
  done
  case "$state" in
    window) window ;;
    echo) : ;;
    *) printf '%s\n❯ %s\n%s\n  ⏵⏵ auto mode on (shift+tab to cycle)' "$RULE" "$buf" "$RULE" ;;
  esac
}

log() { printf '%s %s\n' "$NAME" "$*" >> "$LOG"; }

submit() {
  log "SUBMIT $buf"
  conv+=("❯ $buf" "")
  buf=""
  case "$MODE" in
    drop)
      conv+=("⏺ （偽）受け取りました" "")
      draw ;;
    slow)
      # Enter の直後はエコーだけ（窓も入力欄も無い）。そのあいだに来たキーは端末が溜め、窓で読む
      state=echo
      draw
      sleep 1.5
      state=window
      draw ;;
    *)
      state=window
      draw ;;
  esac
}

cleanup() {
  stty sane 2>/dev/null
  printf '\033[?2004l\033[?1049l'
}
# tako:exit-guard-ok source されない実行ファイル（偽のエージェント）で set -e も使わない。後始末は端末の設定を戻すだけ
trap cleanup EXIT
trap 'draw' WINCH

stty -icanon -echo min 1 time 0 2>/dev/null
# 代替画面へ入り、ブラケットペーストを求める（tako は貼り付けを ESC[200~ … ESC[201~ で包んで送る）
printf '\033[?1049h\033[?2004h'
draw

while :; do
  IFS= read -r -s -n1 -d '' c || exit 0
  if [ "$state" != input ]; then
    case "$c" in
      $'\n' | $'\r') log "WINDOW_KEY Enter" ;;
      *) log "WINDOW_KEY other" ;;
    esac
    continue
  fi
  case "$c" in
    $'\033')
      # CSI を読む。ブラケットペーストの印（200~ / 201~）のあいだは描き直さない
      IFS= read -r -s -n1 -d '' c2 || exit 0
      if [ "$c2" = "[" ]; then
        seq=""
        while IFS= read -r -s -n1 -d '' c3; do
          seq="$seq$c3"
          case "$c3" in
            [@-~]) break ;;
          esac
        done
        case "$seq" in
          200~) in_paste=1 ;;
          201~) in_paste=""; draw ;;
        esac
      fi
      ;;
    $'\n' | $'\r')
      if [ -z "$buf" ]; then
        draw
      elif [ "$MODE" = drop ] && [ -z "$dropped" ]; then
        dropped=1
        log "DROPPED_ENTER"
      else
        submit
      fi
      ;;
    $'\177' | $'\010')
      buf="${buf%?}"
      draw
      ;;
    *)
      buf="$buf$c"
      [ -z "$in_paste" ] && draw
      ;;
  esac
done
