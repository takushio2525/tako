//! 背景で読んだ中身が「今の基準より古い」まま着地しないための控え（Issue #3187）。
//!
//! ## 何が起きていたか
//!
//! 自分の保存でも OS の変更通知は届くので、ファイル監視は保存のたびに背景で読み直す。
//! 読んでから着地するまでの間に次の自動保存が通ると、着地する中身は**今の基準より前の自分の
//! 保存**になる。基準とも本文とも違うので外の変更に見え、本文は未編集（保存した直後）なので
//! 「外の変更へ追従する」腕が本文と基準を巻き戻していた（直前に打った文字が消え、次の保存は
//! 競合で断られる）。変更通知の世代はこれを止めない: 次の保存の通知が UI スレッドへ届くのは
//! 保存より後なので、その前に着地した回は世代が進んでいない
//!
//! ## 決めごと
//!
//! - **基準が決まる・動くたびに新しい印**（[`BaselineMark`]）を振る。読み始める時点の印を
//!   [`DiskRead`] に控え、着地のときに違っていたら**中身を見ずに捨てて読み直す**。
//!   同じなら、読んだのは今の基準が決まった後のディスク = 違いは必ず外の変更
//! - 保存した中身の指紋では見分けない。外の誰かが前の保存と同じ中身へ戻した回（`git checkout`・
//!   控えからの復元）まで「自分の保存」と数えて見落とす
//! - 捨てる回数は**読んでいる間に基準が動いた回数を超えない**ので、読み直しは回り続けない。
//!   保存が続く間の外の変更は保存そのものが見つける（書く前に基準と突き合わせる）
//! - 控えるのも比べるのも本文を持つ側（UI スレッド）。読むのだけが背景

use std::sync::atomic::{AtomicU64, Ordering};

use super::TextBuffer;

/// #3187 の A/B の env（`1` = 修正前と同じく、読んでいる間に基準が動いても着地させる）
pub const ISSUE3187_LEGACY_ENV: &str = "TAKO_3187_LEGACY";

/// #3187 の直しを使わず修正前へ戻すか（**門はここ 1 か所**。GUI の読み直しも同じ門を読む）。
/// 検証プロセスでなければ常に偽（本番の GUI では env を読まない）
pub fn issue3187_legacy() -> bool {
    issue3187_legacy_in(crate::paths::is_verification_process())
}

/// [`issue3187_legacy`] の本体（門の答えを受ける。本番 = 偽で env を読まないことをテストが直に確かめる）
fn issue3187_legacy_in(verification: bool) -> bool {
    verification
        && matches!(
            std::env::var(ISSUE3187_LEGACY_ENV)
                .ok()
                .as_deref()
                .map(str::trim),
            Some("1" | "true" | "on")
        )
}

/// 基準（`TextBuffer::baseline`）の印。決める・動かすたびに新しい値になる。
///
/// プロセスの中で重ならないので、閉じて開き直した編集セッションの印とも一致しない
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BaselineMark(u64);

impl BaselineMark {
    pub(super) fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// 背景でディスクを読み始める時点の控え（#3187）。編集していなければ `None` のバッファで採る。
///
/// 読む**前に**採り、着地のときに [`Self::is_stale`] を見る
#[must_use = "着地のときに `is_stale` で突き合わせる"]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskRead {
    mark: Option<BaselineMark>,
}

impl DiskRead {
    pub fn begin(session: Option<&TextBuffer>) -> Self {
        Self {
            mark: session.map(|buffer| buffer.baseline_mark),
        }
    }

