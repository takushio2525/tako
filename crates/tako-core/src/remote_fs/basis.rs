//! 本文の元: 編集中の本文が、SSH 先のどの版の続きか（Issue #3198）。
//!
//! ## 何が起きていたか
//!
//! 競合を見る基準（`<写し>.tako-base`）が（ホスト, パス）ごとに 1 つで、保存は「そのときの基準」と SSH 先を比べていた。
//! 前の起動で送れなかった保存（v1）が送り直されると基準も v1 へ進むので、SSH 先の古い版（v0）から開いた本文を
//! 保存しても「基準 = v1・SSH 先 = v1」で一致と読み、v1 を黙って消した。保存の成功が片付ける退避も写した順だけで
//! 選んでいたので、本文が中身を引き継いでいない退避まで消した。
//!
//! ## 決めごと
//!
//! - 元は**本文（編集セッション）ごとに** 1 つ持つ（[`BodyBasis`]）。`TextBuffer` が写しの中身を取り込むたびに
//!   （開いた・外の変更へ追従した）写し取り、保存の札（`push_ticket`）はこれを渡さないと取れない
//! - 持つのは 2 つ: SSH 先の版（`base`）と、**それより後にこの本文が保存した中身**（`since`。送れたかは分からない）。
//!   保存してよいのは SSH 先が `base` か `since` のどれかと同じとき。`since` も見るのは、送れなかった保存が自動で
//!   送り直された・置き換えた直後に切れて失敗と答えた、のどちらでも SSH 先は自分の保存の続きだから
//! - `since` は書けたところまでで捨てる。残すと、外の誰かが前の保存と同じ中身へ戻した回まで「自分の続き」と読んで
//!   上書きする
//! - 片付けてよい退避は、中身が `since` にあるもの（= この本文が引き継いでいるもの）だけ
//! - 写しは（ホスト, パス）ごとに 1 つなので、「写しにいま載っている中身の元」も 1 つ（[`set_copy`]）。
//!   `.tako-base` はその元の `base` で、tako を起動し直した後に本文の元を組み直す材料になる
//! - どの版の続きか言えない本文（基準が無い・写しの知らない中身を読んだ）は「分からない」とし、保存は競合の側へ倒す

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use super::{local_cache_path, read_baseline, ContentMark, RemoteRef};

#[derive(Debug, Clone, Default)]
struct State {
    /// 元にした SSH 先の版（`None` = 分からない）
    base: Option<ContentMark>,
    /// `base` より後にこの本文が保存した中身（写した順番と印）
    since: Vec<(u64, ContentMark)>,
}

/// 編集中の本文 1 つの元。写し（`clone`）は同じ本文を指す（待っている間に前の保存が書けたことが、後の保存から見える）
#[derive(Debug, Clone)]
pub struct BodyBasis {
    remote: RemoteRef,
    state: Arc<Mutex<State>>,
}

impl BodyBasis {
    fn with(remote: &RemoteRef, state: State) -> Self {
        Self {
            remote: remote.clone(),
            state: Arc::new(Mutex::new(state)),
        }
    }

    /// 手元の写しから読んだ本文の元。`content` は**本文が読んだ**写しの中身（読んでから呼ぶ）。
    ///
    /// 写しの元が知らない中身（読んでいる間に写しが SSH 先の別の版へ替わった・外のアプリが写しを書き換えた）は
    /// [`Self::unknown`]。いまの写しの元を当てると、読んでいない版の続きと言うことになる。
    ///
    /// ネットワークへは出ない。この起動でまだ触っていないファイルだけ、写しと基準をディスクから読む
    pub fn of_copy(remote: &RemoteRef, content: &[u8]) -> Self {
        let mark = ContentMark::of(content);
        let mut state = on_copy(remote).lock().clone();
        if let Some(at) = state.since.iter().rposition(|(_, m)| *m == mark) {
            state.since.truncate(at + 1);
        } else if state.base.as_ref() == Some(&mark) {
            // 写しにはもう後の保存が載っているかもしれないが、読んだのは SSH 先の版
            state.since.clear();
        } else {
            return Self::unknown(remote);
        }
        Self::with(remote, state)
    }

