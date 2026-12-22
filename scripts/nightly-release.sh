#!/usr/bin/env bash
# nightly-release.sh — 夜間パッチリリースのローカル自動実行（macOS / launchd）
#
# 使い方:
#   scripts/nightly-release.sh                     # 実行（変更が無ければスキップ）
#   scripts/nightly-release.sh --dry-run           # 判定のみ（何も変更しない）
#   scripts/nightly-release.sh --reserve           # 次回バージョンの予約を表示
#   scripts/nightly-release.sh --reserve 0.8.0     # 次回バージョンを予約（1 回で消費）
#   scripts/nightly-release.sh --unreserve         # 予約を取消
#   scripts/nightly-release.sh --role              # この PC の夜間の役を表示（既定は全部）
#   scripts/nightly-release.sh --role check        # 検査だけの役にする（2 台構成のリリースしない側。#2252）
#   scripts/nightly-release.sh --role full         # 既定（全部）へ戻す
#   scripts/nightly-release.sh --install-launchd   # launchd ジョブ（毎日 5:00）を登録
#   scripts/nightly-release.sh --uninstall-launchd # launchd ジョブを解除
#
# 背景（#166）:
#   クラウドルーチンによる夜間リリースは ①バージョン計算の不整合 ②クラウドから
#   main 直 push する設計 ③macOS バイナリを作れない、の三重苦で機能しなかったため、
#   self-improve と同じ launchd 方式のローカルジョブへ置き換えた。
#
# 動作（1 回の実行）:
#   1. 多重起動ロック（~/.claude-orchestrator/locks/）を取得。取れなければ即終了
#   1.4 共有ツリーの main を origin/main へ fast-forward で追従させる（#2262 / #2264）: 旧版が残した
#      detached を main へ戻した夜は役に依らず、リリースする役（全部 = 既定）では毎晩。検査だけの役は
#      戻した夜だけ（誰も pull しない常駐機でも夜間・検査の手順の修正が届くようにする）
#   1.5 tako mod の検査（#1892）: origin/main の mod を `claude plugin validate --strict` /
#      `claude plugin test` にかけ、落ちたら通知する。**リリースの有無に依らず毎晩**回し、
#      **結果でリリースを止めない**（理由は run_mod_check の注記。claude が無ければ未実測）。
#      不合格は tako todo（人がやること）の 1 件にも載せる（#3154。通知は見逃せば終わりなので）
#   1.6 この PC の役が「検査だけ」（--role check。#2252）ならここで抜ける。2〜7 のリリースの段は
#      飛ばし、8 の footprint の見張りだけが EXIT trap から回る（役の注記は「夜間の役」の節）
#   2. worktree が clean か確認（dirty = 人間の作業中 → スキップ）
#   3. git fetch → 最新タグ vs origin/main。差分ゼロなら「変更なしスキップ」
#   4. Cargo.toml の version == 最新タグのときのみ bump する
#      （≠ は手動リリース進行中とみなしてスキップ。夜間ジョブは人間の作業に割り込まない）
#      版数は「次回バージョン予約があればその値、無ければ patch bump」（#1005）
#   5. **使い捨ての worktree** を origin/main から生やす（共有ツリーの HEAD は触らない。#1136）
#      → version bump + CHANGELOG 自動節 + Cargo.lock 同期をその中でコミット
#   6. release.sh（ビルド + zip）→ 成功後、origin/main の先端が動いていないことを確かめて
#      はじめて push（main → annotated tag）→ release.sh --skip-build --test
#      （GitHub Release + Pages デプロイ）
#   7. 失敗経路（ビルド失敗 / 先端が進んだ / push 拒否 / シグナル）はすべて worktree ごと
#      破棄して終わる。共有ツリーには残骸もリリースコミットも残らない（リモートは無傷）
#   8. footprint の回帰の見張り（#2023）: 後始末とロックの解放が済んだ後、EXIT trap から
#      scripts/nightly-footprint-watch.sh を回す（origin/main を std で測り、基準より悪化したら
#      tako todo へ載せる）。**リリースの有無に依らず毎晩**・**リリースを遅らせない**・
#      **どの結果でも終了コードを変えない**（理由は run_footprint_watch の注記）
#
# 両 OS 同時リリース（#965）:
#   タグ push が GitHub Actions（.github/workflows/release-windows.yml）を起こし、
#   windows ランナーが installer exe / ポータブル zip を同じ Release へ添付する。
#   release.sh はその添付を待ってからノートを作り直すので、夜間ジョブは
#   **両 OS が揃うまで（既定で最大 75 分）待って**から完了する。
#   片肺で終わった場合は release.sh が exit 3 を返し、ここで警告として通知する
#   （Release 自体は macOS 版で成立しているので、ロールバックはしない）。
#
# 共有ツリーを汚さない（#1136）:
#   リリース作業は毎回 `git worktree add --detach` した使い捨てのツリーで行い、
#   trap で必ず撤去する。install_root（launchd の WorkingDirectory = 共有ツリー）の
#   HEAD はブランチのまま動かない。旧版は install_root 自体を detach しており、
#   ①正常終了でも HEAD が detached のまま残る（master / worker の `git pull --ff-only` が
#   「You are not currently on a branch」で失敗し、detached の土台でビルドすると
#   古いバイナリができる）②ビルド中に origin/main が進んで push が拒否された夜は、
#   未 push のリリースコミットごと放置され、同じ版が別 SHA でもう 1 本作られる、
#   という 2 つの実害があった（2026-09-04 の v0.8.5 が実例）。
#   旧版が残した detached は main へ戻し、その main が origin/main より古ければ fast-forward で
#   追従させる（#2262）。戻すだけだと翌夜の launchd が古い main の夜間を読み、旧版と新版が
#   1 日おきに入れ替わる（旧 Mac の実例）。独自のコミットがある main は動かさず WARN と通知。
#   リリースする役では戻した夜以外も毎晩追従させる（#2264。追従しないと常駐機の main が戻した夜の
#   版で止まる）。どちらも HEAD はブランチ main のまま・コミットを作らない・捨てない
#
# 次回バージョンの予約（#1005）:
#   節目のリリース（minor / major の繰り上げ）を夜間発火に乗せるための仕組み。
#   Cargo.toml を先に上げると「≠ 最新タグ = 手動リリース進行中」でスキップされるため、
#   版数の指定はリポジトリの外の状態ファイルで持つ（正本は scripts/lib/nightly-reserve.sh）。
#
#     予約する: scripts/nightly-release.sh --reserve 0.8.0
#     確認する: scripts/nightly-release.sh --reserve
#     取消する: scripts/nightly-release.sh --unreserve
#
#   - 予約は **成立したリリース 1 回で消費**される（タグを push した時点でクリア）
#   - 予約が使えない（semver 外 / 現行以下 / タグが既に在る）ときは**予約を無視**して
#     既定の patch bump へフォールバックし、警告ログ + 通知を出す
#   - **リリースに至らなかったときは予約を保持する**。「予約あり + 変更ゼロ」でも
#     消費しない（次に変更が入った夜へ持ち越す）。dry-run・worktree dirty・
#     手動リリース進行中・プレリリース版・ビルド失敗も同じく保持
#
# ログ: ~/.claude-orchestrator/logs/tako-nightly-release.log
# 注意: Homebrew cask（homebrew-tako）の更新は対象外（手動リリース時のみ）
set -euo pipefail

# launchd 環境は最小 PATH のため明示設定（cargo / gh / npm / node を通す）
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
# Node.js バージョンマネージャの標準所在を補う（Pages デプロイに npm/node が必要。#297）
for _p in "$HOME/.nodebrew/current/bin" "$HOME/.volta/bin" "$HOME/.fnm" "$HOME/n/bin"; do
  [[ -d "$_p" ]] && PATH="$_p:$PATH"
