//! `canonicalize` の結果を「他のプログラムへ渡せる形」へ寄せる（抽象境界 B26。#970）
//!
//! ## なぜ境界が要るか
//!
//! `Path::canonicalize` は Windows で **verbatim 形式**（`\\?\C:\Users\…`）を返す。
//! これは Win32 のパス正規化と `MAX_PATH` 制限を**無効にする入口指定**であって、
//! 他のプログラムへ渡したり画面に出したりする形ではない。tako がこれを持ち回ると:
//!
//! - シェル統合（`shell-integration/tako.ps1`）は `$loc.ProviderPath` を
//!   `\` → `/` に置換して `file:///` を付けるので、`\\?\C:\…` が
//!   `file:///` + `//?/C:/…` になる。tako が OSC 7 を解いたペインの cwd は
//!   **`///?/C:/Users/…`（実在しないパス）**へ壊れ、`git rev-parse --show-toplevel` を
//!   回す `Command::current_dir` が起動に失敗する → そのペインの git タブと
//!   `tako git *` が全滅する（#970 の Windows 11 実測）
//! - `tako list` の cwd・`tako recent list`・`pane_current_path`・ファイルツリーの
//!   ルート表示にも `\\?\` がそのまま出る
//!
//! **git 自身は verbatim を扱える**（`git -C \\?\C:\… rev-parse` は exit 0）。
//! 壊れているのは prefix そのものではなく **`\` を `/` へ潰した後の `///?/`** の形。
//! だから直す場所は「潰す側」ではなく **`canonicalize` の出口 1 箇所**:
//! prefix は cwd 以外（recent / ツリー / `pane_current_path`）にも漏れているので、
//! tako.ps1 側で剥がしても塞ぎきれない（あちらは防御として剥がす）。
//!
//! ## プラットフォームで分岐しない
//!
//! 判定は**文字列の形だけ**で決まる（`\\?\` で始まるか）。unix の `canonicalize` は
//! 必ず `/` 始まりの絶対パスを返すのでこの形にならず、恒等になる。`cfg` を書かないので
//! **macOS 上から Windows 形式の入力を通したテストが書ける**（#515 / #913 と同じ方針）。
//!
//! ## [`crate::file_uri`] との役割分担
//!
//! あちらは **URI → パス**（`file:///C:/…` の先頭 `/` を落とす。#913）。こちらは
//! **`canonicalize` の戻り → 渡せる形**。方向が逆なので混ぜない。
//!
//! ## 剥がさない場合がある（意味が変わるとき）
//!
//! verbatim を外すと Win32 のパス正規化が復活するので、**同じファイルを指さなくなる**
//! 形は verbatim のまま返す（[`strip_verbatim_str`] の判定表を参照）。この場合は
//! #970 の症状が残るが、**剥がして別の場所を指すより「今と同じ」ほうが安全**。

use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// verbatim prefix（`\\?\`）
const VERBATIM: &str = r"\\?\";
/// verbatim UNC prefix（`\\?\UNC\server\share` = `\\server\share`）
const VERBATIM_UNC: &str = r"\\?\UNC\";

/// Win32 の `MAX_PATH`。終端 NUL を含む値なので、使えるパス長は 259 文字まで。
///
/// **数えるのは UTF-16 の単位**（Win32 のパス長はワイド文字数）。Rust の
/// `str::len()` はバイト数なので、そのまま使うと日本語のパスを過大に見積もり、
/// 剥がせるものを verbatim のまま残してしまう（`…\プロジェクト\…` は
/// 1 文字 = 3 バイト / 1 単位）
const MAX_PATH: usize = 260;

/// Win32 が数えるパス長（UTF-16 の単位数）
fn utf16_len(path: &str) -> usize {
    path.chars().map(char::len_utf16).sum()
}

/// Win32 が「デバイス」として解釈する予約名。`C:\dir\NUL` は**実ファイルではなく
/// NUL デバイス**を指すので、そういう成分を含むパスから verbatim を外すと別物になる
const RESERVED_DEVICE_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// **パス解決の入口**。`canonicalize` してから verbatim prefix を落とす。
///
/// 保存する・子プロセスへ渡す・応答へ出すパスは**必ずここを通す**
/// （番犬テスト `canonicalizeの直呼びが境界の外に残っていない`）。
pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    let canonical = path.canonicalize()?; // watchdog-allow: 境界の実装本体
    if legacy() {
        return Ok(canonical);
    }
    Ok(strip_verbatim(&canonical).into_owned())
}

