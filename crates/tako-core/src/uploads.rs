//! 添付の置き場（#285 / #2743）。
//!
//! スマホの添付（remote daemon の `POST /api/upload`）と、`tako_send_input` の `attachments`
//! （CLI は `tako send --attach`）は**同じ置き場**へ写す: 対象ペインの作業ディレクトリの
//! [`DIR_NAME`]。置き場の名前と 1 ファイルの大きさの上限の正本はここ 1 か所。
//!
//! 写したファイルは本人だけが読み書きできる形で作る（境界 `platform::private_file`。#287 P2-1 /
//! #2581）。写しは**上書きしない**（同じ名前が在れば `名前-2.拡張子` へずらす =
//! 先に送った添付をエージェントが読む前に差し替えない）。置き場に中身を git へ載せない
//! `.gitignore`（`*`）が無ければ置く（作業ディレクトリはたいていリポジトリの中で、
//! `git add -A` に添付の画像が混ざるのを防ぐ）。
//!
//! **書き手はこの 1 実装だけ**（#3055）: ファイルの添付は [`stage_all`]、スマホの添付
//! （受け取ったバイト列）は [`stage_bytes`] を通り、置き場の用意（`ensure_dir`）と
//! 名前のずらし方（`write_new`）を共有する。修正前のスマホの経路は置き場を素で作って
//! 同じ名前を切り詰めて上書きし、`.gitignore` も置かなかった（A/B は [`issue3055_legacy`]）。

use std::io;
use std::path::{Path, PathBuf};

use crate::i18n::Lang;

/// 置き場のディレクトリ名（ペインの作業ディレクトリの直下）
pub const DIR_NAME: &str = ".tako-remote-uploads";

/// 1 ファイルの大きさの上限（20 MB。スマホの添付と同じ）
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;

/// 同じ名前が在るときにずらす番号の上限（`名前-2` 〜 `名前-99`）
const MAX_NUMBER: u32 = 99;

/// 置き場の中身を git へ載せない印（置き場の直下）
pub const GITIGNORE_NAME: &str = ".gitignore";

/// [`GITIGNORE_NAME`] の中身（置き場の全部を載せない）
pub const GITIGNORE_BODY: &str = "*\n";

/// #3055 の A/B の env（`1` = 修正前の形）
pub const ISSUE3055_LEGACY_ENV: &str = "TAKO_3055_LEGACY";

/// #3055 の A/B（`TAKO_3055_LEGACY=1`）。同一バイナリのまま修正前の形へ戻す: スマホの添付
/// （remote daemon の `POST /api/upload`）はこの 1 実装を通らずに置き場を素で作り、同じ名前を
/// 切り詰めて上書きして `.gitignore` も置かない。ファイルの添付（[`stage_all`]）の
/// `.gitignore` は置き場を初めて作ったときだけ置く。
///
/// **env を読むのは検証プロセス（[`crate::paths::is_verification_process`]）のときだけ** =
/// 本番の GUI・remote daemon では効かない。**門はここ 1 か所**（remote daemon もここを読む）
pub fn issue3055_legacy() -> bool {
    crate::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3055_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// 写し終えた 1 件
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    /// 渡されたファイル（[`stage_bytes`] は受け取った名前）
    pub source: PathBuf,
    /// 写した先（絶対パス）
    pub path: PathBuf,
    pub bytes: u64,
}

impl Staged {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "source": self.source.display().to_string(),
            "path": self.path.display().to_string(),
            "bytes": self.bytes,
        })
    }
}

/// 写せない理由。表示（`Display`）は表示言語に従う（#2365。日英の正本は [`Self::text_in`]）。
/// パスと OS のエラー文は言語に依らずそのまま載せる
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageRefusal {
    /// 相対パス（GUI の作業ディレクトリは呼び手と違うので解釈しない）
    NotAbsolute(PathBuf),
    /// 渡されたファイルが無い
    SourceMissing(PathBuf),
    /// ファイルではない（フォルダ・FIFO・デバイス。FIFO は読むと止まるので開かない）
    NotFile(PathBuf),
    /// [`MAX_BYTES`] を超える
    TooLarge { path: PathBuf, limit_mb: u64 },
    /// 名前の無いパス（`/` やドライブの根）
    NoName(PathBuf),
    /// 受け取った名前が 1 つのファイル名ではない（パスの区切り・`..`・空。[`stage_bytes`]）
    NameInvalid(String),
    /// 写し先の作業ディレクトリが無い
    CwdMissing(PathBuf),
    /// 置き場がシンボリックリンク（リンク先への意図しない書き込みを防ぐ。#287 P2-4）
    DirSymlink(PathBuf),
    /// 別名を [`MAX_NUMBER`] まで試しても空かない
    NamesExhausted(PathBuf),
    /// 読み書きを OS が断った（中身は OS のエラー文）
    Io { path: PathBuf, error: String },
}

