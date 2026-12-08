//! 単調時計（`Instant`）の巻き戻し（Issue #1627）
//!
//! ## なぜ要るか
//!
//! `Instant::now() - Duration` は**マシンの稼働時間がその `Duration` 未満のあいだ panic する**
//! （`overflow when subtracting duration from instant`）。`Instant` の起点はブートなので
//! （Windows は QueryPerformanceCounter・macOS は `CLOCK_UPTIME_RAW`）、引いた結果が
//! 起点より前になると表現できない。**OS 依存ではない**。
//!
//! 実際に踏んだ形（#1627）: `PaneMapping::new()` が「最初は必ず期限切れ」を
//! `Instant::now() - Duration::from_secs(999)` で表していたので、**ブートから 16 分 39 秒**
//! 以内に `tako remote serve` が立つと panic した。再起動直後の自動復帰（#1485）は
//! 普通に起きる並びで、CI の Windows でも uptime が閾値を跨ぐかどうかだけで結果が反転した
//! （実測: 746 秒 = panic / 1012 秒 = ok）。
//!
//! ## 書き方の選び分け
//!
//! - **「まだ一度も起きていない」** を表したいなら `Option<Instant>` の `None` を使う。
//!   期限切れの判定は `opt.is_none_or(|t| t.elapsed() > TTL)`。**時刻を捏造しない**のが正
//! - **「N 前に起きたことにする」**（自己検査でデバウンス窓を空ける等）なら [`rewound`]。
//!   巻き戻せないときは飽和して「今」を返すので panic しない
//!
//! ## 人の時間の窓はスリープをまたいで測る（Issue #3106）
//!
//! `Instant` は macOS（`CLOCK_UPTIME_RAW`）と Linux（`CLOCK_MONOTONIC`）で**スリープ中に進まない**。
//! 「最後の操作から 15 分空いたら新しい操作セッション」のように**人が離れていた時間**で決める窓を
//! `Instant` で測ると、前夜に操作 → 蓋を閉じる → 朝に操作、の並びで起きていた時間しか数えず、
//! 8 時間空いても「続きの操作」と判定される（#3106: スマホの「操作を開始しました」通知と
//! audit.log の `session_start` が出なかった）。
//!
//! そういう窓は [`Stamp`]（単調時計 + 壁時計の組）で時刻を持ち、[`Stamp::gap_since`] で測る。
//! 経過は `max(単調時計の差, 壁時計の差)`:
//!
//! - 壁時計（`SystemTime`）はスリープ中も進むので、寝ていた時間を数えられる
//! - 壁時計は後退しうる（NTP の巻き戻し・手で戻す）。差が負なら 0 とみなすので、
//!   経過は**単調時計の差を下回らない**（= 修正前より短く切れることは無い）
//! - 壁時計を手で進めたときは窓が早めに閉じる（通知が 1 回多く出る・確認が 1 回多く出る）。
//!   人に気づかせるための窓なので、こちらを安全側とする
//!
//! スリープを含む単調時計（macOS の `CLOCK_MONOTONIC`・Linux の `CLOCK_BOOTTIME`）を platform 境界に
//! 置く案もあるが、OS ごとの FFI と境界が 1 本増えるうえ、Windows の `Instant`（QPC）がスリープ中に
//! 進むかは実機で確かめられていない。壁時計との max なら全 OS で同じコードで足りる。
//!
//! 機械の都合で決まる窓（キャッシュの寿命・ポーリングの間隔・応答の期限）は `Instant` のままでよい。
//! A/B は `TAKO_3106_LEGACY=1`（[`issue3106_legacy`]。検証プロセスの外では効かない）

use std::time::{Duration, Instant, SystemTime};

/// #3106 の A/B の env（`1` = 修正前の形 = 単調時計の差だけで測る）
pub const ISSUE3106_LEGACY_ENV: &str = "TAKO_3106_LEGACY";

/// #3106 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3106_legacy() -> bool {
    crate::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3106_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// 「いつ起きたか」を単調時計と壁時計の 2 つで持つ（#3106）。
///
/// 人が離れていた時間で決める窓（操作セッションの区切り・通知の抑止・確認の免除）の時刻に使う。
/// 経過は [`Stamp::gap_since`] = `max(単調時計の差, 壁時計の差)`（モジュールの解説）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    mono: Instant,
    wall: SystemTime,
}

