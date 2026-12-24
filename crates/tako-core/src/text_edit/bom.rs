//! ファイルの先頭の UTF-8 BOM を、本文から外して印として持つ（Issue #3190）。
//!
//! ## 何が起きていたか
//!
//! 編集バッファは BOM（`EF BB BF` = U+FEFF）を本文の 1 文字目として持っていた。先頭
//! （オフセット 0）は BOM の**前**なので、1 行目の頭で打つと BOM が文の途中へ押し出され、
//! 自動保存がそのまま書く。Python は `invalid non-printable character U+FEFF`・JSON は 1 行目で
//! 解釈に失敗し、画面には出ない文字なので利用者には理由が分からない。先頭の Delete は、
//! 画面では何も変わらずに BOM だけを消していた
//!
//! ## 決めごと
//!
//! - `TextBuffer` の本文は**先頭の BOM を 1 個外したもの**で、BOM があったかは印
//!   （`TextBuffer::bom`）で持つ。位置（カーソル・選択・検索・行と桁・言語サーバへ渡す位置）は
//!   すべて本文で数えるので、BOM を避ける分岐はどこにも要らない
//! - 保存・基準との比較・SSH 先へ送る中身・横断置換の指紋は、印に従って BOM を付け直した全文
//!   （[`TextBuffer::file_text`]）で行う。外の誰かが **BOM だけ**を付けた / 消したのも
//!   外部変更として見つかる
//! - 印が変わるのは**ディスクの中身を取り込んだとき**（開く・読み直し）だけ。編集・全文の差し替え・
//!   undo / redo では変わらない（文字コードの属性で、打った文字ではない）。読み直しで BOM が
//!   付いた / 消えた後の undo は本文だけを戻し、以後の保存はディスクの今の姿を保つ
//! - 外すのは先頭の 1 個だけ（[`crate::text::strip_bom`]）。2 個目と文中の U+FEFF は本文として残す
//! - ファイルを編集せずに読む側（プレビューの表示・言語サーバへ渡すディスクの中身）も
//!   [`file_body`] で同じ本文を作る。片方だけ外すと 1 行目の桁が食い違う

use std::borrow::Cow;

use super::TextBuffer;

/// #3190 の A/B の env（`1` = 修正前と同じく、BOM を本文の 1 文字目として持つ）
pub const ISSUE3190_LEGACY_ENV: &str = "TAKO_3190_LEGACY";

pub(super) const BOM: &str = "\u{feff}";

/// #3190 の直しを使わず修正前へ戻すか（**門はここ 1 か所**）。
/// 検証プロセスでなければ常に偽（本番の GUI では env を読まない）
fn issue3190_legacy() -> bool {
    issue3190_legacy_in(crate::paths::is_verification_process())
}

/// [`issue3190_legacy`] の本体（門の答えを受ける。本番 = 偽で env を読まないことをテストが直に確かめる）
fn issue3190_legacy_in(verification: bool) -> bool {
    verification
        && matches!(
            std::env::var(ISSUE3190_LEGACY_ENV)
                .ok()
                .as_deref()
                .map(str::trim),
            Some("1" | "true" | "on")
        )
}

/// ファイルの全文を（BOM の有無, 本文）へ分ける
pub(super) fn split(file: &str) -> (bool, &str) {
    if issue3190_legacy() {
        return (false, file);
    }
    let body = crate::text::strip_bom(file);
    (body.len() != file.len(), body)
}

/// 本文に印を付け直して、ファイルの全文にする
pub(super) fn join(bom: bool, body: &str) -> Cow<'_, str> {
    if bom {
        Cow::Owned([BOM, body].concat())
    } else {
        Cow::Borrowed(body)
    }
}

/// ファイルの全文のうち、編集バッファが本文として持つ部分（先頭の BOM を 1 個外したもの）
pub fn file_body(file: &str) -> &str {
    split(file).1
}

impl TextBuffer {
    /// 今保存したらファイルになる全文（先頭の BOM 込み）。
    ///
    /// 位置を数える相手は [`TextBuffer::text`]。これはディスクの中身と突き合わせる・
    /// ファイルとして外へ出すときに使う
    pub fn file_text(&self) -> Cow<'_, str> {
        join(self.bom, &self.text)
    }

    /// ファイルの中身 `bytes` が、今保存したときの中身と同じか（写しを作らずに比べる）
    pub(super) fn matches_file(&self, bytes: &[u8]) -> bool {
        let body = if self.bom {
            bytes.strip_prefix(BOM.as_bytes())
        } else {
            Some(bytes)
        };
        body == Some(self.text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_residue::ScratchDir;

    /// 1 個だけ外す。付け直すと元へ戻る
    #[test]
    fn 外して付け直すと元の全文へ戻る() {
        for (file, bom, body) in [
            ("", false, ""),
            ("a", false, "a"),
            ("\u{feff}", true, ""),
            ("\u{feff}a\r\n", true, "a\r\n"),
            ("\u{feff}\u{feff}a", true, "\u{feff}a"),
            ("a\u{feff}", false, "a\u{feff}"),
        ] {
            assert_eq!(split(file), (bom, body), "{file:?}");
            assert_eq!(file_body(file), body, "{file:?}");
            assert_eq!(join(bom, body), file, "{file:?}");
        }
    }

    /// 全文の比較は写しを作る比較と同じ答えになる（BOM だけの違いも違い）
    #[test]
    fn ファイルとの比較は全文の比較と一致する() {
        let files = [
            "",
            "a",
            "\u{feff}",
            "\u{feff}a",
            "\u{feff}\u{feff}a",
            "a\u{feff}",
        ];
        for opened in files {
            let buffer = TextBuffer::from_text("a.txt".into(), opened.into());
            assert_eq!(buffer.file_text(), opened);
            assert!(!buffer.dirty(), "{opened:?}");
            for disk in files {
                assert_eq!(
                    buffer.matches_file(disk.as_bytes()),
                    opened == disk,
                    "{opened:?} と {disk:?}"
                );
            }
        }
    }

    /// 貼り付けで本文の頭に U+FEFF が入っても、印と取り違えない（BOM を勝手に増やさない）
    #[test]
    fn 貼り付けた先頭の不可視文字を印と取り違えない() {
        let dir = ScratchDir::new("bom-3190-pasted");
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "a\n").unwrap();
        let mut buffer = TextBuffer::open(&path).unwrap();
        buffer.insert("\u{feff}");
        for _ in 0..2 {
            buffer.save().unwrap();
            assert!(!buffer.dirty());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "\u{feff}a\n");
        }
        assert!(buffer.undo());
        buffer.save().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\n");
    }

    /// 本番（検証プロセスでない）では A/B の env を読まない
    #[test]
    fn 本番ではabの口が効かない() {
        if crate::run_alone!(本番ではabの口が効かない) {
            return;
        }
        std::env::set_var(ISSUE3190_LEGACY_ENV, "1");
        assert!(!issue3190_legacy_in(false), "本番で修正前へ戻った");
        assert!(issue3190_legacy_in(true));
        assert_eq!(split("\u{feff}a"), (false, "\u{feff}a"), "修正前の持ち方");
        std::env::set_var(ISSUE3190_LEGACY_ENV, "0");
        assert!(!issue3190_legacy_in(true));
    }
}