done
export PATH
# 中のビルド（build-app.sh の run_heavy → tako queue）は人や worker の後ろへ low で並ぶ。
# 夜は worker が走っていて待ちが長くなりうるので、待ちの上限は既定の 30 分ではなく 3 時間（#1994）。
# 上の PATH の先頭（~/.cargo/bin）に順番待ちを知らない古い tako が居ても、run_heavy は PATH の後ろと
# .app の同梱 CLI から順番待ちを知る tako を探して並ぶ（#2119。見つからなければ今どおり直に走る）
export TAKO_QUEUE_PRIORITY=low
export TAKO_QUEUE_MAX_WAIT=3h

cd "$(dirname "$0")/.."
REPO_ROOT=$PWD

LABEL="com.takushio.tako-nightly-release"
LOG_DIR="$HOME/.claude-orchestrator/logs"
LOG_FILE="$LOG_DIR/tako-nightly-release.log"
LOCK_DIR="$HOME/.claude-orchestrator/locks/tako-nightly-release.lock"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
DRY_RUN=0

mkdir -p "$LOG_DIR"

log() {
  echo "$(date '+%Y-%m-%d %H:%M:%S') $*" | tee -a "$LOG_FILE"
}

# OS の通知を出し、出したこと・出せなかったことをログに残す（#3154。旧版は osascript の失敗を捨て、
# 呼んだことも書かなかったので、39 晩ぶんの通知が届いていたかを後から確かめられなかった）。
# osascript が成功しても画面に出たとは限らない（集中モードでは後回しになる）。**見逃されて困る知らせは
# 通知だけに頼らない**（mod の検査は tako todo へも載せる = mod_check_todo）。
# ログに書くのは見出し（「: 」の前）だけ。中身は呼び出し元が直前の行に書いている。全文を書くと
# 「完了: v0.8.41」のような結果の行が 2 本になり、ログを grep で読む側が数え違える
notify() {
  local head="${1%%: *}" err="" rc=0
  err=$(osascript -e "display notification \"$1\" with title \"tako 夜間リリース\"" 2>&1) || rc=$?
  if [[ $rc -eq 0 ]]; then
    log "通知を出した（集中モード等で画面に出ないことがある）: ${head}"
  else
    log "WARN: 通知を出せない（osascript が exit ${rc}: ${err%%$'\n'*}）: ${head}"
  fi
  return 0
}

# 次回バージョン予約の正本（#1005。読み書き・検証・版種判定）と、set -e と EXIT trap の
# 併用で終了コードが 0 に化けるのを塞ぐ番人（#1864）と、CHANGELOG へ版の節を挿す正本（#1593）
for _lib in nightly-reserve.sh exit-guard.sh changelog.sh; do
  if [[ ! -f "$REPO_ROOT/scripts/lib/$_lib" ]]; then
    log "ERROR: scripts/lib/${_lib} が見つからない（${REPO_ROOT}）。リポジトリが不完全"
    notify "失敗: ${_lib} が見つからない"
    exit 1
  fi
done
# shellcheck source=lib/nightly-reserve.sh
source "$REPO_ROOT/scripts/lib/nightly-reserve.sh"
# shellcheck source=lib/exit-guard.sh
source "$REPO_ROOT/scripts/lib/exit-guard.sh"
# shellcheck source=lib/changelog.sh
source "$REPO_ROOT/scripts/lib/changelog.sh"

# ---- 次回バージョン予約の CLI（#1005）--------------------------------------

# 予約時点の「現行」は最新の v* タグ（オフラインで引ける・実際に出た版）。
# ローカルの取得状況次第で古いことがあるが、**発火時に origin/main の Cargo.toml で
# 再検証する**ので、抜けた予約はその場で無視される（二段の検証）
released_version() {
  local tag
  tag=$(git -C "$REPO_ROOT" tag --list 'v*' --sort=-v:refname 2>/dev/null | head -1 || true)
  printf '%s' "${tag#v}"
}

show_reservation() {
  local reserved current reason kind
  reserved=$(nightly_reserve_read)
  current=$(released_version)
  if [[ -z "$reserved" ]]; then
    echo "予約: なし（次回は patch bump: ${current:-?} → $(nightly_patch_bump "${current:-0.0.0}")）"
  elif reason=$(nightly_reserve_reject_reason "$reserved" "$current" "$REPO_ROOT"); then
    kind=$(nightly_bump_kind "$current" "$reserved")
    echo "予約: ${reserved}（現行 ${current} → v${reserved}・$(nightly_bump_label_ja "${kind}")繰り上げ）"
  else
    echo "予約: ${reserved}（**無効**: ${reason} → 次回は予約を無視して patch bump）"
  fi
  echo "予約ファイル: $(nightly_reserve_file)"
  echo "操作: --reserve <X.Y.Z> で予約 / --unreserve で取消"
  warn_reserve_on_check_role
}

reserve_version() {
  local version="$1"
  local current reason kind
  current=$(released_version)
  if ! reason=$(nightly_reserve_reject_reason "$version" "$current" "$REPO_ROOT"); then
    echo "ERROR: 予約できない: ${reason}" >&2
    echo "  安定版の semver（X.Y.Z）で、現行 ${current} より大きく、タグが未存在の版数を指定してください" >&2
    exit 2
  fi
  kind=$(nightly_bump_kind "$current" "$version")
  nightly_reserve_write "$version" "現行 ${current} からの$(nightly_bump_label_ja "${kind}")繰り上げ"
  echo "予約しました: ${version}（現行 ${current} → 次回の夜間リリースは v${version}・$(nightly_bump_label_ja "${kind}")繰り上げ）"
  echo "予約ファイル: $(nightly_reserve_file)"
  echo "取消: scripts/nightly-release.sh --unreserve"
  warn_reserve_on_check_role
}

unreserve_version() {
  local reserved
  reserved=$(nightly_reserve_read)
  nightly_reserve_clear
  if [[ -n "$reserved" ]]; then
    echo "予約を取消しました: ${reserved}（次回は patch bump）"
  else
    echo "予約はありません（変更なし）"
  fi
}

# ---- 夜間の役（#2252）------------------------------------------------------
# 夜間を 2 台で回すとき、リリースを出すのは 1 台だけにする。2026-10-17 に手元の Mac と旧 Mac の
# 2 台が同じ時刻に同じ版をビルドしていると分かった（遅れた側は「ビルド中に origin/main が進んだ」で
# 毎朝ビルドぶんを捨て、同じタグを取り合う競りもありうる）。リリースしない側は「検査だけ」の役にして、
# その PC の claude と仮想ディスプレイが要る mod の検査（#1892）と footprint の見張り（#2023）だけを回す。
#   - full（既定）: 全部。**何も設定しない 1 台の利用者は今までどおり**（ゼロコンフィグ）
#   - check: 検査だけ。変更検知・版数・ビルド・push・タグ・GitHub Release・予約の消費をしない
# 役は予約と同じくリポジトリの外の状態ファイル 1 か所に持つ（PC ごとの設定・worktree を dirty に
# しない・--install-launchd で plist を作り直しても消えない・launchctl の読み直しが要らない）
nightly_role_file() {
  printf '%s\n' "${HOME}/.claude-orchestrator/state/tako-nightly-role"
}

# 設定値を読む（無ければ何も出さない）。書式は予約ファイルと同じ（# から行末はコメント・最初の非空行）
nightly_role_read() {
  local file
  file=$(nightly_role_file)
  [[ -f "$file" ]] || return 0
  awk '{ gsub(/\r/, ""); sub(/#.*/, ""); gsub(/^[ \t]+|[ \t]+$/, ""); if ($0 != "") { print; exit } }' "$file"
}

