#!/bin/bash
# fake-agent-login-3086.sh — 人の打ったスラッシュコマンドの窓（#3086）の実経路の検証用の偽の claude
#
# claude 2.x の画面の**形だけ**を描く（会話・罫線に挟まれた入力欄・フッター）。API には繋がない・
# 本物の認証にも触らない。改行つきの送信で `/login` を受けると、Claude Code 2.1.323 の `/login` の窓を
# 描く（写し `20-login` と同じ形: 打った行のエコー `❯ /login` → 空行 → 0 桁目の罫線 → 窓。窓の下に
# 入力欄は無い）。窓の中で受けたキーを記録し、本物と同じ向きに動く:
#
#   1 / 2 / 3       その方法を選んだ（`CHOSE <n>`）= 本物ならログインが始まる。窓を閉じて会話へ結果を書く
#   Enter           カーソルの方法（1）を選んだ（`CHOSE 1`）
#   Escape（単独） 何も選ばずに閉じた（`ESCAPE`）。会話へ `Login interrupted` を書く
#   それ以外        `WINDOW_KEY other`（窓は閉じない）
#
# 使い方: fake-agent-login-3086.sh <name> <log>
#   name: 記録に書く名前 / log: 記録の置き場
# 記録の行: `<name> SUBMIT <本文>`・`<name> CHOSE <n>`・`<name> ESCAPE`・`<name> WINDOW_KEY other`
#
# 全画面の TUI と読まれるよう代替画面へ入る（tako の改行つき送信は代替画面のペインを送達フローへ積む）。
# macOS 同梱の bash 3.2 で動く（#1499 / #1518。`read -t` は整数秒だけ）。

NAME="$1"
LOG="$2"

# 入力はバイト単位で読む（UTF-8 の文字を途中で割っても、つなげれば元のバイト列に戻る）
export LC_ALL=C

buf=""
state=input
in_paste=""
RULE="────────────────────────────────────────────────────────────────────────"
conv=(" ▐▛███▛█   fake claude (#3086 $NAME)" "" "❯ /config" "  ⎿  Config dialog dismissed" "")

window() {
  printf '%s\n  Login\n\n' "$RULE"
  printf '  Claude Code can be used with your Claude subscription or billed based on\n'
  printf '  API usage through your Console account.\n\n'
  printf '  Select login method:\n\n'
  printf '  ❯ 1. Claude account with subscription · Individual, Team, or Enterprise\n'
  printf '    2. Anthropic Console account · API usage billing\n'
  printf '    3. 3rd-party platform · Amazon Bedrock, Microsoft Foundry, Google Vertex AI\n\n'
  printf '  Esc to cancel\n'
}

draw() {
  local l
  printf '\033[H\033[2J'
  for l in ${conv[@]+"${conv[@]}"}; do
    printf '%s\n' "$l"
  done
  case "$state" in
    window) window ;;
    *) printf '%s\n❯ %s\n%s\n  ⏵⏵ auto mode on (shift+tab to cycle)' "$RULE" "$buf" "$RULE" ;;
  esac
}

log() { printf '%s %s\n' "$NAME" "$*" >> "$LOG"; }

# 窓を閉じて会話へ結果の 1 行を書く（本物は窓のあいだ会話に `❯ /login` のエコーだけを残す）
close_window() {
  local result="$1"
  conv[${#conv[@]} - 1]="  ⎿  $result"
  conv+=("")
  state=input
  draw
}

submit() {
  log "SUBMIT $buf"
  conv+=("❯ $buf" "")
  case "$buf" in
    /login*) state=window ;;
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
      1 | 2 | 3)
        log "CHOSE $c"
        close_window "Login method $c chosen (fake: no real login)"
        ;;
      $'\n' | $'\r')
        log "CHOSE 1"
        close_window "Login method 1 chosen (fake: no real login)"
        ;;
      $'\033')
        # 単独の ESC か、続きのある列（矢印・ペースト）か。続きは 1 秒待つ（bash 3.2 は整数秒）
        if IFS= read -r -s -n1 -d '' -t 1 c2; then
          rest="$c2"
          if [ "$c2" = "[" ]; then
            while IFS= read -r -s -n1 -d '' -t 1 c3; do
              rest="$rest$c3"
              case "$c3" in
                [@-~]) break ;;
              esac
            done
          fi
          log "WINDOW_KEY other"
        else
          log "ESCAPE"
          close_window "Login interrupted"
        fi
        ;;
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