impl StageRefusal {
    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match = 片方だけ書くと通らない）。
    /// 「見つからない」系の英語は ` not found` を含める（`DispatchError::says_not_found` の当たり方）
    pub fn text_in(&self, lang: Lang) -> String {
        use Lang::{En, Ja};
        match (self, lang) {
            (Self::NotAbsolute(p), Ja) => {
                format!("添付は絶対パスで指定する: {}", p.display())
            }
            (Self::NotAbsolute(p), En) => {
                format!("give each attachment as an absolute path: {}", p.display())
            }
            (Self::SourceMissing(p), Ja) => format!("添付が見つからない: {}", p.display()),
            (Self::SourceMissing(p), En) => format!("attachment not found: {}", p.display()),
            (Self::NotFile(p), Ja) => {
                format!(
                    "添付はファイルで指定する（フォルダ等は送れない）: {}",
                    p.display()
                )
            }
            (Self::NotFile(p), En) => {
                format!(
                    "an attachment must be a file (not a folder or the like): {}",
                    p.display()
                )
            }
            (Self::TooLarge { path, limit_mb }, Ja) => {
                format!("添付が大きすぎる（上限 {limit_mb}MB）: {}", path.display())
            }
            (Self::TooLarge { path, limit_mb }, En) => {
                format!(
                    "attachment is too large (limit {limit_mb}MB): {}",
                    path.display()
                )
            }
            (Self::NoName(p), Ja) => format!("添付に名前が無い: {}", p.display()),
            (Self::NoName(p), En) => format!("the attachment has no file name: {}", p.display()),
            (Self::NameInvalid(name), Ja) => {
                format!("添付の名前がファイル名ではない（パスの区切り・.. を含む・空）: {name}")
            }
            (Self::NameInvalid(name), En) => {
                format!(
                    "the attachment name is not a plain file name (it has a path separator or .., or is empty): {name}"
                )
            }
            (Self::CwdMissing(p), Ja) => {
                format!("ペインの作業ディレクトリが見つからない: {}", p.display())
            }
            (Self::CwdMissing(p), En) => {
                format!("the pane's working directory not found: {}", p.display())
            }
            (Self::DirSymlink(p), Ja) => {
                format!(
                    "添付の置き場がシンボリックリンクなので書かない: {}",
                    p.display()
                )
            }
            (Self::DirSymlink(p), En) => {
                format!(
                    "the attachment folder is a symbolic link, so nothing is written: {}",
                    p.display()
                )
            }
            (Self::NamesExhausted(p), Ja) => {
                format!("添付の置き場に同じ名前が多すぎる: {}", p.display())
            }
            (Self::NamesExhausted(p), En) => {
                format!(
                    "too many files with the same name in the attachment folder: {}",
                    p.display()
                )
            }
            (Self::Io { path, error }, Ja) => {
                format!("添付を写せない: {}: {error}", path.display())
            }
            (Self::Io { path, error }, En) => {
                format!("cannot copy the attachment: {}: {error}", path.display())
            }
        }
    }
}

impl std::fmt::Display for StageRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(crate::i18n::lang()))
    }
}

/// 置き場のパス（`<cwd>/.tako-remote-uploads`）
pub fn dir_in(cwd: &Path) -> PathBuf {
    cwd.join(DIR_NAME)
}

