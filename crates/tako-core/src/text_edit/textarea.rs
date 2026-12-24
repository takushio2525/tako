//! ブラウザの編集欄（`<textarea>`）から戻ってきた本文を、元のファイルの改行と BOM へ合わせ直す（Issue #3192）。
//!
//! ## 何が起きていたか
//!
//! スマホの `#/files` の編集欄は `<textarea>` で、その `value` は CRLF と単独の CR を LF に直して返す
//! （HTML の仕様）。届いた本文をそのまま書いていたので、CRLF のファイルを 1 文字直して保存すると、
//! 触っていない行も含めて全部の改行が LF に変わった。先頭の BOM（画面には出ない文字）の前に打つと、
//! BOM が文の途中へ押し出された（PC の編集モードの #3190 と同じ壊れ方）
//!
//! ## 決めごと
//!
//! - **触っていない行の改行は 1 バイトも変えない**。変わった行と増えた行は、ファイルの多数派の改行にする
//!   （単独の CR も数える。同数なら LF → CRLF → CR の順）。行の区切り方は `<textarea>` と同じ
//! - 改行を合わせるために行の中身と数を変えない（書いた中身を編集欄で開き直すと、届いた本文になる）
//! - 改行が 1 種類しか無いファイルは、突き合わせずにその改行へ揃える。突き合わせるのは混ざったファイル
//!   だけで、行の突き合わせは [`crate::text_diff::changed_regions`]（行数の 2 乗の時間もメモリも使わない。
//!   食い違いが多すぎる区間は丸ごと「変わった行」になる = 多数派の改行へ落ちる）
//! - 届いた本文に CR があれば、改行には手を入れない。`<textarea>` からは出てこない形なので、改行を
//!   選んで書いた送り手のもの
//! - BOM の有無は元のファイルに従う（`TextBuffer` と同じ。#3190）。返すのは BOM 込みの全文なので、
//!   これを `TextBuffer::set_text` へ渡して保存した中身と 1 バイトも違わない = 書いた中身の指紋を
//!   書く側に聞かずに作れる

use std::borrow::Cow;
use std::ops::Range;

use super::bom;
use crate::text_diff::changed_regions;

/// #3192 の A/B の env（`1` = 修正前と同じく、届いた本文をそのまま書く）
pub const ISSUE3192_LEGACY_ENV: &str = "TAKO_3192_LEGACY";

/// #3192 の直しを使わず修正前へ戻すか（**門はここ 1 か所**）。
/// 検証プロセスでなければ常に偽（本番の daemon では env を読まない）
fn issue3192_legacy() -> bool {
    issue3192_legacy_in(crate::paths::is_verification_process())
}

/// [`issue3192_legacy`] の本体（門の答えを受ける。本番 = 偽で env を読まないことをテストが直に確かめる）
fn issue3192_legacy_in(verification: bool) -> bool {
    verification
        && matches!(
            std::env::var(ISSUE3192_LEGACY_ENV)
                .ok()
                .as_deref()
                .map(str::trim),
            Some("1" | "true" | "on")
        )
}

/// 今の中身が `file` のファイルを編集欄で直した本文 `posted` から、ファイルへ書く全文（BOM 込み）を作る
pub fn restore_file(file: &str, posted: &str) -> String {
    if issue3192_legacy() {
        return posted.to_string();
    }
    let (marked, body) = bom::split(file);
    let posted = without_mark(marked, body, posted);
    let text = restore_line_endings(body, &posted);
    bom::join(marked, &text).into_owned()
}

