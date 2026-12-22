#!/usr/bin/env bash
# test-nightly-mod-check-1892.sh — 夜間リリースの「tako mod の検査」のモックテスト（#1892）
#
# 一時ディレクトリに「origin（bare）+ 作業リポ（mod 入り）」を作り、実物の nightly-release.sh と
# check-claude-mod.sh を **launchd と同じ /bin/bash（3.2）・同じ env（HOME だけ）で**走らせる。
# 本番には一切触らない:
#   - HOME を一時ディレクトリへ差し替える（ログ・ロック・検査の記録が隔離される）
#   - claude はスタブ（hooks/hooks.json が名指すモジュールが無ければ落ちる = 実物の
#     `claude plugin validate` / `test` の path-not-found と同じ判定。版・固まる・落ちるを切り替える）
#   - release.sh / gh / cargo はスタブ、osascript は通知の本文を記録するだけ
#   - tako は一覧を一時 dir のファイルに持つ代役（TAKO_NIGHTLY_TODO_TAKO で渡す）。渡し忘れても本物の
#     tako todo へ書かないよう TAKO_ISOLATED=1 も渡す（本物の CLI は置き場の指定が無い隔離を断る）
#   - push 先は一時ディレクトリの bare リポ（ネットワークに出ない）
#
# 見るもの（Issue #1892 の受け入れ条件）:
#   Test 0  assert の自己検査（#1933）: パイプの容量を超える出力の先頭近くにある文字列を取りこぼさない
#   Test 1  正常な mod → 合格・通知なし・claude の版を記録・リリースの判定へ進む（A）
#   Test 2  壊れた登録を注入 → 不合格・通知が出る・リリースの判定へ進む（B）→ 戻すと合格（A/B）
#   Test 3  Claude Code の更新で落ちた → 前回合格の版と比べて「更新で壊れた」と言う
#   Test 4  claude が無い → 未実測と出して飛ばす・通知しない・夜間リリースは止まらない
#   Test 5  validate / --version が固まる → 上限で打ち切って通知・子プロセスを残さない
#   Test 6  実走: mod の検査が落ちてもリリースはタグ + Release まで進む（止めない判断）
#   Test 7  変更が無い夜も検査は回る（Claude Code の更新は tako の変更と無関係に来る）
#   Test 8  check-claude-mod.sh 単体の終了コード（記録しない既定・ref が無い・mod が無い）
#   Test 9  利用者の Claude Code の設定に触らない（設定 dir は使い捨て・mtime が前後で一致）
#   Test 10 実物の claude（あれば）: 本物の mod で合格・壊れた写しで不合格・設定に触らない
#           （HOME と利用者の設定 dir は砂場に作る = 並走中の Claude Code の書き込みで揺れない。#1969。
#           claude が無い CI では「未実測」と出して飛ばす）
#   Test 11 文言一致の自己検査（#1903）: validate / test の注記の文言が変わったら落ちる
#   Test 12 skills-dir（#1959）: setup が置く skills/tako が tako@skills-dir として読まれなくなったら落ちる
#   Test 13 記録が読めない / 書けない・検査が途中で止まる（#1969）: 結果の行に理由が出て、通知の本文が空にならない
#   Test 14 不合格が tako todo の 1 件になる（#3154）: 続く晩は同じ 1 件の晩数が進む・顔ぶれの変化が載る・
#           合格で「合格に戻った」へ書き換えて状態を消す・また落ちたら 1 晩目として載る・名前は全部ログに残る
#   Test 15 人が閉じた後も落ち続ける（#3154）: 7 晩目か、新しい項目が落ちた晩にだけ載せ直す
#   Test 16 tako todo へ載せられない晩（#3154）: 夜間リリースは止まらず、次の晩に正しい晩数で載る
#   Test 17 状態が無い・空・壊れている・古い形（#3154）: 夜間リリースは止まらず 1 件だけ載る
#   Test 18 通知（#3154）: 出したことと osascript の失敗がログに残る
#
# 失敗時の手掛かり（#1933）: assert が落ちたら、その環境でまだ出していない段（夜間リリース /
# 検査スクリプトの 1 回の実行）の出力と終了コード、記録ファイル、通知のスタブの記録、claude の
# スタブの呼び出しをログへ出す（CI のログだけで「その段で何が起きたか」を追えるように）。
#
# 使い方: bash scripts/test-nightly-mod-check-1892.sh
#   TAKO_1933_INJECT=<version|validate|test> を付けると、Test 2 の注入前の 1 回だけその段の claude を
#   1 回落とす（CI で出た「注入前の合格が見つからず通知が 2 件」と同じ 5 件の FAIL になる。
#   手掛かりが出ることの確認用）
#   TAKO_1933_INJECT=archive-late-tail を付けると、Test 2 の注入前の 1 回だけ、git archive の出力の最後の
#   512 バイト（終端の印の後ろのゼロ詰め）を 0.5 秒遅れて書く = CI の「mod を取り出せない」の再現。
#   修正後（ファイルを挟む）は緑のまま。TAKO_1933_LEGACY=1 を足すと検査がパイプで取り出す修正前の形に
#   なり、同じ 5 件の FAIL になる（A/B）
#   作りたてのスタブの初回起動の遅さ（#1933 / #2222）は scripts/lib/fake-exec.sh の fake_exec_warm で
#   make_env が温める。注入は TAKO_2222_INJECT_FIRST_EXEC_MS=3000、温めない A/B は TAKO_2222_LEGACY=1
#   （Test 5 の上限 2 秒で --version が打ち切られて落ちる）
#   TAKO_3154_SHOW=1 を付けると、Test 14〜17 で載った題名と本文をそのまま出す（人が読む文を目で見る用）
set -uo pipefail

cd "$(dirname "$0")/.."
REPO_ROOT=$PWD
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
PASS=0
FAIL=0
UNMEASURED=0
# 注入の git の包みが呼ぶ本物の git（CI は Homebrew の git、手元は /usr/bin/git）
REAL_GIT=$(command -v git)
# 検査の A/B（TAKO_1933_LEGACY）は env -i の向こうの検査スクリプトまで渡す
AB_ENV=""
if [[ -n "${TAKO_1933_LEGACY:-}" ]]; then AB_ENV="TAKO_1933_LEGACY=${TAKO_1933_LEGACY}"; fi

assert_eq() {
  if [[ "$2" = "$3" ]]; then
    echo "  PASS: $1"
    PASS=$((PASS + 1))
  else
    echo "  FAIL: $1 (expected=[$2], actual=[$3])"
    FAIL=$((FAIL + 1))
    dump_stages
  fi
}

# 含む / 含まないはパイプを使わずに判定する（#1933）。`printf | grep -q` は pipefail の下で、grep が
# 一致して先に抜けると書き残しのある printf が EPIPE（SIGPIPE が既定ならシグナル死）になってパイプ全体が
# 非 0 になり、含んでいるのに「無い」（assert_not_contains では「含まない」で偽の合格）と判定する。
# 出力が write 1 回に収まらず、書き手が間で横取りされたときだけ起きる = 負荷に依存する間欠的な赤
assert_contains() {
  if [[ "$2" == *"$3"* ]]; then
    echo "  PASS: $1"
    PASS=$((PASS + 1))
  else
    echo "  FAIL: $1 (not found: '$3')"
    FAIL=$((FAIL + 1))
    dump_stages
  fi
}

assert_not_contains() {
  if [[ "$2" == *"$3"* ]]; then
    echo "  FAIL: $1 (found but should not: '$3')"
    FAIL=$((FAIL + 1))
    dump_stages
  else
    echo "  PASS: $1"
    PASS=$((PASS + 1))
  fi
}

unmeasured() {
  echo "  未実測: $1"
  UNMEASURED=$((UNMEASURED + 1))
}

SANDBOX=$(mktemp -d "${TMPDIR:-/tmp}/tako-1892-XXXXXX")
SANDBOX=$(cd "$SANDBOX" && pwd)

# 自分が起こしたスタブのプロセスだけを数える・片付ける（$SANDBOX を argv に持つものに限る。
# pkill / killall の名前一致は本番にも当たるので使わない）
sandbox_pids() {
  /bin/ps -axo pid=,command= | grep -F "$1" | grep -v grep | awk '{ print $1 }'
}
cleanup() {
  local p
  for p in $(sandbox_pids "$SANDBOX"); do kill -9 "$p" 2>/dev/null; done
  # Test 13 が権限を落とした記録・置き場も消せるように戻してから消す
  chmod -R u+rwx "$SANDBOX" 2> /dev/null
  rm -rf "$SANDBOX"
}
trap cleanup EXIT

# --- 失敗時の手掛かり（#1933）-------------------------------------------------
# 段は $( ) の中で走り、親の変数を書けないので、出力・終了コード・環境 dir を $STAGES へ連番の
# ファイルで残す（段は 1 本ずつ順に走るので連番の読み書きは競合しない）。assert が落ちたら
# dump_stages が、最後の段と同じ環境でまだ出していない段をまとめて出す（同じ段を 2 度出さない。
# 通った assert では何も出さない）
STAGES="$SANDBOX/stages"
mkdir -p "$STAGES"
DUMPED=0

# stage <環境 dir（無ければ -）> <コマンド...>: コマンドを走らせて出力をそのまま返し、写しを残す
# （tee で写すのは、段の標準出力をこれまでどおりパイプのままにして、検査する条件を変えないため）
stage() {
  local dir="$1" n rc
  shift
  n=$(($(cat "$STAGES/seq" 2> /dev/null || echo 0) + 1))
  echo "$n" > "$STAGES/seq"
  printf '%s\n%s\n' "$dir" "$*" > "$STAGES/$n.meta"
  "$@" 2>&1 | tee "$STAGES/$n.out"
  rc=${PIPESTATUS[0]}
  echo "$rc" > "$STAGES/$n.rc"
  return "$rc"
}

# 一時 dir の実パスは <sandbox>、ホームは ~ に伏せる（ログを読みやすく。実ユーザー名を出さない）
mask_paths() { LC_ALL=C sed -e "s#${SANDBOX}#<sandbox>#g" -e "s#${HOME}#~#g" "$@"; }

dump_file() {
  if [[ -f "$2" ]]; then
    echo "    ---- $1"
    mask_paths -e 's/^/    | /' "$2"
  else
    echo "    ---- $1: 無い"
  fi
}

