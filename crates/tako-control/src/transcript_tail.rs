//! transcript_tail — 会話ログ（claude の transcript `.jsonl`）の末尾だけを読んで正規化する（#3042）
//!
//! 会話の末尾を返す読み（MCP `tako_remote_messages`・スマホの `/api/sessions/<id>/messages`・
//! CLI `tako remote messages`・GUI モードのチャット）は、すべて [`read_tail`] を通る
//! （[`crate::transcript::read_messages_typed`] / [`crate::transcript::read_messages_at`] から）。
//! 応答は**全行の読み**（ファイルを先頭から行の読みの 1 実装 [`crate::transcript_lines::lines`] で読み、
//! 全行を [`crate::transcript::normalize_lines`] で畳む）と**バイト一致**する。
//! 一致を示せないときは全行の読みへ落ちる（遅くはなるが応答は変えない）。
//!
//! ## なぜ末尾だけを畳むと応答が変わりうるのか
//!
//! 正規化は前の行の状態を持ち越す畳み込み（[`Fold`]）で、次の 4 つが窓の境界をまたぐと結果が変わる:
//!
//! 1. 同じ requestId の連続 assistant 行の統合（窓の先頭が統合の途中だと最古の 1 件の中身が欠ける）
//! 2. 連続するシステム通知の集約（`count` が窓より前の通知を数えない）
//! 3. キューの印（enqueue が窓の外・dequeue / 本物の user 行が窓の中だと、FIFO で別の印を落とす・
//!    同じ発話が 2 件になる）
//! 4. 窓の先頭が行の途中（バイト位置で切る）
//!
//! 行の切り方と文字列への直し方は全行の読みも窓も同じ 1 実装（[`crate::transcript_lines`]）で、
//! UTF-8 でない行も読みを打ち切らずに U+FFFD へ置き換えて畳む（#3050）。行は改行のバイトで切り、
//! 行ごとに直すので、窓より前のバイトが何であっても窓の中の行の文字列は全行の読みと同じになる
//! （#3050 より前は全行の読みが UTF-8 でない行で打ち切っていたので、窓より前のバイトを UTF-8 として
//! 検査していた。その検査が大きな会話の費用の大半だった）。
//!
//! ## 窓の結果を使ってよい条件（ここが 1 実装の核心）
//!
//! 窓 = ファイルの末尾 `W` バイト。先頭の行のかけら（`head`。窓より前の行の続きかもしれない）は手に直さず、
//! その後ろの完全な行を [`LineEvent`] の並び `e[0..n]` にする。全行の畳み込みを F、`e[c..]` だけを
//! 空の状態から畳んだものを W(c) と書く。次の 3 つが成り立てば **F と W(c) の結果は同じ**:
//!
//! - (A) F が `e[c]` の直前に持つ `out` に、`from_queue` の印が立ったエントリが無い
//!   （`queued` は `from_queue` が立っているときにしか立たないので、送信待ちの印も無い）
//! - (B) `e[c]` は F でも必ず新しいエントリを積む手（統合・集約・突き合わせで既存のエントリへ吸われない）
//! - (C) W(c) が `tail` 回以上積む（= F の最後の `out` に `e[c]` より前のエントリが残らない）
//!
//! 理由: (A) と (B) で、`e[c]` を積んだ後の F と W(c) は `last_request_id` と末尾のエントリが同じになり、
//! F の `out` の `e[c]` より前のエントリには印が無いので、dequeue と突き合わせはどちらも `e[c]` 以後の同じ
//! エントリを選ぶ。以後の手は同じエントリへ同じ変更を加える。最後に (C) で `out` の中身が揃う。
//!
//! (A) と F の `last_request_id`・末尾のエントリの種類は、窓より前を読まずに次の形で確かめる
//! （[`find_cut`]）。窓の先頭で F の状態は**何でもありうる**として、`e` を前から畳む抽象の畳み込みで
//! 「F が必ず積む手」だけを数える（統合・集約・突き合わせで吸われるかもしれない手は数えない）。
//! enqueue があれば数え直す。数えた手が `tail` 回に届いた点では、F の `out` はその間に積んだエントリ
//! だけで、どれにも `from_queue` の印は無い（= (A)）。さらにそこでは `last_request_id` と末尾の種類が
//! 確定しているので、そこから最初に F が必ず積む手を `c` に取る（= (B)）。(C) は W(c) を畳んで確かめる。
//! どれかが立たなければ窓を倍に広げ、ファイル全体に届けば全行の畳み込みそのもの（窓より前が無い）になる。
//!
//! ## 費用
//!
//! 窓の中の行だけを読んで JSON として解析する（窓を広げても解析済みの行は使い回す）。窓より前は読まない
//! （#3050 から）。窓が上限（[`TailWindow::max`]）に届いても決まらなければ、窓より前だけを全行の読みと同じに
//! 流し読みして解析済みの手へつなぐ（解析は全体で 1 回ぶん。メモリは窓の上限まで）。
//!
//! A/B（`TAKO_3042_LEGACY=1`。検証プロセスの内側でだけ読む）で全行の読みへ戻せる。#3050 の A/B
//! （`TAKO_3050_LEGACY=1`）も全行の読みで答える（応答を UTF-8 でない行で打ち切る修正前へ戻す。窓の読みは
//! 打ち切りを再現しない）。

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

use crate::transcript::{line_event, normalize_lines, Fold, LineEvent};

/// #3042 の A/B の env（`1` = 修正前と同じく、会話ファイルを先頭から全行読んで畳む）
pub const LEGACY_ENV: &str = "TAKO_3042_LEGACY";

/// #3042 の末尾読みを使わず、修正前と同じく全行を読むか（**門はここ 1 か所**）。
/// 検証プロセスでなければ常に偽（本番の GUI・daemon・CLI では env を読まない）。値は覚えない
/// （テストが `run_alone!` の子で切り替えられるよう、呼ぶたびに読む）
pub fn issue3042_legacy() -> bool {
    legacy_in(tako_core::paths::is_verification_process())
}

/// [`issue3042_legacy`] の本体（門の答えを受ける。本番 = 偽で env を読まないことをテストが直に確かめる）
fn legacy_in(verification: bool) -> bool {
    if !verification {
        return false;
    }
    matches!(
        std::env::var(LEGACY_ENV).ok().as_deref().map(str::trim),
        Some("1" | "true" | "on")
    )
}

/// 末尾の窓の大きさ（バイト）。窓は `initial` から倍々に広げ、`max` に届いたら全行の読みへ落ちる
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TailWindow {
    /// 最初の窓
    pub initial: u64,
    /// 窓の上限（解析済みの手をここまで覚えておく = メモリの上限）
    pub max: u64,
}

