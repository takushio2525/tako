#!/usr/bin/env bash
# test-git-output-config-3139.sh — 利用者の git の設定（出力の形を変えるもの）を入れても、
# `tako git diff` / `tako git log` / `tako git show` が既定の設定と同じに読むことを、隔離 GUI の
# 実経路で確かめる（#3139）
#
# 「利用者のグローバルな設定」は GUI へ並べる `GIT_CONFIG_GLOBAL`（一時のファイル）で与える
# （`GIT_CONFIG_NOSYSTEM=1` も並べる = 本物の `~/.gitconfig` とシステムの設定は読まない）。
# GUI は起動したまま、そのファイルの中身を設定 1 件ずつ差し替えて CLI を叩く（git は起動ごとに読む）。
#
#   修正後の腕（`TAKO_3139_LEGACY=0`）: どの設定でも、既定の設定の読みと同じ（差分の名前・ハンク数・
#                                     ブランチ・件名・show の hash）
#   A/B の腕（`TAKO_3139_LEGACY=1`）  : 修正前の形 = 設定ごとに読み違える（名前が空・0 ファイル・
#                                     ブランチ 1 本・件名が化ける・hash に署名の行）
#
#   bash scripts/test-git-output-config-3139.sh      （両方の腕を順に回す。1 回の起動で 1 つの腕）
#
# 署名の検証は偽の gpg（`gpg.program`）が「通った」と答える（本物の gpg・鍵は使わない）。
# `column.ui=always` の段組みは全項目の最大幅で決まり、tty でない git は `COLUMNS`（無ければ 80）を
# 使う。材料の件名（日本語・長い）は 80 では 1 段に 2 本収まらないので GUI へ `COLUMNS=200` を渡す
# （80 でも件名が短いリポジトリなら詰まる = 件名がすべて `fix` の 7 本が 4 行になるのを砂場で実測）。
# CI には登録しない（実ディスプレイが要る）。窓は常設の仮想ディスプレイ `tako-vd` へ出す（#1141 / #1150）。
# 落とすのは自分で起こしたプロセスだけ。
set -uo pipefail

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO_ROOT" || exit 1
unset TAKO_SOCKET TAKO_TOKEN TAKO_PANE_ID TAKO_TAB_ID TAKO_MCP_URL

TMP=${TAKO_3139_TMP:-$(mktemp -d "${TMPDIR:-/tmp}/tako-3139-XXXXXX")}
mkdir -p "$TMP/home" "$TMP/zdot" "$TMP/repo"
PASS=0; FAIL=0
pass() { PASS=$((PASS+1)); printf '  OK   %s\n' "$1"; }
fail() { FAIL=$((FAIL+1)); printf '  NG   %s\n' "$1"; }

# 起動は必ずヘルパ経由（#1490）
# shellcheck source=lib/isolated-gui.sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
# 偽物は作った時点で空打ちする（#2222。初回の exec の検査を待ちの外で済ませる）
# shellcheck source=lib/fake-exec.sh
. "$REPO_ROOT/scripts/lib/fake-exec.sh"
isolated_gui_bins || exit 1
trap 'stop_isolated_gui' EXIT

# ペインのプロンプトに実ユーザー名・実ホスト名を出さない（#927）
printf "PROMPT='tako %%1~ %%%% '\nRPROMPT=''\n" > "$TMP/zdot/.zshrc"

EMPTY="$TMP/empty.gitconfig"
USER_CONFIG="$TMP/user.gitconfig"
: > "$EMPTY"
: > "$USER_CONFIG"

# 準備の git は利用者の設定を読まない
G() { (cd "$TMP/repo" && env GIT_CONFIG_GLOBAL="$EMPTY" GIT_CONFIG_NOSYSTEM=1 git "$@"); }

# 材料: main（署名つきの HEAD）と side・未ステージの変更・ステージ済みの追加（`issue3139_tests` と同じ形）
G init -q -b main || exit 1
G config user.name testuser
G config user.email test@example.invalid
G config commit.gpgsign false
printf 'a\nb\nc\n' > "$TMP/repo/f.txt"; G add -A; G commit -q -m '最初のコミット'
G checkout -q -b side
printf 's\n' > "$TMP/repo/side.txt"; G add -A; G commit -q -m 'サイドのコミット'
G checkout -q main
printf 'a\nb\nc\nz\n' > "$TMP/repo/f.txt"; G add -A; G commit -q -m '二つ目のコミット'
tree=$(G rev-parse 'HEAD^{tree}'); parent=$(G rev-parse 'HEAD^')
HEAD_OID=$(printf 'tree %s\nparent %s\nauthor testuser <test@example.invalid> 1700000000 +0900\ncommitter testuser <test@example.invalid> 1700000000 +0900\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n iQEzBAABCAAdFiEE\n -----END PGP SIGNATURE-----\n\n二つ目のコミット\n' "$tree" "$parent" \
    | G hash-object -t commit -w --stdin)