/// 送る前の確かめ（写す前に全件を見る = 2 件目が駄目なら 1 件目も写さない）。
/// 返すのは大きさ
fn check_source(source: &Path) -> Result<u64, StageRefusal> {
    if !source.is_absolute() {
        return Err(StageRefusal::NotAbsolute(source.to_path_buf()));
    }
    // リンクは辿る（リンク先のファイルを写す）。FIFO・デバイスは開くと止まりうるので開かない
    let meta = match std::fs::metadata(source) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(StageRefusal::SourceMissing(source.to_path_buf()));
        }
        Err(e) => {
            return Err(StageRefusal::Io {
                path: source.to_path_buf(),
                error: e.to_string(),
            });
        }
    };
    if !meta.is_file() {
        return Err(StageRefusal::NotFile(source.to_path_buf()));
    }
    if meta.len() > MAX_BYTES {
        return Err(StageRefusal::TooLarge {
            path: source.to_path_buf(),
            limit_mb: MAX_BYTES / (1024 * 1024),
        });
    }
    if source.file_name().is_none() {
        return Err(StageRefusal::NoName(source.to_path_buf()));
    }
    Ok(meta.len())
}

/// 置き場を用意する（無ければ作る。中身を git へ載せない `.gitignore` が無ければ置く）。
///
/// `.gitignore` は修正前は「初めて作ったときだけ」置いたので、スマホの経路（#3055 の前は
/// この関数を通らなかった）が先に作った置き場は以後も `git add -A` に載ったままだった。
/// 無ければ置く形にして、既に在る置き場も次の添付で直す（手で直させない = #916 の方針）
fn ensure_dir(cwd: &Path) -> Result<PathBuf, StageRefusal> {
    if !cwd.is_dir() {
        return Err(StageRefusal::CwdMissing(cwd.to_path_buf()));
    }
    let dir = dir_in(cwd);
    if dir
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(StageRefusal::DirSymlink(dir));
    }
    if issue3055_legacy() {
        return create_dir_legacy(dir);
    }
    std::fs::create_dir_all(&dir).map_err(|e| StageRefusal::Io {
        path: dir.clone(),
        error: e.to_string(),
    })?;
    ensure_gitignore(&dir);
    Ok(dir)
}

/// 修正前（#3055 の前）の置き場の用意。A/B（[`issue3055_legacy`]）でだけ通る:
/// `.gitignore` は置き場を初めて作ったときだけ置く
fn create_dir_legacy(dir: PathBuf) -> Result<PathBuf, StageRefusal> {
    let created = !dir.exists();
    std::fs::create_dir_all(&dir).map_err(|e| StageRefusal::Io {
        path: dir.clone(),
        error: e.to_string(),
    })?;
    if created {
        let _ = std::fs::write(dir.join(GITIGNORE_NAME), GITIGNORE_BODY);
    }
    Ok(dir)
}

/// 置き場の `.gitignore` を無ければ置く（#3055）。
///
/// 既に在るもの（利用者が書き換えたもの・リンク）には触らない。`create_new` は在る名前で断る
/// （壊れたリンクも在る扱い）ので、置き場に仕込まれたリンクを辿って置き場の外へ書くことも無い。
/// 置けなくても添付は写す（git に載るかどうかは添付の成否と別の話）
fn ensure_gitignore(dir: &Path) {
    use std::io::Write as _;
    let opened = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(GITIGNORE_NAME));
    if let Ok(mut file) = opened {
        let _ = file.write_all(GITIGNORE_BODY.as_bytes());
    }
}

/// 写し先の候補名（`n` = 1 はそのまま、2 以降は `名前-n.拡張子`）
fn candidate_name(name: &str, n: u32) -> String {
    if n <= 1 {
        return name.to_string();
    }
    // 先頭のドットはドットファイルの名前の一部（`.env` → `.env-2`）
    let split = name
        .char_indices()
        .rev()
        .find(|&(i, c)| c == '.' && i > 0)
        .map(|(i, _)| i);
    match split {
        Some(i) => format!("{}-{n}{}", &name[..i], &name[i..]),
        None => format!("{name}-{n}"),
    }
}

/// 本人だけが読み書きできる新しいファイルへ写す（既に在る名前は使わない）
fn copy_new(source: &Path, dir: &Path, name: &str) -> Result<(PathBuf, u64), StageRefusal> {
    let mut reader = std::fs::File::open(source).map_err(|e| StageRefusal::Io {
        path: source.to_path_buf(),
        error: e.to_string(),
    })?;
    write_new(&mut reader, source, dir, name)
}

