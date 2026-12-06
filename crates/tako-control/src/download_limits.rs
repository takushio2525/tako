//! 大きな取得物（配布物の zip・Windows のインストーラー・言語サーバ）のダウンロードの上限（#3023 / #3033）
//!
//! ## ureq の段の上限を使わない理由
//!
//! ureq 3.3.0 の上限はどれも「段の期限」になっている。`CallTimings::next_timeout` は、いま待っている段の期限
//! （その待ちの時刻 + 上限）と、それより前の段の期限（その段を終えた時刻 + 上限）を比べ、早いほうを使う。
//! そのため応答の頭の上限（`timeout_recv_response`）を付けると、本文の受け取りも**頭を受け取った時刻から
//! その秒数で**切られる（#3033: 30 秒を超える取得は、届き続けていても途中で切られうる）。本文の上限
//! （`timeout_recv_body`）は全体ではなく 1 回の待ちの上限として、`timeout_global` は全体の時間として働く。
//! どれを使っても「届いている限り待ち、止まったら切る」を表せない
//!
//! ## この形
//!
//! - 接続（名前の解決・TCP の接続）は ureq の `timeout_resolve` / `timeout_connect` で縛る
//! - 接続の後の受け取り（応答の頭・本文・TLS の握手の読み）は、TCP の上に被せた [`IdleCap`] が
//!   1 回の待ちを無通信の上限まで縮める。届き続けている限り、全体の時間では切らない
//! - 段の上限（`timeout_recv_response` / `timeout_recv_body` / `timeout_global`）は付けない。付ける形が
//!   戻ったら、番犬 `issue3033_download_body_timeout_watchdog` が file:line で名指す
//!
//! A/B（`TAKO_3033_LEGACY=1`）は修正前の段の上限へ戻す（[`Plan::Legacy`]）。門は [`issue3033_legacy`] の
//! 1 か所で、検証プロセス（`tako_core::paths::is_verification_process`）の内側でだけ効く

use std::time::Duration;

use ureq::config::ConfigBuilder;
use ureq::typestate::AgentScope;
use ureq::unversioned::transport::{
    time::Duration as TransportDuration, Buffers, ConnectProxyConnector, ConnectionDetails,
    Connector, NextTimeout, RustlsConnector, TcpConnector, Transport,
};

/// 無通信の上限（#3023）。接続の後、受け取りの 1 回の待ちで 1 バイトも届かない時間がこれを超えたら打ち切る
/// （応答の頭と本文のどちらも）。60 秒は TCP の再送の間隔が 1 → 2 → 4 → … 32 秒と延びて 6 回目までに積む
/// 約 63 秒に合わせた（それより長く何も届かない接続は、相手か経路が落ちている）。Wi-Fi の切り替えや数秒の
/// 詰まりは十分に待つ
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// #3033 の A/B: 修正前の段の上限（応答の頭・本文）へ戻す。検証プロセスの内側でだけ読む
pub const LEGACY_ENV: &str = "TAKO_3033_LEGACY";

/// 検証専用: インストーラーと言語サーバの取得の上限を秒で上書きする（検証プロセスの内側でだけ読む =
/// 本番の GUI・CLI では効かない）。新しい形は接続と無通信の上限、A/B の腕は接続・応答の頭・本文の上限を
/// すべてこの秒数にする（同じ秒数で前後を並べて比べるため）
pub const TIMEOUT_OVERRIDE_ENV: &str = "TAKO_3033_DOWNLOAD_TIMEOUT_SECS";

/// #3033 の A/B が立っているか（**門はここ 1 か所**。インストーラー（tako-app）と言語サーバの取得
/// （tako-control）の両方がここを見る）。検証プロセスでなければ常に偽。値は覚えない（テストが
/// `run_alone!` の子で切り替えられるよう、呼ぶたびに読む）
pub fn issue3033_legacy() -> bool {
    matches!(
        verification_env(LEGACY_ENV).as_deref().map(str::trim),
        Some("1" | "true" | "on")
    )
}

/// 検証プロセスの内側でだけ env を読む（本番では `None`）
fn verification_env(name: &str) -> Option<String> {
    verification_env_in(tako_core::paths::is_verification_process(), name)
}

