#!/usr/bin/env bash
# tako:run bash scripts/test-remote-upload-3055.sh
#
# test-remote-upload-3055.sh — スマホの添付（remote daemon の `POST /api/upload`）が同じ名前を上書きせず、
# 置き場（`.tako-remote-uploads/`）に `.gitignore` を置くかの実経路テスト（#3055）
#
# 本物の daemon（`tako remote start` → `tako remote serve`・偽の tailscale・ループバックの待ち受け）へ、curl で
# PWA の `client.upload` と同じ multipart（`file` + `pane`）を送り、置き場の中身（ファイル数・中身・`.gitignore`）を
# 数える。daemon がペインの作業ディレクトリを引く先（tako-app の IPC の `list`）は**偽の app**（perl の Unix
# ソケット）が答える = GUI を立てない（仮想ディスプレイが要らない。受け取りの本体は daemon の中だけで走る）。
#
# 段:
#   fixed  修正後の daemon: 別フォルダの同じ名前（same.txt）を 2 回送る → 返る path が `same.txt` / `same-2.txt`・
#          置き場は `.gitignore` + 2 件・1 件目の中身が残る。`.gitignore` の無い既存の置き場へ送ると置かれる
#   ab     同じバイナリの `TAKO_3055_LEGACY=1` の daemon: 返る path が 2 回とも `same.txt`・置き場は 1 件で中身は 2 件目・
#          `.gitignore` が無い（= 修正前の挙動）
# `BEFORE=1` を付けると、`TAKO_BIN` に渡した修正前のバイナリ（origin/main）の daemon で fixed 段の測り方を回し、
# 修正前の挙動（ab と同じ答え）を期待する。
#
# **本番の tako / tailscale / remote には触らない**: tailscale の呼び出しは偽物へ、HOME / state / data / discovery /
# tmux は mktemp 配下と専用ソケット。落とすのは自分で起こした pid とソケットだけ（pkill / killall は使わない）。
#
# 使い方: bash scripts/test-remote-upload-3055.sh   （ONLY=fixed|ab で 1 段だけ・KEEP=1 で一時 dir を残す）
#         BEFORE=1 TAKO_BIN=<修正前の tako> bash scripts/test-remote-upload-3055.sh
# **CI には登録しない**（実 daemon と curl が要る）。CI 側の担保は単体 `remote::upload_tests`（実の待ち受けへ
# 同じ名前を 2 回送る形を含む）と番犬 `issue3055_upload_single_writer_watchdog`。
set -uo pipefail

# 本番 GUI を指す env を最初に落とす（#1449 / #1450 / #1970）
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_ORCHESTRATOR_ROLE TAKO_MCP_URL TAKO_CLI \
  TAKO_ORCHESTRATOR_DIR TAKO_DISCOVERY_DIR TAKO_3055_LEGACY
unset CLAUDE_CODE_CHILD_SESSION CLAUDE_CODE_SESSION_ID CLAUDECODE

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$REPO_ROOT/scripts/lib/queue.sh" # run_heavy = 重い処理を順番待ちへ（#1994）
. "$REPO_ROOT/scripts/lib/fake-exec.sh" # fake_exec_warm = 作りたてのスタブに実行権を付けて空打ちする（#2222）
ONLY="${ONLY:-}"
BEFORE="${BEFORE:-}"
PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); echo "  [OK] $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  [NG] $1"; }
# 通った行にも実際の値を出す = 実測の証拠として読める
check_eq() { if [ "$2" = "$3" ]; then pass "$1 → '${3}'"; else fail "$1（期待 '${2}' / 実際 '${3}'）"; fi; }
want() { [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]; }

command -v jq >/dev/null 2>&1 || { echo "未実測: jq が無い"; exit 3; }
command -v perl >/dev/null 2>&1 || { echo "未実測: perl が無い（偽の app に使う）"; exit 3; }
command -v curl >/dev/null 2>&1 || { echo "未実測: curl が無い"; exit 3; }
command -v tmux >/dev/null 2>&1 || { echo "未実測: tmux が無い（daemon の起動門が器を見る）"; exit 3; }