nightly_role_label() {
  case "$1" in
    check) echo "検査だけ（mod の検査と footprint の見張りだけを回し、ビルド・push・タグ・GitHub Release はしない）" ;;
    *) echo "全部（リリースと、mod の検査・footprint の見張り）" ;;
  esac
}

show_role() {
  local role
  role=$(nightly_role_read)
  case "$role" in
    "") echo "役: $(nightly_role_label full)。既定" ;;
    check) echo "役: $(nightly_role_label check)" ;;
    *) echo "役: **無効な値** ${role} → 夜間は既定の全部で回る" ;;
  esac
  echo "役の設定ファイル: $(nightly_role_file)"
  echo "操作: --role check で検査だけ / --role full で既定（全部）へ戻す"
}

set_role() {
  local role="$1" file tmp
  file=$(nightly_role_file)
  case "$role" in
    check)
      mkdir -p "$(dirname "$file")"
      tmp="${file}.tmp.$$"
      {
        echo "# tako 夜間リリース: この PC の夜間の役（#2252）"
        echo "# 設定日時: $(date '+%Y-%m-%d %H:%M:%S')"
        echo "# 既定（全部）へ戻す: scripts/nightly-release.sh --role full"
        echo "check"
      } > "$tmp"
      mv "$tmp" "$file"
      ;;
    # 既定へ戻す = ファイルを消す（何も設定していない 1 台と同じ状態にする）
    full) rm -f "$file" ;;
    *)
      echo "ERROR: 役は check（検査だけ）か full（全部）: ${role}" >&2
      exit 2
      ;;
  esac
  echo "役を設定しました: $(nightly_role_label "$role")"
  echo "次の夜間（毎日 5:00）から効く。確認: scripts/nightly-release.sh --role"
}

# 予約はリリースする PC の夜間だけが読む（置き場は PC ごと）。検査だけの PC で打っても使われない
warn_reserve_on_check_role() {
  if [[ "$(nightly_role_read)" == check ]]; then
    echo "注意: この PC の夜間は検査だけの役（--role）なので、ここの予約は使われない。予約はリリースする PC で打つ"
  fi
  return 0
}

# ---- launchd 登録 / 解除 ------------------------------------------------

