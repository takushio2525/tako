//! 塞がりの最中の主スレッドのスタックを perf.log の 1 行にする（**診断専用**。#2666 段 2）
//!
//! 画面構成の変更（蓋の開閉・画面スリープ・外部ディスプレイの出入り）で UI が止まる件は、段 1 で
//! 「画面構成の変更の処理中」と名指せるようになったが、止まっているのが描画の面の待ち（`nextDrawable`）か、
//! display link の作り直しか、OS の内側か、tako の関数かは分からなかった。次の 1 件で決着を付けるため、
//! **塞がりの最中に**主スレッドの番地の並びを写し、終わったら関数名の並びを 1 行だけ残す。
//!
//! ## いつ採るか（[`Watch::tick`]。監視スレッドが 50 ms ごとに呼ぶ）
//!
//! 次が全部そろったときだけ採り始める。普段の 1 周は錠 1 つと時刻の比較で終わる。
//!
//! 1. UI ストールの監視ループのタイマーが期限を [`diag::STALL_REPORT_OVER`]（0.5 秒）過ぎた
//! 2. 期限から今までに画面構成の変更が重なっている（分類が使うのと同じ
//!    [`diag::reconfig_overlapping_since`] = 途中か、end から 2 秒以内）
//! 3. その塞がりをまだ見ていない（塞がり 1 回につき 1 回）
//! 4. 前の採取から [`CAPTURE_INTERVAL`] 以上空いていて、直近 24 時間の採取が [`CAPTURES_PER_DAY`] 回未満
//!
//! 採り始めたら 1 周に 1 枚、塞がりが終わる（監視ループがタイマーを掛け直す）か [`CAPTURE_MAX`] を過ぎるまで写す。
//! 1 枚だけにしないのは、本番の 4.42 秒の件のように、begin の直後と end の後で止まる場所が違いうるため
//! （どこに何枚あったかを数で残す）。行を書くのは最後の 1 回だけ。
//!
//! 期限からの遅れは `Instant` で測る: タイマーもストールの行の遅延も同じ時計で、スリープ中に進まない。
//! 壁時計を混ぜると、スリープ明けの 1 周目が「何時間も止まっていた」に見えて空振りの採取をする。
//! 採取の間隔と 1 日の上限は人の時間の窓なので [`Stamp`] で測る（#3106）。
//!
//! ## 書かないもの
//!
//! 行に入るのは関数名・モジュール名（ファイル名だけ）・モジュールの頭からの距離・ビルドの印・枚数・時間だけ
//! （形は [`main_stack::Frame`] が決める）。番地そのもの・パス・引数・メモリの中身は書かず、原本も残さない。
//!
//! A/B は `TAKO_2666_LEGACY=1`（採らない）。採る側の OS 差は境界 B40 [`crate::platform::main_stack`]。

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tako_core::monotonic::Stamp;

use crate::diag::{self, StallTimer};
use crate::platform::main_stack::{self, CaptureError, Frame, RawStack, Shot};

/// 前の採取の始まりからこれだけ空ける。同じ再構成の続きの塞がりで回数を使い切らないため。
/// 本番では 1.06 秒の塞がりの約 3 秒後に 3.40 秒の塞がりが来た（12/18 21:40）ので、それは採れる長さにする
pub const CAPTURE_INTERVAL: Duration = Duration::from_secs(2);
/// [`CAPTURES_PER_DAY`] を数える窓
pub const CAPTURE_DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// 1 日（直近 24 時間）に採る回数の上限（GUI の起動ごとに数える。つなぎ直しが続く日に perf.log を埋めない）
pub const CAPTURES_PER_DAY: usize = 10;
/// 1 回の採取で写し続ける長さの上限（終わらない塞がりでも行を残す）
pub const CAPTURE_MAX: Duration = Duration::from_secs(10);