impl TailWindow {
    /// 既定。末尾 30〜50 件（MCP / スマホは 30・チャットは 50）は、ツールの出力の大きい会話でも
    /// 数 MB の窓に収まる
    pub const DEFAULT: TailWindow = TailWindow {
        initial: 256 << 10,
        max: 32 << 20,
    };
}

/// どの道で答えたか（テストと計測が見る。応答そのものは道によらず同じ）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailPath {
    /// 末尾の窓（`window` バイト）だけを畳んだ
    Window { window: u64 },
    /// 窓がファイル全体に届いた（= 全行の畳み込みそのもの）
    WholeFile,
    /// 全行の読みへ落ちた
    Fallback(FallbackReason),
    /// A/B（[`LEGACY_ENV`] / [`crate::transcript_lines::LEGACY_ENV`]）で修正前と同じ全行の読み
    Legacy,
}

/// 全行の読みへ落ちた理由
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackReason {
    /// 窓が上限に届いても、窓より前の状態が効かない切れ目を確かめられなかった
    Undecided,
    /// 窓の読みの途中で読めなくなった（縮んだ・読み取りの失敗）
    Io,
}

/// 会話ファイルの末尾 `tail` 件を正規化して返す（#3042 の 1 実装。応答は全行の読みとバイト一致）。
/// 返す `Err` はファイルを開けなかったときだけ（全行の読みと同じ）
pub fn read_tail(path: &Path, tail: usize) -> std::io::Result<Vec<Value>> {
    read_tail_with(path, tail, TailWindow::DEFAULT).map(|(messages, _)| messages)
}

/// [`read_tail`] の窓の大きさを指定する版（どの道で答えたかも返す。テストと計測用）
pub fn read_tail_with(
    path: &Path,
    tail: usize,
    window: TailWindow,
) -> std::io::Result<(Vec<Value>, TailPath)> {
    let mut file = File::open(path)?;
    // #3050 の A/B は応答を修正前（UTF-8 でない行で打ち切る）へ戻す。窓の読みは打ち切りを再現しない
    // （窓より前を読まない）ので、どちらの A/B も全行の読みで答える
    if issue3042_legacy() || crate::transcript_lines::issue3050_legacy() {
        return Ok((full_read(&mut file, tail), TailPath::Legacy));
    }
    Ok(read_open(&mut file, tail, window))
}

/// 全行の読み（先頭から行の読みの 1 実装で読み、全行を畳む。読めない所で止まる。
/// UTF-8 でない行で打ち切るのは #3050 の A/B のときだけ）
fn full_read(file: &mut File, tail: usize) -> Vec<Value> {
    if file.seek(SeekFrom::Start(0)).is_err() {
        return Fold::new(tail).finish();
    }
    normalize_lines(crate::transcript_lines::lines(BufReader::new(file)), tail)
}

/// 開いたファイルを末尾の窓から読む
fn read_open(file: &mut File, tail: usize, config: TailWindow) -> (Vec<Value>, TailPath) {
    let tail = tail.max(1);
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return (
            full_read(file, tail),
            TailPath::Fallback(FallbackReason::Io),
        );
    };
    let mut window = Window::new(len);
    let mut size = config.initial.max(1);
    loop {
        if window.extend_to(file, len.saturating_sub(size)).is_err() {
            return (
                full_read(file, tail),
                TailPath::Fallback(FallbackReason::Io),
            );
        }
        if window.start == 0 {
            // 窓がファイル全体に届いた（窓より前が無い = 全行の畳み込みそのもの）
            let mut fold = Fold::new(tail);
            for event in window.events {
                fold.apply(event);
            }
            return (fold.finish(), TailPath::WholeFile);
        }
        if let Some(messages) = settle(&window.events, tail) {
            // 窓より前は読まない（#3050 から全行の読みも UTF-8 でない行で打ち切らないので、
            // 窓より前のバイトが何であっても結果は同じ）
            return (
                messages,
                TailPath::Window {
                    window: len - window.start,
                },
            );
        }
        if size >= config.max {
            return (
                fold_prefix_then_events(file, window, tail),
                TailPath::Fallback(FallbackReason::Undecided),
            );
        }
        size = size.saturating_mul(2).min(config.max);
    }
}

/// 末尾の窓（読んだバイトと、解析済みの手）
struct Window {
    /// 窓の先頭のバイト位置（ここからファイルの末尾までを読んである）
    start: u64,
    /// 窓の先頭の行のかけら（`start` から最初の改行まで。改行を含む。改行が無ければ窓の全部）。
    /// 窓より前の行の続きかもしれないので手には直さず、窓より前の側として扱う
    head: Vec<u8>,
    /// `head` の後ろの完全な行を手に直したもの（ファイルの順）
    events: Vec<LineEvent>,
}

impl Window {
    fn new(len: u64) -> Self {
        Self {
            start: len,
            head: Vec::new(),
            events: Vec::new(),
        }
    }

    /// 窓の先頭を `new_start` まで前へ広げる（広げた分だけ読み、解析済みの手は使い回す）
    fn extend_to(&mut self, file: &mut File, new_start: u64) -> std::io::Result<()> {
        if new_start >= self.start {
            return Ok(());
        }
        let mut chunk = vec![0u8; (self.start - new_start) as usize];
        file.seek(SeekFrom::Start(new_start))?;
        file.read_exact(&mut chunk)?;
        // 前の窓のかけらは、広げた分の最後の行の続き（ここで完全な行になる）
        chunk.extend_from_slice(&self.head);
        let body_from = match new_start {
            0 => 0,
            _ => chunk
                .iter()
                .position(|&b| b == b'\n')
                .map_or(chunk.len(), |p| p + 1),
        };
        let mut events = parse_lines(&chunk[body_from..]);
        events.append(&mut self.events);
        self.events = events;
        chunk.truncate(body_from);
        self.head = chunk;
        self.start = new_start;
        Ok(())
    }
}

/// 完全な行の並び（最後の行だけは改行で終わらないことがある = ファイルの末尾）を手に直す。
/// 切り方と文字列への直し方は全行の読みと同じ 1 実装（[`crate::transcript_lines::lines`]。
/// UTF-8 でない行も U+FFFD へ置き換えて手にする = #3050）。メモリの上なので読みの失敗は無い
fn parse_lines(body: &[u8]) -> Vec<LineEvent> {
    crate::transcript_lines::lines(body)
        .map(|line| line_event(&line))
        .collect()
}

/// 窓の手だけで全行の読みと同じ結果を出せれば、その結果（出せなければ `None` = 窓を広げる）
fn settle(events: &[LineEvent], tail: usize) -> Option<Vec<Value>> {
    let cut = find_cut(events, tail)?;
    let mut fold = Fold::new(tail);
    for event in &events[cut..] {
        fold.apply(event.clone());
    }
    // (C): 切れ目より前のエントリが最後の `out` に残らない
    (fold.pushes() >= tail.max(1)).then(|| fold.finish())
}

