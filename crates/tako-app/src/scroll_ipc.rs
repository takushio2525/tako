//! 器のペインへの CLI / MCP のスクロール（`tako scroll` / MCP `tako_scroll_pane`）の段（Issue #3027）
//!
//! 器のペインのスクロールバックは器（tmux）の側にあり、表示は tako が持つローカルミラー（#159）。
//! 位置を決めるには器へ 2 つ聞く: スクロール実体の解決（`tako_core::scroll::resolve_target` = 上限 5 秒の
//! `list-panes` + `list-sessions`。初回だけ）と、履歴行数とマウス要求の状態（`history_state` = 上限 5 秒）。
//! 修正前はこれを IPC の同期の dispatch（= UI スレッド）で待っていたので、器が詰まると画面とすべての
//! IPC が止まった（注入で `dispatch:Scroll` 5063ms）。GUI のホイール / スクロールバーは同じ問い合わせを
//! もともと background で回している（`pump_mirror`）。
//!
//! ここは IPC の経路を 3 段に分ける:
//!
//! 1. 準備（UI）: 受付の札を配って要求を受付順の列（[`IpcScrollQueue`]）へ積み、問い合わせの材料
//!    （解決済みの実体の写しか、解決の起点）を写した仕事を返す。器には触らない
//! 2. 問い合わせ（background）: [`mirror_scroll_query`]
//! 3. 着地（UI）: 答えを反映し、**受付順に**位置を当てる（[`ScrollCtl::land_ipc_scroll`]）
//!
//! ## 受付順の守り方
//!
//! 続けて届いた要求の問い合わせは background で並んで走るので、終わる順は受付順と限らない。相対の
//! `delta` は当てる順で結果が変わる（0 から -3 → +5 は 5、+5 → -3 は 2）ので、着地は「自分より前の札で
//! まだ当てていない要求を受付順に先に当て、その答えを覚えておき、最後に自分を当てる」。先に当てられた
//! 要求は、自分の着地で覚えた答えを返すだけ。**どの段も待たない**（background のスレッドを番待ちで
//! 塞がない = 器が詰まっても順番待ちの列が background の手を食わない）。
//!
//! 同期の口（`backend_scroll_view` = 段を持たない経路・A/B の `TAKO_3027_LEGACY=1`・セルフテストの直呼び）も
//! 同じ 3 段をその場で順に通す（位置の計算の実装を 2 本にしない）。

use std::collections::{HashMap, VecDeque};

use tako_control::{MirrorScrollLanded, MirrorScrollPrepared, MirrorScrollProbe};
use tako_core::scroll::ScrollTarget;

use super::*;

/// 受付の記録を持っておく上限（準備から）。問い合わせは上限つき（解決 3 本 + history_state 1 本 = 最長 20 秒）
/// なので、これを過ぎても着地が来ない札は background の仕事が落ちたもの。スクロールの状態を畳むのを妨げない
const IPC_IN_FLIGHT_KEEP: std::time::Duration = std::time::Duration::from_secs(60);

/// 受付順の列（[`ScrollCtl`] が 1 ペインに 1 つ持つ。#3027）
#[derive(Default)]
pub(crate) struct IpcScrollQueue {
    /// 準備で積んだまだ当てていない要求（受付順）
    queue: VecDeque<Queued>,
    /// 後の札の着地が先に当てた要求の答え（札 → (表示位置, 履歴行数)）。自分の着地で取り出す
    done: HashMap<u64, (usize, usize)>,
    /// 反映した問い合わせの答えのうち最も後の札（古い答えで新しい答えを上書きしない）
    probe_ticket: Option<u64>,
    /// 最後に積んだ時刻（[`IPC_IN_FLIGHT_KEEP`] の起点）
    last_queued: Option<std::time::Instant>,
}

struct Queued {
    ticket: u64,
    to: Option<usize>,
    delta: Option<i32>,
}