# worktree 検出: 一時 worktree なら本体リポのパスを返す（#205 再発防止）
resolve_main_repo() {
  local git_dir git_common_dir
  git_dir=$(git rev-parse --git-dir 2>/dev/null) || { echo "$REPO_ROOT"; return; }
  git_common_dir=$(git rev-parse --git-common-dir 2>/dev/null) || { echo "$REPO_ROOT"; return; }
  [[ "$git_dir" = /* ]] || git_dir="$REPO_ROOT/$git_dir"
  [[ "$git_common_dir" = /* ]] || git_common_dir="$REPO_ROOT/$git_common_dir"
  git_dir=$(cd "$git_dir" && pwd -P)
  git_common_dir=$(cd "$git_common_dir" && pwd -P)
  if [[ "$git_dir" != "$git_common_dir" ]]; then
    dirname "$git_common_dir"
  else
    echo "$REPO_ROOT"
  fi
}

install_launchd() {
  local install_root
  install_root=$(resolve_main_repo)

  if [[ "$install_root" != "$REPO_ROOT" ]]; then
    if [[ ! -x "$install_root/scripts/nightly-release.sh" ]]; then
      echo "ERROR: 一時 worktree から実行されましたが、本体リポ ($install_root) に scripts/nightly-release.sh が見つかりません" >&2
      exit 1
    fi
    echo "NOTE: 一時 worktree を検出。本体リポのパスで登録します: $install_root"
  fi

  mkdir -p "$(dirname "$PLIST")"
  cat > "$PLIST" <<PLIST_END
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>$LABEL</string>
	<key>ProgramArguments</key>
	<array>
		<string>/bin/bash</string>
		<string>$install_root/scripts/nightly-release.sh</string>
	</array>
	<key>StartCalendarInterval</key>
	<dict>
		<key>Hour</key>
		<integer>5</integer>
		<key>Minute</key>
		<integer>0</integer>
	</dict>
	<key>WorkingDirectory</key>
	<string>$install_root</string>
	<key>StandardOutPath</key>
	<string>$LOG_DIR/launchd-tako-nightly-release.log</string>
	<key>StandardErrorPath</key>
	<string>$LOG_DIR/launchd-tako-nightly-release.log</string>
	<key>EnvironmentVariables</key>
	<dict>
		<key>HOME</key>
		<string>$HOME</string>
	</dict>
</dict>
</plist>
PLIST_END
  launchctl unload "$PLIST" 2>/dev/null || true
  launchctl load "$PLIST"
  echo "登録完了: ${LABEL}（毎日 5:00、対象リポ: ${install_root}）"
  echo "確認: launchctl list | grep tako-nightly"
  # 役は plist ではなく状態ファイルに持つので、作り直しても変わらない（#2252）
  echo "この PC の役: $(nightly_role_label "$(nightly_role_read)")（変更: scripts/nightly-release.sh --role）"
}

uninstall_launchd() {
  launchctl unload "$PLIST" 2>/dev/null || true
  rm -f "$PLIST"
  echo "解除完了: $LABEL"
}

ARG_HINT="--dry-run / --reserve [<X.Y.Z>] / --unreserve / --role [check|full] / --install-launchd / --uninstall-launchd"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run)            DRY_RUN=1; shift ;;
    --install-launchd)    install_launchd; exit 0 ;;
    --uninstall-launchd)  uninstall_launchd; exit 0 ;;
    # 引数なしで現在値（#322 の「最も簡単なコマンド」原則）
    --reserve)
      shift
      if [[ $# -gt 0 && "$1" != --* ]]; then
        reserve_version "$1"
      else
        show_reservation
      fi
      exit 0
      ;;
    --unreserve)          unreserve_version; exit 0 ;;
    # 引数なしで現在値（--reserve と同じ形）
    --role)
      shift
      if [[ $# -gt 0 && "$1" != --* ]]; then
        set_role "$1"
      else
        show_role
      fi
      exit 0
      ;;
    *) echo "不明な引数: ${1}（${ARG_HINT}）" >&2; exit 2 ;;
  esac
done

# ---- パス妥当性チェック（#205: worktree 撤去で launchd 参照先が消失した場合の早期検出）
if [[ ! -f "$REPO_ROOT/scripts/nightly-release.sh" ]]; then
  log "ERROR: スクリプトパスが無効 ($REPO_ROOT/scripts/nightly-release.sh)。launchd の参照先が消えた可能性。本体リポから --install-launchd を再実行してください"
  notify "失敗: スクリプトパスが無効"
  exit 1
fi
if ! git -C "$REPO_ROOT" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  log "ERROR: 有効な git リポジトリではない ($REPO_ROOT)。本体リポから --install-launchd を再実行してください"
  notify "失敗: git リポジトリが無効"
  exit 1
fi

# ---- この PC の役（#2252）---------------------------------------------------
NIGHTLY_ROLE=$(nightly_role_read)
case "$NIGHTLY_ROLE" in
  "" | full) NIGHTLY_ROLE=full ;;
  check) ;;
  *)
    # 手で書き壊した値。止めずに既定（全部）で回し、気づけるよう知らせる。全部へ倒しても、
    # リリースする PC が先に出していれば push の前の先端の照合で何も作らずに中止する（害はビルドの負荷だけ）
    log "WARN: 夜間の役の値が読めない（${NIGHTLY_ROLE}）。既定の全部で回す（設定: $(nightly_role_file)。直すのは scripts/nightly-release.sh --role check か --role full）"
    notify "役の値が読めない: 既定の全部で回す"
    NIGHTLY_ROLE=full
    ;;
esac

# ---- 前提チェック --------------------------------------------------------

if [[ "$(uname)" != "Darwin" ]]; then
  log "SKIP: macOS 専用（バイナリビルドが不能）"
  exit 0
fi
for tool in git gh cargo; do
  if ! command -v "$tool" >/dev/null; then
    log "ERROR: $tool が見つからない（PATH: ${PATH}）"
    notify "失敗: $tool が見つからない"
    exit 1
  fi
done

# ---- 後始末（成功・失敗・シグナルのいずれでも必ず通る）---------------------
# リリース用 worktree の撤去とロックの解放をここ 1 箇所に集約する。#1136 の
# 「終わったのに共有ツリーが detached」「未 push のコミットが残る」は、
# 途中で死んだときに戻す経路が無かったことが原因なので、戻す責任を trap へ寄せる

HELD_LOCKS=()
WORKTREE=""
WORKTREE_PARENT=""
HEAD_REF_AT_START=""
# 共有ツリーの main の追従を、この実行で判断し終えたか（#2262 の戻した夜 / #2264 の毎晩で 1 度だけ）
MAIN_FOLLOW_TRIED=0
# ロックを取った（= この実行が夜間の本体になった）後だけ 1 にする。多重起動で抜ける・dry-run・
# シグナルで中止した実行からは見張りを回さない（#2023）
FOOTPRINT_WATCH_ARMED=0

cleanup_worktree() {
  # cwd が worktree の中だと remove が転ぶことがあるので先に出る
  cd "$REPO_ROOT" 2>/dev/null || true
  if [[ -n "$WORKTREE" ]]; then
    git -C "$REPO_ROOT" worktree remove --force "$WORKTREE" >/dev/null 2>&1 || true
    git -C "$REPO_ROOT" worktree prune >/dev/null 2>&1 || true
  fi
  [[ -n "$WORKTREE_PARENT" ]] && rm -rf "$WORKTREE_PARENT"
  return 0
}

release_locks() {
  local d
  for d in "${HELD_LOCKS[@]:-}"; do
    [[ -n "$d" ]] && rm -rf "$d"
  done
  return 0
}

# 共有ツリーの HEAD がブランチのまま終わる、が #1136 の不変条件。
# 「入ったときは branch だったのに出るときは detached」だけを違反として報告する
# （最初から detached だったものは人間の作業かもしれないので黙って通す）
check_shared_tree_invariant() {
  [[ -n "$HEAD_REF_AT_START" ]] || return 0
  if ! git -C "$REPO_ROOT" symbolic-ref --quiet HEAD >/dev/null 2>&1; then
    log "ERROR: 共有ツリーを detached HEAD のまま終了しようとしている（#1136 の不変条件違反）: ${REPO_ROOT}"
    log "  復旧: git -C ${REPO_ROOT} checkout ${HEAD_REF_AT_START}"
  fi
  return 0
}

# ---- footprint の回帰の見張り（#2023）------------------------------------------
# #814 で本番 129 MB まで削ったものが 2 か月で 400〜835 MB に戻り、誰も気づけなかった。
# 毎晩 origin/main を同じ条件で測り（scripts/measure-footprint-2011.sh の std・tako-vd の上だけ）、
# 直近の中央値より悪化したら tako todo へ載せる（本体は scripts/nightly-footprint-watch.sh）。
#   - **リリースを遅らせない**: EXIT trap の最後（worktree の撤去とロックの解放の後）で回す。
#     リリースの成否・タグ・通知はすべて済んでいる
#   - **終了コードを変えない**: 別プロセスで回し、何が起きても `|| true` で受ける（番人
#     tako_exit_trap が trap の前に決めた終了コードで抜ける）。蓋閉じで tako-vd が起きない夜・
#     時間切れ・計測の失敗は見張り側が「未実測」として 1 行残して抜ける（起票しない）
#   - **リリースの有無に依らず毎晩**: 変更なし / dirty / 手動リリース進行中で抜けた夜も回す
#     （同じコミットを描画ありで測り済みなら見張り側が数秒で飛ばす）
#   - 止めるときは TAKO_NIGHTLY_FOOTPRINT=0（launchd の env か手動実行で）
run_footprint_watch() {
  [[ "$FOOTPRINT_WATCH_ARMED" == 1 ]] || return 0
  FOOTPRINT_WATCH_ARMED=0
  case "${TAKO_NIGHTLY_FOOTPRINT:-1}" in
    0 | off | false)
      log "footprint: 見張りは止めてある（TAKO_NIGHTLY_FOOTPRINT=${TAKO_NIGHTLY_FOOTPRINT}）"
      return 0
      ;;
  esac
  local script="$REPO_ROOT/scripts/nightly-footprint-watch.sh" rc=0 line
  if [[ ! -f "$script" ]]; then
    log "footprint: scripts/nightly-footprint-watch.sh が無いので見張りを飛ばす"
    return 0
  fi
  log "footprint: 回帰の見張りを始める（リリースの成否・終了コードには関わらない）"
  # 1 行ずつ時刻つきでログへ流す（計測は数分かかるので、終わってからまとめて書かない）
  /bin/bash "$script" < /dev/null 2>&1 | while IFS= read -r line; do log "  footprint: ${line}"; done || rc=$?
  log "footprint: 見張りの終了コード ${rc}（0 = 判定済み / 3 = 未実測 / 1 = 失敗。夜間リリースの終了コードは変えない）"
  return 0
}

# EXIT trap は tako_exit_trap で張る。launchd は /bin/bash（3.2）で起動するので、素の trap だと
# 途中で未定義の変数などを踏んで死んでも exit 0 になり、夜間リリースが黙って成功扱いになる。
# 成功で抜ける所はすべて tako_exit 0 を通す（印の無い 0 は番人が 1 にする。#1864）
cleanup_all() {
  if [[ "${TAKO_EXIT_GUARD_TRIPPED:-0}" == 1 ]]; then
    log "ERROR: 夜間リリースが途中で止まった（終了コード 0 のまま抜けかけたので 1 にした。直前のエラー行は stderr = launchd 経由なら ${LOG_DIR}/launchd-tako-nightly-release.log）"
    notify "失敗: 途中で止まった（ログを見る）"
  fi
  cleanup_worktree
  check_shared_tree_invariant
  release_locks
  # 後始末とロックの解放が済んでから（= リリースを遅らせない）。結果は終了コードに混ぜない（#2023）
  run_footprint_watch || true
}
tako_exit_trap 'cleanup_all' "夜間リリース"
trap 'FOOTPRINT_WATCH_ARMED=0; log "ABORT: シグナルを受けたのでリリースを中止する（残骸は片付ける）"; exit 130' INT TERM

# ---- 多重起動ロック --------------------------------------------------------
# mkdir はアトミック。stale ロック（前回実行の異常死）は記録 PID の生存で判定する。
# **2 つの粒度で取る（#1136）**: HOME 単位（従来）に加えてリポジトリ単位。
# 2026-09-04 の v0.8.5 は、この HOME のログにもロックにも痕跡を残さないもう 1 つの
# 実行と 2 秒差で並走して同じ版のリリースコミットを 2 本作った（tree は完全同一・
# 負けた側は push 拒否で detached のまま放置）。リポジトリ側のロックは $HOME に
# 依らず「同じ作業リポで 2 つ走らせない」を担保する

acquire_lock() {
  local dir="$1" label="$2" old_pid="" i
  mkdir -p "$(dirname "$dir")"
  if ! mkdir "$dir" 2>/dev/null; then
    # 勝った側が pid を書き終える前に覗くと空に見える（mkdir と pid 書き込みの間の窓）。
    # 空 = stale と即断すると両方が走ってしまうので、少し待って読み直す
    for i in 1 2 3 4 5; do
      old_pid=$(cat "$dir/pid" 2>/dev/null || echo "")
      [[ -n "$old_pid" ]] && break
      sleep 0.2
    done
    if [[ -n "$old_pid" ]] && kill -0 "$old_pid" 2>/dev/null; then
      log "SKIP: 多重起動（${label}のロックを保持中の PID: ${old_pid}）"
      return 1
    fi
    log "WARN: stale ロックを回収（${label} / 旧 PID: ${old_pid:-不明}）"
    rm -rf "$dir"
    mkdir "$dir"
  fi
  echo $$ > "$dir/pid"
  HELD_LOCKS[${#HELD_LOCKS[@]}]="$dir"
  return 0
}

GIT_COMMON_DIR=$(git -C "$REPO_ROOT" rev-parse --git-common-dir)
[[ "$GIT_COMMON_DIR" = /* ]] || GIT_COMMON_DIR="$REPO_ROOT/$GIT_COMMON_DIR"
REPO_LOCK_DIR="$GIT_COMMON_DIR/tako-nightly-release.lock"

acquire_lock "$REPO_LOCK_DIR" "リポジトリ単位" || tako_exit 0
acquire_lock "$LOCK_DIR" "HOME 単位" || tako_exit 0
# ここから先で抜ける実行（リリースした / 変更なし / dirty / 失敗）はすべて最後に見張りを回す。
# dry-run は「何も変更しない」なので回さない（#2023）
[[ $DRY_RUN -eq 1 ]] || FOOTPRINT_WATCH_ARMED=1

# ---- 共有ツリーに残った detached HEAD を戻す（#1136 の後始末）---------------
# 旧版が残していった detached（先端が夜間リリースのコミット・かつ clean）だけを
# main へ戻す。人間が意図して detach している場合まで動かさないよう条件を絞る。
# --dry-run でも戻す（残骸の後始末は判定の前提）ので、続く main の追従（#2262）も同じく行う

# 戻した main を origin/main へ追従させる（#2262）。launchd が翌夜に読むのは共有ツリーの
# nightly-release.sh なので、戻した先のローカル main が古いと翌夜はその古い版の夜間が走る。
# 旧 Mac ではローカル main が 2026-08-14 で止まっていて（origin/main より約 690 コミット古い）、
# 古い版（共有ツリーをその場で detach してリリースする #1136 より前の版）と新しい版が 1 日おきに
# 入れ替わり、mod の検査（#1892）も footprint の見張り（#2023）も一度も回っていなかった。
# 戻し先を origin/main にする（`checkout -B main origin/main` / detach）のではなく fast-forward に
# 限るのは、#1136 の理由を壊さないため:
#   - HEAD はブランチ main のまま（master / worker の `git pull --ff-only` はそのまま通る）
#   - main のコミットを書き換えも捨てもしない（独自のコミットがあれば触らず WARN と通知）
#   - 共有ツリーにコミットを作らない（未 push のリリースコミットを残す経路を作らない）
# A/B は TAKO_2262_LEGACY=1（追従しない = 修正前。launchd の env には入らない）
# 引数 dry は動かさずに「追従させるか」だけをログへ出す（毎晩の追従を --dry-run で見るとき。#2264）
follow_origin_main() {
  local mode="${1:-apply}"
  # 1 回の実行で 1 度だけ判断する（戻した夜は毎晩の追従 = #2264 で同じ判断と fetch を繰り返さない）
  MAIN_FOLLOW_TRIED=1
  [[ "${TAKO_2262_LEGACY:-0}" == 1 ]] && return 0
  local behind ahead before after err
  # 比べる先は最新の origin/main。取れなければ手元の origin/main と比べて続ける
  git -C "$REPO_ROOT" fetch origin --quiet 2>/dev/null \
    || log "WARN: git fetch に失敗。手元の origin/main と比べて main の追従を判断する"
  if ! git -C "$REPO_ROOT" rev-parse --verify --quiet refs/remotes/origin/main >/dev/null 2>&1; then
    log "WARN: origin/main が無いので main の追従を飛ばす（${REPO_ROOT}）"
    return 0
  fi
  behind=$(git -C "$REPO_ROOT" rev-list --count main..refs/remotes/origin/main 2>/dev/null || echo 0)
  ahead=$(git -C "$REPO_ROOT" rev-list --count refs/remotes/origin/main..main 2>/dev/null || echo 0)
  # 古くない（同じ / origin/main を含んで先にいる）なら翌夜も新しい版が走るので触らない
  [[ "$behind" -gt 0 ]] || return 0
  if [[ "$ahead" -gt 0 ]]; then
    log "WARN: ローカルの main が origin/main より ${behind} コミット古いが、origin/main に無いコミットが ${ahead} 件あるので追従させない（翌夜はこの main の nightly-release.sh が走る。直すのは ${REPO_ROOT} で main を origin/main と揃える。#2262）"
    notify "main が古いまま: 独自のコミット ${ahead} 件があるので追従させない"
    return 0
  fi
  if [[ "$mode" == dry ]]; then
    log "DRY-RUN: main は origin/main より ${behind} コミット古い。夜間なら fast-forward で追従させる（--dry-run なので動かさない。#2264）"
    return 0
  fi
  before=$(git -C "$REPO_ROOT" rev-parse --short main)
  # 作業ツリーの tracked の変更は無い（呼ぶ前に clean を確かめてある）。untracked が上書きされる
  # ときだけ git が断る。そのときは古い main のまま続ける（今夜のリリースは使い捨ての worktree）
  if err=$(git -C "$REPO_ROOT" merge --ff-only --quiet refs/remotes/origin/main 2>&1); then
    after=$(git -C "$REPO_ROOT" rev-parse --short main)
    log "main を origin/main へ追従させた（${before} → ${after}・${behind} コミット。翌夜も新しい版の夜間が走る。#2262）"
  else
    log "WARN: main を origin/main へ追従させられなかった（${behind} コミット古いまま。翌夜はこの main の nightly-release.sh が走る。#2262）: $(printf '%s\n' "$err" | head -1)"
    notify "main が古いまま: origin/main へ追従させられなかった"
  fi
  return 0
}

restore_detached_head() {
  git -C "$REPO_ROOT" symbolic-ref --quiet HEAD >/dev/null 2>&1 && return 0
  local subject
  subject=$(git -C "$REPO_ROOT" log -1 --format=%s 2>/dev/null || echo "")
  case "$subject" in
    '[リリース] v'*) ;;
    *) return 0 ;;
  esac
  [[ -z "$(git -C "$REPO_ROOT" status --porcelain --untracked-files=no)" ]] || return 0
  git -C "$REPO_ROOT" rev-parse --verify --quiet main >/dev/null 2>&1 || return 0
  log "WARN: 共有ツリーが detached HEAD（$(git -C "$REPO_ROOT" rev-parse --short HEAD) / ${subject}）。main へ戻す（#1136 の残骸）"
  # 別 worktree が main を掴んでいると checkout は失敗する。そこで死なせない
  if git -C "$REPO_ROOT" checkout --quiet main; then
    follow_origin_main
  else
    log "WARN: main へ戻せなかった（別 worktree が main を掴んでいる可能性）: ${REPO_ROOT}"
  fi
  return 0
}
restore_detached_head

# ---- 共有ツリーの main を毎晩 origin/main へ追従させる（#2264。リリースする役だけ）------
# #2262 は戻した夜だけ追従させていた。共有ツリーを誰も pull しない常駐機（旧 Mac）では、その後の
# 共有ツリーの main が戻した夜の origin/main で止まり、launchd が読む nightly-release.sh・scripts/lib と、
# 共有ツリーから呼ぶ mod の検査・footprint の見張りの手順が二度と更新されない（#2262 の交互が固定に
# 変わるだけ）。そこでリリースする役（全部 = 既定）の夜間は、共有ツリーがブランチ main・clean のとき毎晩
# follow_origin_main を通す（fast-forward できるときだけ。独自のコミット・untracked の上書きは触らず
# WARN と通知）。mod の検査より前に置くので、その夜の検査から新しい手順で回る。
#   - 検査だけの役（--role check）は追従させない: その PC は master が pull するので古くならず、5:00 に
#     共有ツリーが書き換わって master のビルドと混ざる余地も避ける。#2262 の「戻した夜の追従」は #1136 の
#     残骸の後始末なので役に依らず行う（戻すだけだと翌夜は古い main の夜間 = --role を知らない版が走りうる）
#   - dirty（人の作業中。後段の SKIP が知らせる）・main 以外のブランチ・detached は触らない
#   - --dry-run は動かさず、追従させるかどうかだけをログへ出す
# A/B は TAKO_2264_LEGACY=1（戻した夜だけ追従 = 修正前。launchd の env には入らない）
follow_main_nightly() {
  [[ "$NIGHTLY_ROLE" == full ]] || return 0
  [[ "${TAKO_2264_LEGACY:-0}" == 1 ]] && return 0
  [[ "$MAIN_FOLLOW_TRIED" == 1 ]] && return 0
  local branch
  branch=$(git -C "$REPO_ROOT" symbolic-ref --quiet --short HEAD 2>/dev/null || echo "")
  if [[ "$branch" != main ]]; then
    if [[ -n "$branch" ]]; then
      log "共有ツリーはブランチ ${branch}（main ではない）なので main の追従はしない（#2264）"
    fi
    return 0
  fi
  [[ -z "$(git -C "$REPO_ROOT" status --porcelain --untracked-files=no)" ]] || return 0
  if [[ $DRY_RUN -eq 1 ]]; then
    follow_origin_main dry
  else
    follow_origin_main
  fi
  return 0
}
follow_main_nightly
HEAD_REF_AT_START=$(git -C "$REPO_ROOT" symbolic-ref --quiet --short HEAD 2>/dev/null || echo "")

# ---- tako mod の検査（#1892）------------------------------------------------
# Claude Code の更新で mod（crates/tako-core/claude-mod）が読まれなくなったことに気づくため、
# origin/main の mod を `claude plugin validate --strict` / `claude plugin test` へ毎晩かける
# （本体は scripts/check-claude-mod.sh。使い捨ての設定 dir で回し、利用者の設定には触らない）。
# 壊すのは tako の変更より Claude Code の更新なので、**リリースの有無に依らず毎晩**回す
# （変更なし / dirty / 手動リリース進行中で抜ける前に置く）。
# **結果でリリースを止めない**（落ちても通知とログを出して先へ進む）:
#   - 配布済みの版も同じ mod を持つので、止めても利用者は守れず、無関係な修正の配布だけが止まる
#   - mod が読まれなくても tako は画面の読み取りへ落ちるだけで壊れない（設計書 §6）
#   - 更新を tako が制御できない外部の CLI の揺れで、夜間リリースが止まる形にしない
# 遅らせるのは実測 1〜2 秒。claude が固まっても各段の上限（既定 60 秒）で打ち切る

# 検査の結果を tako todo（人がやること）の 1 件へ反映する（#3154。39 晩続けて不合格だったのに、
# 知らせる道が朝 5 時の通知だけで誰も気づけなかった）。載せる・書き換える・閉じられた後の扱いは
# scripts/lib/nightly_mod_todo.py が持つ。**どう転んでも夜間リリースは続ける**: 別プロセスで回し、
# tako の 1 回ごとに上限がある。結果のひとこと（「2 晩目・tako todo の u-12」）は MOD_TODO_NOTE へ
MOD_TODO_NOTE=""
mod_check_todo() { # <検査の終了コード> <検査の出力> <検査の前の記録の中身>
  local script="$REPO_ROOT/scripts/lib/nightly_mod_todo.py" state_dir="$HOME/.claude-orchestrator/state"
  local out line rc=0
  if [[ $DRY_RUN -eq 1 ]]; then
    log "DRY-RUN: mod の検査の結果を tako todo へ反映しない（晩数も数えない）"
    return 0
  fi
  if [[ ! -f "$script" ]]; then
    log "WARN: scripts/lib/nightly_mod_todo.py が無いので、mod の検査の結果を tako todo へ反映できない"
    return 0
  fi
  out=$(python3 "$script" --date "$(date '+%Y-%m-%d')" --rc "$1" --prev-record="$3" \
    --record "$state_dir/tako-mod-check" --state "$state_dir/tako-mod-check-todo" \
    --tako "${TAKO_NIGHTLY_TODO_TAKO:-}" <<< "$2" 2>&1) || rc=$?
  while IFS= read -r line; do
    case "$line" in
      "") ;;
      notice=*) MOD_TODO_NOTE="${line#notice=}" ;;
      *) log "  mod: ${line}" ;;
    esac
  done <<< "$out"
  if [[ $rc -ne 0 ]]; then
    log "ERROR: mod の検査の結果を tako todo へ反映できなかった（exit ${rc}）。夜間リリースは続ける"
    MOD_TODO_NOTE="${MOD_TODO_NOTE:-tako todo へ載せられなかった}"
  fi
  return 0
}

run_mod_check() {
  local script="$REPO_ROOT/scripts/check-claude-mod.sh" out rc=0 line summary prev_record
  local record="$HOME/.claude-orchestrator/state/tako-mod-check"
  if [[ ! -f "$script" ]]; then
    log "WARN: scripts/check-claude-mod.sh が無いので mod の検査を飛ばす（${REPO_ROOT}）"
    return 0
  fi
  # 検査するのは origin/main（次に出る版）。取れなくても手元の origin/main で続ける
  git -C "$REPO_ROOT" fetch origin --quiet 2>/dev/null \
    || log "WARN: git fetch に失敗。手元の origin/main の mod で検査する"
  prev_record=$(cat "$record" 2>/dev/null) || prev_record=""
  out=$(/bin/bash "$script" --ref origin/main --record 2>&1) || rc=$?
  while IFS= read -r line; do
    if [[ -n "$line" ]]; then log "  mod: ${line}"; fi
  done <<< "$out"
  summary=$(printf '%s\n' "$out" | sed -n 's/^結果: //p' | tail -1)
  # 通知の本文は AppleScript の文字列へ入るので " を落とす
  case "$rc" in
    0) mod_check_todo "$rc" "$out" "$prev_record" ;;
    3) log "mod の検査は未実測（claude が無い）。夜間リリースは続ける" ;;
    4)
      log "WARN: mod の検査は合格したが、記録（${record}）を書けない（exit 4）。夜間リリースは続ける"
      mod_check_todo "$rc" "$out" "$prev_record"
      notify "mod の検査: ${summary//\"/}"
      ;;
    *)
      if [[ -n "$summary" ]]; then
        log "ERROR: mod の検査が不合格（exit ${rc}）。夜間リリースは止めずに続ける（記録: ${record}）"
      else
        # 結果の行が無い = 検査が途中で止まった（#1969。旧版は本文が空の通知「mod の検査: 」を出していた）
        summary="途中で止まった（exit ${rc}。結果の行が無い = 夜間のログの mod: の行を見る）"
        log "ERROR: mod の検査が${summary}。夜間リリースは止めずに続ける"
      fi
      mod_check_todo "$rc" "$out" "$prev_record"
      # 何晩目かは頭に置く（通知の本文は後ろから切られる）
      notify "${MOD_TODO_NOTE:+（${MOD_TODO_NOTE}）}mod の検査: ${summary//\"/}"
      ;;
  esac
  return 0
}
run_mod_check || log "WARN: mod の検査が途中で失敗した。夜間リリースは続ける"

# ---- 検査だけの役はここまで（#2252）------------------------------------------
# 変更検知・版数・ビルド・push・タグ・GitHub Release・予約の消費へは進まない（dirty の判定も
# リリースの段の一部なので見ない）。footprint の見張りはロックを取った時点で仕掛け済みなので、
# この後の EXIT trap から全部の役と同じ順で回る
if [[ "$NIGHTLY_ROLE" == check ]]; then
  log "役: 検査だけ → リリースの段（ビルド・push・タグ・GitHub Release）は飛ばす（リリースは別の PC の夜間が出す。設定: $(nightly_role_file)）"
  RESERVED=$(nightly_reserve_read)
  if [[ -n "$RESERVED" ]]; then
    log "WARN: この PC に次回バージョンの予約 ${RESERVED} があるが、検査だけの役なので使わない（予約はリリースする PC で打つ）"
  fi
  tako_exit 0
fi

# ---- 次回バージョン予約の読み取り（この時点では消費しない）------------------
# 「リリースに至ったときだけ消費する」ため、以降のスキップ経路では保持したまま抜ける

RESERVED=$(nightly_reserve_read)
RESERVE_KEPT=""
if [[ -n "$RESERVED" ]]; then
  RESERVE_KEPT="（予約 ${RESERVED} は保持）"
  log "予約あり: ${RESERVED}（$(nightly_reserve_file)）"
fi

# ---- 変更検知 --------------------------------------------------------------

# untracked はビルド残骸の可能性が高いので無視し、tracked の変更のみを作業中とみなす。
# 見るのは共有ツリー（install_root）で、リリース作業そのものは別の使い捨て worktree で行う
if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
  log "SKIP: 共有ツリーが dirty（人間の作業中と判断）: ${REPO_ROOT}${RESERVE_KEPT}"
  notify "スキップ: 共有ツリーが dirty"
  tako_exit 0
fi

git fetch origin --tags --quiet

LATEST_TAG=$(git tag --list 'v*' --sort=-v:refname | sed -n 1p)
if [[ -z "$LATEST_TAG" ]]; then
  log "ERROR: v* タグが 1 つも見つからない"
  exit 1
fi

COMMITS=$(git rev-list --count "$LATEST_TAG..origin/main")
if [[ "$COMMITS" -eq 0 ]]; then
  # 予約は消費しない。リリースが 1 回も成立していないので次の夜へ持ち越す（#1005）
  log "SKIP: 変更なし（${LATEST_TAG} == origin/main）${RESERVE_KEPT}"
  tako_exit 0
fi

CUR_VERSION=$(git show origin/main:Cargo.toml | sed -n 's/^version = "\(.*\)"/\1/p' | sed -n 1p)
TAG_VERSION="${LATEST_TAG#v}"
if [[ "$CUR_VERSION" != "$TAG_VERSION" ]]; then
  log "SKIP: Cargo.toml version (${CUR_VERSION}) ≠ 最新タグ (${TAG_VERSION})。手動リリース進行中とみなす${RESERVE_KEPT}"
  notify "スキップ: 手動リリース進行中（${CUR_VERSION}）"
  tako_exit 0
fi

# テスト版バージョン（-test.N 等のプレリリースサフィックス付き）は bump の対象外
if [[ "$CUR_VERSION" == *-* ]]; then
  log "SKIP: プレリリース版 (${CUR_VERSION})。夜間 bump は安定版のみ対象${RESERVE_KEPT}"
  notify "スキップ: プレリリース版（${CUR_VERSION}）"
  tako_exit 0
fi

# ---- 次回バージョンの決定（予約 > 既定の patch bump。#1005）------------------

PATCH_VERSION=$(nightly_patch_bump "$CUR_VERSION")
NEW_VERSION="$PATCH_VERSION"
VERSION_SOURCE="既定の patch bump"
if [[ -n "$RESERVED" ]]; then
  if REJECT=$(nightly_reserve_reject_reason "$RESERVED" "$CUR_VERSION" "$REPO_ROOT"); then
    NEW_VERSION="$RESERVED"
    VERSION_SOURCE="予約（--reserve ${RESERVED}）"
  else
    # 予約は無視して従来どおり patch bump（予約自体はリリース成立時にまとめて消費する）
    log "WARN: 予約 ${RESERVED} は使えないので無視する（${REJECT}）→ 既定の patch bump (${PATCH_VERSION}) で続行"
    notify "予約を無視: ${RESERVED}（${REJECT}）"
    VERSION_SOURCE="既定の patch bump（予約 ${RESERVED} は無効: ${REJECT}）"
  fi
fi
NEW_TAG="v$NEW_VERSION"
BUMP_KIND=$(nightly_bump_kind "$CUR_VERSION" "$NEW_VERSION")
BUMP_JA=$(nightly_bump_label_ja "$BUMP_KIND")
BUMP_EN=$(nightly_bump_label_en "$BUMP_KIND")
TODAY=$(date '+%Y-%m-%d')

log "変更 ${COMMITS} 件（${LATEST_TAG}..origin/main）→ ${NEW_TAG} としてリリースする（${BUMP_KIND} / ${VERSION_SOURCE}）"

if [[ $DRY_RUN -eq 1 ]]; then
  # dry-run は何も変更しない。予約もクリアしない
  log "DRY-RUN: ここで終了（bump: ${CUR_VERSION} → ${NEW_VERSION}、種別: ${BUMP_KIND}、由来: ${VERSION_SOURCE}）"
  if [[ -n "$RESERVED" ]]; then
    log "DRY-RUN: 予約 ${RESERVED} はクリアしない（消費は実リリース時のみ）"
  fi
  log "DRY-RUN: コミット一覧は下記"
  git log --format='  - %s' "$LATEST_TAG..origin/main" | tee -a "$LOG_FILE"
  tako_exit 0
fi

# ---- リリース用の使い捨て worktree（#1136）---------------------------------
# 共有ツリー（install_root）の HEAD は**絶対に動かさない**。checkout / bump /
# commit / build / push はすべてこの worktree の中だけで起き、終了時に trap の
# cleanup_worktree が必ず撤去する。失敗経路のロールバックは「worktree ごと捨てる」
# の 1 手に集約されるので、共有ツリーへ `git reset --hard` を撃つ経路が消える

BASE_TIP=$(git rev-parse origin/main)
WORKTREE_PARENT=$(mktemp -d "${TMPDIR:-/tmp}/tako-nightly-XXXXXX")
WORKTREE="$WORKTREE_PARENT/release"
git worktree add --detach --quiet "$WORKTREE" "$BASE_TIP"

# ビルドキャッシュ（target/）は共有ツリーと共用する。worktree ごとに作り直すと
# 毎晩フルビルドになるため。cargo 自身のロックで直列化されるので同時実行でも壊れない
# （`/target` は .gitignore 済みなので worktree は clean のまま）
if [[ -d "$REPO_ROOT/target" ]]; then
  ln -s "$REPO_ROOT/target" "$WORKTREE/target"
fi

cd "$WORKTREE"
log "リリース worktree: ${WORKTREE}（base: ${BASE_TIP} / 共有ツリーの HEAD は触らない）"

# ---- バージョン bump + CHANGELOG 自動節 -------------------------------------

# Cargo.toml: [workspace.package] の version 行（最初の完全一致行のみ）を書き換え
awk -v old="version = \"$CUR_VERSION\"" -v new="version = \"$NEW_VERSION\"" \
  '!done && $0 == old { print new; done = 1; next } { print }' \
  Cargo.toml > Cargo.toml.tmp && mv Cargo.toml.tmp Cargo.toml

# CHANGELOG.md: 最上段の ## [Unreleased] の直下へ自動生成節を挿し、Unreleased の手書きの項目は
# その節の末尾へ移す（Unreleased は最上段に 1 つのまま。#1593 / scripts/lib/changelog.sh）
SECTION_FILE=$(mktemp)
{
  echo "## [$NEW_VERSION] - $TODAY"
  echo ""
  echo "Nightly ${BUMP_EN} release (automated). Changes since ${LATEST_TAG}:"
  echo "夜間${BUMP_JA}リリース（自動）。${LATEST_TAG} 以降の変更:"
  echo ""
  git log --format='- %s' "$LATEST_TAG..origin/main"
  echo ""
} > "$SECTION_FILE"
changelog_insert_release CHANGELOG.md "$SECTION_FILE"
rm -f "$SECTION_FILE"

# Cargo.lock の workspace メンバー版数を同期
if ! cargo update --workspace --quiet; then
  log "ERROR: cargo update --workspace が失敗。リリースを中止する（worktree ごと破棄する）"
  notify "失敗: Cargo.lock 同期（詳細はログ）"
  exit 1
fi

git add Cargo.toml Cargo.lock CHANGELOG.md
git commit --quiet -m "[リリース] ${NEW_TAG}: 夜間${BUMP_JA}リリース（自動）

${LATEST_TAG} 以降の変更 ${COMMITS} 件を自動リリース。scripts/nightly-release.sh による。
版数の由来: ${VERSION_SOURCE}

$(git log --format='- %s' "$LATEST_TAG..origin/main")"

# ---- ビルド（失敗したらリモートに触れる前に worktree ごと破棄する）----------

log "ビルド開始（release.sh: build + zip）"
if ! "$WORKTREE/scripts/release.sh" >> "$LOG_FILE" 2>&1; then
  log "ERROR: ビルド失敗。リリースを中止する（${NEW_TAG} は作られていない・worktree ごと破棄する）${RESERVE_KEPT}"
  notify "失敗: ビルド（$NEW_TAG は作られていない）"
  exit 1
fi

# ---- push + タグ + GitHub Release -------------------------------------------
# ビルドは 3〜5 分かかる。その間に origin/main が進むと fast-forward できず push が
# 拒否される。旧版はここで set -e により**無言のまま死んでいた**（ロールバックも
# ログも通知もなし）ので、版数だけ使ったリリースコミットが共有ツリーに detached で
# 残り、同じ版が別 SHA でもう 1 本作られていた（#1136）。押し出す前に先端を照合し、
# 動いていたら**何も作らずに中止**する（ビルド済みバイナリは base の中身なので、
# 進んだ先端へタグを付けると配布物とソースが食い違う）

log "ビルド成功 → push + タグ + GitHub Release"
PUSH_ERR="$WORKTREE_PARENT/push.err"

git fetch origin --tags --quiet || true
CUR_TIP=$(git rev-parse origin/main)
if [[ "$CUR_TIP" != "$BASE_TIP" ]]; then
  log "ERROR: ビルド中に origin/main が進んだ（${BASE_TIP} → ${CUR_TIP}）。${NEW_TAG} は作らずに中止する${RESERVE_KEPT}"
  log "  次の夜間実行が新しい先端から作り直す（共有ツリーにもリモートにも残骸は残らない）"
  notify "中止: ビルド中に main が進んだ（${NEW_TAG} は作られていない）"
  exit 1
fi

# 先端が動いていなくても、同じ版のタグが別経路で出ている可能性は残る（並走）。
# ここで気付かずに `git tag -a` へ進むと set -e で無言のまま死ぬので明示的に見る
if git rev-parse --verify --quiet "refs/tags/${NEW_TAG}" >/dev/null 2>&1; then
  log "ERROR: タグ ${NEW_TAG} が既に存在する（別の実行が先に出した）。何も作らずに中止する${RESERVE_KEPT}"
  notify "中止: ${NEW_TAG} は既に存在する"
  exit 1
fi

if ! git push origin HEAD:main --quiet 2>"$PUSH_ERR"; then
  log "ERROR: main への push が拒否された。${NEW_TAG} は作らずに中止する${RESERVE_KEPT}"
  sed 's/^/  /' "$PUSH_ERR" | tee -a "$LOG_FILE"
  notify "中止: push 拒否（${NEW_TAG} は作られていない）"
  exit 1
fi

git tag -a "$NEW_TAG" -m "tako ${NEW_TAG} — 夜間${BUMP_JA}リリース（自動）

$LATEST_TAG 以降の変更:
$(git log --format='- %s' "$LATEST_TAG..HEAD~1")"
# タグの push に失敗したらローカルタグを消す。残すと次の夜が
# 「Cargo.toml version ≠ 最新タグ = 手動リリース進行中」で永久にスキップし続ける
if ! git push origin "$NEW_TAG" --quiet 2>"$PUSH_ERR"; then
  log "ERROR: タグ ${NEW_TAG} の push に失敗。ローカルタグを消して中止する（main は push 済み）"
  sed 's/^/  /' "$PUSH_ERR" | tee -a "$LOG_FILE"
  git tag -d "$NEW_TAG" >/dev/null 2>&1 || true
  notify "失敗: タグ push（${NEW_TAG}）"
  exit 1
fi

# 予約は「次の 1 回」ぶん。**版数が確定した（タグを push した）時点で消費**する。
# ここへ到達しなかった場合（スキップ / ビルド失敗 / dry-run）は予約を保持する（#1005）
if [[ -n "$RESERVED" ]]; then
  nightly_reserve_clear
  log "予約 ${RESERVED} を消費した（予約ファイルをクリア。次回からは patch bump）"
fi

# 夜間リリースはテスト版（prerelease）として配布する（#403）。
# release.sh は Windows 配布物（tag push で起動する GitHub Actions）を待ってから
# ノートを作り直す。終了コードは 0 = 両 OS 揃った / 3 = 片肺 / それ以外 = 作成失敗（#965）
RELEASE_RC=0
"$WORKTREE/scripts/release.sh" --skip-build --test >> "$LOG_FILE" 2>&1 || RELEASE_RC=$?

RELEASE_URL="https://github.com/takushio2525/tako/releases/tag/${NEW_TAG}"
case "$RELEASE_RC" in
  0)
    log "完了: ${NEW_TAG}（テスト版・両 OS の配布物あり、${COMMITS} 件、${BUMP_KIND}、${RELEASE_URL}）"
    notify "テスト版リリース完了: ${NEW_TAG}（${COMMITS} 件、mac/win 両方）"
    ;;
  3)
    # Release 自体は macOS 版で成立している。ロールバックはしない（tag も push 済み）
    log "WARN: ${NEW_TAG} は片肺リリース（Windows 配布物が未添付）。${RELEASE_URL}"
    log "  確認: gh run list --workflow release-windows.yml"
    log "  回収: gh run download <run-id> → gh release upload ${NEW_TAG} <file> --clobber"
    log "  実機で作る場合: pwsh -File installer/windows/release-windows.ps1 -Tag ${NEW_TAG} -Upload"
    log "  添付後: scripts/release.sh --update-notes ${NEW_TAG}"
    notify "片肺リリース: ${NEW_TAG}（Windows 版が未添付・要対応）"
    exit 1
    ;;
  *)
    log "ERROR: GitHub Release 作成に失敗（exit ${RELEASE_RC}、tag $NEW_TAG は push 済み）。手動リカバリ: scripts/release.sh --skip-build --test"
    notify "失敗: Release 作成（tag は push 済み、要手動リカバリ）"
    exit 1
    ;;
esac
tako_exit 0