/// [`verification_env`] の本体（門の答えを受ける。本番 = 偽で読まないことをテストが直に確かめる）
fn verification_env_in(verification: bool, name: &str) -> Option<String> {
    if !verification {
        return None;
    }
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// 接続と無通信の上限（#3023 / #3033）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadLimits {
    /// 名前の解決・TCP の接続のそれぞれの上限
    pub connect: Duration,
    /// 無通信の上限（[`IDLE_TIMEOUT`]）
    pub idle: Duration,
}

impl DownloadLimits {
    /// `base`（user agent や `http_status_as_error` を足した組み立て）に接続の上限を足し、受け取りを
    /// [`IdleCap`] で縛った agent を組む。段の上限（応答の頭・本文・全体）は付けない
    pub fn agent(self, base: ConfigBuilder<AgentScope>) -> ureq::Agent {
        let config = base
            .timeout_resolve(Some(self.connect))
            .timeout_connect(Some(self.connect))
            .build();
        IdleCap { idle: self.idle }.agent(config)
    }

    /// ureq の打ち切りの理由を、利用者へ言う理由へ寄せる。無通信（[`IdleCap`] が縮めた待ち = `RecvBody`）と、
    /// それ以外（名前の解決・接続の期限）を分ける
    pub fn stop(self, timeout: ureq::Timeout) -> Stop {
        match timeout {
            ureq::Timeout::RecvBody => Stop::Stalled {
                waited_secs: self.idle.as_secs(),
            },
            _ => Stop::ConnectTimedOut {
                waited_secs: self.connect.as_secs(),
            },
        }
    }
}

/// 打ち切りの理由（#3033）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// 配布元へ接続できなかった（名前の解決・TCP の接続が上限を超えた）
    ConnectTimedOut { waited_secs: u64 },
    /// 接続の後、受け取りが無通信の上限を超えて途絶えた（応答の頭が来ない・本文が止まった）
    Stalled { waited_secs: u64 },
}

/// 修正前の段の上限（#3033 の A/B の腕だけが使う）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegacyLimits {
    pub connect: Duration,
    /// 応答の頭の上限（本文の受け取りも、頭を受け取った時刻からこの秒数で切られる）
    pub response: Duration,
    /// 本文の 1 回の待ちの上限
    pub body: Duration,
}

/// 取得の上限の組（#3033）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// 接続の上限 + 無通信の上限（届いている限り切らない）
    Idle(DownloadLimits),
    /// 修正前（`TAKO_3033_LEGACY=1`）: ureq の段の上限
    Legacy(LegacyLimits),
}

impl Plan {
    /// 呼び手の上限から組む。`connect` = 接続の上限、`legacy` = 修正前の段の上限（A/B の腕だけが使う）。
    /// 検証プロセスだけ [`TIMEOUT_OVERRIDE_ENV`] で秒数を縮められる
    pub fn for_download(connect: Duration, legacy: LegacyLimits) -> Self {
        plan_in(
            issue3033_legacy(),
            verification_env(TIMEOUT_OVERRIDE_ENV).as_deref(),
            connect,
            legacy,
        )
    }

    /// この組の agent（`base` = user agent などを足した組み立て）
    pub fn agent(&self, base: ConfigBuilder<AgentScope>) -> ureq::Agent {
        match *self {
            Self::Idle(limits) => limits.agent(base),
            Self::Legacy(limits) => legacy_agent(base, limits),
        }
    }

    /// 打ち切りの理由。A/B の腕は修正前と同じく理由を分けない（`None` = 呼び手は修正前の文言で返す）
    pub fn stop(&self, timeout: ureq::Timeout) -> Option<Stop> {
        match *self {
            Self::Idle(limits) => Some(limits.stop(timeout)),
            Self::Legacy(_) => None,
        }
    }

    /// ureq の失敗（`call` の失敗）が上限での打ち切りなら、その理由
    pub fn stop_of(&self, error: &ureq::Error) -> Option<Stop> {
        match error {
            ureq::Error::Timeout(timeout) => self.stop(*timeout),
            _ => None,
        }
    }

    /// 本文の読みの失敗（ureq の Error を io::Error に包んで返る）が上限での打ち切りなら、その理由
    pub fn stop_of_io(&self, error: &std::io::Error) -> Option<Stop> {
        timeout_of_io(error).and_then(|timeout| self.stop(timeout))
    }
}