dump_stages() {
  local last n first dir
  last=$(cat "$STAGES/seq" 2> /dev/null || echo 0)
  if [[ "$last" -le "$DUMPED" ]]; then
    [[ "$last" -eq 0 ]] || echo "    （この段の手掛かりは上に出した）"
    return 0
  fi
  dir=$(head -1 "$STAGES/$last.meta" 2> /dev/null || true)
  first=$last
  while [[ "$first" -gt $((DUMPED + 1)) ]] && [[ "$(head -1 "$STAGES/$((first - 1)).meta" 2> /dev/null || true)" = "$dir" ]]; do
    first=$((first - 1))
  done
  echo "    ==== 手掛かり（#1933）: 環境 ${dir##*/} の段 ${first}〜${last} ===="
  n=$first
  while [[ "$n" -le "$last" ]]; do
    dump_file "段 ${n} の出力（exit $(cat "$STAGES/$n.rc" 2> /dev/null || echo '?')）: $(sed -n 2p "$STAGES/$n.meta" | mask_paths)" "$STAGES/$n.out"
    n=$((n + 1))
  done
  if [[ -d "$dir" ]]; then
    dump_file "記録ファイル（home/.claude-orchestrator/state/tako-mod-check）" "$dir/home/.claude-orchestrator/state/tako-mod-check"
    dump_file "続けて落ちた晩数の記録（home/.claude-orchestrator/state/tako-mod-check-todo）" "$dir/home/.claude-orchestrator/state/tako-mod-check-todo"
    dump_file "tako の代役の一覧（todo.json）" "$dir/todo.json"
    dump_file "通知のスタブの記録（notify.log）" "$dir/notify.log"
    dump_file "claude のスタブの呼び出し（stub/calls = cwd|設定 dir|自動更新の停止|引数）" "$dir/stub/calls"
    dump_file "スタブの温め（make_env の fake_exec_warm）" "$dir/stub/warm"
    echo "    ---- claude のスタブの切り替え（stub/*_mode）: $(cd "$dir/stub" 2> /dev/null && for f in *_mode; do [[ -f "$f" ]] && printf '%s=%s ' "$f" "$(cat "$f")"; done)（無ければ既定の auto）"
  fi
  echo "    ==== 手掛かりここまで ===="
  DUMPED=$last
}

# tako の代役（#3154）: todo の一覧を <dir>/todo.json に持ち、呼ばれたことを <dir>/todo-calls へ残す。
# stub/todo_mode が down = GUI が居ない / hang = 返らない（子を持ったまま眠る）
make_fake_todo() {
  # 入口は sh（fake_exec_warm が空打ちの行を差し込めるように）、本体は python
  printf '#!/bin/sh\nexec python3 "%s/stub/fake-todo.py" "$@"\n' "$1" > "$1/stub/tako"
  cat > "$1/stub/fake-todo.py" <<'PY'
import json, os, subprocess, sys
stub = os.path.dirname(os.path.abspath(__file__))
store, args = os.path.join(stub, "..", "todo.json"), sys.argv[1:]
with open(os.path.join(stub, "..", "todo-calls"), "a", encoding="utf-8") as f:
    f.write(" ".join(args[:2]) + "\n")
mode_f = os.path.join(stub, "todo_mode")
mode = open(mode_f).read().strip() if os.path.exists(mode_f) else ""
if mode == "down":
    sys.exit("tako の GUI へ繋がらない")
if mode == "hang":
    subprocess.call([os.path.join(stub, "hang")])
tasks = json.load(open(store, encoding="utf-8")) if os.path.exists(store) else []
opt = lambda name: args[args.index(name) + 1] if name in args else None
out = {"tasks": [t for t in tasks if t["status"] == "open"]}
if args[:2] == ["todo", "add"]:
    out = {"id": "u-%d" % (len(tasks) + 1), "title": args[2], "body": opt("--body"), "kind": opt("--kind"),
           "project": opt("--project"), "status": "open"}
    tasks.append(out)
elif args[:2] == ["todo", "update"]:
    out = next(t for t in tasks if t["id"] == args[2])
    out["title"], out["body"] = opt("--title"), opt("--body")
elif args[:2] == ["todo", "done"]:
    out = next(t for t in tasks if t["id"] == args[2])
    out["status"] = "done"
json.dump(tasks, open(store, "w", encoding="utf-8"), ensure_ascii=False)
print(json.dumps(out, ensure_ascii=False))
PY
}

# --- モック環境の構築 ---------------------------------------------------------
# $1 = 名前 / $2 = 1 なら origin/main をタグと同一にする（変更ゼロの夜）

make_env() {
  local dir="$SANDBOX/$1" no_change="${2:-0}" stub
  mkdir -p "$dir/home/.local/bin" "$dir/home/.claude" "$dir/repo/scripts/lib" "$dir/stub"

  for stub in cargo gh; do
    printf '#!/bin/sh\nexit 0\n' > "$dir/home/.local/bin/$stub"
    chmod +x "$dir/home/.local/bin/$stub"
  done
  # 通知は本文を記録するだけ（テスト中に画面へ出さない）。stub/osascript_fail があれば失敗する
  printf '#!/bin/sh\nD="%s"\n' "$dir" > "$dir/home/.local/bin/osascript"
  cat >> "$dir/home/.local/bin/osascript" <<'STUB'
printf "%s\n" "$*" >> "$D/notify.log"
[ -f "$D/stub/osascript_fail" ] || exit 0
echo "execution error: 通知を出せない (-1)" >&2
exit 1
STUB
  chmod +x "$dir/home/.local/bin/osascript"
  # 晩を進める date（stub/today = YYYYMMDD があればその日の 5:00。無ければ本物の今）
  printf '#!/bin/sh\nf="%s/stub/today"\n' "$dir" > "$dir/home/.local/bin/date"
  cat >> "$dir/home/.local/bin/date" <<'STUB'
[ -f "$f" ] && exec /bin/date -j -f %Y%m%d%H%M%S "$(cat "$f")050000" "$@"
exec /bin/date "$@"
STUB
  make_fake_todo "$dir"

  # 固まる claude（子を持ったまま眠る = 実物の test が子でテストを走らせる形）
  printf '#!/bin/sh\n"%s/stub/hang-child" &\nwhile :; do /bin/sleep 1; done\n' "$dir" > "$dir/stub/hang"
  printf '#!/bin/sh\nwhile :; do /bin/sleep 1; done\n' > "$dir/stub/hang-child"
  chmod +x "$dir/stub/hang" "$dir/stub/hang-child"
  echo "2.1.294" > "$dir/stub/version"

  # claude のスタブ。呼ばれ方（cwd・設定 dir・自動更新の停止・引数）を記録し、実物と同じく
  # 設定 dir へ .claude.json を書く。<段>_mode が auto（既定）/ fail / hang
  printf '#!/bin/sh\nS="%s/stub"\n' "$dir" > "$dir/home/.local/bin/claude"
  cat >> "$dir/home/.local/bin/claude" <<'STUB'
printf '%s|%s|%s|%s\n' "$(pwd)" "${CLAUDE_CONFIG_DIR:-}" "${DISABLE_AUTOUPDATER:-}" "$*" >> "$S/calls"
if [ -n "${CLAUDE_CONFIG_DIR:-}" ] && [ -d "$CLAUDE_CONFIG_DIR" ]; then echo '{}' > "$CLAUDE_CONFIG_DIR/.claude.json"; fi
mode_of() { cat "$S/$1_mode" 2>/dev/null || echo auto; }
if [ "$1" = "--version" ]; then
  [ "$(mode_of version)" = hang ] && exec "$S/hang"
  if [ "$(mode_of version)" = fail-once ]; then rm -f "${S:?}/version_mode"; echo "✘ forced failure once (--version)"; exit 1; fi
  echo "$(cat "$S/version") (Claude Code)"
  exit 0
fi
[ "$1" = plugin ] || exit 2
sub="$2"
shift 2
# plugin list --json（#1959 の skills-dir の段）: 実物と同じく設定 dir の skills/*/ の plugin.json の
# name を `<name>@skills-dir` で並べる。list_mode が missing = 置き場が読まれなくなった Claude Code
if [ "$sub" = list ]; then
  case "$(mode_of list)" in
    hang) exec "$S/hang" ;;
    fail) echo "✘ forced failure (list)"; exit 1 ;;
    missing) echo '[]'; exit 0 ;;
    errors) printf '[\n  {\n    "id": "tako@skills-dir",\n    "enabled": false,\n    "errors": ["x"]\n  }\n]\n'; exit 0 ;;
  esac
  printf '['
  sep=''
  for p in "${CLAUDE_CONFIG_DIR:-/nonexistent}"/skills/*/.claude-plugin/plugin.json; do
    [ -f "$p" ] || continue
    name=$(sed -n 's/.*"name": *"\([^"]*\)".*/\1/p' "$p" | head -1)
    printf '%s\n  {\n    "id": "%s@skills-dir",\n    "enabled": true\n  }' "$sep" "$name"
    sep=','
  done
  printf '\n]\n'
  exit 0
fi
[ "${1:-}" = --strict ] && shift
dir="$1"
case "$(mode_of "$sub")" in
  hang) exec "$S/hang" ;;
  fail) echo "✘ forced failure ($sub)"; exit 1 ;;
  fail-once) rm -f "${S:?}/${sub}_mode"; echo "✘ forced failure once ($sub)"; exit 1 ;;
  # 実物の validate はゲートの .catch 抜けを注記に出すだけで合格させる（2.1.294 で実測）
  nocatch) printf '  ❯ ./register.ts gating hook with .catch: classic.Stop\n  ❯ ./register.ts gating hook without .catch: tool.call\n✔ Validation passed\n'; exit 0 ;;
  zero) printf ' 0 pass\n 0 fail\nRan 0 tests across 0 files.\n'; exit 0 ;;
  one) printf ' 1 pass\n 0 fail\nRan 1 test across 1 file.\n'; exit 0 ;;
  # stub/failing の名前のテストが落ちる（時間は毎回変わる）。後ろに通ったテストを 40 行並べて、
  # 落ちた名前を出力の末尾 20 行の外へ押し出す（#3151 で 1 本目の名前が残らなかった形）
  names)
    n=0
    while IFS= read -r t; do
      n=$((n + 1))
      printf '(fail) %s [%s.%02dms]\n  AssertionError: expect(received).toBe()\n' "$t" "$$" "$n"
    done < "$S/failing"
    i=0
    while [ "$i" -lt 40 ]; do i=$((i + 1)); echo "(pass) 通ったテスト ${i} [1.00ms]"; done
    printf ' 40 pass\n %s fail\nRan %s tests across 1 file. [0.47s]\n' "$n" "$((n + 40))"
    exit 1
    ;;
  # Claude Code の更新で注記の文言が変わった（#1903 の自己検査の相手。.catch 抜けも 0 本も含む）
  reworded)
    if [ "$sub" = validate ]; then
      printf '  ❯ ./register.ts gate tool.call: no catch handler\n✔ Validation passed\n'
    else
      printf ' 0 pass\n 0 fail\nExecuted 0 tests in 0 files.\n'
    fi
    exit 0
    ;;