G update-ref refs/heads/main "$HEAD_OID"
printf 'a\nB\nc\nz\nd\n' > "$TMP/repo/f.txt"
printf 'new\n' > "$TMP/repo/staged.txt"; G add staged.txt

# 偽の gpg（検証の結果だけを返す）
FAKE_GPG="$TMP/fake-gpg"
printf '#!/bin/sh\necho "[GNUPG:] GOODSIG 0123456789ABCDEF testuser"\necho "gpg: 偽の検証の結果" >&2\nexit 0\n' > "$FAKE_GPG"
fake_exec_warm "$FAKE_GPG" || exit 1

# 設定の名前 → 利用者の設定のファイルへ書く「鍵 値」の組（1 行 1 組）
SETTINGS=(
    "既定"
    "diff.noprefix=true"
    "diff.mnemonicPrefix=true"
    "diff.srcPrefix=S/+dstPrefix=D/"
    "color.ui=always"
    "color.diff=always"
    "diff.external=echo"
    "column.ui=always"
    "log.showSignature=true"
    "i18n.logOutputEncoding=SHIFT_JIS"
)
# 利用者の設定のファイルへ 1 組書く（準備の git と同じく利用者の設定を読まない）
cfg() { env GIT_CONFIG_GLOBAL="$EMPTY" GIT_CONFIG_NOSYSTEM=1 git config -f "$USER_CONFIG" "$@"; }
write_user_config() {
    : > "$USER_CONFIG"
    case "$1" in
        既定) ;;
        diff.noprefix=true) cfg diff.noprefix true ;;
        diff.mnemonicPrefix=true) cfg diff.mnemonicPrefix true ;;
        diff.srcPrefix=S/+dstPrefix=D/) cfg diff.srcPrefix S/; cfg diff.dstPrefix D/ ;;
        color.ui=always) cfg color.ui always ;;
        color.diff=always) cfg color.diff always ;;
        diff.external=echo) cfg diff.external 'echo EXTERNAL-DIFF' ;;
        column.ui=always) cfg column.ui always ;;
        log.showSignature=true) cfg log.showSignature true; cfg gpg.program "$FAKE_GPG" ;;
        i18n.logOutputEncoding=SHIFT_JIS) cfg i18n.logOutputEncoding SHIFT_JIS ;;
    esac
}

# CLI の JSON（diff 3 本・log・show）を 1 行の要約へ。$1..$5 = 各 JSON のファイル
summarize() {
    # -Mutf8: ラベルの日本語を文字列として持つ（無いとバイト列を :utf8 で出して二重に符号化する）
    /usr/bin/perl -Mutf8 -MJSON::PP -e '
        my @j = map { local $/; open my $f, "<", $_ or die; my $t = <$f>; my $v = eval { JSON::PP->new->utf8->decode($t) }; $v } @ARGV;
        my $files = sub { my $d = shift; return "ERR" unless $d; join ",", map { "[" . $_->{path} . "]x" . scalar(@{$_->{hunks}}) } @{$d->{files}} };
        my ($u, $s, $c, $l, $sh) = @j;
        my $br = $l ? join(",", sort map { $_->{name} } @{$l->{branches}}) : "ERR";
        my $subj = $l ? join(",", sort map { $_->{subject} } @{$l->{commits}}) : "ERR";
        my $hash = $sh ? $sh->{hash} : "ERR"; $hash =~ s/\n/\\n/g;
        my $hunks = $sh && $sh->{diff} ? scalar(@{$sh->{diff}}) : 0;
        binmode STDOUT, ":utf8";
        print "差分=" . $files->($u) . " ステージ=" . $files->($s) . " コミット=" . $files->($c)
            . " show--fileのハンク=$hunks ブランチ=[$br] 件名=[$subj] showのhash=$hash\n";
    ' "$@"
}

