//! **Issue #3190**: BOM 付きの UTF-8 ファイルをどう編集しても、保存したファイルの先頭に BOM が
//! ちょうど 1 つ残り、本文の途中へ U+FEFF が混ざらない。
//!
//! 修正前は `TextBuffer` が BOM を本文の 1 文字目として持っていたので、先頭（オフセット 0）は
//! BOM の**前**だった。そこへ打つと BOM が文の途中へ押し出され、自動保存がそのまま書いた
//! （Python は `invalid non-printable character U+FEFF`・JSON は 1 行目で解釈に失敗する）。
//!
//! 判定はすべて**保存したファイルのバイト列**で行う。直す前の姿は
//! `TAKO_3190_LEGACY=1 cargo test -p tako-core --test issue3190_bom` で見られる（落ちる）。

use std::path::PathBuf;

use tako_core::test_residue::ScratchDir;
use tako_core::text_edit::{
    CursorMovement, CursorPlacement, DeleteMotion, DiskState, RangeEdit, SearchOptions, TextBuffer,
    TextEditError, TextPosition,
};

const BOM: &[u8] = b"\xEF\xBB\xBF";

fn with_bom(body: &str) -> Vec<u8> {
    [BOM, body.as_bytes()].concat()
}

struct Case {
    // 置き場はテストが終わるまで残す
    _dir: ScratchDir,
    path: PathBuf,
    buffer: TextBuffer,
}

impl Case {
    fn open(bytes: &[u8]) -> Self {
        let dir = ScratchDir::new("issue3190");
        let path = dir.path().join("a.py");
        std::fs::write(&path, bytes).unwrap();
        let buffer = TextBuffer::open(&path).unwrap();
        Self {
            _dir: dir,
            path,
            buffer,
        }
    }

    fn disk(&self) -> Vec<u8> {
        std::fs::read(&self.path).unwrap()
    }

    /// 保存して、ファイルのバイト列を返す
    fn saved(&mut self) -> Vec<u8> {
        self.buffer.save().unwrap();
        self.disk()
    }

    /// 外の誰かが書く
    fn external(&self, bytes: &[u8]) {
        std::fs::write(&self.path, bytes).unwrap();
    }
}

/// バイト列を読める形で比べる（落ちたときに U+FEFF の場所が見える）
#[track_caller]
fn assert_bytes(actual: &[u8], expected: &[u8], what: &str) {
    assert!(
        actual == expected,
        "{what}:\n  実際 {:?}\n  期待 {:?}",
        String::from_utf8_lossy(actual),
        String::from_utf8_lossy(expected),
    );
}

/// 受け入れ条件 1: 先頭で打った文字は BOM の直後に入る
#[test]
fn 先頭で打った文字はbomの直後に入る() {
    let mut case = Case::open(&with_bom("print(1)\n"));
    assert_eq!(case.buffer.cursor(), 0, "開いた直後のカーソルは先頭");
    case.buffer.insert("x = 1\n");
    assert_bytes(&case.saved(), &with_bom("x = 1\nprint(1)\n"), "打って保存");
}

/// 先頭へ行くどの移動の後に打っても同じ
#[test]
fn 先頭へ戻るどの移動の後に打ってもbomの直後に入る() {
    for movement in CursorMovement::ALL {
        let mut case = Case::open(&with_bom("ab\n"));
        case.buffer.set_cursor(1, false);
        // 行き着く先まで繰り返す（先頭へ向かう移動は必ずオフセット 0 で止まる）
        for _ in 0..8 {
            case.buffer.move_cursor(movement, false);
        }
        let at = case.buffer.cursor();
        case.buffer.insert("Z");
        let mut body = String::from("ab\n");
        body.insert(at, 'Z');
        assert_bytes(&case.saved(), &with_bom(&body), movement.name());
    }
}

/// 受け入れ条件 2: 先頭での消す操作は BOM に触らず、画面で見えている文字だけを消す
#[test]
fn 先頭で消してもbomは残る() {
    let mut case = Case::open(&with_bom("abc\n"));
    case.buffer.delete_forward();
    assert_bytes(&case.saved(), &with_bom("bc\n"), "Delete");

    let mut case = Case::open(&with_bom("abc\n"));
    case.buffer.delete_backward();
    assert_bytes(&case.saved(), &with_bom("abc\n"), "先頭の Backspace");

    let mut case = Case::open(&with_bom("abc\n"));
    case.buffer.move_cursor(CursorMovement::Right, false);
    case.buffer.delete_backward();
    assert_bytes(&case.saved(), &with_bom("bc\n"), "→ の後の Backspace");

    for motion in DeleteMotion::ALL {
        for (at, name) in [(0, "先頭"), (3, "行末")] {
            let mut case = Case::open(&with_bom("abc\n"));
            case.buffer.set_cursor(at, false);
            case.buffer.delete(motion);
            let saved = case.saved();
            assert!(
                saved.starts_with(BOM) && !saved[3..].starts_with(BOM),
                "{name}で {}: {:?}",
                motion.name(),
                String::from_utf8_lossy(&saved)
            );
        }
    }
}

