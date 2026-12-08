//! git — git リポジトリのデータ取得層（FR-3.6 git graph / FR-3.9 diff ビューア）
//!
//! git CLI 子プロセスで `git log --format` / `git branch` / `git diff` /
//! `git status --porcelain=v2` をパースする（VS Code / lazygit と同方式。
//! architecture.md「コンセプト②の実現」）。
//! パースは純関数（ユニットテスト対象）、コマンド実行は薄いラッパに分離。
//! git 不在・リポ外は空/エラーで無害に劣化する。

use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::theme::Rgb;

/// git バイナリの場所（tmux_bin と同パターン、プロセス内 1 回解決。PATH で当たったときも
/// 絶対パスを返す = #2519）
pub fn git_bin() -> &'static str {
    static BIN: OnceLock<crate::bin_resolve::Held> = OnceLock::new();
    BIN.get_or_init(resolve_git_bin).current()
}

fn resolve_git_bin() -> crate::bin_resolve::Held {
    crate::resolve_bin(
        "TAKO_GIT_BIN",
        "git",
        "--version",
        &[
            "/opt/homebrew/bin/git",
            "/usr/local/bin/git",
            "/usr/bin/git",
        ],
    )
}

// ──────────────────────── データ構造 ────────────────────────

/// コミットグラフ 1 エントリ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommit {
    pub hash: String,
    pub short_hash: String,
    pub author: String,
    pub date_relative: String,
    pub subject: String,
    /// デコレーション（ブランチ名, タグ等。`HEAD -> main, origin/main` のような文字列）
    pub refs: String,
    /// 親コミットのハッシュ（マージコミットは 2 つ以上）
    pub parents: Vec<String>,
}

/// ブランチ 1 件
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitBranch {
    pub name: String,
    pub is_current: bool,
    pub is_remote: bool,
    pub commit_hash: String,
    pub subject: String,
}

/// ワーキングツリーの変更ファイル 1 件
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatusEntry {
    pub path: String,
    /// index（staging）側の状態（M/A/D/R 等。'.' は変更なし。untracked は '?'）
    pub index: char,
    /// worktree 側の状態
    pub worktree: char,
}

/// コンフリクト（unmerged）行のバッジ文字（#494）。
/// 「ステージ済み」でも単純な「変更」でもない第 3 の状態なので専用の記号を使う。
pub const CONFLICT_BADGE: char = '!';

/// `.gitignore` で無視されているエントリの印（#1009）。
/// `--ignored` を付けたときだけ現れる `!` レコードを表す内部マーカーで、
/// 変更ではないので `is_staged` / `is_unstaged` のどちらにも数えない
pub const IGNORED_MARK: char = '!';

impl GitStatusEntry {
    /// マージ未解決（porcelain v2 の `u` レコード）か（#494）。
    /// コンフリクトは解決してステージするまでコミットできないので、
    /// ステージ済みにも通常の変更にも分類しない
    pub fn is_conflicted(&self) -> bool {
        self.index == 'u' || self.worktree == 'u'
    }

    /// `.gitignore` で無視されているか（#1009。`status_tree` の `!` レコード由来）。
    /// パスが `/` で終わるものは「ディレクトリごと無視」を意味する
    pub fn is_ignored(&self) -> bool {
        self.index == IGNORED_MARK && self.worktree == IGNORED_MARK
    }

    /// index にステージ済みの変更があるか（#487。untracked '?' は未ステージ扱い、
    /// #494: コンフリクトは「解決前」なのでステージ済みに含めない、
    /// #1009: 無視されたエントリはそもそも変更ではない）
    pub fn is_staged(&self) -> bool {
        !self.is_conflicted()
            && !self.is_ignored()
            && self.index != '.'
            && self.index != '?'
            && self.index != ' '
    }

    /// worktree 側に未ステージの変更があるか（#487。untracked も未ステージ側に出す。
    /// #494: コンフリクトも「これから手を入れる側」として未ステージへ出す、
    /// #1009: 無視されたエントリは数えない）
    pub fn is_unstaged(&self) -> bool {
        if self.is_ignored() {
            return false;
        }
        self.is_conflicted()
            || self.index == '?'
            || (self.worktree != '.' && self.worktree != '?' && self.worktree != ' ')
    }

    /// 未追跡ファイルか
    pub fn is_untracked(&self) -> bool {
        self.index == '?'
    }

    /// ステージ済み側に表示するバッジ文字（#487）
    pub fn staged_badge(&self) -> char {
        if self.is_conflicted() {
            return CONFLICT_BADGE;
        }
        match self.index {
            '.' | ' ' => ' ',
            c => c,
        }
    }

    /// 未ステージ側に表示するバッジ文字（#487 / #494）
    pub fn unstaged_badge(&self) -> char {
        if self.is_conflicted() {
            return CONFLICT_BADGE;
        }
        if self.index == '?' {
            return 'U';
        }
        match self.worktree {
            '.' | ' ' => ' ',
            c => c,
        }
    }
}

/// git status のサマリ
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GitStatus {
    pub branch: String,
    pub upstream: String,
    pub entries: Vec<GitStatusEntry>,
}

/// diff のファイル単位
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFile {
    pub path: String,
    pub hunks: Vec<DiffHunk>,
}

/// diff のハンク 1 件
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
}

/// diff の 1 行
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Add,
    Remove,
}

// ──────────────────────── コマンド実行 ────────────────────────

fn git_command(repo: &Path) -> Command {
    let mut cmd = Command::new(git_bin());
    // #586: GUI から 2 秒ポーリングで叩くため、Windows でコンソールウィンドウを出させない
    crate::platform::process::no_console_window(&mut cmd);
    cmd.current_dir(repo);
    cmd.env_remove("LC_ALL").env("LC_CTYPE", "UTF-8");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    // #3119: 非 ASCII（日本語ほか）のパスを 8 進の引用にしない。`-c` はコマンドラインの設定なので
    // 利用者の `~/.gitconfig`・リポジトリの設定より強い。サブコマンドより前に置く（呼び手が後ろへ
    // `args` を足す）。タブ・改行・`"`・`\` を含むパスはこれでも引用されるので、パスの読み手は
    // [`unquote_path`] を通す
    if !issue3119_legacy() {
        cmd.args(["-c", "core.quotepath=off"]);
    }
    // #3139: 出力の形を変える利用者の設定を git の既定へ固定する（`core.quotepath` と同じ口）
    if !issue3139_legacy() {
        for pin in PINNED_OUTPUT_CONFIG {
            cmd.args(["-c", pin]);
        }
    }
    cmd
}

/// git を起こす口（#3139）。[`git_command`] の固定の `-c` に、サブコマンドの固定
/// （[`pin_subcommand`]）を通した引数を付ける。**git.rs の製品の git の起動はすべてここを通る**
/// （番犬 `crates/tako-control/tests/issue3139_git_output_config_watchdog.rs` が `git_command(` の
/// 呼び手をここだけに限る）
fn git_invocation(repo: &Path, args: &[&str]) -> Command {
    let mut cmd = git_command(repo);
    cmd.args(pin_subcommand(args));
    cmd
}

// ──────────────────────── 出力の形の固定（#3139） ────────────────────────
//
// tako は git の出力を「git の既定の形」と決めて読む（差分の見出しの `a/` `b/`・無色・1 行 1 ブランチ・
// `log --format` の行だけ・UTF-8）。利用者の `~/.gitconfig`（とリポジトリの設定）には、その形を
// 変える設定があり、#3119 で固定したのは `core.quotepath` だけだった。ここで固定するのは、
// 砂場（`GIT_CONFIG_GLOBAL` を一時のファイルへ向けた一時のリポジトリ・Apple Git 2.50.1 と
// git 2.56.1）で tako の読み手が読み違えると確かめたものだけ。
//
// 固定しないもの（形が変わらない・表示だけ・tty でないので起きない）と、表示言語（LANG）で
// 読み違えない理由は Issue #3139 の表にある。`--shortstat` の要約行は git が意図的に英語のまま
// 出す（訳つきの git 2.56.1 で de / fr / zh_CN / ko を実測）。

/// 出力の形を git の既定へ固定する `-c`（#3139）。
///
/// `-c` はコマンドラインの設定なので、利用者・リポジトリの設定より強い。各行は「利用者の値で何が
/// 起きるか」と「ほかの固定で代えが利かない理由」。足すときも同じ形で書く（番犬が 1 本ずつ名指す）
const PINNED_OUTPUT_CONFIG: &[&str] = &[
    // 差分の見出しの接頭辞（`a/` `b/`）。`noprefix=true` は `diff --git f f`、`mnemonicPrefix=true` は
    // `i/` `w/`（作業ツリー）・`c/` `i/`（`--cached`）、`srcPrefix` / `dstPrefix`（git 2.45〜）は任意の
    // 接頭辞になり、`diff_header_new_path` が ` b/` を見つけられず名前が空になる。3 つは互いに代えが
    // 利かない（`-c diff.srcPrefix=a/` は `noprefix=true` / `mnemonicPrefix=true` に負け、
    // `-c diff.noprefix=false` は `srcPrefix` を戻さない）。2.45 より前の git は知らない鍵を黙って無視する
    "diff.noprefix=false",
    "diff.mnemonicPrefix=false",
    "diff.srcPrefix=a/",
    "diff.dstPrefix=b/",
    // 色。`color.diff=always`（旧名 `diff.color`）は差分の全行に ESC を付け、`parse_diff` が見出しを
    // 見つけられない（0 ファイル）。`color.diff` は `color.ui` より強いので両方を固定する。
    // `color.ui=never` は push の拒否文の `remote: error`（`color.remote` が `color.ui` を継ぐ）ほか、
    // CLI / MCP へそのまま返す git の文から ESC を外す
    "color.ui=never",
    "color.diff=never",
    // `git branch --format` の行を段組みで 1 行に詰める（`parse_branches` が 2 本目以降を失う）。
    // `column.branch=always` は後から読む `-c column.ui=never` に負ける（実測）ので ui だけでよい
    "column.ui=never",
    // 署名つきのコミットで、署名の検証結果の行が `log --format` の stdout の頭に入る
    // （`show_commit` の hash の欄へ混ざる）
    "log.showSignature=false",
    // コミットの件名・作者名を指定の文字コード（`SHIFT_JIS` ほか）で出す。読み手は UTF-8 で読む
    "i18n.logOutputEncoding=UTF-8",
];

/// `--no-ext-diff` を付けるサブコマンド（#3139）。#3119 の番犬はパスを出す引数の字面（`"diff"`）を
/// 持つ関数に読み手を求めるので、引数を並べ直すだけの [`pin_subcommand`] は字面を持たずここを引く
const EXT_DIFF_SUBCOMMAND: &str = "diff";

/// サブコマンドに付ける固定（#3139）。`git diff` は利用者の `diff.external`（と属性の diff ドライバの
/// `command`）を起こさない（`--no-ext-diff`）。起こすとパッチ全体が外部コマンドの出力に置き換わり、
/// `parse_diff` が 0 ファイルになる。`-c diff.external=` では消せない（git が空の名前を起こそうとして
/// `cannot run` で落ちる。Apple Git 2.50.1 の実測）のでオプションで切る。`diff-tree` ほかの配管の
/// コマンドは元から外部 diff を起こさない
fn pin_subcommand<'a>(args: &[&'a str]) -> Vec<&'a str> {
    match args.split_first() {
        Some((&first, rest)) if first == EXT_DIFF_SUBCOMMAND && !issue3139_legacy() => {
            let mut pinned = Vec::with_capacity(args.len() + 1);
            pinned.push(first);
            pinned.push("--no-ext-diff");
            pinned.extend_from_slice(rest);
            pinned
        }
        _ => args.to_vec(),
    }
}

/// [`issue3139_legacy`] の env（`1` = 修正前と同じく、出力の形の固定も `--no-ext-diff` も付けない）。
/// 検証プロセスの内側でだけ読む
const ISSUE3139_LEGACY_ENV: &str = "TAKO_3139_LEGACY";

/// #3139 の直しを使わず修正前へ戻すか（**門はここ 1 か所**）。検証プロセスでなければ常に偽
/// （本番の GUI・daemon・CLI では env を読まない）。値は覚えない（テストが `run_alone!` の子で
/// 切り替えられるよう、呼ぶたびに読む）
fn issue3139_legacy() -> bool {
    issue3139_legacy_in(crate::paths::is_verification_process())
}

/// [`issue3139_legacy`] の本体（門の答えを受ける。本番 = 偽で env を読まないことをテストが直に確かめる）
fn issue3139_legacy_in(verification: bool) -> bool {
    if !verification {
        return false;
    }
    matches!(
        std::env::var(ISSUE3139_LEGACY_ENV)
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1" | "true" | "on")
    )
}

// ──────────────────────── パスの引用（#3119） ────────────────────────
//
// git は既定（`core.quotepath=true`）で、0x80 以上のバイト（日本語ほか）・制御文字・`"`・`\` を
// 含むパスを **C 形式の引用つき**（`"\346\227\245\346\234\254\350\252\236.txt"` / `"tab\tx.txt"`）で出す。
// これを外さずにパスとして使っていたので、git パネルのステージが pathspec のエラーで落ち、
// ファイルツリーの色が付かず、差分の名前が空になっていた。
//
// 直し方は 2 段:
// 1. [`git_command`] が `-c core.quotepath=off` を前置する（非 ASCII は素の UTF-8 で出る。
//    人が読む出力 = reset / pull の結果も読める名前になる）
// 2. それでも引用される形（タブ・改行・`"`・`\` を含むパス）は、パスを読む所がすべて
//    [`unquote_path`] の 1 実装で外す
//
// `-z` へ寄せない理由: `git diff` のパッチの見出し（`diff --git "a/…" "b/…"`）は `-z` を付けても
// 引用されたまま（Apple Git 2.50.1 の実測）なので、引用を外す実装はどのみち要る。読み手ごとに
// NUL 区切りへ組み直すより 1 実装を通す方が差分が小さく、読み手の漏れも番犬
// （`crates/tako-control/tests/issue3119_git_quoted_path_watchdog.rs`）で名指せる

/// [`issue3119_legacy`] の env（`1` = 修正前と同じく、git の出力のパスを引用つきのまま使い、
/// `core.quotepath=off` も付けない）。検証プロセスの内側でだけ読む
const ISSUE3119_LEGACY_ENV: &str = "TAKO_3119_LEGACY";

/// #3119 の直しを使わず修正前へ戻すか（**門はここ 1 か所**）。検証プロセスでなければ常に偽
/// （本番の GUI・daemon・CLI では env を読まない）。値は覚えない（テストが `run_alone!` の子で
/// 切り替えられるよう、呼ぶたびに読む）
fn issue3119_legacy() -> bool {
    issue3119_legacy_in(crate::paths::is_verification_process())
}

/// [`issue3119_legacy`] の本体（門の答えを受ける。本番 = 偽で env を読まないことをテストが直に確かめる）
fn issue3119_legacy_in(verification: bool) -> bool {
    if !verification {
        return false;
    }
    matches!(
        std::env::var(ISSUE3119_LEGACY_ENV)
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1" | "true" | "on")
    )
}

/// git の出力の 1 本のパスから C 形式の引用を外す（#3119）。
///
/// 引用は `"` で始まり `"` で終わる 1 語で、中は `\a \b \t \n \v \f \r \" \\` と 3 桁の 8 進
/// （`\346`）。8 進で書かれたバイト列は UTF-8 として読み直す（UTF-8 でないバイトは U+FFFD。
/// git の出力の読み = [`run_git_raw_typed`] の `from_utf8_lossy` と同じ扱い）。
/// 引用されていないパスと、引用として読めない形（閉じの `"` が無い・知らないエスケープ・
/// 後ろに余りがある）はそのまま返す。git は `"` を含むパスを必ず引用するので、
/// `"` で始まる素のパスと取り違えることはない
pub fn unquote_path(raw: &str) -> String {
    if issue3119_legacy() {
        return raw.to_string();
    }
    match parse_c_quoted(raw) {
        Some((path, used)) if used == raw.len() => path,
        _ => raw.to_string(),
    }
}

/// `s` の頭の C 形式の引用 1 語を読む（#3119）。`(外したパス, 読んだバイト数)`。
/// 頭が `"` でない・閉じの `"` が無い・知らないエスケープは `None`
fn parse_c_quoted(s: &str) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'"') {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 1;
    while let Some(&byte) = bytes.get(i) {
        match byte {
            b'"' => return Some((String::from_utf8_lossy(&out).into_owned(), i + 1)),
            b'\\' => {
                let (decoded, used) = match *bytes.get(i + 1)? {
                    b'a' => (0x07, 2),
                    b'b' => (0x08, 2),
                    b't' => (b'\t', 2),
                    b'n' => (b'\n', 2),
                    b'v' => (0x0b, 2),
                    b'f' => (0x0c, 2),
                    b'r' => (b'\r', 2),
                    b'"' => (b'"', 2),
                    b'\\' => (b'\\', 2),
                    b'0'..=b'3' => {
                        let digits = bytes.get(i + 1..i + 4)?;
                        if !digits.iter().all(|d| (b'0'..=b'7').contains(d)) {
                            return None;
                        }
                        let value = digits
                            .iter()
                            .fold(0u32, |acc, d| acc * 8 + u32::from(d - b'0'));
                        (u8::try_from(value).ok()?, 4)
                    }
                    _ => return None,
                };
                out.push(decoded);
                i += used;
            }
            _ => {
                out.push(byte);
                i += 1;
            }
        }
    }
    None
}

/// `git diff --name-only` の出力（1 行 1 パス）を読む（#3119。引用を外す）
fn parse_name_only(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(unquote_path)
        .collect()
}

/// `diff --git <a> <b>` の見出し（`diff --git ` の後ろ）から新しい側（b）のパスを取る（#3119）。
///
/// どちらかが引用つき（`"a/…" "b/…"` / `a/x "b/tab\tx"` / `"a/tab\tx" b/x`）なら引用を外す。
/// 引用されていない側の `a/` は `"` を含まない（含めば git が引用する）ので、a 側が素なら
/// 最初の `"` が b 側の頭。どちらも素なら従来どおり最後の ` b/` から後ろ
fn diff_header_new_path(rest: &str) -> String {
    if !issue3119_legacy() {
        if let Some(path) = quoted_diff_header_new_path(rest) {
            return path;
        }
    }
    rest.rsplit_once(" b/")
        .map(|(_, p)| p)
        .unwrap_or("")
        .to_string()
}

/// [`diff_header_new_path`] のうち、どちらかの側が引用つきの見出し。どちらも素なら `None`
fn quoted_diff_header_new_path(rest: &str) -> Option<String> {
    let b_side = if rest.starts_with('"') {
        let (_, used) = parse_c_quoted(rest)?;
        rest.get(used..)?.strip_prefix(' ')?
    } else {
        let at = rest.find('"')?;
        if !rest[..at].ends_with(' ') {
            return None;
        }
        &rest[at..]
    };
    let path = match parse_c_quoted(b_side) {
        Some((path, used)) if used == b_side.len() => path,
        Some(_) => return None,
        None => b_side.to_string(),
    };
    Some(match path.strip_prefix("b/") {
        Some(stripped) => stripped.to_string(),
        None => path,
    })
}

fn run_git(repo: &Path, args: &[&str]) -> Result<String, String> {
    run_git_typed(repo, args).map_err(GitError::into_ja)
}

/// [`run_git`] の型の口（#2365）。失敗の stderr は git 自身の出力なので [`GitError::Failed`] でそのまま運ぶ
fn run_git_typed(repo: &Path, args: &[&str]) -> Result<String, GitError> {
    let out = run_git_raw_typed(repo, args)?;
    if out.success {
        Ok(out.stdout)
    } else {
        Err(GitError::Failed(out.stderr.trim().to_string()))
    }
}

/// git の書き込み系（ステージ・コミット・pull / push・ブランチの切替と作成・マージ・中止）の断り（#2365）。
///
/// 日英の対は [`GitError::text_in`] の (バリアント, 言語) の網羅 match の 1 か所。日本語は #2365 より前の
/// 固定文とバイト一致（`tako-control/tests/issue1762_dispatch_error_lang.rs` が突き合わせる）。
/// `String` を返す従来の口（[`commit`] / [`checkout`] / [`validate_branch_name`] ほか）は日本語のまま
/// （呼び手は単体テスト・結果を捨てる口だけ）。dispatch（CLI / MCP）と GUI の git パネルは型の口
/// `*_typed` を通り、表示言語で引く。
/// [`GitError::Failed`] は git 自身の stderr（git のロケールの言語）で、日英とも同じ文をそのまま載せる
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitError {
    /// git を起動できない（中身は OS のエラー文）
    Spawn(String),
    /// git が失敗した（stderr をそのまま。tako は文を書かない）
    Failed(String),
    /// コミットメッセージが空（空白だけ）
    EmptyCommitMessage,
    /// ブランチ名が空
    BranchNameEmpty,
    /// ブランチ名が `-` で始まる（オプションと解釈される）
    BranchNameLeadingDash,
    /// ブランチ名に空白・制御文字がある
    BranchNameSpace,
    /// ブランチ名に使えない記号（`~^:?*[\`）がある
    BranchNameChar(char),
    /// ブランチ名に `..` / `@{` がある（または `@` そのもの）
    BranchNameDots,
    /// ブランチ名の `/` の使い方が不正（先頭・末尾・連続）
    BranchNameSlash,
    /// ブランチ名が `.` / `.lock` で終わる
    BranchNameEnd,
    /// ブランチ名の要素が `.` で始まる
    BranchNameDotComponent,
    /// 切替先・マージ元のブランチが無い（ローカルにもリモート追跡にも）
    BranchMissing(String),
    /// 作ろうとしたブランチが既にある
    BranchExists(String),
    /// 新しいブランチの基点が無い
    StartPointMissing(String),
    /// マージが失敗し、git が何も出力しなかった
    MergeFailed,
    /// 中止できる操作（merge / rebase / cherry-pick / revert）が進行中ではない
    NothingToAbort,
    /// コミットの詳細を読めない（`git log -1` の出力の欄が足りない = 範囲指定でコミットが 0 件など）
    CommitUnparsable(String),
}