/// [`Plan::for_download`] の本体（A/B の門の答えと上書きの値を受ける純関数）
fn plan_in(legacy: bool, raw_override: Option<&str>, connect: Duration, old: LegacyLimits) -> Plan {
    let secs = |default: Duration| tako_core::probe::parse_timeout_secs(raw_override, default);
    if legacy {
        Plan::Legacy(LegacyLimits {
            connect: secs(old.connect),
            response: secs(old.response),
            body: secs(old.body),
        })
    } else {
        Plan::Idle(DownloadLimits {
            connect: secs(connect),
            idle: secs(IDLE_TIMEOUT),
        })
    }
}

/// 修正前の agent（#3033 の A/B の腕だけ）。応答の頭の上限が本文の受け取りも頭から切る形。
/// この形をここ以外へ書くと番犬が名指す
fn legacy_agent(base: ConfigBuilder<AgentScope>, limits: LegacyLimits) -> ureq::Agent {
    base.timeout_connect(Some(limits.connect))
        .timeout_recv_response(Some(limits.response))
        .timeout_recv_body(Some(limits.body))
        .build()
        .new_agent()
}

/// 本文の読みの失敗（ureq の Error を io::Error に包んだもの）から、打ち切りの理由を取り出す
pub fn timeout_of_io(error: &std::io::Error) -> Option<ureq::Timeout> {
    match error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ureq::Error>())
    {
        Some(ureq::Error::Timeout(timeout)) => Some(*timeout),
        _ => None,
    }
}

/// 受け取りの待ちに無通信の上限を被せる connector（#3023）。
///
/// TCP の上に被せ、受け取りの 1 回の待ちを `idle` までに縮める（期限が無い・`idle` より遠いときだけ）。
/// 縮めた待ちが切れたら ureq は `Timeout::RecvBody` を返す（段の上限 `timeout_recv_body` は付けないので、
/// この理由で切れるのは無通信だけ）。ureq の `unversioned::transport`（semver の約束の外）を使う。
/// Cargo.lock の版で固定し、形が変われば（#3023 の単体テストか）ビルドが落ちる
#[derive(Debug)]
pub struct IdleCap {
    pub idle: Duration,
}

impl IdleCap {
    /// 既定の繋ぎ（CONNECT プロキシ → TCP → 無通信の上限 → TLS）の agent を `config` で組む
    pub fn agent(self, config: ureq::config::Config) -> ureq::Agent {
        let connector =
            ().chain(ConnectProxyConnector::default())
                .chain(TcpConnector::default())
                .chain(self)
                .chain(RustlsConnector::default());
        ureq::Agent::with_parts(
            config,
            connector,
            ureq::unversioned::resolver::DefaultResolver::default(),
        )
    }
}

impl<In: Transport> Connector<In> for IdleCap {
    type Out = IdleCapTransport<In>;

    fn connect(
        &self,
        _details: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        Ok(chained.map(|inner| IdleCapTransport {
            inner,
            idle: self.idle,
        }))
    }
}

/// [`IdleCap`] が被せた transport
#[derive(Debug)]
pub struct IdleCapTransport<T> {
    inner: T,
    idle: Duration,
}

/// 受け取りの 1 回の待ちを `idle` までに縮める（期限が無い・`idle` より遠いときだけ）
pub fn cap_idle(timeout: NextTimeout, idle: Duration) -> NextTimeout {
    if timeout.after.is_not_happening() || *timeout.after > idle {
        NextTimeout {
            after: TransportDuration::Exact(idle),
            reason: ureq::Timeout::RecvBody,
        }
    } else {
        timeout
    }
}

