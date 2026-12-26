//! config_io — 設定ファイルの安全な読み書き共通部品（Issue #169）
//!
//! projects.yaml が並行 add で全消失した事故（#169）の再発防止部品。
//! 根本原因は三段連鎖:
//!
//! 1. 旧 save が `std::fs::write`（truncate → write の 2 段階）で、並行プロセスに
//!    空 / 部分ファイルが見える窓があった
//! 2. serde_yaml は空文字列・`projects:` だけの部分内容を「0 件」として**成功**パースする
//!    （`#[serde(default)]` + 空ドキュメント = null のため。エラーにならない）
//! 3. read-modify-write に直列化がなく、0 件を読んだプロセスの add が
//!    「add した 1 件だけ」を書き戻して既存全件を消した
//!
//! ここの部品で 3 層を防御する:
//!
//! - [`atomic_write`] — tmp ファイル + rename で書き込みを原子化
//!   （空 / 部分ファイルが並行プロセスから見える窓を構造的に排除）
//! - [`lock_exclusive`] — `<path>.lock` の排他 flock で複数プロセス間の
//!   read-modify-write を直列化
//! - [`atomic_write_with_backup`] — 書き込み前に `.bak.1`〜`.bak.3` の世代バックアップ
//!   （万一の消失時に直前の内容へ即復元できる）
//!
//! 設定ファイル（projects.yaml / profiles/*.yaml / config.yaml）の書き込みは
//! すべてここを経由すること。読み取り側はロック不要（rename により常に
//! 完全なスナップショットが見えるため）。
//!
//! **tako 自身のデータファイル**（settings.json / layout.json / recent.json / remote/shortcuts.json）は
//! [`write_data_file`] で書き、読んで変えて書く口は [`lock_data_file`]（上限つきの錠）を取ってから読む（#3046）。
//! 以前は各モジュールが固定の `<名前>.json.tmp` か本体への直書きで、fsync も錠もなかった（GUI と CLI の
//! 保存が重なると片方の変更が消え、電源断の後に 0 バイトが残りえた）。
//! 番犬 `crates/tako-control/tests/issue3046_data_file_writer_watchdog.rs`
//!
//! **利用者のエージェントの設定ファイル**（claude の `.claude.json`・codex の `config.toml`・
//! agy の `settings.json`）へ書くとき（事前信頼・Bypass Permissions の事前承認）は
//! [`update_agent_config`] を通す（#3045）。claude / codex / agy 本体も同じファイルを読み書きするので、
//! `<path>.lock` の flock（本体と衝突しうる名前を置く）は使わず、プロセス内の錠 + rename 直前の
//! 読み直しで守る。番犬 `crates/tako-control/tests/issue3045_agent_config_write_watchdog.rs`

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// 世代バックアップの数（`.bak.1`〜`.bak.N`）
const BACKUP_GENERATIONS: u32 = 3;

/// 設定ファイルの排他ロック。Drop で解放される
/// （プロセスが異常終了しても OS がロックを解放するため、デッドロックは残らない）
pub struct ConfigLock {
    /// ロック保持のためだけに生かしておくハンドル
    _file: File,
}

/// `<target>.lock` を排他ロックして返す。他プロセスが保持中ならブロックして待つ。
/// ロックファイル自体は消さない（削除すると別プロセスが新旧 2 つの inode を
/// 別々にロックできてしまい排他が破れるため）。
///
/// 断りの文は日本語（呼び手の多くが日本語の枠の文へ載せる）。表示言語で返したい呼び手は
/// [`lock_exclusive_typed`] で型のまま受ける（#2365）
pub fn lock_exclusive(target: &Path) -> Result<ConfigLock, String> {
    lock_exclusive_typed(target).map_err(|e| e.text_in(tako_core::i18n::Lang::Ja))
}

/// [`lock_exclusive`] の本体。断りを型で返す（文は [`LockError::text_in`] で言語を選んで引く）
pub fn lock_exclusive_typed(target: &Path) -> Result<ConfigLock, LockError> {
    let (lock_path, file) = open_lock_file(target)?;
    file.lock().map_err(|e| LockError::Acquire {
        path: lock_path.display().to_string(),
        error: e.to_string(),
    })?;
    Ok(ConfigLock { _file: file })
}

/// [`lock_exclusive_typed`] の上限つき版（#3046）。`wait` のあいだに取れなければ `Ok(None)`。
/// 待つあいだは短い間隔で `try_lock` を打ち直す（UI スレッドから呼ぶ書き手が、錠を持ったまま止まった
/// 別プロセスに付き合って無期限に止まらないようにする）
pub fn lock_exclusive_within(
    target: &Path,
    wait: std::time::Duration,
) -> Result<Option<ConfigLock>, LockError> {
    use std::time::{Duration, Instant};
    let (lock_path, file) = open_lock_file(target)?;
    let deadline = Instant::now() + wait;
    let mut pause = Duration::from_millis(2);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(ConfigLock { _file: file })),
            Err(std::fs::TryLockError::WouldBlock) => {
                #[cfg(test)]
                agent_config_testing::note_lock_wait(target);
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(LockError::Acquire {
                    path: lock_path.display().to_string(),
                    error: e.to_string(),
                })
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        std::thread::sleep(pause.min(left));
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

/// `<target>.lock` を開く（無ければ作る）。錠の 2 つの口が共有する
fn open_lock_file(target: &Path) -> Result<(PathBuf, File), LockError> {
    let lock_path = sibling_with_suffix(target, ".lock");
    if let Some(parent) = lock_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| LockError::CreateDir(e.to_string()))?;
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false) // 内容は使わない（ロック専用）。truncate 不要を明示
        .write(true)
        .open(&lock_path)
        .map_err(|e| LockError::Open {
            path: lock_path.display().to_string(),
            error: e.to_string(),
        })?;
    Ok((lock_path, file))
}

/// 排他ロックを取れなかった理由（`error` は OS のエラー文。言語に依らずそのまま載せる）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockError {
    /// ロックファイルの置き場のディレクトリを作れない
    CreateDir(String),
    /// ロックファイルを開けない
    Open { path: String, error: String },
    /// ロックを取れない
    Acquire { path: String, error: String },
}

impl LockError {
    /// 表示言語を明示しての文言（#2365）。(バリアント, 言語) の網羅 match で、日本語は
    /// #2365 より前の固定文とバイト一致（`tests/issue1762_dispatch_error_lang.rs` が突き合わせる）
    pub fn text_in(&self, lang: tako_core::i18n::Lang) -> String {
        use tako_core::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self::CreateDir(e), Ja) => format!("ディレクトリの作成に失敗: {e}"),
            (Self::CreateDir(e), En) => format!("failed to create the directory: {e}"),
            (Self::Open { path, error }, Ja) => {
                format!("ロックファイルを開けない ({path}): {error}")
            }
            (Self::Open { path, error }, En) => {
                format!("cannot open the lock file ({path}): {error}")
            }
            (Self::Acquire { path, error }, Ja) => format!("ロックの取得に失敗 ({path}): {error}"),
            (Self::Acquire { path, error }, En) => {
                format!("failed to take the lock ({path}): {error}")
            }
        }
    }
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

/// tmp ファイル + rename によるアトミック書き込み。
/// rename は同一ファイルシステム内で原子的なので、並行プロセスの読み取りには
/// 「旧内容」か「新内容」しか見えない（空・書きかけが見える瞬間がない）。
///
/// tmp 名は **書き込み 1 回ごと**に固有にする（#1313）。pid までしか分けないと、
/// 同一プロセスの 2 スレッドが同じ tmp を共有し、A が rename したあとに B が
/// **本番ファイルになった同じ inode へ書き込む**（B のハンドルは rename に付いていく）。
/// 短い本文が長い本文の先頭を潰した「どちらでもない中身」が本番へ残り、B の rename は
/// 消えた tmp を探して失敗する。[`lock_exclusive`] を取ってから呼ぶ経路は flock が
/// 同一プロセスのスレッドも直列化するので無事だが、ロック無しで直接呼ぶ経路がある
/// （#638 が `shell_integration::write_state_file` で、#625 が `tmux-backend.conf` で
/// 閉じたのと同じ穴）
///
/// 断りの文は日本語（呼び手の多くが日本語の枠の文や persist.log へ載せる）。表示言語で返したい
/// 呼び手は [`atomic_write_typed`] で型のまま受ける（#2365）
pub fn atomic_write(path: &Path, content: &str) -> Result<(), String> {
    atomic_write_typed(path, content).map_err(|e| e.text_in(tako_core::i18n::Lang::Ja))
}

/// [`atomic_write`] の本体。断りを型で返す（文は [`WriteError::text_in`] で言語を選んで引く）
pub fn atomic_write_typed(path: &Path, content: &str) -> Result<(), WriteError> {
    atomic_write_in_window(path, content, &|| {})
}