run_arm() {
    local arm="$1" legacy="$2" pane name out base=""
    echo "=== 隔離 GUI（${arm}・TAKO_3139_LEGACY=${legacy}）==="
    # 腕ごとに置き場と器のソケットを分ける（前の腕の残りを拾わない）
    launch_isolated_gui "$TMP/run-$arm.log" \
        HOME="$TMP/home" ZDOTDIR="$TMP/zdot" \
        TAKO_PERSIST=0 TAKO_AUTORENAME=0 \
        TAKO_DATA_DIR="$TMP/data-$arm" TAKO_DISCOVERY_DIR="$TMP/disc-$arm" \
        TAKO_SESSIONS_FILE="$TMP/sessions-$arm.yaml" TAKO_PANE_LOG_DIR="$TMP/panelogs-$arm" \
        TAKO_TMUX_SOCKET="tako-3139-$arm-$$" \
        GIT_CONFIG_GLOBAL="$USER_CONFIG" GIT_CONFIG_NOSYSTEM=1 \
        COLUMNS=200 \
        TAKO_3139_LEGACY="$legacy" || exit $?   # 面を用意できない = 4（未実測）で止まる
    if ! wait_isolated_gui "$TMP/run-$arm.log"; then
        fail "[${arm}] GUI へ繋がらない（ログ: $TMP/run-$arm.log）"
        stop_isolated_gui
        return 1
    fi
    iso_cli open-in dir "$TMP/repo" > "$TMP/open-$arm.out" 2>&1 || { fail "[${arm}] open-in dir が失敗: $(head -c 300 "$TMP/open-$arm.out")"; stop_isolated_gui; return 1; }
    pane=$(/usr/bin/perl -MJSON::PP -e 'local $/; my $j = decode_json(<STDIN>); print $j->{pane_id} // $j->{pane} // ""' < "$TMP/open-$arm.out" 2>/dev/null)
    if [ -z "$pane" ]; then
        fail "[${arm}] open-in dir の応答にペイン ID が無い: $(head -c 300 "$TMP/open-$arm.out")"
        stop_isolated_gui
        return 1
    fi
    for name in ${SETTINGS[@]+"${SETTINGS[@]}"}; do
        write_user_config "$name"
        iso_cli git diff --pane "$pane" > "$TMP/$arm-u.json" 2>&1
        iso_cli git diff --target staged --pane "$pane" > "$TMP/$arm-s.json" 2>&1
        iso_cli git diff --target "$HEAD_OID" --pane "$pane" > "$TMP/$arm-c.json" 2>&1
        iso_cli git log --pane "$pane" > "$TMP/$arm-l.json" 2>&1
        iso_cli git show "$HEAD_OID" --file f.txt --pane "$pane" > "$TMP/$arm-sh.json" 2>&1
        out=$(summarize "$TMP/$arm-u.json" "$TMP/$arm-s.json" "$TMP/$arm-c.json" "$TMP/$arm-l.json" "$TMP/$arm-sh.json")
        printf '  観測: [%s] %-34s %s\n' "$arm" "$name" "$out"
        if [ "$name" = 既定 ]; then
            base=$out
            case "$out" in
                "差分=[f.txt]x1 ステージ=[staged.txt]x1 コミット=[f.txt]x1 show--fileのハンク=1 ブランチ=[main,side] 件名=[サイドのコミット,二つ目のコミット,最初のコミット] showのhash=$HEAD_OID")
                    pass "[${arm}] 既定の設定の読み（両腕の基準）" ;;
                *) fail "[${arm}] 既定の設定の読みが想定と違う" ;;
            esac
        elif [ "$legacy" = 1 ]; then
            [ "$out" != "$base" ] && pass "[${arm}] ${name}: 既定と違う読み（修正前の読み違えを再現）" \
                || fail "[${arm}] ${name}: 修正前の腕が既定と同じに読んだ（再現しない）"
        else
            [ "$out" = "$base" ] && pass "[${arm}] ${name}: 既定と同じ読み" \
                || fail "[${arm}] ${name}: 既定と違う読み"
        fi
    done
    stop_isolated_gui
}

run_arm new 0 || exit $?
run_arm legacy 1 || exit $?

echo
printf '%s PASS / %s FAIL  （置き場: %s）\n' "$PASS" "$FAIL" "$TMP"
[ "$FAIL" -eq 0 ]
