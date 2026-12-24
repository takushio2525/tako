#!/usr/bin/env bash
# test-mobile-save-eol-3192.sh — #3192: スマホからの保存が、触っていない行の改行と先頭の BOM を変えないことの
# 実経路テスト
#
# 隔離した tako-app + 隔離した remote daemon に、本物の PWA（Playwright の Chromium。`/api/*` を daemon へ中継）を
# 繋ぎ、`#/files` で開く → 先頭へ打つ → 保存する、を続けて 2 回通して、保存先のバイト列を前後で比べる。
# 保存先はローカルのフォルダと、偽の ssh / sftp の先（砂場の中の小さな「リモート」。どこへも繋がない）の 2 つ。
#   CRLF / 改行が混ざったファイル / LF / BOM 付き（BOM の前へ打つ・BOM を消す）/ 数万行（ローカルだけ）
# fixed の段は打った文字だけが増え、legacy の段（daemon に `TAKO_3192_LEGACY=1`）は改行が全部 LF になる。
# 最後に、開いた後に他人が変えたファイルへの保存が断られること（409）を見る。
#
# **本番の tako・daemon・tailscale・serve 設定・本物の ssh 先・`~/.ssh` には触らない**: HOME / data / state /
# discovery は mktemp 配下、tailscale / ssh / sftp は偽物。落とすのは自分で起こした pid だけ。窓は常設の
# 仮想ディスプレイ（tako-vd）へ出る。用意できなければ終了コード 4（未実測）で終わる。
#
# CI には登録しない（GUI が要る）。GUI の要らない所の担保は `tako-core` の `text_edit::textarea` の単体・
# `crates/tako-control/tests/remote_files_write_e2e.rs`（実 HTTP）・PWA の `e2e/files-eol-3192.spec.js`。
#
# 使い方: bash scripts/test-mobile-save-eol-3192.sh   （ONLY=fixed|legacy で片方だけ・DUMP_DIR=<dir> で画像を残す）
set -uo pipefail
export TAKO_LANG=ja

# **本番 GUI を指す env を最初に落とす**（#1449 / #1450 で本番にペインが漏れた実例が 2 件）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL TAKO_CLI \
  CLAUDE_CODE_PLUGIN_DIRS CLAUDE_CONFIG_DIR TAKO_3192_LEGACY TAKO_3190_LEGACY TAKO_966_LEGACY TAKO_OFFLOAD
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ONLY="${ONLY:-}"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
check_eq() {
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi
}
want() { [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]; }

if [ ! -d "$REPO_ROOT/web/tako-remote/node_modules" ]; then
  echo "web/tako-remote/node_modules が無い（cd web/tako-remote && npm ci）" >&2
  exit 1
fi

# `/tmp` 直下に取る（daemon の待ち受けと tmux が sun_path の上限に当たらない長さ。#1441）
TMP="$(mktemp -d /tmp/tk3192-XXXXXX)"
DUMP_DIR="${DUMP_DIR:-$TMP/dump}"
APP_PID=""
FAKE_DIR="$TMP/fake"
FAKE_HOST="fakehost3192"
REMOTE_DIR="/home/testuser"
mask() { sed -e "s#${TMP}#<TMP>#g" -e "s#$(id -un)#<user>#g"; }

stop_daemon() {
  if [ -s "$TMP/remote/tako-remote.pid" ]; then "$TAKO_BIN" remote stop > /dev/null 2>&1 || true; fi
}
cleanup() {
  stop_daemon
  stop_isolated_gui "$APP_PID"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
# shellcheck source=lib/exit-guard.sh
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "スマホからの保存と改行（#3192）の実経路テスト"
# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1

# --- 偽の tailscale / ssh / sftp / ログインシェル ---------------------------------------
mkdir -p "$TMP/home" "$TMP/stubs" "$TMP/ts" "$TMP/work" "$FAKE_DIR/remote$REMOTE_DIR" "$DUMP_DIR"
# 偽の tailscale は PATH の外に置く。隔離中の門（#2619）は PATH で引ける `tailscale` を本物とみなし、
# `TAKO_TAILSCALE_BIN` が同じファイルを指していると serve を断る
echo '{}' > "$TMP/ts/serve.json"
cat > "$TMP/ts/tailscale" <<'SH'
#!/bin/sh
STATE="$(dirname "$0")"
[ "${1:-}" = "--socket" ] && shift 2
NODE="fake-3192.tailfake.ts.net"
case "${1:-}" in
  --version) echo "1.0.0-fake" ;;
  status)
    printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE" ;;
  whois)
    printf '{"Node":{"StableID":"nFAKE3192","Name":"iphone.tailfake.ts.net.","Hostinfo":{"Hostname":"iPhone"}},"UserProfile":{"LoginName":"tester@example.com"}}\n' ;;
  serve)
    case "${2:-}" in
      status) cat "$STATE/serve.json" ;;
      --bg)
        printf '{"TCP":{"443":{"HTTPS":true}},"Web":{"%s:443":{"Handlers":{"/":{"Proxy":"%s"}}}}}\n' "$NODE" "${4:-}" > "$STATE/serve.json" ;;
      --https=443) echo '{}' > "$STATE/serve.json" ;;
      *) exit 1 ;;
    esac ;;
  *) exit 1 ;;