/// 行に載せる場所の数（枚数の多い順）
const PLACES_MAX: usize = 3;
/// 1 つめの場所に載せる段の数（手前から）
const FIRST_FRAMES_MAX: usize = 32;
/// 2 つめからの場所に載せる段の数
const REST_FRAMES_MAX: usize = 12;

/// 行の頭（grep の目印）
const HEAD: &str = "塞がりの最中のスタック（画面構成の変更の近く）";

/// 採らなかった理由
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// 前の採取から間が無い
    Interval { since: Duration },
    /// 直近 24 時間の上限
    DayLimit,
}

/// 採った回数の帳簿（直近 24 時間の採取の始まり）
#[derive(Debug, Default)]
struct Budget {
    taken: VecDeque<Stamp>,
}

impl Budget {
    fn take(&mut self, now: Stamp) -> Result<(), Refusal> {
        self.taken.retain(|t| now.gap_since(t) < CAPTURE_DAY);
        if let Some(last) = self.taken.back() {
            let since = now.gap_since(last);
            if since < CAPTURE_INTERVAL {
                return Err(Refusal::Interval { since });
            }
        }
        if self.taken.len() >= CAPTURES_PER_DAY {
            return Err(Refusal::DayLimit);
        }
        self.taken.push_back(now);
        Ok(())
    }
}

/// 同じ番地の並びで続いた写し
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    stack: RawStack,
    shots: usize,
    /// 最初と最後に見た時点（期限からの遅れ）
    first: Duration,
    last: Duration,
}

/// 採っている最中の 1 回
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    timer: StallTimer,
    started: Instant,
    synthetic: bool,
    places: Vec<Place>,
    shots: usize,
    /// 途中で採れなかった枚数（最初の 1 枚が採れなければ [`Outcome::Failed`]）
    missed: usize,
    /// 主スレッドを止めていた長さの合計（= 塞がりを延ばした分）と、1 枚の最大
    held_total: Duration,
    held_max: Duration,
}

impl Run {
    fn add(&mut self, shot: Shot, now: Instant) {
        let at = now.saturating_duration_since(self.timer.deadline);
        self.shots += 1;
        self.held_total += shot.held;
        self.held_max = self.held_max.max(shot.held);
        match self.places.iter_mut().find(|p| p.stack == shot.stack) {
            Some(place) => {
                place.shots += 1;
                place.last = at;
            }
            None => self.places.push(Place {
                stack: shot.stack,
                shots: 1,
                first: at,
                last: at,
            }),
        }
    }
}

/// 塞がり 1 回の結果（perf.log の 1 行になる）
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    /// 採れた（`ended` = 塞がりが終わるまで見届けた）
    Taken { run: Run, ended: bool },
    /// 間隔か上限で採らなかった
    Refused(Refusal),
    /// 採れなかった
    Failed(CaptureError),
}

/// 監視スレッドが持つ状態（主スレッドは触らない）
#[derive(Debug, Default)]
pub struct Watch {
    /// もう見た塞がり（タイマーの番号）
    judged: Option<u64>,
    run: Option<Run>,
    budget: Budget,
}

impl Watch {
    /// 監視スレッドの 1 周。塞がりを 1 回見終わったら perf.log の行を返す（普段は `None`）
    pub fn tick(&mut self) -> Option<String> {
        if !main_stack::SUPPORTED || diag::issue2666_legacy() {
            return None;
        }
        let timer = diag::stall_timer()?;
        self.step(
            Stamp::now(),
            timer,
            |deadline| diag::reconfig_overlapping_since(deadline).map(|r| r.synthetic),
            || {
                if diag::issue2666_no_stack() {
                    return Err(CaptureError::Injected);
                }
                main_stack::capture()
            },
        )
        .map(|outcome| line(&outcome, main_stack::frames, main_stack::executable_id))
    }