impl IpcScrollQueue {
    /// 着地を待つ札があるか（ティッカーの片付けが [`ScrollCtl`] を畳まない条件）
    pub(crate) fn in_flight(&self) -> bool {
        (!self.queue.is_empty() || !self.done.is_empty())
            && self
                .last_queued
                .is_some_and(|at| at.elapsed() < IPC_IN_FLIGHT_KEEP)
    }

    fn push(&mut self, ticket: u64, to: Option<usize>, delta: Option<i32>) {
        self.queue.push_back(Queued { ticket, to, delta });
        self.last_queued = Some(std::time::Instant::now());
    }

    /// 札の記録を消す（器のペインでなくなったときの着地）
    fn forget(&mut self, ticket: u64) {
        self.queue.retain(|q| q.ticket != ticket);
        self.done.remove(&ticket);
    }
}

impl ScrollCtl {
    /// 問い合わせの答えを反映する（修正前の `backend_scroll_view` の反映と同じ）。実体は未解決のときだけ
    /// 入れる。後の札の答えを反映済みなら、状態（履歴行数・マウス要求）は古い答えで上書きしない
    fn apply_ipc_probe(&mut self, ticket: u64, probe: MirrorScrollProbe) {
        let MirrorScrollProbe { target, state } = probe;
        if self.target.is_none() {
            self.target = Some(target);
        }
        if self.ipc.probe_ticket.is_some_and(|newer| newer > ticket) {
            return;
        }
        self.ipc.probe_ticket = Some(ticket);
        if let Some(s) = state {
            self.known_history = s.history;
            self.wants_mouse = Some(s.mouse);
            self.wants_sgr = s.sgr;
            if let Some(m) = self.mirror.as_mut() {
                m.total_history = m.total_history.max(s.history);
            }
        }
    }

    /// 1 本ぶんの位置を当てる（修正前の `backend_scroll_view` の位置の計算と同じ）。
    /// 戻り値は (クランプ後の表示位置, 履歴行数)
    fn apply_ipc_scroll(&mut self, to: Option<usize>, delta: Option<i32>) -> (usize, usize) {
        let history = self.known_history;
        let current = self
            .mirror
            .as_ref()
            .map(|m| m.position)
            .unwrap_or(self.pending_rows);
        let goal = match (to, delta) {
            (Some(t), None) => t as f32,
            (None, Some(d)) => current + d as f32,
            _ => current,
        }
        .clamp(0.0, history as f32);
        match self.mirror.as_mut() {
            Some(m) => {
                m.position = goal;
                if m.position <= 0.0 {
                    self.mirror = None;
                }
                self.pending_rows = 0.0;
            }
            None => {
                self.pending_rows = goal;
            }
        }
        (goal.round() as usize, history)
    }

    /// 着地（#3027）: 答えを反映し、受付順に位置を当てる。自分より前の札でまだ当てていない要求は
    /// 先に当てて答えを覚える。自分の答えを先に当てられていれば、それを返すだけ
    pub(crate) fn land_ipc_scroll(&mut self, landed: MirrorScrollLanded) -> (usize, usize) {
        let MirrorScrollLanded {
            ticket,
            to,
            delta,
            probe,
        } = landed;
        self.last_activity = std::time::Instant::now();
        self.apply_ipc_probe(ticket, probe);
        if let Some(done) = self.ipc.done.remove(&ticket) {
            return done;
        }
        if !self.ipc.queue.iter().any(|q| q.ticket == ticket) {
            // 受付の記録が無い（問い合わせの最中にスクロールの状態が畳まれ、作り直された）: 自分だけを今当てる
            return self.apply_ipc_scroll(to, delta);
        }
        let mut mine = None;
        while self.ipc.queue.front().is_some_and(|q| q.ticket <= ticket) {
            let Some(q) = self.ipc.queue.pop_front() else {
                break;
            };
            let answer = self.apply_ipc_scroll(q.to, q.delta);
            if q.ticket == ticket {
                mine = Some(answer);
            } else {
                self.ipc.done.insert(q.ticket, answer);
            }
        }
        mine.unwrap_or_else(|| self.apply_ipc_scroll(to, delta))
    }
}

