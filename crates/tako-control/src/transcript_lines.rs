//! transcript_lines — 会話ログの行の読み方の 1 実装（#3050）
//!
//! 会話ログ（claude の transcript `.jsonl`・codex の rollout・agy の会話ログ）を読む所は、すべて
//! ここで行に切って文字列にする:
//!
//! - 行は改行（`\n`）の**バイト**で区切る。改行で終わる行は改行と、その直前の `\r` を 1 つ落とす
//!   （`BufRead::lines` と同じ切り方）。最後の行は改行で終わらないこともある（書きかけ）
//! - **UTF-8 でない行も読みを打ち切らない**。UTF-8 でないバイトは U+FFFD（`�`）へ置き換えてから返す。
//!   JSON として読めるか（文字列の中だけが壊れているか）は呼び手の解析が決め、読めない行は
//!   その行だけ飛ばす（呼び手の今の扱いのまま）
//! - 読みの失敗（I/O のエラー）ではそこで止まる（[`Lines::stopped`] で分かる）
//!
//! ## なぜ要るのか
//!
//! 修正前は `BufReader::lines().map_while(Result::ok)` で行を回していた。`lines()` は UTF-8 でない行で
//! `Err` を返し、`map_while` はそこで**読み全体を止める**。claude が多バイト文字の途中で落ちて書きかけの
//! 行が残り、次の起動がその後ろへ追記すると、UTF-8 でない行が会話の途中に残る。そうなると MCP
//! `tako_remote_messages`・スマホ・GUI のチャットは壊れた行より後ろを 1 行も出さず、送達の確認・公式
//! リンクの走査・会話カタログの見出しも壊れた行より後ろを見なかった。`std::fs::read_to_string`
//! （codex / agy の会話ログ・送達の確認）は 1 バイトでも UTF-8 でなければファイル全体を読めなかった。
//!
//! A/B（`TAKO_3050_LEGACY=1`。検証プロセスの内側でだけ読む）で修正前の読み（UTF-8 でない行で打ち切る・
//! ファイル全体を読めない）へ戻せる。門は [`issue3050_legacy`] の 1 か所。

use std::io::BufRead;
use std::path::Path;

/// #3050 の A/B の env（`1` = 修正前と同じく、UTF-8 でない行で読みを打ち切る）
pub const LEGACY_ENV: &str = "TAKO_3050_LEGACY";

/// #3050 の読み方を使わず、修正前と同じく UTF-8 でない行で読みを打ち切るか（**門はここ 1 か所**）。
/// 検証プロセスでなければ常に偽（本番の GUI・daemon・CLI では env を読まない）。値は覚えない
/// （テストが `run_alone!` の子で切り替えられるよう、呼ぶたびに読む）
pub fn issue3050_legacy() -> bool {
    legacy_in(tako_core::paths::is_verification_process())
}

/// [`issue3050_legacy`] の本体（門の答えを受ける。本番 = 偽で env を読まないことをテストが直に確かめる）
fn legacy_in(verification: bool) -> bool {
    if !verification {
        return false;
    }
    matches!(
        std::env::var(LEGACY_ENV).ok().as_deref().map(str::trim),
        Some("1" | "true" | "on")
    )
}

/// 読みを途中で止めた理由（[`Lines::stopped`]）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// 読みの失敗（I/O のエラー）
    Io,
    /// A/B（[`LEGACY_ENV`]）で UTF-8 でない行に当たった（修正前の打ち切り）
    InvalidUtf8,
}

/// 1 行のバイト（`read_until(b'\n')` が返した形）を文字列にする。
///
/// 改行で終わる行は改行と、その直前の `\r` を 1 つ落とす。UTF-8 でないバイトは U+FFFD へ置き換える。
/// `legacy`（A/B）では UTF-8 でなければ `None`（呼び手はそこで読みを打ち切る = 修正前の `lines()` の `Err`）
pub fn decode_line(mut raw: Vec<u8>, legacy: bool) -> Option<String> {
    if raw.last() == Some(&b'\n') {
        raw.pop();
        if raw.last() == Some(&b'\r') {
            raw.pop();
        }
    }
    match String::from_utf8(raw) {
        Ok(line) => Some(line),
        Err(_) if legacy => None,
        Err(e) => Some(lossy_text(e.as_bytes()).into_owned()),
    }
}