impl GitError {
    /// 表示言語を明示しての文言（網羅 match = バリアントを足すと日英の両方を書くまで通らない）。
    /// 日本語の「見つかりません」は 404 へ寄せる読み（`見つからない` / ` not found`）に当たらないので、
    /// 英語も ` not found` を使わず、日英で当たり方をそろえる
    pub fn text_in(&self, lang: crate::i18n::Lang) -> String {
        use crate::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self::Spawn(error), Ja) => format!("git を実行できない: {error}"),
            (Self::Spawn(error), En) => format!("cannot run git: {error}"),
            (Self::Failed(stderr), Ja | En) => stderr.clone(),
            (Self::EmptyCommitMessage, Ja) => "コミットメッセージが空です".to_string(),
            (Self::EmptyCommitMessage, En) => "the commit message is empty".to_string(),
            (Self::BranchNameEmpty, Ja) => "ブランチ名が空です".to_string(),
            (Self::BranchNameEmpty, En) => "the branch name is empty".to_string(),
            (Self::BranchNameLeadingDash, Ja) => {
                "ブランチ名を - で始めることはできません".to_string()
            }
            (Self::BranchNameLeadingDash, En) => "a branch name cannot start with -".to_string(),
            (Self::BranchNameSpace, Ja) => "ブランチ名に空白・制御文字は使えません".to_string(),
            (Self::BranchNameSpace, En) => {
                "a branch name cannot contain spaces or control characters".to_string()
            }
            (Self::BranchNameChar(c), Ja) => format!("ブランチ名に {c} は使えません"),
            (Self::BranchNameChar(c), En) => format!("a branch name cannot contain {c}"),
            (Self::BranchNameDots, Ja) => "ブランチ名に .. や @{ は使えません".to_string(),
            (Self::BranchNameDots, En) => "a branch name cannot contain .. or @{".to_string(),
            (Self::BranchNameSlash, Ja) => "ブランチ名の / の使い方が不正です".to_string(),
            (Self::BranchNameSlash, En) => {
                "a branch name cannot start or end with / or contain //".to_string()
            }
            (Self::BranchNameEnd, Ja) => {
                "ブランチ名を . や .lock で終わらせることはできません".to_string()
            }
            (Self::BranchNameEnd, En) => "a branch name cannot end with . or .lock".to_string(),
            (Self::BranchNameDotComponent, Ja) => {
                "ブランチ名の各要素を . で始めることはできません".to_string()
            }
            (Self::BranchNameDotComponent, En) => {
                "no part of a branch name (between slashes) can start with .".to_string()
            }
            (Self::BranchMissing(name), Ja) => format!("ブランチ '{name}' が見つかりません"),
            (Self::BranchMissing(name), En) => format!("branch '{name}' does not exist"),
            (Self::BranchExists(name), Ja) => format!("ブランチ '{name}' はすでに存在します"),
            (Self::BranchExists(name), En) => format!("branch '{name}' already exists"),
            (Self::StartPointMissing(start), Ja) => format!("基点 '{start}' が見つかりません"),
            (Self::StartPointMissing(start), En) => {
                format!("start point '{start}' does not exist")
            }
            (Self::MergeFailed, Ja) => "マージに失敗しました".to_string(),
            (Self::MergeFailed, En) => "the merge failed".to_string(),
            (Self::NothingToAbort, Ja) => "中止できる操作が進行中ではありません".to_string(),
            (Self::NothingToAbort, En) => "there is no operation in progress to abort".to_string(),
            (Self::CommitUnparsable(hash), Ja) => format!("コミット {hash} の情報を解析できない"),
            (Self::CommitUnparsable(hash), En) => {
                format!("cannot parse the details of commit {hash}")
            }
        }
    }

    /// 従来の `String` の口が返す文（日本語）
    pub fn into_ja(self) -> String {
        self.text_in(crate::i18n::Lang::Ja)
    }
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(crate::i18n::lang()))
    }
}

impl std::error::Error for GitError {}

/// git の生の実行結果（#496）。
/// `git merge` は「コンフリクトで終了コード 1」を正常な結果として返すため、
/// 成功/失敗を潰さずに終了コードと両ストリームを見る必要がある。
struct GitOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

fn run_git_raw(repo: &Path, args: &[&str]) -> Result<GitOutput, String> {
    run_git_raw_typed(repo, args).map_err(GitError::into_ja)
}

/// [`run_git_raw`] の型の口（#2365）
fn run_git_raw_typed(repo: &Path, args: &[&str]) -> Result<GitOutput, GitError> {
    let output = git_invocation(repo, args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| GitError::Spawn(e.to_string()))?;
    Ok(GitOutput {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

// ──────────────────────── パス表記の可搬性（#520） ────────────────────────
//
// git は**プラットフォームを問わず常に `/` 区切り**でパスを出し入れする。
// 一方 Windows のファイルシステムパスは `\` 区切りで、ドライブレター（`C:`）や
// UNC（`\\server\share`）もある。この差を放置すると、
// `path.strip_prefix(repo)` の結果をそのまま `git log -- <path>` に渡したときに
// `src\foo.rs` となって git が一致を見つけられない（履歴が空で返る）。
//
// 変換はここに集約し、呼び出し側が個別に区切り文字を触らないようにする。

/// ファイルシステムのパスを git が期待する表記（区切りは常に `/`）へ直す。
/// unix では区切りが元から `/` なので実質そのまま
pub fn to_git_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    if std::path::MAIN_SEPARATOR == '/' {
        s.into_owned()
    } else {
        s.replace(std::path::MAIN_SEPARATOR, "/")
    }
}

/// リポジトリルートからの相対パスを **git 表記**で返す。
///
/// `strip_prefix` に失敗した場合（リポ外・別ドライブ等）は `None`。
/// 呼び出し側はフルパスへフォールバックするのではなく、
/// 「このファイルはリポジトリ管理外」として扱うこと
pub fn repo_relative(repo: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(repo).ok()?;
    let s = to_git_path(rel);
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// git が返す相対パス（常に `/` 区切り）を実ファイルパスへ直す
pub fn from_git_path(repo: &Path, rel: &str) -> std::path::PathBuf {
    let mut out = repo.to_path_buf();
    for seg in rel.split('/').filter(|s| !s.is_empty() && *s != ".") {
        out.push(seg);
    }
    out
}

/// `rev-parse --show-toplevel` の出力を実パスへ直す。
///
/// git は Windows でも `C:/Users/x/repo` のように **`/` 区切り**で返す。`PathBuf` は
/// Windows でも `/` を区切りとして解釈するので**動作は元から同じ**だが、`display()` の
/// 結果がそのまま応答へ出るため、直さないと**同じ機に同じパスの 2 通りの表記が混ざる**
/// （#1102 の実測: `tree git-status` の `roots` は OS の区切りなのに `repos[].root` だけ
/// `C:/…` になり、`from_git_path` がそこへ `push` するので
/// `C:/Users/…/repo\src` という 1 本の中で割れた形にまでなる）。
/// 表記は `tako list` / MCP の応答・git タブ・プレビューの履歴表示にも出るので、
/// **git の出口 1 箇所**で OS の区切りへ寄せる（[`to_git_path`] の逆向き）。
///
/// UNC（git は `//server/share` と返す）もこの変換で `\\server\share` になる。
///
/// 判定は**文字列の形だけ**で決まるので `cfg` を書かない。macOS 上から Windows の形を
/// 検証したいときは [`normalize_repo_root_with`] を使う（#515 の方針）
pub fn normalize_repo_root(raw: &str) -> std::path::PathBuf {
    if legacy_1102() {
        return legacy_normalize_repo_root(raw);
    }
    normalize_repo_root_with(raw, std::path::MAIN_SEPARATOR)
}

/// [`normalize_repo_root`] の区切り明示版（テスト用に両プラットフォームぶんを回す）
pub fn normalize_repo_root_with(raw: &str, main_separator: char) -> std::path::PathBuf {
    let trimmed = raw.trim();
    std::path::PathBuf::from(
        crate::file_uri::native_separators_with(trimmed, main_separator).as_ref(),
    )
}

/// #1102 の修正を入れる前へ戻す逃げ道（`TAKO_1102_LEGACY=1`）。A/B 計測専用
fn legacy_1102() -> bool {
    std::env::var_os("TAKO_1102_LEGACY").is_some()
}

/// #1102 以前の [`normalize_repo_root`]（UNC だけを直し、他は git の `/` 表記のまま）
fn legacy_normalize_repo_root(raw: &str) -> std::path::PathBuf {
    let trimmed = raw.trim();
    if cfg!(windows) && trimmed.starts_with("//") && !trimmed.starts_with("///") {
        return std::path::PathBuf::from(trimmed.replace('/', "\\"));
    }
    std::path::PathBuf::from(trimmed)
}

/// パスから git リポジトリのルートを解決する（`git rev-parse --show-toplevel`）。
/// ファイルパスが渡された場合は親ディレクトリで解決する。リポ外なら None。
pub fn repo_root(path: &Path) -> Option<std::path::PathBuf> {
    let dir = if path.is_file() { path.parent()? } else { path };
    let output = git_invocation(dir, &["rev-parse", "--show-toplevel"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if output.status.success() {
        let root = String::from_utf8_lossy(&output.stdout);
        let root = root.trim();
        if !root.is_empty() {
            // git は Windows でも `/` 区切りで返す。UNC だけは実パス表記へ直す
            return Some(normalize_repo_root(root));
        }
    }
    None
}

// ──────────────────────── git log ────────────────────────

const LOG_FORMAT: &str = "%H\x01%h\x01%an\x01%cr\x01%s\x01%D\x01%P";
const FIELD_SEP: char = '\x01';

pub fn log_commits(repo: &Path, max_count: usize) -> Vec<GitCommit> {
    let out = run_git(
        repo,
        &[
            "log",
            "--all",
            &format!("--max-count={max_count}"),
            &format!("--format={LOG_FORMAT}"),
        ],
    )
    .unwrap_or_default();
    parse_log(&out)
}

fn parse_log(raw: &str) -> Vec<GitCommit> {
    raw.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(FIELD_SEP).collect();
            if f.len() < 7 {
                return None;
            }
            Some(GitCommit {
                hash: f[0].to_string(),
                short_hash: f[1].to_string(),
                author: f[2].to_string(),
                date_relative: f[3].to_string(),
                subject: f[4].to_string(),
                refs: f[5].to_string(),
                parents: f[6].split_whitespace().map(|s| s.to_string()).collect(),
            })
        })
        .collect()
}

/// 特定ファイルのコミット履歴を取得する（`git log --follow -- <file>`）。
/// リネームも追跡する。repo_root からの相対パスで指定する。
pub fn log_file_commits(repo: &Path, file_path: &str, max_count: usize) -> Vec<GitCommit> {
    let out = run_git(
        repo,
        &[
            "log",
            "--follow",
            &format!("--max-count={max_count}"),
            &format!("--format={LOG_FORMAT}"),
            "--",
            file_path,
        ],
    )
    .unwrap_or_default();
    parse_log(&out)
}

// ──────────────────────── プレビューの変更履歴（#338 / #2014） ────────────────────────

/// 変更履歴の取得（`git rev-parse` + `git log --follow`）の既定の上限（#2014）。
///
/// 根拠（実測 2026-10-16・macOS）: `git log --follow --max-count=50` はこのリポジトリ
/// （1,440 コミット）で 0.04〜0.27 秒、Homebrew 本体（53,069 コミット）でいちばん遅いファイルが
/// 0.61〜0.66 秒。30 秒はその約 45 倍で、さらに 1 桁大きいリポジトリでも打ち切らない見込み。
/// 待つのは background（UI スレッドは待たない）なので、上限は「返らない git（ネットワーク上の
/// フォルダ・ロック）を永久に待たず、失敗として知らせる」ためにある
pub const DEFAULT_CHANGELOG_TIMEOUT: Duration = Duration::from_secs(30);

/// 変更履歴の上限の上書き（秒）。0 / 不正 / 空は既定へ落ちる（**上限は外せない**）
pub const CHANGELOG_TIMEOUT_ENV: &str = "TAKO_CHANGELOG_GIT_TIMEOUT_SECS";

/// 変更履歴の上限（env で上書き可。外すことはできない。#2014）
pub fn changelog_timeout() -> Duration {
    crate::probe::parse_timeout_secs(
        std::env::var(CHANGELOG_TIMEOUT_ENV).ok().as_deref(),
        DEFAULT_CHANGELOG_TIMEOUT,
    )
}

/// 1 ファイルの変更履歴（プレビューの「履歴」ビューの材料。#338）
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileHistory {
    /// リポジトリのルート。git 管理外（リポジトリでない・git を起こせない）なら None
    pub repo_root: Option<std::path::PathBuf>,
    /// リポジトリからの相対パス（git 表記 = `/` 区切り。#520）
    pub rel_path: Option<String>,
    /// 新しい順のコミット
    pub commits: Vec<GitCommit>,
}

/// 変更履歴の取得が上限に達した（#2014。行の diff の展開 = #2150 も同じ）。文面は CLI / MCP の応答と
/// GUI の通知にそのまま出るので、パスを含めない（#927）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryTimedOut {
    /// 返らなかった git の段（`rev-parse --show-toplevel` / `log --follow` / `diff` /
    /// `diff-tree --root -p`）
    pub step: &'static str,
    /// 取得全体の上限
    pub budget: Duration,
}

impl HistoryTimedOut {
    /// 表示言語を明示しての文言（#2365。日本語は #2365 より前の固定文とバイト一致）。
    /// どちらの言語も段の名前（`git <段>`）と上限の env の名前を含む
    pub fn text_in(&self, lang: crate::i18n::Lang) -> String {
        let (secs, step) = (self.budget.as_secs(), self.step);
        match lang {
            crate::i18n::Lang::Ja => format!(
                "変更履歴の取得を {secs} 秒で打ち切った（`git {step}` が返らない。巨大なリポジトリ・\
                 ネットワーク上のフォルダ・ロック中の git を疑う。上限は env {CHANGELOG_TIMEOUT_ENV}）"
            ),
            crate::i18n::Lang::En => format!(
                "gave up reading the change history after {secs} s (`git {step}` did not return; \
                 suspect a huge repository, a folder on the network or a locked git. \
                 The limit is env {CHANGELOG_TIMEOUT_ENV})"
            ),
        }
    }
}

impl std::fmt::Display for HistoryTimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 表示言語は組んだその場の 1 回（CLI / MCP の応答と GUI の通知）
        f.write_str(&self.text_in(crate::i18n::lang()))
    }
}

/// 1 ファイルの変更履歴を**上限つきで**取る（#2014。`git rev-parse` → `git log --follow`）。
///
/// `budget` は 2 段を合わせた上限。UI スレッドで呼ばない（呼び手は dispatch の background の
/// ジョブ）。git 管理外・git を起こせない（PATH に無い）ときは `repo_root: None` の空の履歴で、
/// 上限に達したときだけ `Err`（従来の「git 管理外」の表示を変えない）
pub fn file_history(
    path: &Path,
    max_count: usize,
    budget: Duration,
) -> Result<FileHistory, HistoryTimedOut> {
    let start = Instant::now();
    let timed_out = |step| HistoryTimedOut { step, budget };
    let dir = if path.is_file() {
        path.parent()
    } else {
        Some(path)
    };
    let Some(dir) = dir else {
        return Ok(FileHistory::default());
    };
    let step = "rev-parse --show-toplevel";
    let Some(out) = bounded_git(dir, &["rev-parse", "--show-toplevel"], step, budget)
        .ok_or_else(|| timed_out(step))?
    else {
        return Ok(FileHistory::default());
    };
    let root = String::from_utf8_lossy(&out.stdout);
    let root = root.trim();
    if root.is_empty() {
        return Ok(FileHistory::default());
    }
    // git は Windows でも `/` 区切りで返す。OS の区切りへ寄せる（#1102）
    let repo = normalize_repo_root(root);
    // git は常に `/` 区切りのパスを期待する（#520）
    let rel = repo_relative(&repo, path).unwrap_or_else(|| to_git_path(path));
    let step = "log --follow";
    let commits = bounded_git(
        &repo,
        &[
            "log",
            "--follow",
            &format!("--max-count={max_count}"),
            &format!("--format={LOG_FORMAT}"),
            "--",
            &rel,
        ],
        step,
        budget.saturating_sub(start.elapsed()),
    )
    .ok_or_else(|| timed_out(step))?
    .map(|out| parse_log(&String::from_utf8_lossy(&out.stdout)))
    .unwrap_or_default();
    Ok(FileHistory {
        repo_root: Some(repo),
        rel_path: Some(rel),
        commits,
    })
}

/// git を上限つきで待つ（#2014）。`None` = 上限に達した（子は kill 済み）、`Some(None)` = 失敗
/// （終了コード・起動できない）、`Some(Some(出力))` = 成功。名札は段の名前だけ（パスを載せない = #927）
fn bounded_git(
    dir: &Path,
    args: &[&str],
    step: &str,
    budget: Duration,
) -> Option<Option<std::process::Output>> {
    let mut cmd = git_invocation(dir, args);
    match crate::probe::command_output_with_timeout(&mut cmd, &format!("git {step}"), budget) {
        crate::probe::Outcome::TimedOut { .. } => None,
        outcome => Some(outcome.into_output().filter(|o| o.status.success())),
    }
}

/// 特定コミットでの特定ファイルの diff を取得する。
/// `git diff <hash>^..<hash> -- <file>`（親を持たない初期コミットは
/// `git diff-tree --root -p` フォールバック。#487 で `git diff --root` から修正 =
/// 旧実装は「コミット vs 作業ツリー」を返していた）。
///
/// **上限なし**（`tako git show --file` の background のジョブが使う）。プレビューの変更履歴の
/// 行の展開は上限つきの [`commit_file_diff`] を通す（#2150）
pub fn diff_file_commit(repo: &Path, hash: &str, file_path: &str) -> Vec<DiffHunk> {
    let out = run_git(
        repo,
        &["diff", &format!("{hash}^..{hash}"), "--", file_path],
    );
    let raw = match out {
        Ok(s) => s,
        Err(_) => {
            run_git(repo, &["diff-tree", "--root", "-p", hash, "--", file_path]).unwrap_or_default()
        }
    };
    let files = parse_diff(&raw);
    files.into_iter().flat_map(|f| f.hunks).collect()
}

/// [`diff_file_commit`] の**上限つき**版（プレビューの変更履歴の行の展開。#338 / #2150）。
///
/// 同じ 2 段（`git diff <hash>^..<hash>` → 失敗したら `git diff-tree --root -p`）・同じ解析で、
/// `budget` は 2 段を合わせた上限（変更履歴と同じ [`changelog_timeout`] を渡す）。UI スレッドで
/// 呼ばない（呼び手は dispatch の background のジョブ）。git を起こせない・2 段とも失敗したときは
/// 従来どおり空で、上限に達したときだけ `Err`
pub fn commit_file_diff(
    repo: &Path,
    hash: &str,
    file_path: &str,
    budget: Duration,
) -> Result<Vec<DiffHunk>, HistoryTimedOut> {
    let start = Instant::now();
    let timed_out = |step| HistoryTimedOut { step, budget };
    let step = "diff";
    let range = format!("{hash}^..{hash}");
    let out = match bounded_git(repo, &["diff", &range, "--", file_path], step, budget)
        .ok_or_else(|| timed_out(step))?
    {
        Some(out) => Some(out),
        None => {
            let step = "diff-tree --root -p";
            bounded_git(
                repo,
                &["diff-tree", "--root", "-p", hash, "--", file_path],
                step,
                budget.saturating_sub(start.elapsed()),
            )
            .ok_or_else(|| timed_out(step))?
        }
    };
    let raw = out
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    let files = parse_diff(&raw);
    Ok(files.into_iter().flat_map(|f| f.hunks).collect())
}

// ──────────────────────── git branch ────────────────────────

pub fn list_branches(repo: &Path) -> Vec<GitBranch> {
    let out = run_git(
        repo,
        &[
            "branch",
            "-a",
            "--sort=-committerdate",
            // ローカル / リモートの判定は完全な `%(refname)` で行う（#544）。
            // `%(refname:short)` は曖昧性解決で形が変わる（`refs/remotes/origin/HEAD`
            // が `origin` まで縮む）ので種別判定には使えない。表示名は refname から
            // 名前空間の接頭辞を外して機械的に決める
            "--format=%(HEAD)\t%(refname)\t%(symref)\t%(objectname:short)\t%(subject)",
        ],
    )
    .unwrap_or_default();
    parse_branches(&out)
}

/// `git branch -a --format=...` の 1 行 1 ブランチ出力を読む。
///
/// 落とす行:
/// - シンボリック参照（`refs/remotes/origin/HEAD` → `origin/main`）。ブランチ実体ではなく、
///   短縮名が `origin` になるため以前はローカルブランチとして現れていた（#544）
/// - detached HEAD のとき git が先頭に出す `(HEAD detached at abc1234)` 疑似行
///   （`refs/` 始まりでないので名前空間の判定で自然に外れる）
fn parse_branches(raw: &str) -> Vec<GitBranch> {
    raw.lines()
        .filter_map(|line| {
            let mut f = line.splitn(5, '\t');
            let head = f.next()?;
            let refname = f.next()?;
            let symref = f.next()?;
            let hash = f.next()?.to_string();
            let subject = f.next().unwrap_or("").to_string();
            if !symref.is_empty() {
                return None;
            }
            let (name, is_remote) = if let Some(short) = refname.strip_prefix("refs/heads/") {
                (short.to_string(), false)
            } else if let Some(short) = refname.strip_prefix("refs/remotes/") {
                (short.to_string(), true)
            } else {
                return None;
            };
            Some(GitBranch {
                is_current: head == "*",
                is_remote,
                name,
                commit_hash: hash,
                subject,
            })
        })
        .collect()
}

// ──────────────────────── git status ────────────────────────

pub fn status(repo: &Path) -> GitStatus {
    let out = run_git(repo, &["status", "--porcelain=v2", "--branch", "-uall"]).unwrap_or_default();
    parse_status(&out)
}

/// ファイルツリーの色付け用の status（#1009）。`status()` に `--ignored=matching` を足して
/// **`.gitignore` 対象も返す**版。`matching` を選ぶのは、丸ごと無視されるディレクトリを
/// `target/` の 1 行で返してくれる = 配下を列挙しないため（tako 自身の 39GB の `target/` でも
/// 実測 10ms）。`traditional` は `-uall` と併せると中身を全部展開してしまう
pub fn status_tree(repo: &Path) -> GitStatus {
    let out = run_git(
        repo,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-uall",
            "--ignored=matching",
        ],
    )
    .unwrap_or_default();
    parse_status(&out)
}

pub(crate) fn parse_status(raw: &str) -> GitStatus {
    let legacy_3119 = issue3119_legacy();
    let mut result = GitStatus::default();
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            result.branch = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("# branch.upstream ") {
            result.upstream = rest.to_string();
        } else if line.starts_with("1 ") || line.starts_with("2 ") {
            // 通常変更 / リネーム
            let bytes = line.as_bytes();
            if bytes.len() > 4 {
                // 切り出し安全: porcelain v2 の XY は行頭の `1 ` / `2 ` の直後の ASCII 2 文字
                let xy_str = &line[2..4];
                let mut chars = xy_str.chars();
                let index = chars.next().unwrap_or('.');
                let worktree = chars.next().unwrap_or('.');
                // パスは `1` がフィールド 9、`2`（リネーム / コピー）は類似度の欄（`R100`）が
                // 1 つ多くフィールド 10（#3119。9 で切ると `R100 新しい名前` をパスにしていた）
                let fields = if line.starts_with("2 ") && !legacy_3119 {
                    10
                } else {
                    9
                };
                let rest = line.splitn(fields, ' ').last().unwrap_or("");
                // リネーム (2 ...) はタブ区切りで new\told になる。引用つきのパスの中のタブは
                // `\t` の 2 文字なので、素のタブは区切りだけ
                let path = unquote_path(rest.split('\t').next().unwrap_or(rest));
                result.entries.push(GitStatusEntry {
                    path,
                    index,
                    worktree,
                });
            }
        } else if line.starts_with("u ") {
            // #494: マージ未解決（unmerged）。
            // `u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>` の 11 フィールド。
            // これを無視していたため、コンフリクト中のファイルが git パネルから
            // まるごと消え「変更はありません」と表示されていた
            if line.len() > 4 {
                let path = unquote_path(line.splitn(11, ' ').last().unwrap_or(""));
                if !path.is_empty() {
                    result.entries.push(GitStatusEntry {
                        path,
                        // XY はコンフリクトの種類（UU / AA / DU 等）だが、
                        // UI では一律「未解決」として扱えば足りる
                        index: 'u',
                        worktree: 'u',
                    });
                }
            }
        } else if let Some(rest) = line.strip_prefix("? ") {
            let path = unquote_path(rest);
            result.entries.push(GitStatusEntry {
                path,
                index: '?',
                worktree: '?',
            });
        } else if let Some(rest) = line.strip_prefix("! ") {
            // #1009: `--ignored` を付けたときだけ出る無視エントリ。
            // `status()` は `--ignored` を渡さないので既存の呼び出し側には現れない
            // （ディレクトリの末尾の `/` は引用の内側 = `"\347\224\237…/"`。外すと `生成物/`）
            let path = unquote_path(rest);
            if !path.is_empty() {
                result.entries.push(GitStatusEntry {
                    path,
                    index: IGNORED_MARK,
                    worktree: IGNORED_MARK,
                });
            }
        }
    }
    result
}