impl<T: Transport> Transport for IdleCapTransport<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.inner.await_input(cap_idle(timeout, self.idle))
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old() -> LegacyLimits {
        LegacyLimits {
            connect: Duration::from_secs(30),
            response: Duration::from_secs(30),
            body: Duration::from_secs(900),
        }
    }

    /// #3023: 受け取りの待ちは期限が無い・遠いときだけ無通信の上限まで縮め、理由は無通信（RecvBody）
    #[test]
    fn 受け取りの待ちを無通信の上限まで縮める() {
        let idle = Duration::from_secs(5);
        let capped = cap_idle(
            NextTimeout {
                after: TransportDuration::NotHappening,
                reason: ureq::Timeout::Global,
            },
            idle,
        );
        assert_eq!(*capped.after, idle);
        assert_eq!(capped.reason, ureq::Timeout::RecvBody);
        let far = cap_idle(
            NextTimeout {
                after: TransportDuration::Exact(Duration::from_secs(30)),
                reason: ureq::Timeout::Connect,
            },
            idle,
        );
        assert_eq!((*far.after, far.reason), (idle, ureq::Timeout::RecvBody));
        // 近い期限（接続の上限）はそのまま = 接続の打ち切りは接続の理由で返る
        let near = cap_idle(
            NextTimeout {
                after: TransportDuration::Exact(Duration::from_secs(2)),
                reason: ureq::Timeout::Connect,
            },
            idle,
        );
        assert_eq!(
            (*near.after, near.reason),
            (Duration::from_secs(2), ureq::Timeout::Connect)
        );
    }

    /// #3033: 無通信と接続の打ち切りを分けて言う。A/B の腕は修正前と同じく分けない
    #[test]
    fn 打ち切りの理由は無通信と接続を分ける() {
        let limits = DownloadLimits {
            connect: Duration::from_secs(15),
            idle: Duration::from_secs(60),
        };
        assert_eq!(
            limits.stop(ureq::Timeout::RecvBody),
            Stop::Stalled { waited_secs: 60 }
        );
        for t in [
            ureq::Timeout::Connect,
            ureq::Timeout::Resolve,
            ureq::Timeout::Global,
        ] {
            assert_eq!(limits.stop(t), Stop::ConnectTimedOut { waited_secs: 15 });
        }
        let plan = Plan::Idle(limits);
        assert_eq!(
            plan.stop_of(&ureq::Error::Timeout(ureq::Timeout::RecvBody)),
            Some(Stop::Stalled { waited_secs: 60 })
        );
        assert_eq!(plan.stop_of(&ureq::Error::ConnectionFailed), None);
        let wrapped = std::io::Error::other(ureq::Error::Timeout(ureq::Timeout::RecvBody));
        assert_eq!(
            plan.stop_of_io(&wrapped),
            Some(Stop::Stalled { waited_secs: 60 })
        );
        assert_eq!(
            plan.stop_of_io(&std::io::Error::other("other")),
            None,
            "ureq の打ち切りでない読みの失敗は理由を付けない"
        );
        assert_eq!(
            Plan::Legacy(old()).stop(ureq::Timeout::RecvBody),
            None,
            "A/B の腕は修正前の文言のまま"
        );
    }

    /// #3033: 既定は接続 + 無通信。A/B は修正前の段の上限。上書きは両方の腕の秒数を揃えて縮める
    #[test]
    fn 上限の組は門と上書きで決まる() {
        let connect = Duration::from_secs(15);
        assert_eq!(
            plan_in(false, None, connect, old()),
            Plan::Idle(DownloadLimits {
                connect,
                idle: IDLE_TIMEOUT
            })
        );
        assert_eq!(plan_in(true, None, connect, old()), Plan::Legacy(old()));
        let one = Duration::from_secs(1);
        assert_eq!(
            plan_in(false, Some("1"), connect, old()),
            Plan::Idle(DownloadLimits {
                connect: one,
                idle: one
            })
        );
        assert_eq!(
            plan_in(true, Some(" 1 "), connect, old()),
            Plan::Legacy(LegacyLimits {
                connect: one,
                response: one,
                body: one
            })
        );
        // 0 / 不正は既定（「0 = 上限なし」を作らない）
        for raw in ["0", "abc", ""] {
            assert_eq!(
                plan_in(false, Some(raw), connect, old()),
                Plan::Idle(DownloadLimits {
                    connect,
                    idle: IDLE_TIMEOUT
                }),
                "{raw:?}"
            );
        }
    }

    /// #3033: 本番（検証プロセスでない）では A/B と上書きの env を読まない
    #[test]
    fn 検証プロセスでなければ門は閉じている() {
        if tako_core::run_alone!(検証プロセスでなければ門は閉じている) {
            return;
        }
        std::env::set_var(LEGACY_ENV, "1");
        std::env::set_var(TIMEOUT_OVERRIDE_ENV, "1");
        assert_eq!(verification_env_in(false, LEGACY_ENV), None);
        assert_eq!(verification_env_in(false, TIMEOUT_OVERRIDE_ENV), None);
        assert_eq!(
            verification_env_in(true, LEGACY_ENV).as_deref(),
            Some("1"),
            "検証プロセス（テスト）では読む"
        );
        assert!(issue3033_legacy(), "テストのプロセスは検証プロセス");
        std::env::set_var(LEGACY_ENV, "0");
        assert!(!issue3033_legacy());
    }
}