# --- 対象バイナリ（HOME を差し替える前にビルドする = ツールチェーンを本物の HOME で引く） ------------
TAKO_BIN="${TAKO_BIN:-$REPO_ROOT/target/debug/tako}"
if [ -z "$BEFORE" ]; then
  echo "tako CLI をビルドします（${TAKO_BIN}）…"
  (cd "$REPO_ROOT" && run_heavy cargo build -p tako-cli --quiet) || { echo "ビルドできない"; exit 1; }
fi
[ -x "$TAKO_BIN" ] || { echo "tako CLI が見つからない: $TAKO_BIN"; exit 1; }

# `/tmp` 直下に短く取る（daemon の待ち受けと偽の app のソケットが sun_path の上限に当たらない。#1441）
TMP="$(mktemp -d /tmp/tk3055-XXXXXX)"
TMP="$(cd "$TMP" && pwd -P)"
TMUX_SOCKET="tk3055-$$"
APP_PID=""

cleanup() {
  if [ -n "${TAKO_REMOTE_STATE_DIR:-}" ] && [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.pid" ]; then
    "$TAKO_BIN" remote stop >/dev/null 2>&1 || true
  fi
  if [ -n "$APP_PID" ]; then
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
  fi
  tmux -L "$TMUX_SOCKET" kill-server >/dev/null 2>&1 || true
  rm -f "${TMUX_TMPDIR:-/tmp}/tmux-$(id -u)/${TMUX_SOCKET:?}"
  if [ -n "${KEEP:-}" ]; then echo "（KEEP: $TMP を残した）"; else rm -rf "${TMP:?}"; fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# --- 偽の tailscale -------------------------------------------------------------------------
FAKE_TS="$TMP/fake-tailscale"
echo '{}' > "$TMP/serve.json"
cat > "$FAKE_TS" <<'FAKE'
#!/usr/bin/env bash
set -u
STATE="$(dirname "$0")"
while [ $# -gt 0 ]; do
  case "$1" in
    --socket) shift 2 ;;
    *) break ;;
  esac
done
NODE="fake-3055.tailfake.ts.net"
case "${1:-}" in
  --version) echo "1.0.0-fake"; exit 0 ;;
  status)
    printf '{"BackendState":"Running","Version":"1.0.0-fake","CertDomains":["%s"],"Self":{"DNSName":"%s."}}\n' "$NODE" "$NODE"
    exit 0 ;;
  whois)
    printf '{"Node":{"StableID":"nFAKE3055","Name":"iphone.tailfake.ts.net.","Hostinfo":{"Hostname":"iPhone"}},"UserProfile":{"LoginName":"tester@example.com"}}\n'
    exit 0 ;;
  serve)
    shift
    case "${1:-}" in
      status) cat "$STATE/serve.json"; exit 0 ;;
      --bg)
        printf '{"TCP":{"443":{"HTTPS":true}},"Web":{"%s:443":{"Handlers":{"/":{"Proxy":"%s"}}}}}\n' "$NODE" "${3:-}" > "$STATE/serve.json"
        exit 0 ;;
      --https=443) echo '{}' > "$STATE/serve.json"; exit 0 ;;
      *) exit 1 ;;
    esac ;;
  *) exit 1 ;;
esac
FAKE
fake_exec_warm "$FAKE_TS"

