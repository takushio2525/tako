//! 蓋閉じ中のディスプレイ消灯（`pmset displaysleepnow`。#311）を**いま打ってよいか**の判定（#3142）。
//!
//! `disablesleep=1` は蓋閉じの消灯も止めるので、蓋を閉じて持ち歩く・置いておく使い方では tako が画面を
//! 消す（#311）。ところが #3142 より前は「蓋閉じ + 倒れている」だけで打っていたので、**蓋を閉じて外部
//! ディスプレイで使っている**人の画面が、操作の最中に消えてロックされた。ここでは物理の外部ディスプレイの
//! 有無を足して決める。
//!
//! | 蓋閉じ + 倒れている間の読み | すること |
//! |---|---|
//! | 物理の外部ディスプレイがある | 打たない。「済み」の記録も戻す（外れたらそこで打つ） |
//! | 無い（仮想ディスプレイだけを含む） | [`ABSENT_READS`] 回続けて無ければ、1 回だけ打つ |
//! | 調べられない | 打たない（次の周期で読み直す） |
//!
//! **調べられないときに打たない側へ倒す理由**: 間違えて打つと、作業中の画面が消えてロックされる（戻すには
//! パスワードが要る）。間違えて打たないと、蓋の中の画面が利用者の `displaysleep` の時間まで点いたままに
//! なるだけで、アイドルの消灯は `disablesleep=1` でも効く（#311 の実測）。
//!
//! 判定は OS に触らない純粋な状態機械で、材料（ディスプレイの列挙 = `power::iokit::external_displays`）と
//! 消灯の実行（`power::iokit::force_display_sleep`）は呼び手の `super::sync_display_sleep` が渡す。
//! 使うのは macOS だけだが、判定は OS で `cfg` しない: `any(target_os = "macos", test)` で囲むと番犬の走査
//! （`tests/common/production_range.rs`）がテスト領域と読み、本番の判定が見えなくなる（#1445）

/// A/B: `1` で #3142 より前の判定（外部ディスプレイを見ず、最初の周期で打つ）。**検証プロセスだけが読む**。
/// 検証プロセスは本物の `pmset` を起こさない（`power::iokit::display_sleep_program`）ので、
/// 旧い判定でも画面は消えず、偽の `pmset` に記録が残るだけ
pub const LEGACY_ENV: &str = "TAKO_3142_LEGACY";

/// 「物理の外部ディスプレイが無い」と続けて何回読めたら打つか。
///
/// 外部ディスプレイは入力の切り替え・解像度の変更・復帰の途中で一瞬だけ一覧から外れることがある。
/// 1 回の読みで打つと、その一瞬で使用中の画面が消える。周期は 2 秒なので、消灯は蓋を閉じてから数秒後
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) const ABSENT_READS: u8 = 2;

/// A/B（[`LEGACY_ENV`]）が立っているか。検証プロセスの外では常に `false`
#[cfg(target_os = "macos")]
pub(super) fn legacy() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| {
        tako_core::paths::is_verification_process()
            && std::env::var(LEGACY_ENV).as_deref() == Ok("1")
    })
}

/// 蓋閉じ + 倒れているのに消灯を打っていない理由（`tako sleep-guard status` / MCP `tako_sleep_guard` の
/// `display_sleep_skip`）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplaySleepSkip {
    /// 物理の外部ディスプレイがつながっている（蓋を閉じて使っている）
    ExternalDisplay,
    /// 物理の外部ディスプレイの有無を調べられない
    DisplaysUnknown,
    /// 検証プロセス（テスト・隔離起動・セルフテスト）は本物の画面を消さない
    Verification,
}

impl DisplaySleepSkip {
    /// JSON の値（`display_sleep_skip`）
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExternalDisplay => "external-display",
            Self::DisplaysUnknown => "displays-unknown",
            Self::Verification => "verification",
        }
    }

    /// [`Self::as_str`] の逆
    pub fn from_str_opt(s: &str) -> Option<Self> {
        [
            Self::ExternalDisplay,
            Self::DisplaysUnknown,
            Self::Verification,
        ]
        .into_iter()
        .find(|skip| skip.as_str() == s)
    }
}

/// OS の一覧に居るディスプレイ 1 枚の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnlineDisplay {
    /// 内蔵
    Builtin,
    /// 物理の外部ディスプレイ
    Physical,
    /// ソフトウェアが作った仮想ディスプレイ（検証用の `tako-vd` など）
    Virtual,
    /// 内蔵ではないが、物理か仮想かを読めない
    Unreadable,
}

/// 物理の外部ディスプレイがつながっているか
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalDisplays {
    Present,
    Absent,
    Unknown,
}

impl ExternalDisplays {
    /// 一覧から決める。物理が 1 枚でも居れば残りは見ない（列挙は 1 枚ごとに OS へ聞く）。
    /// 物理が居ないと言えるのは、内蔵以外が**すべて**仮想と読めたときだけ
    pub fn of(displays: impl IntoIterator<Item = OnlineDisplay>) -> Self {
        let mut unreadable = false;
        for display in displays {
            match display {
                OnlineDisplay::Physical => return Self::Present,
                OnlineDisplay::Unreadable => unreadable = true,
                OnlineDisplay::Builtin | OnlineDisplay::Virtual => {}
            }
        }
        if unreadable {
            Self::Unknown
        } else {
            Self::Absent
        }
    }
}