/// 書き出しの本体（#1313 / #3046）。`window` は一時ファイルを書き終えて `sync_all` した後・rename の前に
/// 呼ぶ注入（本番は何もしない。[`write_data_file`] が A/B と窓の注入を渡す）
fn atomic_write_in_window(path: &Path, content: &str, window: &dyn Fn()) -> Result<(), WriteError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);

    let Some(parent) = path.parent() else {
        return Err(WriteError::NoParent(path.display().to_string()));
    };
    std::fs::create_dir_all(parent).map_err(|e| WriteError::CreateDir(e.to_string()))?;
    // pid でプロセス間の衝突を、連番で同一プロセス内の衝突を防ぐ
    // （同一ディレクトリ = 同一 FS なので rename できる）
    let tmp = sibling_with_suffix(
        path,
        &tmp_suffix(
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed),
            legacy_tmp_name(),
        ),
    );
    let write_result = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()
    })();
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(WriteError::TmpWrite {
            path: tmp.display().to_string(),
            error: e.to_string(),
        });
    }
    window();
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        WriteError::Rename {
            from: tmp.display().to_string(),
            to: path.display().to_string(),
            error: e.to_string(),
        }
    })
}

/// アトミック書き込み + 世代バックアップ。
/// 既存内容と同一なら何もしない（無変更の save でバックアップを回転させない）。
/// 断りの文は日本語（[`atomic_write`] と同じ。型のまま受けるのは [`atomic_write_with_backup_typed`]）
pub fn atomic_write_with_backup(path: &Path, content: &str) -> Result<(), String> {
    atomic_write_with_backup_typed(path, content).map_err(|e| e.text_in(tako_core::i18n::Lang::Ja))
}

/// [`atomic_write_with_backup`] の本体。断りを型で返す
pub fn atomic_write_with_backup_typed(path: &Path, content: &str) -> Result<(), WriteError> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == content {
            return Ok(());
        }
    }
    rotate_backups_typed(path)?;
    atomic_write_typed(path, content)
}

/// 書き出しの口（[`atomic_write`] / [`atomic_write_with_backup`] / [`rotate_backups`]）の断り（#2365）。
/// `error` は OS のエラー文（言語に依らずそのまま載せる）、パスは表記のまま埋める
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// 書き出し先に親ディレクトリが無い（`path` は書き出し先）
    NoParent(String),
    /// 親ディレクトリを作れない
    CreateDir(String),
    /// 一時ファイルへ書けない（`path` は一時ファイル）
    TmpWrite { path: String, error: String },
    /// 一時ファイルを書き出し先へ rename できない
    Rename {
        from: String,
        to: String,
        error: String,
    },
    /// 世代バックアップを 1 世代繰り下げられない（`path` は繰り下げ元）
    BackupShift { path: String, error: String },
    /// 本体を `.bak.1` へ複製できない（`path` は本体）
    BackupCreate { path: String, error: String },
}

impl WriteError {
    /// 表示言語を明示しての文言（#2365）。(バリアント, 言語) の網羅 match で、日本語は
    /// #2365 より前の固定文とバイト一致（`tests/issue1762_dispatch_error_lang.rs` が突き合わせる）
    pub fn text_in(&self, lang: tako_core::i18n::Lang) -> String {
        use tako_core::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self::NoParent(path), Ja) => format!("親ディレクトリがない: {path}"),
            (Self::NoParent(path), En) => format!("there is no parent directory: {path}"),
            (Self::CreateDir(e), Ja) => format!("ディレクトリの作成に失敗: {e}"),
            (Self::CreateDir(e), En) => format!("failed to create the directory: {e}"),
            (Self::TmpWrite { path, error }, Ja) => {
                format!("一時ファイルの書き込みに失敗 ({path}): {error}")
            }
            (Self::TmpWrite { path, error }, En) => {
                format!("failed to write the temporary file ({path}): {error}")
            }
            (Self::Rename { from, to, error }, Ja) => {
                format!("rename に失敗 ({from} → {to}): {error}")
            }
            (Self::Rename { from, to, error }, En) => {
                format!("failed to rename ({from} → {to}): {error}")
            }
            (Self::BackupShift { path, error }, Ja) => {
                format!("バックアップの繰り下げに失敗 ({path}): {error}")
            }
            (Self::BackupShift { path, error }, En) => {
                format!("failed to shift the backup ({path}): {error}")
            }
            (Self::BackupCreate { path, error }, Ja) => {
                format!("バックアップの作成に失敗 ({path}): {error}")
            }
            (Self::BackupCreate { path, error }, En) => {
                format!("failed to create the backup ({path}): {error}")
            }
        }
    }
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

impl WriteError {
    /// OS のエラー文だけを `io::Error` に包む（#3046）。`io::Error` を返してきた口（settings.json / layout.json /
    /// recent.json / remote/shortcuts.json）が、共通の書き手へ寄せた後も修正前（素の `io::Error` = 言語に依らない
    /// OS の文）と同じ文を返すのに使う（枠の文は呼び手が表示言語で付ける）
    pub fn into_os_io_error(self) -> std::io::Error {
        match self {
            Self::NoParent(_) => std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                self.text_in(tako_core::i18n::Lang::Ja),
            ),
            Self::CreateDir(error)
            | Self::TmpWrite { error, .. }
            | Self::Rename { error, .. }
            | Self::BackupShift { error, .. }
            | Self::BackupCreate { error, .. } => std::io::Error::other(error),
        }
    }
}

/// バックアップパス（`projects.yaml` → `projects.yaml.bak.<generation>`）
pub fn backup_path(path: &Path, generation: u32) -> PathBuf {
    sibling_with_suffix(path, &format!(".bak.{generation}"))
}

/// 既存ファイルを `.bak.1` へ複製し、既存バックアップを 1 世代ずつ繰り下げる。
/// 本体 → `.bak.1` は rename ではなく copy を使う（rename だと本体が一瞬消え、
/// 並行プロセスの load が「ファイル不在 = 0 件」と誤読する窓を作るため）。
/// `atomic_write_with_backup` は毎書き込みで回すが、呼び出し側が独自条件で
/// 世代を残したい場合（layout.json の縮退保存ガード。#177）は単体でも使える。
/// 断りの文は日本語（型のまま受けるのは [`rotate_backups_typed`]）
pub fn rotate_backups(path: &Path) -> Result<(), String> {
    rotate_backups_typed(path).map_err(|e| e.text_in(tako_core::i18n::Lang::Ja))
}

/// [`rotate_backups`] の本体。断りを型で返す
pub fn rotate_backups_typed(path: &Path) -> Result<(), WriteError> {
    if !path.is_file() {
        return Ok(());
    }
    for generation in (1..BACKUP_GENERATIONS).rev() {
        let from = backup_path(path, generation);
        if from.is_file() {
            let to = backup_path(path, generation + 1);
            std::fs::rename(&from, &to).map_err(|e| WriteError::BackupShift {
                path: from.display().to_string(),
                error: e.to_string(),
            })?;
        }
    }
    std::fs::copy(path, backup_path(path, 1)).map_err(|e| WriteError::BackupCreate {
        path: path.display().to_string(),
        error: e.to_string(),
    })?;
    Ok(())
}

/// データディレクトリを解決できない（#2365）。置き場の口（settings / discovery / layout）が
/// `io::Error` に包んで返す断りの印で、文は [`crate::Reason::DataDirUnresolved`] の日英の対を引く。
///
/// `Display`（= `io::Error` の表示）は**日本語のまま**: 呼び手の多くは persist.log・起動時の警告
/// （診断ログは日本語。FR-2.42.21）か日本語の枠の文へ載せるので、#2365 より前とバイト一致させる。
/// 利用者へ返す断りは [`IoCause::of`] で取り出して表示言語で引く
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataDirUnresolved;

impl DataDirUnresolved {
    /// この印を包んだ `io::Error`（種類は #2365 より前と同じ `Unsupported`）
    pub fn io_error(self) -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::Unsupported, self)
    }
}

impl std::fmt::Display for DataDirUnresolved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::Reason::DataDirUnresolved.text_in(tako_core::i18n::Lang::Ja))
    }
}

impl std::error::Error for DataDirUnresolved {}

/// 置き場の口が返した `io::Error` の中身を、表示言語で文にできる形で持つ（#2365）。
/// 断りの枠（`Reason::SaveSettingsFailed` ほか）が表示言語に従うとき、中身もこれで同じ言語にそろえる
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IoCause {
    /// [`DataDirUnresolved`]
    DataDirUnresolved,
    /// それ以外（OS のエラー文など。言語に依らずそのまま載せる）
    Other(String),
}