/// 器のペインのスクロールの問い合わせ（#3027。**background で呼ぶ**。同期の口 = A/B と直呼びだけ UI スレッド）。
/// 解決済みの実体（準備の段の写し）があればそのまま、無ければ起点から解決し（ネスト候補 = 既定サーバー + 器の
/// socket = GUI のホイールの `pump_mirror` と同じ）、`history_state` を 1 回聞く
pub(crate) fn mirror_scroll_query(
    target: Option<ScrollTarget>,
    source: MirrorSource,
    socket: &str,
) -> MirrorScrollProbe {
    let target = target.unwrap_or_else(|| match source {
        MirrorSource::Backend(backend) => {
            tako_core::scroll::resolve_target(socket, &backend, &[None, Some(socket)])
        }
        MirrorSource::Fixed(t) => t,
    });
    let state = tako_core::scroll_mirror::history_state(&target);
    MirrorScrollProbe { target, state }
}

impl TakoApp {
    /// 準備（#3027。**UI スレッド**）: 札を配り、受付順の列へ積み、問い合わせの材料を写す。器には触らない
    pub(crate) fn mirror_scroll_prepare_ipc(
        &mut self,
        pane: PaneId,
        to: Option<usize>,
        delta: Option<i32>,
    ) -> Option<MirrorScrollPrepared> {
        let source = self.mirror_source(pane)?;
        let ticket = self.next_scroll_ticket;
        self.next_scroll_ticket += 1;
        let ctl = self.scroll_ctls.entry(pane).or_default();
        ctl.last_activity = std::time::Instant::now();
        ctl.ipc.push(ticket, to, delta);
        let target = ctl.target.clone();
        let socket = tako_core::tmux_backend::socket_name();
        Some(MirrorScrollPrepared {
            ticket,
            query: Box::new(move || mirror_scroll_query(target, source, &socket)),
        })
    }

    /// 着地（#3027。**UI スレッド**）。問い合わせの最中に器のペインでなくなっていたら、積んだ要求を捨てて断る
    pub(crate) fn mirror_scroll_land_ipc(
        &mut self,
        pane: PaneId,
        landed: MirrorScrollLanded,
    ) -> Option<(usize, usize)> {
        if !self.mirror_scroll_pane(pane) {
            if let Some(ctl) = self.scroll_ctls.get_mut(&pane) {
                ctl.ipc.forget(landed.ticket);
            }
            return None;
        }
        Some(
            self.scroll_ctls
                .entry(pane)
                .or_default()
                .land_ipc_scroll(landed),
        )
    }