# --- 隔離した環境 ---------------------------------------------------------------------------
export HOME="$TMP/home"
mkdir -p "$HOME"
export TAKO_ISOLATED=1
export TAKO_DATA_DIR="$TMP/data"
export TAKO_DISCOVERY_DIR="$TMP/disc"
export TAKO_ORCHESTRATOR_DIR="$TMP/orch"
export TAKO_TMUX_SOCKET="$TMUX_SOCKET"
export TAKO_REMOTE_STATE_DIR="$TMP/remote"
export TAKO_AUTORENAME=0
export TAKO_TAILSCALE_BIN="$FAKE_TS"
# #841: ループバック TCP では接続元プロセスを検証する。serve の代わりに繋ぐのは curl
export TAKO_REMOTE_TRUSTED_PEER_NAMES="curl"
# #1452: 承認は「呼び出し元が tako-app か」も見る。この隔離環境では curl を GUI 側として名乗る
export TAKO_REMOTE_TRUSTED_ADMIN_NAMES="curl"
mkdir -p "$TAKO_DATA_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_REMOTE_STATE_DIR"
for d in "$HOME" "$TAKO_DATA_DIR" "$TAKO_ORCHESTRATOR_DIR" "$TAKO_DISCOVERY_DIR" "$TAKO_REMOTE_STATE_DIR"; do
  case "$d" in "$TMP"/*) : ;; *) echo "隔離されていない: $d"; exit 1 ;; esac
done
printf '{"language":"ja"}' > "$TAKO_DATA_DIR/settings.json"
tk() { "$TAKO_BIN" "$@"; }
if tk list >/dev/null 2>&1; then
  echo "CLI が GUI へ繋がる（発見の置き場が隔離されていない。#2527）。中止する"; exit 1
fi

# --- 偽の app（IPC の `list` だけに答える） ----------------------------------------------------------
# ペイン 11〜14 の作業ディレクトリ: fixed 段の同じ名前 / fixed 段の既存の置き場 / ab 段の同じ名前 / ab 段の既存の置き場
WORK="$TMP/work"
mkdir -p "$WORK/p11" "$WORK/p12" "$WORK/p13" "$WORK/p14"
# 修正前のスマホの経路が作った形 = 置き場と前の添付だけが在り `.gitignore` が無い
for p in p12 p14; do
  mkdir -p "$WORK/$p/.tako-remote-uploads"
  printf 'old' > "$WORK/$p/.tako-remote-uploads/old.jpg"
done
APP_SOCK="$TMP/app.sock"
APP_TOKEN="fake-app-token-3055"
cat > "$TMP/fake-app.pl" <<'PERL'
use strict;
use warnings;
use IO::Socket::UNIX;
use Socket qw(SOCK_STREAM);
my ($sock, $token, $work) = @ARGV;
unlink $sock;
my $srv = IO::Socket::UNIX->new(Type => SOCK_STREAM, Local => $sock, Listen => 16)
  or die "listen: $!";
my $panes = join ',', map {
  my $id = $_;
  sprintf '{"id":%d,"title":"p%d","cwd":"%s/p%d","focused":%s,"agent":null}', $id, $id, $work, $id,
    ($id == 11 ? 'true' : 'false')
} (11, 12, 13, 14);
my $list = qq({"tabs":[{"id":1,"title":"t","active":true,"panes":[$panes]}]});
$SIG{TERM} = sub { exit 0 };
while (my $c = $srv->accept) {
  my $line = <$c>;
  if (defined $line) {
    my ($id) = $line =~ /"id"\s*:\s*(\d+)/;
    $id = 1 unless defined $id;
    if (index($line, qq("token":"$token")) < 0) {
      print $c qq({"jsonrpc":"2.0","id":$id,"error":{"code":-32001,"message":"unauthorized"}}\n);
    } elsif ($line =~ /"method"\s*:\s*"list"/) {
      print $c qq({"jsonrpc":"2.0","id":$id,"result":$list}\n);
    } else {
      print $c qq({"jsonrpc":"2.0","id":$id,"error":{"code":-32601,"message":"fake app: not supported"}}\n);
    }
  }
  close $c;
}
PERL
perl "$TMP/fake-app.pl" "$APP_SOCK" "$APP_TOKEN" "$WORK" > "$TMP/fake-app.log" 2>&1 &
APP_PID=$!
for _ in $(seq 1 50); do
  [ -S "$APP_SOCK" ] && break
  sleep 0.1
done
[ -S "$APP_SOCK" ] || { echo "偽の app が待ち受けない"; cat "$TMP/fake-app.log"; exit 1; }
printf '{"version":1,"pid":%d,"socket":"%s","token":"%s","mcp_url":null}' \
  "$APP_PID" "$APP_SOCK" "$APP_TOKEN" > "$TAKO_DISCOVERY_DIR/control.json"

# --- daemon -------------------------------------------------------------------------------
PORT=""
HOST_HDR="fake-3055.tailfake.ts.net"
api_get() {
  curl -s -o "$TMP/body" -w '%{http_code}' "http://127.0.0.1:$PORT$1" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR"
}
# $1 = ペイン・$2 = 送るファイル。PWA の `client.upload` と同じ multipart（file + pane）。本文は $TMP/body
api_upload() {
  curl -s -o "$TMP/body" -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/api/upload" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" \
    -F "file=@$2" -F "pane=$1"
}
# $@ = daemon へ渡す env（VAR=VAL…。A/B の段だけ使う）
start_daemon() {
  if ! env ${@+"$@"} "$TAKO_BIN" remote start > "$TMP/daemon.log" 2>&1; then
    echo "daemon を起動できない"; cat "$TMP/daemon.log"; return 1
  fi
  for _ in $(seq 1 200); do
    [ -s "$TAKO_REMOTE_STATE_DIR/tako-remote.port" ] && break
    sleep 0.1
  done
  PORT="$(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.port" 2>/dev/null || true)"
  [ -n "$PORT" ] || { echo "daemon の port が読めない"; return 1; }
  for _ in $(seq 1 100); do
    [ "$(api_get /api/health)" = "200" ] && break
    sleep 0.1
  done
  curl -s -o /dev/null -X POST "http://127.0.0.1:$PORT/api/pair" \
    -H "X-Forwarded-For: 100.64.0.7" -H "X-Forwarded-Host: $HOST_HDR" \
    -H 'Content-Type: application/json' -d '{"name":"iPhone","role":"interact"}'
  curl -s -o /dev/null -X POST "http://127.0.0.1:$PORT/api/admin/pair/approve" \
    -H "X-Tako-Admin: $(cat "$TAKO_REMOTE_STATE_DIR/tako-remote.token")" -H 'Content-Type: application/json' \
    -d '{"device_id":"nFAKE3055","role":"interact"}'
  # PWA と同じくペイン一覧（v2）を先に読む（daemon がペインの作業ディレクトリを覚えるのはこの往復。
  # v1 の `/api/panes` は tmux を直に読むだけで覚えない）
  # v2 は app に繋がらなくても 200（器だけの一覧）を返すので、偽の app のペインが載るまで待つ
  # （daemon は app への接続に失敗すると 5 秒おきに張り直す = IPC_RECONNECT_INTERVAL）
  local code="" n=0
  for _ in $(seq 1 150); do
    code="$(api_get /api/v2/panes)"
    n="$(jq -r '.panes | length' "$TMP/body" 2>/dev/null || echo 0)"
    [ "$code" = "200" ] && [ "$n" -gt 0 ] && break
    sleep 0.1
  done
  [ "$code" = "200" ] && [ "$n" -gt 0 ] || { echo "偽の app のペインが一覧に載らない（${code}・${n} 件）: $(cat "$TMP/body")"; return 1; }
  cp "$TMP/body" "$TMP/panes.json"
}
stop_daemon() { tk remote stop >/dev/null 2>&1 || true; }

# 置き場の中身を「名前=中身」で並べる（`.gitignore` は中身の改行を \n で出す）
dir_listing() {
  local dir="$1" f out=""
  [ -d "$dir" ] || { printf '（置き場なし）'; return; }
  for f in $(command ls -A "$dir" | sort); do
    out="$out$f=$(perl -0pe 's/\n/\\n/g' "$dir/$f") "
  done
  printf '%s' "${out% }"
}

# 同じ名前を 2 回送り、返った path と置き場の中身を測る。$1 = ラベル・$2 = 同じ名前のペイン・$3 = 既存の置き場のペイン・
# $4 = 期待（new = 修正後 / old = 修正前）
measure() {
  local label="$1" pane="$2" heal="$3" expect="$4" c1 c2 p1 p2 dir hdir
  mkdir -p "$TMP/src/$label/a" "$TMP/src/$label/b" "$TMP/src/$label/c"
  printf 'first' > "$TMP/src/$label/a/same.txt"
  printf 'second' > "$TMP/src/$label/b/same.txt"
  printf 'new' > "$TMP/src/$label/c/new.jpg"
  c1="$(api_upload "$pane" "$TMP/src/$label/a/same.txt")"
  p1="$(jq -r '.path // .error' "$TMP/body")"
  c2="$(api_upload "$pane" "$TMP/src/$label/b/same.txt")"
  p2="$(jq -r '.path // .error' "$TMP/body")"
  dir="$WORK/p$pane/.tako-remote-uploads"
  echo "  計測（${label}）: 1 回目 ${c1} ${p1} / 2 回目 ${c2} ${p2} / 置き場: $(dir_listing "$dir")"
  check_eq "${label}: 状態コード" "200 200" "$c1 $c2"
  if [ "$expect" = new ]; then
    check_eq "${label}: 返る path（入力欄へ入るパス）" \
      ".tako-remote-uploads/same.txt | .tako-remote-uploads/same-2.txt" "$p1 | $p2"
    check_eq "${label}: 置き場の中身（ファイル数・中身・.gitignore）" \
      '.gitignore=*\n same-2.txt=second same.txt=first' "$(dir_listing "$dir")"
  else
    check_eq "${label}: 返る path（修正前 = 2 回とも同じ）" \
      ".tako-remote-uploads/same.txt | .tako-remote-uploads/same.txt" "$p1 | $p2"
    check_eq "${label}: 置き場の中身（修正前 = 1 件目が消え .gitignore が無い）" \
      'same.txt=second' "$(dir_listing "$dir")"
  fi
  # `.gitignore` の無い既存の置き場へ 1 件送る
  hdir="$WORK/p$heal/.tako-remote-uploads"
  local c3
  c3="$(api_upload "$heal" "$TMP/src/$label/c/new.jpg")"
  echo "  計測（${label}・既存の置き場）: ${c3} $(jq -r '.path // .error' "$TMP/body") / 置き場: $(dir_listing "$hdir")"
  if [ "$expect" = new ]; then
    check_eq "${label}: .gitignore の無い既存の置き場が次の添付で直る" \
      '.gitignore=*\n new.jpg=new old.jpg=old' "$(dir_listing "$hdir")"
  else
    check_eq "${label}: 既存の置き場（修正前 = .gitignore が置かれない）" \
      'new.jpg=new old.jpg=old' "$(dir_listing "$hdir")"
  fi
}

if [ -n "$BEFORE" ]; then
  echo "=== 修正前のバイナリ（${TAKO_BIN}）の daemon ==="
  start_daemon || exit 1
  measure before 11 12 old
  stop_daemon
else
  if want fixed; then
    echo "=== fixed: 修正後の daemon ==="
    start_daemon || exit 1
    measure fixed 11 12 new
    stop_daemon
  fi
  if want ab; then
    echo "=== ab: 同じバイナリの TAKO_3055_LEGACY=1 の daemon（修正前の形） ==="
    start_daemon TAKO_3055_LEGACY=1 || exit 1
    measure ab 13 14 old
    stop_daemon
  fi
fi

echo
echo "PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ]