esac
# auto: hooks.json が名指すモジュールがすべて在れば合格（実物の path-not-found と同じ判定）
for m in $(sed -n 's/.*"modules": *\[\(.*\)\].*/\1/p' "$dir/hooks/hooks.json" | tr ',' ' ' | tr -d '"'); do
  if [ ! -f "$dir/hooks/$m" ]; then
    if [ "$sub" = validate ]; then
      printf '✘ Found 1 error:\n  ❯ modules.%s: %s/hooks/%s: no such file\n✘ Validation failed\n' "$m" "$dir" "$m"
    else
      printf 'claude plugin test: %s: no hooks module to load (path-not-found)\n' "$dir"
    fi
    exit 1
  fi
done
# 実物の validate はゲートになるフックを 1 本ずつ `gating hook with .catch: <event>` と申告する（2.1.294 で実測）
if [ "$sub" = validate ]; then
  printf '  ❯ ./register.ts gating hook with .catch: tool.call\n✔ Validation passed\n'
else
  printf ' 3 pass\n 0 fail\nRan 3 tests across 1 file.\n'
fi
exit 0
STUB

  # 作りたての実行ファイルは macOS の初回 exec の検査が遅い（実測: 作った直後の 1 回目は中央 219 ms・
  # 最大 711 ms、2 回目は 9 ms。負荷下では 2 秒を超え、Test 5 の上限 2 秒で固まらせていない --version が
  # 打ち切られた = #1933）。本番の claude は作りたてではないので、上限つきの段（check-claude-mod.sh の
  # run_step）で起こるスタブ = claude と、Test 5 で claude が exec する hang・その子の hang-child を
  # 共通の fake_exec_warm（#2222）で作った時点に空打ちし、段の時間に初回の遅さを入れない。
  # 上限の無い段のスタブ（cargo / gh / osascript / release.sh）は温めない。警告は stub/warm と stderr へ
  fake_exec_warm "$dir/home/.local/bin/claude" "$dir/stub/hang" "$dir/stub/hang-child" \
    "$dir/home/.local/bin/date" "$dir/stub/tako" 2> "$dir/stub/warm"
  if [[ -s "$dir/stub/warm" ]]; then
    sed 's/^/  WARN: /' "$dir/stub/warm" >&2
  elif [[ "${TAKO_2222_LEGACY:-}" = 1 ]]; then
    echo "TAKO_2222_LEGACY=1 なので空打ちしない（claude / hang / hang-child）" > "$dir/stub/warm"
  else
    echo "claude / hang / hang-child を空打ちした（警告なし）" > "$dir/stub/warm"
  fi

  # 利用者の Claude Code の設定（触られたら mtime が動く）
  echo '{}' > "$dir/home/.claude/settings.json"
  echo '{}' > "$dir/home/.claude.json"
  touch -t 202601010000 "$dir/home/.claude/settings.json" "$dir/home/.claude.json"

  git init --quiet --bare "$dir/origin.git"
  git init --quiet "$dir/repo"
  git -C "$dir/repo" symbolic-ref HEAD refs/heads/main
  git -C "$dir/repo" config user.name "tako nightly test"
  git -C "$dir/repo" config user.email "nightly@example.invalid"
  git -C "$dir/repo" config commit.gpgsign false
  git -C "$dir/repo" config tag.gpgsign false
  git -C "$dir/repo" remote add origin "$dir/origin.git"

  cp "$REPO_ROOT/scripts/nightly-release.sh" "$REPO_ROOT/scripts/check-claude-mod.sh" "$dir/repo/scripts/"
  cp "$REPO_ROOT/scripts/lib/nightly-reserve.sh" "$REPO_ROOT/scripts/lib/exit-guard.sh" "$REPO_ROOT/scripts/lib/changelog.sh" \
    "$REPO_ROOT/scripts/lib/nightly_todo.py" "$REPO_ROOT/scripts/lib/nightly_mod_todo.py" "$dir/repo/scripts/lib/"
  printf '#!/bin/sh\necho "STUB release.sh $*"\nexit 0\n' > "$dir/repo/scripts/release.sh"
  chmod +x "$dir/repo/scripts/release.sh"

  # 本物の mod（Claude Code が書く型定義は除く）
  mkdir -p "$dir/repo/crates/tako-core"
  cp -R "$REPO_ROOT/crates/tako-core/claude-mod" "$dir/repo/crates/tako-core/"
  rm -rf "${dir:?}/repo/crates/tako-core/claude-mod/.claude-plugin/types"

  printf '/target\n/dist\n' > "$dir/repo/.gitignore"
  printf '[workspace.package]\nversion = "0.7.10"\n' > "$dir/repo/Cargo.toml"
  printf '# Changelog\n\n## [0.7.10] - 2026-01-01\n\nInitial\n' > "$dir/repo/CHANGELOG.md"
  printf '# dummy lock\n' > "$dir/repo/Cargo.lock"
  git -C "$dir/repo" add -A
  git -C "$dir/repo" commit --quiet -m "init 0.7.10"
  git -C "$dir/repo" tag -a v0.7.10 -m v0.7.10
  git -C "$dir/repo" push --quiet origin HEAD:main
  git -C "$dir/repo" push --quiet origin v0.7.10

  if [[ "$no_change" != "1" ]]; then
    echo "change" > "$dir/repo/NOTES.md"
    git -C "$dir/repo" add -A
    git -C "$dir/repo" commit --quiet -m "[改善] モックの変更 (#1892)"
    git -C "$dir/repo" push --quiet origin HEAD:main
  fi
  echo "$dir"
}

# launchd と同じ起動の仕方（/bin/bash + HOME だけの env）。NIGHTLY_ENV で env を足せる
run_nightly() {
  local dir="$1"
  shift
  # shellcheck disable=SC2086 # NIGHTLY_ENV / AB_ENV は VAR=値 を空白で並べたもの（空白を含む値は使わない）
  stage "$dir" env -i HOME="$dir/home" TAKO_ISOLATED=1 TAKO_NIGHTLY_TODO_TAKO="$dir/stub/tako" ${AB_ENV} ${NIGHTLY_ENV:-} /bin/bash "$dir/repo/scripts/nightly-release.sh" "$@"
}

# check-claude-mod.sh 単体を launchd と同じ形（/bin/bash + HOME と PATH だけ）で段として走らせる
run_check() {
  local dir="$1"
  shift
  # shellcheck disable=SC2086 # AB_ENV は VAR=値（空白を含む値は使わない）
  stage "$dir" env -i HOME="$dir/home" PATH="$dir/home/.local/bin:/usr/bin:/bin" ${AB_ENV} /bin/bash "$dir/repo/scripts/check-claude-mod.sh" "$@"
}

# 注入（#1933。TAKO_1933_INJECT=archive-late-tail）: git の包みを PATH の先頭（nightly-release.sh も
# check-claude-mod.sh も ~/.local/bin を先に引く）へ置き、印（stub/archive_late_tail）がある間の
# `git -C <dir> archive` を 1 回だけ「最後の 512 バイト（終端の印の後ろのゼロ詰め）を 0.5 秒遅れて
# 書く」形にする。バイト列は本物の git archive と同じで、変えるのは最後の書き込みの時刻だけ
# = CI で git の最後の書き込みが tar の終了より遅れた形。ほかの git の呼び出しは本物へ素通しする
inject_archive_late_tail() {
  local dir="$1"
  printf '#!/bin/sh\nREAL_GIT="%s"\nS="%s/stub"\n' "$REAL_GIT" "$dir" > "$dir/home/.local/bin/git"
  cat >> "$dir/home/.local/bin/git" <<'SH'
if [ "${1:-}" != -C ] || [ "${3:-}" != archive ] || [ ! -e "$S/archive_late_tail" ]; then exec "$REAL_GIT" "$@"; fi
rm -f "${S:?}/archive_late_tail"
t="$S/archive.$$.tar"
"$REAL_GIT" "$@" > "$t" || { rc=$?; rm -f "$t"; exit "$rc"; }
n=$(wc -c < "$t")
head -c $((n - 512)) "$t"
/bin/sleep 0.5
tail -c 512 "$t"
rc=$?
echo "git archive の最後の 512 バイトを 0.5 秒遅れて書いた（exit ${rc}）" >> "$S/archive_late_tail.log"
rm -f "$t"
exit "$rc"
SH
  fake_exec_warm "$dir/home/.local/bin/git"
  : > "$dir/stub/archive_late_tail"
}

state_of() { cat "$1/home/.claude-orchestrator/state/tako-mod-check" 2>/dev/null || true; }
notices_of() { cat "$1/notify.log" 2>/dev/null || true; }
mod_notices() { notices_of "$1" | grep -c 'mod の検査' || true; }

# mod の登録を壊す / 戻す（commit + push。夜間は origin/main の mod を検査する）
break_registration() {
  printf '{ "modules": ["./missing.ts"] }\n' > "$1/repo/crates/tako-core/claude-mod/hooks/hooks.json"
  git -C "$1/repo" commit --quiet -am "壊れた登録を注入 (#1892)"
  git -C "$1/repo" push --quiet origin HEAD:main
}
restore_registration() {
  git -C "$1/repo" checkout --quiet HEAD~1 -- crates/tako-core/claude-mod/hooks/hooks.json
  git -C "$1/repo" commit --quiet -am "登録を戻す (#1892)"
  git -C "$1/repo" push --quiet origin HEAD:main
}

# --- Test 0: assert の自己検査（#1933）------------------------------------------
# 一致を 2 行目に置き、全体をパイプの容量（64 KB）より大きくした本文 = `printf | grep -q` の形なら
# grep が先に抜けて必ず取りこぼす（含む → 偽の不合格・含まない → 偽の合格）入力で、helper を確かめる
test_assert_helpers() {
  echo ""
  echo "Test 0: assert の自己検査 — 大きい出力の先頭近くにある文字列を取りこぼさない（#1933）"
  local big i fail_before pass_before
  big=$(
    printf '検査: 開始\n  validate --strict: 不合格（exit 1）\n'
    for i in $(seq 1 3000); do echo "    | 埋め草の行 ${i} ............................................"; done
  )
  assert_contains "大きい出力の 2 行目を含むと判定する（${#big} 文字）" "$big" "validate --strict: 不合格"
  # 含まない側は「落ちること」を見る（落ちた数と PASS の数を戻して、自己検査の分は数えない）
  fail_before=$FAIL
  pass_before=$PASS
  assert_not_contains "（自己検査: ここは落ちるのが正しい）" "$big" "validate --strict: 不合格" > /dev/null
  if [[ "$FAIL" -eq $((fail_before + 1)) && "$PASS" -eq "$pass_before" ]]; then
    FAIL=$fail_before
    assert_eq "含むのに『含まない』を通さない" "ok" "ok"
  else
    PASS=$pass_before
    FAIL=$fail_before
    assert_eq "含むのに『含まない』を通さない" "assert_not_contains が落ちる" "通った"
  fi
}