/// 会話ログを改行で区切った行の並び（[`lines`]）
pub struct Lines<R> {
    reader: R,
    legacy: bool,
    stopped: Option<Stop>,
    done: bool,
}

/// 会話ログを行に切る（UTF-8 でない行も打ち切らない。A/B の門はここで 1 回読む）
pub fn lines<R: BufRead>(reader: R) -> Lines<R> {
    Lines::with_legacy(reader, issue3050_legacy())
}

impl<R> Lines<R> {
    /// 門の答えを受けて作る（[`lines`] とテスト用）
    pub(crate) fn with_legacy(reader: R, legacy: bool) -> Self {
        Self {
            reader,
            legacy,
            stopped: None,
            done: false,
        }
    }

    /// 末尾まで読まずに止まったなら、その理由（最後まで読んだ・まだ読んでいる途中なら `None`）
    pub fn stopped(&self) -> Option<Stop> {
        self.stopped
    }
}

impl<R: BufRead> Iterator for Lines<R> {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        if self.done {
            return None;
        }
        let mut raw = Vec::new();
        // `read_until` は `Interrupted` を中で読み直す（`BufRead::lines` と同じ）
        match self.reader.read_until(b'\n', &mut raw) {
            Ok(0) => {
                self.done = true;
                None
            }
            Ok(_) => {
                let line = decode_line(raw, self.legacy);
                if line.is_none() {
                    self.done = true;
                    self.stopped = Some(Stop::InvalidUtf8);
                }
                line
            }
            Err(_) => {
                self.done = true;
                self.stopped = Some(Stop::Io);
                None
            }
        }
    }
}

/// バイト列を文字列にする（UTF-8 でないバイトは U+FFFD。UTF-8 として正しければ写さない）。
/// 行の区切りは変えない（改行は 1 バイトの文字で、UTF-8 でない並びに呑まれないので、全体を直してから
/// 切っても、切ってから行ごとに直しても同じ）。**位置で切るならバイトで切ってから直す**
/// （直してから切ると、前にある UTF-8 でないバイトが U+FFFD = 3 バイトに膨らんで位置がずれる）
pub fn lossy_text(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(bytes)
}

/// 会話ログのファイル全体のバイト。A/B では UTF-8 でなければ `InvalidData` の `Err`
/// （修正前の `std::fs::read_to_string` と同じく、ファイル全体を読めない）
pub fn read_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    let bytes = std::fs::read(path)?;
    if issue3050_legacy() && std::str::from_utf8(&bytes).is_err() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        ));
    }
    Ok(bytes)
}