/// working tree 全体の変更行数（追加, 削除）。`git diff --shortstat HEAD` の
/// 「2 files changed, 126 insertions(+), 41 deletions(-)」をパースする（#217 サイドバー用。
/// HEAD が無い空リポジトリ等では (0, 0)）
pub fn diff_shortstat(repo: &Path) -> (usize, usize) {
    let out = run_git(repo, &["diff", "--shortstat", "HEAD"]).unwrap_or_default();
    parse_shortstat(&out)
}

fn parse_shortstat(raw: &str) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for part in raw.split(',') {
        let part = part.trim();
        if let Some(n) = part
            .strip_suffix(" insertions(+)")
            .or_else(|| part.strip_suffix(" insertion(+)"))
        {
            added = n.trim().parse().unwrap_or(0);
        } else if let Some(n) = part
            .strip_suffix(" deletions(-)")
            .or_else(|| part.strip_suffix(" deletion(-)"))
        {
            removed = n.trim().parse().unwrap_or(0);
        }
    }
    (added, removed)
}

// ──────────────────────── git diff ────────────────────────

/// `git diff` の種別
pub enum DiffTarget {
    /// ワーキングツリー vs index（`git diff`）
    Unstaged,
    /// index vs HEAD（`git diff --cached`）
    Staged,
    /// 特定コミットの diff（`git diff <commit>^..<commit>`。親を持たない初期コミットは
    /// `git diff-tree --root -p <commit>` へフォールバック）
    Commit(String),
}

pub fn diff(repo: &Path, target: &DiffTarget) -> Vec<DiffFile> {
    let args: Vec<String> = match target {
        DiffTarget::Unstaged => vec!["diff".into()],
        DiffTarget::Staged => vec!["diff".into(), "--cached".into()],
        DiffTarget::Commit(hash) => vec!["diff".into(), format!("{hash}^..{hash}")],
    };
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let out = match run_git(repo, &arg_refs) {
        Ok(out) => out,
        Err(_) if matches!(target, DiffTarget::Commit(_)) => {
            // 初期コミット: 親がないので diff-tree --root でフォールバックする（#487。
            // 旧実装の `git diff --root <hash>` は「そのコミット vs 作業ツリー」を返すため、
            // 初期コミットを選ぶと作業ツリーの差分が表示されてしまっていた）
            if let DiffTarget::Commit(hash) = target {
                run_git(repo, &["diff-tree", "--root", "-p", hash]).unwrap_or_default()
            } else {
                String::new()
            }
        }
        Err(_) => String::new(),
    };
    parse_diff(&out)
}

fn parse_diff(raw: &str) -> Vec<DiffFile> {
    let mut files = Vec::new();
    let mut current_file: Option<DiffFile> = None;
    let mut current_hunk: Option<DiffHunk> = None;

    for line in raw.lines() {
        if let Some(header) = line.strip_prefix("diff --git ") {
            // 前のハンクを閉じる
            if let Some(hunk) = current_hunk.take() {
                if let Some(file) = current_file.as_mut() {
                    file.hunks.push(hunk);
                }
            }
            // 前のファイルを閉じる
            if let Some(file) = current_file.take() {
                files.push(file);
            }
            // パスは `b/path` から取る（リネーム時は b 側が新パス。引用つきは外す = #3119）
            let path = diff_header_new_path(header);
            current_file = Some(DiffFile {
                path,
                hunks: Vec::new(),
            });
        } else if line.starts_with("@@ ") {
            if let Some(hunk) = current_hunk.take() {
                if let Some(file) = current_file.as_mut() {
                    file.hunks.push(hunk);
                }
            }
            current_hunk = Some(DiffHunk {
                header: line.to_string(),
                lines: Vec::new(),
            });
        } else if let Some(hunk) = current_hunk.as_mut() {
            let (kind, content) = if let Some(rest) = line.strip_prefix('+') {
                (DiffLineKind::Add, rest)
            } else if let Some(rest) = line.strip_prefix('-') {
                (DiffLineKind::Remove, rest)
            } else if let Some(rest) = line.strip_prefix(' ') {
                (DiffLineKind::Context, rest)
            } else {
                (DiffLineKind::Context, line)
            };
            hunk.lines.push(DiffLine {
                kind,
                content: content.to_string(),
            });
        }
    }
    if let Some(hunk) = current_hunk {
        if let Some(file) = current_file.as_mut() {
            file.hunks.push(hunk);
        }
    }
    if let Some(file) = current_file {
        files.push(file);
    }
    files
}

// ──────────────────────── グラフレイアウト ────────────────────────

/// グラフ色パレット（Catppuccin Mocha ベース、8 色ローテーション）
pub const GRAPH_PALETTE: [Rgb; 8] = [
    Rgb::from_hex(0x89b4fa), // Blue
    Rgb::from_hex(0xa6e3a1), // Green
    Rgb::from_hex(0xf9e2af), // Yellow
    Rgb::from_hex(0xf38ba8), // Red
    Rgb::from_hex(0xcba6f7), // Mauve
    Rgb::from_hex(0x94e2d5), // Teal
    Rgb::from_hex(0xfab387), // Peach
    Rgb::from_hex(0xf5c2e7), // Pink
];

/// グラフレイアウトの計算結果
#[derive(Debug, Clone)]
pub struct GraphLayout {
    pub rows: Vec<GraphRow>,
    /// ref 名 → 色パレットインデックスの対応（バッジ色用）
    pub ref_colors: std::collections::HashMap<String, usize>,
    /// 全行での最大レーン数（グラフ列の幅計算用）
    pub max_lanes: usize,
}

/// 1 行分のグラフレイアウト
#[derive(Debug, Clone)]
pub struct GraphRow {
    /// このコミットが配置されるレーン（0-indexed）
    pub lane: usize,
    /// 色パレットのインデックス
    pub color_index: usize,
    /// この行で使われるレーン数
    pub num_lanes: usize,
    /// 描画指示のリスト
    pub lines: Vec<GraphLine>,
}

/// 1 本の描画指示
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GraphLine {
    /// 縦線（行全体を貫通。パススルーまたは継続）
    Vertical { lane: usize, color_index: usize },
    /// 縦線上半分（上端→中央。到着側、下に親がない場合）
    VerticalTop { lane: usize, color_index: usize },
    /// 縦線下半分（中央→下端。新しいブランチの先端）
    VerticalBottom { lane: usize, color_index: usize },
    /// S 字カーブ（中央→下端。分岐 or マージの接続線）
    CurveDown {
        from_lane: usize,
        to_lane: usize,
        color_index: usize,
    },
}

/// コミット列からグラフレイアウトを計算する（newest-first 順の入力を想定）
pub fn compute_graph_layout(commits: &[GitCommit]) -> GraphLayout {
    use std::collections::HashMap;

    let mut active: Vec<Option<String>> = Vec::new();
    let mut lane_colors: Vec<usize> = Vec::new();
    let mut next_color: usize = 0;
    let mut rows = Vec::with_capacity(commits.len());
    let mut ref_colors: HashMap<String, usize> = HashMap::new();
    let mut max_lanes: usize = 0;

    for commit in commits {
        // 1. このコミットのレーンを決定
        let found = active
            .iter()
            .position(|s| s.as_deref() == Some(&*commit.hash));
        let has_line_above = found.is_some();

        let lane = if let Some(l) = found {
            l
        } else {
            // ブランチの先端（まだどこにも予約されていない）→ 空きレーンを確保
            let l = first_empty(&active);
            if l >= active.len() {
                active.push(Some(commit.hash.clone()));
                lane_colors.push(next_color);
            } else {
                active[l] = Some(commit.hash.clone());
                lane_colors[l] = next_color;
            }
            next_color = (next_color + 1) % GRAPH_PALETTE.len();
            l
        };

        let color_index = lane_colors[lane];

        // 2. ref 名 → 色の対応を記録
        if !commit.refs.is_empty() {
            for r in commit.refs.split(", ") {
                ref_colors.insert(r.to_string(), color_index);
            }
        }

        // 3. エッジを構築
        struct Edge {
            from: usize,
            to: usize,
            color: usize,
        }
        let mut edges: Vec<Edge> = Vec::new();

        // 他のアクティブレーンのパススルーエッジ
        for (i, slot) in active.iter().enumerate() {
            if i != lane && slot.is_some() {
                edges.push(Edge {
                    from: i,
                    to: i,
                    color: lane_colors[i],
                });
            }
        }

        // コミットのレーンをクリア
        active[lane] = None;

        // 各親のエッジを処理
        for (pi, parent) in commit.parents.iter().enumerate() {
            let existing = active.iter().position(|s| s.as_deref() == Some(&**parent));
            if let Some(pl) = existing {
                // 親が既に別レーンにいる → マージエッジ
                edges.push(Edge {
                    from: lane,
                    to: pl,
                    color: lane_colors[pl],
                });
            } else if pi == 0 {
                // 第 1 親はコミットのレーンを継承（直線継続）
                active[lane] = Some(parent.clone());
                edges.push(Edge {
                    from: lane,
                    to: lane,
                    color: color_index,
                });
            } else {
                // 第 2 親以降 → 新しいレーンを確保
                let nl = first_empty(&active);
                let c = next_color;
                next_color = (next_color + 1) % GRAPH_PALETTE.len();
                if nl >= active.len() {
                    active.push(Some(parent.clone()));
                    lane_colors.push(c);
                } else {
                    active[nl] = Some(parent.clone());
                    lane_colors[nl] = c;
                }
                edges.push(Edge {
                    from: lane,
                    to: nl,
                    color: c,
                });
            }
        }

        // 4. 末尾の空きレーンを除去してコンパクト化
        while active.last() == Some(&None) {
            active.pop();
            lane_colors.pop();
        }

        let num_lanes = active.len().max(lane + 1);
        if num_lanes > max_lanes {
            max_lanes = num_lanes;
        }

        // 5. エッジを描画指示に変換
        let has_continuation = edges.iter().any(|e| e.from == lane && e.to == lane);
        let mut lines = Vec::new();

        // パススルー縦線（他のレーンの直線通過）
        for e in &edges {
            if e.from == e.to && e.from != lane {
                lines.push(GraphLine::Vertical {
                    lane: e.from,
                    color_index: e.color,
                });
            }
        }

        // コミット自身のレーンの縦線
        if has_continuation {
            if has_line_above {
                lines.push(GraphLine::Vertical { lane, color_index });
            } else {
                lines.push(GraphLine::VerticalBottom { lane, color_index });
            }
        } else if has_line_above {
            lines.push(GraphLine::VerticalTop { lane, color_index });
        }

        // 分岐・マージのカーブ線
        for e in &edges {
            if e.from != e.to {
                lines.push(GraphLine::CurveDown {
                    from_lane: e.from,
                    to_lane: e.to,
                    color_index: e.color,
                });
            }
        }

        rows.push(GraphRow {
            lane,
            color_index,
            num_lanes,
            lines,
        });
    }

    GraphLayout {
        rows,
        ref_colors,
        max_lanes,
    }
}

/// アクティブレーン配列で最初の空きスロットを返す（無ければ末尾の次のインデックス）
fn first_empty(active: &[Option<String>]) -> usize {
    active
        .iter()
        .position(|s| s.is_none())
        .unwrap_or(active.len())
}

// ──────────────────────── コミット詳細（#495）────────────────────────

/// コミットの変更ファイル 1 件（`git show --numstat` + `--diff-filter` から）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFileChange {
    pub path: String,
    /// 変更種別: A(dd) / M(odify) / D(elete) / R(ename) / C(opy)
    pub kind: char,
    pub additions: usize,
    pub deletions: usize,
    /// リネーム元のパス（kind=R のときのみ有値）
    pub old_path: Option<String>,
}

/// コミットの詳細情報（#495。`git show` 相当）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitDetail {
    pub hash: String,
    pub author_name: String,
    pub author_email: String,
    pub author_date: String,
    pub committer_name: String,
    pub committer_email: String,
    pub committer_date: String,
    pub subject: String,
    pub body: String,
    pub parents: Vec<String>,
    pub files: Vec<CommitFileChange>,
}

/// 特定コミットの詳細を取得する（#495）。
/// `git log -1 --format=...` でメタ情報、`git diff-tree --no-commit-id -r --numstat --diff-filter` で
/// 変更ファイル一覧を取る（`git show --stat` より機械可読）。
/// 初期コミット（親なし）は `--root` を付けて対応する
pub fn show_commit(repo: &Path, hash: &str) -> Result<CommitDetail, String> {
    show_commit_typed(repo, hash).map_err(GitError::into_ja)
}

/// [`show_commit`] の型の口（#2365。CLI `tako git show` / MCP `tako_git_show` の dispatch が通る）
pub fn show_commit_typed(repo: &Path, hash: &str) -> Result<CommitDetail, GitError> {
    const DETAIL_FORMAT: &str = "%H\x01%an\x01%ae\x01%ai\x01%cn\x01%ce\x01%ci\x01%s\x01%b\x01%P";
    let meta_raw = run_git_typed(
        repo,
        &["log", "-1", &format!("--format={DETAIL_FORMAT}"), hash],
    )?;
    let meta_raw = meta_raw.trim_end();
    // %b（本文）に改行が含まれ得るので、最後の \x01 以降を parents として取る
    // フォーマット: hash\x01author\x01email\x01date\x01cn\x01ce\x01cd\x01subject\x01body\x01parents
    // body 内に \x01 が入ることは現実的に無いが、分割は先頭 7 + 末尾 1 で固定して安全に取る
    let fields: Vec<&str> = meta_raw.splitn(8, '\x01').collect();
    if fields.len() < 8 {
        return Err(GitError::CommitUnparsable(hash.to_string()));
    }
    // fields[7] = "subject\x01body\x01parents" — 末尾から parents を分離
    let rest = fields[7];
    let (subject_body, parents_str) = rest.rsplit_once('\x01').unwrap_or((rest, ""));
    let (subject, body_raw) = subject_body
        .split_once('\x01')
        .unwrap_or((subject_body, ""));
    let body = body_raw.trim_end().to_string();
    let parents: Vec<String> = parents_str
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();

    // 変更ファイル一覧: diff-tree --numstat + diff-tree --diff-filter で種別を取る
    let numstat_args = if parents.is_empty() {
        vec![
            "diff-tree",
            "--root",
            "--no-commit-id",
            "-r",
            "--numstat",
            hash,
        ]
    } else {
        vec!["diff-tree", "--no-commit-id", "-r", "--numstat", hash]
    };
    let numstat_raw = run_git(repo, &numstat_args).unwrap_or_default();
    let filter_args = if parents.is_empty() {
        vec![
            "diff-tree",
            "--root",
            "--no-commit-id",
            "-r",
            "--diff-filter=AMDRC",
            "--name-status",
            hash,
        ]
    } else {
        vec![
            "diff-tree",
            "--no-commit-id",
            "-r",
            "--diff-filter=AMDRC",
            "--name-status",
            hash,
        ]
    };
    let filter_raw = run_git(repo, &filter_args).unwrap_or_default();
    let files = parse_commit_files(&numstat_raw, &filter_raw);

    Ok(CommitDetail {
        hash: fields[0].to_string(),
        author_name: fields[1].to_string(),
        author_email: fields[2].to_string(),
        author_date: fields[3].to_string(),
        committer_name: fields[4].to_string(),
        committer_email: fields[5].to_string(),
        committer_date: fields[6].to_string(),
        subject: subject.to_string(),
        body,
        parents,
        files,
    })
}

/// コミットの変更ファイル一覧を `diff-tree --numstat` と `--name-status` の出力から組む
/// （#495。#3119 で引用つきのパスを外す。タブ区切りの各欄は git が別々に引用する）
fn parse_commit_files(numstat_raw: &str, filter_raw: &str) -> Vec<CommitFileChange> {
    // name-status からパス→種別のマップを作る
    let mut kind_map: std::collections::HashMap<String, (char, Option<String>)> =
        std::collections::HashMap::new();
    for line in filter_raw.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 2 {
            let k = parts[0].chars().next().unwrap_or('M');
            if k == 'R' || k == 'C' {
                // リネーム/コピー: "R100\told\tnew" のように来る
                if parts.len() >= 3 {
                    kind_map.insert(unquote_path(parts[2]), (k, Some(unquote_path(parts[1]))));
                }
            } else {
                kind_map.insert(unquote_path(parts[1]), (k, None));
            }
        }
    }

    // numstat を走査（タブ区切り: "追加\t削除\tパス"）
    let mut files = Vec::new();
    for line in numstat_raw.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 3 {
            continue;
        }
        // バイナリファイルは "-\t-\tpath" になる
        let additions = parts[0].parse().unwrap_or(0);
        let deletions = parts[1].parse().unwrap_or(0);
        // リネームは "old => new" や "{prefix => suffix}" の形。最後のパスを取る
        let path = if parts.len() > 3 {
            // タブ区切り 4 列目以降がある = パス内にタブ（git はタブを含むパスを引用するので、
            // 引用を外す前に素のタブで割れることは無いはず。従来の形を残す）
            parts[2..].join("\t")
        } else {
            parts[2].to_string()
        };
        let path = unquote_path(&path);
        let (kind, old_path) = kind_map.get(&path).cloned().unwrap_or(('M', None));
        files.push(CommitFileChange {
            path,
            kind,
            additions,
            deletions,
            old_path,
        });
    }
    files
}

// ──────────────────────── 操作系 API ────────────────────────

/// git add: 指定パスをステージングする。パスが空なら全変更（`git add -A`）
pub fn stage(repo: &Path, paths: &[&str]) -> Result<String, String> {
    stage_typed(repo, paths).map_err(GitError::into_ja)
}

/// [`stage`] の型の口（#2365）
pub fn stage_typed(repo: &Path, paths: &[&str]) -> Result<String, GitError> {
    if paths.is_empty() {
        run_git_typed(repo, &["add", "-A"])
    } else {
        let mut args = vec!["add", "--"];
        args.extend(paths);
        run_git_typed(repo, &args)
    }
}

/// git reset HEAD: 指定パスをアンステージする。パスが空なら全アンステージ
pub fn unstage(repo: &Path, paths: &[&str]) -> Result<String, String> {
    unstage_typed(repo, paths).map_err(GitError::into_ja)
}

/// [`unstage`] の型の口（#2365）
pub fn unstage_typed(repo: &Path, paths: &[&str]) -> Result<String, GitError> {
    if paths.is_empty() {
        run_git_typed(repo, &["reset", "HEAD"])
    } else {
        let mut args = vec!["reset", "HEAD", "--"];
        args.extend(paths);
        run_git_typed(repo, &args)
    }
}

/// コミットメッセージの最大長（バイト。#494）。
/// git 自体に上限は無いが、1 行入力欄へ巨大なテキストが貼られたときに
/// 描画・差分計算が重くなるのを防ぐための実用上の歯止め。
pub const COMMIT_MESSAGE_MAX: usize = 4096;

/// git パネルの 1 行入力欄向けにコミットメッセージを正規化する（#494）。
///
/// - 改行・タブを含む制御文字は半角空白へ潰す（1 行入力欄に改行は入れられないため、
///   複数行メッセージを貼られても壊れた表示にならないようにする）
/// - サロゲートペア・結合文字などの通常の文字はそのまま通す（Rust の String は
///   常に妥当な UTF-8 なので不正バイトは原理的に混入しない）
/// - `COMMIT_MESSAGE_MAX` を超える分は**文字境界で**切り捨てる
pub fn sanitize_commit_message(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(COMMIT_MESSAGE_MAX));
    for ch in input.chars() {
        let ch = if ch.is_control() { ' ' } else { ch };
        if out.len() + ch.len_utf8() > COMMIT_MESSAGE_MAX {
            break;
        }
        out.push(ch);
    }
    out
}

/// コミットを実行できない理由（#494）。UI・CLI で共通の判定にするため core に置く。
/// 文言化は呼び出し側（UI は日英、CLI は日本語）で行う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitBlock {
    /// メッセージが空（空白のみを含む）
    EmptyMessage,
    /// コミット対象の変更が無い
    NoChanges,
}

/// コミットの実行可否を判定する（#494）。`None` なら実行可能。
pub fn commit_block(message: &str, has_changes: bool) -> Option<CommitBlock> {
    if message.trim().is_empty() {
        Some(CommitBlock::EmptyMessage)
    } else if !has_changes {
        Some(CommitBlock::NoChanges)
    } else {
        None
    }
}

/// git commit -m: メッセージ付きコミット。`all` = true で `-a`（tracked のみ auto stage）
pub fn commit(repo: &Path, message: &str, all: bool) -> Result<String, String> {
    commit_typed(repo, message, all).map_err(GitError::into_ja)
}

/// [`commit`] の型の口（#2365）
pub fn commit_typed(repo: &Path, message: &str, all: bool) -> Result<String, GitError> {
    if message.trim().is_empty() {
        return Err(GitError::EmptyCommitMessage);
    }
    let mut args = vec!["commit"];
    if all {
        args.push("-a");
    }
    args.push("-m");
    args.push(message);
    run_git_typed(repo, &args)
}

/// git pull
pub fn pull(repo: &Path) -> Result<String, String> {
    pull_typed(repo).map_err(GitError::into_ja)
}

/// [`pull`] の型の口（#2365）
pub fn pull_typed(repo: &Path) -> Result<String, GitError> {
    run_git_typed(repo, &["pull"])
}

/// git push
pub fn push(repo: &Path) -> Result<String, String> {
    push_typed(repo).map_err(GitError::into_ja)
}

/// [`push`] の型の口（#2365）
pub fn push_typed(repo: &Path) -> Result<String, GitError> {
    run_git_typed(repo, &["push"])
}

// ──────────────── ブランチ操作 / マージ / コンフリクト（#496）────────────────

/// 進行中のマルチステップ操作（#496）。コンフリクトを起こし得るものだけを扱う。
/// 「今どの操作の途中で止まっているか」で中止コマンドが変わるため区別する
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepoOperation {
    /// 進行中の操作なし（通常状態）
    #[default]
    None,
    Merging,
    Rebasing,
    CherryPicking,
    Reverting,
}

impl RepoOperation {
    /// CLI / MCP の JSON へ出す安定した識別子
    pub fn as_str(&self) -> &'static str {
        match self {
            RepoOperation::None => "none",
            RepoOperation::Merging => "merging",
            RepoOperation::Rebasing => "rebasing",
            RepoOperation::CherryPicking => "cherry-picking",
            RepoOperation::Reverting => "reverting",
        }
    }

    /// 中止に使う git サブコマンド。`None` は中止対象が無い
    pub fn abort_args(&self) -> Option<[&'static str; 2]> {
        match self {
            RepoOperation::None => None,
            RepoOperation::Merging => Some(["merge", "--abort"]),
            RepoOperation::Rebasing => Some(["rebase", "--abort"]),
            RepoOperation::CherryPicking => Some(["cherry-pick", "--abort"]),
            RepoOperation::Reverting => Some(["revert", "--abort"]),
        }
    }

    pub fn is_active(&self) -> bool {
        *self != RepoOperation::None
    }
}