/// 届いた本文から、ファイルの先頭の印だった BOM を外す
fn without_mark<'a>(marked: bool, body: &str, posted: &'a str) -> Cow<'a, str> {
    if !marked {
        // BOM の無いファイルに先頭の BOM は付けない
        let mut text = posted;
        while let (true, rest) = bom::split(text) {
            text = rest;
        }
        return Cow::Borrowed(text);
    }
    // 編集欄では BOM の前にも打てるので、印は先頭にあるとは限らない。元の本文より 1 つでも多ければ、
    // 最初の 1 個が印（印は元々どの U+FEFF よりも前にある）
    let count = |text: &str| text.matches(bom::BOM).count();
    if count(posted) > count(body) {
        Cow::Owned(posted.replacen(bom::BOM, "", 1))
    } else {
        Cow::Borrowed(posted)
    }
}

/// `posted`（改行は LF だけ）の改行を、元の本文 `body` の改行へ合わせる
fn restore_line_endings<'a>(body: &str, posted: &'a str) -> Cow<'a, str> {
    if !body.contains('\r') || posted.contains('\r') {
        return Cow::Borrowed(posted);
    }
    let lines = split_lines(body);
    let count = |ending: &str| lines.iter().filter(|line| line.1 == ending).count();
    // `max_by_key` は同数なら後ろを選ぶ
    let majority = ["\r", "\r\n", "\n"]
        .into_iter()
        .max_by_key(|ending| count(ending))
        .unwrap_or("\n");
    // 最後の行には改行が無い
    if count(majority) == lines.len() - 1 {
        return Cow::Owned(posted.replace('\n', majority));
    }

    let old: Vec<&str> = lines.iter().map(|line| line.0).collect();
    let new: Vec<&str> = posted.split('\n').collect();
    // 触っていない行の元の改行（変わった行・増えた行は `None`）
    let mut kept: Vec<Option<&str>> = vec![None; new.len()];
    // 食い違う区間の外の行は両側で 1 対 1 に等しい = 触っていない行
    let mut keep = |old_from: usize, new: Range<usize>| {
        for (line, kept) in lines[old_from..].iter().zip(&mut kept[new]) {
            // 元のファイルの最後の行（改行が無い）の後ろへ行が足されたら、その改行は増えたもの
            *kept = (!line.1.is_empty()).then_some(line.1);
        }
    };
    let (mut at_old, mut at_new) = (0, 0);
    for region in changed_regions(&old, &new) {
        keep(at_old, at_new..region.new.start);
        (at_old, at_new) = (region.old.end, region.new.end);
    }
    keep(at_old, at_new..new.len());

    let mut endings: Vec<&str> = kept.iter().map(|kept| kept.unwrap_or(majority)).collect();
    // 最後の行には改行を付けない
    for i in 1..new.len().saturating_sub(1) {
        // CR の行のすぐ後ろへ LF の空の行が来ると、続けて書いた 2 つが CRLF 1 つに化けて行が消える。
        // 片方を CRLF にして行の数を守る（なるべく触っていない行の側を変えない）
        if endings[i - 1] == "\r" && new[i].is_empty() && endings[i] == "\n" {
            let at = if kept[i - 1].is_none() { i - 1 } else { i };
            endings[at] = "\r\n";
        }
    }

    let mut out = String::with_capacity(posted.len() + new.len());
    for (i, line) in new.iter().enumerate() {
        out.push_str(line);
        if i + 1 < new.len() {
            out.push_str(endings[i]);
        }
    }
    Cow::Owned(out)
}

/// 本文を（行の中身, 行末の改行）へ割る。最後の行の改行は空（末尾が改行なら空の行が最後に付く）
fn split_lines(text: &str) -> Vec<(&str, &str)> {
    let mut lines = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(['\r', '\n']) {
        let len = if rest[at..].starts_with("\r\n") { 2 } else { 1 };
        lines.push((&rest[..at], &rest[at..at + len]));
        rest = &rest[at + len..];
    }
    lines.push((rest, ""));
    lines
}

#[cfg(test)]
mod tests {
    use super::super::TextBuffer;
    use super::*;

    /// `<textarea>` の `value` が返す形
    fn textarea_value(text: &str) -> String {
        text.replace("\r\n", "\n").replace('\r', "\n")
    }

