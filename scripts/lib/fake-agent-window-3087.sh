#!/bin/bash
# fake-agent-window-3087.sh — 選択肢として読めない窓（#3087）の間の送信の実経路の検証用の偽の claude
#
# claude 2.x の画面の**形だけ**を描く（会話・罫線に挟まれた入力欄・フッター）。API には繋がない・本物の
# 設定にも触らない。改行つきの送信でスラッシュコマンドを受けると、Claude Code 2.1.323 の窓を描く:
#
#   /hooks  打った行のエコー `❯ /hooks` → 空行 → 0 桁目の罫線 → 窓（写し `20-hooks` の形。窓のカーソル行
#           `  ❯ All events` だけが記号の行・選択肢として読めない = choice_dialog は null）
#   /theme  エコーが画面の上へ流れた背の高い窓（写し `issue3086-theme-120` の形。画面の上端から窓だけ。
#           字下げしたカーソル行 `  ❯ ✔ Dark mode`・#3086 の窓の検知に載らない形）
#
# 窓の中で受けたキーを記録し、本物と同じ向きに動く:
#   Escape（単独）  何も選ばずに閉じる（`ESCAPE`）。会話へ「dismissed」を書いて入力欄へ戻る
#   Enter           /theme はカーソルのテーマに決めて閉じる（`CHOSE theme` = 本物ならテーマが替わる）。
#                   /hooks は `WINDOW_KEY Enter`（本物なら一覧を開く。ここでは窓のまま）
#   ペースト        `WINDOW_KEY paste`（ESC [ 200 ~ … ESC [ 201 ~ の 1 回ぶん）
#   それ以外の字    `WINDOW_KEY char`
#
# 使い方: fake-agent-window-3087.sh <name> <log>
# 記録の行: `<name> SUBMIT <本文>`（入力欄で送信を受けた）・`<name> ESCAPE`・`<name> CHOSE theme`・
# `<name> WINDOW_KEY Enter|paste|char|other`
#
# 全画面の TUI と読まれるよう代替画面へ入る（tako の改行つき送信は代替画面のペインを送達フローへ積む）。
# macOS 同梱の bash 3.2 で動く（#1499 / #1518。`read -t` は整数秒だけ）。

NAME="$1"
LOG="$2"

# 入力はバイト単位で読む（UTF-8 の文字を途中で割っても、つなげれば元のバイト列に戻る）
export LC_ALL=C

buf=""
state=input
window=""
in_paste=""
RULE="────────────────────────────────────────────────────────────────────────"
conv=(" ▐▛███▛█   fake claude (#3087 $NAME)" "" "❯ /usage" "  ⎿  Settings dialog dismissed" "")

draw_hooks() {
  printf '%s\n  Hooks\n  no hooks yet\n\n' "$RULE"
  printf '  This menu is read-only. To add or change a hook, edit settings.json or ask Claude.\n\n'
  printf '  ❯ All events\n\n'
  printf '  Enter to view · Esc to close\n'
}

draw_theme() {
  printf '%s\n  Theme\n\n' "$RULE"
  printf '  Choose the text style that looks best with your terminal\n\n'
  printf '      Auto (match terminal)\n'
  printf '  ❯ ✔ Dark mode\n'
  printf '      Light mode\n'
  printf '    ↓ 5 more\n\n'
  printf '  ╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌\n'
  printf '   1  function greet() {\n'
  printf '   2 -  console.log("Hello, World!");\n'
  printf '   2 +  console.log("Hello, Claude!");\n'
  printf '   3  }\n'
  printf '  ╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌\n'
  printf '   Syntax theme: Monokai Extended (ctrl+t to disable)\n\n'
  printf '  Enter to select · Esc to cancel\n'
}

draw() {
  local l
  printf '\033[H\033[2J'
  if [ "$state" = window ] && [ "$window" = theme ]; then
    # 背の高い窓: エコーも会話も画面の上へ流れ、窓だけが見えている
    printf '\n'
    draw_theme
    return
  fi
  for l in ${conv[@]+"${conv[@]}"}; do
    printf '%s\n' "$l"
  done
  case "$state" in
    window) draw_hooks ;;
    *) printf '%s\n❯ %s\n%s\n  ⏵⏵ auto mode on (shift+tab to cycle)' "$RULE" "$buf" "$RULE" ;;
  esac
}

log() { printf '%s %s\n' "$NAME" "$*" >> "$LOG"; }

# 窓を閉じて会話へ結果の 1 行を書く（本物は窓のあいだ会話に `❯ /名前` のエコーだけを残す）
close_window() {
  local result="$1"
  conv[${#conv[@]} - 1]="  ⎿  $result"
  conv+=("")
  state=input
  window=""
  draw
}

submit() {
  log "SUBMIT $buf"
  conv+=("❯ $buf" "")
  case "$buf" in
    /hooks*) state=window; window=hooks ;;
    /theme*) state=window; window=theme ;;
    *) conv+=("⏺ （偽）受け取りました" "") ;;
  esac
  buf=""
  draw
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
  if [ "$state" = window ]; then
    case "$c" in
      $'\n' | $'\r')
        if [ "$window" = theme ]; then
          log "CHOSE theme"
          close_window "Theme set to Dark mode"
        else
          log "WINDOW_KEY Enter"
        fi
        ;;
      $'\033')
        # 単独の ESC か、続きのある列（矢印・ペースト）か。続きは 1 秒待つ（bash 3.2 は整数秒）
        if IFS= read -r -s -n1 -d '' -t 1 c2; then
          seq=""
          if [ "$c2" = "[" ]; then
            while IFS= read -r -s -n1 -d '' -t 1 c3; do
              seq="$seq$c3"
              case "$c3" in
                [@-~]) break ;;
              esac
            done
          fi
          case "$seq" in
            200~) in_paste=1; log "WINDOW_KEY paste" ;;
            201~) in_paste="" ;;
            *) log "WINDOW_KEY other" ;;
          esac
        else
          log "ESCAPE"
          case "$window" in
            theme) close_window "Theme picker dismissed" ;;
            *) close_window "Hooks dialog dismissed" ;;
          esac
        fi
        ;;
      *)
        # ペーストの中身は WINDOW_KEY paste の 1 行に数える（字ごとには書かない）
        [ -z "$in_paste" ] && log "WINDOW_KEY char"
        ;;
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