/// 会話ログのファイル全体を文字列で読む（UTF-8 でないバイトは U+FFFD。A/B では修正前と同じく読めない）
pub fn read_to_string(path: &Path) -> std::io::Result<String> {
    let bytes = read_bytes(path)?;
    Ok(String::from_utf8(bytes).unwrap_or_else(|e| lossy_text(e.as_bytes()).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 修正前の読み（`BufRead::lines().map_while(Result::ok)`）
    fn before(bytes: &[u8]) -> Vec<String> {
        bytes.lines().map_while(Result::ok).collect()
    }

    fn read(bytes: &[u8], legacy: bool) -> (Vec<String>, Option<Stop>) {
        let mut lines = Lines::with_legacy(bytes, legacy);
        let out: Vec<String> = lines.by_ref().collect();
        (out, lines.stopped())
    }

    #[test]
    fn utf8でない行も打ち切らずに置き換えて返す() {
        let bytes: &[u8] = b"a\n{\"t\":\"\xe3\x81\"}\nb\n";
        let (got, stopped) = read(bytes, false);
        assert_eq!(got, vec!["a", "{\"t\":\"\u{FFFD}\"}", "b"]);
        assert_eq!(stopped, None);
        // 修正前は壊れた行で止まり、後ろの `b` を出さない
        assert_eq!(before(bytes), vec!["a"]);
    }

    #[test]
    fn legacyは修正前と同じ位置で打ち切る() {
        let bytes: &[u8] = b"a\n{\"t\":\"\xe3\x81\"}\nb\n";
        let (got, stopped) = read(bytes, true);
        assert_eq!(got, before(bytes));
        assert_eq!(stopped, Some(Stop::InvalidUtf8));
    }

    #[test]
    fn 切り方はbufreadのlinesと同じ() {
        // CRLF・改行の無い最後の行・`\r` で終わる最後の行・空行・改行だけ・空・BOM
        let cases: &[&[u8]] = &[
            b"a\r\nb\r\n",
            b"a\nb",
            b"a\nb\r",
            b"a\n\n\nb\n",
            b"\n\n",
            b"",
            b"\xef\xbb\xbfa\nb\n",
            b"a\r\r\nb\n",
            b"\r\n",
        ];
        for bytes in cases {
            assert_eq!(read(bytes, false).0, before(bytes), "{bytes:?}");
            assert_eq!(read(bytes, true).0, before(bytes), "{bytes:?}");
        }
    }

    #[test]
    fn 行ごとに直すのと全体を直してから切るのは同じ() {
        // 改行の直前・`\r` の直前・行頭・最後の行（改行なし）の壊れた並び
        let bytes: &[u8] = b"\xe3\x81\n\xff\r\nx\xe3\r\n\xf0\x9f\x8e\n\xe3\x81\x82\xe3";
        let whole = lossy_text(bytes);
        let mut by_whole: Vec<String> = whole.split('\n').map(str::to_string).collect();
        let n = by_whole.len();
        for (i, line) in by_whole.iter_mut().enumerate() {
            if i + 1 < n && line.ends_with('\r') {
                line.pop();
            }
        }
        // 最後の行は改行で終わらないので `\r` も残す（この並びでは `\r` で終わらない）
        let (got, _) = read(bytes, false);
        assert_eq!(got, by_whole);
        assert_eq!(got.last().map(String::as_str), Some("あ\u{FFFD}"));
    }

    #[test]
    fn 読みの失敗ではそこで止まり理由が分かる() {
        struct Failing(Vec<u8>, bool);
        impl std::io::Read for Failing {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.1 {
                    return Err(std::io::Error::other("架空の読みの失敗"));
                }
                self.1 = true;
                let n = self.0.len().min(buf.len());
                buf[..n].copy_from_slice(&self.0[..n]);
                Ok(n)
            }
        }
        let reader = std::io::BufReader::new(Failing(b"a\nb\n".to_vec(), false));
        let mut lines = Lines::with_legacy(reader, false);
        let got: Vec<String> = lines.by_ref().collect();
        assert_eq!(got, vec!["a", "b"]);
        assert_eq!(lines.stopped(), Some(Stop::Io));
    }

    #[test]
    fn ファイル全体の読みはutf8でなくても読める() {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-lines-3050");
        let path = scratch.path().join("c.jsonl");
        std::fs::write(&path, b"a\n\xe3\x81\nb\n").unwrap();
        assert_eq!(read_to_string(&path).unwrap(), "a\n\u{FFFD}\nb\n");
        // 修正前の読みはファイル全体を読めなかった
        assert!(std::fs::read_to_string(&path).is_err());
        assert!(read_to_string(&scratch.path().join("無い.jsonl")).is_err());
    }

    #[test]
    fn 門は検証プロセスの外ではenvを読まない() {
        assert!(!legacy_in(false));
    }

    #[test]
    fn legacyの門はenvで切り替わりファイル全体の読みも修正前へ戻る() {
        if tako_core::run_alone!(legacyの門はenvで切り替わりファイル全体の読みも修正前へ戻る)
        {
            return;
        }
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-lines-3050");
        let path = scratch.path().join("c.jsonl");
        std::fs::write(&path, b"a\n\xe3\x81\nb\n").unwrap();
        assert!(!issue3050_legacy());
        assert_eq!(
            lines(
                std::fs::File::open(&path)
                    .map(std::io::BufReader::new)
                    .unwrap()
            )
            .count(),
            3
        );
        std::env::set_var(LEGACY_ENV, "1");
        assert!(issue3050_legacy());
        let mut legacy = lines(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
        assert_eq!(legacy.by_ref().collect::<Vec<_>>(), vec!["a"]);
        assert_eq!(legacy.stopped(), Some(Stop::InvalidUtf8));
        let err = read_to_string(&path).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        // UTF-8 として正しいファイルは A/B でも同じに読める
        std::fs::write(&path, "a\nあ\n").unwrap();
        assert_eq!(read_to_string(&path).unwrap(), "a\nあ\n");
        std::env::remove_var(LEGACY_ENV);
    }
}