impl Stamp {
    /// いまの時刻
    pub fn now() -> Self {
        Self {
            mono: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    /// 2 つの時計の値を明示して組む（スリープ・時刻の巻き戻しの注入用。テストが使う）
    pub fn at(mono: Instant, wall: SystemTime) -> Self {
        Self { mono, wall }
    }

    /// 単調時計の値
    pub fn mono(&self) -> Instant {
        self.mono
    }

    /// 壁時計の値
    pub fn wall(&self) -> SystemTime {
        self.wall
    }

    /// `earlier` から `self` までの経過（A/B の門 [`issue3106_legacy`] を読む本番の口）
    pub fn gap_since(&self, earlier: &Stamp) -> Duration {
        gap(earlier, self, issue3106_legacy())
    }
}

/// `earlier` から `later` までの経過 = `max(単調時計の差, 壁時計の差)`。
///
/// - 単調時計の差は飽和する（`later` が前なら 0）
/// - 壁時計の差が負（時計の後退）なら 0 とみなす = 単調時計の差を下回らない
/// - `legacy` = 修正前の形（単調時計の差だけ。スリープ中の時間が抜ける）
pub fn gap(earlier: &Stamp, later: &Stamp, legacy: bool) -> Duration {
    let mono = later.mono.saturating_duration_since(earlier.mono);
    if legacy {
        return mono;
    }
    let wall = later
        .wall
        .duration_since(earlier.wall)
        .unwrap_or(Duration::ZERO);
    mono.max(wall)
}

/// いまから `d` だけ巻き戻した [`Instant`]。**巻き戻せないときは「今」**を返す。
///
/// 稼働時間が `d` 未満のマシンでは `Instant::now() - d` が panic する（モジュールの解説）。
/// ここは飽和させるので、呼び出し側は「少なくとも `d` 前」ではなく
/// 「**`d` 前か、起点まで遡れるところまで**」を受け取ると考えること。
///
/// 「まだ一度も起きていない」の表現には使わない（`Option<Instant>` の `None` を使う）。
/// 飽和した値は `elapsed()` が 0 に近いので、**期限切れの初期値としては逆の意味になる**
pub fn rewound(d: Duration) -> Instant {
    let now = Instant::now();
    now.checked_sub(d).unwrap_or(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 巻き戻した分だけ経過して見える() {
        let d = Duration::from_millis(50);
        let t = rewound(d);
        // 起点まで遡れない環境（ブート直後）では飽和するので「少なくとも」では測れない。
        // **未来にならないこと**と、遡れたときは巻き戻し分が経過していることを見る
        assert!(t <= Instant::now(), "未来の時刻を返している");
        if Instant::now().checked_sub(d).is_some() {
            assert!(
                t.elapsed() >= d,
                "巻き戻せる環境なのに経過が足りない: {:?}",
                t.elapsed()
            );
        }
    }

    /// **稼働時間を超える巻き戻しでも panic しない**（#1627 の本体）。
    /// `Instant::now() - d` に戻すとこのテストが落ちる
    #[test]
    fn 稼働時間を超えて巻き戻しても飽和する() {
        for secs in [999, 86_400, 3_600_000] {
            let d = Duration::from_secs(secs);
            let t = rewound(d);
            assert!(t <= Instant::now(), "{secs} 秒の巻き戻しが未来を返した");
        }
        // 極端な値でも panic しない（飽和して「今」になる）。
        // 飽和は**実時間の絶対予算では測らない**（負荷で反転する。#1220 / #962）:
        // 呼び出しの前後で挟めば「今を返した」ことが負荷に依らず言える
        let before = Instant::now();
        let t = rewound(Duration::MAX);
        let after = Instant::now();
        assert!(t >= before && t <= after, "飽和して「今」を返していない");
    }

    #[test]
    fn ゼロの巻き戻しは今のまま() {
        let before = Instant::now();
        let t = rewound(Duration::ZERO);
        let after = Instant::now();
        assert!(t >= before && t <= after);
    }

    // --- #3106: スリープをまたぐ窓 ---
    // 時刻はすべて注入（本物のスリープ・OS の時刻の変更はしない）。起点から**足す**だけで組む
    // （`Instant` から引くと稼働時間の短いマシンで panic する = #1627）

    const MINUTE: Duration = Duration::from_secs(60);
    const EIGHT_HOURS: Duration = Duration::from_secs(8 * 60 * 60);

    /// 起点と、そこから単調時計を `mono`・壁時計を `wall` だけ進めた時刻
    fn advanced(mono: Duration, wall: Duration) -> (Stamp, Stamp) {
        let base = Stamp::now();
        let later = Stamp::at(base.mono() + mono, base.wall() + wall);
        (base, later)
    }

    #[test]
    fn issue3106_スリープをまたぐと壁時計の差で測る() {
        // 起きていた時間は 1 分・寝ていた時間を含めると 8 時間
        let (earlier, later) = advanced(MINUTE, EIGHT_HOURS);
        assert_eq!(gap(&earlier, &later, false), EIGHT_HOURS, "修正後");
        assert_eq!(
            gap(&earlier, &later, true),
            MINUTE,
            "修正前は起きていた時間だけ"
        );
    }

    #[test]
    fn issue3106_壁時計が後退しても単調時計の差を下回らない() {
        // NTP の巻き戻し: 単調時計は 10 分進んだのに壁時計は 1 時間戻った
        let base = Stamp::now();
        let ten_minutes = 10 * MINUTE;
        let later = Stamp::at(
            base.mono() + ten_minutes,
            base.wall()
                .checked_sub(Duration::from_secs(60 * 60))
                .expect("壁時計は 1 時間戻せる"),
        );
        assert_eq!(gap(&base, &later, false), ten_minutes);
        assert_eq!(gap(&base, &later, true), ten_minutes);
    }

    #[test]
    fn issue3106_単調時計の方が長ければ単調時計の差() {
        // 壁時計が止まって見える（同じ値）= 単調時計の差がそのまま
        let (earlier, later) = advanced(15 * MINUTE, Duration::ZERO);
        assert_eq!(gap(&earlier, &later, false), 15 * MINUTE);
    }

    #[test]
    fn issue3106_順序が逆でも飽和して0() {
        let (earlier, later) = advanced(MINUTE, MINUTE);
        assert_eq!(gap(&later, &earlier, false), Duration::ZERO);
        assert_eq!(gap(&later, &earlier, true), Duration::ZERO);
    }

    #[test]
    fn issue3106_本番の口は門が閉じていれば修正後の形() {
        // テストバイナリは検証プロセスだが、env を立てていなければ門は閉じている
        // （env を書き換えるテストはここに置かない = #2520）
        if std::env::var_os(ISSUE3106_LEGACY_ENV).is_none() {
            assert!(!issue3106_legacy());
            let (earlier, later) = advanced(MINUTE, EIGHT_HOURS);
            assert_eq!(later.gap_since(&earlier), EIGHT_HOURS);
        }
    }
}