esac
SH
# 偽の ssh。ControlMaster は ControlPath の場所に印を置くだけ（#3191 のスクリプトと同じ作り）
cat > "$TMP/stubs/ssh" <<'SH'
#!/bin/sh
cp=""; op=""; master=0; prev=""
for a in "$@"; do
  case "$a" in
    ControlPath=*) cp="${a#ControlPath=}"; cp="${cp#\"}"; cp="${cp%\"}" ;;
    -N) master=1 ;;
  esac
  [ "$prev" = "-O" ] && op="$a"
  prev="$a"
done
if [ "$op" = exit ]; then [ -n "$cp" ] && rm -f "$cp"; exit 0; fi
if [ "$op" = check ]; then [ -n "$cp" ] && [ -e "$cp" ] && exit 0; exit 255; fi
if [ "$master" = 1 ]; then [ -n "$cp" ] && : > "$cp"; exit 0; fi
echo "fake ssh (#3192): $*"
exit 255
SH
cat > "$TMP/stubs/sftp" <<SH
#!/bin/sh
exec /usr/bin/perl "$TMP/stubs/sftp.pl" "\$@"
SH
# 偽の sftp（バッチを stdin から読み、`$FAKE_DIR/remote` を相手のファイルシステムとして読み書きする）
cat > "$TMP/stubs/sftp.pl" <<'PL'
use strict;
use warnings;
use File::Copy qw(copy);
my $fake = $ENV{FAKE_DIR} or die "FAKE_DIR が無い\n";
my $root = "$fake/remote";
my @lines = <STDIN>;
sub args {
  my $s = shift;
  my @out;
  while ($s =~ /\G\s*(?:"((?:[^"\\]|\\.)*)"|(\S+))/gc) {
    my $v = defined $1 ? $1 : $2;
    $v =~ s/\\(.)/$1/g;
    push @out, $v;
  }
  return @out;
}
sub row {
  my ($path, $name) = @_;
  my $dir = -d $path;
  my $size = $dir ? 96 : (-s $path || 0);
  return sprintf("%s    1 fake     staff    %8d Nov 17 10:00 %s\n", $dir ? 'drwxr-xr-x' : '-rw-r--r--', $size, $name);
}
my $rc = 0;
$| = 1;
for my $line (@lines) {
  chomp $line;
  print "sftp> $line\n";
  my $soft = ($line =~ s/^-//);
  my ($cmd, @a) = args($line);
  next unless defined $cmd;
  last if $cmd eq 'bye';
  my $ok = 1;
  if ($cmd eq 'pwd') {
    print "Remote working directory: /home/testuser\n";
  } elsif ($cmd eq 'ls') {
    my $p = $a[-1];
    my $l = "$root$p";
    if (-d $l) {
      print row($l, '.'), row($l, '..');
      opendir(my $d, $l);
      for my $n (sort grep { !/^\./ } readdir $d) { print row("$l/$n", $n) }
    } elsif (-e $l) {
      (my $base = $p) =~ s{.*/}{};
      print row($l, $base);
    } else {
      print STDERR "Can't ls: \"$p\" not found\n";
      $ok = 0;
    }
  } elsif ($cmd eq 'get') {
    my ($r, $loc) = @a;
    copy("$root$r", $loc) or do { print STDERR "File \"$r\" not found.\n"; $ok = 0 };
  } elsif ($cmd eq 'put') {
    my ($loc, $r) = @a;
    copy($loc, "$root$r") or $ok = 0;
  } elsif ($cmd eq 'rename') {
    rename("$root$a[0]", "$root$a[1]") or $ok = 0;
  } elsif ($cmd eq 'rm') {
    unlink "$root$a[0]";
  }
  if (!$ok && !$soft) { $rc = 1; last }
}
exit $rc;
PL
# 偽のログインシェル: `command -v ssh` / `sftp` には偽物を答える。それ以外は /bin/sh
cat > "$TMP/stubs/isosh" <<SH
#!/bin/sh
if [ "\$1" = "-l" ]; then shift; fi
case "\$*" in
  *"command -v ssh"*) echo "$TMP/stubs/ssh"; exit 0 ;;
  *"command -v sftp"*) echo "$TMP/stubs/sftp"; exit 0 ;;