# --- Test 1: 正常な mod → 合格（A）--------------------------------------------
test_pass() {
  echo ""
  echo "Test 1: 正常な mod → 合格・通知なし・claude の版を記録・リリースの判定へ進む"
  local dir out rc=0 state calls
  dir=$(make_env t1)
  out=$(run_nightly "$dir" --dry-run) || rc=$?
  assert_eq "夜間リリースは exit 0" "0" "$rc"
  assert_contains "検査した claude の版をログへ出す" "$out" "mod: tako mod の検査: claude 2.1.294"
  assert_contains "origin/main の mod を検査する" "$out" "mod = origin/main@"
  assert_contains "validate --strict が合格" "$out" "mod:   validate --strict: 合格"
  assert_contains "test が合格" "$out" "mod:   test: 合格（3 pass/0 fail）"
  assert_contains "結果の行" "$out" "mod: 結果: 合格 — claude 2.1.294"
  assert_contains "リリースの判定へ進む" "$out" "DRY-RUN: ここで終了"
  assert_eq "合格では通知しない" "0" "$(mod_notices "$dir")"
  state=$(state_of "$dir")
  assert_contains "記録: result=pass" "$state" "result=pass"
  assert_contains "記録: 検査した claude の版" "$state" "claude_version=2.1.294"
  assert_contains "記録: 最後に合格した claude の版" "$state" "last_pass_claude_version=2.1.294"
  assert_contains "記録: mod の出どころ" "$state" "mod_source=origin/main@$(git -C "$dir/repo" rev-parse --short origin/main)"
  assert_contains "記録: mod の木" "$state" "mod_tree=$(git -C "$dir/repo" rev-parse origin/main:crates/tako-core/claude-mod)"
  calls=$(cat "$dir/stub/calls")
  assert_contains "validate は --strict で呼ぶ" "$calls" "plugin validate --strict"
  assert_contains "test も呼ぶ" "$calls" "plugin test "
  test_isolation "$dir"
}

# --- Test 9（Test 1 の環境で見る）: 利用者の設定に触らない ------------------------
test_isolation() {
  local dir="$1" line cwd cfg upd n=0 bad=0 cfg_left=0
  while IFS='|' read -r cwd cfg upd _; do
    n=$((n + 1))
    case "$cfg" in
      '' | "$dir/home/.claude" | "$dir/home/"*) bad=$((bad + 1)) ;;
    esac
    case "$cwd" in "$dir/repo"*) bad=$((bad + 1)) ;; esac
    [[ "$upd" = 1 ]] || bad=$((bad + 1))
    [[ -e "$cfg" ]] && cfg_left=$((cfg_left + 1))
  done < "$dir/stub/calls"
  assert_eq "claude を 4 回（--version / validate / test / plugin list = #1959）呼んだ" "4" "$n"
  assert_eq "設定 dir は利用者のものではない使い捨て・作業 dir はリポジトリの外・自動更新は止める" "0" "$bad"
  assert_eq "使い捨ての設定 dir は終わったら消える" "0" "$cfg_left"
  assert_eq "利用者の settings.json の mtime が変わらない" "202601010000" "$(stat -f %Sm -t %Y%m%d%H%M "$dir/home/.claude/settings.json")"
  assert_eq "利用者の .claude.json の mtime が変わらない" "202601010000" "$(stat -f %Sm -t %Y%m%d%H%M "$dir/home/.claude.json")"
  assert_eq "利用者の設定 dir に何も増えない" "settings.json" "$(ls -A "$dir/home/.claude")"
  assert_eq "リポジトリの mod に何も書かない（git status）" "" "$(git -C "$dir/repo" status --porcelain --untracked-files=all)"
}

# --- Test 2: 壊れた登録 → 不合格・通知（B）→ 戻すと合格（A/B）-----------------
test_broken_registration() {
  echo ""
  echo "Test 2: 壊れた登録を注入 → 不合格で通知・リリースの判定へは進む → 戻すと合格（A/B）"
  local dir out rc=0 state
  dir=$(make_env t2)
  case "${TAKO_1933_INJECT:-}" in
    '') ;;
    version | validate | test) echo fail-once > "$dir/stub/${TAKO_1933_INJECT}_mode" ;;
    archive-late-tail) inject_archive_late_tail "$dir" ;;
    *) echo "  （TAKO_1933_INJECT=${TAKO_1933_INJECT} は version / validate / test / archive-late-tail のどれか。注入せずに続ける）" ;;
  esac
  out=$(run_nightly "$dir" --dry-run) || rc=$?
  if [[ "${TAKO_1933_INJECT:-}" = archive-late-tail ]]; then
    # 注入が効いたこと（git の包みが最後の書き込みを遅らせたこと）と、その書き込みの終了コード
    # （パイプの形なら tar が先に抜けて 141 = SIGPIPE、ファイルを挟む形なら 0）を出す
    echo "  （注入: $(cat "$dir/stub/archive_late_tail.log" 2> /dev/null || echo '記録なし')）"
    assert_contains "(注入) git archive の最後の書き込みを遅らせた" "$(cat "$dir/stub/archive_late_tail.log" 2> /dev/null)" "0.5 秒遅れて書いた"
  fi
  assert_contains "(A) 注入前は合格" "$out" "mod: 結果: 合格"

  break_registration "$dir"
  rc=0
  out=$(run_nightly "$dir" --dry-run) || rc=$?
  assert_eq "(B) 夜間リリースは exit 0 のまま" "0" "$rc"
  assert_contains "(B) validate が不合格" "$out" "mod:   validate --strict: 不合格（exit 1）"
  assert_contains "(B) 落ちた理由（claude の出力）をログへ出す" "$out" "modules../missing.ts"
  assert_contains "(B) test も不合格" "$out" "mod:   test: 不合格（exit 1）"
  assert_contains "(B) ERROR をログへ出す" "$out" "ERROR: mod の検査が不合格（exit 1）。夜間リリースは止めずに続ける"
  assert_contains "(B) リリースの判定へ進む（止めない）" "$out" "DRY-RUN: ここで終了"
  assert_eq "(B) 通知が 1 件出る" "1" "$(mod_notices "$dir")"
  assert_contains "(B) 通知は claude の版と落ちた段を言う" "$(notices_of "$dir")" "mod の検査: 不合格 — claude 2.1.294 で validate・test が落ちた"
  assert_contains "(B) claude は同じ = mod の変更で壊れたと言う" "$(notices_of "$dir")" "claude は前回合格と同じ 2.1.294 = mod の変更で壊れた可能性"
  assert_not_contains "(B) 一時 dir の実パスを出さない（伏せる）" "$out" "/tako-mod-check-"
  state=$(state_of "$dir")
  assert_contains "(B) 記録: result=fail" "$state" "result=fail"
  assert_contains "(B) 記録: validate=fail" "$state" "validate=fail"
  assert_contains "(B) 記録: 最後に合格した版は残す" "$state" "last_pass_claude_version=2.1.294"

  restore_registration "$dir"
  rc=0
  out=$(run_nightly "$dir" --dry-run) || rc=$?
  assert_contains "(A) 戻すと合格" "$out" "mod: 結果: 合格"
  assert_eq "(A) 合格では通知が増えない" "1" "$(mod_notices "$dir")"
}

# --- Test 3: Claude Code の更新で落ちた ------------------------------------------
test_claude_update_breaks() {
  echo ""
  echo "Test 3: Claude Code の更新で落ちた → 前回合格の版と比べて言う"
  local dir out state
  dir=$(make_env t3)
  run_nightly "$dir" --dry-run > /dev/null
  echo "2.1.300" > "$dir/stub/version"
  echo fail > "$dir/stub/validate_mode"
  out=$(run_nightly "$dir" --dry-run)
  assert_contains "新しい版で検査したと出す" "$out" "mod: tako mod の検査: claude 2.1.300"
  assert_contains "通知は前回合格の版と「更新で壊れた」を言う" "$(notices_of "$dir")" "前回合格は claude 2.1.294"
  assert_contains "通知: Claude Code の更新で壊れた可能性" "$(notices_of "$dir")" "Claude Code の更新で壊れた可能性"
  state=$(state_of "$dir")
  assert_contains "記録: 検査した版は 2.1.300" "$state" "claude_version=2.1.300"
  assert_contains "記録: 最後に合格した版は 2.1.294 のまま" "$state" "last_pass_claude_version=2.1.294"
}

# --- Test 4: claude が無い → 未実測 -------------------------------------------
test_no_claude() {
  echo ""
  echo "Test 4: claude が無い → 未実測と出して飛ばす・通知しない・夜間リリースは止まらない"
  local dir out rc=0 state
  dir=$(make_env t4)
  run_nightly "$dir" --dry-run > /dev/null
  out=$(NIGHTLY_ENV="TAKO_CLAUDE_BIN=$dir/stub/no-such-claude" run_nightly "$dir" --dry-run) || rc=$?
  assert_eq "夜間リリースは exit 0" "0" "$rc"
  assert_contains "未実測と出す" "$out" "mod: 結果: 未実測 — claude が無いので validate / test を飛ばした"
  assert_contains "未実測の行" "$out" "mod の検査は未実測（claude が無い）。夜間リリースは続ける"
  assert_contains "リリースの判定へ進む" "$out" "DRY-RUN: ここで終了"
  assert_eq "未実測では通知しない" "0" "$(mod_notices "$dir")"
  state=$(state_of "$dir")
  assert_contains "記録: result=unmeasured" "$state" "result=unmeasured"
  assert_contains "記録: 最後に合格した版は残す" "$state" "last_pass_claude_version=2.1.294"

  # PATH に claude が無い形（TAKO_CLAUDE_BIN を使わない既定の経路）
  if [[ -e /usr/bin/claude || -e /bin/claude ]]; then
    unmeasured "/usr/bin か /bin に claude があるので PATH に無い形を作れない"
  else
    rc=0
    out=$(stage "$dir" env -i HOME="$dir/home" PATH=/usr/bin:/bin /bin/bash "$dir/repo/scripts/check-claude-mod.sh") || rc=$?
    assert_eq "単体: PATH に claude が無ければ exit 3" "3" "$rc"
    assert_contains "単体: 理由を出す" "$out" "未実測 — claude が無いので validate / test を飛ばした（PATH に claude が無い）"
  fi
}