/// 受け入れ条件 2: 全選択して打ち直す・全部消す・undo / redo
#[test]
fn 全選択の打ち直しと全部消すとundoでもbomは残る() {
    let original = with_bom("一行目\r\n二行目\r\n");
    let mut case = Case::open(&original);
    case.buffer.select_all();
    case.buffer.insert("new");
    assert_bytes(&case.saved(), &with_bom("new"), "全選択して打ち直し");
    case.buffer.select_all();
    case.buffer.delete_backward();
    assert_bytes(&case.saved(), BOM, "全部消す");
    // 1 段ずつ戻す / やり直すたびに保存して確かめる
    assert!(case.buffer.undo());
    assert_bytes(&case.saved(), &with_bom("new"), "undo 1 回");
    assert!(case.buffer.undo());
    assert_bytes(&case.saved(), &original, "undo 2 回");
    assert!(!case.buffer.undo(), "開いた時点より前へは戻らない");
    assert!(case.buffer.redo());
    assert_bytes(&case.saved(), &with_bom("new"), "redo 1 回");
    assert!(case.buffer.redo());
    assert_bytes(&case.saved(), BOM, "redo 2 回");
}

/// 受け入れ条件 3 と端の場合: 開いて何も変えずに保存したらバイト一致。未保存にもならない
#[test]
fn 開いて保存しただけならバイト一致() {
    for body in [
        "",
        "a",
        "a\n",
        "a\r\nb\r\n",
        "a\r\nb",
        "a\nb\r\nc\r",
        // 2 個目と文中の U+FEFF は本文として残す（剥がすのは先頭の 1 個だけ）
        "\u{feff}a\n",
        "前\u{feff}後\n",
    ] {
        for bytes in [body.as_bytes().to_vec(), with_bom(body)] {
            let mut case = Case::open(&bytes);
            assert!(!case.buffer.dirty(), "開いただけで未保存: {bytes:?}");
            assert_eq!(
                case.buffer.refresh_disk_state().unwrap(),
                DiskState::Unchanged
            );
            assert_bytes(&case.saved(), &bytes, "開いて保存");
            // 1 文字打って戻しても同じ
            case.buffer.insert("x");
            assert!(case.buffer.dirty());
            assert!(case.buffer.undo());
            assert!(!case.buffer.dirty(), "戻したのに未保存: {bytes:?}");
            assert_bytes(&case.saved(), &bytes, "打って戻して保存");
        }
    }
}

/// 受け入れ条件 3: BOM の無いファイルには、どう編集しても付かない
#[test]
fn bomの無いファイルには付かない() {
    let mut case = Case::open(b"abc\n");
    case.buffer.insert("x");
    assert_bytes(&case.saved(), b"xabc\n", "先頭で打つ");
    case.buffer.select_all();
    case.buffer.insert("y");
    assert_bytes(&case.saved(), b"y", "全選択して打ち直し");
    case.buffer.set_text("z\n".into());
    assert_bytes(&case.saved(), b"z\n", "全文の差し替え");
    // BOM 付きの本文を渡されても、ファイルに付いていなければ付けない
    case.buffer.set_text("\u{feff}w\n".into());
    assert_bytes(&case.saved(), b"w\n", "BOM 付きの本文で全文の差し替え");
}

/// 端の場合: BOM だけのファイル（3 バイト）と、BOM が 2 つ続くファイル
#[test]
fn bomだけと2つ続くファイルの先頭で打つ() {
    let mut case = Case::open(BOM);
    case.buffer.insert("a");
    assert_bytes(&case.saved(), &with_bom("a"), "BOM だけのファイル");

    // 2 個目は本文の 1 文字目。打った文字は 1 個目（ファイルの印）の直後に入る
    let mut case = Case::open(&with_bom("\u{feff}a"));
    case.buffer.insert("x");
    assert_bytes(&case.saved(), &with_bom("x\u{feff}a"), "BOM が 2 つ");
}