/// 消灯の状態（プロセスに 1 つ。[`Self::tick`] を 2 秒の周期で回す）
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DisplaySleepGate {
    /// 今回の「蓋閉じ + 外部なし」で消灯を済ませたか（検証プロセスで起こさなかったときも済み）
    settled: bool,
    /// 消灯を打ったか（`display_sleep_forced`）
    forced: bool,
    /// 続けて「外部なし」と読めた回数
    absent_reads: u8,
    /// 打っていない理由
    skip: Option<DisplaySleepSkip>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl DisplaySleepGate {
    pub(super) const fn new() -> Self {
        Self {
            settled: false,
            forced: false,
            absent_reads: 0,
            skip: None,
        }
    }

    pub(super) fn forced(&self) -> bool {
        self.forced
    }

    pub(super) fn skip(&self) -> Option<DisplaySleepSkip> {
        self.skip
    }

    /// 1 周期。**この周期で**消灯を打ったら `true`。
    ///
    /// `externals` は蓋閉じ + 倒れている間だけ呼ぶ（普段の周期でディスプレイを列挙しない）。
    /// `fire` は消灯を打って `true`、検証プロセスで起こさなかったら `false` を返す
    pub(super) fn tick(
        &mut self,
        lid_closed: bool,
        lid_sleep_disabled: bool,
        legacy: bool,
        externals: impl FnOnce() -> ExternalDisplays,
        fire: impl FnOnce() -> bool,
    ) -> bool {
        if !lid_closed || !lid_sleep_disabled {
            *self = Self::new();
            return false;
        }
        if !legacy {
            match externals() {
                ExternalDisplays::Present => {
                    *self = Self::new();
                    self.skip = Some(DisplaySleepSkip::ExternalDisplay);
                    return false;
                }
                // 済みの記録は残す（読めなかっただけで、外部がつながったわけではない）
                ExternalDisplays::Unknown => {
                    self.absent_reads = 0;
                    if !self.settled {
                        self.skip = Some(DisplaySleepSkip::DisplaysUnknown);
                    }
                    return false;
                }
                ExternalDisplays::Absent => {}
            }
        }
        if self.settled {
            return false;
        }
        self.skip = None;
        self.absent_reads += 1;
        if !legacy && self.absent_reads < ABSENT_READS {
            return false;
        }
        self.settled = true;
        self.forced = fire();
        if !self.forced {
            self.skip = Some(DisplaySleepSkip::Verification);
        }
        self.forced
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ExternalDisplays::{Absent, Present, Unknown};

    /// 1 周期ぶんの材料: 蓋が閉じているか・倒れているか・外部ディスプレイ
    type Tick = (bool, bool, ExternalDisplays);

    const CLOSED_ALONE: Tick = (true, true, Absent);
    const CLOSED_DOCKED: Tick = (true, true, Present);
    const CLOSED_UNKNOWN: Tick = (true, true, Unknown);
    const OPEN: Tick = (false, true, Absent);

    /// 周期を順に回し、消灯を打った周期の番号（0 始まり）を返す
    fn fired(gate: &mut DisplaySleepGate, legacy: bool, ticks: &[Tick]) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, (closed, disabled, externals)) in ticks.iter().enumerate() {
            let mut called = false;
            let now = gate.tick(
                *closed,
                *disabled,
                legacy,
                || *externals,
                || {
                    called = true;
                    true
                },
            );
            assert_eq!(now, called, "{i} 周目: 打ったことと戻り値がずれた");
            if now {
                out.push(i);
            }
        }
        out
    }

    fn run(ticks: &[Tick]) -> Vec<usize> {
        fired(&mut DisplaySleepGate::new(), false, ticks)
    }

    /// 受け入れ条件 1
    #[test]
    fn 物理の外部ディスプレイがある間は打たない() {
        let mut gate = DisplaySleepGate::new();
        assert_eq!(
            fired(&mut gate, false, &[CLOSED_DOCKED; 10]),
            Vec::<usize>::new()
        );
        assert!(!gate.forced());
        assert_eq!(gate.skip(), Some(DisplaySleepSkip::ExternalDisplay));
    }

    /// 受け入れ条件 2 の前半（#311 を退行させない）
    #[test]
    fn 外部が無ければ1回だけ打つ() {
        let mut gate = DisplaySleepGate::new();
        assert_eq!(fired(&mut gate, false, &[CLOSED_ALONE; 10]), vec![1]);
        assert!(gate.forced());
        assert_eq!(gate.skip(), None);
    }

    /// 受け入れ条件 2 の後半 + 外部の抜き差し: 外れるたびに 1 回ずつ
    #[test]
    fn 蓋閉じのまま外部が外れたらそこで打つ() {
        let mut ticks = vec![CLOSED_DOCKED; 3];
        ticks.extend([CLOSED_ALONE; 4]); // 3..7 → 4 で打つ
        ticks.extend([CLOSED_DOCKED; 2]); // 7..9 → つなぎ直した
        ticks.extend([CLOSED_ALONE; 3]); // 9..12 → 10 で打つ
        assert_eq!(run(&ticks), vec![4, 10]);
    }

    #[test]
    fn 一瞬だけ外部が外れても打たない() {
        let glitch = [
            CLOSED_DOCKED,
            CLOSED_ALONE,
            CLOSED_DOCKED,
            CLOSED_ALONE,
            CLOSED_DOCKED,
        ];
        assert_eq!(run(&glitch), Vec::<usize>::new());
    }

    #[test]
    fn 調べられない間は打たず読めたら打つ() {
        let mut gate = DisplaySleepGate::new();
        assert_eq!(
            fired(&mut gate, false, &[CLOSED_UNKNOWN; 5]),
            Vec::<usize>::new()
        );
        assert_eq!(gate.skip(), Some(DisplaySleepSkip::DisplaysUnknown));
        // 読めなかった周期は「無い」の回数に入れない
        assert_eq!(
            fired(
                &mut gate,
                false,
                &[CLOSED_ALONE, CLOSED_UNKNOWN, CLOSED_ALONE, CLOSED_ALONE]
            ),
            vec![3]
        );
        // 打った後に読めなくなっても、打ち直さず「消灯済み」のまま
        assert_eq!(
            fired(
                &mut gate,
                false,
                &[CLOSED_UNKNOWN, CLOSED_ALONE, CLOSED_ALONE]
            ),
            Vec::<usize>::new()
        );
        assert!(gate.forced());
        assert_eq!(gate.skip(), None);
    }

    #[test]
    fn 蓋を開けて閉じ直したらもう一度打つ() {
        let mut gate = DisplaySleepGate::new();
        assert_eq!(fired(&mut gate, false, &[OPEN; 2]), Vec::<usize>::new());
        assert_eq!(fired(&mut gate, false, &[CLOSED_ALONE; 3]), vec![1]);
        assert_eq!(fired(&mut gate, false, &[OPEN]), Vec::<usize>::new());
        assert_eq!(gate, DisplaySleepGate::new(), "蓋を開けたら最初の状態");
        assert_eq!(fired(&mut gate, false, &[CLOSED_ALONE; 3]), vec![1]);
    }

    #[test]
    fn 倒れていなければ打たずディスプレイも調べない() {
        let mut gate = DisplaySleepGate::new();
        for (closed, disabled) in [(true, false), (false, true), (false, false)] {
            let fired = gate.tick(
                closed,
                disabled,
                false,
                || panic!("要らない周期でディスプレイを列挙した"),
                || panic!("要らない周期で消灯を打った"),
            );
            assert!(!fired);
            assert_eq!(gate, DisplaySleepGate::new());
        }
    }

    #[test]
    fn 検証プロセスで起こさなければ消灯済みと言わない() {
        let mut gate = DisplaySleepGate::new();
        for _ in 0..4 {
            assert!(!gate.tick(true, true, false, || Absent, || false));
        }
        assert!(!gate.forced());
        assert_eq!(gate.skip(), Some(DisplaySleepSkip::Verification));
    }

    /// A/B: #3142 より前の判定は、外部ディスプレイを使っていても最初の周期で打つ（症状の再現）
    #[test]
    fn 旧い判定は外部ディスプレイがあっても打つ() {
        assert_eq!(
            fired(&mut DisplaySleepGate::new(), true, &[CLOSED_DOCKED; 5]),
            vec![0]
        );
    }

    #[test]
    fn 仮想ディスプレイは物理の外部に数えない() {
        use OnlineDisplay::{Builtin, Physical, Unreadable, Virtual};
        for (displays, want) in [
            (vec![], Absent),
            (vec![Builtin], Absent),
            (vec![Virtual], Absent),
            (vec![Builtin, Virtual, Virtual], Absent),
            (vec![Physical], Present),
            (vec![Virtual, Physical], Present),
            // #3142 の実機の構成（蓋閉じ・外部 2 枚 + tako-vd）
            (vec![Physical, Physical, Virtual], Present),
            (vec![Unreadable, Virtual], Unknown),
            (vec![Unreadable, Physical], Present),
        ] {
            assert_eq!(ExternalDisplays::of(displays.clone()), want, "{displays:?}");
        }
    }

    #[test]
    fn 物理が見つかったら残りは調べない() {
        let displays = [OnlineDisplay::Virtual, OnlineDisplay::Physical]
            .into_iter()
            .chain(std::iter::from_fn(|| panic!("物理の後まで調べた")));
        assert_eq!(ExternalDisplays::of(displays), Present);
    }

    #[test]
    fn 見送りの理由は往復できる() {
        for skip in [
            DisplaySleepSkip::ExternalDisplay,
            DisplaySleepSkip::DisplaysUnknown,
            DisplaySleepSkip::Verification,
        ] {
            assert_eq!(DisplaySleepSkip::from_str_opt(skip.as_str()), Some(skip));
        }
        assert_eq!(DisplaySleepSkip::from_str_opt("bogus"), None);
    }
}