# --- Test 5: 固まる claude → 上限で打ち切る ------------------------------------
test_timeout() {
  echo ""
  echo "Test 5: validate / --version が固まる → 上限で打ち切って通知・子プロセスを残さない"
  local dir out rc=0 start elapsed state
  dir=$(make_env t5)
  echo hang > "$dir/stub/validate_mode"
  start=$SECONDS
  out=$(NIGHTLY_ENV="TAKO_MOD_CHECK_TIMEOUT=2" run_nightly "$dir" --dry-run) || rc=$?
  elapsed=$((SECONDS - start))
  assert_eq "夜間リリースは exit 0" "0" "$rc"
  assert_contains "打ち切ったと出す" "$out" "mod:   validate --strict: 2 秒で返らないので打ち切った（test は飛ばした）"
  assert_contains "リリースの判定へ進む" "$out" "DRY-RUN: ここで終了"
  assert_contains "通知は打ち切りを言う" "$(notices_of "$dir")" "validate が 2 秒で返らない（打ち切り）"
  assert_eq "test は呼ばない（遅らせる上限は 1 段ぶん）" "0" "$(grep -c 'plugin test' "$dir/stub/calls" || true)"
  if [[ "$elapsed" -le 20 ]]; then
    assert_eq "上限で返る（${elapsed} 秒）" "ok" "ok"
  else
    assert_eq "上限で返る" "<= 20 秒" "${elapsed} 秒"
  fi
  sleep 1
  assert_eq "固まった claude とその子を残さない" "" "$(sandbox_pids "$dir/stub/hang")"
  state=$(state_of "$dir")
  assert_contains "記録: validate=timeout" "$state" "validate=timeout"
  assert_contains "記録: test=skipped" "$state" "test=skipped"

  rm -f "${dir:?}/stub/validate_mode"
  echo hang > "$dir/stub/version_mode"
  out=$(NIGHTLY_ENV="TAKO_MOD_CHECK_TIMEOUT=2" run_nightly "$dir" --dry-run)
  assert_contains "--version が固まっても打ち切る" "$out" "mod:   claude --version: 2 秒で返らないので打ち切った（validate / test は飛ばした）"
  assert_contains "リリースの判定へ進む（--version）" "$out" "DRY-RUN: ここで終了"
  sleep 1
  assert_eq "固まった claude を残さない（--version）" "" "$(sandbox_pids "$dir/stub/hang")"
}

# --- Test 6: 実走 — 検査が落ちてもリリースは出る -----------------------------
test_release_not_blocked() {
  echo ""
  echo "Test 6: 実走 — mod の検査が落ちてもリリース（タグ + Release）は止めない"
  local dir out rc=0
  dir=$(make_env t6)
  break_registration "$dir"
  out=$(run_nightly "$dir") || rc=$?
  assert_eq "夜間リリースは exit 0" "0" "$rc"
  assert_contains "検査は不合格" "$out" "ERROR: mod の検査が不合格"
  assert_contains "リリースは完了する" "$out" "完了: v0.7.11"
  assert_eq "タグが origin に push される" "v0.7.11" "$(git -C "$dir/origin.git" tag --list v0.7.11)"
  assert_contains "mod の通知が出る" "$(notices_of "$dir")" "mod の検査: 不合格"
  assert_contains "リリース完了の通知も出る" "$(notices_of "$dir")" "テスト版リリース完了: v0.7.11"
  assert_eq "共有ツリーは main のまま" "main" "$(git -C "$dir/repo" symbolic-ref --short HEAD)"
}

# --- Test 7: 変更が無い夜も検査は回る -----------------------------------------
test_runs_on_no_change_night() {
  echo ""
  echo "Test 7: 変更が無い夜も検査は回る（スキップより前に走る）"
  local dir out mod_at skip_at
  dir=$(make_env t7 1)
  out=$(run_nightly "$dir")
  assert_contains "変更なしでスキップする" "$out" "SKIP: 変更なし"
  assert_contains "それでも検査は回る" "$out" "mod: 結果: 合格"
  mod_at=$(printf '%s\n' "$out" | grep -n 'mod: 結果:' | head -1 | cut -d: -f1)
  skip_at=$(printf '%s\n' "$out" | grep -n 'SKIP: 変更なし' | head -1 | cut -d: -f1)
  assert_eq "検査はスキップの判定より前" "yes" "$([[ -n "$mod_at" && -n "$skip_at" && "$mod_at" -lt "$skip_at" ]] && echo yes || echo no)"
}

# --- Test 8: check-claude-mod.sh 単体 -----------------------------------------
test_standalone() {
  echo ""
  echo "Test 8: check-claude-mod.sh 単体（記録しない既定・--last・ref / mod が無い・引数の誤り）"
  local dir out rc empty_commit script
  dir=$(make_env t8)
  script="$dir/repo/scripts/check-claude-mod.sh"
  sa() { run_check "$dir" "$@"; }

  rc=0
  out=$(sa --last) || rc=$?
  assert_contains "--last: 記録が無ければそう言う" "$out" "記録なし"
  rc=0
  out=$(sa) || rc=$?
  assert_eq "作業ツリーの mod: exit 0" "0" "$rc"
  assert_contains "作業ツリーの mod を検査する" "$out" "mod = 作業ツリー（HEAD"
  assert_eq "--record が無ければ記録しない" "" "$(state_of "$dir")"
  rc=0
  out=$(sa --ref origin/main --record) || rc=$?
  assert_eq "--ref origin/main --record: exit 0" "0" "$rc"
  out=$(sa --last)
  assert_contains "--last: 記録を出す" "$out" "result=pass"

  rc=0
  out=$(sa --ref no-such-ref) || rc=$?
  assert_eq "解決できない ref: exit 1" "1" "$rc"
  assert_contains "解決できない ref: 理由" "$out" "no-such-ref が解決できない"
  empty_commit=$(git -C "$dir/repo" commit-tree "$(git -C "$dir/repo" mktree < /dev/null)" -m empty)
  rc=0
  out=$(sa --ref "$empty_commit") || rc=$?
  assert_eq "mod の無い ref: exit 1" "1" "$rc"
  assert_contains "mod の無い ref: 置き場を言う" "$out" "に crates/tako-core/claude-mod が無い"

  rc=0
  out=$(sa --dir "$dir/repo/crates/tako-core/claude-mod") || rc=$?
  assert_eq "--dir: exit 0" "0" "$rc"
  rc=0
  out=$(sa --ref origin/main --dir "$dir") || rc=$?
  assert_eq "--ref と --dir の併用: exit 2" "2" "$rc"
  rc=0
  out=$(sa --no-such-flag) || rc=$?
  assert_eq "不明な引数: exit 2" "2" "$rc"
  rc=0
  out=$(stage "$dir" env -i HOME="$dir/home" PATH="$dir/home/.local/bin:/usr/bin:/bin" TAKO_MOD_CHECK_TIMEOUT=0 /bin/bash "$script") || rc=$?
  assert_eq "上限 0 秒: exit 2" "2" "$rc"

  # claude が終了コード 0 を返しても落とす形（設計書 §5 の規約・テストが走っていない）
  echo nocatch > "$dir/stub/validate_mode"
  rc=0
  out=$(sa) || rc=$?
  assert_eq "ゲートの .catch 抜け: exit 1" "1" "$rc"
  assert_contains "ゲートの .catch 抜け: 理由" "$out" "ゲートになるフックに .catch の無いものがある"
  rm -f "${dir:?}/stub/validate_mode"
  echo zero > "$dir/stub/test_mode"
  rc=0
  out=$(sa) || rc=$?
  assert_eq "テストが 1 本も走らない: exit 1" "1" "$rc"
  assert_contains "テストが 1 本も走らない: 理由" "$out" "テストが 1 本も走らなかった"
  rm -f "${dir:?}/stub/test_mode"
}

# --- Test 11: 文言一致の自己検査（#1903）------------------------------------------
test_reworded() {
  echo ""
  echo "Test 11: 文言一致の自己検査 — validate / test の注記の文言が変わったら落ちる（#1903）"
  local dir out rc
  dir=$(make_env t11)
  sa() { run_check "$dir" "$@"; }

  echo reworded > "$dir/stub/validate_mode"
  rc=0
  out=$(sa) || rc=$?
  assert_eq "validate の文言が変わった: exit 1" "1" "$rc"
  assert_contains "validate の文言が変わった: 理由" "$out" "『gating hook with .catch:』の行が無い"
  assert_contains "validate の文言が変わった: 直す場所" "$out" "scripts/check-claude-mod.sh の文言一致を直す"
  assert_contains "validate の文言が変わった: 結果の行" "$out" "で validate（注記の文言が変わった） が落ちた"
  rm -f "${dir:?}/stub/validate_mode"

  echo reworded > "$dir/stub/test_mode"
  rc=0
  out=$(sa) || rc=$?
  assert_eq "test の文言が変わった: exit 1" "1" "$rc"
  assert_contains "test の文言が変わった: 理由" "$out" "要約行『Ran N tests』が読めない"
  assert_contains "test の文言が変わった: 結果の行" "$out" "で test（要約行の文言が変わった） が落ちた"
  rm -f "${dir:?}/stub/test_mode"

  # 1 本だけのときの単数形（`Ran 1 test`）は文言の変化ではない
  echo one > "$dir/stub/test_mode"
  rc=0
  out=$(sa) || rc=$?
  assert_eq "Ran 1 test（単数形）: exit 0" "0" "$rc"
  assert_contains "Ran 1 test（単数形）: 合格" "$out" "test: 合格（1 pass/0 fail）"
  rm -f "${dir:?}/stub/test_mode"
}

# --- Test 12: skills-dir から読まれる（#1959）-------------------------------------
test_skills_dir() {
  echo ""
  echo "Test 12: skills-dir — setup が置く skills/tako が tako@skills-dir として読まれなくなったら落ちる（#1959）"
  local dir out rc mode
  dir=$(make_env t12)
  sa() { run_check "$dir" "$@"; }

  rc=0
  out=$(sa) || rc=$?
  assert_eq "読まれる: exit 0" "0" "$rc"
  assert_contains "読まれる: 合格の行" "$out" "skills-dir: 合格（tako@skills-dir が読み込まれる）"
  assert_contains "読まれる: plugin list を呼んだ" "$(cat "$dir/stub/calls")" "plugin list --json"

  for mode in missing errors fail; do
    echo "$mode" > "$dir/stub/list_mode"
    rc=0
    out=$(sa) || rc=$?
    assert_eq "list_mode=${mode}: exit 1" "1" "$rc"
    assert_contains "list_mode=${mode}: 結果の行が skills-dir を名指す" "$out" "で skills-dir（"
  done
  echo missing > "$dir/stub/list_mode"
  out=$(sa) || true
  assert_contains "読まれない: 理由" "$out" "tako setup で入れた mod が効かない"
  rm -f "${dir:?}/stub/list_mode"
  assert_eq "利用者の設定 dir に skills/ を作らない" "no" "$([ -e "$dir/home/.claude/skills" ] && echo yes || echo no)"
}