/// 受け入れ条件 6: 全文の差し替えは、渡した本文に BOM が付いていてもいなくても 1 つのまま
#[test]
fn 全文の差し替えでbomは1つのまま() {
    for text in ["new\r\n", "\u{feff}new\r\n"] {
        let mut case = Case::open(&with_bom("old\r\n"));
        case.buffer.set_text(text.into());
        assert_bytes(&case.saved(), &with_bom("new\r\n"), "差し替えて保存");
        assert!(case.buffer.undo());
        assert_bytes(&case.saved(), &with_bom("old\r\n"), "undo");
        assert!(case.buffer.redo());
        assert_bytes(&case.saved(), &with_bom("new\r\n"), "redo");
    }
    // 今と同じ本文なら、BOM の有無によらず未保存にならない
    for text in ["same\n", "\u{feff}same\n"] {
        let mut case = Case::open(&with_bom("same\n"));
        case.buffer.set_text(text.into());
        assert!(!case.buffer.dirty(), "{text:?}");
    }
}

/// 受け入れ条件 5: 1 行目の行・桁は見えている本文で数える（BOM の 3 バイトを数えない）
#[test]
fn 一行目の行と桁はbomを数えない() {
    let mut case = Case::open(&with_bom("abc abc\nabc\n"));
    assert_eq!(case.buffer.cursor_position(), TextPosition::new(1, 0));
    case.buffer
        .set_cursor_placement(&CursorPlacement {
            cursor: TextPosition::new(1, 7),
            select_to: None,
            expected_version: None,
        })
        .unwrap();
    assert_eq!(case.buffer.cursor(), 7, "1 行目の行末");
    // 検索のヒットの桁
    let hits: Vec<_> = case
        .buffer
        .find_all("abc", SearchOptions::DEFAULT)
        .iter()
        .map(|hit| case.buffer.line_byte_col(hit.start))
        .collect();
    assert_eq!(hits, vec![(0, 0), (0, 4), (1, 0)]);
    // 範囲の置き換え
    case.buffer
        .replace_position_range(&RangeEdit {
            start: TextPosition::new(1, 0),
            end: TextPosition::new(1, 3),
            text: "X".into(),
            expected_version: None,
        })
        .unwrap();
    assert_bytes(&case.saved(), &with_bom("X abc\nabc\n"), "範囲の置き換え");
    assert_eq!(
        case.buffer.replace_all("abc", "Y", SearchOptions::DEFAULT),
        2
    );
    assert_bytes(&case.saved(), &with_bom("X Y\nY\n"), "全置換");
}

/// 受け入れ条件 4: 自分の保存の後は「外で変わった」にならない
#[test]
fn 自分の保存の後に競合を出さない() {
    let mut case = Case::open(&with_bom("a\n"));
    for key in ["x", "y", "z"] {
        case.buffer.insert(key);
        let disk = case.saved();
        assert!(!case.buffer.dirty());
        assert_eq!(
            case.buffer.observe_disk(Some(&disk)),
            DiskState::Unchanged,
            "自分の保存を外部変更と数えた"
        );
    }
    // 外で自分の未保存の本文と同じ中身（BOM 込み）に書かれたら競合にしない
    case.buffer.insert("w");
    let mine = with_bom("xyzwa\n");
    case.external(&mine);
    assert_eq!(
        case.buffer.refresh_disk_state().unwrap(),
        DiskState::Unchanged
    );
    assert!(!case.buffer.dirty());
    assert_bytes(&case.saved(), &mine, "取り込んだ後の保存");
}

/// 受け入れ条件 4: 外で BOM だけが付いた / 消えたのも外部変更。未編集なら追従し、
/// 以後の保存はディスクの今の姿（付いた / 消えた）を保つ
#[test]
fn 外でbomだけが変わったら追従して以後の保存で保つ() {
    let (plain, marked) = (b"a\n".to_vec(), with_bom("a\n"));
    for (before, after, prefix) in [(&plain, &marked, BOM), (&marked, &plain, &b""[..])] {
        let mut case = Case::open(before);
        // 追従より前の編集を 1 つ積んでおく（この undo が BOM を戻さないことを見る）
        case.buffer.insert("x");
        case.saved();
        case.external(&[prefix, b"xa\n"].concat());
        assert_eq!(
            case.buffer.refresh_disk_state().unwrap(),
            DiskState::Changed,
            "BOM だけの変化を見落とした: {after:?}"
        );
        case.buffer.reload_from_disk().unwrap();
        assert!(!case.buffer.dirty(), "追従したのに未保存");
        assert_eq!(case.buffer.text(), "xa\n");
        assert!(
            !case.buffer.reload_undone(),
            "本文は動いていないので戻す読み直しも無い"
        );
        // 追従した後の undo は本文だけを戻す（BOM はディスクの今の姿のまま）
        assert!(case.buffer.undo());
        assert!(!case.buffer.reload_undone());
        assert_bytes(&case.saved(), after, "追従 → undo → 保存");
        assert!(case.buffer.redo());
        assert_bytes(
            &case.saved(),
            &[prefix, b"xa\n"].concat(),
            "追従 → redo → 保存",
        );
    }
}