    /// [`Self::tick`] の判断（時刻・再構成の重なり・写す口は呼び手が渡す）。
    /// `near` は画面構成の変更が重なっていれば「検証の合成か」を返す
    fn step(
        &mut self,
        now: Stamp,
        timer: StallTimer,
        near: impl FnOnce(Instant) -> Option<bool>,
        shoot: impl FnOnce() -> Result<Shot, CaptureError>,
    ) -> Option<Outcome> {
        if let Some(mut run) = self.run.take() {
            let ended = run.timer.seq != timer.seq;
            if ended || now.mono().saturating_duration_since(run.started) >= CAPTURE_MAX {
                return Some(Outcome::Taken { run, ended });
            }
            match shoot() {
                Ok(shot) => run.add(shot, now.mono()),
                Err(_) => run.missed += 1,
            }
            self.run = Some(run);
            return None;
        }
        if self.judged == Some(timer.seq)
            || now.mono().saturating_duration_since(timer.deadline) < diag::STALL_REPORT_OVER
        {
            return None;
        }
        // 重なっていなければ「見た」にしない: begin は塞がりの途中で届くことがある
        let synthetic = near(timer.deadline)?;
        self.judged = Some(timer.seq);
        if let Err(refusal) = self.budget.take(now) {
            return Some(Outcome::Refused(refusal));
        }
        match shoot() {
            Ok(shot) => {
                let mut run = Run {
                    timer,
                    started: now.mono(),
                    synthetic,
                    places: Vec::new(),
                    shots: 0,
                    missed: 0,
                    held_total: Duration::ZERO,
                    held_max: Duration::ZERO,
                };
                run.add(shot, now.mono());
                self.run = Some(run);
                None
            }
            Err(e) => Some(Outcome::Failed(e)),
        }
    }
}

/// 名前まで直した場所（番地が違っても、同じ関数の並びなら 1 つに数える）
struct Named {
    key: Vec<String>,
    frames: Vec<Frame>,
    shots: usize,
    first: Duration,
    last: Duration,
}

fn named_places(places: &[Place], frames: impl Fn(&RawStack) -> Vec<Frame>) -> Vec<Named> {
    let mut out: Vec<Named> = Vec::new();
    for place in places {
        let frames = frames(&place.stack);
        let key: Vec<String> = frames
            .iter()
            .enumerate()
            .map(|(i, f)| f.key(i == 0))
            .collect();
        match out.iter_mut().find(|n| n.key == key) {
            Some(n) => {
                n.shots += place.shots;
                n.first = n.first.min(place.first);
                n.last = n.last.max(place.last);
            }
            None => out.push(Named {
                key,
                frames,
                shots: place.shots,
                first: place.first,
                last: place.last,
            }),
        }
    }
    out.sort_by(|a, b| b.shots.cmp(&a.shots).then(a.first.cmp(&b.first)));
    out
}

/// 段の並びの文（手前 = 止まっている関数が先頭）
fn frames_text(frames: &[Frame], max: usize) -> String {
    if frames.is_empty() {
        return "（段が無い）".into();
    }
    let mut s = frames
        .iter()
        .take(max)
        .map(Frame::text)
        .collect::<Vec<_>>()
        .join(" ← ");
    if frames.len() > max {
        s.push_str(&format!(" ← …（あと {} 段）", frames.len() - max));
    }
    s
}