# --- Test 10: 実物の claude（あれば）-------------------------------------------
test_real_claude() {
  echo ""
  echo "Test 10: 実物の claude — 本物の mod で合格・壊れた写しで不合格・利用者の設定に触らない（HOME は砂場）"
  local real home ccd before after out rc broken version f
  real=$(command -v claude 2> /dev/null || true)
  if [[ -z "$real" ]]; then
    unmeasured "claude が無いので実物の validate / test を飛ばした"
    return
  fi
  # 利用者の実ファイルは比べない（#1969）: 旧版は利用者の ~/.claude.json と設定 dir の .claude.json の
  # mtime を前後で比べていたので、並走中の Claude Code がそれを書くと、この検査と無関係に手元だけ
  # 落ちた。HOME と「利用者の設定 dir」（CLAUDE_CONFIG_DIR）を砂場に作って mtime を固定したファイルを
  # 置き、実物の claude で回した検査がそれに触らないことを見る（検査の隔離は HOME の値に依らない =
  # 設定 dir を使い捨てへ差し替える・作業 dir を一時 dir にする、なので見る力は変わらない）
  home="$SANDBOX/real/home"
  ccd="$SANDBOX/real/ccd"
  mkdir -p "$home/.claude" "$ccd" "$SANDBOX/real/probe"
  for f in "$home/.claude.json" "$home/.claude/settings.json" "$ccd/.claude.json" "$ccd/settings.json"; do
    echo '{}' > "$f"
  done
  touch -t 202601010000 "$home/.claude.json" "$home/.claude/settings.json" "$ccd/.claude.json" "$ccd/settings.json"
  # mod を読める版の下限（FR-2.42.3 の 2.1.294）より古い claude は mod も plugin test も
  # 持たないので、ランナーに古い claude があっても偽の赤にしない（版の問い合わせも砂場の HOME・
  # 使い捨ての設定 dir で行い、利用者の設定を読み書きさせない）
  version=$(env HOME="$home" CLAUDE_CONFIG_DIR="$SANDBOX/real/probe" DISABLE_AUTOUPDATER=1 "$real" --version 2> /dev/null \
    | grep -Eo '[0-9]+\.[0-9]+\.[0-9]+' | head -1)
  if [[ -z "$version" || "$(printf '%s\n' 2.1.294 "$version" | sort -t. -k1,1n -k2,2n -k3,3n | head -1)" != 2.1.294 ]]; then
    unmeasured "claude ${version:-（版が読めない）} は mod の下限 2.1.294 未満なので実物の validate / test を飛ばした"
    return
  fi
  snap() {
    local f
    for f in "$home/.claude.json" "$home/.claude/settings.json" "$ccd/.claude.json" "$ccd/settings.json"; do
      if [[ -e "$f" ]]; then stat -f '%m' "$f"; else echo -; fi
    done | paste -sd ' ' -
    echo "HOME: $(command ls -A "$home" | paste -sd ' ' -) / ~/.claude: $(command ls -A "$home/.claude" | paste -sd ' ' -) / 設定 dir: $(command ls -A "$ccd" | paste -sd ' ' -)"
  }
  before=$(snap)
  # 段として走らせる（落ちたら手掛かりに出る）。砂場の HOME・設定 dir と、実物の claude の置き場を渡す
  real_check() {
    stage "$SANDBOX/real" env HOME="$home" CLAUDE_CONFIG_DIR="$ccd" TAKO_CLAUDE_BIN="$real" \
      /bin/bash "$REPO_ROOT/scripts/check-claude-mod.sh" "$@"
  }

  rc=0
  out=$(real_check) || rc=$?
  printf '%s\n' "$out" | mask_paths -e 's/^/    | /'
  assert_eq "本物の mod: exit 0" "0" "$rc"
  assert_contains "本物の mod: 合格" "$out" "結果: 合格 — claude "

  broken="$SANDBOX/real-broken"
  cp -R "$REPO_ROOT/crates/tako-core/claude-mod" "$broken"
  printf '{ "modules": ["./missing.ts"] }\n' > "$broken/hooks/hooks.json"
  rc=0
  out=$(real_check --dir "$broken") || rc=$?
  assert_eq "壊れた登録: exit 1" "1" "$rc"
  assert_contains "壊れた登録: validate が不合格" "$out" "validate --strict: 不合格"
  assert_contains "壊れた登録: 実物の claude が名指す" "$out" "missing.ts"

  after=$(snap)
  assert_eq "利用者の設定（HOME の .claude.json・~/.claude・設定 dir）の mtime と中身の並びが前後で一致" "$before" "$after"
  assert_eq "記録（--record なし）は状態ファイルを書かない" "no" "$([[ -e "$home/.claude-orchestrator" ]] && echo yes || echo no)"
  assert_eq "リポジトリの mod に何も書かない（git status）" "" "$(git -C "$REPO_ROOT" status --porcelain --untracked-files=all -- crates/tako-core/claude-mod)"
}

# --- Test 13: 記録が読めない / 書けない・検査が途中で止まる（#1969）---------------------
test_record_unusable() {
  echo ""
  echo "Test 13: 記録が読めない / 書けない・検査が途中で止まる → 結果の行に理由・通知の本文が空にならない（#1969）"
  local dir out rc state_dir state_file
  dir=$(make_env t13)
  state_dir="$dir/home/.claude-orchestrator/state"
  state_file="$state_dir/tako-mod-check"
  run_nightly "$dir" --dry-run > /dev/null

  # 読めない（権限）: 前回の合格と比べずに判定し、理由を結果の行へ足して記録を書き直す
  # （旧版は sed が読めずに set -e で死に、結果の行が無いまま exit 1 = 本文が空の通知）
  chmod 000 "$state_file"
  if [[ -r "$state_file" ]]; then
    unmeasured "chmod 000 でも記録が読める（root で走っている）ので、記録が読めない形を作れない"
  else
    rc=0
    out=$(run_check "$dir" --last) || rc=$?
    assert_eq "(読めない) --last: exit 1" "1" "$rc"
    assert_contains "(読めない) --last: 理由" "$out" "記録が読めない（"
    rc=0
    out=$(run_nightly "$dir" --dry-run) || rc=$?
    assert_eq "(読めない) 夜間リリースは exit 0" "0" "$rc"
    assert_contains "(読めない) 結果の行に理由が出る" "$out" \
      "mod: 結果: 合格 — claude 2.1.294（validate --strict・test 3 pass/0 fail・skills-dir）。前回の記録が読めない（権限か種類。前回の合格と比べていない）"
    assert_eq "(読めない) 合格なので通知しない" "0" "$(mod_notices "$dir")"
    assert_contains "(読めない) 記録を書き直す（読める形に戻る）" "$(state_of "$dir")" "result=pass"
  fi
  chmod 644 "$state_file" 2> /dev/null

  # 書けない（置き場の権限）: 合格でも exit 4 → 夜間は WARN と理由つきの通知を出す
  chmod 555 "$state_dir"
  if [[ -w "$state_dir" ]]; then
    unmeasured "chmod 555 でも記録の置き場に書ける（root で走っている）ので、記録を書けない形を作れない"
  else
    rc=0
    out=$(run_nightly "$dir" --dry-run) || rc=$?
    assert_eq "(書けない) 夜間リリースは exit 0" "0" "$rc"
    assert_contains "(書けない) 結果の行に理由が出る" "$out" \
      "mod: 結果: 合格 — claude 2.1.294（validate --strict・test 3 pass/0 fail・skills-dir）。記録を書けない（~/.claude-orchestrator/state/tako-mod-check の置き場か権限）"
    assert_contains "(書けない) WARN をログへ出す" "$out" "WARN: mod の検査は合格したが、記録"
    assert_contains "(書けない) 通知は理由を言う" "$(notices_of "$dir")" "mod の検査: 合格 — claude 2.1.294（validate --strict・test 3 pass/0 fail・skills-dir）。記録を書けない"
    assert_contains "(書けない) リリースの判定へ進む" "$out" "DRY-RUN: ここで終了"
  fi
  chmod 755 "$state_dir"

  # 検査が結果の行を出さずに止まる（引数の誤り = exit 2）: 夜間は「途中で止まった（exit N）」と通知する
  rc=0
  out=$(NIGHTLY_ENV="TAKO_MOD_CHECK_TIMEOUT=x" run_nightly "$dir" --dry-run) || rc=$?
  assert_eq "(途中で止まる) 夜間リリースは exit 0" "0" "$rc"
  assert_contains "(途中で止まる) ERROR に理由" "$out" "ERROR: mod の検査が途中で止まった（exit 2。結果の行が無い"
  assert_contains "(途中で止まる) 通知の本文が空でない" "$(notices_of "$dir")" "mod の検査: 途中で止まった（exit 2。"
  assert_not_contains "(途中で止まる) 本文が空の通知を出さない" "$(notices_of "$dir")" 'notification "mod の検査: " with'
  assert_contains "(途中で止まる) リリースの判定へ進む" "$out" "DRY-RUN: ここで終了"
}

# --- #3154: 不合格を tako todo の 1 件へ --------------------------------------------
todo_state() { echo "$1/home/.claude-orchestrator/state/tako-mod-check-todo"; }
# todo <dir> count | open | <番号（最後は -1）> <欄>
todo() {
  python3 - "$@" <<'PY'
import json, os, sys
f = os.path.join(sys.argv[1], "todo.json")
tasks = json.load(open(f, encoding="utf-8")) if os.path.exists(f) else []
if sys.argv[2] == "count":
    print(len(tasks))
elif sys.argv[2] == "open":
    print(sum(t["status"] == "open" for t in tasks))
else:
    i = int(sys.argv[2])
    print(tasks[i][sys.argv[3]] if -len(tasks) <= i < len(tasks) else "（%d 番目の todo は無い）" % i)
PY
}
todo_counts() { echo "$(todo "$1" count) 件・未完了 $(todo "$1" open) 件"; }
close_todo() { env -u TAKO_SOCKET -u TAKO_PANE_ID HOME="$1/home" "$1/stub/tako" todo "done" "$2" > /dev/null; }
show_todo() { # <dir> <場面>
  [[ "${TAKO_3154_SHOW:-}" = 1 ]] || return 0
  printf '\n  ---- %s（todo %s）\n  題名: %s\n' "$2" "$(todo_counts "$1")" "$(todo "$1" -1 title)"
  todo "$1" -1 body | sed 's/^/  | /'
  echo
}
# night <dir> <YYYYMMDD>: その日の 5:00 の夜間を 1 回（変更なしの夜 = リリースの段には入らない）
night() {
  echo "$2" > "$1/stub/today"
  run_nightly "$1"
}
# fail_with <dir> <落ちるテストの名前 …>
fail_with() {
  local dir="$1"
  shift
  echo names > "$dir/stub/test_mode"
  printf '%s\n' "$@" > "$dir/stub/failing"
}
pass_all() { rm -f "${1:?}/stub/test_mode"; }
exists() { if [[ -e "$1" ]]; then echo yes; else echo no; fi; }