/// コンフリクト状態（#496 Part 2）。
/// 進行中の操作・未解決ファイル・マージ元/先を 1 まとめにして UI / CLI / MCP へ返す
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConflictState {
    pub operation: RepoOperation,
    /// 未解決（unmerged）ファイルのパス
    pub files: Vec<String>,
    /// マージ先 = 現在のブランチ（detached HEAD なら空）
    pub ours: String,
    /// マージ元（`MERGE_HEAD` 等の ref 名。解決できなければ短縮ハッシュ）
    pub theirs: Option<String>,
}

impl ConflictState {
    /// コンフリクトカードを出すべき状態か。
    /// 操作が進行中なら未解決ファイルが 0 でも（= 解決済みでコミット待ち）カードは出す
    pub fn is_active(&self) -> bool {
        self.operation.is_active()
    }
}

/// `.git` ディレクトリの実体を解決する（worktree では `.git` がファイルなので rev-parse を使う）
fn git_dir(repo: &Path) -> Option<std::path::PathBuf> {
    let out = run_git(repo, &["rev-parse", "--absolute-git-dir"]).ok()?;
    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(std::path::PathBuf::from(trimmed))
    }
}

/// 進行中の操作とコンフリクトファイルを取得する（#496）
pub fn conflict_state(repo: &Path) -> ConflictState {
    let st = status(repo);
    let files: Vec<String> = st
        .entries
        .iter()
        .filter(|e| e.is_conflicted())
        .map(|e| e.path.clone())
        .collect();

    let Some(dir) = git_dir(repo) else {
        return ConflictState {
            operation: RepoOperation::None,
            files,
            ours: st.branch,
            theirs: None,
        };
    };
    // 判定順はリカバリの緊急度が高い順。rebase は 2 種類のディレクトリ形式がある
    let operation = if dir.join("MERGE_HEAD").exists() {
        RepoOperation::Merging
    } else if dir.join("rebase-merge").exists() || dir.join("rebase-apply").exists() {
        RepoOperation::Rebasing
    } else if dir.join("CHERRY_PICK_HEAD").exists() {
        RepoOperation::CherryPicking
    } else if dir.join("REVERT_HEAD").exists() {
        RepoOperation::Reverting
    } else {
        RepoOperation::None
    };

    let theirs = match operation {
        RepoOperation::Merging => describe_ref(repo, "MERGE_HEAD"),
        RepoOperation::CherryPicking => describe_ref(repo, "CHERRY_PICK_HEAD"),
        RepoOperation::Reverting => describe_ref(repo, "REVERT_HEAD"),
        // rebase 中は「取り込み中のコミット」が theirs 側になる
        RepoOperation::Rebasing => describe_ref(repo, "REBASE_HEAD"),
        RepoOperation::None => None,
    };

    ConflictState {
        operation,
        files,
        ours: st.branch,
        theirs,
    }
}

/// ref を人が読める名前へ解決する（ブランチ名が取れなければ短縮ハッシュ）
fn describe_ref(repo: &Path, refname: &str) -> Option<String> {
    if let Ok(name) = run_git(
        repo,
        &["name-rev", "--name-only", "--no-undefined", refname],
    ) {
        let name = name.trim();
        if !name.is_empty() {
            // `remotes/origin/foo~1` のような表現はそのまま出す（何を取り込んでいるかが分かる）
            return Some(name.to_string());
        }
    }
    run_git(repo, &["rev-parse", "--short", refname])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// ブランチ名として使えるかを検証する（#496）。
///
/// git 自身の `check-ref-format` に相当する規則を純関数で持つ。目的は 2 つ:
/// - **引数注入の遮断**: `-d` のような名前をそのまま `git branch` へ渡すとオプションとして
///   解釈される。`git checkout <branch>` は `--` でオプション終端を作れない
///   （`git checkout -- x` は「ファイルの復元」になる）ので、名前側で弾くしかない
/// - 実行前に理由を日本語で返す（git のエラーを読ませない）
pub fn validate_branch_name(name: &str) -> Result<(), String> {
    validate_branch_name_typed(name).map_err(GitError::into_ja)
}

/// [`validate_branch_name`] の型の口（#2365。dispatch が表示言語で断る）
pub fn validate_branch_name_typed(name: &str) -> Result<(), GitError> {
    if name.is_empty() {
        return Err(GitError::BranchNameEmpty);
    }
    if name.starts_with('-') {
        return Err(GitError::BranchNameLeadingDash);
    }
    if name.chars().any(|c| c.is_control() || c == ' ') {
        return Err(GitError::BranchNameSpace);
    }
    if let Some(c) = name.chars().find(|c| "~^:?*[\\".contains(*c)) {
        return Err(GitError::BranchNameChar(c));
    }
    if name.contains("..") || name.contains("@{") || name == "@" {
        return Err(GitError::BranchNameDots);
    }
    if name.starts_with('/') || name.ends_with('/') || name.contains("//") {
        return Err(GitError::BranchNameSlash);
    }
    if name.ends_with('.') || name.ends_with(".lock") {
        return Err(GitError::BranchNameEnd);
    }
    if name.split('/').any(|part| part.starts_with('.')) {
        return Err(GitError::BranchNameDotComponent);
    }
    Ok(())
}

/// ref（ブランチ・タグ・ハッシュ）が実在するか
pub fn ref_exists(repo: &Path, refname: &str) -> bool {
    if refname.starts_with('-') {
        return false;
    }
    run_git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{refname}^{{commit}}"),
        ],
    )
    .map(|s| !s.trim().is_empty())
    .unwrap_or(false)
}

/// ローカルブランチが存在するか
pub fn local_branch_exists(repo: &Path, name: &str) -> bool {
    if name.starts_with('-') {
        return false;
    }
    run_git(
        repo,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{name}"),
        ],
    )
    .is_ok()
}

/// 追跡対象ファイルのうち未コミット変更があるものを返す（untracked は切替・マージを阻害しない）
fn dirty_tracked_files(status: &GitStatus) -> Vec<String> {
    status
        .entries
        .iter()
        .filter(|e| !e.is_untracked())
        .map(|e| e.path.clone())
        .collect()
}

/// ブランチ切替の事前提示（#496）。
/// 「黙って強制切替 / stash しない」ため、実行前に何が起きるかを機械可読で返す
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutPreview {
    pub target: String,
    pub current: String,
    /// 未コミット変更のある追跡ファイル
    pub dirty_files: Vec<String>,
    /// 切替で上書きされるため git が切替を**拒否する**ファイル（dirty ∩ 切替差分）
    pub blocking_files: Vec<String>,
    /// 切替後もそのまま持ち越される変更ファイル（dirty − blocking）
    pub carried_files: Vec<String>,
    /// 切替で内容が入れ替わるファイル数
    pub changed_files: usize,
    /// リモート追跡ブランチから同名のローカルブランチを新規作成する切替か
    pub creates_local_branch: bool,
    /// 実行を止めるべき理由（進行中のコンフリクト等）
    pub blockers: Vec<String>,
}

impl CheckoutPreview {
    /// 事前提示なしで実行してよいか。未コミット変更が 1 件でもあれば必ず提示する
    pub fn needs_confirmation(&self) -> bool {
        !self.blockers.is_empty() || !self.dirty_files.is_empty()
    }
}

/// 切替対象の解決結果（ローカル / リモート追跡）
fn resolve_checkout_target(repo: &Path, target: &str) -> Result<(String, bool), GitError> {
    if local_branch_exists(repo, target) {
        return Ok((target.to_string(), false));
    }
    // `origin/foo` / `remotes/origin/foo` をクリックしたときは、detached HEAD にせず
    // 同名のローカル追跡ブランチを作る（VS Code / lazygit と同じ挙動）
    let short = target.strip_prefix("remotes/").unwrap_or(target);
    if ref_exists(repo, short) {
        let local = short.split_once('/').map(|(_, rest)| rest).unwrap_or(short);
        if !local.is_empty() && !local_branch_exists(repo, local) && short.contains('/') {
            return Ok((short.to_string(), true));
        }
        return Ok((short.to_string(), false));
    }
    Err(GitError::BranchMissing(target.to_string()))
}

pub fn checkout_preview(repo: &Path, target: &str) -> Result<CheckoutPreview, String> {
    checkout_preview_typed(repo, target).map_err(GitError::into_ja)
}

/// [`checkout_preview`] の型の口（#2365）。下見の `blockers`（応答の値）は日本語のまま
pub fn checkout_preview_typed(repo: &Path, target: &str) -> Result<CheckoutPreview, GitError> {
    validate_branch_name_typed(target)?;
    let (resolved, creates_local_branch) = resolve_checkout_target(repo, target)?;
    let st = status(repo);
    let current = st.branch.clone();
    let dirty_files = dirty_tracked_files(&st);

    // 切替で内容が変わるファイル = HEAD と切替先の差分
    let changed: Vec<String> = parse_name_only(
        &run_git(repo, &["diff", "--name-only", "HEAD", &resolved]).unwrap_or_default(),
    );

    // git が切替を拒否するのは「未コミット変更 かつ 切替で上書きされる」ファイルだけ。
    // それ以外の変更は切替後も残る（= 消えない）ので、両者を分けて提示する
    let blocking_files: Vec<String> = dirty_files
        .iter()
        .filter(|p| changed.contains(p))
        .cloned()
        .collect();
    let carried_files: Vec<String> = dirty_files
        .iter()
        .filter(|p| !changed.contains(p))
        .cloned()
        .collect();

    let mut blockers = Vec::new();
    let conflict = conflict_state(repo);
    if conflict.is_active() {
        blockers.push(format!(
            "{} が進行中です。先に解消するか中止してください",
            conflict.operation.as_str()
        ));
    }
    if !current.is_empty() && current == resolved {
        blockers.push(format!("すでに '{current}' にいます"));
    }

    Ok(CheckoutPreview {
        target: resolved,
        current,
        dirty_files,
        blocking_files,
        carried_files,
        changed_files: changed.len(),
        creates_local_branch,
        blockers,
    })
}

/// ブランチを切り替える（#496）。`preview` の内容を承諾済みである前提で実行する
pub fn checkout(repo: &Path, target: &str) -> Result<String, String> {
    checkout_typed(repo, target).map_err(GitError::into_ja)
}

/// [`checkout`] の型の口（#2365）
pub fn checkout_typed(repo: &Path, target: &str) -> Result<String, GitError> {
    validate_branch_name_typed(target)?;
    let (resolved, creates_local_branch) = resolve_checkout_target(repo, target)?;
    let out = if creates_local_branch {
        // リモート追跡ブランチ → 同名ローカルブランチを作って追跡設定つきで切り替える
        run_git_raw_typed(repo, &["checkout", "--track", &resolved])?
    } else {
        run_git_raw_typed(repo, &["checkout", &resolved])?
    };
    if out.success {
        // git checkout は進捗を stderr に出す。成功時はそちらが本文になる
        Ok(merge_streams(&out.stdout, &out.stderr))
    } else {
        Err(GitError::Failed(out.stderr.trim().to_string()))
    }
}

/// 新規ブランチを作成する（#496）。`start_point` 省略時は現在の HEAD が基点。
/// `checkout` = true でそのまま切り替える
pub fn create_branch(
    repo: &Path,
    name: &str,
    start_point: Option<&str>,
    switch: bool,
) -> Result<String, String> {
    create_branch_typed(repo, name, start_point, switch).map_err(GitError::into_ja)
}

/// [`create_branch`] の型の口（#2365）
pub fn create_branch_typed(
    repo: &Path,
    name: &str,
    start_point: Option<&str>,
    switch: bool,
) -> Result<String, GitError> {
    validate_branch_name_typed(name)?;
    if local_branch_exists(repo, name) {
        return Err(GitError::BranchExists(name.to_string()));
    }
    if let Some(start) = start_point {
        validate_branch_name_typed(start)?;
        if !ref_exists(repo, start) {
            return Err(GitError::StartPointMissing(start.to_string()));
        }
    }
    let mut args: Vec<&str> = if switch {
        vec!["checkout", "-b", name]
    } else {
        vec!["branch", name]
    };
    if let Some(start) = start_point {
        args.push(start);
    }
    let out = run_git_raw_typed(repo, &args)?;
    if out.success {
        Ok(merge_streams(&out.stdout, &out.stderr))
    } else {
        Err(GitError::Failed(out.stderr.trim().to_string()))
    }
}

/// 2 本のストリームを表示用に 1 本へまとめる（空側は落とす）
fn merge_streams(stdout: &str, stderr: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !stdout.trim().is_empty() {
        parts.push(stdout.trim());
    }
    if !stderr.trim().is_empty() {
        parts.push(stderr.trim());
    }
    parts.join("\n")
}

/// マージの種類（#496）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeKind {
    /// すでに取り込み済み（何も起きない）
    UpToDate,
    /// 早送り（コンフリクトは起こり得ない）
    FastForward,
    /// 3-way マージ（コンフリクトが起こり得る）
    ThreeWay,
    /// 共通祖先が無い（`--allow-unrelated-histories` が必要）
    Unrelated,
}

impl MergeKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            MergeKind::UpToDate => "up-to-date",
            MergeKind::FastForward => "fast-forward",
            MergeKind::ThreeWay => "three-way",
            MergeKind::Unrelated => "unrelated",
        }
    }
}

/// マージの事前提示（#496）。**作業ツリーに一切触れずに**結果を予測する
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePreview {
    pub target: String,
    pub current: String,
    pub kind: MergeKind,
    /// 取り込まれるコミット数
    pub incoming_commits: usize,
    /// 変更されるファイル
    pub changed_files: Vec<String>,
    /// コンフリクトすると予測されるファイル（`git merge-tree` による事前計算）
    pub predicted_conflicts: Vec<String>,
    /// 予測が実行できたか（古い git では false = 予測なしで実行することになる）
    pub prediction_available: bool,
    pub dirty_files: Vec<String>,
    pub blockers: Vec<String>,
}

impl MergePreview {
    /// マージは常に事前提示する（Issue #496: 破壊的になり得る操作は必ず何が起きるかを示す）
    pub fn needs_confirmation(&self) -> bool {
        true
    }
}

pub fn merge_preview(repo: &Path, target: &str) -> Result<MergePreview, String> {
    merge_preview_typed(repo, target).map_err(GitError::into_ja)
}

/// [`merge_preview`] の型の口（#2365）。下見の `blockers`（応答の値）は日本語のまま
pub fn merge_preview_typed(repo: &Path, target: &str) -> Result<MergePreview, GitError> {
    validate_branch_name_typed(target)?;
    if !ref_exists(repo, target) {
        return Err(GitError::BranchMissing(target.to_string()));
    }
    let st = status(repo);
    let current = st.branch.clone();
    let dirty_files = dirty_tracked_files(&st);

    let has_base = run_git(repo, &["merge-base", "HEAD", target]).is_ok();
    let kind = if !has_base {
        MergeKind::Unrelated
    } else if run_git(repo, &["merge-base", "--is-ancestor", target, "HEAD"]).is_ok() {
        MergeKind::UpToDate
    } else if run_git(repo, &["merge-base", "--is-ancestor", "HEAD", target]).is_ok() {
        MergeKind::FastForward
    } else {
        MergeKind::ThreeWay
    };

    let incoming_commits = run_git(repo, &["rev-list", "--count", &format!("HEAD..{target}")])
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let changed_files: Vec<String> = parse_name_only(
        &run_git(repo, &["diff", "--name-only", "HEAD", target]).unwrap_or_default(),
    );

    // コンフリクト予測。`git merge-tree --write-tree` は作業ツリー・index を
    // 一切変更せずにマージ結果を計算する（git 2.38+）。使えない git では予測なしと明示する
    let (predicted_conflicts, prediction_available) = if kind == MergeKind::ThreeWay {
        predict_merge_conflicts(repo, target)
    } else {
        (Vec::new(), true)
    };

    let mut blockers = Vec::new();
    let conflict = conflict_state(repo);
    if conflict.is_active() {
        blockers.push(format!(
            "{} が進行中です。先に解消するか中止してください",
            conflict.operation.as_str()
        ));
    }
    if !current.is_empty() && current == target {
        blockers.push("現在のブランチを自分自身へマージすることはできません".into());
    }
    // 未コミット変更がマージ対象と重なると git はマージを拒否する
    let overlapping: Vec<&String> = dirty_files
        .iter()
        .filter(|p| changed_files.contains(p))
        .collect();
    if !overlapping.is_empty() {
        blockers.push(format!(
            "未コミットの変更がマージ対象と重なっています（{} 件）。先にコミットするか退避してください",
            overlapping.len()
        ));
    }
    if kind == MergeKind::Unrelated {
        blockers.push("共通の祖先がありません（無関係な履歴のマージ）".into());
    }

    Ok(MergePreview {
        target: target.to_string(),
        current,
        kind,
        incoming_commits,
        changed_files,
        predicted_conflicts,
        prediction_available,
        dirty_files,
        blockers,
    })
}

/// `git merge-tree --write-tree` でコンフリクトを事前計算する。
/// 戻り値の 2 番目は「予測が実行できたか」（古い git では false）
fn predict_merge_conflicts(repo: &Path, target: &str) -> (Vec<String>, bool) {
    let Ok(out) = run_git_raw(
        repo,
        &["merge-tree", "--write-tree", "--name-only", "HEAD", target],
    ) else {
        return (Vec::new(), false);
    };
    if out.success {
        // 成功 = コンフリクトなし（1 行目はマージ結果のツリー OID）
        return (Vec::new(), true);
    }
    // `--write-tree` 非対応の古い git は使い方エラーで落ちる。この場合は「予測不能」
    if out.stdout.trim().is_empty() {
        return (Vec::new(), false);
    }
    (parse_merge_tree_conflicts(&out.stdout), true)
}

/// `git merge-tree --write-tree --name-only` の出力からコンフリクトファイルを取り出す。
/// 形式: 1 行目 = ツリー OID / 2 ブロック目 = 衝突ファイル名 / 空行 / 以降は説明メッセージ。
/// ファイル名はタブ・改行・`"`・`\` を含むと `core.quotepath=off` でも引用される（#3119。外す）
fn parse_merge_tree_conflicts(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .map(|l| unquote_path(l.trim()))
        .filter(|l| !l.is_empty())
        .collect()
}

/// マージの実行結果（#496）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOutcome {
    /// コンフリクトで停止したか（= エラーではなく「解消待ち」状態）
    pub conflicted: bool,
    pub output: String,
    /// 未解決ファイル（conflicted のときのみ）
    pub conflicts: Vec<String>,
}

/// ブランチを現在のブランチへマージする（#496）。
/// コンフリクトは**エラーではなく結果**として返す（解消カードへ繋ぐため）
pub fn merge(repo: &Path, target: &str, no_ff: bool) -> Result<MergeOutcome, String> {
    merge_typed(repo, target, no_ff).map_err(GitError::into_ja)
}

/// [`merge`] の型の口（#2365）
pub fn merge_typed(repo: &Path, target: &str, no_ff: bool) -> Result<MergeOutcome, GitError> {
    validate_branch_name_typed(target)?;
    if !ref_exists(repo, target) {
        return Err(GitError::BranchMissing(target.to_string()));
    }
    // --no-edit: エディタが無い環境（GUI から起動した tako）でマージコミットを止めない
    let mut args = vec!["merge", "--no-edit"];
    if no_ff {
        args.push("--no-ff");
    }
    args.push(target);
    let out = run_git_raw_typed(repo, &args)?;
    let text = merge_streams(&out.stdout, &out.stderr);
    if out.success {
        return Ok(MergeOutcome {
            conflicted: false,
            output: text,
            conflicts: Vec::new(),
        });
    }
    // 終了コード != 0 のうち、コンフリクト停止だけは正常系として扱う
    let state = conflict_state(repo);
    if state.is_active() && !state.files.is_empty() {
        return Ok(MergeOutcome {
            conflicted: true,
            output: text,
            conflicts: state.files,
        });
    }
    Err(if text.is_empty() {
        GitError::MergeFailed
    } else {
        GitError::Failed(text)
    })
}

/// 進行中の操作を中止する（#496）。merge / rebase / cherry-pick / revert に対応
pub fn abort_operation(repo: &Path) -> Result<(RepoOperation, String), String> {
    abort_operation_typed(repo).map_err(GitError::into_ja)
}

/// [`abort_operation`] の型の口（#2365）
pub fn abort_operation_typed(repo: &Path) -> Result<(RepoOperation, String), GitError> {
    let state = conflict_state(repo);
    let Some(args) = state.operation.abort_args() else {
        return Err(GitError::NothingToAbort);
    };
    let out = run_git_raw_typed(repo, &args)?;
    if out.success {
        Ok((state.operation, merge_streams(&out.stdout, &out.stderr)))
    } else {
        Err(GitError::Failed(out.stderr.trim().to_string()))
    }
}