/// `reader` の中身を、本人だけが読み書きできる**新しい**ファイルへ写す（#2743 / #3055）。
///
/// 同じ名前が在れば `名前-2.拡張子` … `名前-99` へずらす（`create_new` = 在る名前・リンクは
/// 使わない = 先に送った添付を差し替えない・リンクを辿って外へ書かない）。`origin` は断りに
/// 載せる元（ファイルの添付は渡されたパス・スマホの添付は受け取った名前）
fn write_new(
    reader: &mut dyn io::Read,
    origin: &Path,
    dir: &Path,
    name: &str,
) -> Result<(PathBuf, u64), StageRefusal> {
    use std::io::Read as _;
    let io_err = |path: &Path, e: io::Error| StageRefusal::Io {
        path: path.to_path_buf(),
        error: e.to_string(),
    };
    for n in 1..=MAX_NUMBER {
        let target = dir.join(candidate_name(name, n));
        let mut file = match crate::platform::private_file::create_new(&target) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(&target, e)),
        };
        // 確かめた後に伸びたファイルも上限で切る（上限を 1 バイトでも超えたら消して断る）
        let copied = io::copy(&mut (&mut *reader).take(MAX_BYTES + 1), &mut file);
        let copied = match copied {
            Ok(n) if n <= MAX_BYTES => n,
            Ok(_) => {
                drop(file);
                let _ = std::fs::remove_file(&target);
                return Err(StageRefusal::TooLarge {
                    path: origin.to_path_buf(),
                    limit_mb: MAX_BYTES / (1024 * 1024),
                });
            }
            Err(e) => {
                drop(file);
                let _ = std::fs::remove_file(&target);
                return Err(io_err(origin, e));
            }
        };
        return Ok((target, copied));
    }
    Err(StageRefusal::NamesExhausted(dir.join(name)))
}

/// `sources` を `cwd` の置き場へ写す（#2743）。
///
/// 写す前に全件を確かめ、途中で失敗したらこの呼び出しで写した分を消してから断る
/// （「1 件目だけ写って本文は送られない」を残さない）
pub fn stage_all(cwd: &Path, sources: &[PathBuf]) -> Result<Vec<Staged>, StageRefusal> {
    for source in sources {
        check_source(source)?;
    }
    let dir = ensure_dir(cwd)?;
    let mut staged: Vec<Staged> = Vec::with_capacity(sources.len());
    for source in sources {
        let name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| StageRefusal::NoName(source.clone()))?;
        match copy_new(source, &dir, &name) {
            Ok((path, bytes)) => staged.push(Staged {
                source: source.clone(),
                path,
                bytes,
            }),
            Err(refusal) => {
                for done in &staged {
                    let _ = std::fs::remove_file(&done.path);
                }
                return Err(refusal);
            }
        }
    }
    Ok(staged)
}

/// 受け取った名前が置き場の直下の 1 つのファイル名か。両 OS のパスの区切り（`/` と
/// バックスラッシュ）・`..` を含む名前・空はスマホの受け口の検査（#285）と同じ基準で断り、
/// OS が扱えない NUL も断る
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.contains('\0')
}

/// 受け取ったバイト列を `cwd` の置き場へ写す（#3055。スマホの添付 = remote daemon の
/// `POST /api/upload`）。
///
/// ファイルの添付（[`stage_all`]）と同じ 1 実装を通る: 置き場は `ensure_dir`
/// （`.gitignore` を無ければ置く・リンクの置き場を断る・無い作業ディレクトリを作らない）、
/// 書き手は `write_new`（上書きせず `名前-2.拡張子` へずらす・本人だけが読める形）。
/// 返す [`Staged::path`] が実際に書いた名前なので、呼び手はそれを相手へ返す
pub fn stage_bytes(cwd: &Path, name: &str, data: &[u8]) -> Result<Staged, StageRefusal> {
    if !is_plain_name(name) {
        return Err(StageRefusal::NameInvalid(name.to_string()));
    }
    if data.len() as u64 > MAX_BYTES {
        return Err(StageRefusal::TooLarge {
            path: PathBuf::from(name),
            limit_mb: MAX_BYTES / (1024 * 1024),
        });
    }
    let dir = ensure_dir(cwd)?;
    let origin = PathBuf::from(name);
    let mut reader = data;
    let (path, bytes) = write_new(&mut reader, &origin, &dir, name)?;
    Ok(Staged {
        source: origin,
        path,
        bytes,
    })
}