impl IoCause {
    /// `io::Error` から取り出す（[`DataDirUnresolved`] を包んだものだけを見分ける）
    pub fn of(e: &std::io::Error) -> Self {
        match e
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<DataDirUnresolved>())
        {
            Some(_) => Self::DataDirUnresolved,
            None => Self::Other(e.to_string()),
        }
    }

    /// 表示言語を明示しての文言
    pub fn text_in(&self, lang: tako_core::i18n::Lang) -> String {
        match self {
            Self::DataDirUnresolved => crate::Reason::DataDirUnresolved.text_in(lang),
            Self::Other(text) => text.clone(),
        }
    }
}

impl std::fmt::Display for IoCause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

/// tmp ファイルの suffix。`seq` が書き込み 1 回ごとに進むので、同一プロセス内で
/// 並行に書いても tmp を奪い合わない。`legacy` は #1313 の A/B（修正前の pid 止まり）。
///
/// **`.tmp.` を含む形は変えない**。共有カタログ（[`crate::config_share`]）が
/// `contains(".tmp.")` で派生ファイルを共有対象から外しているため
fn tmp_suffix(pid: u32, seq: u64, legacy: bool) -> String {
    if legacy {
        return format!(".tmp.{pid}");
    }
    format!(".tmp.{pid}.{seq}")
}

/// #1313 の A/B。`TAKO_1313_LEGACY=1` で**同一バイナリのまま**修正前の tmp 名へ戻す
fn legacy_tmp_name() -> bool {
    std::env::var_os("TAKO_1313_LEGACY").is_some_and(|v| !v.is_empty())
}

/// `path` と同じディレクトリの「ファイル名 + suffix」のパスを作る
fn sibling_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

// ------------------------------------------- tako 自身のデータファイル（#3046）

/// #3046 の A/B。`TAKO_3046_LEGACY=1` で、settings.json / layout.json / recent.json /
/// remote/shortcuts.json の書き手を修正前の書き方（[`LegacyShape`] の形・fsync なし・錠なし）へ戻す。
/// **検証プロセスでだけ読む**（`tako_core::paths::is_verification_process`。本番の GUI は env があっても修正後のまま）
pub const DATA_FILE_LEGACY_ENV: &str = "TAKO_3046_LEGACY";

/// #3046 の窓を広げる注入（ミリ秒）。一時ファイルを書き終えた後・置き換える前でこの時間だけ止まる
/// （read-modify-write の口は錠を持ったまま止まる）。**検証プロセスでだけ読む**
pub const DATA_FILE_WINDOW_ENV: &str = "TAKO_3046_WINDOW_MS";

/// データファイルの read-modify-write の錠（`<path>.lock`）を待つ上限（#3046）。
///
/// 錠を持つのは tako のプロセス（GUI のスレッド・CLI・remote daemon・`tako migrate`）が読んで書く間だけで、
/// 長くても書き出しの `sync_all` の分（数 ms〜数十 ms）。GUI の UI スレッドからも取るので、錠を持ったまま
/// 止まったプロセス（SIGSTOP など）に付き合って無期限に止まらないよう上限を置く。超えたら
/// [`lock_data_file`] が persist.log へ 1 行残して錠なしで進む（= 修正前と同じ書き方で、それより悪くはしない）
pub const DATA_FILE_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// 修正前の書き方の形（[`DATA_FILE_LEGACY_ENV`] の旧アームだけが使う）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyShape {
    /// 拡張子を `json.tmp` に替えた**固定の名前**へ書いて rename（settings.json / layout.json）
    FixedTmp,
    /// 本体へ直に `std::fs::write`（切り詰めてから書く。recent.json / remote/shortcuts.json）
    Direct,
}

/// [`write_data_file`] / [`lock_data_file`] の書き方（A/B と注入）。本番は [`DataFileWrite::from_env`]
#[derive(Default)]
pub struct DataFileWrite<'a> {
    /// 修正前の書き方（[`DATA_FILE_LEGACY_ENV`]）
    pub legacy: bool,
    /// 窓で止まる時間（[`DATA_FILE_WINDOW_ENV`]）
    pub delay: Option<std::time::Duration>,
    /// 窓で呼ぶ注入（テストが「別の書き手」を差し込む口）
    pub hook: Option<&'a (dyn Fn() + Sync)>,
}

impl DataFileWrite<'static> {
    /// env から決める（検証プロセスでだけ読む。本番は既定 = 修正後・注入なし）
    pub fn from_env() -> Self {
        if !tako_core::paths::is_verification_process() {
            return Self::default();
        }
        Self {
            legacy: std::env::var_os(DATA_FILE_LEGACY_ENV).is_some_and(|v| !v.is_empty()),
            delay: std::env::var(DATA_FILE_WINDOW_ENV)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|ms| *ms > 0)
                .map(std::time::Duration::from_millis),
            hook: None,
        }
    }
}

impl DataFileWrite<'_> {
    /// 窓（一時ファイルを書き終えた後・置き換える前）
    fn window(&self) {
        if let Some(delay) = self.delay {
            std::thread::sleep(delay);
        }
        if let Some(hook) = self.hook {
            hook();
        }
    }
}

/// tako 自身のデータファイル（settings.json / layout.json / recent.json / remote/shortcuts.json）を
/// 丸ごと書き出す口（#3046）。書き方は [`atomic_write`] と同じ 1 実装（書き込みごとに固有の tmp 名・
/// `sync_all` してから rename）で、A/B の旧アーム（`legacy`）だけが `shape` の形で書く。
///
/// 読んで変えて書く呼び手は、この前に [`lock_data_file`] を取ってから読む（読む口は各モジュールの
/// `mutate` 系。番犬 `crates/tako-control/tests/issue3046_data_file_writer_watchdog.rs`）
pub fn write_data_file(
    path: &Path,
    content: &str,
    shape: LegacyShape,
    w: &DataFileWrite<'_>,
) -> Result<(), WriteError> {
    if w.legacy {
        return write_data_file_legacy(path, content, shape, w);
    }
    atomic_write_in_window(path, content, &|| w.window())
}

/// #3046 より前の書き方（A/B の旧アーム）。fsync も錠もない
fn write_data_file_legacy(
    path: &Path,
    content: &str,
    shape: LegacyShape,
    w: &DataFileWrite<'_>,
) -> Result<(), WriteError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| WriteError::CreateDir(e.to_string()))?;
    }
    match shape {
        LegacyShape::FixedTmp => {
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, content).map_err(|e| WriteError::TmpWrite {
                path: tmp.display().to_string(),
                error: e.to_string(),
            })?;
            w.window();
            std::fs::rename(&tmp, path).map_err(|e| WriteError::Rename {
                from: tmp.display().to_string(),
                to: path.display().to_string(),
                error: e.to_string(),
            })
        }
        LegacyShape::Direct => {
            w.window();
            std::fs::write(path, content).map_err(|e| WriteError::TmpWrite {
                path: path.display().to_string(),
                error: e.to_string(),
            })
        }
    }
}

/// データファイルの read-modify-write の錠（#3046）。`<path>.lock` の flock を [`DATA_FILE_LOCK_WAIT`] まで待つ。
/// GUI と CLI・remote daemon・`tako migrate` のどれが読んで書いても直列になる（flock は同じプロセスの
/// 別スレッドも直列にする）。取れなければ（上限を超えた・錠のファイルを作れない）理由を persist.log へ
/// 1 行残し、錠なしで進む。A/B の旧アームは取らない。
///
/// **錠の内側で同じファイルの錠を取り直さない**（同じスレッドでも別の open になるので、上限まで待ってしまう）
pub fn lock_data_file(path: &Path, w: &DataFileWrite<'_>) -> Option<ConfigLock> {
    tmp3213_enter(path);
    if w.legacy || tmp3213_no_lock() {
        return None;
    }
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    match lock_exclusive_within(path, DATA_FILE_LOCK_WAIT) {
        Ok(Some(lock)) => Some(lock),
        Ok(None) => {
            crate::diag::persist_log(&format!(
                "{file} の錠を {} ms で取れないので錠なしで書く（#3046）: {}",
                DATA_FILE_LOCK_WAIT.as_millis(),
                path.display()
            ));
            None
        }
        Err(e) => {
            crate::diag::persist_log(&format!(
                "{file} の錠を取れないので錠なしで書く（#3046）: {}",
                e.text_in(tako_core::i18n::Lang::Ja)
            ));
            None
        }
    }
}

// ------------------------------------------- 利用者のエージェントの設定ファイル（#3045）

/// #3045 の A/B。`TAKO_3045_LEGACY=1` で修正前の書き方（固定の tmp 名・錠なし・fsync なし・
/// mode は umask まかせ・読み直しなし）へ戻す。**検証プロセスでだけ読む**
/// （`tako_core::paths::is_verification_process`。本番の GUI は env があっても修正後のまま）
pub const AGENT_CONFIG_LEGACY_ENV: &str = "TAKO_3045_LEGACY";

/// #3045 の窓を広げる注入（ミリ秒）。一時ファイルを書き終えた後・置き換える前（修正後は読み直しの前）で
/// この時間だけ止まる。**検証プロセスでだけ読む**
pub const AGENT_CONFIG_WINDOW_ENV: &str = "TAKO_3045_WINDOW_MS";