    /// (元のファイル, 届いた本文, 書く中身)
    const CASES: &[(&str, &str, &str)] = &[
        // CRLF だけ: 直す・足す・消す・入れ替える・全部書き換える
        ("a\r\nb\r\nc\r\n", "Xa\nb\nc\n", "Xa\r\nb\r\nc\r\n"),
        ("a\r\nb\r\n", "a\nnew\nb\n", "a\r\nnew\r\nb\r\n"),
        ("a\r\nb\r\nc\r\n", "a\nc\n", "a\r\nc\r\n"),
        ("a\r\nb\r\nc\r\n", "b\na\nc\n", "b\r\na\r\nc\r\n"),
        ("a\r\nb\r\n", "x\ny\nz", "x\r\ny\r\nz"),
        ("a\r\nb\r\n", "", ""),
        // 末尾の改行の有無は届いた本文に従う
        ("a\r\nb", "a\nbX", "a\r\nbX"),
        ("a\r\nb", "a\nb\n", "a\r\nb\r\n"),
        ("a\r\nb\r\n", "a\nb", "a\r\nb"),
        // 混在: 触っていない行は元のまま・変わった行と増えた行は多数派
        ("a\r\nb\nc\rd\r\n", "a\nb\nc\ndX\n", "a\r\nb\nc\rdX\r\n"),
        ("a\r\nb\nc\rd\r\n", "a\nbX\nc\nd\n", "a\r\nbX\r\nc\rd\r\n"),
        ("a\nb\r\nc\n", "a\nbX\nc\n", "a\nbX\nc\n"),
        ("a\r\nb\nc\r\n", "a\nb\nnew\nc\n", "a\r\nb\nnew\r\nc\r\n"),
        ("a\r\nb\nc\r\n", "a\nc\n", "a\r\nc\r\n"),
        // 離れた 2 か所を直しても、あいだの行は元のまま
        (
            "a\r\nb\nc\r\nd\ne\r\n",
            "aX\nb\nc\nd\neX\n",
            "aX\r\nb\nc\r\nd\neX\r\n",
        ),
        // 同数なら LF、CRLF と CR なら CRLF
        ("a\r\nb\n", "a\nb\nc\n", "a\r\nb\nc\n"),
        ("a\r\nb\r", "a\nb\nc\n", "a\r\nb\rc\r\n"),
        // 改行の無い最後の行の後ろへ足すと、その改行は増えたもの
        ("a\nb\r\nc\r\nd", "a\nb\nc\nd\ne", "a\nb\r\nc\r\nd\r\ne"),
        // 単独の CR だけ
        ("a\rb\r", "a\nbX\n", "a\rbX\r"),
        // `\r\r\n` は CR と CRLF の 2 つ（編集欄でも 2 行になる）
        ("a\r\r\nb\r\n", "a\n\nbX\n", "a\r\r\nbX\r\n"),
        // CR の行の後ろへ LF の空の行が来ても、2 つが CRLF 1 つに化けない（足した・あいだの行を消した）
        ("a\rb\nc\n", "a\n\nb\nc\n", "a\r\r\nb\nc\n"),
        ("a\rx\n\nb\n", "a\n\nb\n", "a\r\r\nb\n"),
        ("a\n\nb\rc\rd\r", "X\n\nb\nc\nd\n", "X\r\n\nb\rc\rd\r"),
        // LF だけ・改行なし・空は届いたまま
        ("a\nb\n", "a\nbX\n", "a\nbX\n"),
        ("a", "a\nb", "a\nb"),
        ("", "x\ny\n", "x\ny\n"),
        // 改行を選んで書いた送り手（CR を含む）の本文は変えない
        ("a\r\nb\r\n", "a\r\nb\n", "a\r\nb\n"),
        ("a\nb\n", "a\r\nb\r\n", "a\r\nb\r\n"),
        // BOM: 残した・消した・前に打った（行ごと足した）・全部消した
        ("\u{feff}a\nb\n", "\u{feff}a\nbX\n", "\u{feff}a\nbX\n"),
        ("\u{feff}a\nb\n", "aX\nb\n", "\u{feff}aX\nb\n"),
        (
            "\u{feff}a\r\nb\r\n",
            "X\u{feff}a\nb\n",
            "\u{feff}Xa\r\nb\r\n",
        ),
        ("\u{feff}a\r\n", "X\n\u{feff}a\n", "\u{feff}X\r\na\r\n"),
        ("\u{feff}a\r\n", "", "\u{feff}"),
        // 2 個目と文中の U+FEFF は本文として残す
        (
            "\u{feff}\u{feff}a\n",
            "\u{feff}\u{feff}aX\n",
            "\u{feff}\u{feff}aX\n",
        ),
        (
            "\u{feff}a\u{feff}b\n",
            "\u{feff}a\u{feff}bX\n",
            "\u{feff}a\u{feff}bX\n",
        ),
        // BOM の無いファイルには付けない
        ("a\n", "\u{feff}aX\n", "aX\n"),
        ("a\n", "\u{feff}\u{feff}aX\n", "aX\n"),
    ];