// ──────────────────────── テスト ────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_log_基本() {
        let raw =
            "abc123full\x01abc123\x01Alice\x012 hours ago\x01fix bug\x01HEAD -> main\x01def456\n\
                   def456full\x01def456\x01Bob\x013 hours ago\x01init\x01\x01\n";
        let commits = parse_log(raw);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].short_hash, "abc123");
        assert_eq!(commits[0].author, "Alice");
        assert_eq!(commits[0].refs, "HEAD -> main");
        assert_eq!(commits[0].parents, vec!["def456"]);
        assert!(commits[1].parents.is_empty());
    }

    #[test]
    fn parse_branches_基本() {
        let raw = "*\trefs/heads/main\t\tabc1234\tlatest commit\n \trefs/heads/feature/x\t\tdef5678\twip\n \trefs/remotes/origin/main\t\tabc1234\tlatest commit\n";
        let branches = parse_branches(raw);
        assert_eq!(branches.len(), 3);
        assert!(branches[0].is_current);
        assert_eq!(branches[0].name, "main");
        assert!(!branches[0].is_remote);
        assert!(!branches[1].is_current);
        assert_eq!(branches[1].name, "feature/x");
        assert!(branches[2].is_remote);
        assert_eq!(branches[2].name, "origin/main");
    }

    /// #544: スラッシュを含むローカルブランチがリモート扱いされていた回帰。
    /// このリポジトリの命名規約が `fix/123-説明` なので、ここが壊れると
    /// ほぼ全ブランチが「リモート」欄に落ちる
    #[test]
    fn スラッシュ入りローカルブランチはリモート扱いしない() {
        let raw = "*\trefs/heads/fix/544-branch-classification\t\tabc1234\tfix\n \trefs/heads/feat/519-capabilities\t\tdef5678\tfeat\n \trefs/heads/docs/470-promo-video-v3\t\t111aaaa\tdocs\n \trefs/remotes/origin/fix/544-branch-classification\t\tabc1234\tfix\n";
        let branches = parse_branches(raw);
        let local: Vec<&str> = branches
            .iter()
            .filter(|b| !b.is_remote)
            .map(|b| b.name.as_str())
            .collect();
        assert_eq!(
            local,
            vec![
                "fix/544-branch-classification",
                "feat/519-capabilities",
                "docs/470-promo-video-v3"
            ]
        );
        let remote: Vec<&str> = branches
            .iter()
            .filter(|b| b.is_remote)
            .map(|b| b.name.as_str())
            .collect();
        assert_eq!(remote, vec!["origin/fix/544-branch-classification"]);
    }

    /// #544: `refs/remotes/origin/HEAD` は symref なのでブランチ一覧に出さない
    /// （`%(refname:short)` が `origin` になり、ローカルブランチのように見えていた）
    #[test]
    fn origin_headのsymrefは一覧に出さない() {
        let raw = " \trefs/remotes/origin/HEAD\trefs/remotes/origin/main\tabc1234\tlatest\n \trefs/remotes/origin/main\t\tabc1234\tlatest\n";
        let branches = parse_branches(raw);
        assert_eq!(branches.len(), 1);
        assert_eq!(branches[0].name, "origin/main");
        assert!(branches.iter().all(|b| b.name != "origin"));
    }

    /// #544: detached HEAD のとき git が出す疑似行を架空ブランチにしない
    #[test]
    fn detached_headの疑似行は一覧に出さない() {
        let raw =
            "*\t(HEAD detached at fce8852)\t\tfce8852\t\n \trefs/heads/main\t\tabc1234\tlatest\n";
        let branches = parse_branches(raw);
        assert_eq!(branches.len(), 1);
        assert_eq!(branches[0].name, "main");
        assert!(!branches[0].is_current, "detached 中は current 無し");
    }

    /// テスト用一時ディレクトリの後始末。**一時ディレクトリ配下であることを検証してから**
    /// 消す（変数名の取り違えで実リポジトリを消す事故を構造的に防ぐ）
    fn remove_temp_dir(dir: &Path) {
        assert!(
            dir.starts_with(std::env::temp_dir()),
            "一時ディレクトリ以外を削除しようとしている: {}",
            dir.display()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #544: 実 git 相手の通し検証。`--format` の指定と parse_branches の契約が
    /// 揃っていないと落ちる（純粋な parse テストだけでは format 側の誤りを検出できない）
    #[test]
    fn list_branchesが実リポジトリで種別を取り違えない() {
        let dir = std::env::temp_dir().join(format!("tako-git-branch-544-{}", std::process::id()));
        remove_temp_dir(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let repo = dir.as_path();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(repo)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .expect("git")
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        let head = String::from_utf8_lossy(&git(&["rev-parse", "HEAD"]).stdout)
            .trim()
            .to_string();
        // ローカル: スラッシュ有り 2 本 + 無し 1 本
        git(&["branch", "fix/544-branch-classification"]);
        git(&["branch", "feat/519-capabilities"]);
        git(&["branch", "work-522"]);
        // リモート追跡: 実ネットワーク無しで ref を直接作る
        git(&["update-ref", "refs/remotes/origin/main", &head]);
        git(&[
            "update-ref",
            "refs/remotes/origin/fix/544-branch-classification",
            &head,
        ]);
        git(&[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ]);

        let branches = list_branches(repo);
        let mut local: Vec<&str> = branches
            .iter()
            .filter(|b| !b.is_remote)
            .map(|b| b.name.as_str())
            .collect();
        local.sort_unstable();
        assert_eq!(
            local,
            vec![
                "feat/519-capabilities",
                "fix/544-branch-classification",
                "main",
                "work-522"
            ],
            "スラッシュ入りローカルブランチがリモート欄へ落ちている"
        );
        let mut remote: Vec<&str> = branches
            .iter()
            .filter(|b| b.is_remote)
            .map(|b| b.name.as_str())
            .collect();
        remote.sort_unstable();
        assert_eq!(
            remote,
            vec!["origin/fix/544-branch-classification", "origin/main"]
        );
        assert!(
            branches.iter().all(|b| b.name != "origin"),
            "origin/HEAD がローカルブランチ origin として現れている"
        );
        assert_eq!(
            branches.iter().filter(|b| b.is_current).count(),
            1,
            "current は main の 1 本"
        );

        // detached HEAD でも架空ブランチを増やさない
        git(&["checkout", "-q", "--detach", &head]);
        let detached = list_branches(repo);
        assert_eq!(
            detached.len(),
            branches.len(),
            "detached HEAD の疑似行が一覧に混ざっている"
        );
        assert!(detached.iter().all(|b| !b.name.starts_with("(HEAD")));
        assert_eq!(detached.iter().filter(|b| b.is_current).count(), 0);

        remove_temp_dir(&dir);
    }

    /// subject にタブが含まれても後続フィールドへ食い込まない（splitn の境界）
    #[test]
    fn subjectのタブは分割境界を壊さない() {
        let raw = " \trefs/heads/main\t\tabc1234\tfix:\ttab\tin subject\n";
        let branches = parse_branches(raw);
        assert_eq!(branches.len(), 1);
        assert_eq!(branches[0].subject, "fix:\ttab\tin subject");
        assert_eq!(branches[0].commit_hash, "abc1234");
    }

    #[test]
    fn parse_status_基本() {
        let raw = "# branch.head main\n# branch.upstream origin/main\n1 .M N... 100644 100644 100644 abc def src/main.rs\n? new_file.txt\n";
        let status = parse_status(raw);
        assert_eq!(status.branch, "main");
        assert_eq!(status.upstream, "origin/main");
        assert_eq!(status.entries.len(), 2);
        assert_eq!(status.entries[0].index, '.');
        assert_eq!(status.entries[0].worktree, 'M');
        assert_eq!(status.entries[1].index, '?');
    }

    /// #494: マージ未解決（porcelain v2 の `u` レコード）を拾えること。
    /// 拾えていなかったため、コンフリクト中は git パネルが「変更はありません」になっていた
    #[test]
    fn parse_statusはマージ未解決を拾う() {
        let raw = "# branch.head main\n\
                   u UU N... 100644 100644 100644 100644 aaa bbb ccc f.txt\n\
                   1 .M N... 100644 100644 100644 abc def other.rs\n";
        let status = parse_status(raw);
        assert_eq!(status.entries.len(), 2);
        let conflict = &status.entries[0];
        assert_eq!(conflict.path, "f.txt");
        assert!(conflict.is_conflicted());
        // 解決前なのでステージ済みには出さず、未ステージ側にだけ出す
        assert!(!conflict.is_staged());
        assert!(conflict.is_unstaged());
        assert_eq!(conflict.unstaged_badge(), CONFLICT_BADGE);
        // 通常の変更は従来どおり
        assert!(!status.entries[1].is_conflicted());
        assert!(status.entries[1].is_unstaged());
    }

    /// #1009: `--ignored` を付けたときだけ出る `!` レコード。
    /// 変更ではないので staged / unstaged のどちらにも数えない
    #[test]
    fn parse_statusは無視エントリを変更に数えない() {
        let raw = "# branch.head main\n\
                   ! target/\n\
                   ! .envrc\n\
                   1 .M N... 100644 100644 100644 abc def src/main.rs\n";
        let status = parse_status(raw);
        assert_eq!(status.entries.len(), 3);
        let dir = &status.entries[0];
        assert_eq!(dir.path, "target/");
        assert!(dir.is_ignored());
        assert!(!dir.is_staged());
        assert!(!dir.is_unstaged());
        assert!(!dir.is_conflicted());
        assert!(status.entries[1].is_ignored());
        // 通常の変更は従来どおり
        assert!(!status.entries[2].is_ignored());
        assert!(status.entries[2].is_unstaged());
    }

    /// `status()`（`--ignored` なし）の出力には `!` が現れない = 既存の呼び出し側は無傷
    #[test]
    fn 無視エントリはignoredを渡さなければ現れない() {
        let raw = "# branch.head main\n\
                   1 .M N... 100644 100644 100644 abc def src/main.rs\n\
                   ? new.rs\n";
        let status = parse_status(raw);
        assert!(status.entries.iter().all(|e| !e.is_ignored()));
    }

    /// #494: 1 行入力欄向けの正規化。改行・タブ・制御文字は空白へ潰す
    #[test]
    fn コミットメッセージの正規化() {
        assert_eq!(sanitize_commit_message("fix: bug"), "fix: bug");
        // 改行・タブ・その他の制御文字はすべて半角空白へ
        assert_eq!(
            sanitize_commit_message("一行目\n二行目\tタブ\u{7}ベル"),
            "一行目 二行目 タブ ベル"
        );
        // 絵文字・サロゲートペア相当の文字はそのまま通す
        let emoji = "修正 \u{1F600}\u{1F1EF}\u{1F1F5}";
        assert_eq!(sanitize_commit_message(emoji), emoji);
        // 前後の空白は入力途中を壊さないため保持する（コミット時に git 側が扱う）
        assert_eq!(sanitize_commit_message("  a  "), "  a  ");
    }

    /// #494: 上限超過は**文字境界**で切る（バイト境界で切ると String が壊れる）
    #[test]
    fn コミットメッセージの上限は文字境界で切る() {
        // 3 バイト文字を上限ちょうどより 1 文字分多く並べる
        let long = "あ".repeat(COMMIT_MESSAGE_MAX / 3 + 10);
        let out = sanitize_commit_message(&long);
        assert!(out.len() <= COMMIT_MESSAGE_MAX);
        // 文字境界で切れている = そのまま chars で走査できて全部「あ」
        assert!(out.chars().all(|c| c == 'あ'));
        assert_eq!(out.len() % 3, 0);
        // 4 バイト文字（絵文字）でも境界を割らない
        let emoji = "\u{1F600}".repeat(COMMIT_MESSAGE_MAX / 4 + 10);
        let out = sanitize_commit_message(&emoji);
        assert!(out.len() <= COMMIT_MESSAGE_MAX);
        assert!(out.chars().all(|c| c == '\u{1F600}'));
    }

    /// #494: コミット可否の判定は UI・CLI で共通
    #[test]
    fn コミット可否の判定() {
        assert_eq!(commit_block("", true), Some(CommitBlock::EmptyMessage));
        // 空白のみ（全角空白・タブを含む）も「空」扱い
        assert_eq!(
            commit_block("   \u{3000}\t ", true),
            Some(CommitBlock::EmptyMessage)
        );
        assert_eq!(commit_block("fix", false), Some(CommitBlock::NoChanges));
        assert_eq!(commit_block("fix", true), None);
        // メッセージが空なら変更の有無に関わらず「空」を優先して案内する
        assert_eq!(commit_block("", false), Some(CommitBlock::EmptyMessage));
    }

    /// #487: ステージ済み / 未ステージの分類（porcelain v2 の XY 2 文字を分離する）
    #[test]
    fn ステージ状態の分類() {
        // "M." = index だけ変更（= ステージ済み）
        let staged_only = GitStatusEntry {
            path: "a.rs".into(),
            index: 'M',
            worktree: '.',
        };
        assert!(staged_only.is_staged());
        assert!(!staged_only.is_unstaged());
        assert_eq!(staged_only.staged_badge(), 'M');

        // ".M" = worktree だけ変更（= 未ステージ）
        let unstaged_only = GitStatusEntry {
            path: "b.rs".into(),
            index: '.',
            worktree: 'M',
        };
        assert!(!unstaged_only.is_staged());
        assert!(unstaged_only.is_unstaged());
        assert_eq!(unstaged_only.unstaged_badge(), 'M');

        // "MM" = 両方に出る（VSCode 同様、ステージ済みと未ステージの両セクションに並ぶ）
        let both = GitStatusEntry {
            path: "c.rs".into(),
            index: 'M',
            worktree: 'M',
        };
        assert!(both.is_staged());
        assert!(both.is_unstaged());

        // untracked は未ステージ側のみ・バッジは U
        let untracked = GitStatusEntry {
            path: "d.rs".into(),
            index: '?',
            worktree: '?',
        };
        assert!(!untracked.is_staged());
        assert!(untracked.is_unstaged());
        assert!(untracked.is_untracked());
        assert_eq!(untracked.unstaged_badge(), 'U');

        // 追加をステージ済み ("A.")
        let added = GitStatusEntry {
            path: "e.rs".into(),
            index: 'A',
            worktree: '.',
        };
        assert!(added.is_staged());
        assert_eq!(added.staged_badge(), 'A');
    }

    /// #487: 実際の porcelain v2 出力からの分類（混在状態）
    #[test]
    fn parse_status_からのステージ分類() {
        let raw = concat!(
            "# branch.head main\n",
            "1 M. N... 100644 100644 100644 aaa bbb staged.rs\n",
            "1 .M N... 100644 100644 100644 ccc ddd unstaged.rs\n",
            "1 MM N... 100644 100644 100644 eee fff both.rs\n",
            "? new.rs\n"
        );
        let status = parse_status(raw);
        let staged: Vec<&str> = status
            .entries
            .iter()
            .filter(|e| e.is_staged())
            .map(|e| e.path.as_str())
            .collect();
        let unstaged: Vec<&str> = status
            .entries
            .iter()
            .filter(|e| e.is_unstaged())
            .map(|e| e.path.as_str())
            .collect();
        assert_eq!(staged, vec!["staged.rs", "both.rs"]);
        assert_eq!(unstaged, vec!["unstaged.rs", "both.rs", "new.rs"]);
    }

    /// #487: 初期コミットのフォールバックが diff-tree になっていること（作業ツリー混入の回帰防止）
    #[test]
    fn 初期コミットのdiffはコミット内容そのもの() {
        let dir = std::env::temp_dir().join(format!("tako-git-root-diff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let repo = dir.as_path();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(repo)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .expect("git")
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        let hash = String::from_utf8_lossy(&git(&["rev-parse", "HEAD"]).stdout)
            .trim()
            .to_string();
        // 作業ツリーを汚す: 誤実装（git diff --root）だとこの変更が混ざる
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();

        let files = diff(repo, &DiffTarget::Commit(hash));
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "a.txt");
        let lines: Vec<&str> = files[0].hunks[0]
            .lines
            .iter()
            .filter(|l| l.kind == DiffLineKind::Add)
            .map(|l| l.content.as_str())
            .collect();
        // 初期コミットの中身 = "one" の追加のみ。"two" が出たら作業ツリーが混入している
        assert_eq!(lines, vec!["one"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_diff_基本() {
        let raw = "diff --git a/src/main.rs b/src/main.rs\nindex abc..def 100644\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1,3 +1,4 @@\n fn main() {\n-    old();\n+    new();\n+    extra();\n }\n";
        let files = parse_diff(raw);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "src/main.rs");
        assert_eq!(files[0].hunks.len(), 1);
        assert_eq!(files[0].hunks[0].lines.len(), 5);
        assert_eq!(files[0].hunks[0].lines[1].kind, DiffLineKind::Remove);
        assert_eq!(files[0].hunks[0].lines[2].kind, DiffLineKind::Add);
    }

    #[test]
    fn parse_diff_複数ファイル() {
        let raw = "diff --git a/a.rs b/a.rs\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/b.rs b/b.rs\n@@ -1 +1 @@\n-x\n+y\n";
        let files = parse_diff(raw);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "a.rs");
        assert_eq!(files[1].path, "b.rs");
    }

    // ──────────────────────── グラフレイアウトテスト ────────────────────────

    fn test_commit(hash: &str, parents: &[&str], refs: &str) -> GitCommit {
        GitCommit {
            hash: hash.to_string(),
            short_hash: hash[..1].to_string(),
            author: String::new(),
            date_relative: String::new(),
            subject: String::new(),
            refs: refs.to_string(),
            parents: parents.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn graph_layout_線形() {
        let commits = vec![
            test_commit("A", &["B"], "HEAD -> main"),
            test_commit("B", &["C"], ""),
            test_commit("C", &[], ""),
        ];
        let layout = compute_graph_layout(&commits);
        assert_eq!(layout.rows.len(), 3);
        assert_eq!(layout.rows[0].lane, 0);
        assert_eq!(layout.rows[1].lane, 0);
        assert_eq!(layout.rows[2].lane, 0);
        assert_eq!(layout.max_lanes, 1);
        assert!(layout.ref_colors.contains_key("HEAD -> main"));
    }

    #[test]
    fn graph_layout_ブランチとマージ() {
        // A は B と C をマージ。B→D, C→D
        let commits = vec![
            test_commit("A", &["B", "C"], ""),
            test_commit("B", &["D"], ""),
            test_commit("C", &["D"], ""),
            test_commit("D", &[], ""),
        ];
        let layout = compute_graph_layout(&commits);
        assert_eq!(layout.rows[0].lane, 0); // A at lane 0
        assert_eq!(layout.rows[1].lane, 0); // B inherits lane 0
        assert_eq!(layout.rows[2].lane, 1); // C at lane 1
        assert_eq!(layout.rows[3].lane, 0); // D at lane 0
        assert!(layout.max_lanes >= 2);
    }

    #[test]
    fn graph_layout_並行ブランチ() {
        // A→C, B→C（独立した 2 ブランチがマージ）
        let commits = vec![
            test_commit("A", &["C"], ""),
            test_commit("B", &["C"], ""),
            test_commit("C", &[], ""),
        ];
        let layout = compute_graph_layout(&commits);
        assert_eq!(layout.rows[0].lane, 0); // A
        assert_eq!(layout.rows[1].lane, 1); // B（C は既にレーン 0）
        assert_eq!(layout.rows[2].lane, 0); // C
    }

    #[test]
    fn graph_layout_ルートコミット() {
        let commits = vec![test_commit("A", &[], "")];
        let layout = compute_graph_layout(&commits);
        assert_eq!(layout.rows.len(), 1);
        assert_eq!(layout.rows[0].lane, 0);
        // ルートコミット（上に線なし・親なし）→ 描画指示なし
        assert!(layout.rows[0].lines.is_empty());
    }

    #[test]
    fn log_file_commitsは自リポの実ファイルで履歴を取れる() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        if repo_root(repo).is_none() {
            return;
        }
        let commits = log_file_commits(repo, "Cargo.toml", 5);
        assert!(!commits.is_empty(), "Cargo.toml に履歴がある");
        assert!(commits.len() <= 5);
        assert!(!commits[0].hash.is_empty());
    }

    #[test]
    fn ファイルパス経由のrepo_rootでlog_file_commitsが動く() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("Cargo.toml");
        let repo = match repo_root(&file) {
            Some(r) => r,
            None => return,
        };
        let rel = file
            .strip_prefix(&repo)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let commits = log_file_commits(&repo, &rel, 5);
        assert!(!commits.is_empty(), "ファイルパス経由でも履歴が取れる");
    }

    #[test]
    fn diff_file_commitは特定コミットのファイル差分を取れる() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        if repo_root(repo).is_none() {
            return;
        }
        let commits = log_file_commits(repo, "Cargo.toml", 2);
        if commits.len() < 2 {
            return; // コミット不足ならスキップ
        }
        let hunks = diff_file_commit(repo, &commits[0].hash, "Cargo.toml");
        // 最新コミットが Cargo.toml を変更していなければ空
        // 変更していれば hunk が取れる。どちらもパニックしない
        let _ = hunks;
    }

    #[test]
    fn repo_rootはファイルパスでも親ディレクトリから解決できる() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(file.is_file());
        let root = repo_root(&file);
        assert!(root.is_some(), "ファイルパスでも repo_root が取れる");
    }

    #[test]
    fn repo_rootはディレクトリパスでも従来どおり解決できる() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(dir.is_dir());
        let root = repo_root(dir);
        assert!(root.is_some(), "ディレクトリパスで repo_root が取れる");
    }

    #[test]
    fn repo_rootはリポ外のファイルで空を返す() {
        let file = std::path::Path::new("/tmp/.tako_test_nonexistent_file");
        let root = repo_root(file);
        assert!(root.is_none());
    }

    #[test]
    fn shortstatのパース() {
        assert_eq!(
            parse_shortstat(" 2 files changed, 126 insertions(+), 41 deletions(-)\n"),
            (126, 41)
        );
        // 単数形・片側のみ・空出力
        assert_eq!(parse_shortstat(" 1 file changed, 1 insertion(+)\n"), (1, 0));
        assert_eq!(parse_shortstat(" 1 file changed, 3 deletions(-)\n"), (0, 3));
        assert_eq!(parse_shortstat(""), (0, 0));
    }

    #[test]
    fn show_commitは通常コミットの詳細を取れる() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        if repo_root(repo).is_none() {
            return;
        }
        let commits = log_commits(repo, 3);
        if commits.is_empty() {
            return;
        }
        let detail = show_commit(repo, &commits[0].hash).expect("show_commit に成功する");
        assert_eq!(detail.hash, commits[0].hash);
        assert!(!detail.author_name.is_empty());
        assert!(!detail.author_email.is_empty());
        assert!(!detail.author_date.is_empty());
        assert!(!detail.subject.is_empty());
    }

    // ──────────────── ブランチ操作 / マージ（#496）────────────────

    /// 使い捨てリポジトリを作るヘルパ（#496）。**実リポジトリは絶対に触らない**
    struct TempRepo {
        dir: std::path::PathBuf,
        /// 固定の時計（#2164）。`Some` なら `git()` を呼ぶたびに 1 分ずつ進めた過去の時刻を
        /// author / committer の日時として渡す（`None` = git が「いま」を使う）
        clock: Option<std::cell::Cell<i64>>,
    }

    /// 固定の時計（#2164）の author の起点（2001-09-09T01:46:40Z）
    const FIXED_AUTHOR_EPOCH: i64 = 1_000_000_000;

    /// 固定の時計（#2164）の committer の起点（2011-03-13T07:06:40Z）。author と相対表記が別になる
    /// （2026-10 の実測: author「25 years ago」/ committer「16 years ago」）ので、片方だけ
    /// `%ar` と `%cr` を取り違えた回帰も比較で落ちる
    const FIXED_COMMITTER_EPOCH: i64 = 1_300_000_000;

    impl TempRepo {
        fn new(tag: &str) -> Self {
            // 同一プロセス内の複数テストが衝突しないよう、タグ + pid + カウンタで一意化する
            use std::sync::atomic::{AtomicUsize, Ordering};
            static SEQ: AtomicUsize = AtomicUsize::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("tako-git-496-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("mkdir");
            let repo = TempRepo { dir, clock: None };
            repo.git(&["init", "-q", "-b", "main"]);
            // **リポジトリの config へ書く**（#1278）。下の `git()` は env で identity を
            // 渡すが、**製品の関数（`merge` / `checkout` 等）が起こす git には届かない**。
            // グローバル identity の無い機では `git merge` が
            // 「Committer identity unknown」で落ちる（CI の Windows ランナーは
            // ホスト名が `…(none)` になり auto-detect も失敗する = 実測）
            repo.git(&["config", "user.name", "t"]);
            repo.git(&["config", "user.email", "t@example.com"]);
            // 改行変換も**リポジトリの config で切る**（#1278）。Git for Windows は
            // `core.autocrlf=true` を system config に置くので、製品の関数が起こす git が
            // 作業ツリーへ書くとき LF が CRLF へ化ける（実測: マージ後の本文が
            // `"a\r\nMAIN\r\nc\r\n"`）。テストは本文をバイト単位で比べるので揺らさない
            repo.git(&["config", "core.autocrlf", "false"]);
            repo.git(&["config", "core.eol", "lf"]);
            repo
        }

        /// コミットの日時を過去の固定時刻にする版（#2164）。`git log` の相対表記（`%cr`）が
        /// 「N years ago」になり、2 回の呼び出しが秒の境目をまたいでも変わらない
        fn with_fixed_clock(tag: &str) -> Self {
            let mut repo = Self::new(tag);
            repo.clock = Some(std::cell::Cell::new(0));
            repo
        }

        fn path(&self) -> &Path {
            &self.dir
        }

        fn git(&self, args: &[&str]) -> String {
            let mut cmd = std::process::Command::new("git");
            cmd.args(args)
                .current_dir(&self.dir)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null");
            if let Some(clock) = &self.clock {
                // 1 分ずつ進める（コミットの新旧の順を日時でも保つ）
                let minutes = clock.get();
                clock.set(minutes + 1);
                cmd.env(
                    "GIT_AUTHOR_DATE",
                    format!("@{} +0000", FIXED_AUTHOR_EPOCH + minutes * 60),
                )
                .env(
                    "GIT_COMMITTER_DATE",
                    format!("@{} +0000", FIXED_COMMITTER_EPOCH + minutes * 60),
                );
            }
            let out = cmd.output().expect("git");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }

        fn write(&self, name: &str, content: &str) {
            std::fs::write(self.dir.join(name), content).expect("write");
        }

        fn commit(&self, name: &str, content: &str, message: &str) {
            self.write(name, content);
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
        }

        fn current_branch(&self) -> String {
            self.git(&["branch", "--show-current"])
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// 3-way マージでコンフリクトする状態を作る（main と feat が同じ行を書き換える）
    fn setup_conflicting(repo: &TempRepo) {
        repo.commit("f.txt", "a\nb\nc\n", "init");
        repo.git(&["checkout", "-qb", "feat"]);
        repo.commit("f.txt", "a\nFEAT\nc\n", "feat change");
        repo.git(&["checkout", "-q", "main"]);
        repo.commit("f.txt", "a\nMAIN\nc\n", "main change");
    }

    // ──────────────── プレビューの変更履歴（#2014）────────────────

    /// 注入（#2164）: `file_history` と従来の 2 段の `git log` のあいだを空けるミリ秒
    /// （2 回が秒の境目をまたぐ順序の再現。CI の Windows で踏んだ形）
    const INJECT_GAP_2164_ENV: &str = "TAKO_2164_INJECT_GAP_MS";

    /// A/B（#2164）: 修正前のコミットの作り方（日時 = git が見た「いま」）へ戻す
    const LEGACY_2164_ENV: &str = "TAKO_2164_LEGACY";

    /// 上限つきの 1 実装が、従来の 2 段（`repo_root` → `log_file_commits`）と同じ履歴を返す（A/B）。
    /// リネームを越えて辿る（`--follow`）ことも同じ。
    ///
    /// コミットの日時は過去の固定時刻（#2164）。比べる `GitCommit` は git が「いま」から数える
    /// 相対表記（`date_relative`）を含むので、作った直後のコミットでは 2 回の `git log` が秒の
    /// 境目をまたぐと「0 seconds ago」と「1 second ago」で食い違う。比較から外さないのは、
    /// 2 段が相対表記を同じに作ることも「従来と同じ履歴」の一部だから。
    /// `TAKO_2164_INJECT_GAP_MS=1000` で 2 回のあいだを空けても通る（`TAKO_2164_LEGACY=1` は落ちる）
    #[test]
    fn file_historyは従来の2段と同じ履歴を返す() {
        let repo = if std::env::var(LEGACY_2164_ENV).is_ok_and(|v| v == "1") {
            TempRepo::new("2014")
        } else {
            TempRepo::with_fixed_clock("2014")
        };
        repo.commit("a.txt", "1\n", "one");
        repo.commit("a.txt", "1\n2\n", "two");
        repo.git(&["mv", "a.txt", "b.txt"]);
        repo.git(&["commit", "-q", "-m", "rename"]);
        repo.commit("b.txt", "1\n2\n3\n", "three");
        // macOS の一時 dir は symlink（/var → /private/var）。git が返す実パスから組む
        let root = repo_root(repo.path()).expect("リポジトリ");
        if repo.clock.is_some() {
            // 時計が効いていなければ相対表記が秒で動き、下の比較が間欠的に落ちる形へ戻る
            let ct: i64 = repo
                .git(&["log", "-1", "--format=%ct"])
                .parse()
                .expect("コミット時刻");
            assert!(
                ct < FIXED_COMMITTER_EPOCH + 3600,
                "固定の時計が効いていない: {ct}"
            );
        }
        let file = root.join("b.txt");
        let history = file_history(&file, 50, DEFAULT_CHANGELOG_TIMEOUT).expect("上限内に終わる");
        assert_eq!(history.repo_root.as_deref(), Some(root.as_path()));
        assert_eq!(history.rel_path.as_deref(), Some("b.txt"));
        if let Some(ms) = std::env::var(INJECT_GAP_2164_ENV)
            .ok()
            .and_then(|v| v.parse().ok())
        {
            std::thread::sleep(Duration::from_millis(ms));
        }
        assert_eq!(history.commits, log_file_commits(&root, "b.txt", 50));
        let subjects: Vec<&str> = history.commits.iter().map(|c| c.subject.as_str()).collect();
        assert_eq!(subjects, ["three", "rename", "two", "one"]);
        // 件数の上限も従来どおり
        let two = file_history(&file, 2, DEFAULT_CHANGELOG_TIMEOUT).expect("上限内");
        assert_eq!(two.commits.len(), 2);
    }

    /// git 管理外は空の履歴（従来の「git 管理外」の表示を変えない。上限の失敗にはしない）
    #[test]
    fn file_historyはリポジトリの外なら空の履歴() {
        let dir = std::env::temp_dir().join(format!("tako-git-2014-norepo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("f.txt"), "x\n").expect("write");
        let history = file_history(&dir.join("f.txt"), 50, DEFAULT_CHANGELOG_TIMEOUT);
        let missing = file_history(&dir.join("nope/f.txt"), 50, DEFAULT_CHANGELOG_TIMEOUT);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(history, Ok(FileHistory::default()));
        assert_eq!(
            missing,
            Ok(FileHistory::default()),
            "無いパスでも失敗にしない"
        );
    }

    /// 返らない git は上限で打ち切る。`.git/HEAD` を FIFO にすると `git rev-parse` は書き手を
    /// 待って返らない（偽の git を置かずに再現する）
    #[cfg(unix)]
    #[test]
    fn file_historyは返らないgitを上限で打ち切る() {
        let dir = std::env::temp_dir().join(format!("tako-git-2014-fifo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git/objects")).expect("mkdir");
        std::fs::create_dir_all(dir.join(".git/refs")).expect("mkdir");
        let head = std::ffi::CString::new(dir.join(".git/HEAD").as_os_str().as_encoded_bytes())
            .expect("NUL を含まない");
        // SAFETY: NUL 終端のパスを渡すだけ
        assert_eq!(unsafe { libc::mkfifo(head.as_ptr(), 0o644) }, 0);
        std::fs::write(dir.join("f.txt"), "x\n").expect("write");
        let start = Instant::now();
        let got = file_history(&dir.join("f.txt"), 50, Duration::from_millis(500));
        let waited = start.elapsed();
        let _ = std::fs::remove_dir_all(&dir);
        let err = got.expect_err("上限で打ち切る");
        assert_eq!(err.step, "rev-parse --show-toplevel");
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        let msg = err.to_string();
        assert!(msg.contains("git rev-parse --show-toplevel"), "{msg}");
        assert!(msg.contains(CHANGELOG_TIMEOUT_ENV), "{msg}");
        assert!(
            !msg.contains("tako-git-2014"),
            "パスを載せない（#927）: {msg}"
        );
    }

    // ──────────────── 変更履歴の行の diff の展開（#2150）────────────────

    /// 上限つきの版が、修正前の展開が呼んでいた上限なしの `diff_file_commit` と同じ hunk を返す
    /// （A/B）。初期コミット（`diff-tree` へ落ちる）・通常の変更・リネーム・バイナリ・巨大な差分・
    /// 履歴に無いハッシュ（両段とも失敗 = 空）
    #[test]
    fn commit_file_diffは上限なしの版と同じhunkを返す() {
        let repo = TempRepo::new("2150");
        repo.commit("a.txt", "1\n2\n3\n", "one");
        repo.commit("a.txt", "1\nTWO\n3\n4\n", "two");
        repo.git(&["mv", "a.txt", "b.txt"]);
        repo.git(&["commit", "-q", "-m", "rename"]);
        std::fs::write(repo.path().join("bin.dat"), [0u8, 1, 2, 0, 255, 0]).expect("write");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "binary"]);
        std::fs::write(repo.path().join("bin.dat"), [0u8, 9, 9, 0, 255, 0, 7]).expect("write");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "binary2"]);
        let big: String = (0..20_000).map(|i| format!("line {i}\n")).collect();
        repo.commit("big.txt", &big, "big");
        let big2: String = (0..20_000).map(|i| format!("LINE {i}\n")).collect();
        repo.commit("big.txt", &big2, "big2");
        let root = repo_root(repo.path()).expect("リポジトリ");
        let mut checked = 0;
        // b.txt の古い 2 件は改名前（a.txt）のコミットなので b.txt の差分は空（新旧とも）
        for (file, root_commit_has_hunks) in [
            ("a.txt", true),
            ("b.txt", false),
            ("bin.dat", false),
            ("big.txt", true),
        ] {
            let commits = log_file_commits(&root, file, 50);
            assert!(!commits.is_empty(), "{file} の履歴");
            for c in &commits {
                let new = commit_file_diff(&root, &c.hash, file, DEFAULT_CHANGELOG_TIMEOUT)
                    .expect("上限内に終わる");
                let old = diff_file_commit(&root, &c.hash, file);
                assert_eq!(new, old, "{file} @ {}", c.subject);
                checked += 1;
            }
            if root_commit_has_hunks {
                // a.txt の最古は親の無い初期コミット（`git diff` が失敗して `diff-tree --root` へ落ちる）
                let first = commits.last().expect("最古");
                let hunks = commit_file_diff(&root, &first.hash, file, DEFAULT_CHANGELOG_TIMEOUT)
                    .expect("上限内");
                assert!(!hunks.is_empty(), "{file} の最古のコミットの差分");
            }
        }
        assert!(checked >= 8, "{checked}");
        // 巨大な差分は 2 万行の削除 + 2 万行の追加がそのまま届く
        let big_head = &log_file_commits(&root, "big.txt", 1)[0];
        let hunks = commit_file_diff(&root, &big_head.hash, "big.txt", DEFAULT_CHANGELOG_TIMEOUT)
            .expect("上限内");
        let lines: usize = hunks.iter().map(|h| h.lines.len()).sum();
        assert_eq!(lines, 40_000);
        // 履歴に無いハッシュは両段とも失敗 = 空（失敗にしない。従来どおり）
        let missing = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            commit_file_diff(&root, missing, "a.txt", DEFAULT_CHANGELOG_TIMEOUT),
            Ok(Vec::new())
        );
        assert!(diff_file_commit(&root, missing, "a.txt").is_empty());
    }

    /// 返らない git は上限で打ち切る。`.git/HEAD` を FIFO にすると `git diff` も書き手を待って
    /// 返らない（偽の git を置かずに再現する。#2014 と同じ材料）
    #[cfg(unix)]
    #[test]
    fn commit_file_diffは返らないgitを上限で打ち切る() {
        let dir = std::env::temp_dir().join(format!("tako-git-2150-fifo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git/objects")).expect("mkdir");
        std::fs::create_dir_all(dir.join(".git/refs")).expect("mkdir");
        let head = std::ffi::CString::new(dir.join(".git/HEAD").as_os_str().as_encoded_bytes())
            .expect("NUL を含まない");
        // SAFETY: NUL 終端のパスを渡すだけ
        assert_eq!(unsafe { libc::mkfifo(head.as_ptr(), 0o644) }, 0);
        let start = Instant::now();
        let got = commit_file_diff(&dir, "abc1234", "f.txt", Duration::from_millis(500));
        let waited = start.elapsed();
        let _ = std::fs::remove_dir_all(&dir);
        let err = got.expect_err("上限で打ち切る");
        assert_eq!(err.step, "diff");
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        let msg = err.to_string();
        assert!(msg.contains("`git diff`"), "{msg}");
        assert!(msg.contains(CHANGELOG_TIMEOUT_ENV), "{msg}");
        assert!(
            !msg.contains("tako-git-2150"),
            "パスを載せない（#927）: {msg}"
        );
    }

    #[test]
    fn ブランチ名の検証() {
        assert!(validate_branch_name("feature/x-1").is_ok());
        assert!(validate_branch_name("").is_err());
        // 引数注入の遮断（git checkout は -- でオプション終端を作れない）
        assert!(validate_branch_name("-d").is_err());
        assert!(validate_branch_name("--force").is_err());
        assert!(validate_branch_name("a b").is_err());
        assert!(validate_branch_name("a..b").is_err());
        assert!(validate_branch_name("a~1").is_err());
        assert!(validate_branch_name("a^").is_err());
        assert!(validate_branch_name("a:b").is_err());
        assert!(validate_branch_name("HEAD@{1}").is_err());
        assert!(validate_branch_name("/x").is_err());
        assert!(validate_branch_name("x/").is_err());
        assert!(validate_branch_name("a//b").is_err());
        assert!(validate_branch_name("x.lock").is_err());
        assert!(validate_branch_name("x.").is_err());
        assert!(validate_branch_name(".hidden").is_err());
        assert!(validate_branch_name("a/.hidden").is_err());
    }

    #[test]
    fn ブランチ作成と切替() {
        let repo = TempRepo::new("create");
        repo.commit("a.txt", "one\n", "init");

        // HEAD 基点で作成 + 切替
        let out = create_branch(repo.path(), "topic", None, true).expect("作成できる");
        assert!(!out.is_empty());
        assert_eq!(repo.current_branch(), "topic");

        // 既存名は拒否（git のエラーに落ちる前に日本語で返す）
        let err = create_branch(repo.path(), "topic", None, false).unwrap_err();
        assert!(err.contains("すでに存在"), "{err}");

        // 任意の基点から作成（切替なし）
        repo.commit("b.txt", "two\n", "second");
        create_branch(repo.path(), "from-main", Some("main"), false).expect("基点指定で作成できる");
        assert_eq!(
            repo.current_branch(),
            "topic",
            "switch=false では切り替わらない"
        );
        // 基点が main なので b.txt を含まない
        let files = repo.git(&["ls-tree", "-r", "--name-only", "from-main"]);
        assert!(!files.contains("b.txt"), "{files}");

        // 存在しない基点
        let err = create_branch(repo.path(), "bad", Some("nope"), false).unwrap_err();
        assert!(err.contains("見つかりません"), "{err}");

        // 切替
        checkout(repo.path(), "main").expect("切替できる");
        assert_eq!(repo.current_branch(), "main");

        // 存在しないブランチ
        let err = checkout(repo.path(), "ghost").unwrap_err();
        assert!(err.contains("見つかりません"), "{err}");
    }

    #[test]
    fn 切替の事前提示はクリーンなら確認不要() {
        let repo = TempRepo::new("preview-clean");
        repo.commit("a.txt", "one\n", "init");
        repo.git(&["branch", "topic"]);

        let p = checkout_preview(repo.path(), "topic").expect("preview");
        assert_eq!(p.target, "topic");
        assert_eq!(p.current, "main");
        assert!(p.dirty_files.is_empty());
        assert!(p.blockers.is_empty());
        assert!(!p.needs_confirmation(), "クリーンなら確認不要");
    }

    #[test]
    fn 切替の事前提示は未コミット変更を持ち越しと衝突に分ける() {
        let repo = TempRepo::new("preview-dirty");
        repo.commit("shared.txt", "base\n", "init");
        repo.commit("kept.txt", "keep\n", "second");
        repo.git(&["checkout", "-qb", "topic"]);
        // topic 側だけ shared.txt を変更 = 切替で入れ替わるファイル
        repo.commit("shared.txt", "topic\n", "topic change");
        repo.git(&["checkout", "-q", "main"]);

        // 未コミット変更を 2 つ作る: 片方は切替対象と重なる
        repo.write("shared.txt", "local edit\n");
        repo.write("kept.txt", "local keep\n");

        let p = checkout_preview(repo.path(), "topic").expect("preview");
        assert!(
            p.needs_confirmation(),
            "未コミット変更があるなら必ず提示する"
        );
        assert_eq!(p.dirty_files.len(), 2);
        assert_eq!(p.blocking_files, vec!["shared.txt".to_string()]);
        assert_eq!(p.carried_files, vec!["kept.txt".to_string()]);
        assert!(p.changed_files >= 1);

        // 提示どおり git は切替を拒否する（= 黙って壊さない）
        let err = checkout(repo.path(), "topic").unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(repo.current_branch(), "main", "切替は起きていない");
    }

    #[test]
    fn マージの事前提示は種別とコンフリクトを予測する() {
        let repo = TempRepo::new("merge-preview");
        setup_conflicting(&repo);

        let p = merge_preview(repo.path(), "feat").expect("preview");
        assert_eq!(p.kind, MergeKind::ThreeWay);
        assert_eq!(p.current, "main");
        assert_eq!(p.incoming_commits, 1);
        assert!(p.changed_files.contains(&"f.txt".to_string()));
        assert!(p.prediction_available, "git 2.38+ なら予測できる");
        assert_eq!(p.predicted_conflicts, vec!["f.txt".to_string()]);
        assert!(p.blockers.is_empty());
        assert!(p.needs_confirmation(), "マージは常に事前提示する");

        // 予測しただけでは作業ツリーもリポ状態も変わっていない
        assert!(!conflict_state(repo.path()).is_active());
        assert_eq!(
            std::fs::read_to_string(repo.path().join("f.txt")).unwrap(),
            "a\nMAIN\nc\n"
        );
    }

    #[test]
    fn マージの事前提示は早送りと取り込み済みを見分ける() {
        let repo = TempRepo::new("merge-kind");
        repo.commit("a.txt", "one\n", "init");
        repo.git(&["checkout", "-qb", "ahead"]);
        repo.commit("b.txt", "two\n", "ahead commit");
        repo.git(&["checkout", "-q", "main"]);

        let ff = merge_preview(repo.path(), "ahead").expect("preview");
        assert_eq!(ff.kind, MergeKind::FastForward);
        assert_eq!(ff.incoming_commits, 1);
        assert!(ff.predicted_conflicts.is_empty());

        // 逆向き（main は ahead に含まれている）は up-to-date
        repo.git(&["checkout", "-q", "ahead"]);
        let up = merge_preview(repo.path(), "main").expect("preview");
        assert_eq!(up.kind, MergeKind::UpToDate);
        assert_eq!(up.incoming_commits, 0);
    }

    #[test]
    fn マージ成功とコンフリクトと中止() {
        let repo = TempRepo::new("merge-run");
        setup_conflicting(&repo);

        // コンフリクトは Err ではなく「解消待ち」の結果として返る
        let outcome = merge(repo.path(), "feat", false).expect("コンフリクトは正常系");
        assert!(outcome.conflicted);
        assert_eq!(outcome.conflicts, vec!["f.txt".to_string()]);

        let state = conflict_state(repo.path());
        assert_eq!(state.operation, RepoOperation::Merging);
        assert!(state.is_active());
        assert_eq!(state.files, vec!["f.txt".to_string()]);
        assert_eq!(state.ours, "main");
        assert_eq!(state.theirs.as_deref(), Some("feat"));

        // コンフリクト中は切替もマージも事前に止める
        let p = checkout_preview(repo.path(), "feat").expect("preview");
        assert!(
            p.blockers.iter().any(|b| b.contains("merging")),
            "{:?}",
            p.blockers
        );

        // 中止で元へ戻る
        let (op, _) = abort_operation(repo.path()).expect("中止できる");
        assert_eq!(op, RepoOperation::Merging);
        let after = conflict_state(repo.path());
        assert!(!after.is_active());
        assert!(after.files.is_empty());
        assert_eq!(
            std::fs::read_to_string(repo.path().join("f.txt")).unwrap(),
            "a\nMAIN\nc\n"
        );

        // 中止対象が無ければエラー
        assert!(abort_operation(repo.path()).is_err());

        // 衝突しないマージは成功として返る
        repo.git(&["checkout", "-qb", "other", "main"]);
        repo.commit("g.txt", "other\n", "other change");
        repo.git(&["checkout", "-q", "main"]);
        let ok = merge(repo.path(), "other", false).expect("マージ成功");
        assert!(!ok.conflicted);
        assert!(repo.path().join("g.txt").exists());
    }

    #[test]
    fn リモート追跡ブランチの切替はローカルブランチを作る() {
        // 「リモート」役の裸リポジトリを用意して clone する（ネットワーク不要）
        let origin = TempRepo::new("remote-origin");
        origin.commit("a.txt", "one\n", "init");
        origin.git(&["checkout", "-qb", "release"]);
        origin.commit("b.txt", "two\n", "release commit");
        origin.git(&["checkout", "-q", "main"]);

        let clone_dir =
            std::env::temp_dir().join(format!("tako-git-496-clone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&clone_dir);
        let out = std::process::Command::new("git")
            .args([
                "clone",
                "-q",
                &origin.path().display().to_string(),
                &clone_dir.display().to_string(),
            ])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .expect("clone");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );

        let p = checkout_preview(&clone_dir, "origin/release").expect("preview");
        assert!(
            p.creates_local_branch,
            "リモート追跡はローカルブランチを作る"
        );
        assert_eq!(p.target, "origin/release");

        checkout(&clone_dir, "origin/release").expect("切替できる");
        let branch = std::process::Command::new("git")
            .args(["branch", "--show-current"])
            .current_dir(&clone_dir)
            .output()
            .expect("branch");
        assert_eq!(
            String::from_utf8_lossy(&branch.stdout).trim(),
            "release",
            "detached HEAD ではなくローカル追跡ブランチになる"
        );
        let _ = std::fs::remove_dir_all(&clone_dir);
    }

    #[test]
    fn merge_treeの出力からコンフリクトファイルを取り出す() {
        let raw = "f02c3990f5aaff78cb586e4ed423760394f2c5aa\n\
                   src/a.rs\n\
                   src/b.rs\n\
                   \n\
                   Auto-merging src/a.rs\n\
                   CONFLICT (content): Merge conflict in src/a.rs\n";
        assert_eq!(
            parse_merge_tree_conflicts(raw),
            vec!["src/a.rs".to_string(), "src/b.rs".to_string()]
        );
        // コンフリクトなし（ツリー OID のみ）
        assert!(parse_merge_tree_conflicts("f02c399\n").is_empty());
    }

    #[test]
    fn show_commitは初期コミットでも破綻しない() {
        let dir = std::env::temp_dir().join(format!("tako-git-show-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let repo = dir.as_path();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(repo)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .expect("git")
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "hello\n").unwrap();
        std::fs::write(repo.join("b.txt"), "world\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "initial commit\n\nbody text here"]);
        let hash = String::from_utf8_lossy(&git(&["rev-parse", "HEAD"]).stdout)
            .trim()
            .to_string();
        let detail = show_commit(repo, &hash).expect("初期コミットの show_commit に成功する");
        assert!(detail.parents.is_empty());
        assert_eq!(detail.subject, "initial commit");
        assert_eq!(detail.body, "body text here");
        assert_eq!(detail.files.len(), 2);
        assert!(detail.files.iter().all(|f| f.kind == 'A'));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// パス表記の可搬性と改行コード耐性（#520）。
/// **Windows 実機が無くても macOS 上で検証できる形**にしてある
#[cfg(test)]
mod portability_tests {
    use super::*;

    #[test]
    fn to_git_pathは区切りを常にスラッシュにする() {
        // unix では元から `/` なので不変
        assert_eq!(to_git_path(Path::new("src/foo.rs")), "src/foo.rs");
        assert_eq!(to_git_path(Path::new("a/b/c.txt")), "a/b/c.txt");
    }

    #[test]
    fn repo_relativeはgit表記の相対パスを返す() {
        let repo = Path::new("/tmp/repo");
        assert_eq!(
            repo_relative(repo, Path::new("/tmp/repo/src/foo.rs")).as_deref(),
            Some("src/foo.rs")
        );
        // リポジトリ自身は相対パスにならない
        assert_eq!(repo_relative(repo, repo), None);
        // リポ外は None（フルパスへ勝手にフォールバックしない）
        assert_eq!(repo_relative(repo, Path::new("/etc/hosts")), None);
    }

    #[test]
    fn from_git_pathはスラッシュ区切りを実パスへ戻す() {
        let repo = Path::new("/tmp/repo");
        assert_eq!(
            from_git_path(repo, "src/foo.rs"),
            Path::new("/tmp/repo/src/foo.rs")
        );
        // 余計な区切り・カレント指定は畳む
        assert_eq!(
            from_git_path(repo, "./src//foo.rs"),
            Path::new("/tmp/repo/src/foo.rs")
        );
        assert_eq!(from_git_path(repo, ""), repo);
    }

    #[test]
    fn to_git_pathとfrom_git_pathは往復する() {
        let repo = Path::new("/tmp/repo");
        for rel in ["src/foo.rs", "a/b/c/d.txt", "README.md"] {
            let abs = from_git_path(repo, rel);
            assert_eq!(repo_relative(repo, &abs).as_deref(), Some(rel));
        }
    }

    #[test]
    fn normalize_repo_rootは末尾の改行を落とす() {
        // git の出力は改行付き。CRLF でも壊れないこと
        assert_eq!(normalize_repo_root("/tmp/repo\n"), Path::new("/tmp/repo"));
        assert_eq!(normalize_repo_root("/tmp/repo\r\n"), Path::new("/tmp/repo"));
        assert_eq!(normalize_repo_root("  /tmp/repo  "), Path::new("/tmp/repo"));
    }

    #[test]
    fn normalize_repo_rootはドライブレター表記をそのまま扱える() {
        // git は Windows でも `/` で返す。PathBuf は `/` を区切りとして解釈するので
        // そのまま渡しても分解はできる（表記だけが割れる = #1102）
        let p = normalize_repo_root("C:/Users/dev/repo\n");
        assert!(p.to_string_lossy().starts_with("C:/") || p.to_string_lossy().starts_with("C:\\"));
        assert!(p.to_string_lossy().ends_with("repo"));
    }

    /// #1102: git の出力（常に `/`）を **OS の区切り**へ寄せる。
    /// 区切りを引数で受ける版を使うので、macOS 上から Windows の形を検証できる
    #[test]
    fn normalize_repo_rootはgitのスラッシュをosの区切りへ寄せる() {
        // Windows: `C:/Users/x/repo` → `C:\Users\x\repo`
        assert_eq!(
            normalize_repo_root_with("C:/Users/x/repo\n", '\\').to_string_lossy(),
            "C:\\Users\\x\\repo"
        );
        // UNC も同じ変換で実パス表記になる（#1102 前は専用の分岐で直していた）
        assert_eq!(
            normalize_repo_root_with("//server/share/repo", '\\').to_string_lossy(),
            "\\\\server\\share\\repo"
        );
        // unix は 1 文字も触らない（`\` はファイル名に使える普通の文字）
        assert_eq!(
            normalize_repo_root_with("/tmp/repo\n", '/').to_string_lossy(),
            "/tmp/repo"
        );
        assert_eq!(
            normalize_repo_root_with("/tmp/a\\b", '/').to_string_lossy(),
            "/tmp/a\\b"
        );
    }

    /// #1102: 表記を寄せても**同じ場所を指す**（変わるのは `display()` だけ）。
    /// `Path` の比較は成分単位なので、寄せる前後で等価であることを固定する
    #[test]
    fn normalize_repo_rootは寄せても同じパスを指す() {
        let before = std::path::PathBuf::from("C:/Users/x/repo");
        let after = normalize_repo_root_with("C:/Users/x/repo", std::path::MAIN_SEPARATOR);
        assert_eq!(before, after);
    }

    /// #1102: リポジトリルートと、そこへ git の相対パスを継いだ絶対パスが
    /// **1 本の中で割れない**（Windows は `PathBuf::push` が `\` を足すので、
    /// ルートが `/` のままだと `C:/Users/…/repo\src` になっていた）
    #[test]
    fn repo_rootとfrom_git_pathの表記が揃う() {
        let repo = normalize_repo_root("C:/Users/x/repo");
        let abs = from_git_path(&repo, "src/deep/nested.txt");
        let root_text = repo.display().to_string();
        let abs_text = abs.display().to_string();
        let style = |s: &str| (s.contains('/'), s.contains('\\'));
        assert_eq!(
            style(&root_text),
            style(&abs_text),
            "ルート {root_text} と絶対パス {abs_text} で区切りが割れている"
        );
        // 継いだ側はルートを文字列としても前置きに持つ（応答の突き合わせが成立する）
        assert!(abs_text.starts_with(&root_text), "{abs_text} / {root_text}");
    }

    /// CRLF のリポジトリで git 出力を受けても各パーサが壊れないこと。
    /// `str::lines()` が `\r` を落とすことに依存しているので、退行の検出用に固定する
    #[test]
    fn 各パーサはcrlf出力でも壊れない() {
        let log = "h1\u{1}s1\u{1}alice\u{1}2 days ago\u{1}件名 A\u{1}\u{1}p1\r\n\
                   h2\u{1}s2\u{1}bob\u{1}3 days ago\u{1}件名 B\u{1}HEAD -> main\u{1}\r\n";
        let commits = parse_log(log);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].subject, "件名 A");
        assert_eq!(commits[0].parents, vec!["p1".to_string()]);
        // \r が subject / refs に紛れ込んでいないこと
        assert!(!commits[1].refs.contains('\r'));
        assert_eq!(commits[1].subject, "件名 B");

        let branches = parse_branches(
            "*\trefs/heads/main\t\tabc1234\t最新のコミット\r\n \trefs/heads/feat/x\t\tdef5678\t作業中\r\n",
        );
        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0].name, "main");
        assert!(branches[0].is_current);
        assert_eq!(branches[1].name, "feat/x");
        assert!(!branches[1].is_remote, "ローカルブランチのまま (#544)");
        // 末尾フィールドに CR が残らないこと（subject は行末なので最も危ない）
        assert_eq!(branches[0].subject, "最新のコミット");
        assert_eq!(branches[1].subject, "作業中");
        assert!(!branches[1].name.contains('\r'));

        let status = parse_status(
            "# branch.head main\r\n\
             1 .M N... 100644 100644 100644 aaa bbb src/foo.rs\r\n\
             ? untracked.txt\r\n",
        );
        assert_eq!(status.branch, "main");
        assert!(
            status.entries.iter().all(|f| !f.path.contains('\r')),
            "パスに CR が残っている: {:?}",
            status.entries
        );
        assert!(status.entries.iter().any(|f| f.path == "src/foo.rs"));
        assert!(status.entries.iter().any(|f| f.path == "untracked.txt"));
    }

    /// git はパスを常に `/` で返す。CRLF が混ざってもパスが壊れないこと
    #[test]
    fn parse_diffはcrlfでもファイルパスを取り違えない() {
        let raw = "diff --git a/src/foo.rs b/src/foo.rs\r\n\
                   index 111..222 100644\r\n\
                   --- a/src/foo.rs\r\n\
                   +++ b/src/foo.rs\r\n\
                   @@ -1,2 +1,2 @@\r\n\
                   -old line\r\n\
                   +new line\r\n";
        let files = parse_diff(raw);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "src/foo.rs");
        assert!(!files[0].path.contains('\r'));
        let lines: Vec<&str> = files[0]
            .hunks
            .iter()
            .flat_map(|h| h.lines.iter().map(|l| l.content.as_str()))
            .collect();
        assert!(
            lines.iter().all(|l| !l.contains('\r')),
            "diff 行に CR が残っている: {lines:?}"
        );
    }
}