/// 読み直しで他の書き手（claude / codex / agy 本体・別の tako のプロセス）の書き換えを見つけたときに、
/// 読み直した中身から組み直す回数の上限。超えたら**何も書かずに**断る（相手の書き込みを消さない）
pub const AGENT_CONFIG_ATTEMPTS: u32 = 5;

/// 修正前の固定の tmp 名（`.claude.json.tako-tmp` / `config.toml.tako-tmp` / `settings.json.tako-tmp`）。
/// A/B の旧アームだけが使う
const LEGACY_AGENT_TMP_SUFFIX: &str = ".tako-tmp";

/// [`update_agent_config_with`] の書き方（A/B と注入）。本番は [`AgentConfigWrite::from_env`]
#[derive(Default)]
pub struct AgentConfigWrite<'a> {
    /// 修正前の書き方（[`AGENT_CONFIG_LEGACY_ENV`]）
    pub legacy: bool,
    /// 窓で止まる時間（[`AGENT_CONFIG_WINDOW_ENV`]）
    pub delay: Option<std::time::Duration>,
    /// 窓で呼ぶ注入（テストが「別の書き手」を差し込む口）
    pub hook: Option<&'a (dyn Fn() + Sync)>,
}

impl AgentConfigWrite<'static> {
    /// env から決める（検証プロセスでだけ読む。本番は既定 = 修正後・注入なし）
    pub fn from_env() -> Self {
        if !tako_core::paths::is_verification_process() {
            return Self::default();
        }
        Self {
            legacy: std::env::var_os(AGENT_CONFIG_LEGACY_ENV).is_some_and(|v| !v.is_empty()),
            delay: std::env::var(AGENT_CONFIG_WINDOW_ENV)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|ms| *ms > 0)
                .map(std::time::Duration::from_millis),
            hook: None,
        }
    }
}

impl AgentConfigWrite<'_> {
    /// 窓（一時ファイルを書き終えた後・置き換える前）
    fn window(&self) {
        if let Some(delay) = self.delay {
            std::thread::sleep(delay);
        }
        if let Some(hook) = self.hook {
            hook();
        }
    }
}

/// [`update_agent_config`] の断り。`E` は呼び手の組み立て（`edit`）の断り。
/// 文は呼び手が自分の理由の型へ写して引く（`orchestrator::agent::TrustWriteError::from_config_write`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentConfigError<E> {
    /// 呼び手の組み立ての断り（解釈できない・形が違う・直列化できない）
    Edit(E),
    /// 元のファイルを読めない（無いのは断りではない = `None` を渡す）
    Read(String),
    /// 一時ファイルを作れない・書けない・同期できない（`tmp` は一時ファイル）
    TmpWrite { tmp: String, error: String },
    /// 一時ファイルで置き換えられない
    Rename(String),
    /// 読み直すたびに他の書き手が書き換えていた（`attempts` 回組み直して諦めた = 何も書いていない）
    Contended { attempts: u32 },
}

/// 利用者のエージェントの設定ファイルを read-modify-write で書き換える（#3045）。
///
/// `edit` は今の中身（無ければ `None`）を受け、書く中身を `Some` で、書かなくてよい（既に済んでいる）
/// なら `None` を返す。読み直しで組み直すときにもう一度呼ぶので、副作用を持たせない。
/// 戻り値は書いたか（`false` = 既に済んでいて触らなかった）。
///
/// - **一時ファイルの名前は書き込みごとに固有**（`<名前>.tako.tmp.<pid>.<連番>`）。#3045 より前は
///   `<名前>.tako-tmp` に固定で、同じファイルへ 2 本が同時に書くと同じ tmp を `O_TRUNC` で開き合い、
///   「どちらでもない中身」が置かれるか、後から rename する方が ENOENT で落ちた（#1313 と同じ形）
/// - **置き換える前に `sync_all`**。電源断の直後に設定ファイルが 0 バイトや古い中身になる窓を閉じる
/// - **元のファイルの permissions を引き継ぐ**。中身を書く前に一時ファイルへ当てる。元が無ければ
///   本人だけ（境界 B32 `platform::private_file::create_new` = unix は 0600）。#3045 より前は
///   `std::fs::write` の 0644（umask 022）がそのまま本体になり、0600 の `config.toml` が広がっていた
/// - **tako の中の並行はパスごとの錠で直列化**する（spawn の記録の段は GPUI の背景スレッドプールで
///   並んで走る）。claude 本体の錠には乗らない（使うかが未確認で、`.claude.json.lock` のような名前は
///   本体と衝突しうる）
/// - **置き換える直前に読み直し**、読んだ時から変わっていたら（claude 本体が書いた）一時ファイルを捨てて
///   読み直した中身から組み直す（[`AGENT_CONFIG_ATTEMPTS`] 回まで）。lost update の窓を
///   「読み直し → rename」の間だけへ縮める
/// - **`path` が symlink なら辿った先を置き換える**（#3061）。利用者が dotfiles で張った symlink
///   （`~/.claude/settings.json` → `~/dotfiles/...` ほか）を実体のファイルで置き換えない。一時ファイルは
///   辿った先の隣に作るので、rename は同じファイルシステムの中で済む
pub fn update_agent_config<E>(
    path: &Path,
    edit: impl FnMut(Option<&str>) -> Result<Option<String>, E>,
) -> Result<bool, AgentConfigError<E>> {
    update_agent_config_with(path, &AgentConfigWrite::from_env(), edit)
}

/// [`update_agent_config`] の書き方を引数で受ける版（テストが A/B の腕と注入を渡す口）
pub fn update_agent_config_with<E>(
    path: &Path,
    w: &AgentConfigWrite<'_>,
    mut edit: impl FnMut(Option<&str>) -> Result<Option<String>, E>,
) -> Result<bool, AgentConfigError<E>> {
    tmp3213_enter(path);
    if w.legacy {
        return update_agent_config_legacy(path, w, edit);
    }
    // symlink は辿った先を書く（#3061。修正前の `fs::write` の直書きと同じく利用者の symlink を保つ）
    let target = follow_symlinks(path);
    let path = target.as_path();
    let lock = agent_config_lock(path);
    #[cfg(test)]
    if !tmp3213_no_lock() && agent_config_testing::is_locked(&lock) {
        agent_config_testing::note_lock_wait(path);
    }
    let _held = (!tmp3213_no_lock()).then(|| {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    });
    for _ in 0..AGENT_CONFIG_ATTEMPTS {
        let before = read_agent_config(path)?;
        let Some(content) = edit(before.as_deref()).map_err(AgentConfigError::Edit)? else {
            return Ok(false);
        };
        // 元の permissions は中身と同じ時点で読む（無ければ本人だけで作る）
        let perms = before
            .as_ref()
            .and_then(|_| std::fs::metadata(path).ok())
            .map(|m| m.permissions());
        let tmp = write_agent_config_tmp(path, &content, perms)?;
        w.window();
        let now = match read_agent_config(path) {
            Ok(now) => now,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        };
        if now != before {
            // 読んだ後に他の書き手が書いた = この中身で置き換えるとその書き込みが消える
            let _ = std::fs::remove_file(&tmp);
            continue;
        }
        return std::fs::rename(&tmp, path).map(|()| true).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            AgentConfigError::Rename(e.to_string())
        });
    }
    Err(AgentConfigError::Contended {
        attempts: AGENT_CONFIG_ATTEMPTS,
    })
}