/// [`canonicalize`] の「失敗したら入力をそのまま返す」版。
///
/// 比較キーを作る用途（ピン留めフォルダの重複判定など）で使う。存在しないパスや
/// 権限の無いパスでも比較が成立するので、呼び出し側に `unwrap_or_else` を散らさない
pub fn canonicalize_or_self(path: &Path) -> PathBuf {
    canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// verbatim prefix を落とす（[`strip_verbatim_str`] の `Path` 版）。
///
/// 非 UTF-8 のパス（Windows の不対サロゲート等）は触らない。
///
/// **`Cow::Borrowed` は「変えていない」を意味しない**: ドライブ形は入力の
/// 部分スライス（prefix を除いた残り）を借用で返すので、変わったかを知りたい
/// なら入力と比べること
pub fn strip_verbatim(path: &Path) -> Cow<'_, Path> {
    let Some(text) = path.to_str() else {
        return Cow::Borrowed(path);
    };
    match strip_verbatim_str(text) {
        Cow::Borrowed(simplified) => Cow::Borrowed(Path::new(simplified)),
        Cow::Owned(simplified) => Cow::Owned(PathBuf::from(simplified)),
    }
}

/// Windows の verbatim パスを、**同じ場所を指す**非 verbatim 形へ。
///
/// | 入力 | 出力 | 理由 |
/// |---|---|---|
/// | `\\?\C:\Users\x` | `C:\Users\x` | ドライブ形は等価な非 verbatim 形を持つ |
/// | `\\?\UNC\srv\share\x` | `\\srv\share\x` | UNC 形も同様 |
/// | `\\?\Volume{…}\x` | そのまま | ボリューム GUID 形に非 verbatim の等価形が無い |
/// | `\\.\PhysicalDrive0` | そのまま | デバイス名前空間（`\\?\` ではない） |
/// | 260 文字以上になるもの | そのまま | prefix 無しでは Win32 が受け付けない |
/// | `/` を含むもの | そのまま | verbatim では `/` は**普通の文字**。剥がすと区切りに化ける |
/// | `.` / `..` / 空の成分を含むもの | そのまま | Win32 の正規化が解決・圧縮して別の場所を指す |
/// | 末尾が `.` か空白の成分を含むもの | そのまま | Win32 の正規化がそれを削って別名になる |
/// | `NUL` などの予約デバイス名を含むもの | そのまま | 実ファイルではなくデバイスを指してしまう |
///
/// 剥がさない側に倒した判定は、**#970 の症状が残るほうがマシ**という判断
/// （剥がして別の場所を指すのは黙って壊れる。残るのは既知の不具合）。
pub fn strip_verbatim_str(path: &str) -> Cow<'_, str> {
    // UNC を先に見る（`\\?\` は `\\?\UNC\` の接頭辞なので順序が意味を持つ）
    if let Some(rest) = strip_prefix_ascii_case(path, VERBATIM_UNC) {
        // `\\` の 2 文字が増えるので、長さの検査にはそれを足して渡す
        if is_safe_to_simplify(rest, 2) {
            return Cow::Owned(format!(r"\\{rest}"));
        }
        return Cow::Borrowed(path);
    }
    if let Some(rest) = strip_prefix_ascii_case(path, VERBATIM) {
        if starts_with_drive(rest) && is_safe_to_simplify(rest, 0) {
            return Cow::Borrowed(rest);
        }
    }
    Cow::Borrowed(path)
}