/// 外で BOM と本文が一緒に変わった回の undo: 本文は外部変更より前の版へ戻り（#1833 の扱い）、
/// BOM はディスクの今の姿のまま
#[test]
fn 外でbomと本文が変わった後のundoは本文だけを戻す() {
    let mut case = Case::open(b"a\n");
    case.external(&with_bom("b\n"));
    case.buffer.reload_from_disk().unwrap();
    assert_eq!(case.buffer.text(), "b\n");
    assert!(case.buffer.undo());
    assert_eq!(case.buffer.text(), "a\n");
    assert!(case.buffer.reload_undone(), "外部変更より前の版（#1833）");
    // 明示の保存は「自分の版を選んだ」操作として通る
    assert_bytes(&case.saved(), &with_bom("a\n"), "undo → 明示の保存");
}

/// 未保存の変更があるあいだに外で BOM だけが変わったら、黙って上書きせず競合にする
#[test]
fn 未保存のまま外でbomだけが変わったら競合にする() {
    for (before, after) in [
        (b"a\n".to_vec(), with_bom("a\n")),
        (with_bom("a\n"), b"a\n".to_vec()),
    ] {
        let mut case = Case::open(&before);
        case.buffer.insert("x");
        case.external(&after);
        assert_eq!(
            case.buffer.refresh_disk_state().unwrap(),
            DiskState::Changed
        );
        assert!(matches!(
            case.buffer.save(),
            Err(TextEditError::ExternalChanged)
        ));
        assert_bytes(&case.disk(), &after, "断った保存は書かない");
        // 上書きは自分の版（開いたときの BOM の有無）で書く
        case.buffer.save_overwrite().unwrap();
        let mut mine = before.clone();
        mine.insert(before.len() - 2, b'x');
        assert_bytes(&case.disk(), &mine, "上書き保存");
    }
    // 本文が外の中身と同じでも、BOM の有無が違えば「同じ中身」とは数えない
    let mut case = Case::open(&with_bom("a\n"));
    case.buffer.insert("x");
    case.external(b"xa\n");
    assert_eq!(
        case.buffer.refresh_disk_state().unwrap(),
        DiskState::Changed
    );
}

/// 外で消された BOM 付きのファイルを上書きで作り直すと、BOM も戻る
#[test]
fn 消されたファイルを作り直してもbomが付く() {
    let mut case = Case::open(&with_bom("a\n"));
    std::fs::remove_file(&case.path).unwrap();
    assert!(matches!(
        case.buffer.save(),
        Err(TextEditError::ExternalDeleted)
    ));
    case.buffer.save_overwrite().unwrap();
    assert_bytes(&case.disk(), &with_bom("a\n"), "作り直し");
}

/// 差分（`tako edit diff`）は、自分が変えていない 1 行目を違いに数えない
#[test]
fn 差分はbomを違いに数えない() {
    let mut case = Case::open(&with_bom("a\nb\n"));
    assert!(case.buffer.disk_diff().unwrap().diff.is_empty());
    case.buffer.set_cursor(case.buffer.text().len(), false);
    case.buffer.insert("c\n");
    let diff = case.buffer.disk_diff().unwrap().diff;
    assert_eq!((diff.added, diff.removed), (1, 0), "足した 1 行だけ");
}

/// 端の場合: BOM 付きのファイルを 2 つのペインで開いている（片方の保存へもう片方が追従する）
#[test]
fn 二つのペインで開いていてもbomは1つのまま() {
    let mut a = Case::open(&with_bom("base\n"));
    let mut b = TextBuffer::open(&a.path).unwrap();
    for turn in 0..3 {
        a.buffer.set_cursor(0, false);
        a.buffer.insert("A");
        let disk = a.saved();
        // b は未編集 = ディスクへ追従する（GUI の着地と同じ順）
        assert_eq!(b.observe_disk(Some(&disk)), DiskState::Changed);
        b.reload_from(disk).unwrap();
        assert!(!b.dirty());
        b.set_cursor(0, false);
        b.insert("B");
        b.save().unwrap();
        let disk = a.disk();
        assert_eq!(a.buffer.observe_disk(Some(&disk)), DiskState::Changed);
        a.buffer.reload_from(disk).unwrap();
        let body = format!("{}base\n", "BA".repeat(turn + 1));
        assert_bytes(&a.disk(), &with_bom(&body), "交互に先頭へ打つ");
    }
}