/// 注入（#3213・使い捨て）: 同じパスへ 2 本目に来た書き手を、入り口で `TMP3213_DELAY_MS` だけ遅らせる
fn tmp3213_enter(path: &Path) {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static SEEN: Mutex<Option<HashMap<PathBuf, u32>>> = Mutex::new(None);
    let Some(ms) = std::env::var("TMP3213_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    else {
        return;
    };
    let second = {
        let mut seen = SEEN.lock().unwrap();
        let n = seen
            .get_or_insert_with(HashMap::new)
            .entry(path.to_path_buf())
            .or_insert(0);
        *n += 1;
        *n == 2
    };
    if second {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// 注入（#3213・使い捨て）: 錠を外す
fn tmp3213_no_lock() -> bool {
    std::env::var_os("TMP3213_NO_LOCK").is_some()
}

/// #3045 より前の書き方（A/B の旧アーム）。固定の tmp 名へ `std::fs::write` して rename するだけ
fn update_agent_config_legacy<E>(
    path: &Path,
    w: &AgentConfigWrite<'_>,
    mut edit: impl FnMut(Option<&str>) -> Result<Option<String>, E>,
) -> Result<bool, AgentConfigError<E>> {
    let before = read_agent_config(path)?;
    let Some(content) = edit(before.as_deref()).map_err(AgentConfigError::Edit)? else {
        return Ok(false);
    };
    let tmp = sibling_with_suffix(path, LEGACY_AGENT_TMP_SUFFIX);
    std::fs::write(&tmp, content).map_err(|e| AgentConfigError::TmpWrite {
        tmp: tmp.display().to_string(),
        error: e.to_string(),
    })?;
    w.window();
    std::fs::rename(&tmp, path)
        .map(|()| true)
        .map_err(|e| AgentConfigError::Rename(e.to_string()))
}

/// symlink を辿った先のパス（symlink でなければ `path` のまま = 正規化しない）。
/// 辿った先が無い（壊れた symlink）ときもその先を返す（修正前の `fs::write` と同じく先を作る）。
/// 輪になった symlink は [`SYMLINK_HOPS`] 回で打ち切り、その時点のパスを返す（読みの段が断る）
fn follow_symlinks(path: &Path) -> PathBuf {
    let mut cur = path.to_path_buf();
    for _ in 0..SYMLINK_HOPS {
        let is_link = std::fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink());
        if !is_link {
            break;
        }
        let Ok(next) = std::fs::read_link(&cur) else {
            break;
        };
        cur = match cur.parent() {
            Some(dir) if next.is_relative() => dir.join(next),
            _ => next,
        };
    }
    cur
}

/// [`follow_symlinks`] が辿る段数の上限（Linux の `MAXSYMLINKS` = 40 と同じ）
const SYMLINK_HOPS: u32 = 40;

// ------------------------------------------- MCP の登録の書き手（#3061）

/// #3061 の A/B。`TAKO_3061_LEGACY=1` で MCP の登録の書き手（codex の `config.toml` へ `env_vars` を足す・
/// claude の CLI が無いときの `.claude.json` / `.mcp.json` の直書き・旧 `~/.claude/settings.json` の掃除）を
/// 修正前の直書き（読む → 組み立て → `std::fs::write` でその場を切り詰めて書く。錠・tmp・fsync・読み直し
/// なし）へ戻す。**検証プロセスでだけ読む**（本番の GUI は env があっても修正後のまま）
pub const MCP_WRITE_LEGACY_ENV: &str = "TAKO_3061_LEGACY";

/// [`MCP_WRITE_LEGACY_ENV`] を読む（検証プロセスでだけ。本番は常に `false`）
pub fn mcp_write_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && std::env::var_os(MCP_WRITE_LEGACY_ENV).is_some_and(|v| !v.is_empty())
}

/// MCP の登録の書き手（#3061）の入口。`legacy` が偽なら [`update_agent_config_with`]
/// （事前信頼と同じ 1 実装）、真なら #3061 より前の直書き（A/B の旧アーム）。
///
/// 呼び手は `AgentConfigWrite::from_env()` と [`mcp_write_legacy`] を渡す。テストは腕と注入を渡す。
/// 旧アームも `w` の窓（読んだ後・書く前）を通るので、同じ注入で修正前の落ち方（lost update）を再現できる。
/// `tako setup undo` が MCP 登録と指示ファイルの同期ブロックを外す書き込み（`setup_undo::rewrite`。#3065）も
/// この入口を通る（旧アームの腕は `setup_undo` の `TAKO_3065_LEGACY`。修正前の形が同じ直書きなので旧アームを共有する）
pub fn update_mcp_config_with<E>(
    path: &Path,
    w: &AgentConfigWrite<'_>,
    legacy: bool,
    edit: impl FnMut(Option<&str>) -> Result<Option<String>, E>,
) -> Result<bool, AgentConfigError<E>> {
    if legacy {
        return update_mcp_config_direct_legacy(path, w, edit);
    }
    update_agent_config_with(path, w, edit)
}

/// #3061 より前の MCP の登録の書き方（A/B の旧アーム）。読む → 組み立て → `std::fs::write`
/// （`O_TRUNC` でその場を切り詰めて書く = 途中で失敗すると空か途中までの設定が残る）
fn update_mcp_config_direct_legacy<E>(
    path: &Path,
    w: &AgentConfigWrite<'_>,
    mut edit: impl FnMut(Option<&str>) -> Result<Option<String>, E>,
) -> Result<bool, AgentConfigError<E>> {
    tmp3213_enter(path);
    let before = read_agent_config(path)?;
    let Some(content) = edit(before.as_deref()).map_err(AgentConfigError::Edit)? else {
        return Ok(false);
    };
    w.window();
    std::fs::write(path, content)
        .map(|()| true)
        .map_err(|e| AgentConfigError::TmpWrite {
            tmp: path.display().to_string(),
            error: e.to_string(),
        })
}

/// 今の中身（無ければ `None`）
fn read_agent_config<E>(path: &Path) -> Result<Option<String>, AgentConfigError<E>> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(AgentConfigError::Read(e.to_string())),
    }
}

/// 書き込みごとに固有の一時ファイルへ書いて `sync_all` まで済ませ、そのパスを返す。
/// `perms` は元のファイルの permissions（中身を書く前に当てる）。`None` は本人だけで作る
fn write_agent_config_tmp<E>(
    path: &Path,
    content: &str,
    perms: Option<std::fs::Permissions>,
) -> Result<PathBuf, AgentConfigError<E>> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    /// 落ちたプロセスの残した同じ名前（pid の再利用）に当たったら次の連番で作り直す回数
    const NAME_TRIES: u32 = 4;

    let mut tries = 0;
    let (tmp, mut file) = loop {
        tries += 1;
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = sibling_with_suffix(
            path,
            &format!(".tako{}", tmp_suffix(std::process::id(), seq, false)),
        );
        let opened = match &perms {
            Some(_) => OpenOptions::new().write(true).create_new(true).open(&tmp),
            None => tako_core::platform::private_file::create_new(&tmp),
        };
        match opened {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < NAME_TRIES => {}
            Err(e) => {
                return Err(AgentConfigError::TmpWrite {
                    tmp: tmp.display().to_string(),
                    error: e.to_string(),
                })
            }
        }
    };
    let written = (|| -> std::io::Result<()> {
        if let Some(perms) = perms {
            file.set_permissions(perms)?;
        }
        file.write_all(content.as_bytes())?;
        file.sync_all()
    })();
    drop(file);
    match written {
        Ok(()) => Ok(tmp),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(AgentConfigError::TmpWrite {
                tmp: tmp.display().to_string(),
                error: e.to_string(),
            })
        }
    }
}

/// パスごとの錠（tako の中の書き手どうしを直列化する。鍵は絶対パス）
fn agent_config_lock(path: &Path) -> std::sync::Arc<std::sync::Mutex<()>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let key = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut locks = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(locks.entry(key).or_default())
}