/// `path` が `base` の配下なら、`base` からの相対表記（`/` 区切り）を返す。
///
/// **`Path::strip_prefix` の代わり**に使う: 突き合わせる 2 つのパスの
/// **出どころが違い、同じ場所を別の表記で指す**場面のため（#1569）。
///
/// | 出どころ | Windows での表記 |
/// |---|---|
/// | `std::fs::canonicalize` | `\\?\C:\repo\home\.claude`（verbatim） |
/// | `git rev-parse --show-toplevel` | `C:/repo`（git は `/` 区切り。#1102 で native へ寄せるが `TAKO_1102_LEGACY` では `/` のまま） |
///
/// `Path::strip_prefix` は**成分単位**で比べるので、`Prefix(VerbatimDisk('C'))` と
/// `Prefix(Disk('C'))` は**別の成分**になり、同じ場所を指していても必ず `Err` を返す。
/// 呼び出し側が `unwrap_or_default()` で受けると**空文字が黙って通る**
/// （#1569 の実害: `tako config` の外部管理検出が Windows で常に誤答していた）。
///
/// ## 判定の決め方
///
/// - verbatim prefix は**無条件で落とす**。[`strip_verbatim_str`] が
///   `MAX_PATH` 超えなどで剥がさずに残すのは「剥がした結果を **Win32 へ渡す**」
///   ときの話で、ここは成分を突き合わせるだけ（戻り値はリポジトリ内の相対表記で、
///   ファイルシステムへは渡らない）なので保留する理由が無い
/// - 区切りは `/` と `\` の**両方**（出どころで違うため）。副作用として
///   unix のファイル名に含まれる `\` は区切りとして割れるが、この関数の戻りは
///   もともと `\` を `/` へ潰した表記なので、以前から区別できていない
/// - **ドライブ文字だけ**大小を無視する（`std` の `Prefix::Disk` と同じ）。
///   他の成分は `Path::strip_prefix` と同じく完全一致
/// - 配下でなければ `None`。`base == path`（リポジトリルートそのもの）だけが
///   `Some("")` で、「配下でない」と「ルートそのもの」を混ぜない
///
/// `cfg` を書かないので、**macOS 上から Windows 形の入力を通したテストが書ける**
/// （このモジュールの方針。冒頭の解説を参照）
pub fn relative_under(base: &Path, path: &Path) -> Option<String> {
    let (Some(base_str), Some(path_str)) = (base.to_str(), path.to_str()) else {
        // 非 UTF-8（Windows の不対サロゲート等）は文字列として扱えないので std へ委ねる
        return path
            .strip_prefix(base)
            .ok()
            .map(|rel| rel.to_string_lossy().replace('\\', "/"));
    };
    let base_str = unverbatim_for_compare(base_str);
    let path_str = unverbatim_for_compare(path_str);
    if base_str.is_empty() {
        // 空の base は「何にでも一致する」ので受けない（git の戻りは空にならない）
        return None;
    }
    let base_parts = split_components(&base_str);
    let path_parts = split_components(&path_str);
    if path_parts.len() < base_parts.len() {
        return None;
    }
    for (index, (want, got)) in base_parts.iter().zip(path_parts.iter()).enumerate() {
        let same = if index == 0 && is_drive_spec(want) && is_drive_spec(got) {
            want.eq_ignore_ascii_case(got)
        } else {
            want == got
        };
        if !same {
            return None;
        }
    }
    Some(path_parts[base_parts.len()..].join("/"))
}

/// 比較のためだけに verbatim prefix を落とす（[`strip_verbatim_str`] の無条件版）。
///
/// 戻り値は [`relative_under`] の成分比較にしか使わず Win32 へは渡らないので、
/// 「剥がすと Win32 の正規化が別の場所を指す」という保留条件は効かない
fn unverbatim_for_compare(path: &str) -> Cow<'_, str> {
    if let Some(rest) = strip_prefix_ascii_case(path, VERBATIM_UNC) {
        return Cow::Owned(format!(r"\\{rest}"));
    }
    if let Some(rest) = strip_prefix_ascii_case(path, VERBATIM) {
        if starts_with_drive(rest) {
            return Cow::Borrowed(rest);
        }
    }
    Cow::Borrowed(path)
}

/// パスを成分へ割る。末尾の区切りは無視し（`C:\repo\` と `C:\repo` を同じに扱う）、
/// 先頭の空成分は**残す**（`/a` と `a`、`\\server\share` と `server\share` は別物）
fn split_components(path: &str) -> Vec<&str> {
    let trimmed = path.trim_end_matches(crate::paths::is_path_separator);
    if trimmed.is_empty() {
        // unix のルート（`/`）。1 個の空成分として扱えば `/a/b` の先頭と噛み合う
        return vec![""];
    }
    trimmed
        .split(crate::paths::is_path_separator)
        .collect::<Vec<_>>()
}

/// `C:` の形か（ドライブ文字 + コロンの 2 文字ちょうど）
fn is_drive_spec(component: &str) -> bool {
    let bytes = component.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// 大小を無視した `strip_prefix`（`\\?\unc\` も受ける。`UNC` は Win32 が
/// 大小を区別しないので、`canonicalize` の戻り以外の入力でも取り落とさない）。
///
/// **前置きの長さの位置が文字の境界でなければ「前置きなし」**（#3031）。前置きは ASCII なので、
/// 一致するならその位置は必ず境界になる = 境界でない入力（`C:\作業\repo` の 8 バイト目が「業」の
/// 途中）は一致しようがない。修正前は境界を確かめずに `split_at` して panic していた
fn strip_prefix_ascii_case<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if legacy_3031() {
        return strip_prefix_ascii_case_3031_legacy(path, prefix);
    }
    let (head, rest) = path.split_at_checked(prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(rest)
}

/// #3031 の修正前の形（A/B の旧アーム `TAKO_3031_LEGACY=1` と、修正前後で答えが同じことを
/// 確かめる単体テストのためだけに残す）
fn strip_prefix_ascii_case_3031_legacy<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if path.len() < prefix.len() {
        return None;
    }
    // 切り出し安全: わざと残した #3031 の修正前の形（検証プロセスの A/B でだけ通る = legacy_3031 の門）
    let (head, rest) = path.split_at(prefix.len());
    head.eq_ignore_ascii_case(prefix).then_some(rest)
}