/// 抽象の畳み込みが知っている末尾のエントリの種類（[`find_cut`]）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Back {
    /// `role: "assistant"`（同じ requestId の続きが統合される）
    Assistant,
    /// `kind: "notice"`（続く通知が集約される）
    Notice,
    /// それ以外（user の発話・送信待ちの印）
    Other,
}

/// 窓の手の並びで、条件 (A)(B) が成り立つ切れ目 `c`（モジュールの説明）。見つからなければ `None`。
///
/// 1 段目: 窓の先頭で全行の畳み込み（F）の状態は何でもありうるとして、F が**必ず**新しいエントリを積む手を
/// 数える。分かっていること（`last_request_id` と末尾のエントリの種類）だけを持ち、分からなければ数えない:
///
/// - 発話: 窓より前の送信待ちの印と突き合って吸われるかもしれない（数えない。末尾の種類も分からなくなる）
/// - 通知: 末尾が通知でないと分かっているときだけ積む
/// - assistant: `last_request_id` が分かっていて requestId が違う（または requestId が無い）ときだけ積む。
///   F では「`last_request_id` が Some なら末尾は assistant」が常に成り立つので、統合は
///   「requestId が Some で `last_request_id` と同じ」とちょうど同値
/// - enqueue: 必ず積むが `from_queue` の印を残すので、数え直す（以後 `tail` 回積めば押し出される）
/// - dequeue: 印を外すだけ（積む・統合の判断に効かない）
///
/// 2 段目: 数えた手が `tail` 回に届いた点では (A) が成り立ち、`last_request_id` と末尾の種類が確定している。
/// そこから最初に F が必ず積む手が `c`（間の統合・集約は `c` より前のエントリへの変更なので結果に残らない）
fn find_cut(events: &[LineEvent], tail: usize) -> Option<usize> {
    let tail = tail.max(1);
    // F の `last_request_id`（外側の None = 分からない）
    let mut last_request_id: Option<Option<&str>> = None;
    // F の末尾のエントリの種類（None = 分からない）
    let mut back: Option<Back> = None;
    // 最後の enqueue（無ければ窓の先頭）より後で F が必ず積んだ回数
    let mut definite = 0usize;
    let mut i = 0usize;
    while definite < tail {
        let event = events.get(i)?;
        i += 1;
        match event {
            LineEvent::Ignore | LineEvent::Dequeue => {}
            LineEvent::Enqueue { .. } => {
                definite = 0;
                last_request_id = Some(None);
                back = Some(Back::Other);
            }
            LineEvent::Speech { .. } => {
                // 積めば末尾は発話、吸われれば末尾は変わらない
                last_request_id = Some(None);
                if back != Some(Back::Other) {
                    back = None;
                }
            }
            LineEvent::Notice { .. } => {
                if matches!(back, Some(Back::Assistant | Back::Other)) {
                    definite += 1;
                }
                // 積んでも集約しても末尾は通知
                back = Some(Back::Notice);
                last_request_id = Some(None);
            }
            LineEvent::Assistant { request_id, .. } => {
                let rid = request_id.as_deref();
                let pushed = match last_request_id {
                    Some(last) => !(rid.is_some() && rid == last),
                    None => rid.is_none(),
                };
                if pushed {
                    definite += 1;
                }
                // 積めば rid、統合なら元から rid と同じ
                last_request_id = Some(rid);
                back = Some(Back::Assistant);
            }
        }
    }
    // 1 段目の最後の手は必ず積んだ手なので、ここでは両方とも分かっている
    let (mut last_request_id, back) = (last_request_id?, back?);
    loop {
        match events.get(i)? {
            LineEvent::Ignore | LineEvent::Dequeue => {}
            LineEvent::Enqueue { .. } | LineEvent::Speech { .. } => return Some(i),
            LineEvent::Notice { .. } => {
                if back != Back::Notice {
                    return Some(i);
                }
                last_request_id = None;
            }
            LineEvent::Assistant { request_id, .. } => {
                let rid = request_id.as_deref();
                if !(rid.is_some() && rid == last_request_id) {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
}

/// 全行の読みへ落ちる（窓の解析済みの手を使い回す）: 窓より前（`[0, start)` + `head`）だけを全行の読みと
/// 同じ 1 実装（[`crate::transcript_lines::lines`]）で流し読みして畳み、続けて窓の手を畳む。
/// 窓より前の読みの途中で読めなくなったら、全行の読みと同じくそこで止める（窓の手もつながない）
fn fold_prefix_then_events(file: &mut File, window: Window, tail: usize) -> Vec<Value> {
    let mut fold = Fold::new(tail);
    if file.seek(SeekFrom::Start(0)).is_err() {
        return fold.finish();
    }
    let prefix = BufReader::new(
        (&mut *file)
            .take(window.start)
            .chain(window.head.as_slice()),
    );
    let mut lines = crate::transcript_lines::lines(prefix);
    for line in lines.by_ref() {
        fold.apply(line_event(&line));
    }
    if lines.stopped().is_some() {
        return fold.finish();
    }
    for event in window.events {
        fold.apply(event);
    }
    fold.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    // ─────────────── 架空の会話の行（中身はすべて架空の文） ───────────────

    fn esc(s: &str) -> String {
        serde_json::to_string(s).unwrap()
    }

    fn user(text: &str) -> String {
        format!(
            r#"{{"type":"user","timestamp":"2026-12-07T00:00:00Z","message":{{"role":"user","content":{}}}}}"#,
            esc(text)
        )
    }

    fn user_ts(text: &str, ts: &str) -> String {
        format!(
            r#"{{"type":"user","timestamp":"{ts}","message":{{"role":"user","content":{}}}}}"#,
            esc(text)
        )
    }

    fn user_image(text: &str) -> String {
        format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"text","text":{}}},{{"type":"image","source":{{"type":"base64","data":"AAAA"}}}}]}}}}"#,
            esc(text)
        )
    }

    fn notice(summary: &str) -> String {
        user(&format!(
            "<task-notification><summary>{summary}</summary></task-notification>"
        ))
    }

    fn tool_result(size: usize) -> String {
        let body = "架空の出力".repeat(size / 15 + 1);
        format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","content":{}}}]}}}}"#,
            esc(&body)
        )
    }

    fn assistant_text(rid: Option<&str>, text: &str) -> String {
        let rid = rid.map_or(String::new(), |r| format!(r#""requestId":"{r}","#));
        format!(
            r#"{{"type":"assistant",{rid}"timestamp":"2026-12-07T00:00:01Z","message":{{"content":[{{"type":"text","text":{}}}]}}}}"#,
            esc(text)
        )
    }

    fn assistant_thinking(rid: Option<&str>, text: &str) -> String {
        let rid = rid.map_or(String::new(), |r| format!(r#""requestId":"{r}","#));
        format!(
            r#"{{"type":"assistant",{rid}"message":{{"content":[{{"type":"thinking","thinking":{}}}]}}}}"#,
            esc(text)
        )
    }

    fn assistant_tool(rid: Option<&str>, command: &str) -> String {
        let rid = rid.map_or(String::new(), |r| format!(r#""requestId":"{r}","#));
        format!(
            r#"{{"type":"assistant",{rid}"message":{{"content":[{{"type":"tool_use","name":"Bash","input":{{"command":{}}}}}]}}}}"#,
            esc(command)
        )
    }

    fn enqueue(text: &str) -> String {
        format!(
            r#"{{"type":"queue-operation","operation":"enqueue","timestamp":"2026-12-07T00:00:02Z","content":{}}}"#,
            esc(text)
        )
    }

    fn queue_op(op: &str) -> String {
        format!(r#"{{"type":"queue-operation","operation":"{op}"}}"#)
    }

    fn sidechain(text: &str) -> String {
        format!(
            r#"{{"type":"user","isSidechain":true,"message":{{"content":{}}}}}"#,
            esc(text)
        )
    }

    // ─────────────── 読みと比べ方 ───────────────

    /// 全行の読みの基準（行の読みの 1 実装を使わずに組む = 独立の形）: ファイル全体を U+FFFD へ直してから
    /// 改行で切り、改行で終わった行だけ `\r` を 1 つ落として、全行を畳む（#3050 の全行の読みの定義そのもの）
    fn reference(path: &Path, tail: usize) -> String {
        let bytes = std::fs::read(path).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        // `split` の最後は最後の改行の後ろ（空なら行ではない）
        let terminated = lines.len() - 1;
        if lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        for line in lines.iter_mut().take(terminated) {
            if line.ends_with('\r') {
                line.pop();
            }
        }
        serde_json::to_string(&normalize_lines(lines.into_iter(), tail)).unwrap()
    }

    /// #3050 より前の全行の読み（`lines().map_while(Result::ok)` = UTF-8 でない行で打ち切る）。A/B の基準
    fn reference_before_3050(path: &Path, tail: usize) -> String {
        use std::io::BufRead;
        let file = File::open(path).unwrap();
        let messages = normalize_lines(BufReader::new(file).lines().map_while(Result::ok), tail);
        serde_json::to_string(&messages).unwrap()
    }

    fn tail_read(path: &Path, tail: usize, window: TailWindow) -> (String, TailPath) {
        let (messages, path_taken) = read_tail_with(path, tail, window).unwrap();
        (serde_json::to_string(&messages).unwrap(), path_taken)
    }

    /// 窓より前の状態を考えずに窓を畳むだけの素朴な末尾読み（比べる相手。境界の形で全行の読みと
    /// ずれることを示し、テストが境界を本当に突いているかを確かめる）
    fn naive(path: &Path, tail: usize, window: u64) -> String {
        let bytes = std::fs::read(path).unwrap();
        let start = (bytes.len() as u64).saturating_sub(window) as usize;
        let mut body = &bytes[start..];
        if start > 0 {
            let p = body
                .iter()
                .position(|&b| b == b'\n')
                .map_or(body.len(), |p| p + 1);
            body = &body[p..];
        }
        let lines: Vec<String> = String::from_utf8_lossy(body)
            .lines()
            .map(str::to_string)
            .collect();
        serde_json::to_string(&normalize_lines(lines.into_iter(), tail)).unwrap()
    }

    fn write(path: &Path, bytes: &[u8]) {
        let mut file = File::create(path).unwrap();
        file.write_all(bytes).unwrap();
    }

    fn join(lines: &[String]) -> Vec<u8> {
        let mut out = Vec::new();
        for line in lines {
            out.extend_from_slice(line.as_bytes());
            out.push(b'\n');
        }
        out
    }

    /// 窓の大きさを 1 つに固定する（広げない = 決まらなければすぐ全行の読み）
    fn fixed(size: u64) -> TailWindow {
        TailWindow {
            initial: size,
            max: size,
        }
    }

    // ─────────────── 境界の 4 つの形（受け入れ条件 1） ───────────────

    /// 窓の境界をまたぐ統合・集約・キュー・行の途中の形を並べた架空の会話
    fn boundary_conversation() -> Vec<String> {
        let mut lines = Vec::new();
        for round in 0..8 {
            let r = format!("req_{round}");
            // ① 同じ requestId の長い連続（思考・道具・本文。間に tool_result が挟まる）
            lines.push(user(&format!("架空の依頼 {round}")));
            lines.push(assistant_thinking(Some(&r), &format!("架空の思考 {round}")));
            lines.push(assistant_tool(Some(&r), &format!("echo {round}")));
            lines.push(tool_result(120 + round * 20));
            lines.push(assistant_tool(Some(&r), &format!("ls {round}")));
            lines.push(tool_result(40));
            lines.push(assistant_text(
                Some(&r),
                &format!("架空の応答の前半 {round}"),
            ));
            lines.push(assistant_text(
                Some(&r),
                &format!("架空の応答の後半 {round}"),
            ));
            // 道具の往復（requestId が毎回変わる = 必ず積む手）
            for k in 0..3 {
                let rk = format!("req_{round}_{k}");
                lines.push(assistant_tool(Some(&rk), &format!("cat {round}-{k}")));
                lines.push(tool_result(30));
            }
            // ② 連続する通知（集約されて count が増える）
            for k in 0..(round % 4 + 2) {
                lines.push(notice(&format!("架空の通知 {round}-{k}")));
            }
            // ③ キュー: 送信待ち → 間の応答 → dequeue → 本物の user 行（突き合わせ）
            lines.push(enqueue(&format!("架空のキューの発話 {round}")));
            lines.push(assistant_text(
                Some(&format!("req_q{round}")),
                "架空のキューの間の応答",
            ));
            lines.push(queue_op("dequeue"));
            lines.push(user_ts(
                &format!("架空のキューの発話 {round}"),
                "2026-12-07T09:00:00Z",
            ));
            // ③' ターン内に差し込まれて一生 user 行にならない送信待ち + 同じ文面を 2 回（1 巡おき）
            if round % 2 == 1 {
                lines.push(enqueue("架空の同じ文面"));
                lines.push(enqueue("架空の同じ文面"));
                lines.push(assistant_text(None, "requestId の無い架空の応答"));
                lines.push(queue_op("remove"));
                lines.push(user("架空の同じ文面"));
                lines.push(queue_op("popAll"));
            }
            // ④ 行の途中で切れる大きな行（多バイト文字・画像つき・サイドチェーン・壊れた行・補助行）
            lines.push(user_image(&"架空の長い画像つきの発話".repeat(12)));
            lines.push(sidechain("架空のサイドチェーン"));
            lines.push(r#"{"type":"user","message":{"content":"閉じていない"#.to_string());
            lines.push(r#"{"type":"summary","summary":"架空の要約"}"#.to_string());
            lines.push(assistant_text(
                Some(&format!("req_c{round}")),
                "選んでください\n1. 架空の案 A\n2. 架空の案 B",
            ));
        }
        lines
    }

    /// 窓の先頭が各行の境目の前後・行の途中（文字の途中を含む）に来る窓の大きさ
    fn boundary_sizes(lines: &[String], len: u64) -> Vec<u64> {
        let mut sizes = std::collections::BTreeSet::new();
        let mut start = 0u64;
        for line in lines {
            let line_len = line.len() as u64 + 1;
            let from_end = len - start;
            for size in [
                from_end.saturating_sub(1),
                from_end,
                from_end + 1,
                from_end.saturating_sub(line_len / 2),
                from_end.saturating_sub(line_len / 3),
            ] {
                if (1..=len + 2).contains(&size) {
                    sizes.insert(size);
                }
            }
            start += line_len;
        }
        sizes.into_iter().collect()
    }

    #[test]
    fn 境界の4つの形を窓の境界の前後に置いても全行の読みとバイト一致する() {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-tail-3042");
        let path = scratch.path().join("boundary.jsonl");
        let lines = boundary_conversation();
        let bytes = join(&lines);
        write(&path, &bytes);
        let len = bytes.len() as u64;
        let sizes = boundary_sizes(&lines, len);
        let mut windows = 0usize;
        let mut naive_differs = 0usize;
        // tail は 0・1・小・大・30（MCP / スマホの省略時）・1000（ファイル全体より多い）
        for tail in [0usize, 1, 2, 3, 5, 8, 30, 1000] {
            let want = reference(&path, tail);
            // 窓の大きさを 1 つに固定して、窓の先頭を各行の境目の前後・行の途中へ動かす
            // （統合の途中・通知の途中・キューの印の前後・文字の途中のすべてを通る）
            for &size in &sizes {
                let (got, taken) = tail_read(&path, tail, fixed(size));
                assert_eq!(
                    got, want,
                    "tail={tail} 窓={size} バイト（{taken:?}）で全行の読みとずれた"
                );
                if matches!(taken, TailPath::Window { .. }) {
                    windows += 1;
                }
                // 素朴な末尾読みなら同じ窓でずれる（= 境界の形を本当に突いている）
                if naive(&path, tail, size) != want {
                    naive_differs += 1;
                }
            }
            // 倍々に広げる既定の形（小さな初期値から）
            for initial in [1u64, 64, 500, 4096] {
                let (got, _) = tail_read(
                    &path,
                    tail,
                    TailWindow {
                        initial,
                        max: len * 2,
                    },
                );
                assert_eq!(
                    got, want,
                    "tail={tail} 初期の窓={initial} で全行の読みとずれた"
                );
            }
        }
        eprintln!(
            "#3042 境界: 窓 {} 通り × tail 8 通り・窓の結果を使った回 {windows}・素朴な読みならずれた回 {naive_differs}",
            sizes.len()
        );
        // 空振りしていない: 窓の結果を使った回が多数あり、素朴な読みならずれる窓もある
        assert!(windows > 200, "窓の結果を使った回が少ない（{windows}）");
        assert!(
            naive_differs > 100,
            "素朴な末尾読みがほとんどずれない（{naive_differs}）= 境界の形を突けていない"
        );
    }

    /// 境界の形ごとに「素朴な読みならずれる」窓を作り、そこでも一致することを個別に確かめる
    #[test]
    fn 境界の形ごとに素朴な読みはずれるが末尾読みは一致する() {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-tail-3042");
        let path = scratch.path().join("shape.jsonl");
        let filler = |n: usize, tag: &str| -> Vec<String> {
            (0..n)
                .flat_map(|i| {
                    [
                        user(&format!("{tag} の架空の依頼 {i}")),
                        assistant_text(
                            Some(&format!("{tag}_f{i}")),
                            &format!("{tag} の架空の応答 {i}"),
                        ),
                    ]
                })
                .collect()
        };
        // (1) 統合の途中: 末尾の 1 件が 5 行の同じ requestId。窓の先頭がその途中に来る
        let mut merge = filler(3, "統合");
        merge.push(user("統合の直前の架空の依頼"));
        for k in 0..5 {
            merge.push(assistant_text(
                Some("req_long"),
                &format!("統合の架空の断片 {k}"),
            ));
            merge.push(tool_result(200));
        }
        // (2) 集約の途中: 末尾が 6 件の通知
        let mut notices = filler(3, "集約");
        for k in 0..6 {
            notices.push(notice(&format!("集約の架空の通知 {k}")));
            notices.push(tool_result(150));
        }
        // (3) キュー: enqueue が窓の外・本物の user 行が窓の中
        let mut queue = filler(3, "キュー");
        queue.push(enqueue("キューの架空の発話"));
        queue.push(tool_result(600));
        queue.push(queue_op("dequeue"));
        queue.push(user("キューの架空の発話"));
        queue.push(assistant_text(Some("req_after"), "キューの後の架空の応答"));
        // (4) 行の途中・文字の途中: 多バイト文字だけの長い行が窓の先頭をまたぐ
        let mut midline = filler(3, "途中");
        midline.push(user(&"あいうえお".repeat(200)));
        midline.push(assistant_text(Some("req_mid"), "途中の後の架空の応答"));

        for (name, lines, tail) in [
            ("統合", merge, 2usize),
            ("集約", notices, 2),
            ("キュー", queue, 3),
            ("途中", midline, 2),
        ] {
            let bytes = join(&lines);
            write(&path, &bytes);
            let len = bytes.len() as u64;
            let want = reference(&path, tail);
            let mut naive_differs = 0usize;
            for size in 1..=len + 2 {
                let (got, taken) = tail_read(&path, tail, fixed(size));
                assert_eq!(got, want, "{name}: 窓={size}（{taken:?}）でずれた");
                if naive(&path, tail, size) != want {
                    naive_differs += 1;
                }
            }
            assert!(
                naive_differs > 0,
                "{name}: 素朴な読みがずれる窓が無い（形を突けていない）"
            );
        }
    }

    // ─────────────── 判断できない形・UTF-8・行の切り方（受け入れ条件 3） ───────────────

    #[test]
    fn 窓の中に未解決のキューの印が続くと全行の読みへ落ちて一致する() {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-tail-3042");
        let path = scratch.path().join("queued.jsonl");
        // 1 件おきに送信待ちの印（突き合う本物の user 行が来ない）。どこで切っても印が残る
        let mut bytes = Vec::new();
        for i in 0..80 {
            let mut lines = vec![
                enqueue(&format!("架空の送信待ち {i}")),
                assistant_text(Some(&format!("req_{i}")), &format!("架空の応答 {i}")),
            ];
            if i % 3 == 0 {
                lines.push(queue_op("dequeue"));
            }
            bytes.extend_from_slice(&join(&lines));
            // #3050: 窓より前の流し読みも UTF-8 でない行で打ち切らない（JSON として読める行・読めない行）
            if i == 10 || i == 70 {
                bytes.extend_from_slice(
                    b"{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"\xe3\x81\"}]}}\n\xff\n",
                );
            }
        }
        write(&path, &bytes);
        let len = bytes.len() as u64;
        for tail in [3usize, 10, 30] {
            let want = reference(&path, tail);
            assert_ne!(
                want,
                reference_before_3050(&path, tail),
                "tail={tail} 壊れた行を突けていない"
            );
            let (got, taken) = tail_read(
                &path,
                tail,
                TailWindow {
                    initial: 256,
                    max: len / 2,
                },
            );
            assert_eq!(
                taken,
                TailPath::Fallback(FallbackReason::Undecided),
                "tail={tail}"
            );
            assert_eq!(got, want, "tail={tail} 全行の読みへ落ちた応答がずれた");
        }
    }

    #[test]
    fn utf8でない行で打ち切らず窓の結果を使い壊れた行の後ろも出す() {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-tail-3042");
        let path = scratch.path().join("invalid.jsonl");
        let mut head = Vec::new();
        for i in 0..40 {
            head.push(user(&format!("前半の架空の依頼 {i}")));
            head.push(assistant_text(
                Some(&format!("req_a{i}")),
                &format!("前半の架空の応答 {i}"),
            ));
        }
        let mut tail_lines = Vec::new();
        for i in 0..40 {
            tail_lines.push(user(&format!("後半の架空の依頼 {i}")));
            tail_lines.push(assistant_text(
                Some(&format!("req_b{i}")),
                &format!("後半の架空の応答 {i}"),
            ));
        }
        // 壊れた行: 途中で切れた多バイト文字（書き込みの途中で落ちた形 = JSON としては読める）と、
        // JSON としても読めない UTF-8 でない行
        let broken: &[u8] = b"{\"type\":\"user\",\"message\":{\"content\":\"\xe3\x81\"}}";
        let garbage: &[u8] = b"\xff\xfe{\"type\":\"user\",\"message\":{\"content\":\"\xe3";
        for (name, at_front) in [("窓より前", true), ("窓の中", false)] {
            let mut bytes = join(&head);
            if at_front {
                bytes.extend_from_slice(broken);
                bytes.push(b'\n');
                bytes.extend_from_slice(garbage);
                bytes.extend_from_slice(b"\r\n");
            }
            bytes.extend_from_slice(&join(&tail_lines));
            if !at_front {
                bytes.extend_from_slice(broken);
                bytes.push(b'\n');
                bytes.extend_from_slice(garbage);
                bytes.push(b'\n');
                bytes.extend_from_slice(&join(&[user("壊れた行の後の架空の依頼")]));
            }
            write(&path, &bytes);
            let len = bytes.len() as u64;
            for tail in [1usize, 5, 30] {
                let want = reference(&path, tail);
                for size in [64u64, 1000, 3000, len / 2, len + 1] {
                    let (got, taken) = tail_read(&path, tail, fixed(size));
                    assert_eq!(
                        got, want,
                        "{name}: tail={tail} 窓={size}（{taken:?}）でずれた"
                    );
                }
                // #3050 より前の全行の読みは壊れた行で打ち切っていた（壊れた行より後ろが出ない = 直す向き）
                assert_ne!(
                    reference_before_3050(&path, tail),
                    want,
                    "{name}: tail={tail} 修正前と同じ（壊れた行を突けていない）"
                );
            }
            // 窓より前に壊れた行があっても、窓の結果をそのまま使う（窓より前は読まない）
            let (got, taken) = tail_read(&path, 5, fixed(3000));
            if at_front {
                assert!(
                    matches!(taken, TailPath::Window { .. }),
                    "{name}: {taken:?}"
                );
            }
            let messages: Vec<Value> = serde_json::from_str(&got).unwrap();
            let last = messages.last().expect("末尾がある");
            match at_front {
                // 壊れた行より後ろの会話（後半）が末尾に出る
                true => assert_eq!(last["text"], "後半の架空の応答 39", "{name}"),
                false => {
                    assert_eq!(last["text"], "壊れた行の後の架空の依頼", "{name}");
                    // JSON として読める壊れた行は U+FFFD へ直した中身で出る・読めない行はその行だけ飛ぶ
                    let before = &messages[messages.len() - 2];
                    assert_eq!(before["role"], "user", "{name}: {messages:?}");
                    assert_eq!(before["text"], "\u{FFFD}", "{name}: {messages:?}");
                }
            }
        }
    }

    #[test]
    fn 末尾の行が壊れていても窓と全行の読みが一致する() {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-tail-3050");
        let path = scratch.path().join("last.jsonl");
        let mut lines = Vec::new();
        for i in 0..30 {
            lines.push(user(&format!("架空の依頼 {i}")));
            lines.push(assistant_text(Some(&format!("r{i}")), "架空の応答"));
        }
        // 書きかけの最後の行（改行なし・多バイト文字の途中で切れた）/ 壊れた行で終わる（改行あり）/
        // `\r` の直前で切れた
        let endings: [&[u8]; 3] = [
            b"{\"type\":\"user\",\"message\":{\"content\":\"\xe3\x81",
            b"{\"type\":\"user\",\"message\":{\"content\":\"\xe3\x81\"}}\n",
            b"{\"type\":\"user\",\"message\":{\"content\":\"x\xe3\"}}\r\n",
        ];
        for ending in endings {
            let mut bytes = join(&lines);
            bytes.extend_from_slice(ending);
            write(&path, &bytes);
            let len = bytes.len() as u64;
            for tail in [1usize, 3, 30] {
                let want = reference(&path, tail);
                for size in [1u64, 50, 400, len, len + 3] {
                    let (got, taken) = tail_read(&path, tail, fixed(size));
                    assert_eq!(got, want, "{ending:?}: tail={tail} 窓={size}（{taken:?}）");
                }
                let (got, _) = tail_read(&path, tail, TailWindow::DEFAULT);
                assert_eq!(got, want, "{ending:?}: tail={tail} 既定の窓");
            }
        }
    }

    #[test]
    fn crlfと改行の無い最後の行と空のファイルも一致する() {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-tail-3042");
        let path = scratch.path().join("shapes.jsonl");
        let mut crlf = Vec::new();
        for i in 0..30 {
            crlf.extend_from_slice(user(&format!("架空の依頼 {i}")).as_bytes());
            crlf.extend_from_slice(b"\r\n");
            crlf.extend_from_slice(assistant_text(Some(&format!("r{i}")), "架空の応答").as_bytes());
            crlf.extend_from_slice(b"\r\n");
        }
        // 書きかけの最後の行（改行なし・`\r` で終わる）
        crlf.extend_from_slice(assistant_text(Some("rz"), "書きかけでない最後").as_bytes());
        crlf.extend_from_slice(b"\r");
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("crlf", crlf),
            ("空", Vec::new()),
            ("改行だけ", b"\n\n\n".to_vec()),
            ("1 行で改行なし", user("ただ 1 つの架空の発話").into_bytes()),
        ];
        for (name, bytes) in cases {
            write(&path, &bytes);
            let len = bytes.len() as u64;
            for tail in [0usize, 1, 3, 30] {
                let want = reference(&path, tail);
                for size in [1u64, 7, 100, 700, len, len + 5] {
                    let (got, taken) = tail_read(&path, tail, fixed(size.max(1)));
                    assert_eq!(
                        got, want,
                        "{name}: tail={tail} 窓={size}（{taken:?}）でずれた"
                    );
                }
                let (got, _) = tail_read(&path, tail, TailWindow::DEFAULT);
                assert_eq!(got, want, "{name}: tail={tail} 既定の窓でずれた");
            }
        }
    }

    // ─────────────── ランダム化（受け入れ条件 2） ───────────────

    /// SplitMix64（依存を足さない小さな乱数）
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n.max(1)
        }
        fn chance(&mut self, percent: u64) -> bool {
            self.below(100) < percent
        }
    }

    /// 乱数で架空の会話を作る（行の種類・requestId の連続・通知の連続・キューの印・行の大きさ・
    /// UTF-8 でない行 = #3050。半分の会話は壊れた行を含まない）
    fn random_conversation(rng: &mut Rng) -> Vec<u8> {
        let utf8_broken_percent = match rng.chance(50) {
            true => 0,
            false => 1 + rng.below(8),
        };
        // 突き合わせが起きるよう、発話の文面は小さな集まりから選ぶ
        const TEXTS: [&str; 6] = [
            "架空の発話 甲",
            "架空の発話 乙",
            "架空の発話 丙",
            "架空の発話 丁",
            "架空の発話 戊",
            "架空の発話 己",
        ];
        let pick = |rng: &mut Rng| TEXTS[rng.below(TEXTS.len() as u64) as usize];
        let n = 10 + rng.below(120) as usize;
        let mut lines: Vec<(Vec<u8>, bool)> = Vec::new();
        let mut rid = 0u64;
        let mut current_rid: Option<String> = None;
        for _ in 0..n {
            let line = match rng.below(100) {
                0..=14 => user(pick(rng)),
                15..=17 => user_image(pick(rng)),
                18..=29 => {
                    // 通知（連続しやすい）
                    notice(&format!("架空の通知 {}", rng.below(4)))
                }
                30..=37 => enqueue(pick(rng)),
                38..=41 => {
                    queue_op(["dequeue", "remove", "popAll", "clear"][rng.below(4) as usize])
                }
                42..=51 => tool_result(rng.below(400) as usize),
                52..=81 => {
                    // assistant: 同じ requestId を続けるか、新しくするか、requestId 無し
                    if current_rid.is_none() || rng.chance(35) {
                        rid += 1;
                        current_rid = Some(format!("req_{rid}"));
                    }
                    let r = match rng.chance(8) {
                        true => None,
                        false => current_rid.as_deref(),
                    };
                    match rng.below(4) {
                        0 => assistant_thinking(r, &format!("架空の思考 {rid}")),
                        1 => assistant_tool(r, &format!("echo {rid}")),
                        2 => assistant_text(r, "選んで\n1. 架空の案 A\n2. 架空の案 B"),
                        _ => assistant_text(
                            r,
                            &format!("架空の応答 {rid} {}", "長".repeat(rng.below(60) as usize)),
                        ),
                    }
                }
                82..=85 => sidechain(pick(rng)),
                86..=88 => r#"{"type":"user","message":{"content":"閉じていない"#.to_string(),
                89..=91 => r#"{"type":"system","subtype":"架空"}"#.to_string(),
                92..=93 => r#"{"type":"assistant","message":{"content":[]}}"#.to_string(),
                _ => enqueue(&format!(
                    "<task-notification>架空のキューの通知 {}</task-notification>",
                    rng.below(3)
                )),
            };
            let mut line = line.into_bytes();
            // #3050: UTF-8 でない行（改行で終わらない形は次の行とつながる = 書きかけで落ちた後の追記）
            let newline = match rng.chance(utf8_broken_percent) {
                true => corrupt(rng, &mut line),
                false => true,
            };
            lines.push((line, newline));
        }
        let crlf = rng.chance(10);
        let mut out = Vec::new();
        for (i, (line, newline)) in lines.iter().enumerate() {
            out.extend_from_slice(line);
            let last = i + 1 == lines.len();
            // 最後の行は改行で終わらないこともある（書きかけ）
            if !newline || (last && rng.chance(20)) {
                continue;
            }
            if crlf {
                out.push(b'\r');
            }
            out.push(b'\n');
        }
        out
    }

    /// 行を UTF-8 でない形に壊す（#3050）。返すのは改行で終えるか（偽 = 書きかけで次の行とつながる）
    fn corrupt(rng: &mut Rng, line: &mut Vec<u8>) -> bool {
        let at = |rng: &mut Rng, line: &Vec<u8>| rng.below(line.len() as u64 + 1) as usize;
        match rng.below(4) {
            // 多バイト文字の 2 バイト目を落とす（文字列の中なら JSON としては読める = U+FFFD で出る）
            0 => {
                let leads: Vec<usize> = (0..line.len()).filter(|&i| line[i] >= 0xC0).collect();
                match leads.is_empty() {
                    true => {
                        let p = at(rng, line);
                        line.splice(p..p, [0xE3, 0x81]);
                    }
                    false => {
                        let lead = leads[rng.below(leads.len() as u64) as usize];
                        line.remove(lead + 1);
                    }
                }
                true
            }
            // どこかへ壊れたバイトを差す（鍵や構文の上なら JSON として読めない = その行だけ飛ぶ）
            1 => {
                let p = at(rng, line);
                line.insert(p, 0xFF);
                true
            }
            // 書きかけで落ちた（どこかで切れ、改行なしで次の行とつながる）
            2 => {
                let p = at(rng, line);
                line.truncate(p);
                false
            }
            // 壊れたバイトだけの行
            _ => {
                *line = vec![0xE3, 0x81];
                true
            }
        }
    }

    #[test]
    fn ランダムな会話と窓とtailで全行の読みとバイト一致する() {
        // 種は `TAKO_3042_SEED`・件数は `TAKO_3042_CASES` で変えられる（落ちたら種を出す = 再現できる）
        let base = std::env::var("TAKO_3042_SEED")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0x3042_3042);
        let cases = std::env::var("TAKO_3042_CASES")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(3000);
        eprintln!("#3042 ランダム化: 種 {base}・{cases} 件（TAKO_3042_SEED / TAKO_3042_CASES で変えられる）");
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-tail-3042");
        let path = scratch.path().join("random.jsonl");
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        for case in 0..cases {
            let seed = base.wrapping_add(case.wrapping_mul(0x9E37_79B9));
            let mut rng = Rng(seed);
            let bytes = random_conversation(&mut rng);
            write(&path, &bytes);
            let tail = [0usize, 1, 2, 3, 4, 5, 7, 10, 30, 50][rng.below(10) as usize];
            let initial = 1 + rng.below(2048);
            let max = initial + rng.below(8192);
            let want = reference(&path, tail);
            let (got, taken) = tail_read(&path, tail, TailWindow { initial, max });
            assert_eq!(
                got, want,
                "ランダム化の {case} 件目でずれた（種 {seed}・tail={tail}・窓 {initial}..{max}・{taken:?}）。\
                 再現: TAKO_3042_SEED={seed} TAKO_3042_CASES=1"
            );
            let key = match taken {
                TailPath::Window { .. } => "Window".to_string(),
                other => format!("{other:?}"),
            };
            // #3050: UTF-8 でない行を含む会話を数える（窓の結果を使った回・修正前なら打ち切りで応答が違った回）
            if std::str::from_utf8(&bytes).is_err() {
                *counts
                    .entry(format!("UTF-8 でない行あり・{key}"))
                    .or_default() += 1;
                if reference_before_3050(&path, tail) != want {
                    *counts
                        .entry("UTF-8 でない行あり・修正前と違う".into())
                        .or_default() += 1;
                }
            }
            *counts.entry(key).or_default() += 1;
        }
        eprintln!("#3042 ランダム化の道の内訳: {counts:?}");
        // 空振りしていない: 窓の結果を使った回が全体の 1 割を超える
        let windows = counts.get("Window").copied().unwrap_or(0) as u64;
        assert!(
            windows * 10 > cases,
            "窓の結果を使った回が少ない（{windows} / {cases}）: {counts:?}"
        );
        // #3050: UTF-8 でない行を含む会話でも窓の結果を使い、修正前（打ち切り）と応答が違う回がある
        let broken_windows = counts
            .get("UTF-8 でない行あり・Window")
            .copied()
            .unwrap_or(0) as u64;
        let broken_differs = counts
            .get("UTF-8 でない行あり・修正前と違う")
            .copied()
            .unwrap_or(0) as u64;
        assert!(
            broken_windows * 20 > cases && broken_differs * 20 > cases,
            "UTF-8 でない行を含む会話を突けていない（窓 {broken_windows}・修正前と違う {broken_differs} / {cases}）: {counts:?}"
        );
    }

    // ─────────────── A/B（受け入れ条件 5） ───────────────

    #[test]
    fn 門は検証プロセスの外ではenvを読まない() {
        // 本番の GUI・daemon・CLI では env があっても末尾読みのまま（値の書き換えは要らない: 門が先に断る）
        assert!(!legacy_in(false));
    }

    #[test]
    fn legacyは全行の読みへ戻り応答は同じ() {
        if tako_core::run_alone!(legacyは全行の読みへ戻り応答は同じ) {
            return;
        }
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-tail-3042");
        let path = scratch.path().join("legacy.jsonl");
        let bytes = join(&boundary_conversation());
        write(&path, &bytes);
        let mut before = Vec::new();
        for tail in [0usize, 1, 5, 30, 50] {
            let (got, taken) = tail_read(
                &path,
                tail,
                TailWindow {
                    initial: 512,
                    max: 1 << 20,
                },
            );
            assert_ne!(taken, TailPath::Legacy, "既定は末尾読みの道");
            // 末尾の数件なら窓だけで答える（30 / 50 件はこの会話では全体まで広がる）
            if tail <= 5 {
                assert!(
                    matches!(taken, TailPath::Window { .. }),
                    "tail={tail}: {taken:?}"
                );
            }
            before.push(got);
        }
        std::env::set_var(LEGACY_ENV, "1");
        assert!(issue3042_legacy());
        for (i, tail) in [0usize, 1, 5, 30, 50].into_iter().enumerate() {
            let (got, taken) = tail_read(
                &path,
                tail,
                TailWindow {
                    initial: 512,
                    max: 1 << 20,
                },
            );
            assert_eq!(taken, TailPath::Legacy);
            assert_eq!(got, before[i], "tail={tail} A/B と末尾読みで応答がずれた");
            assert_eq!(got, reference(&path, tail));
        }
        std::env::remove_var(LEGACY_ENV);
    }

    #[test]
    fn legacy_3050は全行の読みでutf8でない行の打ち切りへ戻る() {
        if tako_core::run_alone!(legacy_3050は全行の読みでutf8でない行の打ち切りへ戻る)
        {
            return;
        }
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-tail-3050");
        let path = scratch.path().join("legacy.jsonl");
        let mut bytes = join(&boundary_conversation());
        bytes.extend_from_slice(b"{\"type\":\"user\",\"message\":{\"content\":\"\xe3\x81\"}}\n");
        bytes.extend_from_slice(&join(&boundary_conversation()));
        bytes.extend_from_slice(&join(&[user("壊れた行の後の架空の依頼")]));
        write(&path, &bytes);
        let window = TailWindow {
            initial: 512,
            max: 1 << 20,
        };
        let mut fixed_answers = Vec::new();
        for tail in [1usize, 5, 30] {
            let (got, taken) = tail_read(&path, tail, window);
            assert_ne!(taken, TailPath::Legacy, "既定は末尾読みの道");
            assert_eq!(got, reference(&path, tail));
            assert!(got.contains("壊れた行の後の架空の依頼"), "tail={tail}");
            fixed_answers.push(got);
        }
        std::env::set_var(crate::transcript_lines::LEGACY_ENV, "1");
        assert!(crate::transcript_lines::issue3050_legacy());
        for (i, tail) in [1usize, 5, 30].into_iter().enumerate() {
            let (got, taken) = tail_read(&path, tail, window);
            assert_eq!(taken, TailPath::Legacy, "tail={tail}");
            assert_eq!(got, reference_before_3050(&path, tail), "tail={tail}");
            assert!(!got.contains("壊れた行の後の架空の依頼"), "tail={tail}");
            assert_ne!(got, fixed_answers[i], "tail={tail}");
        }
        std::env::remove_var(crate::transcript_lines::LEGACY_ENV);
    }
}