# --- Test 14: 1 晩目 → 2 晩目 → 顔ぶれが変わる → 合格 → また落ちる ----------------------
test_todo_streak() {
  echo ""
  echo "Test 14: 不合格が tako todo の 1 件になる → 続く晩は同じ 1 件が進む → 合格で書き換え → また落ちたら 1 晩目（#3154）"
  local dir out rc names i missing
  dir=$(make_env t14 1)
  out=$(night "$dir" 20261222)
  assert_contains "(合格) 合格の晩" "$out" "mod: 結果: 合格"
  assert_eq "(合格) 合格が続く晩は tako を呼ばない" "no" "$(exists "$dir/todo-calls")"
  assert_eq "(合格) 状態を作らない" "no" "$(exists "$(todo_state "$dir")")"

  # 1 晩目: 30 本落ちる（出力の末尾 20 行には 1 本も入らない）
  names=()
  for i in $(seq 1 30); do names+=("帯 > 落ちるテスト ${i} 番"); done
  fail_with "$dir" ${names[@]+"${names[@]}"}
  rc=0
  out=$(night "$dir" 20261223) || rc=$?
  assert_eq "(1 晩目) 夜間リリースは exit 0" "0" "$rc"
  missing=0
  for i in ${names[@]+"${names[@]}"}; do [[ "$out" == *"mod: 落ちた項目: test: ${i}"$'\n'* ]] || missing=$((missing + 1)); done
  assert_eq "(1 晩目) 落ちた 30 本の名前が全部ログに残る（残っていない本数）" "0" "$missing"
  assert_contains "(1 晩目) 記録にも残る" "$(state_of "$dir")" "failed_item=test: 帯 > 落ちるテスト 1 番"
  assert_eq "(1 晩目) todo は 1 件" "1 件・未完了 1 件" "$(todo_counts "$dir")"
  assert_contains "(1 晩目) ログに載せた id" "$out" "mod: tako todo へ載せた（u-1・1 晩目）"
  assert_eq "(1 晩目) 題名" "[tako mod の検査] 12/23 に不合格になりました（Claude Code 2.1.294）" "$(todo "$dir" 0 title)"
  assert_contains "(1 晩目) 本文に最後に合格した日" "$(todo "$dir" 0 body)" "最後に合格した日: 2026-12-22（Claude Code 2.1.294）"
  assert_contains "(1 晩目) 通知に何晩目かと todo" "$(notices_of "$dir")" "（1 晩目・tako todo の u-1）mod の検査: 不合格"

  # 2 晩目: 同じ 1 件の晩数が進む。同じ日にもう一度回しても進まない
  fail_with "$dir" "帯 > 1 行で足す" "ボタン > 押せる"
  night "$dir" 20261224 > /dev/null
  night "$dir" 20261224 > /dev/null
  assert_eq "(2 晩目) todo は 1 件のまま" "1 件・未完了 1 件" "$(todo_counts "$dir")"
  assert_eq "(2 晩目) 題名の晩数が進む（同じ日の 2 回目は数えない）" "[tako mod の検査] 12/23 から 2 晩続けて不合格です（Claude Code 2.1.294）" "$(todo "$dir" 0 title)"
  assert_contains "(2 晩目) 途中から落ちた項目に、いつからか" "$(todo "$dir" 0 body)" "- \`test: 帯 > 1 行で足す\`（12/24 から）"
  assert_not_contains "(2 晩目) 落ちなくなった項目は消える" "$(todo "$dir" 0 body)" "落ちるテスト"
  show_todo "$dir" "2 晩目"

  # 3 晩目: 本数は同じ 2 本のまま、1 本が別のテストへ入れ替わる。Claude Code の版も変わる
  echo 2.1.300 > "$dir/stub/version"
  fail_with "$dir" "帯 > 1 行で足す" "吹き出し > 右に寄せる"
  out=$(night "$dir" 20261225)
  assert_contains "(顔ぶれ) ログで分かる" "$out" "mod: 前の晩まで落ちていなかった項目が 1 件落ちた"
  assert_contains "(顔ぶれ) 本文に入れ替わった 1 本" "$(todo "$dir" 0 body)" "- \`test: 吹き出し > 右に寄せる\`（12/25 から）"
  assert_not_contains "(顔ぶれ) 本文から外れた 1 本" "$(todo "$dir" 0 body)" "ボタン > 押せる"
  assert_eq "(顔ぶれ) 晩数と版も新しくなる" "[tako mod の検査] 12/23 から 3 晩続けて不合格です（Claude Code 2.1.300）" "$(todo "$dir" 0 title)"
  assert_contains "(顔ぶれ) 原因の見立ても変わる" "$(todo "$dir" 0 body)" "Claude Code が新しくなっているので、その更新が原因かもしれません"
  assert_eq "(顔ぶれ) todo は 1 件のまま" "1 件・未完了 1 件" "$(todo_counts "$dir")"
  show_todo "$dir" "顔ぶれが変わった晩（3 晩目）"

  # 未実測の晩は数えない・触らない
  cp "$dir/todo.json" "$dir/todo.before"
  NIGHTLY_ENV="TAKO_CLAUDE_BIN=$dir/stub/no-such-claude" night "$dir" 20261226 > /dev/null
  assert_eq "(未実測) todo を触らない" "same" "$(cmp -s "$dir/todo.before" "$dir/todo.json" && echo same || echo changed)"

  pass_all "$dir"
  out=$(night "$dir" 20261227)
  assert_contains "(合格に戻る) ログ" "$out" "mod: 合格に戻ったので tako todo の u-1 を書き換えた"
  assert_eq "(合格に戻る) 題名" "[tako mod の検査] 12/27 の検査で合格に戻りました。閉じてください" "$(todo "$dir" 0 title)"
  assert_eq "(合格に戻る) 閉じるのは人（未完了のまま）" "1 件・未完了 1 件" "$(todo_counts "$dir")"
  assert_eq "(合格に戻る) 状態を消す" "no" "$(exists "$(todo_state "$dir")")"
  show_todo "$dir" "合格の晩"

  # 人が閉じないうちにまた落ちる: 同じ 1 件が新しい不合格（1 晩目）になる
  fail_with "$dir" "帯 > 1 行で足す"
  night "$dir" 20261228 > /dev/null
  assert_eq "(また落ちる) 閉じる前なら同じ 1 件" "1 件・未完了 1 件" "$(todo_counts "$dir")"
  assert_eq "(また落ちる) 1 晩目から数え直す" "[tako mod の検査] 12/28 に不合格になりました（Claude Code 2.1.300）" "$(todo "$dir" 0 title)"
  pass_all "$dir"
  night "$dir" 20261229 > /dev/null
  close_todo "$dir" u-1
  fail_with "$dir" "帯 > 1 行で足す"
  night "$dir" 20261230 > /dev/null
  assert_eq "(また落ちる) 閉じた後なら新しい 1 件" "2 件・未完了 1 件" "$(todo_counts "$dir")"
  assert_eq "(また落ちる) 新しい 1 件も 1 晩目" "[tako mod の検査] 12/30 に不合格になりました（Claude Code 2.1.300）" "$(todo "$dir" 1 title)"
  show_todo "$dir" "再び落ちた晩（前の 1 件は人が閉じた）= 1 晩目の形"

  # 合格に戻った晩に tako へ届かない: 次の合格の晩に書き換える。先にまた落ちたら 1 晩目から
  pass_all "$dir"
  echo down > "$dir/stub/todo_mode"
  out=$(night "$dir" 20261231)
  assert_contains "(合格なのに届かない) 次の晩に書き換えると書く" "$out" "mod: WARN: 合格に戻ったが、載せてある 1 件を書き換えられない"
  rm -f "${dir:?}/stub/todo_mode"
  cp "$(todo_state "$dir")" "$dir/state.passed"
  night "$dir" 20270101 > /dev/null
  assert_eq "(合格なのに届かない) 次の合格の晩に書き換わる" "[tako mod の検査] 1/1 の検査で合格に戻りました。閉じてください" "$(todo "$dir" 1 title)"
  assert_eq "(合格なのに届かない) 書き換えたら状態を消す" "no" "$(exists "$(todo_state "$dir")")"
  cp "$dir/state.passed" "$(todo_state "$dir")"
  fail_with "$dir" "帯 > 1 行で足す"
  night "$dir" 20270102 > /dev/null
  assert_eq "(合格なのに届かない) 先にまた落ちたら 1 晩目から" "[tako mod の検査] 1/2 に不合格になりました（Claude Code 2.1.300）" "$(todo "$dir" 1 title)"
}

# --- Test 15: 人が閉じた後も落ち続ける --------------------------------------------------
test_todo_closed() {
  echo ""
  echo "Test 15: 人が閉じた後も落ち続ける → 7 晩目か、新しい項目が落ちた晩にだけ載せ直す（#3154）"
  local dir out d
  dir=$(make_env t15 1)
  fail_with "$dir" "帯 > 1 行で足す"
  night "$dir" 20261201 > /dev/null
  close_todo "$dir" u-1
  for d in 02 03 04 05 06 07; do out=$(night "$dir" "202612$d"); done
  assert_eq "閉じてから 6 晩は載せ直さない（毎晩増えない）" "1 件・未完了 0 件" "$(todo_counts "$dir")"
  assert_contains "黙っている理由と、いつ載せ直すかをログに書く" "$out" "mod: u-1 は閉じられているので載せ直さない（閉じてから 6 晩目。7 晩目か、新しい項目が落ちた晩に載せ直す）"
  night "$dir" 20261208 > /dev/null
  assert_eq "7 晩目に載せ直す（黙り続けない）" "2 件・未完了 1 件" "$(todo_counts "$dir")"
  assert_contains "載せ直した 1 件は晩数を引き継ぐ" "$(todo "$dir" 1 title)" "12/1 から 8 晩続けて不合格です"
  assert_contains "載せ直した理由を本文の頭に書く" "$(todo "$dir" 1 body)" "前に閉じたタスク（u-1）の後も落ち続けているので、もう一度載せました。"
  show_todo "$dir" "閉じてから 7 晩目に載せ直した 1 件"
  night "$dir" 20261209 > /dev/null
  assert_eq "次の晩は載せ直した 1 件を書き換える" "2 件・未完了 1 件" "$(todo_counts "$dir")"

  close_todo "$dir" u-2
  night "$dir" 20261210 > /dev/null
  fail_with "$dir" "帯 > 1 行で足す" "吹き出し > 右に寄せる"
  echo down > "$dir/stub/todo_mode"
  night "$dir" 20261211 > /dev/null
  assert_eq "新しい項目が落ちたが載せられない晩" "2 件・未完了 0 件" "$(todo_counts "$dir")"
  rm -f "${dir:?}/stub/todo_mode"
  night "$dir" 20261212 > /dev/null
  assert_eq "新しい項目が落ちたら 7 晩を待たずに載せ直す（載せられなかった晩の次の晩でも）" "3 件・未完了 1 件" "$(todo_counts "$dir")"
  assert_contains "新しい項目が落ちたからだと書く" "$(todo "$dir" 2 body)" "前に閉じたタスク（u-2）には無かった項目が落ちたので、新しく載せました。"
  close_todo "$dir" u-3
  fail_with "$dir" "帯 > 1 行で足す"
  night "$dir" 20261213 > /dev/null
  fail_with "$dir" "帯 > 1 行で足す" "吹き出し > 右に寄せる"
  night "$dir" 20261214 > /dev/null
  assert_eq "落ちたり通ったりする項目を、毎回新しいとは数えない" "3 件・未完了 0 件" "$(todo_counts "$dir")"
}