/// 送る本文（`text` の後ろに写した先のパスを空白区切りで足す。空白を含むパスは `"…"` で囲む）。
/// `text` が空ならパスだけ
pub fn compose_text(text: &str, staged: &[Staged]) -> String {
    let paths: Vec<String> = staged
        .iter()
        .map(|s| {
            let p = s.path.display().to_string();
            if p.chars().any(char::is_whitespace) {
                format!("\"{p}\"")
            } else {
                p
            }
        })
        .collect();
    let joined = paths.join(" ");
    match (text.is_empty(), joined.is_empty()) {
        (_, true) => text.to_string(),
        (true, false) => joined,
        (false, false) => format!("{text} {joined}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_residue::ScratchDir;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).expect("write");
    }

    #[test]
    fn 置き場へ写して本文にパスを足す() {
        let tmp = ScratchDir::new("uploads-stage");
        let cwd = tmp.path().join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let src = tmp.path().join("shot.png");
        write(&src, b"\x89PNG data");

        let staged = stage_all(&cwd, std::slice::from_ref(&src)).expect("stage");
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].path, cwd.join(DIR_NAME).join("shot.png"));
        assert_eq!(staged[0].bytes, 9);
        assert_eq!(std::fs::read(&staged[0].path).unwrap(), b"\x89PNG data");
        // 初めて作った置き場には git へ載せない印を置く
        assert_eq!(
            std::fs::read_to_string(cwd.join(DIR_NAME).join(".gitignore")).unwrap(),
            "*\n"
        );
        let text = compose_text("これを見て", &staged);
        assert_eq!(
            text,
            format!(
                "これを見て {}",
                cwd.join(DIR_NAME).join("shot.png").display()
            )
        );
        assert_eq!(
            compose_text("", &staged),
            staged[0].path.display().to_string()
        );
    }

    #[cfg(unix)]
    #[test]
    fn 写したファイルは本人だけが読める() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = ScratchDir::new("uploads-mode");
        let src = tmp.path().join("a.txt");
        write(&src, b"x");
        let staged = stage_all(tmp.path(), &[src]).unwrap();
        let mode = std::fs::metadata(&staged[0].path)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn 同じ名前は上書きせずにずらす() {
        let tmp = ScratchDir::new("uploads-dup");
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        write(&a.join("img.png"), b"first");
        write(&b.join("img.png"), b"second");
        let staged = stage_all(tmp.path(), &[a.join("img.png"), b.join("img.png")]).unwrap();
        let dir = tmp.path().join(DIR_NAME);
        assert_eq!(staged[0].path, dir.join("img.png"));
        assert_eq!(staged[1].path, dir.join("img-2.png"));
        assert_eq!(std::fs::read(dir.join("img.png")).unwrap(), b"first");
        assert_eq!(std::fs::read(dir.join("img-2.png")).unwrap(), b"second");
        assert_eq!(candidate_name(".env", 3), ".env-3");
        assert_eq!(candidate_name("a.tar.gz", 2), "a.tar-2.gz");
        assert_eq!(candidate_name("README", 2), "README-2");
    }

    #[test]
    fn 写せないものは何も写さずに断る() {
        let tmp = ScratchDir::new("uploads-refuse");
        let ok = tmp.path().join("ok.txt");
        write(&ok, b"ok");
        // 相対パス
        assert!(matches!(
            stage_all(tmp.path(), &[PathBuf::from("rel.txt")]),
            Err(StageRefusal::NotAbsolute(_))
        ));
        // 無いファイル（1 件目が正しくても 1 件も写さない）
        let missing = tmp.path().join("missing.png");
        assert_eq!(
            stage_all(tmp.path(), &[ok.clone(), missing.clone()]),
            Err(StageRefusal::SourceMissing(missing))
        );
        assert!(!tmp.path().join(DIR_NAME).exists());
        // フォルダ
        assert_eq!(
            stage_all(tmp.path(), &[tmp.path().to_path_buf()]),
            Err(StageRefusal::NotFile(tmp.path().to_path_buf()))
        );
        // 上限ちょうどは通り、1 バイト超えは断る（中身を書かずに大きさだけ持つ疎なファイル）
        let big = tmp.path().join("big.bin");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(MAX_BYTES + 1).unwrap();
        drop(f);
        assert!(matches!(
            stage_all(tmp.path(), std::slice::from_ref(&big)),
            Err(StageRefusal::TooLarge { limit_mb: 20, .. })
        ));
        // 作業ディレクトリが無い
        let gone = tmp.path().join("gone");
        assert_eq!(
            stage_all(&gone, std::slice::from_ref(&ok)),
            Err(StageRefusal::CwdMissing(gone.clone()))
        );
        assert!(!gone.exists(), "無い作業ディレクトリを作らない");
    }

    #[cfg(unix)]
    #[test]
    fn 置き場がリンクなら書かない() {
        let tmp = ScratchDir::new("uploads-link");
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let cwd = tmp.path().join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        std::os::unix::fs::symlink(&elsewhere, cwd.join(DIR_NAME)).unwrap();
        let src = tmp.path().join("a.txt");
        write(&src, b"x");
        assert!(matches!(
            stage_all(&cwd, &[src]),
            Err(StageRefusal::DirSymlink(_))
        ));
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    /// #2824: Windows では置き場がジャンクション（管理者権限なしで作れるディレクトリのリンク）でも
    /// 書かない（std の `is_symlink` はジャンクションも名前の代理 = リンクとして返す）
    #[cfg(windows)]
    #[test]
    fn 置き場がジャンクションなら書かない() {
        let tmp = ScratchDir::new("uploads-junction");
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let cwd = tmp.path().join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let mut mklink = std::process::Command::new("cmd");
        crate::platform::process::no_console_window(&mut mklink);
        let made = mklink
            .args(["/d", "/c", "mklink", "/J"])
            .arg(cwd.join(DIR_NAME))
            .arg(&elsewhere)
            .output()
            .expect("cmd を起こせる");
        assert!(
            made.status.success(),
            "ジャンクションを作れない: {}",
            String::from_utf8_lossy(&made.stderr)
        );
        let src = tmp.path().join("a.txt");
        write(&src, b"x");
        assert!(matches!(
            stage_all(&cwd, &[src]),
            Err(StageRefusal::DirSymlink(_))
        ));
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    /// #2824: 作業ディレクトリが MAX_PATH（260 文字）を超える長いパスでも写り、本人だけの形になる。
    /// 本文に入るパスに verbatim の前置き（`\\?\`）を付けない
    #[cfg(windows)]
    #[test]
    fn 長いパスの作業ディレクトリでも写して本人だけの形にする() {
        use std::os::windows::ffi::OsStrExt as _;
        let units = |p: &Path| p.as_os_str().encode_wide().count();
        let tmp = ScratchDir::new("uploads-long");
        let src = tmp.path().join("a.png");
        write(&src, b"long");
        // 対照: 短いパスでは本人だけの形になる
        let short = stage_all(tmp.path(), std::slice::from_ref(&src)).expect("短いパス");
        let baseline =
            crate::platform::private_file::inspect(&short[0].path).expect("ACL を読める");
        assert!(baseline.owner_only, "{}", baseline.detail);
        let mut cwd = tmp.path().to_path_buf();
        while units(&cwd) < 280 {
            cwd.push("long-segment-2824");
        }
        std::fs::create_dir_all(&cwd).expect("長いパスの作業ディレクトリを作れる");
        let staged = stage_all(&cwd, std::slice::from_ref(&src)).expect("長いパスでも写す");
        assert!(units(&staged[0].path) > 260, "{}", staged[0].path.display());
        assert_eq!(std::fs::read(&staged[0].path).unwrap(), b"long");
        let text = compose_text("", &staged);
        assert!(!text.starts_with(r"\\?\"), "{text}");
        let inspection =
            crate::platform::private_file::inspect(&staged[0].path).expect("ACL を読める");
        eprintln!(
            "TAKO2824_LONG_PATH units={} owner_only={} detail={}",
            units(&staged[0].path),
            inspection.owner_only,
            inspection.detail
        );
        assert!(
            inspection.owner_only,
            "長いパスの添付が本人だけの形にならない: {}",
            inspection.detail
        );
    }

    /// #3055: スマホの添付（受け取ったバイト列）もファイルの添付と同じ書き手を通る
    /// （`TAKO_3055_LEGACY=1` でも通る = 書き手そのものは修正前の受け口が通らなかっただけ）
    #[test]
    fn 受け取ったバイト列も上書きせずにずらして写す() {
        let tmp = ScratchDir::new("uploads-bytes");
        let first = stage_bytes(tmp.path(), "image.jpg", b"one").expect("1 件目");
        let second = stage_bytes(tmp.path(), "image.jpg", b"two").expect("2 件目");
        let dir = tmp.path().join(DIR_NAME);
        assert_eq!(first.path, dir.join("image.jpg"));
        assert_eq!(second.path, dir.join("image-2.jpg"));
        assert_eq!((first.bytes, second.bytes), (3, 3));
        assert_eq!(first.source, PathBuf::from("image.jpg"));
        assert_eq!(std::fs::read(&first.path).unwrap(), b"one");
        assert_eq!(std::fs::read(&second.path).unwrap(), b"two");
    }

    /// #3055: スマホの添付の写しも本人だけが読める（同じ名前をずらした 2 件目も。境界 B32 の `create_new`）
    #[cfg(unix)]
    #[test]
    fn 受け取ったバイト列も本人だけが読める() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = ScratchDir::new("uploads-bytes-mode");
        for data in [b"1", b"2"] {
            let staged = stage_bytes(tmp.path(), "a.png", data).expect("写す");
            let mode = std::fs::metadata(&staged.path)
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "{}", staged.path.display());
        }
    }

    #[test]
    fn 受け取った名前がファイル名でなければ写さずに断る() {
        let tmp = ScratchDir::new("uploads-bytes-name");
        for name in ["", "..", "../x", "a/b", "a\\b", "a\0b", "x..y"] {
            assert_eq!(
                stage_bytes(tmp.path(), name, b"x"),
                Err(StageRefusal::NameInvalid(name.to_string())),
                "{name:?}"
            );
        }
        assert!(
            !tmp.path().join(DIR_NAME).exists(),
            "断る前に置き場を作らない"
        );
        let too_big = vec![0u8; MAX_BYTES as usize + 1];
        assert!(matches!(
            stage_bytes(tmp.path(), "big.bin", &too_big),
            Err(StageRefusal::TooLarge { limit_mb: 20, .. })
        ));
        let gone = tmp.path().join("gone");
        assert_eq!(
            stage_bytes(&gone, "a.txt", b"x"),
            Err(StageRefusal::CwdMissing(gone.clone()))
        );
        assert!(!gone.exists(), "無い作業ディレクトリを作らない");
    }

    /// #3055: `.gitignore` は「初めて作ったとき」ではなく「無ければ」置く（スマホの経路が先に作った
    /// 置き場も次の添付で直る）。在るもの（利用者が書き換えたもの）には触らない。
    /// `TAKO_3055_LEGACY=1` では既存の置き場に置かないので落ちる
    #[test]
    fn issue3055_gitignoreは無ければ置き在るものには触らない() {
        let tmp = ScratchDir::new("uploads-gitignore");
        let src = tmp.path().join("a.txt");
        write(&src, b"x");
        // 置き場だけが在り `.gitignore` が無い（修正前のスマホの経路が作った形）
        let healed = tmp.path().join("healed");
        std::fs::create_dir_all(healed.join(DIR_NAME)).unwrap();
        stage_all(&healed, std::slice::from_ref(&src)).unwrap();
        assert_eq!(
            std::fs::read_to_string(healed.join(DIR_NAME).join(GITIGNORE_NAME)).ok(),
            Some(GITIGNORE_BODY.to_string())
        );
        // 利用者の `.gitignore` は書き換えない
        let custom = tmp.path().join("custom");
        std::fs::create_dir_all(custom.join(DIR_NAME)).unwrap();
        write(&custom.join(DIR_NAME).join(GITIGNORE_NAME), b"*.png\n");
        stage_bytes(&custom, "b.txt", b"y").unwrap();
        assert_eq!(
            std::fs::read(custom.join(DIR_NAME).join(GITIGNORE_NAME)).unwrap(),
            b"*.png\n"
        );
    }

    #[test]
    fn 空白を含むパスは囲む() {
        let staged = [Staged {
            source: PathBuf::from("/x/a b.png"),
            path: PathBuf::from("/w/.tako-remote-uploads/a b.png"),
            bytes: 1,
        }];
        assert_eq!(
            compose_text("見て", &staged),
            "見て \"/w/.tako-remote-uploads/a b.png\""
        );
        assert_eq!(compose_text("そのまま", &[]), "そのまま");
    }

    #[test]
    fn 断りは日英で書く() {
        let r = StageRefusal::SourceMissing(PathBuf::from("/x/a.png"));
        assert_eq!(r.text_in(Lang::Ja), "添付が見つからない: /x/a.png");
        assert_eq!(r.text_in(Lang::En), "attachment not found: /x/a.png");
    }
}