    /// 元が分からない本文（保存は、上書きと言われない限り競合として断られる）
    pub fn unknown(remote: &RemoteRef) -> Self {
        Self::with(remote, State::default())
    }

    /// SSH 先の版（`base`）そのものの本文
    pub(super) fn at(remote: &RemoteRef, base: Option<ContentMark>) -> Self {
        Self::with(
            remote,
            State {
                base,
                since: Vec::new(),
            },
        )
    }

    pub fn remote(&self) -> &RemoteRef {
        &self.remote
    }

    /// `mark` の中身を引き継いでいるか（自分が保存した中身で、まだ書けたと分かっていないもの）
    pub(super) fn carries(&self, mark: &ContentMark) -> bool {
        self.lock().since.iter().any(|(_, m)| m == mark)
    }

    /// SSH 先が `mark` になったとき、この本文はその続きか（= 自分の保存が届いた、と言ってよいか）
    pub fn follows(&self, mark: &ContentMark) -> bool {
        self.lock().base.as_ref() == Some(mark) || self.carries(mark)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// この中身を保存しようとしている（書けたかによらず、本文はここを通った）
    pub(super) fn note_saved(&self, order: u64, mark: &ContentMark) {
        self.lock().since.push((order, mark.clone()));
    }

    /// SSH 先がこの中身（写した順番は `order`）になった = ここから先の保存の元。後から写した中身だけを `since` に残す
    pub(super) fn note_landed(&self, order: u64, mark: &ContentMark) {
        let mut state = self.lock();
        state.since.retain(|(saved, _)| *saved > order);
        state.base = Some(mark.clone());
    }

    /// いま保存してよい SSH 先の版
    pub(super) fn expected(&self) -> Expected {
        let state = self.lock();
        Expected {
            base: state.base.clone(),
            own: state.since.iter().map(|(_, m)| m.clone()).collect(),
        }
    }

    /// 写しに最後に書いたのがこの本文か
    pub(super) fn is_on_copy(&self) -> bool {
        copies()
            .get(&self.remote)
            .is_some_and(|on| Arc::ptr_eq(&on.state, &self.state))
    }
}

/// 書き込んでよい SSH 先の版。書く直前に SSH 先の中身と比べる
#[derive(Debug, Clone, Default)]
pub(super) struct Expected {
    /// 元にした版（`None` = 分からない）
    pub(super) base: Option<ContentMark>,
    /// この本文が保存した中身（SSH 先がこれなら、書いたのは自分）
    pub(super) own: Vec<ContentMark>,
}

impl Expected {
    pub(super) fn only(base: Option<ContentMark>) -> Self {
        Self {
            base,
            own: Vec::new(),
        }
    }