    /// 読んでいる間に基準が動いたか（保存・読み直し・編集の開始 / 終了）。
    ///
    /// `true` なら読んだ中身は今の基準より**古いかもしれない**ので、使わずに読み直す
    pub fn is_stale(self, session: Option<&TextBuffer>) -> bool {
        !issue3187_legacy() && self != Self::begin(session)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use super::*;
    use crate::test_residue::ScratchDir;
    use crate::text_edit::{DiskState, TextEditError};

    /// 1 ペイン分の読み直しの筋書き。GUI（`sidebar.rs` の `schedule_preview_reload` →
    /// `spawn_preview_reload` → `apply_preview_reload`）の順番だけを写し、時計を持たない。
    /// 「いつ届くか」は時刻ではなく**手順の並べ方**で決める
    #[derive(Clone)]
    struct World {
        path: PathBuf,
        buffer: TextBuffer,
        /// ディスクの今の中身（消されていれば `None`）
        disk: Option<Vec<u8>>,
        /// まだ UI スレッドへ届いていない変更通知
        pending: u8,
        /// 届いた通知の世代と、間を置いて読み始めるのを待っているか
        generation: u32,
        scheduled: bool,
        job: Option<Job>,
        conflict: Option<DiskState>,
        /// 捨てて読み直した回数
        discards: u32,
        /// 修正前の腕（読んでいる間に基準が動いても着地させる）
        legacy: bool,
    }

    #[derive(Clone)]
    struct Job {
        begun: DiskRead,
        generation: u32,
        /// 読み終えた中身（外側の `None` = まだ読んでいない）
        read: Option<Option<Vec<u8>>>,
    }

    impl World {
        fn open(dir: &ScratchDir, name: &str, initial: &str) -> Self {
            let path = dir.path().join(name);
            std::fs::write(&path, initial).unwrap();
            let buffer = TextBuffer::open(&path).unwrap();
            Self {
                path,
                buffer,
                disk: Some(initial.as_bytes().to_vec()),
                pending: 0,
                generation: 0,
                scheduled: false,
                job: None,
                conflict: None,
                discards: 0,
                legacy: false,
            }
        }

        fn type_text(&mut self, text: &str) {
            self.buffer.insert(text);
        }

        /// 自動保存が回る条件（GUI の `EditState::autosave_due`）
        fn can_autosave(&self) -> bool {
            self.buffer.dirty() && self.conflict.is_none() && !self.buffer.reload_undone()
        }

        /// 自動保存。本物の [`TextBuffer::save`] を通す
        fn save(&mut self) {
            self.put_disk();
            match self.buffer.save() {
                Ok(()) => {
                    self.disk = Some(std::fs::read(&self.path).unwrap());
                    self.conflict = None;
                    self.pending += 1;
                }
                Err(TextEditError::ExternalChanged) => self.conflict = Some(DiskState::Changed),
                Err(TextEditError::ExternalDeleted) => self.conflict = Some(DiskState::Deleted),
                Err(error) => panic!("保存できない: {error}"),
            }
        }

        /// 筋書きは複製して枝分かれするので、本物のファイルは使う直前にこの枝の中身へ揃える
        fn put_disk(&self) {
            match &self.disk {
                Some(bytes) => std::fs::write(&self.path, bytes).unwrap(),
                None => {
                    let _ = std::fs::remove_file(&self.path);
                }
            }
        }

        /// 外の誰かが書く（`None` = 消す）
        fn external(&mut self, content: Option<&[u8]>) {
            self.disk = content.map(<[u8]>::to_vec);
            self.pending += 1;
        }

        /// 変更通知が 1 つ UI スレッドへ届く
        fn deliver(&mut self) {
            self.pending -= 1;
            self.generation += 1;
            self.scheduled = true;
        }

        /// 間を置いた後の読み始め。走っている読み直しがあれば重ねない
        fn start(&mut self) {
            self.scheduled = false;
            if self.job.is_none() {
                self.spawn();
            }
        }

        fn spawn(&mut self) {
            self.job = Some(Job {
                begun: DiskRead::begin(Some(&self.buffer)),
                generation: self.generation,
                read: None,
            });
        }

        /// 背景がディスクを読む
        fn read(&mut self) {
            let disk = self.disk.clone();
            self.job.as_mut().expect("読み始めている").read = Some(disk);
        }

        /// 読み直しの着地
        fn land(&mut self) {
            let job = self.job.take().expect("読み始めている");
            let bytes = job.read.expect("読み終えている");
            let mut reread = false;
            if job.generation == self.generation {
                if !self.legacy && job.begun.is_stale(Some(&self.buffer)) {
                    self.discards += 1;
                    reread = true;
                } else {
                    self.apply(bytes);
                }
            }
            if reread || job.generation != self.generation {
                self.spawn();
            }
        }

        fn apply(&mut self, bytes: Option<Vec<u8>>) {
            let state = match &bytes {
                Some(bytes) => self.buffer.observe_disk(Some(bytes)),
                None => {
                    self.put_disk();
                    self.buffer.refresh_disk_state().unwrap()
                }
            };
            self.conflict = match state {
                DiskState::Unchanged => None,
                DiskState::Changed if !self.buffer.dirty() => {
                    match bytes.map(|bytes| self.buffer.reload_from(bytes)) {
                        Some(Ok(())) => None,
                        _ => Some(state),
                    }
                }
                state => Some(state),
            };
        }

        /// 届いていない通知・待っている読み直しをすべて済ませる（以後は誰も書かない）。
        /// 済むまでの手数を返す
        fn settle(&mut self) -> u32 {
            let mut steps = 0;
            loop {
                if self.pending > 0 {
                    self.deliver();
                } else if self.scheduled {
                    self.start();
                } else if self.job.as_ref().is_some_and(|job| job.read.is_none()) {
                    self.read();
                } else if self.job.is_some() {
                    self.land();
                } else {
                    return steps;
                }
                steps += 1;
                assert!(steps < 100, "読み直しが終わらない");
            }
        }

        /// 同じ先へ進む筋書きをまとめるための写し。印は「今の基準と同じか」だけが効く
        #[allow(clippy::type_complexity)]
        fn key(
            &self,
        ) -> (
            String,
            usize,
            Vec<u8>,
            Option<Vec<u8>>,
            (u8, bool),
            Option<(bool, bool, Option<Option<Vec<u8>>>)>,
            Option<bool>,
        ) {
            (
                self.buffer.text().to_string(),
                self.buffer.cursor(),
                self.buffer.baseline.clone(),
                self.disk.clone(),
                (self.pending, self.scheduled),
                self.job.as_ref().map(|job| {
                    (
                        job.begun == DiskRead::begin(Some(&self.buffer)),
                        job.generation == self.generation,
                        job.read.clone(),
                    )
                }),
                self.conflict.map(|state| state == DiskState::Deleted),
            )
        }

        /// undo で戻れるだけ戻った本文の並び（履歴が変わっていないことを中身で比べる）
        fn history(&self) -> Vec<String> {
            let mut buffer = self.buffer.clone();
            let mut texts = vec![buffer.text().to_string()];
            while buffer.undo() {
                texts.push(buffer.text().to_string());
            }
            texts
        }
    }

    /// S1 を保存し、その読み直しが S1 を読み終えたところまで進める
    fn read_s1(dir: &ScratchDir, name: &str) -> World {
        let mut world = World::open(dir, name, "0\n");
        world.buffer.set_cursor(1, false);
        world.type_text("a");
        world.save();
        world.deliver();
        world.start();
        world.read();
        world
    }

    /// Issue #3187 の本体: S1 を読んだ読み直しが、S2 の保存の後・S2 の通知の前に着地する
    #[test]
    fn 自分の前の保存を読んだ読み直しは本文を巻き戻さない() {
        let dir = ScratchDir::new("disk-read-3187");
        let mut world = read_s1(&dir, "s1-after-s2");
        world.type_text("b");
        world.save();
        let (history, baseline) = (world.history(), world.buffer.baseline.clone());

        world.land();
        assert_eq!(world.buffer.text(), "0ab\n", "直前に打った文字が消えた");
        assert_eq!(world.buffer.cursor(), 3, "カーソルが動いた");
        assert_eq!(world.buffer.baseline, baseline, "基準が前の保存へ戻った");
        assert_eq!(world.history(), history, "undo の履歴に読み直しが積まれた");
        assert_eq!(world.conflict, None);

        // 打ち続けても競合にならず、打った字がすべてディスクへ載る
        world.type_text("c");
        world.save();
        assert_eq!(world.conflict, None, "外で誰も触っていないのに競合になった");
        world.settle();
        assert_eq!(world.buffer.text(), "0abc\n");
        assert_eq!(world.disk.as_deref(), Some(&b"0abc\n"[..]));
        assert_eq!(world.conflict, None);
    }

    /// 上と同じ順で、S2 の保存の後にもう 1 字打っている（未保存がある）回
    #[test]
    fn 未保存の字があっても前の保存の読み直しで競合にしない() {
        let dir = ScratchDir::new("disk-read-3187");
        let mut world = read_s1(&dir, "s1-dirty");
        world.type_text("b");
        world.save();
        world.type_text("c");
        world.land();
        assert_eq!(world.conflict, None, "外で誰も触っていないのに競合になった");
        assert_eq!(world.buffer.text(), "0abc\n");
        assert!(world.buffer.dirty());
    }

    /// undo で S1 と同じ本文へ戻した直後に S1 の読み直しが着地すると、修正前は「外で本文と同じ
    /// 中身に書かれた」と読んで基準だけが S1 へ動いた = undo した本文が保存されず、次の読み直しで
    /// undo が取り消された
    #[test]
    fn undoの直後に着地しても戻した本文が未保存のまま残る() {
        let dir = ScratchDir::new("disk-read-3187");
        let mut world = read_s1(&dir, "undo");
        world.type_text("b");
        world.save();
        assert!(world.buffer.undo());
        assert_eq!(world.buffer.text(), "0a\n");
        world.land();
        assert!(world.buffer.dirty(), "ディスクは S2 なのに保存済みと数えた");
        world.save();
        world.settle();
        assert_eq!(world.buffer.text(), "0a\n", "undo が取り消された");
        assert_eq!(world.disk.as_deref(), Some(&b"0a\n"[..]));
        assert_eq!(world.conflict, None);
    }

    /// 自分の保存の直後（通知が届く前）に外の誰かが書いた回は見落とさない。
    /// 書いた中身が**前の自分の保存と同じ**でも同じ（指紋で見分けると見落とす形）
    #[test]
    fn 保存の直後の外の変更は追従か競合になる() {
        let dir = ScratchDir::new("disk-read-3187");
        for (name, external) in [("other", &b"0ext\n"[..]), ("same-as-s1", &b"0a\n"[..])] {
            let written = String::from_utf8(external.to_vec()).unwrap();
            // 未編集 = 追従する（undo 1 回で自分の本文へ戻せる）
            let mut world = read_s1(&dir, name);
            world.type_text("b");
            world.save();
            world.external(Some(external));
            world.land();
            world.settle();
            assert_eq!(world.buffer.text(), written, "{name}: 追従していない");
            assert_eq!(world.conflict, None, "{name}");
            assert!(world.buffer.undo());
            assert_eq!(world.buffer.text(), "0ab\n", "{name}");

            // 未保存の字がある = 競合になり、本文は変えない
            let mut world = read_s1(&dir, name);
            world.type_text("b");
            world.save();
            world.external(Some(external));
            world.type_text("c");
            world.land();
            world.settle();
            assert_eq!(world.conflict, Some(DiskState::Changed), "{name}");
            assert_eq!(world.buffer.text(), "0abc\n", "{name}");
        }
    }

    /// 読んでいる間に消された / 作り直された回も、最後にはディスクの姿と合う
    #[test]
    fn 読んでいる間に消されても作り直されても気づく() {
        let dir = ScratchDir::new("disk-read-3187");
        // 消えたまま
        let mut world = read_s1(&dir, "deleted");
        world.external(None);
        world.land();
        world.settle();
        assert_eq!(world.conflict, Some(DiskState::Deleted));
        assert_eq!(world.buffer.text(), "0a\n");

        // 消えたところを読み、着地の前に別の中身で作り直された
        let mut world = World::open(&dir, "recreated", "0\n");
        world.external(None);
        world.deliver();
        world.start();
        world.read();
        world.external(Some(b"new\n"));
        world.land();
        world.settle();
        assert_eq!(world.conflict, None);
        assert_eq!(world.buffer.text(), "new\n");
    }

    /// 空のファイル: 空の中身を読んだ読み直しが最初の保存の後に着地しても、本文を空へ戻さない
    #[test]
    fn 空のファイルの最初の保存を空の読み直しで消さない() {
        let dir = ScratchDir::new("disk-read-3187");
        let mut world = World::open(&dir, "empty", "");
        world.external(Some(b"")); // touch
        world.deliver();
        world.start();
        world.read();
        world.type_text("a");
        world.save();
        world.land();
        // 着地の直後に見る（次の通知が届けば S1 を読み直して戻るので、落ち着いた後では分からない）
        assert_eq!(world.buffer.text(), "a", "打った字が消えた");
        world.settle();
        assert_eq!(world.buffer.text(), "a");
        assert_eq!(world.disk.as_deref(), Some(&b"a"[..]));
        assert_eq!(world.conflict, None);
    }

    /// 基準が動く口はどれも印を進める: 保存・上書き・中身が同じ取り込み・手での読み直し。
    /// 開き直した別の編集セッションの印とも、編集していない状態の控えとも一致しない
    #[test]
    fn 基準が動く口はどれも読み始めの控えを古くする() {
        let dir = ScratchDir::new("disk-read-3187");
        let path = dir.path().join("marks");
        std::fs::write(&path, "0\n").unwrap();
        let mut buffer = TextBuffer::open(&path).unwrap();

        let begun = DiskRead::begin(Some(&buffer));
        buffer.insert("a");
        buffer.set_cursor(0, false);
        assert!(buffer.undo());
        assert!(
            !begun.is_stale(Some(&buffer)),
            "打つ・動かす・undo では基準は動かない"
        );
        assert_eq!(buffer.observe_disk(Some(b"0\n")), DiskState::Unchanged);
        assert_eq!(buffer.observe_disk(Some(b"x\n")), DiskState::Changed);
        assert!(
            !begun.is_stale(Some(&buffer)),
            "突き合わせるだけでは動かない"
        );

        let mut moved = |what: &str, act: &mut dyn FnMut(&mut TextBuffer)| {
            let begun = DiskRead::begin(Some(&buffer));
            act(&mut buffer);
            assert!(begun.is_stale(Some(&buffer)), "{what} で印が進んでいない");
        };
        moved("保存", &mut |b| {
            b.insert("a");
            b.save().unwrap();
        });
        moved("本文を変えない保存", &mut |b| b.save().unwrap());
        moved("上書き保存", &mut |b| {
            std::fs::write(&path, "ext\n").unwrap();
            b.save_overwrite().unwrap();
        });
        moved("本文と同じ中身の保存", &mut |b| {
            b.insert("b");
            std::fs::write(&path, b.text()).unwrap();
            b.save().unwrap();
        });
        moved("本文と同じ中身の取り込み", &mut |b| {
            b.insert("c");
            let text = b.text().to_string();
            assert_eq!(b.observe_disk(Some(text.as_bytes())), DiskState::Unchanged);
        });
        moved("手での読み直し", &mut |b| {
            std::fs::write(&path, "again\n").unwrap();
            b.reload_from_disk().unwrap();
        });

        // 編集の開始・終了・開き直し
        let viewing = DiskRead::begin(None);
        assert!(
            !viewing.is_stale(None),
            "編集していないままなら従来どおり着地する"
        );
        assert!(
            viewing.is_stale(Some(&buffer)),
            "読んでいる間に編集を始めた"
        );
        let editing = DiskRead::begin(Some(&buffer));
        assert!(editing.is_stale(None), "読んでいる間に編集を抜けた");
        let reopened = TextBuffer::open(&path).unwrap();
        assert!(editing.is_stale(Some(&reopened)), "閉じて開き直した");
    }

    /// 同じファイルを 2 つのペインで開いている: 打っていない側は、打っている側の保存を
    /// 順に追うだけで、前の保存へ戻らない
    #[test]
    fn 同じファイルを開いたもう一方のペインも順に追従する() {
        let dir = ScratchDir::new("disk-read-3187");
        let mut typing = World::open(&dir, "two-panes", "0\n");
        let mut other = typing.clone();
        other.buffer = TextBuffer::open(&typing.path).unwrap();
        typing.buffer.set_cursor(1, false);
        let mut seen = vec![other.buffer.text().to_string()];
        for text in ["a", "b", "c"] {
            // 前の保存を読み終えた読み直しを両方に残したまま、次を保存する
            typing.type_text(text);
            typing.save();
            assert_eq!(
                typing.conflict, None,
                "外で誰も触っていないのに競合になった"
            );
            other.external(typing.disk.clone().as_deref());
            for world in [&mut typing, &mut other] {
                if world.job.is_some() {
                    world.land();
                }
                world.deliver();
                world.start();
                if world.job.as_ref().is_some_and(|job| job.read.is_none()) {
                    world.read();
                }
            }
            seen.push(other.buffer.text().to_string());
        }
        typing.settle();
        other.settle();
        seen.push(other.buffer.text().to_string());
        let lengths: Vec<usize> = seen.iter().map(String::len).collect();
        assert!(lengths.is_sorted(), "前の保存へ戻った: {seen:?}");
        for world in [&typing, &other] {
            assert_eq!(world.buffer.text(), "0abc\n");
            assert_eq!(world.conflict, None);
        }
    }

    /// 読むたびに保存が割り込む最悪の並び: 捨てる回数は割り込んだ保存の数と同じで、保存が
    /// 止まれば次の 1 回で着地する。割り込み続ける間の外の変更は、保存そのものが見つける
    #[test]
    fn 読むたびに保存が割り込んでも回り続けず外の変更に気づく() {
        let dir = ScratchDir::new("disk-read-3187");
        let mut world = read_s1(&dir, "starved");
        for _ in 0..8 {
            world.type_text("x");
            world.save();
            world.land();
            world.read();
        }
        assert_eq!(world.discards, 8, "保存 1 回につき 1 回だけ読み直す");
        let mut calm = world.clone();
        calm.land();
        assert!(calm.job.is_none(), "保存が止まれば次の 1 回で着地する");
        assert_eq!(calm.discards, 8);

        world.type_text("y");
        world.external(Some(b"ext\n"));
        world.save();
        assert_eq!(world.conflict, Some(DiskState::Changed));
        assert_eq!(
            world.disk.as_deref(),
            Some(&b"ext\n"[..]),
            "上書きしていない"
        );
    }

    /// 外の誰かがする 1 回の変更（中身。`None` = 消す）
    type External = Option<&'static [u8]>;

    /// 打つ（`typed` 回まで）・保存（`saved` 回まで）・通知・読み始め・読む・着地と、外の変更
    /// 1 回（`external` があれば）の**並べ方を全部**たどる。たどった状態の数と、決まりを破った
    /// 最初の筋書きを返す
    fn explore(
        legacy: bool,
        typed_max: usize,
        saved_max: usize,
        external: Option<External>,
    ) -> (usize, Option<String>) {
        const KEYS: &str = "abcdef";
        struct Node {
            world: World,
            typed: usize,
            saved: usize,
            touched: bool,
            steps: Vec<&'static str>,
        }
        let dir = ScratchDir::new("disk-read-3187-explore");
        let mut world = World::open(&dir, "f", "0\n");
        world.buffer.set_cursor(1, false);
        world.legacy = legacy;
        let mut stack = vec![Node {
            world,
            typed: 0,
            saved: 0,
            touched: false,
            steps: Vec::new(),
        }];
        let mut seen = HashSet::new();
        while let Some(node) = stack.pop() {
            if !seen.insert((node.world.key(), node.typed, node.saved, node.touched)) {
                continue;
            }
            // 外の変更がまだ無ければ、打った字がそのまま本文に在って競合も無い
            let expected = (!node.touched).then(|| format!("0{}\n", &KEYS[..node.typed]));
            if let Some(broken) = broken_rule(&node.world, expected.as_deref()) {
                return (
                    seen.len(),
                    Some(format!("{broken}: {}", node.steps.join(" → "))),
                );
            }
            let world = &node.world;
            let mut moves: Vec<(&'static str, World)> = Vec::new();
            let mut step = |name, act: &dyn Fn(&mut World)| {
                let mut next = world.clone();
                act(&mut next);
                moves.push((name, next));
            };
            if node.typed < typed_max {
                step("打つ", &|w| w.type_text(&KEYS[node.typed..=node.typed]));
            }
            if node.saved < saved_max && world.can_autosave() {
                step("保存", &|w| w.save());
            }
            if let Some(content) = external.filter(|_| !node.touched) {
                step("外の変更", &|w| w.external(content));
            }
            if world.pending > 0 {
                step("通知", &|w| w.deliver());
            }
            if world.scheduled {
                step("読み始め", &|w| w.start());
            }
            match &world.job {
                Some(job) if job.read.is_none() => step("読む", &|w| w.read()),
                Some(_) => step("着地", &|w| w.land()),
                None => {}
            }
            for (name, world) in moves {
                let mut steps = node.steps.clone();
                steps.push(name);
                stack.push(Node {
                    world,
                    typed: node.typed + usize::from(name == "打つ"),
                    saved: node.saved + usize::from(name == "保存"),
                    touched: node.touched || name == "外の変更",
                    steps,
                });
            }
        }
        (seen.len(), None)
    }

    /// どの状態でも成り立つ決まり。`expected` は外の変更がまだ無いときの本文
    fn broken_rule(world: &World, expected: Option<&str>) -> Option<String> {
        // 以後は誰も書かず、届いていない通知と読み直しだけが済んだ姿
        let mut calm = world.clone();
        calm.settle();
        if let Some(expected) = expected {
            for (when, world) in [("途中", world), ("落ち着いた後", &calm)] {
                if world.buffer.text() != expected {
                    return Some(format!(
                        "{when}に打った字が消えた（{:?} のはずが {:?}）",
                        expected,
                        world.buffer.text()
                    ));
                }
                if world.conflict.is_some() {
                    return Some(format!("{when}に、外で誰も触っていないのに競合"));
                }
            }
        }
        // 外の変更には、追従か競合のどちらかで必ず気づく
        if calm.conflict.is_none() && calm.disk.as_ref() != Some(&calm.buffer.baseline) {
            return Some("落ち着いた後も外の変更に気づかない".into());
        }
        None
    }

    #[test]
    fn 自分しか書かなければどの並べ方でも字が消えず競合にもならない() {
        let (states, broken) = explore(false, 3, 3, None);
        assert_eq!(broken, None);
        println!("たどった状態: {states}");
        assert!(states > 100, "たどれていない: {states}");
    }

    #[test]
    fn 外の変更にはどの並べ方でも最後に気づく() {
        for external in [Some(&b"0ext\n"[..]), Some(&b"0a\n"[..]), None] {
            let (states, broken) = explore(false, 2, 2, Some(external));
            assert_eq!(broken, None, "外の変更 = {external:?}");
            println!("外の変更 = {external:?}: たどった状態 {states}");
            assert!(states > 100, "たどれていない: {states}");
        }
    }

    /// 検出力: 修正前の腕（読んでいる間に基準が動いても着地させる）では字が消える並べ方が見つかる
    #[test]
    fn 修正前の着地では字が消える並べ方が見つかる() {
        let (_, broken) = explore(true, 2, 2, None);
        let broken = broken.expect("修正前の腕で見つからない = 並べ方をたどれていない");
        assert!(broken.contains("保存"), "{broken}");
    }

    /// 本番（検証プロセスの外）では A/B の env を読まない
    #[test]
    fn 本番では修正前の腕へ戻らない() {
        if crate::run_alone!(本番では修正前の腕へ戻らない) {
            return;
        }
        std::env::set_var(ISSUE3187_LEGACY_ENV, "1");
        assert!(issue3187_legacy_in(true), "検証プロセスでは読む");
        assert!(!issue3187_legacy_in(false), "本番では読まない");
    }
}