/// #3031 の修正前（境界を確かめずに `split_at` して多バイト文字の途中で panic する形）へ戻す
/// A/B（`TAKO_3031_LEGACY=1`）。**panic を起こす旧アームなので検証プロセスの中でだけ効く**
/// （本番の GUI では [`crate::paths::is_verification_process`] が偽 = env を読みもしない）
fn legacy_3031() -> bool {
    crate::paths::is_verification_process()
        && std::env::var_os("TAKO_3031_LEGACY").is_some_and(|v| v == "1")
}

/// `C:\…` の形か。**区切りまで要求する**のが要点: `\\?\C:` は C: の**ルート**だが
/// 素の `C:` は「ドライブ C の現在位置」なので、剥がすと意味が変わる
fn starts_with_drive(rest: &str) -> bool {
    let bytes = rest.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

/// prefix を外しても同じ場所を指すか（判定表は [`strip_verbatim_str`]）
fn is_safe_to_simplify(rest: &str, extra_len: usize) -> bool {
    if rest.is_empty() || rest.contains('/') {
        return false;
    }
    if utf16_len(rest) + extra_len >= MAX_PATH {
        return false;
    }
    // 末尾の区切り 1 個は成分ではない（`C:\` を「空の成分つき」と読まない）
    let body = rest.strip_suffix('\\').unwrap_or(rest);
    if body.is_empty() {
        return false;
    }
    body.split('\\').all(is_safe_component)
}

fn is_safe_component(component: &str) -> bool {
    if component.is_empty() || component == "." || component == ".." {
        return false;
    }
    if component.ends_with('.') || component.ends_with(' ') {
        return false;
    }
    let stem = component.split('.').next().unwrap_or(component);
    !RESERVED_DEVICE_NAMES
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
}

/// #970 の修正を入れる前へ戻す逃げ道（`TAKO_970_LEGACY=1`）。A/B 計測専用
fn legacy() -> bool {
    std::env::var_os("TAKO_970_LEGACY").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **#1569 の本体**: `canonicalize`（verbatim）と `git rev-parse --show-toplevel`
    /// （`/` 区切り）の食い違いを跨いで相対表記が出ること。
    /// `Path::strip_prefix` だとここが `Err` → 呼び出し側で空文字になる
    #[test]
    fn verbatimとgitの表記を跨いで相対表記が出る() {
        // git が `/` 区切りで返す形（`TAKO_1102_LEGACY` / git の生の戻り）
        assert_eq!(
            relative_under(Path::new("C:/repo"), Path::new(r"\\?\C:\repo\home\.claude")),
            Some("home/.claude".to_string())
        );
        // #1102 で native separator へ寄せた形
        assert_eq!(
            relative_under(
                Path::new(r"C:\repo"),
                Path::new(r"\\?\C:\repo\home\.claude")
            ),
            Some("home/.claude".to_string())
        );
        // ドライブ文字の大小は無視する（`std` の `Prefix::Disk` と同じ）
        assert_eq!(
            relative_under(Path::new("c:/repo"), Path::new(r"\\?\C:\repo\home\.claude")),
            Some("home/.claude".to_string())
        );
        // verbatim UNC と素の UNC
        assert_eq!(
            relative_under(
                Path::new(r"\\server\share\repo"),
                Path::new(r"\\?\UNC\server\share\repo\home\.claude")
            ),
            Some("home/.claude".to_string())
        );
    }

    #[test]
    fn 剥がせない形でも比較は成立する() {
        // `MAX_PATH` 超えは `strip_verbatim_str` が verbatim のまま残すが、
        // 比較は Win32 へ渡らないので落として突き合わせてよい
        let deep = format!(r"\\?\C:\repo\{}", vec!["dir"; 80].join("\\"));
        assert_eq!(
            strip_verbatim_str(&deep),
            deep.as_str(),
            "前提: この長さでは剥がさない側に倒れる"
        );
        assert_eq!(
            relative_under(Path::new("C:/repo"), Path::new(&deep)),
            Some(vec!["dir"; 80].join("/"))
        );
    }

    #[test]
    fn 配下でなければnoneでルートそのものは空文字() {
        // 兄弟ディレクトリ（成分の途中一致を配下と読まない）
        assert_eq!(
            relative_under(Path::new("C:/repo"), Path::new(r"\\?\C:\repo-other\x")),
            None
        );
        // 別ドライブ
        assert_eq!(
            relative_under(Path::new("D:/repo"), Path::new(r"\\?\C:\repo\x")),
            None
        );
        // 上位（base より短い）
        assert_eq!(
            relative_under(Path::new("C:/repo/sub"), Path::new(r"C:\repo")),
            None
        );
        // ルートそのものだけが空文字
        assert_eq!(
            relative_under(Path::new("C:/repo"), Path::new(r"\\?\C:\repo")),
            Some(String::new())
        );
        // 空の base は受けない
        assert_eq!(relative_under(Path::new(""), Path::new("/a/b")), None);
    }

    #[test]
    fn unixのパスも同じ関数で扱える() {
        assert_eq!(
            relative_under(
                Path::new("/private/var/t/dotfiles"),
                Path::new("/private/var/t/dotfiles/home/.claude")
            ),
            Some("home/.claude".to_string())
        );
        // 末尾の区切りは無視する
        assert_eq!(
            relative_under(Path::new("/repo/"), Path::new("/repo/a/b/")),
            Some("a/b".to_string())
        );
        // ドライブ形でない先頭成分は大小を区別する（unix の既定）
        assert_eq!(
            relative_under(Path::new("/Repo"), Path::new("/repo/a")),
            None
        );
        // ルート直下
        assert_eq!(
            relative_under(Path::new("/"), Path::new("/a/b")),
            Some("a/b".to_string())
        );
    }

    #[test]
    fn ドライブ形のverbatimは剥がす() {
        assert_eq!(
            strip_verbatim_str(r"\\?\C:\Users\testuser"),
            r"C:\Users\testuser"
        );
        // ドライブのルート（末尾区切りは残す）
        assert_eq!(strip_verbatim_str(r"\\?\C:\"), r"C:\");
        // 小文字ドライブ
        assert_eq!(strip_verbatim_str(r"\\?\d:\dev\repo"), r"d:\dev\repo");
        // 末尾区切りつきの通常パス
        assert_eq!(strip_verbatim_str(r"\\?\C:\dev\repo\"), r"C:\dev\repo\");
    }

    #[test]
    fn unc形のverbatimは素のuncへ() {
        assert_eq!(
            strip_verbatim_str(r"\\?\UNC\server\share\dir"),
            r"\\server\share\dir"
        );
        // Win32 は `UNC` の大小を区別しない
        assert_eq!(
            strip_verbatim_str(r"\\?\unc\server\share"),
            r"\\server\share"
        );
    }

    #[test]
    fn verbatimでないものは触らない() {
        assert_eq!(
            strip_verbatim_str(r"C:\Users\testuser"),
            r"C:\Users\testuser"
        );
        assert_eq!(strip_verbatim_str("/Users/me/dev"), "/Users/me/dev");
        assert_eq!(strip_verbatim_str(r"\\server\share"), r"\\server\share");
        assert_eq!(strip_verbatim_str(""), "");
        // デバイス名前空間（`\\.\`）は `\\?\` ではない
        assert_eq!(
            strip_verbatim_str(r"\\.\PhysicalDrive0"),
            r"\\.\PhysicalDrive0"
        );
    }

    #[test]
    fn 非verbatimの等価形を持たない形は剥がさない() {
        // ボリューム GUID
        let guid = r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\dir";
        assert_eq!(strip_verbatim_str(guid), guid);
        // ドライブに区切りが続かない（`\\?\C:` はルート / 素の `C:` は相対）
        assert_eq!(strip_verbatim_str(r"\\?\C:"), r"\\?\C:");
        // prefix だけ
        assert_eq!(strip_verbatim_str(r"\\?\"), r"\\?\");
    }

    #[test]
    fn 正規化で意味が変わる成分があれば剥がさない() {
        // verbatim では `/` は普通の文字。剥がすと区切りへ化ける
        let slash = r"\\?\C:\dir\a/b";
        assert_eq!(strip_verbatim_str(slash), slash);
        // `.` / `..` は Win32 が解決してしまう
        let dots = r"\\?\C:\dir\..\other";
        assert_eq!(strip_verbatim_str(dots), dots);
        let dot = r"\\?\C:\dir\.\other";
        assert_eq!(strip_verbatim_str(dot), dot);
        // 連続区切りは圧縮される
        let empty = r"\\?\C:\dir\\other";
        assert_eq!(strip_verbatim_str(empty), empty);
        // 末尾の `.` / 空白は削られて別名になる
        let trailing_dot = r"\\?\C:\dir.\file";
        assert_eq!(strip_verbatim_str(trailing_dot), trailing_dot);
        let trailing_space = r"\\?\C:\dir \file";
        assert_eq!(strip_verbatim_str(trailing_space), trailing_space);
        // 予約デバイス名（拡張子つきも同じ扱い）
        let nul = r"\\?\C:\dir\NUL";
        assert_eq!(strip_verbatim_str(nul), nul);
        let nul_ext = r"\\?\C:\dir\nul.txt";
        assert_eq!(strip_verbatim_str(nul_ext), nul_ext);
        let com = r"\\?\C:\dir\COM1\file";
        assert_eq!(strip_verbatim_str(com), com);
    }

    #[test]
    fn 予約名に見えて違うものは剥がす() {
        // 予約名は完全一致（拡張子の前まで）でのみ判定する
        assert_eq!(
            strip_verbatim_str(r"\\?\C:\dir\NULL\console.txt"),
            r"C:\dir\NULL\console.txt"
        );
        assert_eq!(strip_verbatim_str(r"\\?\C:\dir\COM10"), r"C:\dir\COM10");
    }

    #[test]
    fn max_pathを超えるものは剥がさない() {
        // prefix を外すと Win32 が受け付けない長さ
        let long = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(strip_verbatim_str(&long), long);
        // 境界: 剥がした結果が 259 文字なら剥がす / 260 文字なら剥がさない
        let head = r"C:\";
        let ok = format!(r"\\?\{head}{}", "a".repeat(259 - head.len()));
        assert_eq!(strip_verbatim_str(&ok).len(), 259);
        let ng = format!(r"\\?\{head}{}", "a".repeat(260 - head.len()));
        assert_eq!(strip_verbatim_str(&ng), ng);
        // UNC は `\\` の 2 文字ぶんを足して数える
        let unc_body = format!(
            r"server\share\{}",
            "a".repeat(259 - r"\\server\share\".len())
        );
        let unc_ok = format!(r"\\?\UNC\{unc_body}");
        assert_eq!(strip_verbatim_str(&unc_ok).len(), 259);
        let unc_ng = format!(r"\\?\UNC\{unc_body}a");
        assert_eq!(strip_verbatim_str(&unc_ng), unc_ng);
    }

    #[test]
    fn 長さはutf16の単位で数える() {
        // 日本語のパスはバイト数で数えると 3 倍に見える。バイトで判定すると
        // 「剥がせるのに verbatim のまま」= #970 が日本語のフォルダで直らない
        let head = r"C:\Users\testuser\";
        // 87 文字（UTF-16 単位）× … で 259 単位ちょうどに収まる形
        let body = "プ".repeat(259 - utf16_len(head));
        let simplified = format!("{head}{body}");
        assert_eq!(utf16_len(&simplified), 259);
        assert!(
            simplified.len() > MAX_PATH,
            "バイト数では 260 を超えている前提のテスト（len={}）",
            simplified.len()
        );
        assert_eq!(
            strip_verbatim_str(&format!(r"\\?\{simplified}")),
            simplified,
            "UTF-16 で 259 単位なら剥がす"
        );
        // 1 単位増えると剥がさない
        let over = format!("{simplified}プ");
        let verbatim = format!(r"\\?\{over}");
        assert_eq!(strip_verbatim_str(&verbatim), verbatim);
    }

    #[test]
    fn 剥がしても同じ場所を指す() {
        // 判定が「意味を変えない」ことの確認: 成分列が prefix ぶんだけ違う
        let verbatim = Path::new(r"\\?\C:\Users\testuser\dev");
        let simplified = strip_verbatim(verbatim);
        assert_eq!(simplified.as_ref(), Path::new(r"C:\Users\testuser\dev"));
    }

    #[test]
    fn 触らない入力は借用のまま返る() {
        // 無駄な確保をしない（recent / ツリーの表示経路で毎回通る）
        assert!(matches!(
            strip_verbatim_str("/Users/me/dev"),
            Cow::Borrowed(_)
        ));
        assert!(matches!(
            strip_verbatim_str(r"\\?\C:\dev"),
            Cow::Borrowed(_)
        ));
    }

    /// `TAKO_970_LEGACY` を立てて、panic しても必ず戻す。
    ///
    /// env はプロセスに 1 つなので、呼ぶのは `run_alone!` を通したその 1 本だけの子の中だけ（#2400。
    /// 以前はこのモジュールの `Mutex` で囲んでいたが、[`canonicalize`] は tako-core の他のモジュールの
    /// テストも通るので、同じロックを取らない読み手まで旧挙動になりえた）
    struct LegacyEnv;

    impl LegacyEnv {
        fn set() -> Self {
            crate::test_child::assert_alone("LegacyEnv::set");
            // SAFETY: 子のプロセスにはこのテストしか居ない（上の assert_alone）
            unsafe { std::env::set_var("TAKO_970_LEGACY", "1") };
            Self
        }
    }

    impl Drop for LegacyEnv {
        fn drop(&mut self) {
            // tako:env-write-ok 戻すだけ（作る側の set が assert_alone で子の中を確かめている）
            // SAFETY: 同上
            unsafe { std::env::remove_var("TAKO_970_LEGACY") };
        }
    }

    #[test]
    fn 実パスの解決は入口を通っても同じ場所を指す() {
        let dir = std::env::temp_dir();
        let via_boundary = canonicalize(&dir).expect("temp_dir は解決できる");
        let raw = dir.canonicalize().expect("temp_dir は解決できる"); // watchdog-allow: 対照
                                                                      // unix は恒等。Windows は prefix だけが落ちる（どちらも同じ場所）
        assert!(
            via_boundary.is_dir(),
            "解決したパスが使える: {via_boundary:?}"
        );
        assert_eq!(
            via_boundary,
            strip_verbatim(&raw).into_owned(),
            "入口は canonicalize + strip_verbatim と一致する"
        );
    }

    #[test]
    fn legacy_envで剥がさない旧挙動へ戻る() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if crate::run_alone!(legacy_envで剥がさない旧挙動へ戻る) {
            return;
        }
        let dir = std::env::temp_dir();
        let raw = dir.canonicalize().expect("temp_dir は解決できる"); // watchdog-allow: 対照
        let _legacy = LegacyEnv::set();
        assert_eq!(
            canonicalize(&dir).expect("temp_dir は解決できる"),
            raw,
            "TAKO_970_LEGACY=1 では canonicalize の戻りをそのまま返す"
        );
    }

    /// #3031 の a〜e と境界: 前置きの長さ（`\\?\` = 4 / `\\?\UNC\` = 8 バイト）の位置が多バイト文字の
    /// 途中に当たっても panic せず、前置きが無いものはそのまま・有るものは剥がす（修正前は a / b / e と
    /// 境界の 3 つが `split_at` で panic した）
    #[test]
    fn issue3031_前置きの長さが多バイト文字の途中でも落ちない() {
        let cases: &[(&str, &str, &str)] = &[
            // (説明, 入力, 期待)
            (
                "a ドライブ直下が日本語の作業 dir",
                r"C:\作業\repo",
                r"C:\作業\repo",
            ),
            (
                "b canonicalize の戻りの形",
                r"\\?\C:\作業\repo",
                r"C:\作業\repo",
            ),
            (
                "d 8 バイト目が ASCII の区切り",
                r"C:\Users\山田\repo",
                r"C:\Users\山田\repo",
            ),
            (
                "d の verbatim",
                r"\\?\C:\Users\山田\repo",
                r"C:\Users\山田\repo",
            ),
            ("e macOS の形", "/tmp/é日本", "/tmp/é日本"),
            ("空文字列", "", ""),
            ("前置きより短い", r"\\?", r"\\?"),
            ("`\\\\?` の直後が多バイト", r"\\?日", r"\\?日"),
            ("前置きちょうど", r"\\?\", r"\\?\"),
            ("UNC の前置きちょうど", r"\\?\UNC\", r"\\?\UNC\"),
            (
                "4 バイトの文字が 8 バイト目に掛かる",
                r"\\?\UN😀",
                r"\\?\UN😀",
            ),
            ("ドライブ直下が 4 バイトの文字", r"\\?\C:\😀\x", r"C:\😀\x"),
            (
                "UNC の後ろが多バイト",
                r"\\?\UNC\サーバ\共有\x",
                r"\\サーバ\共有\x",
            ),
        ];
        // 1 件目で止めず、落ちた入力をまとめて名指す
        let bad: Vec<String> = cases
            .iter()
            .filter_map(|(label, input, want)| {
                let got = std::panic::catch_unwind(|| strip_verbatim_str(input).into_owned());
                match got {
                    Ok(got) if got == *want => None,
                    Ok(got) => Some(format!("{label}: {input:?} → {got:?}（期待 {want:?}）")),
                    Err(_) => Some(format!("{label}: {input:?} で panic した")),
                }
            })
            .collect();
        assert!(bad.is_empty(), "{}", bad.join("\n"));
        // 比較用の剥がし（relative_under）も同じ前置きの判定を通る
        assert_eq!(
            relative_under(Path::new(r"\\?\D:\開発"), Path::new("D:/開発/app/src")),
            Some("app/src".to_string())
        );
        assert_eq!(
            relative_under(Path::new("D:/開発"), Path::new(r"\\?\D:\開発\app")),
            Some("app".to_string())
        );
    }

    /// 修正前後で答えが変わらない入力（ASCII だけのパス・UNC の verbatim・大小の違う前置き）。
    /// [`issue3031_修正前後で答えが同じ`] と旧アームの A/B の両方で使う
    const ISSUE3031_SAME: &[&str] = &[
        r"C:\Users\x\repo",
        r"\\?\C:\Users\x\repo",
        r"\\?\c:\users\x",
        r"\\?\UNC\srv\share\dir",
        r"\\?\unc\srv\share\dir",
        r"\\?\Unc\srv\share",
        r"\\?\Volume{0123}\x",
        r"\\.\PhysicalDrive0",
        r"\\?\C:\dir\NUL",
        r"\\?\C:\a/b",
        "/Users/me/dev",
        "relative/path",
        r"\\?\C:\Users\山田\repo",
        r"C:\Users\山田\repo",
        r"\\?\UNC\サーバ\共有\x",
    ];

    /// 修正前は panic した入力（#3031 の a / b / e と境界）
    const ISSUE3031_PANICKED: &[&str] = &[
        r"C:\作業\repo",
        r"\\?\C:\作業\repo",
        "/tmp/é日本",
        r"\\?日",
        r"\\?\UN😀",
        r"\\?\C:\😀\x",
    ];

    /// #3031: 修正前の `strip_prefix_ascii_case` が panic しない入力ではすべて同じ答えを返し、
    /// panic した入力では「前置きなし」（`None`）を返す。入力は文字の境界ごとの頭（長さの違う
    /// 全部の切り口）まで広げ、前置きの長さの位置が ASCII・多バイトの途中・4 バイトの途中の
    /// すべてに当たるようにする
    #[test]
    fn issue3031_修正前後で答えが同じ() {
        let mut inputs: Vec<&str> = Vec::new();
        for s in ISSUE3031_SAME.iter().chain(ISSUE3031_PANICKED) {
            inputs.extend(s.char_indices().map(|(at, _)| &s[..at]));
            inputs.push(s);
        }
        let (mut same, mut was_panic) = (0, 0);
        for input in &inputs {
            for prefix in [VERBATIM, VERBATIM_UNC, r"\\?\unc\"] {
                let new = strip_prefix_ascii_case(input, prefix);
                let old =
                    std::panic::catch_unwind(|| strip_prefix_ascii_case_3031_legacy(input, prefix));
                match old {
                    Ok(old) => {
                        assert_eq!(new, old, "{input:?} / {prefix:?} で修正前と答えが違う");
                        same += 1;
                    }
                    Err(_) => {
                        assert_eq!(
                            new, None,
                            "{input:?} / {prefix:?}: 境界でなければ前置きなし"
                        );
                        was_panic += 1;
                    }
                }
            }
        }
        // 両方の側を実際に通ったこと（入力が偏って片側だけ見ていたら緑にしない）
        assert!(
            same >= 200 && was_panic >= 10,
            "同じ {same} / 修正前は panic {was_panic}"
        );
        // 前置きを剥がす側も実際に通っている（全部 None で一致していたら比べた意味が無い）
        assert_eq!(
            strip_prefix_ascii_case(r"\\?\unc\srv", VERBATIM_UNC),
            Some("srv")
        );
    }

    /// `TAKO_3031_LEGACY` を立てて、panic しても必ず戻す（[`LegacyEnv`] と同じ作法。#2400）
    struct Legacy3031Env;

    impl Legacy3031Env {
        fn set() -> Self {
            crate::test_child::assert_alone("Legacy3031Env::set");
            // SAFETY: 子のプロセスにはこのテストしか居ない（上の assert_alone）
            unsafe { std::env::set_var("TAKO_3031_LEGACY", "1") };
            Self
        }
    }

    impl Drop for Legacy3031Env {
        fn drop(&mut self) {
            // tako:env-write-ok 戻すだけ（作る側の set が assert_alone で子の中を確かめている）
            // SAFETY: 同上
            unsafe { std::env::remove_var("TAKO_3031_LEGACY") };
        }
    }

    /// #3031 の A/B: `TAKO_3031_LEGACY=1` では修正前の形へ戻り、a / b / e と境界の入力が
    /// `split_at` で panic する（= このテストの入力は修正前を実際に落とす）。d と
    /// [`ISSUE3031_SAME`] は旧アームでも panic せず、今の答えと同じ
    #[test]
    fn issue3031_legacy_envで修正前の形へ戻り文字の途中で落ちる() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if crate::run_alone!(issue3031_legacy_envで修正前の形へ戻り文字の途中で落ちる)
        {
            return;
        }
        let now: Vec<String> = ISSUE3031_SAME
            .iter()
            .map(|s| strip_verbatim_str(s).into_owned())
            .collect();
        let _legacy = Legacy3031Env::set();
        assert!(
            legacy_3031(),
            "テストプロセスは検証プロセスなので旧アームが効く"
        );
        for input in ISSUE3031_PANICKED {
            let got = std::panic::catch_unwind(|| strip_verbatim_str(input).into_owned());
            assert!(
                got.is_err(),
                "旧アームで {input:?} が panic しない（注入が効いていない）"
            );
        }
        let got = std::panic::catch_unwind(|| {
            relative_under(Path::new(r"\\?\D:\開発"), Path::new("D:/開発/app/src"))
        });
        assert!(got.is_err(), "旧アームでは比較用の剥がしも落ちる");
        for (input, want) in ISSUE3031_SAME.iter().zip(&now) {
            let got = std::panic::catch_unwind(|| strip_verbatim_str(input).into_owned());
            assert_eq!(got.ok().as_ref(), Some(want), "{input:?} は修正前後で同じ");
        }
    }

    #[test]
    fn 解決できないパスは入力をそのまま返す() {
        let missing = Path::new("/tako-970-does-not-exist/nope");
        assert!(canonicalize(missing).is_err());
        assert_eq!(canonicalize_or_self(missing), missing);
    }
}