/// #3119: git の出力の引用つきのパス（`core.quotepath` の 8 進・タブ・`"`・`\`）を外して読む。
///
/// 材料は Apple Git 2.50.1・`GIT_CONFIG_GLOBAL=/dev/null`（= git の既定）の実出力。
/// 一時リポジトリの節は、製品の関数が起こす git が利用者の `~/.gitconfig` を読むので、
/// **リポジトリの設定で `core.quotepath=true`（git の既定）を明示**して利用者の設定に左右されない形にする。
/// A/B: `TAKO_3119_LEGACY=1 cargo test -p tako-core issue3119` は修正前の形（引用つきのまま・
/// `core.quotepath=off` なし）へ戻り、このモジュールの節が落ちる
#[cfg(test)]
mod issue3119_tests {
    use super::*;

    const OID: &str = "587be6b4c3f93f93c489c0111bba5596147a26cb";
    /// `日本語.txt`
    const NIHONGO_Q: &str = r#""\346\227\245\346\234\254\350\252\236.txt""#;
    /// `資料/メモ.md`
    const MEMO_Q: &str = r#""\350\263\207\346\226\231/\343\203\241\343\203\242.md""#;
    /// `新しい名前.txt`
    const RENAMED_Q: &str = r#""\346\226\260\343\201\227\343\201\204\345\220\215\345\211\215.txt""#;
    /// `未追跡.txt`
    const UNTRACKED_Q: &str = r#""\346\234\252\350\277\275\350\267\241.txt""#;
    /// `tab<タブ>x.txt`（タブは quotepath を切っても引用される）
    const TAB_Q: &str = r#""tab\tx.txt""#;