# --- Test 16: 載せられない晩 ------------------------------------------------------------
test_todo_unreachable() {
  echo ""
  echo "Test 16: tako todo へ載せられない晩 → 夜間リリースは止まらず、次の晩に正しい晩数で載る（#3154）"
  local dir out rc start took
  dir=$(make_env t16 1)
  fail_with "$dir" "帯 > 1 行で足す"
  echo down > "$dir/stub/todo_mode"
  rc=0
  out=$(night "$dir" 20261201) || rc=$?
  assert_eq "(GUI が居ない) 夜間リリースは exit 0" "0" "$rc"
  assert_contains "(GUI が居ない) リリースの判定へ進む" "$out" "SKIP: 変更なし"
  assert_contains "(GUI が居ない) 理由と、次の晩に載せることをログに書く" "$out" "mod: ERROR: tako todo へ載せられない（GUI が居ない等）: tako の GUI へ繋がらない。次の晩にもう一度載せる"
  assert_contains "(GUI が居ない) 通知でも分かる" "$(notices_of "$dir")" "（1 晩目・tako todo へ載せられなかった）mod の検査: 不合格"
  assert_eq "(GUI が居ない) todo は無い" "0 件・未完了 0 件" "$(todo_counts "$dir")"

  echo hang > "$dir/stub/todo_mode"
  start=$SECONDS
  rc=0
  out=$(NIGHTLY_ENV="TAKO_NIGHTLY_TODO_TIMEOUT=2" night "$dir" 20261202) || rc=$?
  took=$((SECONDS - start))
  assert_eq "(返らない) 夜間リリースは exit 0" "0" "$rc"
  assert_contains "(返らない) 打ち切ったと書く" "$out" "tako todo list が 2 秒で返らない"
  assert_eq "(返らない) 夜間リリースを待たせない（60 秒以内）" "yes" "$(if [[ "$took" -le 60 ]]; then echo yes; else echo "${took} 秒"; fi)"
  assert_eq "(返らない) 固まった tako とその子を残さない" "" "$(sandbox_pids "$dir/stub/hang")"

  rm -f "${dir:?}/stub/todo_mode"
  night "$dir" 20261203 > /dev/null
  assert_eq "(届く晩) 1 件だけ載る" "1 件・未完了 1 件" "$(todo_counts "$dir")"
  assert_contains "(届く晩) 載せられなかった 2 晩も数えている" "$(todo "$dir" 0 title)" "12/1 から 3 晩続けて不合格です"
  show_todo "$dir" "載せられない晩が 2 回続いた後の 1 件"

  # 検査が結果を出さずに止まる晩も、同じ 1 件に載る
  NIGHTLY_ENV="TAKO_MOD_CHECK_TIMEOUT=x" night "$dir" 20261204 > /dev/null
  assert_contains "(途中で止まる) 題名" "$(todo "$dir" 0 title)" "12/1 から 4 晩続けて合格していません（今回は検査が途中で止まりました）"
  assert_contains "(途中で止まる) 項目" "$(todo "$dir" 0 body)" "検査が途中で止まった（終了コード 2）"
  show_todo "$dir" "検査が途中で止まった晩"

  # dry-run と、反映の段が丸ごと無い（共有ツリーが古い）晩
  cp "$dir/todo.json" "$dir/todo.before"
  out=$(run_nightly "$dir" --dry-run)
  assert_contains "(dry-run) 触らないと書く" "$out" "DRY-RUN: mod の検査の結果を tako todo へ反映しない"
  rm -f "${dir:?}/repo/scripts/lib/nightly_mod_todo.py"
  rc=0
  out=$(night "$dir" 20261205) || rc=$?
  assert_eq "(段が無い) 夜間リリースは exit 0" "0" "$rc"
  assert_contains "(段が無い) WARN を書く" "$out" "WARN: scripts/lib/nightly_mod_todo.py が無い"
  assert_eq "(dry-run / 段が無い) todo は変わらない" "same" "$(cmp -s "$dir/todo.before" "$dir/todo.json" && echo same || echo changed)"
}

# --- Test 17: 状態が無い・空・壊れている・古い形 ----------------------------------------------
test_todo_state_forms() {
  echo ""
  echo "Test 17: 状態が無い・空・壊れている・古い形 → 夜間リリースは止まらず 1 件だけ載る（#3154）"
  local dir out rc form state record
  dir=$(make_env t17 1)
  state=$(todo_state "$dir")
  record="$dir/home/.claude-orchestrator/state/tako-mod-check"
  fail_with "$dir" "帯 > 1 行で足す"
  mkdir -p "$(dirname "$state")"
  for form in 無い 空 壊れている 読めない 古い形; do
    rm -f "${dir:?}/todo.json" "${state:?}" "${record:?}"
    case "$form" in
      無い) ;;
      空) : > "$state"; : > "$record" ;;
      壊れている)
        printf 'since=きのう\nnights=-3\nlast=2026-99-99\nitem=\n\377\376=\001\n' > "$state"
        printf -- '--rc 0 \377\376\001壊れた記録\nresult\nchecked_at=???\n' > "$record"
        ;;
      読めない) echo x > "$state"; echo x > "$record"; chmod 000 "$state" "$record" ;;
      # この仕組みが入る前の版が書いた記録（11/14 から落ち続けているときの実物の形。failed_item= が無い）
      古い形)
        printf '%s\n' '# tako mod の検査（scripts/check-claude-mod.sh --record。Issue #1892）の直近の結果。手で書き換えない' \
          checked_at=2026-12-22T05:00:06+0900 result=fail claude_version=2.1.353 'claude_path=~/.local/bin/claude' \
          mod_source=origin/main@347bb2e mod_tree=a575af10 validate=fail test=fail skills_dir=pass \
          'summary=不合格 — claude 2.1.353 で validate・test が落ちた' last_pass_at=2026-11-13T05:00:09+0900 \
          last_pass_claude_version=2.1.322 last_pass_mod_tree=a575af10 > "$record"
        ;;
    esac
    rc=0
    out=$(night "$dir" 20261223) || rc=$?
    assert_eq "(${form}) 夜間リリースは exit 0" "0" "$rc"
    assert_contains "(${form}) リリースの判定へ進む" "$out" "SKIP: 変更なし"
    if [[ "$form" = 古い形 ]]; then
      assert_eq "(${form}) 前の晩から落ちていたことを題名に出す" "[tako mod の検査] 12/22 以前から 2 晩以上続けて不合格です（Claude Code 2.1.294）" "$(todo "$dir" 0 title)"
      assert_contains "(${form}) 最後に合格した日を引き継ぐ" "$(todo "$dir" 0 body)" "最後に合格した日: 2026-11-13（Claude Code 2.1.322）"
      show_todo "$dir" "この仕組みが入る前から落ちていたとき"
    else
      assert_eq "(${form}) 1 晩目として載る" "[tako mod の検査] 12/23 に不合格になりました（Claude Code 2.1.294）" "$(todo "$dir" 0 title)"
    fi
    night "$dir" 20261224 > /dev/null
    assert_eq "(${form}) 次の晩も 1 件のまま" "1 件・未完了 1 件" "$(todo_counts "$dir")"
  done

  # 続いている途中で状態だけを失う: 未完了の 1 件を題名の頭で見つけて書き換える（重ねない）
  echo "これは状態ではない" > "$state"
  out=$(night "$dir" 20261225)
  assert_contains "(途中で失う) 数え直すと書く" "$out" "WARN: 続けて落ちた晩数の記録を読めないので数え直す"
  assert_eq "(途中で失う) todo は 1 件のまま" "1 件・未完了 1 件" "$(todo_counts "$dir")"
}

# --- Test 18: 通知の記録 -----------------------------------------------------------------
test_notify_logged() {
  echo ""
  echo "Test 18: 通知を出したことと osascript の失敗がログに残る（#3154）"
  local dir rc=0 log_file
  dir=$(make_env t18 1)
  log_file="$dir/home/.claude-orchestrator/logs/tako-nightly-release.log"
  fail_with "$dir" "帯 > 1 行で足す"
  night "$dir" 20261201 > /dev/null
  assert_contains "出したことをログに書く" "$(cat "$log_file")" "通知を出した（集中モード等で画面に出ないことがある）: （1 晩目・tako todo の u-1）mod の検査"
  : > "$dir/stub/osascript_fail"
  night "$dir" 20261202 > /dev/null || rc=$?
  assert_eq "通知を出せなくても夜間リリースは exit 0" "0" "$rc"
  assert_contains "失敗の理由をログに書く" "$(cat "$log_file")" "WARN: 通知を出せない（osascript が exit 1: execution error: 通知を出せない (-1)）: （2 晩目"
}

test_assert_helpers
test_pass
test_broken_registration
test_claude_update_breaks
test_no_claude
test_timeout
test_release_not_blocked
test_runs_on_no_change_night
test_standalone
test_reworded
test_skills_dir
test_record_unusable
test_todo_streak
test_todo_closed
test_todo_unreachable
test_todo_state_forms
test_notify_logged
test_real_claude

echo ""
echo "================================"
echo "  結果: ${PASS} pass / ${FAIL} fail / 未実測 ${UNMEASURED}"
echo "================================"
[[ $FAIL -eq 0 ]]