esac
exec /bin/sh "\$@"
SH
fake_exec_warm "$TMP/ts/tailscale" "$TMP/stubs/ssh" "$TMP/stubs/sftp" "$TMP/stubs/isosh" || exit 1

# --- 隔離した環境 -----------------------------------------------------------------------
REAL_HOME="$HOME"
# node の置き場は PATH を絞る前に覚える（Playwright だけが使う）
NODE_DIR="$(dirname "$(command -v node 2>/dev/null || echo /usr/local/bin/node)")"
# 隔離 GUI と daemon から見えるのは偽物と OS の同梱品だけ（本物の claude ほかを起こさない）
TOOLS="/usr/bin:/bin:/usr/sbin:/sbin"
export HOME="$TMP/home" SHELL="$TMP/stubs/isosh" PATH="$TMP/stubs:$TOOLS" FAKE_DIR
export TAKO_ISOLATED=1 TAKO_PERSIST=0 TAKO_AUTO_RENAME=0
export TAKO_DATA_DIR="$TMP/data" TAKO_DISCOVERY_DIR="$TMP/disc" TAKO_REMOTE_STATE_DIR="$TMP/remote"
export TAKO_ORCHESTRATOR_DIR="$TMP/orch" TAKO_SESSIONS_FILE="$TMP/sessions.yaml"
export TAKO_PANE_LOG_DIR="$TMP/panelogs" TAKO_WORKERS_FILE="$TMP/workers.yaml"
export TAKO_TMUX_SOCKET="tk3192-$$" TAKO_TAILSCALE_BIN="$TMP/ts/tailscale"
# #841: ループバック TCP では接続元プロセスを検証する。serve の代わりに繋ぐのは curl と Playwright の中継（node）
export TAKO_REMOTE_TRUSTED_PEER_NAMES="curl,node"
# #1452: 承認は「呼び出し元が tako-app か」も見る。この隔離環境では curl を GUI 側として名乗る
export TAKO_REMOTE_TRUSTED_ADMIN_NAMES="curl"
mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_REMOTE_STATE_DIR" "$TAKO_ORCHESTRATOR_DIR"
for name in ssh sftp; do
  case "$(command -v "$name")" in
    "$TMP"/*) : ;;
    *) echo "砂場の PATH の $name が偽物でない"; exit 1 ;;
  esac
done
for name in tailscale claude; do
  if command -v "$name" > /dev/null 2>&1; then echo "砂場の PATH に $name が居る"; exit 1; fi
done

echo "== 準備: 隔離した tako-app"
rc=0
launch_isolated_gui "$TMP/app.log" || rc=$?
if [ "$rc" -ne 0 ]; then
  echo "未実測: 隔離 GUI を立てられない（終了コード ${rc}）"
  exit "$rc"
fi
APP_PID="$ISOLATED_GUI_PID"
wait_isolated_gui "$TMP/app.log" || exit 1
BOOT_TABS="$("$TAKO_BIN" list | jq '.tabs | length')"
if [ "$BOOT_TABS" != 1 ]; then
  echo "繋がった先が隔離インスタンスではない（タブ ${BOOT_TABS} 枚）。本番 GUI を触る恐れがあるので中止する"
  exit 1
fi
"$TAKO_BIN" tree add "$TMP/work" > "$TMP/tree.log" 2>&1 || { fail "ツリーへ足せない"; mask < "$TMP/tree.log"; exit 1; }
"$TAKO_BIN" remote-folder open "$FAKE_HOST" "$REMOTE_DIR" --no-terminal > "$TMP/ssh.log" 2>&1 \
  || { fail "偽の SSH 先を開けない"; mask < "$TMP/ssh.log"; exit 1; }
pass "隔離した tako-app に、ローカルのフォルダと偽の SSH 先を開いた"

# --- daemon -----------------------------------------------------------------------------
HOST_HDR="fake-3192.tailfake.ts.net"
api() {
  local method="$1" path="$2" body="${3:-}"
  set -- -s -o "$TMP/body" -w '%{http_code}' -X "$method" "$BASE$path" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR"
  [ -n "$body" ] && set -- "$@" -H 'Content-Type: application/json' --data-binary "$body"
  curl "$@"
}
# 隔離した daemon を起こし、スマホの役を interact で登録する。追加の env は引数で渡す
start_daemon() {
  local i code
  rm -f "${TAKO_REMOTE_STATE_DIR:?}/tako-remote.port"
  env ${@+"$@"} "$TAKO_BIN" remote start > "$TMP/daemon.log" 2>&1 \
    || { fail "daemon を起こせない"; mask < "$TMP/daemon.log"; return 1; }
  for i in $(seq 1 200); do
    [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.port" ] && break
    sleep 0.1
  done
  PORT="$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.port" 2>/dev/null || true)"
  [ -n "$PORT" ] || { fail "daemon の port が読めない"; return 1; }
  BASE="http://127.0.0.1:$PORT"
  for i in $(seq 1 100); do
    [ "$(api GET /api/health)" = 200 ] && break
    sleep 0.1
  done
  api POST /api/pair '{"name":"iPhone","role":"interact"}' > /dev/null
  curl -s -o /dev/null -X POST "$BASE/api/admin/pair/approve" \
    -H "X-Tako-Admin: $(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.token")" \
    -H 'Content-Type: application/json' -d '{"device_id":"nFAKE3192","role":"interact"}'
  code="$(api GET /api/files)"
  LOCAL_ROOT="$(jq -r 'first(.roots[] | select(.ssh != true and .name == "work") | .id) // ""' < "$TMP/body")"
  SSH_ROOT="$(jq -r 'first(.roots[] | select(.ssh == true) | .id) // ""' < "$TMP/body")"
  if [ -z "$LOCAL_ROOT" ] || [ -z "$SSH_ROOT" ]; then
    fail "ルートの一覧にローカルと SSH 先が揃わない（HTTP ${code}）"
    mask < "$TMP/body"
    return 1
  fi
}

# --- 手順の部品 ---------------------------------------------------------------------------
hex() { xxd -p < "$1" | tr -d '\n'; }
hex_of() { printf "$1" | xxd -p | tr -d '\n'; }
dir_of() { if [ "$1" = local ]; then echo "$TMP/work"; else echo "$FAKE_DIR/remote$REMOTE_DIR"; fi; }
BOM='\357\273\277'
# 名前 | 元の中身 | BOM を消すか | fixed の期待 | legacy の期待（printf の書式）
CASES="crlf.bat|a\r\nb\r\nc\r\n|0|YXa\r\nb\r\nc\r\n|YXa\nb\nc\n
mixed.txt|a\r\nb\nc\rd\r\n|0|YXa\r\nb\nc\rd\r\n|YXa\nb\nc\nd\n
lf.txt|a\nb\n|0|YXa\nb\n|YXa\nb\n
bom-front.csv|${BOM}a\r\nb\r\n|0|${BOM}YXa\r\nb\r\n|${BOM}X${BOM}a\nb\n
bom-drop.csv|${BOM}a\r\nb\r\n|1|${BOM}YXa\r\nb\r\n|${BOM}Xa\nb\n"

big_lines() { perl -e 'binmode STDOUT; for my $i (0 .. 29999) { print "line $i", ($i % 3 == 1 ? "\n" : "\r\n") }'; }

# 開いているプレビューを全部閉じる
close_previews() {
  local pane
  for pane in $("$TAKO_BIN" list | jq -r '.tabs[].panes[] | select(.preview != null) | .id'); do
    "$TAKO_BIN" close --pane "$pane" > /dev/null || fail "プレビューのペイン ${pane} を閉じられない"
  done
}

#   phase <段> [daemon の env…]
#
# 保存先のプレビューは同じペインを使い回す。SSH 先のファイルを出したペインで続けてローカルのファイルを
# 開いて保存すると SSH 先のほうへも書かれる（#3192 とは別の不具合）ので、段の頭でプレビューを閉じ、
# ローカルを全部済ませてから SSH 先へ進む
phase() {
  local phase="$1" site name file drop fixed legacy expect plan="" pw_rc=0 got want_saves
  shift
  echo "== ${phase}: daemon を起こし、PWA で開く → 直す → 保存する、を続けて 2 回"
  close_previews
  start_daemon ${@+"$@"} || return
  big_lines > "$TMP/work/big.txt"
  plan="$(jq -cn --arg root "$LOCAL_ROOT" '{name:"local-big.txt",root:$root,file:"big.txt",dropFirst:false}')"
  for site in local ssh; do
    while IFS='|' read -r name file drop fixed legacy; do
      # shellcheck disable=SC2059
      printf "$file" > "$(dir_of "$site")/$name"
      plan="$plan$(jq -cn --arg name "$site-$name" --arg root "$([ "$site" = local ] && echo "$LOCAL_ROOT" || echo "$SSH_ROOT")" \
        --arg file "$name" --argjson drop "$drop" '{name:$name,root:$root,file:$file,dropFirst:($drop==1)}')"
    done <<< "$CASES"
  done
  plan="$(printf '%s' "$plan" | jq -cs .)"
  (
    cd "$REPO_ROOT/web/tako-remote" &&
    HOME="$REAL_HOME" PATH="$NODE_DIR:$TOOLS" TAKO_PWA_PORT="${TAKO_PWA_PORT:-5392}" \
    TAKO_EVIDENCE_DIR="$DUMP_DIR/$phase" \
    TAKO_3192_LIVE_BASE="$BASE" TAKO_3192_LIVE_HOST="$HOST_HDR" TAKO_3192_LIVE_PLAN="$plan" \
    npx playwright test e2e/files-eol-3192-live.spec.js --reporter=line --workers=1 --output="$TMP/pw-out"
  ) > "$TMP/pw-$phase.log" 2>&1 || pw_rc=$?
  check_eq "$phase: Playwright（Chromium）の操作が最後まで通る" 0 "$pw_rc"
  if [ "$pw_rc" != 0 ]; then grep -vE '^\s*$' "$TMP/pw-$phase.log" | mask | tail -n 40 | sed 's/^/      /'; fi

  for site in local ssh; do
    while IFS='|' read -r name file drop fixed legacy; do
      expect="$fixed"
      want_saves='["ok","ok"]'
      if [ "$phase" = legacy ]; then
        expect="$legacy"
        # 応答の検証子が書いた中身のものでないので、BOM 付きは 2 回目を断られる
        case "$name" in bom-*) want_saves='["ok","error"]' ;; esac
      fi
      got="$(hex "$(dir_of "$site")/$name")"
      echo "    $site $name: $(hex_of "$file") → $got"
      check_eq "$phase: $site の $name のバイト列" "$(hex_of "$expect")" "$got"
      got="$(sed -n "s/^.*TAKO_3192_SAVE $site-$name //p" "$TMP/pw-$phase.log")"
      check_eq "$phase: $site の $name を続けて 2 回保存した結果" "$want_saves" "$(printf '%s' "$got" | jq -c .saves 2>/dev/null)"
      check_eq "$phase: $site の $name は打って消しただけでは保存を押せない" true \
        "$(printf '%s' "$got" | jq -r .undoDisabled 2>/dev/null)"
    done <<< "$CASES"
  done
  if [ "$phase" = fixed ]; then
    { printf 'YX'; big_lines; } > "$TMP/big.want"
  else
    { printf 'YX'; big_lines | tr -d '\r'; } > "$TMP/big.want"
  fi
  if cmp -s "$TMP/big.want" "$TMP/work/big.txt"; then
    pass "$phase: local の big.txt（3 万行・改行が混在）は期待どおり"
  else
    fail "$phase: local の big.txt（3 万行・改行が混在）が期待と違う"
  fi

  if [ "$phase" = fixed ]; then conflicts; fi
  stop_daemon
}

# 開いた後に他人が変えたファイルへの保存は断る（改行だけの違いでも）
conflicts() {
  local site root path etag code
  for site in local ssh; do
    if [ "$site" = local ]; then root="$LOCAL_ROOT"; else root="$SSH_ROOT"; fi
    path="$(dir_of "$site")/crlf.bat"
    printf 'a\r\nb\r\n' > "$path"
    api GET "/api/files/content?root=$root&path=crlf.bat" > /dev/null
    etag="$(jq -r .etag < "$TMP/body")"
    printf 'a\nb\n' > "$path"
    code="$(api PUT "/api/files/content?root=$root&path=crlf.bat" "$(jq -cn --arg e "$etag" '{text:"Xa\nb\n",etag:$e}')")"
    check_eq "fixed: $site で外で変わったファイルへの保存は断る" "409 conflict $(hex_of 'a\nb\n')" \
      "$code $(jq -r .kind < "$TMP/body") $(hex "$path")"
  done
}

if want fixed; then phase fixed; fi
if want legacy; then phase legacy TAKO_3192_LEGACY=1; fi
if grep -q panicked "$TMP/app.log"; then fail "GUI のログに panic がある"; else pass "GUI のログに panic が無い"; fi

echo
echo "結果: PASS ${PASS} / FAIL ${FAIL}"
[ "$FAIL" -eq 0 ] || exit 1
tako_exit 0