    /// `git status --porcelain=v2 --branch -uall` の既定の実出力（空白・タブ・日本語・
    /// 日本語のディレクトリの中・リネーム・未追跡）
    fn status_quoted() -> String {
        format!(
            "# branch.oid 93e6dab075fd2745ebc01359f3801b4819b1c9d1\n\
             # branch.head main\n\
             1 .M N... 100644 100644 100644 {OID} {OID} a b.txt\n\
             1 .M N... 100644 100644 100644 {OID} {OID} {TAB_Q}\n\
             2 RM N... 100644 100644 100644 {OID} {OID} R100 {RENAMED_Q}\t{NIHONGO_Q}\n\
             1 .M N... 100644 100644 100644 {OID} {OID} {MEMO_Q}\n\
             ? {UNTRACKED_Q}\n"
        )
    }

    fn paths(status: &GitStatus) -> Vec<&str> {
        status.entries.iter().map(|e| e.path.as_str()).collect()
    }

    #[test]
    fn unquote_pathは8進とエスケープを外す() {
        assert_eq!(unquote_path(NIHONGO_Q), "日本語.txt");
        assert_eq!(unquote_path(MEMO_Q), "資料/メモ.md");
        assert_eq!(unquote_path(TAB_Q), "tab\tx.txt");
        assert_eq!(unquote_path(r#""q\\x\".txt""#), "q\\x\".txt");
        assert_eq!(unquote_path(r#""a\nb""#), "a\nb");
        assert_eq!(
            unquote_path(r#""\a\b\t\n\v\f\r\"\\""#),
            "\u{7}\u{8}\t\n\u{b}\u{c}\r\"\\"
        );
        // quotepath=off: 非 ASCII は素の UTF-8 のまま、タブだけが引用される
        assert_eq!(unquote_path("\"資料\\tx.md\""), "資料\tx.md");
        // UTF-8 でないバイト列（Latin-1 の名前など）は U+FFFD（出力全体の読みと同じ扱い）
        assert_eq!(unquote_path(r#""\377.txt""#), "\u{fffd}.txt");
    }

    #[test]
    fn unquote_pathは引用でない形をそのまま返す() {
        for raw in [
            "a b.txt",
            "日本語.txt",
            "",
            "src/foo.rs",
            "\"unterminated",
            r#""bad\q""#,
            r#""a" tail"#,
            r#""\8""#,
            r#""\34""#,
            r#""\400""#,
        ] {
            assert_eq!(unquote_path(raw), raw, "{raw:?}");
        }
    }

    #[test]
    fn parse_statusは引用つきのパスを外す() {
        let st = parse_status(&status_quoted());
        assert_eq!(st.branch, "main");
        assert_eq!(
            paths(&st),
            vec![
                "a b.txt",
                "tab\tx.txt",
                "新しい名前.txt",
                "資料/メモ.md",
                "未追跡.txt"
            ]
        );
        assert_eq!((st.entries[2].index, st.entries[2].worktree), ('R', 'M'));
        assert!(st.entries[4].is_untracked());
    }

    #[test]
    fn parse_statusはquotepath_offの出力も読む() {
        let raw = format!(
            "1 .M N... 100644 100644 100644 {OID} {OID} {TAB_Q}\n\
             2 RM N... 100644 100644 100644 {OID} {OID} R100 新しい名前.txt\t日本語.txt\n\
             1 .M N... 100644 100644 100644 {OID} {OID} 資料/メモ.md\n\
             ? 未追跡.txt\n"
        );
        assert_eq!(
            paths(&parse_status(&raw)),
            vec!["tab\tx.txt", "新しい名前.txt", "資料/メモ.md", "未追跡.txt"]
        );
    }

    /// リネームの行（`2`）は類似度の欄（`R100`）が 1 つ多い。9 欄で割ると ASCII の名前でも
    /// `R100 new.rs` をパスにしていた（#3119 の読み直しで見つけた）
    #[test]
    fn parse_statusはリネームの行の類似度の欄をパスに含めない() {
        let raw = format!(
            "2 R. N... 100644 100644 100644 {OID} {OID} R100 new.rs\told.rs\n\
             2 RM N... 100644 100644 100644 {OID} {OID} R087 \"n\\tb.txt\"\ta b.txt\n"
        );
        assert_eq!(paths(&parse_status(&raw)), vec!["new.rs", "n\tb.txt"]);
    }

    #[test]
    fn parse_statusは未解決と無視の行の引用も外す() {
        let raw = format!(
            "u UU N... 100644 100644 100644 100644 {OID} {OID} {OID} {MEMO_Q}\n\
             ! \"\\347\\224\\237\\346\\210\\220\\347\\211\\251/\"\n\
             ? \"q\\\\x\\\".txt\"\n"
        );
        let st = parse_status(&raw);
        assert_eq!(paths(&st), vec!["資料/メモ.md", "生成物/", "q\\x\".txt"]);
        assert!(st.entries[0].is_conflicted());
        assert!(st.entries[1].is_ignored());
    }

    #[test]
    fn parse_diffは引用つきの見出しから名前を取る() {
        let raw = format!(
            "diff --git \"a/{n}\" \"b/{n}\"\n\
             index 587be6b..d8f4a5b 100644\n\
             --- \"a/{n}\"\n\
             +++ \"b/{n}\"\n\
             @@ -1 +1,2 @@\n \
             x\n\
             +y\n\
             diff --git a/a b.txt \"b/n\\tb.txt\"\n\
             similarity index 100%\n\
             diff --git \"a/tab\\tx.txt\" b/plain.txt\n\
             similarity index 100%\n\
             diff --git a/資料/メモ.md b/資料/メモ.md\n\
             @@ -1 +1 @@\n\
             -x\n\
             +z\n\
             diff --git a/src/foo.rs b/src/foo.rs\n\
             @@ -1 +1 @@\n\
             -a\n\
             +b\n",
            n = &NIHONGO_Q[1..NIHONGO_Q.len() - 1]
        );
        let files = parse_diff(&raw);
        let names: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "日本語.txt",
                "n\tb.txt",
                "plain.txt",
                "資料/メモ.md",
                "src/foo.rs"
            ]
        );
        assert_eq!(files[0].hunks.len(), 1);
        assert_eq!(files[0].hunks[0].lines.len(), 2);
        assert_eq!(files[0].hunks[0].lines[1].kind, DiffLineKind::Add);
    }

    #[test]
    fn コミットの変更ファイルの引用を外す() {
        let numstat = format!(
            "1\t0\ta b.txt\n1\t0\t{TAB_Q}\n2\t0\t{RENAMED_Q}\n0\t1\t{NIHONGO_Q}\n1\t0\t{MEMO_Q}\n-\t-\t{UNTRACKED_Q}\n"
        );
        let name_status = format!(
            "M\ta b.txt\nM\t{TAB_Q}\nA\t{RENAMED_Q}\nD\t{NIHONGO_Q}\nM\t{MEMO_Q}\nR100\t{TAB_Q}\t{UNTRACKED_Q}\n"
        );
        let files = parse_commit_files(&numstat, &name_status);
        let got: Vec<(&str, char)> = files.iter().map(|f| (f.path.as_str(), f.kind)).collect();
        assert_eq!(
            got,
            vec![
                ("a b.txt", 'M'),
                ("tab\tx.txt", 'M'),
                ("新しい名前.txt", 'A'),
                ("日本語.txt", 'D'),
                ("資料/メモ.md", 'M'),
                ("未追跡.txt", 'R'),
            ]
        );
        assert_eq!(files[5].old_path.as_deref(), Some("tab\tx.txt"));
        assert_eq!((files[1].additions, files[3].deletions), (1, 1));
    }

    #[test]
    fn merge_treeとname_onlyの引用を外す() {
        let raw = format!(
            "31f7b7c11a1fae5b2a9eaefc8ba32086a028d501\n\
             \"n\\tb.txt\"\n\
             plain.txt\n\
             {MEMO_Q}\n\
             \n\
             Auto-merging n\tb.txt\n\
             CONFLICT (content): Merge conflict in n\tb.txt\n"
        );
        assert_eq!(
            parse_merge_tree_conflicts(&raw),
            vec!["n\tb.txt", "plain.txt", "資料/メモ.md"]
        );
        assert_eq!(
            parse_name_only(&format!("\"n\\tb.txt\"\nplain.txt\n{RENAMED_Q}\n\n")),
            vec!["n\tb.txt", "plain.txt", "新しい名前.txt"]
        );
    }

    #[test]
    fn git_commandはquotepathを切る() {
        let cmd = git_command(Path::new("."));
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        // 先頭が #3119 の固定。後ろに #3139 の出力の形の固定が続く（`issue3139_tests` が見る）
        assert_eq!(args[..2], ["-c", "core.quotepath=off"], "{args:?}");
    }

    /// 門: 本番（検証プロセスでない）は env を読まない
    #[test]
    fn 門は検証プロセスの外でenvを読まない() {
        assert!(!issue3119_legacy_in(false));
    }

    /// A/B の腕が修正前の形を再現すること・ASCII だけのパスは両方の腕で同じ結果になること
    /// （env を書き換えるので `run_alone!` の子の中で）
    #[test]
    fn 修正前の腕は引用つきのまま読みasciiの結果は両腕で同じ() {
        if crate::run_alone!(修正前の腕は引用つきのまま読みasciiの結果は両腕で同じ)
        {
            return;
        }
        let ascii_status = format!(
            "# branch.head main\n\
             1 .M N... 100644 100644 100644 {OID} {OID} src/a.rs\n\
             1 M. N... 100644 100644 100644 {OID} {OID} a b.txt\n\
             u UU N... 100644 100644 100644 100644 {OID} {OID} {OID} c.rs\n\
             ? new.txt\n\
             ! target/\n"
        );
        let ascii_diff = "diff --git a/src/a.rs b/src/a.rs\n@@ -1 +1 @@\n-a\n+b\n\
                          diff --git a/a b.txt b/a b.txt\n@@ -1 +1 @@\n-a\n+b\n";
        let ascii_numstat = "1\t0\tsrc/a.rs\n-\t-\tbin.dat\n";
        let ascii_name_status = "M\tsrc/a.rs\nA\tbin.dat\n";
        let ascii_tree = "f02c399\nsrc/a.rs\n\nAuto-merging src/a.rs\n";
        let read_all = || {
            (
                parse_status(&ascii_status),
                parse_diff(ascii_diff),
                parse_commit_files(ascii_numstat, ascii_name_status),
                parse_merge_tree_conflicts(ascii_tree),
                parse_name_only("src/a.rs\na b.txt\n"),
            )
        };
        // 親の env（`TAKO_3119_LEGACY=1` でモジュールごと走らせた A/B）を引き継いでも、ここは両腕を比べる
        std::env::remove_var(ISSUE3119_LEGACY_ENV);
        let fixed = read_all();
        assert!(!issue3119_legacy());
        std::env::set_var(ISSUE3119_LEGACY_ENV, "1");
        assert!(issue3119_legacy(), "検証プロセス（テスト）では env が効く");
        assert_eq!(read_all(), fixed, "ASCII だけのパスは修正前と同じ結果");
        // 修正前の腕は引用つきのまま（= #3119 の不具合を再現する）
        let st = parse_status(&status_quoted());
        assert_eq!(st.entries[1].path, TAB_Q);
        assert_eq!(st.entries[3].path, MEMO_Q);
        assert!(
            st.entries[2].path.starts_with("R100 "),
            "{:?}",
            st.entries[2].path
        );
        assert_eq!(unquote_path(NIHONGO_Q), NIHONGO_Q);
        assert!(!git_command(Path::new("."))
            .get_args()
            .any(|a| a == "core.quotepath=off"));
        std::env::remove_var(ISSUE3119_LEGACY_ENV);
    }

    // ──── 一時リポジトリ（git の既定の設定）────

    /// 使い捨てのリポジトリ。準備の git は利用者の設定を読まない（`GIT_CONFIG_GLOBAL` /
    /// `GIT_CONFIG_SYSTEM` を置き場の中の空のファイルへ向ける）。製品の関数が起こす git は
    /// 利用者の設定を読むので、効く鍵はリポジトリの設定で git の既定へ固定する
    struct Repo {
        _scratch: crate::test_residue::ScratchDir,
        dir: std::path::PathBuf,
        empty_config: std::path::PathBuf,
    }

    impl Repo {
        fn new() -> Option<Self> {
            let scratch = crate::test_residue::ScratchDir::new("git-3119");
            let dir = scratch.path().join("repo");
            std::fs::create_dir_all(&dir).expect("mkdir");
            let empty_config = scratch.path().join("empty.gitconfig");
            std::fs::write(&empty_config, "").expect("空の設定を書ける");
            let repo = Self {
                _scratch: scratch,
                dir,
                empty_config,
            };
            if !repo.git_ok(&["init", "-q", "-b", "main"]) {
                return None; // git の無い環境
            }
            for (key, value) in [
                ("user.name", "testuser"),
                ("user.email", "test@example.invalid"),
                ("commit.gpgsign", "false"),
                ("core.autocrlf", "false"),
                ("core.quotepath", "true"),
                ("diff.noprefix", "false"),
                ("diff.mnemonicPrefix", "false"),
                ("diff.renames", "true"),
            ] {
                assert!(repo.git_ok(&["config", key, value]), "git config {key}");
            }
            Some(repo)
        }

        fn path(&self) -> &Path {
            &self.dir
        }

        fn git_out(&self, args: &[&str]) -> std::process::Output {
            let mut cmd = Command::new(git_bin());
            crate::platform::process::no_console_window(&mut cmd);
            cmd.args(args)
                .current_dir(&self.dir)
                .env("GIT_CONFIG_GLOBAL", &self.empty_config)
                .env("GIT_CONFIG_SYSTEM", &self.empty_config)
                .env("GIT_TERMINAL_PROMPT", "0")
                .stdin(std::process::Stdio::null())
                .output()
                .expect("git を起こせる")
        }

        fn git_ok(&self, args: &[&str]) -> bool {
            self.git_out(args).status.success()
        }

        fn git(&self, args: &[&str]) {
            let out = self.git_out(args);
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        fn write(&self, rel: &str, body: &str) {
            let path = self.dir.join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("親を作れる");
            }
            std::fs::write(path, body).expect("書ける");
        }

        fn commit_all(&self, message: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
        }
    }

    /// 日本語名・日本語のディレクトリの中・空白（unix ではタブ・`"`・`\` も）
    fn names() -> Vec<&'static str> {
        let mut names = vec!["日本語.txt", "資料/メモ.md", "a b.txt"];
        // Windows のファイル名にはタブ・`"`・`\` を使えない
        if cfg!(unix) {
            names.extend(["tab\tx.txt", "q\"x.txt", "bs\\x.txt"]);
        }
        names
    }

    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    fn expected(names: &[&str]) -> Vec<String> {
        sorted(names.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn 既定の設定のリポジトリで日本語名をstatusで読みステージとアンステージができる() {
        let Some(repo) = Repo::new() else {
            return;
        };
        repo.write("base.txt", "base\n");
        repo.commit_all("base");
        let names = names();
        for name in &names {
            repo.write(name, "x\n");
        }
        let st = status(repo.path());
        assert_eq!(
            sorted(st.entries.iter().map(|e| e.path.clone()).collect()),
            expected(&names)
        );
        assert!(st.entries.iter().all(GitStatusEntry::is_untracked));
        // git パネルのボタン・`tako git stage` と同じく、status の 1 行のパスをそのまま渡す
        for entry in &st.entries {
            stage_typed(repo.path(), &[&entry.path])
                .unwrap_or_else(|e| panic!("{:?} をステージできる: {e:?}", entry.path));
        }
        let staged = status(repo.path());
        assert_eq!(staged.entries.len(), names.len());
        assert!(
            staged
                .entries
                .iter()
                .all(|e| e.is_staged() && e.index == 'A'),
            "{:?}",
            staged.entries
        );
        for entry in &staged.entries {
            unstage_typed(repo.path(), &[&entry.path])
                .unwrap_or_else(|e| panic!("{:?} をアンステージできる: {e:?}", entry.path));
        }
        let back = status(repo.path());
        assert!(back.entries.iter().all(GitStatusEntry::is_untracked));
    }

    #[test]
    fn 既定の設定のリポジトリで日本語名の差分とコミット詳細とリネームを読む() {
        let Some(repo) = Repo::new() else {
            return;
        };
        let names = names();
        for name in &names {
            repo.write(name, "x\n");
        }
        repo.commit_all("base");
        for name in &names {
            repo.write(name, "x\ny\n");
        }
        let unstaged = diff(repo.path(), &DiffTarget::Unstaged);
        assert_eq!(
            sorted(unstaged.iter().map(|f| f.path.clone()).collect()),
            expected(&names)
        );
        assert!(unstaged.iter().all(|f| f.hunks.len() == 1));
        repo.commit_all("second");
        let detail = show_commit_typed(repo.path(), "HEAD").expect("show");
        assert_eq!(
            sorted(detail.files.iter().map(|f| f.path.clone()).collect()),
            expected(&names)
        );
        assert!(detail
            .files
            .iter()
            .all(|f| f.kind == 'M' && f.additions == 1));

        // リネーム（`2` の行の 2 本のパス）: 新しい名前でステージ・差分が読める
        repo.git(&["mv", "日本語.txt", "新しい名前.txt"]);
        let st = status(repo.path());
        let renamed = st
            .entries
            .iter()
            .find(|e| e.index == 'R')
            .expect("リネームの行");
        assert_eq!(renamed.path, "新しい名前.txt");
        stage_typed(repo.path(), &[&renamed.path]).expect("リネーム先をステージできる");
        let staged = diff(repo.path(), &DiffTarget::Staged);
        assert_eq!(
            staged.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            vec!["新しい名前.txt"]
        );
    }

    #[test]
    fn 既定の設定のリポジトリで日本語名のコンフリクトを予測し名指す() {
        let Some(repo) = Repo::new() else {
            return;
        };
        let names = names();
        for name in &names {
            repo.write(name, "base\n");
        }
        repo.commit_all("base");
        repo.git(&["checkout", "-q", "-b", "side"]);
        for name in &names {
            repo.write(name, "side\n");
        }
        repo.commit_all("side");
        repo.git(&["checkout", "-q", "main"]);
        for name in &names {
            repo.write(name, "main\n");
        }
        repo.commit_all("main");

        let preview = merge_preview_typed(repo.path(), "side").expect("下見");
        assert_eq!(sorted(preview.changed_files.clone()), expected(&names));
        if preview.prediction_available {
            assert_eq!(sorted(preview.predicted_conflicts), expected(&names));
        }
        let outcome = merge_typed(repo.path(), "side", false).expect("コンフリクトは結果");
        assert!(outcome.conflicted);
        assert_eq!(sorted(outcome.conflicts), expected(&names));
        let state = conflict_state(repo.path());
        assert_eq!(sorted(state.files), expected(&names));
    }

    /// ファイルツリーの色（`git_tree::scan` → `status_tree` → `merge_repo`）が日本語名の
    /// ファイルとその親に印を付ける
    #[test]
    fn 既定の設定のリポジトリでファイルツリーが日本語名とその親に印を付ける() {
        let Some(repo) = Repo::new() else {
            return;
        };
        repo.write("資料/メモ.md", "x\n");
        repo.commit_all("base");
        repo.write("資料/メモ.md", "x\ny\n");
        repo.write("日本語.txt", "new\n");
        let root = repo_root(repo.path()).expect("リポジトリのルート");
        let map = crate::git_tree::scan(std::slice::from_ref(&root));
        let memo = map
            .get(&from_git_path(&root, "資料/メモ.md"))
            .expect("資料/メモ.md に印");
        assert_eq!(memo.unstaged, Some('M'));
        let dir = map
            .get(&from_git_path(&root, "資料"))
            .expect("親の 資料 に印");
        assert!(dir.from_children);
        let new = map
            .get(&from_git_path(&root, "日本語.txt"))
            .expect("日本語.txt に印");
        assert_eq!(new.state, crate::git_tree::TreeGitState::Untracked);
    }
}

/// #3139: 利用者の git の設定（`diff.noprefix` ほか）で形が変わる出力を、git の既定の形と同じに読む。
///
/// 利用者の設定は `GIT_CONFIG_GLOBAL`（一時のファイル）で与える = 製品の関数が起こす git が読む
/// 「利用者のグローバルな設定」そのもの（本物の `~/.gitconfig` とシステムの設定は読まない）。
/// env を書き換えるので `run_alone!` の子の中で走らせる。設定 1 件ごとに、修正後の腕は既定の設定と
/// 同じ読み（[`Reading`]）になり、修正前の腕（`TAKO_3139_LEGACY=1`）はその設定ならではの読み違えを
/// 再現する（= この節が修正前で落ちる A/B）
#[cfg(test)]
mod issue3139_tests {
    use super::*;
    use std::path::PathBuf;

    /// 署名つきに作り直すコミットの件名（日本語 = 文字コードの読み違えも見る）
    const SIGNED_SUBJECT: &str = "二つ目のコミット";

    /// 使い捨てのリポジトリと利用者の設定のファイル。準備の git は利用者の設定を読まない
    /// （`GIT_CONFIG_GLOBAL` を空のファイルへ・`GIT_CONFIG_NOSYSTEM=1`）
    struct Fixture {
        /// 置き場（Drop で消す。持っているだけ）
        _scratch: crate::test_residue::ScratchDir,
        repo: PathBuf,
        empty: PathBuf,
        user_config: PathBuf,
        head: String,
    }

    impl Fixture {
        /// main（署名つきの HEAD）と side のブランチ・未ステージの変更・ステージ済みの追加。
        /// git の無い環境は `None`
        fn new() -> Option<Self> {
            let scratch = crate::test_residue::ScratchDir::new("git-3139");
            let repo = scratch.path().join("repo");
            std::fs::create_dir_all(&repo).expect("mkdir");
            let empty = scratch.path().join("empty.gitconfig");
            std::fs::write(&empty, "").expect("空の設定を書ける");
            let user_config = scratch.path().join("user.gitconfig");
            std::fs::write(&user_config, "").expect("利用者の設定を書ける");
            let mut fx = Self {
                _scratch: scratch,
                repo,
                empty,
                user_config,
                head: String::new(),
            };
            if !fx.git_out(&["init", "-q", "-b", "main"]).status.success() {
                return None;
            }
            for (key, value) in [
                ("user.name", "testuser"),
                ("user.email", "test@example.invalid"),
                ("commit.gpgsign", "false"),
                ("core.autocrlf", "false"),
            ] {
                fx.git(&["config", key, value]);
            }
            fx.write("f.txt", "a\nb\nc\n");
            fx.commit("最初のコミット");
            fx.git(&["checkout", "-q", "-b", "side"]);
            fx.write("side.txt", "s\n");
            fx.commit("サイドのコミット");
            fx.git(&["checkout", "-q", "main"]);
            fx.write("f.txt", "a\nb\nc\nz\n");
            fx.commit(SIGNED_SUBJECT);
            // HEAD を同じツリー・同じ親の署名つきのコミットへ作り直す（署名の中身は偽物。検証は
            // 利用者の設定の `gpg.program` = 偽の gpg が「通った」と答える）
            let tree = fx.git(&["rev-parse", "HEAD^{tree}"]);
            let parent = fx.git(&["rev-parse", "HEAD^"]);
            let object = format!(
                "tree {tree}\nparent {parent}\n\
                 author testuser <test@example.invalid> 1700000000 +0900\n\
                 committer testuser <test@example.invalid> 1700000000 +0900\n\
                 gpgsig -----BEGIN PGP SIGNATURE-----\n \n iQEzBAABCAAdFiEE\n -----END PGP SIGNATURE-----\n\
                 \n{SIGNED_SUBJECT}\n"
            );
            let signed = fx.git_stdin(&["hash-object", "-t", "commit", "-w", "--stdin"], &object);
            fx.git(&["update-ref", "refs/heads/main", &signed]);
            fx.head = signed;
            fx.write("f.txt", "a\nB\nc\nz\nd\n");
            fx.write("staged.txt", "new\n");
            fx.git(&["add", "staged.txt"]);
            Some(fx)
        }

        fn setup_command(&self, args: &[&str]) -> Command {
            let mut cmd = Command::new(git_bin());
            crate::platform::process::no_console_window(&mut cmd);
            cmd.args(args)
                .current_dir(&self.repo)
                .env("GIT_CONFIG_GLOBAL", &self.empty)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_TERMINAL_PROMPT", "0");
            cmd
        }

        fn git_out(&self, args: &[&str]) -> std::process::Output {
            self.setup_command(args)
                .stdin(std::process::Stdio::null())
                .output()
                .expect("git を起こせる")
        }

        /// 成功を確かめて stdout（末尾の改行を落とす）
        fn git(&self, args: &[&str]) -> String {
            let out = self.git_out(args);
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim_end().to_string()
        }

        fn git_stdin(&self, args: &[&str], input: &str) -> String {
            use std::io::Write as _;
            let mut child = self
                .setup_command(args)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("git を起こせる");
            child
                .stdin
                .take()
                .expect("stdin")
                .write_all(input.as_bytes())
                .expect("stdin へ書ける");
            let out = child.wait_with_output().expect("git を待てる");
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }

        fn write(&self, rel: &str, body: &str) {
            std::fs::write(self.repo.join(rel), body).expect("書ける");
        }

        fn commit(&self, message: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
        }

        /// 利用者の設定のファイルを `pairs` だけにする（`git config -f` で書く = 値の引用は git に任せる）
        fn set_user_config(&self, pairs: &[(&str, String)]) {
            std::fs::write(&self.user_config, "").expect("空にできる");
            let file = self.user_config.to_string_lossy().into_owned();
            for (key, value) in pairs {
                self.git(&["config", "-f", &file, key, value.as_str()]);
            }
        }

        /// 利用者の設定の値で、素の git の出力（tako の固定なし）が既定と違う形になるか。
        /// git の版や iconv の有無で効かない設定（`diff.srcPrefix` は 2.45〜）の修正前の腕を飛ばす判定
        fn raw_with_user_config(&self, args: &[&str]) -> Vec<u8> {
            let mut cmd = self.setup_command(args);
            cmd.env("GIT_CONFIG_GLOBAL", &self.user_config);
            cmd.stdin(std::process::Stdio::null())
                .output()
                .expect("git を起こせる")
                .stdout
        }

        /// 検証の結果だけを返す偽の gpg（unix だけ。Windows の git が台本を `gpg.program` として
        /// 起こせるかは確かめていない）
        #[cfg(unix)]
        fn fake_gpg(&self) -> String {
            use std::os::unix::fs::PermissionsExt as _;
            let path = self.empty.with_file_name("fake-gpg");
            std::fs::write(
                &path,
                "#!/bin/sh\necho '[GNUPG:] GOODSIG 0123456789ABCDEF testuser'\n\
                 echo 'gpg: 偽の検証の結果' >&2\nexit 0\n",
            )
            .expect("偽の gpg を書ける");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("実行できる");
            path.to_string_lossy().into_owned()
        }
    }

    /// 製品の関数の読み（git パネル・`tako git diff` / `log` / `show` と同じ口）
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Reading {
        /// (パス, ハンク数)
        unstaged: Vec<(String, usize)>,
        staged: Vec<(String, usize)>,
        commit: Vec<(String, usize)>,
        /// `tako git show --file` の差分のハンク数
        commit_file_hunks: usize,
        /// (名前, 件名)
        branches: Vec<(String, String)>,
        /// 件名（並べ替え済み）
        subjects: Vec<String>,
        /// `tako git show HEAD` の (hash, 件名)
        show: (String, String),
    }

    fn files(list: Vec<DiffFile>) -> Vec<(String, usize)> {
        list.into_iter().map(|f| (f.path, f.hunks.len())).collect()
    }

    fn read(fx: &Fixture) -> Reading {
        let repo = fx.repo.as_path();
        let mut branches: Vec<(String, String)> = list_branches(repo)
            .into_iter()
            .map(|b| (b.name, b.subject))
            .collect();
        branches.sort();
        let mut subjects: Vec<String> = log_commits(repo, 10)
            .into_iter()
            .map(|c| c.subject)
            .collect();
        subjects.sort();
        let detail = show_commit_typed(repo, "HEAD").expect("show");
        Reading {
            unstaged: files(diff(repo, &DiffTarget::Unstaged)),
            staged: files(diff(repo, &DiffTarget::Staged)),
            commit: files(diff(repo, &DiffTarget::Commit(fx.head.clone()))),
            commit_file_hunks: diff_file_commit(repo, &fx.head, "f.txt").len(),
            branches,
            subjects,
            show: (detail.hash, detail.subject),
        }
    }

    /// 腕を切り替える（`true` = 修正前）。子の外では panic する
    fn arm(legacy: bool) {
        crate::test_child::assert_alone("issue3139_tests::arm");
        if legacy {
            std::env::set_var(ISSUE3139_LEGACY_ENV, "1");
        } else {
            std::env::remove_var(ISSUE3139_LEGACY_ENV);
        }
        assert_eq!(
            issue3139_legacy(),
            legacy,
            "検証プロセス（テスト）では env が効く"
        );
    }

    /// 利用者の設定 1 件と、修正前の腕に出る読み違え
    struct Case {
        name: &'static str,
        config: Vec<(&'static str, String)>,
        /// 素の git の出力がこの設定で形を変えるか（版・iconv で効かない設定の修正前の腕を飛ばす）
        applies: fn(&Fixture) -> bool,
        /// 修正前の読み（`legacy`）が、既定の読み（`base`）から期待どおりに崩れているか
        misread: fn(&Reading, &Reading) -> bool,
    }

    fn always(_: &Fixture) -> bool {
        true
    }

    fn empty_name(list: &[(String, usize)]) -> bool {
        list.len() == 1 && list[0].0.is_empty() && list[0].1 == 1
    }

    /// 署名の検証結果の行（unix だけ = 偽の gpg を台本で起こす）
    #[cfg(unix)]
    fn signature_case(fx: &Fixture) -> Option<Case> {
        Some(Case {
            name: "log.showSignature=true（署名つきの HEAD）",
            config: vec![
                ("log.showSignature", "true".into()),
                ("gpg.program", fx.fake_gpg()),
            ],
            applies: always,
            misread: |l, b| {
                l.show.0 != b.show.0 && l.show.0.contains("gpg: ") && l.show.0.ends_with(&b.show.0)
            },
        })
    }

    #[cfg(not(unix))]
    fn signature_case(_: &Fixture) -> Option<Case> {
        None
    }

    fn cases(fx: &Fixture) -> Vec<Case> {
        let mut cases = vec![
            Case {
                name: "diff.noprefix=true",
                config: vec![("diff.noprefix", "true".into())],
                applies: always,
                misread: |l, _| {
                    empty_name(&l.unstaged) && empty_name(&l.staged) && empty_name(&l.commit)
                },
            },
            Case {
                name: "diff.mnemonicPrefix=true",
                config: vec![("diff.mnemonicPrefix", "true".into())],
                applies: always,
                // 作業ツリー（`i/` `w/`）と `--cached`（`c/` `i/`）。コミットどうしは `a/` `b/` のまま
                misread: |l, b| {
                    empty_name(&l.unstaged) && empty_name(&l.staged) && l.commit == b.commit
                },
            },
            Case {
                name: "diff.srcPrefix=S/ + diff.dstPrefix=D/",
                config: vec![
                    ("diff.srcPrefix", "S/".into()),
                    ("diff.dstPrefix", "D/".into()),
                ],
                applies: |fx| {
                    fx.raw_with_user_config(&["diff"])
                        .starts_with(b"diff --git S/")
                },
                misread: |l, _| {
                    empty_name(&l.unstaged) && empty_name(&l.staged) && empty_name(&l.commit)
                },
            },
            Case {
                name: "color.diff=always",
                config: vec![("color.diff", "always".into())],
                applies: always,
                misread: |l, _| {
                    l.unstaged.is_empty()
                        && l.staged.is_empty()
                        && l.commit.is_empty()
                        && l.commit_file_hunks == 0
                },
            },
            Case {
                name: "color.ui=always",
                config: vec![("color.ui", "always".into())],
                applies: always,
                misread: |l, _| l.unstaged.is_empty() && l.staged.is_empty() && l.commit.is_empty(),
            },
            Case {
                name: "diff.external=echo EXTERNAL-DIFF",
                config: vec![("diff.external", "echo EXTERNAL-DIFF".into())],
                applies: always,
                misread: |l, _| {
                    l.unstaged.is_empty()
                        && l.staged.is_empty()
                        && l.commit.is_empty()
                        && l.commit_file_hunks == 0
                },
            },
            Case {
                name: "column.ui=always",
                config: vec![("column.ui", "always".into())],
                applies: always,
                misread: |l, b| {
                    b.branches.len() == 2 && l.branches.len() == 1 && l.branches[0] != b.branches[0]
                },
            },
            Case {
                name: "i18n.logOutputEncoding=SHIFT_JIS",
                config: vec![("i18n.logOutputEncoding", "SHIFT_JIS".into())],
                applies: |fx| {
                    std::str::from_utf8(&fx.raw_with_user_config(&["log", "-1", "--format=%s"]))
                        .is_err()
                },
                misread: |l, _| {
                    l.subjects.iter().all(|s| s.contains('\u{FFFD}'))
                        && l.show.1.contains('\u{FFFD}')
                },
            },
        ];
        cases.extend(signature_case(fx));
        cases
    }

    /// 本番（検証プロセスでない）は env を読まない
    #[test]
    fn 門は検証プロセスの外でenvを読まない() {
        assert!(!issue3139_legacy_in(false));
    }

    #[test]
    fn 利用者の設定で形が変わる出力を修正後は既定と同じに読み修正前は読み違える() {
        if crate::run_alone!(利用者の設定で形が変わる出力を修正後は既定と同じに読み修正前は読み違える) {
            return;
        }
        let Some(fx) = Fixture::new() else {
            return;
        };
        // 利用者のグローバルな設定 = 一時のファイル（本物の ~/.gitconfig・システムの設定は読まない）
        std::env::set_var("GIT_CONFIG_GLOBAL", &fx.user_config);
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        // `column.ui=always` の段組みは全項目の最大幅で決まり、tty でない git は COLUMNS（無ければ 80）を
        // 使う。材料の件名（日本語・長い）は 80 では 1 段に 2 本収まらないので 200 に決める（手元の端末にも
        // 左右させない）。80 でも件名が短いリポジトリなら詰まる（件名がすべて `fix` の 7 本が 4 行 = 砂場の実測）
        std::env::set_var("COLUMNS", "200");

        arm(false);
        let base = read(&fx);
        assert_eq!(base.unstaged, vec![("f.txt".to_string(), 1)]);
        assert_eq!(base.staged, vec![("staged.txt".to_string(), 1)]);
        assert_eq!(base.commit, vec![("f.txt".to_string(), 1)]);
        assert_eq!(base.commit_file_hunks, 1);
        assert_eq!(
            base.branches,
            vec![
                ("main".to_string(), SIGNED_SUBJECT.to_string()),
                ("side".to_string(), "サイドのコミット".to_string()),
            ]
        );
        assert_eq!(
            base.subjects,
            ["サイドのコミット", "二つ目のコミット", "最初のコミット"]
        );
        assert_eq!(base.show, (fx.head.clone(), SIGNED_SUBJECT.to_string()));
        arm(true);
        assert_eq!(read(&fx), base, "既定の設定では修正前も同じ読み");

        let mut skipped = Vec::new();
        for case in cases(&fx) {
            fx.set_user_config(&case.config);
            arm(false);
            assert_eq!(
                read(&fx),
                base,
                "{}: 修正後は既定の設定と同じに読む",
                case.name
            );
            if !(case.applies)(&fx) {
                skipped.push(case.name);
                continue;
            }
            arm(true);
            let legacy = read(&fx);
            assert!(
                (case.misread)(&legacy, &base),
                "{}: 修正前の腕が読み違えを再現しない（A/B が効いていない）: {legacy:#?}",
                case.name
            );
            // A/B の証拠（`--nocapture` で読む）: 修正後は既定と同じ・修正前の読みの崩れ方
            eprintln!(
                "#3139 {}: 修正後 = 既定と同じ / 修正前 = 差分 {:?} ステージ {:?} コミット {:?} \
                 show --file のハンク {} / ブランチ {} 本 / 件名 {:?} / show の hash {:?}",
                case.name,
                legacy.unstaged,
                legacy.staged,
                legacy.commit,
                legacy.commit_file_hunks,
                legacy.branches.len(),
                legacy.subjects,
                legacy.show.0
            );
        }
        eprintln!("#3139: この git では修正前の腕を飛ばした設定 = {skipped:?}");
        arm(false);
    }

    /// 固定の `-c` は `git_command` の全部の起動に付き、`--no-ext-diff` は `diff` にだけ付く。
    /// 修正前の腕はどちらも付けない
    #[test]
    fn 固定はgit_commandとdiffにだけ付き修正前の腕は付けない() {
        if crate::run_alone!(固定はgit_commandとdiffにだけ付き修正前の腕は付けない)
        {
            return;
        }
        let args = |cmd: Command| -> Vec<String> {
            cmd.get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        arm(false);
        let fixed = args(git_command(Path::new(".")));
        for pin in PINNED_OUTPUT_CONFIG {
            assert!(
                fixed.windows(2).any(|w| w[0] == "-c" && w[1] == *pin),
                "{pin} が付いていない: {fixed:?}"
            );
        }
        assert_eq!(
            pin_subcommand(&["diff", "--cached"]),
            ["diff", "--no-ext-diff", "--cached"]
        );
        assert_eq!(
            pin_subcommand(&["diff-tree", "-p", "x"]),
            ["diff-tree", "-p", "x"]
        );
        assert_eq!(pin_subcommand(&["log", "diff"]), ["log", "diff"]);
        assert!(pin_subcommand(&[]).is_empty());
        let invocation = args(git_invocation(Path::new("."), &["diff", "--cached"]));
        assert_eq!(
            invocation[invocation.len() - 3..],
            ["diff", "--no-ext-diff", "--cached"]
        );

        arm(true);
        let legacy = args(git_command(Path::new(".")));
        assert!(
            PINNED_OUTPUT_CONFIG
                .iter()
                .all(|pin| !legacy.contains(&pin.to_string())),
            "{legacy:?}"
        );
        assert_eq!(pin_subcommand(&["diff", "--cached"]), ["diff", "--cached"]);
        arm(false);
    }
}