    pub(super) fn allows(&self, now: &ContentMark) -> bool {
        self.base.as_ref() == Some(now) || self.own.contains(now)
    }
}

type Copies = HashMap<RemoteRef, BodyBasis>;

/// 写しにいま載っている中身の元（ファイルごとに 1 つ）。**持ったままファイルを読み書きしない**（UI スレッドも取る）
fn copies() -> MutexGuard<'static, Copies> {
    static COPIES: OnceLock<Mutex<Copies>> = OnceLock::new();
    COPIES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// 写しに載っている中身の元が替わった（本文を写しへ書いた・SSH 先から取り直した）
pub(super) fn set_copy(basis: &BodyBasis) {
    copies().insert(basis.remote.clone(), basis.clone());
}

/// 写しに載っている中身の元。この起動でまだ触っていなければ、写しと基準から組み直す
/// （写しが基準と違えば、保存したのに SSH 先へ書けたと分かっていない中身）
pub(super) fn on_copy(remote: &RemoteRef) -> BodyBasis {
    if let Some(known) = copies().get(remote) {
        return known.clone();
    }
    let base = read_baseline(&remote.host, &remote.path).map(|b| ContentMark::of(&b));
    let content = super::cache_dir()
        .and_then(|dir| std::fs::read(local_cache_path(&dir, &remote.host, &remote.path)).ok())
        .map(|b| ContentMark::of(&b));
    let since = content
        .filter(|mark| base.as_ref() != Some(mark))
        .map(|mark| (0, mark))
        .into_iter()
        .collect();
    let loaded = BodyBasis::with(remote, State { base, since });
    // 読んでいる間に別の口が決めていたら、そちらが新しい
    copies().entry(remote.clone()).or_insert(loaded).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(name: &str) -> RemoteRef {
        RemoteRef::new("basis-3198", format!("/{name}"))
    }

    fn mark(text: &str) -> ContentMark {
        ContentMark::of(text.as_bytes())
    }

    fn since(basis: &BodyBasis) -> Vec<ContentMark> {
        basis.expected().own
    }

    #[test]
    fn issue3198_書けたところまでの中身は続きと数えない() {
        let body = BodyBasis::at(&remote("landed"), Some(mark("v0")));
        assert!(since(&body).is_empty());
        body.note_saved(1, &mark("v1"));
        body.note_saved(2, &mark("v2"));
        assert_eq!(since(&body), [mark("v1"), mark("v2")]);
        // v1 が書けた。後から写した v2 だけが残る
        body.note_landed(1, &mark("v1"));
        assert_eq!(body.expected().base, Some(mark("v1")));
        assert_eq!(since(&body), [mark("v2")]);
        assert!(!body.carries(&mark("v1")), "前の保存へ戻されたら競合にする");
        assert!(body.follows(&mark("v1")) && body.follows(&mark("v2")));
        body.note_landed(2, &mark("v2"));
        assert!(since(&body).is_empty());
        assert!(!body.follows(&mark("v1")));
        // 番を待つのを諦めた新しい保存（3）の後で、古い保存（2）が書けた
        body.note_saved(3, &mark("new"));
        body.note_saved(2, &mark("old"));
        body.note_landed(2, &mark("old"));
        assert_eq!(since(&body), [mark("new")]);
        // 同じ中身を挟んで 3 回続けて写した（A → B → A）。1 回目が書けても、間の B は続きのまま
        let body = BodyBasis::at(&remote("again"), Some(mark("v0")));
        for (order, text) in [(1, "a"), (2, "b"), (3, "a")] {
            body.note_saved(order, &mark(text));
        }
        body.note_landed(1, &mark("a"));
        assert_eq!(since(&body), [mark("b"), mark("a")]);
    }

    #[test]
    fn issue3198_写しから読んだ本文は読んだ中身までを引き継ぐ() {
        let file = remote("fork");
        let first = BodyBasis::at(&file, Some(mark("v0")));
        set_copy(&first);
        first.note_saved(1, &mark("v1"));
        first.note_saved(2, &mark("v2"));
        // 保存の前の中身を読んだ本文は、後の保存を引き継がない
        let opened = BodyBasis::of_copy(&file, b"v0").expected();
        assert_eq!((opened.base, opened.own.len()), (Some(mark("v0")), 0));
        assert_eq!(since(&BodyBasis::of_copy(&file, b"v1")), [mark("v1")]);
        let second = BodyBasis::of_copy(&file, b"v2");
        assert_eq!(since(&second), [mark("v1"), mark("v2")]);
        // 別の本文の保存が書けても、読み直していない本文の元は動かない
        first.note_landed(2, &mark("v2"));
        assert_eq!(second.expected().base, Some(mark("v0")));
        assert!(second.carries(&mark("v2")), "続きなので書ける");
        // 写しの元が知らない中身と、写しが SSH 先の別の版へ替わった後に着いた古い読みは、どの版の続きとも言わない
        assert!(first.is_on_copy() && !second.is_on_copy());
        set_copy(&BodyBasis::at(&file, Some(mark("other"))));
        assert!(!first.is_on_copy());
        for unknown in [
            BodyBasis::of_copy(&file, b"edited outside"),
            BodyBasis::of_copy(&file, b"v0"),
            BodyBasis::unknown(&file),
        ] {
            let expected = unknown.expected();
            assert!(expected.base.is_none() && expected.own.is_empty());
        }
    }
}