/// perf.log の 1 行（診断ログなので日本語だけ）
fn line(
    outcome: &Outcome,
    frames: impl Fn(&RawStack) -> Vec<Frame>,
    build: impl Fn() -> Option<String>,
) -> String {
    let secs = |d: Duration| format!("{:.2}s", d.as_secs_f64());
    match outcome {
        Outcome::Refused(Refusal::Interval { since }) => format!(
            "{HEAD}は採らなかった: 前の採取から {}（間隔 {}s）。#2666",
            secs(*since),
            CAPTURE_INTERVAL.as_secs()
        ),
        Outcome::Refused(Refusal::DayLimit) => {
            format!("{HEAD}は採らなかった: 直近 24 時間の上限 {CAPTURES_PER_DAY} 回に達した。#2666")
        }
        Outcome::Failed(e) => format!("{HEAD}は採れなかった: {}。#2666", e.text()),
        Outcome::Taken { run, ended } => {
            let named = named_places(&run.places, frames);
            let first = run.places.iter().map(|p| p.first).min().unwrap_or_default();
            let mut s = format!(
                "{HEAD}: 期限の {} 後から {} 枚・{} か所・{}・主スレッドを止めたのは計 {}us（1 枚の最大 {}us）",
                secs(first),
                run.shots,
                named.len(),
                if *ended {
                    "塞がりが終わるまで"
                } else {
                    "塞がりはまだ続いている"
                },
                run.held_total.as_micros(),
                run.held_max.as_micros(),
            );
            if run.missed > 0 {
                s.push_str(&format!("・採れなかった {} 枚", run.missed));
            }
            if run.synthetic {
                s.push_str("・検証の合成");
            }
            for (i, n) in named.iter().take(PLACES_MAX).enumerate() {
                let max = if i == 0 {
                    FIRST_FRAMES_MAX
                } else {
                    REST_FRAMES_MAX
                };
                s.push_str(&format!(
                    "。[{}] {} 枚（{}〜{}）: {}",
                    i + 1,
                    n.shots,
                    secs(n.first),
                    secs(n.last),
                    frames_text(&n.frames, max)
                ));
            }
            // tako の段の距離はビルドごとに変わるので、どのビルドのものかを添える
            if named.iter().any(|n| n.frames.iter().any(|f| f.own)) {
                if let Some(id) = build() {
                    s.push_str(&format!("。tako-app のビルド {id}"));
                }
            }
            s.push_str("。#2666");
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    /// 進めた分だけ単調時計と壁時計が進む時刻
    struct Clock(Stamp);

    impl Clock {
        fn new() -> Self {
            Self(Stamp::at(Instant::now(), SystemTime::now()))
        }
        fn at(&self, ms: u64) -> Stamp {
            let d = Duration::from_millis(ms);
            Stamp::at(self.0.mono() + d, self.0.wall() + d)
        }
        fn timer(&self, seq: u64, deadline_ms: u64) -> StallTimer {
            StallTimer {
                seq,
                deadline: self.0.mono() + Duration::from_millis(deadline_ms),
            }
        }
    }

    fn shot(address: usize) -> Result<Shot, CaptureError> {
        Ok(Shot {
            stack: RawStack::of(&[address, 0x100, 0x200]),
            held: Duration::from_micros(address as u64),
        })
    }

    /// 番地をそのまま段にする（`0x1..` は system、`0x9..` は strip 済みの tako）
    fn names(stack: &RawStack) -> Vec<Frame> {
        let one = |a: usize| {
            if a >= 0x900 {
                Frame::new(None, "/Users/testuser/tako-app", a, true)
            } else {
                Frame::new(Some(&format!("f{a:x}")), "/usr/lib/libx.dylib", a, false)
            }
        };
        format!("{stack:?}")
            .trim_start_matches("RawStack([")
            .trim_end_matches("])")
            .split(", ")
            .map(|a| one(a.parse().unwrap()))
            .collect()
    }

    fn build() -> Option<String> {
        Some("1A2B3C4D".into())
    }

    fn never() -> Result<Shot, CaptureError> {
        panic!("写してはいけない")
    }

    /// 期限を過ぎた塞がりを 1 回通す（始まり・終わり）
    fn one_stall(w: &mut Watch, c: &Clock, seq: u64, deadline_ms: u64) -> Option<Outcome> {
        let t = c.timer(seq, deadline_ms);
        let first = w.step(c.at(deadline_ms + 550), t, |_| Some(true), || shot(1));
        if first.is_some() {
            return first;
        }
        let next = c.timer(seq + 1, deadline_ms + 2000);
        w.step(c.at(deadline_ms + 1000), next, |_| None, never)
    }

    #[test]
    fn 期限を半秒過ぎて再構成が重なったときだけ写し_塞がりが終わったら_1_行にする() {
        let c = Clock::new();
        let mut w = Watch::default();
        let t = c.timer(1, 1000);
        // 期限の前・0.5 秒未満は、再構成の有無を見にも行かない
        for ms in [0, 999, 1000, 1499] {
            let near = |_| -> Option<bool> { panic!("{ms}ms で再構成を見に行った") };
            assert_eq!(w.step(c.at(ms), t, near, never), None);
        }
        // 0.5 秒過ぎても再構成が重ならなければ写さない（begin が後から届けば採り始める）
        assert_eq!(w.step(c.at(1600), t, |_| None, never), None);
        let deadline = t.deadline;
        let near = move |d| {
            assert_eq!(d, deadline, "期限から先の重なりを見る");
            Some(false)
        };
        assert_eq!(w.step(c.at(1650), t, near, || shot(1)), None);
        assert_eq!(w.step(c.at(1700), t, |_| None, || shot(1)), None);
        assert_eq!(w.step(c.at(1750), t, |_| None, || shot(2)), None);
        // タイマーが掛け直された = 塞がりが終わった。写さずに 1 行
        let next = c.timer(2, 3000);
        let done = w.step(c.at(1800), next, |_| None, never).unwrap();
        let text = line(&done, names, build);
        assert_eq!(
            text,
            "塞がりの最中のスタック（画面構成の変更の近く）: 期限の 0.65s 後から 3 枚・2 か所・塞がりが終わるまで・\
             主スレッドを止めたのは計 4us（1 枚の最大 2us）。\
             [1] 2 枚（0.65s〜0.70s）: f1 (libx.dylib) ← f100 (libx.dylib) ← f200 (libx.dylib)。\
             [2] 1 枚（0.75s〜0.75s）: f2 (libx.dylib) ← f100 (libx.dylib) ← f200 (libx.dylib)。#2666"
        );
        // 次の周は普段どおり
        assert_eq!(w.step(c.at(1850), next, |_| None, never), None);
    }

    #[test]
    fn 塞がり_1_回につき_1_回で_終わらなければ上限で行を残す() {
        let c = Clock::new();
        let mut w = Watch::default();
        let t = c.timer(7, 1000);
        let mut done = None;
        let mut ms = 1500;
        while done.is_none() {
            assert!(ms < 20_000, "上限で終わらない");
            done = w.step(c.at(ms), t, |_| Some(true), || shot(1));
            ms += 50;
        }
        let text = line(&done.unwrap(), names, build);
        assert!(text.contains("・塞がりはまだ続いている・"), "{text}");
        assert!(text.contains("・検証の合成。[1] 200 枚"), "{text}");
        // 同じ塞がりが続いていても 2 回目は採らない
        for _ in 0..100 {
            ms += 50;
            assert_eq!(w.step(c.at(ms), t, |_| Some(true), never), None);
        }
    }

    #[test]
    fn 間隔と_1_日の上限を超えて採らない() {
        let c = Clock::new();
        let mut w = Watch::default();
        let mut taken = 0;
        let mut refused_interval = 0;
        let mut refused_day = 0;
        // 1.5 秒ごとに 200 回（5 分）塞がる
        for i in 0..200u64 {
            match one_stall(&mut w, &c, i * 2, i * 1500) {
                Some(Outcome::Taken { .. }) => taken += 1,
                Some(Outcome::Refused(Refusal::Interval { since })) => {
                    assert!(since < CAPTURE_INTERVAL);
                    refused_interval += 1;
                }
                Some(Outcome::Refused(Refusal::DayLimit)) => refused_day += 1,
                other => panic!("{i} 回目: {other:?}"),
            }
        }
        assert_eq!(taken, CAPTURES_PER_DAY);
        assert_eq!(refused_interval, CAPTURES_PER_DAY, "1 回おきに間隔で断る");
        assert_eq!(refused_day, 200 - 2 * CAPTURES_PER_DAY);
        // 24 時間たてばまた採る
        let day = CAPTURE_DAY.as_millis() as u64;
        let again = one_stall(&mut w, &c, 1000, day + 1000);
        assert!(matches!(again, Some(Outcome::Taken { .. })), "{again:?}");
    }

    #[test]
    fn 上限の窓はスリープの間も進む() {
        let c = Clock::new();
        let mut b = Budget::default();
        for i in 0..CAPTURES_PER_DAY as u64 {
            assert_eq!(b.take(c.at(i * 3000)), Ok(()));
        }
        assert_eq!(b.take(c.at(60_000)), Err(Refusal::DayLimit));
        // 単調時計は 1 分しか進んでいないが、壁時計では 25 時間たった
        let slept = Stamp::at(
            c.at(60_000).mono(),
            c.0.wall() + Duration::from_secs(25 * 3600),
        );
        assert_eq!(b.take(slept), Ok(()));
    }

    #[test]
    fn 採れなければ理由を_1_行だけ残し_途中で採れなくても続ける() {
        let c = Clock::new();
        let mut w = Watch::default();
        let t = c.timer(1, 0);
        let fail = || Err(CaptureError::Suspend(4));
        let out = w.step(c.at(600), t, |_| Some(false), fail).unwrap();
        assert_eq!(
            line(&out, names, build),
            "塞がりの最中のスタック（画面構成の変更の近く）は採れなかった: \
             主スレッドを止められない（kern_return 4）。#2666"
        );
        assert_eq!(w.step(c.at(650), t, |_| Some(false), never), None);

        // 1 枚採れた後の失敗は枚数だけ数える
        let t = c.timer(2, 5000);
        assert_eq!(w.step(c.at(5600), t, |_| Some(false), || shot(1)), None);
        assert_eq!(w.step(c.at(5650), t, |_| None, fail), None);
        let done = w.step(c.at(5700), c.timer(3, 9000), |_| None, never);
        let text = line(&done.unwrap(), names, build);
        assert!(text.contains("・採れなかった 1 枚。[1] 1 枚"), "{text}");
    }

    #[test]
    fn 採っている間に次の再構成が来ても行は_1_つ() {
        let c = Clock::new();
        let mut w = Watch::default();
        let t = c.timer(1, 0);
        let mut lines = 0;
        // 塞がりの途中で再構成が何度重なっても（near が真のまま）、同じ塞がりの続き
        for i in 0..40u64 {
            if w.step(c.at(500 + i * 50), t, |_| Some(true), || shot(1))
                .is_some()
            {
                lines += 1;
            }
        }
        assert_eq!(lines, 0);
        let done = w.step(c.at(2600), c.timer(2, 3600), |_| Some(true), never);
        assert!(matches!(done, Some(Outcome::Taken { ended: true, .. })));
    }

    #[test]
    fn 動いている関数は番地が違っても_1_か所に数え_段の数を切る() {
        let c = Clock::new();
        let mut w = Watch::default();
        let t = c.timer(1, 0);
        // 先頭の番地だけが 1 枚ごとに変わる（strip 済みの tako の関数が回っている）
        for i in 0..5usize {
            let deep: Vec<usize> = [0x900 + i].into_iter().chain(0x910..0x940).collect();
            let shot = Shot {
                stack: RawStack::of(&deep),
                held: Duration::ZERO,
            };
            let now = c.at(500 + i as u64 * 50);
            assert_eq!(w.step(now, t, |_| Some(false), || Ok(shot)), None);
        }
        let done = w.step(c.at(900), c.timer(2, 2000), |_| None, never);
        let text = line(&done.unwrap(), names, build);
        assert!(text.contains("5 枚・1 か所"), "{text}");
        assert!(
            text.contains(": tako-app+0x900 ← tako-app+0x910 ← "),
            "{text}"
        );
        assert!(
            text.contains(" ← …（あと 17 段）。tako-app のビルド 1A2B3C4D。#2666"),
            "{text}"
        );
        assert!(!text.contains('/'), "パスが混ざった: {text}");
        assert!(!text.contains('\n'), "1 行でない: {text}");
    }
}