/// #3045 のテストの共有部品（claude / codex / agy の書き手のテストも使う）
#[cfg(test)]
pub(crate) mod agent_config_testing {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, TryLockError};
    use std::time::{Duration, Instant};

    /// 書く前に、書き先が一時ディレクトリの中（砂場）にあることを確かめる。
    /// 本物の `~/.claude.json`・`~/.claude/`・`~/.codex/`・agy の設定へは絶対に書かない
    pub(crate) fn assert_sandboxed(path: &Path) {
        assert!(
            path.starts_with(std::env::temp_dir()),
            "#3045 のテストが砂場の外へ書こうとしている: {}",
            path.display()
        );
    }

    /// 書き手の一時ファイル（修正後の `.tako.tmp.` / 修正前の `.tako-tmp`）が残っていないこと
    pub(crate) fn assert_no_tmp(dir: &Path) {
        let left: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tako.tmp.") || n.contains(".tako-tmp"))
            .collect();
        assert!(left.is_empty(), "一時ファイルが残った: {left:?}");
    }

    /// 窓で相手の状態を待つ上限（#3213）。通る回は相手の状態が揃った時点で抜けるので、この長さは待たない。
    /// 達したら「相手が来ない」として落とす（待ち切れなかった窓を通ったことにしない）
    const PARTNER_LIMIT: Duration = Duration::from_secs(30);

    /// `done` になるまで待つ。[`PARTNER_LIMIT`] に達したら `what` を出して落ちる
    fn wait_for_partner(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + PARTNER_LIMIT;
        while !done() {
            if Instant::now() >= deadline {
                panic!("{what}（{PARTNER_LIMIT:?} 待った）");
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// 書き手が錠で待たされたことのあるパス（#3213）。置き場は [`ScratchDir`](tako_core::test_residue::ScratchDir)
    /// ごとに別なので消さない
    static LOCK_WAITS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

    /// 書き手が `path` の錠で待たされた（錠を待つ側が呼ぶ印。テストのビルドだけ）
    pub(crate) fn note_lock_wait(path: &Path) {
        LOCK_WAITS.lock().unwrap().insert(path.to_path_buf());
    }

    /// 誰かが今 `lock` を持っているか（自分のスレッドが持っているときも真）
    pub(crate) fn is_locked(lock: &Mutex<()>) -> bool {
        matches!(lock.try_lock(), Err(TryLockError::WouldBlock))
    }

    /// 修正後の書き手が、読む前から置き換えるまで持つ錠
    #[derive(Clone, Copy, Debug)]
    pub(crate) enum WriterLock {
        /// 利用者のエージェントの設定ファイル（パスごとの `Mutex`）
        AgentConfig,
        /// tako 自身のデータファイル（`<path>.lock` の flock）
        DataFile,
    }

    impl WriterLock {
        /// 誰かが今 `path` の錠を持っているか
        fn is_held(self, path: &Path) -> bool {
            match self {
                Self::AgentConfig => is_locked(&super::agent_config_lock(path)),
                Self::DataFile => matches!(
                    super::open_lock_file(path).unwrap().1.try_lock(),
                    Err(std::fs::TryLockError::WouldBlock)
                ),
            }
        }

        /// 錠を持って窓に入った書き手が、相手が同じ錠で待たされるまで待つ（#3213）。
        ///
        /// 待たされたのを見てから進むので、相手の読みは必ずこの書き手の置き換えより後になる
        /// （錠の外で読む形へ戻ると、相手は古い中身を持って待つので片方の書き込みが消える）
        fn wait_until_partner_blocks(self, path: &Path, held: bool) {
            assert!(
                held,
                "{self:?}: 修正後の腕なのに錠を持たずに窓へ入った: {}",
                path.display()
            );
            wait_for_partner("相手の書き手が錠を待ちに来ない", || {
                LOCK_WAITS.lock().unwrap().contains(path)
            });
        }
    }

    /// 2 本の書き手を窓（一時ファイルを書いた後・置き換える前）で出会わせる注入。先に窓へ入った 1 本が、
    /// 時間ではなく相手の状態を待つ（#3213）。修正前の腕（`legacy`。錠が無い）は相手も窓に着くまで、
    /// 修正後の腕は相手が錠で待たされるまで
    pub(crate) struct Rendezvous {
        path: PathBuf,
        lock: WriterLock,
        legacy: bool,
        arrived: Mutex<u32>,
    }

    impl Rendezvous {
        pub(crate) fn new(path: &Path, lock: WriterLock, legacy: bool) -> Self {
            Self {
                path: path.to_path_buf(),
                lock,
                legacy,
                arrived: Mutex::new(0),
            }
        }

        pub(crate) fn meet(&self) {
            let held = {
                let mut n = self.arrived.lock().unwrap();
                *n += 1;
                if *n > 1 {
                    return;
                }
                // 錠を見るのは 1 本目だけ（見るために一瞬取るので、2 本で見ると互いを「持っている」と読む）
                !self.legacy && self.lock.is_held(&self.path)
            };
            if self.legacy {
                wait_for_partner("相手の書き手が窓に来ない", || {
                    *self.arrived.lock().unwrap() > 1
                });
            } else {
                self.lock.wait_until_partner_blocks(&self.path, held);
            }
        }
    }

    /// 置き場を読み取り専用（0500）にし、抜けるときに 0700 へ戻す（#3061。`ScratchDir` が消せるように）
    #[cfg(unix)]
    pub(crate) fn readonly_dir(dir: &Path) -> ReadonlyDir {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        ReadonlyDir(dir.to_path_buf())
    }

    /// [`readonly_dir`] の戻し役
    #[cfg(unix)]
    pub(crate) struct ReadonlyDir(PathBuf);

    #[cfg(unix)]
    impl Drop for ReadonlyDir {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
        }
    }

    /// 窓に割り込む別の書き手（#3061）
    #[derive(Clone, Copy, Debug)]
    pub(crate) enum OtherWriter {
        /// 同じプロセスの別スレッドの共通の書き手（事前信頼の `ensure_codex_trusted_at` /
        /// `write_claude_json` と同じ口 = 修正後はパスごとの錠で直列化される）
        Thread,
        /// 別のプロセス（claude / codex 本体・別の tako のプロセス）の書き込み（錠に乗らない。
        /// 修正後は置き換える直前の読み直しで見つける）
        Process,
    }

    /// #3061 の注入: `run_writer(hook)` が窓（読んだ後・書く前）に入ったところで、`other` の書き手が
    /// `other_edit` で鍵を足す。`run_writer` は窓で `hook` を呼ぶ書き手（MCP の登録の書き手）を走らせる。
    /// `legacy` は `run_writer` が修正前の腕（錠なしの直書き）か。
    ///
    /// `Thread` は別スレッドから修正後の共通の書き手で足す。書き手は相手の状態を見てから窓を出る（#3213。
    /// 時間では待たない）。修正前の腕は相手が書き終えるまで待ち、それを古い中身で上書きする。修正後の腕は
    /// 相手が錠で待たされるまで待ち、相手は錠が空いてから読み直して足す。
    /// `Process` は窓の中で 1 回だけ素の `std::fs::write` で足す
    pub(crate) fn race_in_window<R>(
        path: &Path,
        other: OtherWriter,
        legacy: bool,
        other_edit: impl Fn(Option<&str>) -> Option<String> + Sync,
        run_writer: impl FnOnce(&(dyn Fn() + Sync)) -> R,
    ) -> R {
        assert_sandboxed(path);
        let fired = AtomicBool::new(false);
        match other {
            OtherWriter::Process => {
                let hook = || {
                    if fired.swap(true, Ordering::SeqCst) {
                        return;
                    }
                    let now = std::fs::read_to_string(path).ok();
                    if let Some(next) = other_edit(now.as_deref()) {
                        std::fs::write(path, next).unwrap();
                    }
                };
                run_writer(&hook)
            }
            OtherWriter::Thread => {
                let in_window = AtomicBool::new(false);
                let other_done = AtomicBool::new(false);
                std::thread::scope(|s| {
                    let other_thread = s.spawn(|| {
                        wait_for_partner("書き手が窓に来ない", || {
                            in_window.load(Ordering::SeqCst)
                        });
                        let w = super::AgentConfigWrite::default();
                        let r = super::update_agent_config_with(path, &w, |text| {
                            Ok::<_, ()>(other_edit(text))
                        });
                        other_done.store(true, Ordering::SeqCst);
                        r
                    });
                    let hook = || {
                        if fired.swap(true, Ordering::SeqCst) {
                            return;
                        }
                        // 相手を起こす前に見る（後だと、相手の持った錠を書き手のものと読む）
                        let held = WriterLock::AgentConfig.is_held(path);
                        in_window.store(true, Ordering::SeqCst);
                        if legacy {
                            wait_for_partner(
                                "別スレッドの書き手が書き終えない",
                                || other_done.load(Ordering::SeqCst),
                            );
                        } else {
                            WriterLock::AgentConfig.wait_until_partner_blocks(path, held);
                        }
                    };
                    let r = run_writer(&hook);
                    let other_result = other_thread.join().unwrap();
                    assert!(
                        other_result.is_ok(),
                        "別スレッドの書き手が断られた: {other_result:?}"
                    );
                    r
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tako-config-io-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn atomic_write_replaces_content_and_cleans_tmp() {
        let dir = temp_dir("atomic");
        let path = dir.join("a.yaml");
        atomic_write(&path, "one").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one");
        atomic_write(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        // tmp ファイルが残っていない
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "tmp が残った: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1313: tmp 名は**書き込み 1 回ごと**に分かれる。修正前（pid 止まり）は
    /// 2 回目の書き込みが同じ名前を使う = 同一プロセスの書き手同士が奪い合う
    #[test]
    fn tmp_suffix_differs_per_write() {
        let first = tmp_suffix(42, 0, false);
        let second = tmp_suffix(42, 1, false);
        assert_ne!(first, second, "書き込みごとに tmp 名が変わること");
        // 修正前の形。pid が同じなら連番が進んでも同じ名前になる
        assert_eq!(
            tmp_suffix(42, 0, true),
            tmp_suffix(42, 1, true),
            "A/B の legacy アームは修正前（プロセス単位まで）の名前へ戻ること"
        );
        // 共有カタログが派生ファイルを外す手がかり（`.tmp.`）を保つこと
        assert!(first.contains(".tmp."), "{first}");
        assert!(!first.contains(std::path::MAIN_SEPARATOR), "{first}");
    }

    #[test]
    fn backup_rotates_up_to_three_generations() {
        let dir = temp_dir("backup");
        let path = dir.join("a.yaml");
        for content in ["v1", "v2", "v3", "v4", "v5"] {
            atomic_write_with_backup(&path, content).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "v5");
        assert_eq!(
            std::fs::read_to_string(backup_path(&path, 1)).unwrap(),
            "v4"
        );
        assert_eq!(
            std::fs::read_to_string(backup_path(&path, 2)).unwrap(),
            "v3"
        );
        assert_eq!(
            std::fs::read_to_string(backup_path(&path, 3)).unwrap(),
            "v2"
        );
        // 4 世代目は作られない
        assert!(!backup_path(&path, 4).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unchanged_content_skips_write_and_backup() {
        let dir = temp_dir("unchanged");
        let path = dir.join("a.yaml");
        atomic_write_with_backup(&path, "same").unwrap();
        atomic_write_with_backup(&path, "same").unwrap();
        // 内容が同じなら bak は生まれない
        assert!(!backup_path(&path, 1).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lock_exclusive_serializes_two_holders() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let dir = temp_dir("lock");
        let path = dir.join("a.yaml");
        let inside = Arc::new(AtomicBool::new(false));

        let lock1 = lock_exclusive(&path).unwrap();
        inside.store(true, Ordering::SeqCst);

        let inside2 = Arc::clone(&inside);
        let path2 = path.clone();
        let handle = std::thread::spawn(move || {
            // flock はハンドル単位なので同一プロセス内の別 open でも排他される
            let _lock2 = lock_exclusive(&path2).unwrap();
            // ロックが取れた時点で先行保持者は解放済みのはず
            assert!(
                !inside2.load(Ordering::SeqCst),
                "排他ロック中に第二の保持者が進入した"
            );
        });
        std::thread::sleep(std::time::Duration::from_millis(150));
        inside.store(false, Ordering::SeqCst);
        drop(lock1);
        handle.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ------------------------------------------- #3045 利用者のエージェントの設定ファイル

    use super::agent_config_testing::{assert_no_tmp, assert_sandboxed, Rendezvous, WriterLock};
    use std::time::Duration;
    use tako_core::test_residue::ScratchDir;

    /// 並べて書く 2 本（鍵の名前と、足す値の大きさ。大きさを変えて書き終わる時刻をずらす）
    const CONCURRENT_WRITERS: [(&str, usize); 2] = [("long", 64 * 1024), ("short", 16)];

    /// 読んだ中身へ `who` の鍵を `pad` 文字の値で足す組み立て（並べた spawn の事前信頼と同じ
    /// 読む → 足す → 書くの形）。読んだ中身が JSON として読めなければ断る
    fn add_padded_key(text: Option<&str>, who: &str, pad: usize) -> Result<Option<String>, ()> {
        let mut root: serde_json::Value =
            serde_json::from_str(text.unwrap_or("{}")).map_err(|_| ())?;
        root[who] = serde_json::json!("x".repeat(pad));
        Ok(Some(serde_json::to_string(&root).unwrap()))
    }

    /// `CONCURRENT_WRITERS` の 2 本を別スレッドから同時に書く。2 本とも読んで一時ファイルへ書いた後の窓で
    /// 出会わせる（修正前は 2 本とも元の中身から組み、同じ tmp を奪い合う形が必ず起きる）
    fn write_concurrently(path: &Path, legacy: bool) -> Vec<Result<bool, AgentConfigError<()>>> {
        let meet = Rendezvous::new(path, WriterLock::AgentConfig, legacy);
        let hook = || meet.meet();
        std::thread::scope(|s| {
            let handles: Vec<_> = CONCURRENT_WRITERS
                .iter()
                .map(|&(who, pad)| {
                    let hook = &hook;
                    s.spawn(move || {
                        let w = AgentConfigWrite {
                            legacy,
                            delay: None,
                            hook: Some(hook),
                        };
                        update_agent_config_with(path, &w, |text| add_padded_key(text, who, pad))
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        })
    }

    /// 2 本の鍵が両方とも書いた大きさのまま残った、完全な JSON か
    fn both_keys_kept(now: &str) -> bool {
        serde_json::from_str::<serde_json::Value>(now).is_ok_and(|root| {
            CONCURRENT_WRITERS
                .iter()
                .all(|&(who, pad)| root[who].as_str().map(str::len) == Some(pad))
        })
    }

    /// 受け入れ条件 1: 同じ `.claude.json` へ 2 本が違う大きさの鍵を同時に足しても、両方が成功し、
    /// 両方の鍵が残った完全な JSON になる。腕は env（`TAKO_3045_LEGACY=1` で修正前 = ここが落ちる）
    #[test]
    fn issue3045_同じ設定ファイルへ同時に書いても壊れない() {
        let dir = ScratchDir::new("issue3045-concurrent");
        let path = dir.join(".claude.json");
        assert_sandboxed(&path);
        std::fs::write(&path, "{}").unwrap();
        let results = write_concurrently(&path, AgentConfigWrite::from_env().legacy);
        let now = std::fs::read_to_string(&path).unwrap();
        assert!(
            results.iter().all(|r| r.is_ok()),
            "同時に書いた片方が断られた（固定の tmp を奪い合って rename が ENOENT）: {results:?}"
        );
        assert!(
            both_keys_kept(&now),
            "同時に書いた片方の鍵が消えたか、完全な JSON でない（{} バイト）",
            now.len()
        );
        assert_no_tmp(&dir);
    }

    /// 番犬自身の検査: 修正前の腕は同じ注入で必ず壊れる（= 上の検査の窓が本物）。2 本とも同じ元の中身から
    /// 組むので、残るのは片方の鍵だけになる。壊れ方の見え方は OS で違う。unix の rename は名前で引くので、
    /// 後の 1 本が ENOENT で断られる。Windows の std の rename は元のファイルを開いてから置き換えるので、
    /// 2 本とも開いた後なら 2 本とも成功する（Windows CI で `[Ok(true), Ok(true)]` を観測した）
    #[test]
    fn issue3045_修正前の腕は同時の書き込みで壊れる() {
        let dir = ScratchDir::new("issue3045-concurrent-legacy");
        let path = dir.join(".claude.json");
        assert_sandboxed(&path);
        std::fs::write(&path, "{}").unwrap();
        let results = write_concurrently(&path, true);
        let now = std::fs::read_to_string(&path).unwrap();
        assert!(
            !both_keys_kept(&now),
            "修正前の腕なのに 2 本の鍵が両方残った（注入の窓が効いていない）: {results:?}"
        );
        #[cfg(unix)]
        assert!(
            results
                .iter()
                .any(|r| matches!(r, Err(AgentConfigError::Rename(_)))),
            "unix の修正前の腕は後の 1 本の rename が ENOENT で断られるはず: {results:?}"
        );
    }

    /// claude 本体の書き込みを模す（窓で 1 回だけ `claudeWrote` を足す）
    fn other_writer_once(path: &Path, fired: &std::sync::atomic::AtomicBool) {
        if fired.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let mut root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        root["claudeWrote"] = serde_json::json!(true);
        std::fs::write(path, serde_json::to_string(&root).unwrap()).unwrap();
    }

    /// `takoWrote` を足す組み立て
    fn add_tako_key(text: Option<&str>) -> Result<Option<String>, ()> {
        let mut root: serde_json::Value = serde_json::from_str(text.unwrap_or("{}")).unwrap();
        root["takoWrote"] = serde_json::json!(true);
        Ok(Some(serde_json::to_string(&root).unwrap()))
    }

    /// 受け入れ条件 2: 読んだ後・置き換える前に別の書き手が足したキーを消さない。
    /// 腕は env（`TAKO_3045_LEGACY=1` で修正前 = `claudeWrote` が消えてここが落ちる）
    #[test]
    fn issue3045_置き換える直前に他の書き手が足したキーを消さない() {
        let dir = ScratchDir::new("issue3045-lost-update");
        let path = dir.join(".claude.json");
        assert_sandboxed(&path);
        std::fs::write(&path, r#"{"projects":{}}"#).unwrap();
        let fired = std::sync::atomic::AtomicBool::new(false);
        let other = || other_writer_once(&path, &fired);
        let env = AgentConfigWrite::from_env();
        let w = AgentConfigWrite {
            legacy: env.legacy,
            delay: env.delay,
            hook: Some(&other),
        };
        assert_eq!(update_agent_config_with(&path, &w, add_tako_key), Ok(true));
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["takoWrote"], true, "tako の書き込みが残る");
        assert_eq!(
            root["claudeWrote"], true,
            "読んだ後に他の書き手が足したキーが消えた（lost update）: {root}"
        );
        assert_eq!(root["projects"], serde_json::json!({}), "元のキーも残る");
        assert_no_tmp(&dir);
    }

    /// 番犬自身の検査: 修正前の腕は同じ注入で他の書き手のキーを消す
    #[test]
    fn issue3045_修正前の腕は他の書き手が足したキーを消す() {
        let dir = ScratchDir::new("issue3045-lost-update-legacy");
        let path = dir.join(".claude.json");
        assert_sandboxed(&path);
        std::fs::write(&path, r#"{"projects":{}}"#).unwrap();
        let fired = std::sync::atomic::AtomicBool::new(false);
        let other = || other_writer_once(&path, &fired);
        let w = AgentConfigWrite {
            legacy: true,
            delay: None,
            hook: Some(&other),
        };
        assert_eq!(update_agent_config_with(&path, &w, add_tako_key), Ok(true));
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(
            root.get("claudeWrote").is_none(),
            "修正前の腕なのに他の書き手のキーが残った（注入の窓が効いていない）: {root}"
        );
    }

    /// 他の書き手が書き換え続けたら、上限まで組み直して**書かずに**断る（相手の中身を消さない）
    #[test]
    fn issue3045_読み直しのたびに書き換えられ続けたら書かずに断る() {
        let dir = ScratchDir::new("issue3045-contended");
        let path = dir.join(".claude.json");
        assert_sandboxed(&path);
        std::fs::write(&path, r#"{"n":0}"#).unwrap();
        let count = std::sync::atomic::AtomicU32::new(0);
        let busy = || {
            let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            std::fs::write(&path, format!("{{\"n\":{n}}}")).unwrap();
        };
        let w = AgentConfigWrite {
            legacy: false,
            delay: None,
            hook: Some(&busy),
        };
        assert_eq!(
            update_agent_config_with(&path, &w, add_tako_key),
            Err(AgentConfigError::Contended {
                attempts: AGENT_CONFIG_ATTEMPTS
            })
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{{\"n\":{AGENT_CONFIG_ATTEMPTS}}}"),
            "他の書き手の最後の中身がそのまま残る"
        );
        assert_no_tmp(&dir);
    }

    /// 受け入れ条件 4 の土台: 組み立てが「書かなくてよい」と返したらファイルに触らない
    #[test]
    fn issue3045_書かなくてよいときはファイルに触らない() {
        let dir = ScratchDir::new("issue3045-untouched");
        let path = dir.join(".claude.json");
        assert_sandboxed(&path);
        std::fs::write(&path, r#"{"done":true}"#).unwrap();
        let past = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(past)
            .unwrap();
        let w = AgentConfigWrite::from_env();
        assert_eq!(
            update_agent_config_with(&path, &w, |_| Ok::<Option<String>, ()>(None)),
            Ok(false)
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            past,
            "書かなくてよいのに置き換えた"
        );
        assert_no_tmp(&dir);
    }

    /// 受け入れ条件 3 の土台（unix）: 元の mode を引き継ぐ（0600 も 0644 も変えない）。元が無ければ 0600
    #[cfg(unix)]
    #[test]
    fn issue3045_元のmodeを引き継ぎ無ければ本人だけで作る() {
        use std::os::unix::fs::PermissionsExt;
        let dir = ScratchDir::new("issue3045-mode");
        let w = AgentConfigWrite::from_env();
        for (name, mode) in [("owner-only.json", 0o600), ("shared.json", 0o644)] {
            let path = dir.join(name);
            assert_sandboxed(&path);
            std::fs::write(&path, "{}").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(update_agent_config_with(&path, &w, add_tako_key), Ok(true));
            let now = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(
                now, mode,
                "{name}: {mode:o} の設定ファイルが {now:o} になった"
            );
        }
        let fresh = dir.join("fresh.json");
        assert_sandboxed(&fresh);
        assert_eq!(update_agent_config_with(&fresh, &w, add_tako_key), Ok(true));
        let now = std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777;
        assert_eq!(now, 0o600, "無いところへ作った設定ファイルが {now:o}");
        assert_no_tmp(&dir);
    }

    /// 一時ファイルの名前は書き込みごとに固有で、修正前の固定名（`.tako-tmp`）を使わない
    #[test]
    fn issue3045_一時ファイルの名前は書き込みごとに固有() {
        let dir = ScratchDir::new("issue3045-tmp-name");
        let path = dir.join("settings.json");
        assert_sandboxed(&path);
        let names = std::sync::Mutex::new(Vec::new());
        let collect = || {
            let found: Vec<String> = std::fs::read_dir(&*dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.contains(".tako.tmp.") || n.contains(".tako-tmp"))
                .collect();
            names.lock().unwrap().extend(found);
        };
        let w = AgentConfigWrite {
            legacy: false,
            delay: None,
            hook: Some(&collect),
        };
        for _ in 0..2 {
            assert_eq!(update_agent_config_with(&path, &w, add_tako_key), Ok(true));
        }
        let names = names.into_inner().unwrap();
        assert_eq!(
            names.len(),
            2,
            "窓で一時ファイルが 1 つずつ見える: {names:?}"
        );
        assert_ne!(names[0], names[1], "書き込みごとに名前が変わる");
        assert!(
            names
                .iter()
                .all(|n| n.starts_with("settings.json.tako.tmp.")),
            "{names:?}"
        );
        assert_no_tmp(&dir);
    }

    /// #3061（unix）: symlink の設定ファイル（dotfiles で張ったもの）は辿った先を置き換え、symlink を
    /// 実体のファイルで置き換えない。相対の symlink・段の連なり・先が無い symlink（先を作る）を見る。
    /// 一時ファイルは辿った先の隣に作る（symlink の側の dir に残さない）
    #[cfg(unix)]
    #[test]
    fn issue3061_symlinkは辿った先を書きsymlinkを残す() {
        use std::os::unix::fs::symlink;
        let dir = ScratchDir::new("issue3061-symlink");
        let dotfiles = dir.join("dotfiles");
        let home = dir.join("home");
        std::fs::create_dir_all(&dotfiles).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let w = AgentConfigWrite::default();

        // 相対の symlink が 2 段（home/settings.json → mid.json → ../dotfiles/settings.json）
        let real = dotfiles.join("settings.json");
        std::fs::write(&real, r#"{"keep":1}"#).unwrap();
        symlink("../dotfiles/settings.json", home.join("mid.json")).unwrap();
        symlink("mid.json", home.join("settings.json")).unwrap();
        let link = home.join("settings.json");
        assert_sandboxed(&link);
        assert_eq!(update_agent_config_with(&link, &w, add_tako_key), Ok(true));
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "symlink が実体のファイルで置き換わった"
        );
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&real).unwrap()).unwrap();
        assert_eq!(root["takoWrote"], true, "辿った先へ書いていない: {root}");
        assert_eq!(root["keep"], 1);
        assert_no_tmp(&home);
        assert_no_tmp(&dotfiles);

        // 先が無い symlink は先を作る（修正前の `fs::write` と同じ）
        let dangling = home.join("fresh.json");
        symlink(dotfiles.join("fresh.json"), &dangling).unwrap();
        assert_eq!(
            update_agent_config_with(&dangling, &w, add_tako_key),
            Ok(true)
        );
        assert!(std::fs::symlink_metadata(&dangling)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(dotfiles.join("fresh.json").is_file(), "先を作っていない");
    }

    /// #3061: 輪になった symlink は段数の上限で打ち切り、読みの段で断る（止まらない・何も書かない）
    #[cfg(unix)]
    #[test]
    fn issue3061_輪になったsymlinkは断る() {
        use std::os::unix::fs::symlink;
        let dir = ScratchDir::new("issue3061-symlink-loop");
        let a = dir.join("a.json");
        symlink("b.json", &a).unwrap();
        symlink("a.json", dir.join("b.json")).unwrap();
        assert_sandboxed(&a);
        let r = update_agent_config_with(&a, &AgentConfigWrite::default(), add_tako_key);
        assert!(matches!(r, Err(AgentConfigError::Read(_))), "{r:?}");
        assert_no_tmp(&dir);
    }

    /// #3061 の A/B の旧アーム: 修正前の直書きは窓（読んだ後・書く前）に足されたキーを消し、一時ファイルを
    /// 作らない（その場を切り詰めて書く）。修正後の口は同じ注入で両方残す
    #[test]
    fn issue3061_mcpの書き手の旧アームは直書き() {
        for legacy in [true, false] {
            let dir = ScratchDir::new("issue3061-direct-legacy");
            let path = dir.join(".claude.json");
            assert_sandboxed(&path);
            std::fs::write(&path, r#"{"projects":{}}"#).unwrap();
            let fired = std::sync::atomic::AtomicBool::new(false);
            let tmp_seen = std::sync::atomic::AtomicBool::new(false);
            let other = || {
                let seen = std::fs::read_dir(&*dir).unwrap().any(|e| {
                    e.unwrap()
                        .file_name()
                        .to_string_lossy()
                        .contains(".tako.tmp.")
                });
                tmp_seen.fetch_or(seen, std::sync::atomic::Ordering::SeqCst);
                other_writer_once(&path, &fired);
            };
            let w = AgentConfigWrite {
                hook: Some(&other),
                ..Default::default()
            };
            assert_eq!(
                update_mcp_config_with(&path, &w, legacy, add_tako_key),
                Ok(true)
            );
            let root: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(root["takoWrote"], true);
            assert_eq!(
                root.get("claudeWrote").is_some(),
                !legacy,
                "legacy={legacy}: {root}"
            );
            assert_eq!(
                tmp_seen.load(std::sync::atomic::Ordering::SeqCst),
                !legacy,
                "legacy={legacy}: 旧アームは一時ファイルを作らず、修正後は作る"
            );
            assert_no_tmp(&dir);
        }
    }
}
