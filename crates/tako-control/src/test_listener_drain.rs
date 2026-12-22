//! 受け入れのスレッドが抜ける瞬間に、別のスレッドの syscall を待ち受けの fd へ重ねる注入（#3147。macOS のテスト専用。
//! `run_alone!` の子の中だけで使う）。
//!
//! XNU の close は、閉じる fd で別のスレッドが syscall の途中だと、複製の fd が共有するソケット本体を排出中
//! （`SS_DRAINING`）にして二度と戻さない。以後そのソケットで眠った accept は、最初の相手で ECONNABORTED を返して
//! 抜ける（相手は待ち行列に残る）。持ち手から張り直しても同じソケットなので、張り直しが効かなくなる。
//!
//! 負荷は作らない: fd を掴む窓は `local_endpoint::stretch`（`select` で待つだけ）、受け入れのスレッドを止めるのは
//! `test_fd_fill`（fd 表を 0 本空きにして EMFILE を返させる）。
//! 使い手: remote daemon（`remote::accept_tests`）と GUI 内蔵の MCP の HTTP（`mcp::http` のテスト）

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::platform::local_endpoint::stretch;
use crate::test_fd_fill as fill;

/// 状態を待つ上限（CI の遅さを見込む。満たせば待たない）
const BUDGET: Duration = Duration::from_secs(30);

/// 張り直しの間。排出中のソケットの上の受け入れのスレッドが最初の相手で抜けた後、次の張り直しまでの間に
/// 要求が答えられないこと（[`UNANSWERED`]）を見られるように、既定（50 ms）より長くする
pub const BACKOFF: Duration = Duration::from_millis(1500);

/// 答えないと見るまでの読みの期限（[`BACKOFF`] より短い = 次の張り直しに拾われる前に期限が来る）
pub const UNANSWERED: Duration = Duration::from_millis(800);

/// 答えを待つ読みの期限（届けば待たない）
pub const ANSWERED: Duration = Duration::from_secs(20);

/// 受け入れのスレッドが目を覚まさずに accept で眠るまでの間（眠る前に相手が来ると、排出中でも普通に受け入れる）
const IDLE: Duration = Duration::from_millis(300);

/// fd を掴む最長の時間（閉じられればその場で放す）
const HOLD: Duration = Duration::from_secs(3);

/// 試す受け口（remote daemon か MCP の HTTP）
pub struct Side<'a> {
    pub port: u16,
    /// 張り直しの記録（`http_accept_rearm`）を順に返す
    pub rearms: &'a dyn Fn() -> Vec<Value>,
    /// 新しい接続で 1 回要求し、読みの期限のうちに答えたか
    pub ask: &'a dyn Fn(Duration) -> bool,
}

/// 掴む者
pub enum Toucher {
    /// 受け口の見張りの周期（[`stretch`] が見張りの syscall を引き伸ばす）。`touches` = 見張りが fd に触れる形か
    Watch { touches: bool },
    /// 別のスレッドで走らせる走査（要求ごとの引き当て・受け入れた接続の列挙）
    Scan(Box<dyn FnOnce() + Send>),
}

fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + BUDGET;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `fds`（受け入れのスレッドが持つ待ち受けの fd）を `toucher` が掴んでいる間に、受け入れのスレッドを EMFILE で
/// 1 回止め、持ち手からの張り直しが済むまで待つ
pub fn rearm_while_touched(side: &Side<'_>, fds: &[i32], toucher: Toucher) {
    assert!(!fds.is_empty(), "待ち受けの fd が見つからない");
    let pre = fill::PreSocket::new();
    // 空きは 0 本。走査は fd を新しく開かない（`/dev/fd` を開けなければ soft の上限まで総当たりする）
    let mut filled = fill::fill();
    stretch::arm(fds, HOLD);
    let scan = match toucher {
        Toucher::Watch { touches: true } => {
            assert!(
                wait_until(|| !stretch::held().is_empty()),
                "見張りが待ち受けの fd に触れない（注入が効いていない）"
            );
            None
        }
        Toucher::Watch { touches: false } => {
            // 見張りの間（250 ms・受けのループの 1 回の待ちは最長 1 秒）を何回か過ごしても触れない
            std::thread::sleep(Duration::from_millis(2500));
            assert_eq!(
                stretch::held(),
                Vec::<i32>::new(),
                "見張りが待ち受けの fd へ syscall を当てた"
            );
            None
        }
        Toucher::Scan(scan) => {
            let scan = std::thread::spawn(scan);
            assert!(
                wait_until(|| !stretch::held().is_empty()),
                "走査が待ち受けの fd に触れない（注入が効いていない）"
            );
            Some(scan)
        }
    };
    // accept が EMFILE を返し、受け入れのスレッドが抜けて fd を閉じる
    let lost = pre.connect(side.port).expect("待ち行列へ繋がる");
    std::thread::sleep(IDLE);
    filled.restore();
    assert!(
        wait_until(|| !(side.rearms)().is_empty()),
        "accept の誤りで張り直さない"
    );
    if let Some(scan) = scan {
        scan.join().expect("走査");
    }
    drop(lost);
    let rearms = (side.rearms)();
    assert_eq!(rearms.len(), 1, "{rearms:?}");
    assert_eq!(rearms[0]["errno"], "EMFILE", "{rearms:?}");
    assert_eq!(rearms[0]["via"], "keeper", "{rearms:?}");
}

/// 張り直した待ち受けが、暇な後の新しい接続に**毎回**答え、もう張り直していないこと（修正後の形）
pub fn assert_answers(side: &Side<'_>) {
    for round in 1..=3 {
        std::thread::sleep(IDLE);
        assert!(
            (side.ask)(ANSWERED),
            "張り直した後の {round} 回目の要求に答えない: {:?}",
            (side.rearms)()
        );
    }
    let rearms = (side.rearms)();
    assert_eq!(
        rearms.len(),
        1,
        "張り直した受け入れのスレッドが暇な後の相手で抜けた（待ち受けのソケットが排出中になった。#3147）: {rearms:?}"
    );
}

/// 張り直した待ち受けが、暇な後の新しい接続で抜けて答えないこと（修正前の形 = A/B の旧アーム）
pub fn assert_drained(side: &Side<'_>) {
    // 受け入れのスレッドが眠る前に相手が来ると、その 1 本には答える。眠った後の 1 本で抜けるまで試す
    let unanswered = (0..10).any(|_| {
        std::thread::sleep(IDLE);
        !(side.ask)(UNANSWERED)
    });
    assert!(
        unanswered,
        "修正前の形なのに、張り直した待ち受けが答え続ける（注入が効いていない）"
    );
    assert!(
        wait_until(|| (side.rearms)().iter().any(|r| r["errno"] == "ECONNABORTED")),
        "答えなかったのに ECONNABORTED で抜けていない: {:?}",
        (side.rearms)()
    );
}