    /// 同期の口（#3027。段を持たない経路・A/B の `TAKO_3027_LEGACY=1`・セルフテストの直呼び）。
    /// 準備 → 問い合わせ → 着地を**その場（UI スレッド）**で順に通す = 段と同じ 1 実装
    pub(crate) fn mirror_scroll_now(
        &mut self,
        pane: PaneId,
        to: Option<usize>,
        delta: Option<i32>,
    ) -> Option<(usize, usize)> {
        let MirrorScrollPrepared { ticket, query } =
            self.mirror_scroll_prepare_ipc(pane, to, delta)?;
        let probe = query();
        self.mirror_scroll_land_ipc(
            pane,
            MirrorScrollLanded {
                ticket,
                to,
                delta,
                probe,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tako_core::scroll_mirror::{HistoryState, ScrollMirror};

    fn target() -> ScrollTarget {
        ScrollTarget::Backend {
            socket: "tako-test".into(),
            session: "tako-0000".into(),
        }
    }

    fn probe(history: usize) -> MirrorScrollProbe {
        MirrorScrollProbe {
            target: target(),
            state: Some(HistoryState {
                history,
                mouse: false,
                sgr: true,
            }),
        }
    }

    fn landed(
        ticket: u64,
        to: Option<usize>,
        delta: Option<i32>,
        history: usize,
    ) -> MirrorScrollLanded {
        MirrorScrollLanded {
            ticket,
            to,
            delta,
            probe: probe(history),
        }
    }

    /// 修正前の `backend_scroll_view` の位置の計算（比べる相手。#3027 の前の main の本体をそのまま写した）
    fn legacy_view(
        ctl: &mut ScrollCtl,
        to: Option<usize>,
        delta: Option<i32>,
        history: usize,
    ) -> (usize, usize) {
        if ctl.target.is_none() {
            ctl.target = Some(target());
        }
        ctl.known_history = history;
        ctl.wants_mouse = Some(false);
        ctl.wants_sgr = true;
        if let Some(m) = ctl.mirror.as_mut() {
            m.total_history = m.total_history.max(history);
        }
        let history = ctl.known_history;
        let current = ctl
            .mirror
            .as_ref()
            .map(|m| m.position)
            .unwrap_or(ctl.pending_rows);
        let goal = match (to, delta) {
            (Some(t), None) => t as f32,
            (None, Some(d)) => current + d as f32,
            _ => current,
        }
        .clamp(0.0, history as f32);
        match ctl.mirror.as_mut() {
            Some(m) => {
                m.position = goal;
                if m.position <= 0.0 {
                    ctl.mirror = None;
                }
                ctl.pending_rows = 0.0;
            }
            None => {
                ctl.pending_rows = goal;
            }
        }
        (goal.round() as usize, history)
    }

    fn with_mirror(position: f32, total: usize) -> ScrollCtl {
        ScrollCtl {
            mirror: Some(ScrollMirror {
                lines: Vec::new(),
                total_history: total,
                position,
            }),
            ..ScrollCtl::default()
        }
    }

    /// 1 本ずつ（受付順 = 着地順）なら修正前の計算と同じ答え・同じ状態（delta の正負・先頭 / 末尾を越える値・
    /// `to`・ミラーの有無）
    #[test]
    fn issue3027_1本ずつなら修正前の位置の計算と同じ() {
        let ops: &[(Option<usize>, Option<i32>)] = &[
            (None, Some(3)),
            (None, Some(-1)),
            (None, Some(100_000)),
            (None, Some(-100_000)),
            (Some(50), None),
            (Some(999_999), None),
            (None, Some(7)),
            (Some(0), None),
            (None, Some(-5)),
        ];
        for start_mirror in [None, Some(10.0_f32)] {
            let mut new = match start_mirror {
                Some(p) => with_mirror(p, 120),
                None => ScrollCtl::default(),
            };
            let mut old = match start_mirror {
                Some(p) => with_mirror(p, 120),
                None => ScrollCtl::default(),
            };
            for (i, (to, delta)) in ops.iter().copied().enumerate() {
                let ticket = i as u64;
                new.ipc.push(ticket, to, delta);
                let got = new.land_ipc_scroll(landed(ticket, to, delta, 120));
                let want = legacy_view(&mut old, to, delta, 120);
                assert_eq!(
                    got, want,
                    "{i} 本目（to={to:?} delta={delta:?}）の答えが修正前と違う"
                );
                assert_eq!(
                    new.pending_rows, old.pending_rows,
                    "{i} 本目の pending_rows"
                );
                assert_eq!(
                    new.mirror.as_ref().map(|m| m.position),
                    old.mirror.as_ref().map(|m| m.position),
                    "{i} 本目のミラーの位置"
                );
                assert_eq!(new.known_history, old.known_history);
            }
            assert!(!new.ipc.in_flight(), "当て終えた列が残っている");
        }
    }

    /// background の終わる順が受付と逆でも、受付順に当たる（A=--to 20 → 20・B=+5 → 25・C=-3 → 22）
    #[test]
    fn issue3027_着地が逆順でも受付順に当たる() {
        let mut ctl = ScrollCtl::default();
        let reqs = [(0, Some(20), None), (1, None, Some(5)), (2, None, Some(-3))];
        for (ticket, to, delta) in reqs {
            ctl.ipc.push(ticket, to, delta);
        }
        assert!(ctl.ipc.in_flight());
        // C → B → A の順に着地する
        let c = ctl.land_ipc_scroll(landed(2, None, Some(-3), 100));
        let b = ctl.land_ipc_scroll(landed(1, None, Some(5), 100));
        let a = ctl.land_ipc_scroll(landed(0, Some(20), None, 100));
        assert_eq!((a.0, b.0, c.0), (20, 25, 22));
        assert_eq!(ctl.pending_rows, 22.0, "最後に当たったのは受付の最後（C）");
        assert!(!ctl.ipc.in_flight(), "当て終えた列が残っている");
        // 修正していない形（着地順に当てる）なら 0 / 5 / 20 で最後は 20 になる（試し方が効いていることの確認）
        let mut naive = ScrollCtl {
            known_history: 100,
            ..ScrollCtl::default()
        };
        let c = naive.apply_ipc_scroll(None, Some(-3));
        let b = naive.apply_ipc_scroll(None, Some(5));
        let a = naive.apply_ipc_scroll(Some(20), None);
        assert_ne!((a.0, b.0, c.0), (20, 25, 22));
    }

    /// 真ん中だけ先に着地しても受付順（A は未着地のまま B が A を先に当てる）
    #[test]
    fn issue3027_途中の札が先に着地しても前を先に当てる() {
        let mut ctl = ScrollCtl::default();
        ctl.ipc.push(10, None, Some(4));
        ctl.ipc.push(11, None, Some(6));
        ctl.ipc.push(12, None, Some(-2));
        let b = ctl.land_ipc_scroll(landed(11, None, Some(6), 50));
        assert_eq!(b.0, 10, "A（+4）を先に当ててから B（+6）");
        let c = ctl.land_ipc_scroll(landed(12, None, Some(-2), 50));
        assert_eq!(c.0, 8);
        let a = ctl.land_ipc_scroll(landed(10, None, Some(4), 50));
        assert_eq!(a.0, 4, "A は B の着地が当てた答えを返す");
        assert!(!ctl.ipc.in_flight());
    }

    /// 古い札の答え（遅れて着地した前の要求）で、新しい札が反映した履歴行数を上書きしない
    #[test]
    fn issue3027_古い答えで新しい状態を上書きしない() {
        let mut ctl = ScrollCtl::default();
        ctl.ipc.push(0, None, Some(1));
        ctl.ipc.push(1, None, Some(1));
        ctl.land_ipc_scroll(landed(1, None, Some(1), 300));
        assert_eq!(ctl.known_history, 300);
        ctl.land_ipc_scroll(landed(0, None, Some(1), 200));
        assert_eq!(
            ctl.known_history, 300,
            "遅れて着いた古い答え（200）で戻した"
        );
    }

    /// 器が答えない（state が None）: 履歴行数は前の値のまま、実体の解決は入る（修正前と同じ）
    #[test]
    fn issue3027_器が答えなければ前の履歴で当てる() {
        let mut ctl = ScrollCtl {
            known_history: 40,
            ..ScrollCtl::default()
        };
        ctl.ipc.push(0, None, Some(-3));
        let got = ctl.land_ipc_scroll(MirrorScrollLanded {
            ticket: 0,
            to: None,
            delta: Some(-3),
            probe: MirrorScrollProbe {
                target: target(),
                state: None,
            },
        });
        assert_eq!(got, (0, 40));
        assert_eq!(ctl.target, Some(target()));
        assert_eq!(ctl.wants_mouse, None, "答えが無いのにマウス要求を決めた");
    }

    /// 受付の記録が無い札（スクロールの状態が作り直された）は自分だけを当てる
    #[test]
    fn issue3027_記録の無い札は自分だけを当てる() {
        let mut ctl = ScrollCtl::default();
        let got = ctl.land_ipc_scroll(landed(7, Some(12), None, 30));
        assert_eq!(got, (12, 30));
        assert!(!ctl.ipc.in_flight());
    }

    /// 器のペインでなくなった着地: 札を捨てる（列に残さない）
    #[test]
    fn issue3027_捨てた札は列に残らない() {
        let mut q = IpcScrollQueue::default();
        q.push(0, None, Some(1));
        q.push(1, None, Some(1));
        q.forget(0);
        q.forget(1);
        assert!(!q.in_flight());
    }
}