    #[test]
    fn 触っていない行の改行とbomを元のファイルへ合わせる() {
        for (file, posted, want) in CASES {
            assert_eq!(restore_file(file, posted), *want, "{file:?} へ {posted:?}");
        }
    }

    /// 何も直していない本文を送ると、元のファイルと 1 バイトも違わない
    #[test]
    fn 直していなければ元のファイルのまま() {
        for (file, ..) in CASES {
            assert_eq!(restore_file(file, &textarea_value(file)), *file, "{file:?}");
        }
    }

    /// 返した全文を編集バッファへ渡して保存した中身と一致する（応答の検証子はこれを前提に作る）
    #[test]
    fn 編集バッファへ渡して保存した中身と一致する() {
        for (file, posted, _) in CASES {
            let written = restore_file(file, posted);
            let mut buffer = TextBuffer::from_text("a.txt".into(), (*file).to_string());
            buffer.set_text(written.clone());
            assert_eq!(buffer.file_text(), written, "{file:?} へ {posted:?}");
        }
    }

    /// 決まった手順で作る擬似乱数（xorshift）
    fn next(seed: &mut u64) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 8) as usize
    }

    /// 同じ行ばかりの混在ファイル（行ごとに中身と改行を選ぶ）
    fn repetitive_file(seed: &mut u64) -> Vec<(&'static str, &'static str)> {
        let mut lines: Vec<(&str, &str)> = Vec::new();
        for _ in 0..2 + next(seed) % 30 {
            let text = ["", "}", "x"][next(seed) % 3];
            let mut ending = ["\n", "\r\n", "\r"][next(seed) % 3];
            // CR の行の後ろの LF の空の行は、書いた時点で CRLF 1 つになる = その形のファイルは無い
            if text.is_empty() && ending == "\n" && lines.last().is_some_and(|l| l.1 == "\r") {
                ending = "\r\n";
            }
            lines.push((text, ending));
        }
        lines
    }

    fn joined(lines: &[(&str, &str)]) -> String {
        lines.iter().flat_map(|&(text, end)| [text, end]).collect()
    }

    /// 1 行だけ直したとき、直した行より前と後ろは改行まで元のまま
    #[test]
    fn 同じ行が何度も出ても直した行の外は変わらない() {
        let mut seed = 0x3192_u64;
        for _ in 0..500 {
            let lines = repetitive_file(&mut seed);
            let file = joined(&lines);
            let at = next(&mut seed) % lines.len();
            let mut edited = lines.clone();
            edited[at].0 = "edited";
            let posted = textarea_value(&joined(&edited));
            let written = restore_file(&file, &posted);
            assert_eq!(textarea_value(&written), posted, "{file:?} の {at} 行目");
            let (head, tail) = (joined(&lines[..at]), joined(&lines[at + 1..]));
            assert!(
                written.starts_with(&format!("{head}edited")) && written.ends_with(&tail),
                "{file:?} の {at} 行目を直した: {written:?}"
            );
        }
    }

    /// 行を足す・消す・入れ替えるを重ねても、書いた中身を編集欄で開き直すと届いた本文になる
    /// （改行を合わせるために、行の中身と数を変えない）
    #[test]
    fn 書いた中身を開き直すと届いた本文になる() {
        let mut seed = 0x51_3192_u64;
        for _ in 0..2_000 {
            let lines = repetitive_file(&mut seed);
            let mut edited: Vec<&str> = lines.iter().map(|line| line.0).collect();
            for _ in 0..1 + next(&mut seed) % 4 {
                let at = next(&mut seed) % edited.len().max(1);
                match next(&mut seed) % 4 {
                    0 => edited.insert(at.min(edited.len()), ["", "x", "new"][next(&mut seed) % 3]),
                    1 if !edited.is_empty() => drop(edited.remove(at)),
                    2 if !edited.is_empty() => edited.swap(0, at),
                    _ => {}
                }
            }
            let mut posted = edited.join("\n");
            if next(&mut seed).is_multiple_of(2) {
                posted.push('\n');
            }
            let file = joined(&lines);
            let written = restore_file(&file, &posted);
            assert_eq!(textarea_value(&written), posted, "{file:?}: {written:?}");
        }
    }

    /// 数万行の混在ファイル。離れた 2 か所の直しなら、あいだの数万行も元のまま。突き合わせの上限を超える
    /// 書き換えでも、中身は届いた本文どおりで、残った行の改行は保たれる
    #[test]
    fn 数万行の混在ファイルでも触っていない行は変わらない() {
        let count = 60_000;
        let ending = |i: usize| ["\r\n", "\n", "\r\n"][i % 3];
        let line = |i: usize| format!("line {i}");
        let file: String = (0..count).map(|i| line(i) + ending(i)).collect();
        let write = |changed: &dyn Fn(usize) -> bool, lf: bool| -> String {
            (0..count)
                .map(|i| match (changed(i), lf) {
                    (true, true) => format!("new {i}\n"),
                    (true, false) => format!("new {i}\r\n"),
                    (false, true) => line(i) + "\n",
                    (false, false) => line(i) + ending(i),
                })
                .collect()
        };
        let two = |i: usize| i == 1 || i == count - 2;
        assert!(restore_file(&file, &write(&two, true)) == write(&two, false));
        // 目印（1 回だけ出る行）で割れるので、2 行に 1 行を書き換えても残りは元のまま
        let half = |i: usize| i.is_multiple_of(2);
        assert!(restore_file(&file, &write(&half, true)) == write(&half, false));
        // 同じ行ばかりで目印が無く、書き換えが上限を超える: 多数派へ落ちるが、中身は届いたとおり
        let file: String = (0..count)
            .map(|i| ["a", "b"][i % 2].to_string() + ending(i))
            .collect();
        let posted: String = (0..count).map(|i| ["b\n", "c\n", "a\n"][i % 3]).collect();
        assert!(textarea_value(&restore_file(&file, &posted)) == posted);
    }

    /// 本番（検証プロセスでない）では A/B の env を読まない
    #[test]
    fn 本番ではabの口が効かない() {
        if crate::run_alone!(本番ではabの口が効かない) {
            return;
        }
        std::env::set_var(ISSUE3192_LEGACY_ENV, "1");
        assert!(!issue3192_legacy_in(false), "本番で修正前へ戻った");
        assert!(issue3192_legacy_in(true));
        assert_eq!(restore_file("a\r\n", "X\n"), "X\n", "修正前の書き方");
        std::env::set_var(ISSUE3192_LEGACY_ENV, "0");
        assert_eq!(restore_file("a\r\n", "X\n"), "X\r\n");
    }
}
