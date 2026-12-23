//! tiny_http の待ち受けの見張りと張り直し（remote daemon = #3060・GUI 内蔵の MCP の HTTP = #3067）
//!
//! 監督（[`AcceptSupervisor`]）は待ち受けの種類を問わない 1 実装。remote daemon は `remote.rs` の
//! `serve_http_requests`、MCP の HTTP（`TAKO_MCP_URL`）は `mcp/http.rs` の `serve_mcp_requests` が
//! [`AcceptSupervisor::next`] から受ける。記録の書き先（[`AcceptSupervisor::with_audit`]）・A/B（[`AcceptConfig::current_for`]）・
//! 同じ場所へ張り直すときの送信の期限（[`AcceptSupervisor::with_rebind_send_stall`]）は呼び手が決める
//! （remote daemon = audit.log・`TAKO_3060_LEGACY`・#3047 の期限 / MCP の HTTP = persist.log・`TAKO_3067_LEGACY`・期限なし）。
//! 諦めた後の形も呼び手で違う: remote daemon は降り、GUI が新しいプロセス（空いた fd 表）で起こし直す
//! （FR-6.32 ④）。MCP の HTTP は GUI の中にあって起こし直す者が居ないので、受けのスレッドが持ち手を手放さずに
//! 待ち、同じソケットで立て直す（[`AcceptSupervisor::revive`]・#3079。呼ぶのは MCP の HTTP だけ）
//!
//! ## 何が起きていたのか
//!
//! daemon（`tako remote serve`）の待ち受けは tiny_http 0.12.0 の受け入れのスレッドが回す。このスレッドは
//! `accept(2)` の誤りを 1 回受けると待ち行列へ誤りを積んで抜け、待ち受けのソケットを閉じる
//! （`tiny_http-0.12.0/src/lib.rs` の accept のループ）。HTTP ワーカー（`remote.rs` の `serve_http_requests`）は
//! その誤りを「server が閉じた」と読んで全員で降り、`run_daemon` は serve の設定と state ファイルを片付けて
//! 終わっていた。誤りの中身は捨てていたので audit.log にも何も残らず、GUI が daemon を立て直すのは GUI の起動時の
//! 1 回だけなので、スマホは GUI を再起動するまで繋がらなかった。
//!
//! 運用中に起きうる誤りは `EMFILE`（fd 表が満杯。CLI の `tako remote start` から起きた daemon は打ったシェルの
//! soft 上限 = Finder 起動のペインなら 256 を受け継いでいた）と `ECONNABORTED`（相手が accept の前に切った）。
//! さらに fd が残り 1 本のときは accept が成功した直後の `try_clone`（tiny_http が 1 接続で fd を 2 本使う
//! `RefinedTcpStream::new`）が `unwrap` で panic し、受け入れのスレッドが**誤りを積まずに**居なくなる。
//! この形ではワーカーは何も受けずに回り続け、daemon は「PID は生きているのに何も受けない」になる
//! （接続ごとのスレッドを立てられないときの `TaskPool::add_thread` の panic も同じ形）。
//!
//! ## いまの形
//!
//! - **待ち受けの持ち手**: 起動時に tiny_http が持つ待ち受けのソケットを引き当てて複製を持つ（境界 B4
//!   `local_endpoint::adopt_listener`）。複製が開いている間ソケットは閉じないので、受け入れのスレッドが
//!   居なくなっても**同じソケット・同じポート**のまま待ち行列に接続が溜まる
//! - **張り直し**（[`AcceptSupervisor::next`]）: ワーカーが accept の誤りを受けたら、または見張り
//!   （受け入れのスレッドが抜けるときに立てる印 = `local_endpoint::listener_alive`）が受け入れのスレッドの
//!   消えたことを見つけたら、間を置いて（[`BACKOFF_FIRST`] から倍々で [`BACKOFF_MAX`] まで）持ち手から新しい
//!   tiny_http の Server を立てる。port ファイルも tailscale serve の向き先も変わらない。張り直すたびに
//!   audit.log へ `http_accept_rearm`（原因・errno の名前・連続の回数・間）を 1 行残す。張り直すのは fd 表が
//!   満杯のときなので、1 行を書く間だけ予備の fd（`fd_limit::SpareFd`）を手放す（予備が無いと audit.log を開けず
//!   理由が消える = 隔離 daemon の実測で 6 回張り直して残ったのは 2 行）
//! - **捨てる前の Server の待ち行列も読む**: 張り直す前に受け入れた接続（tailscale serve の keep-alive）は
//!   古い Server の接続ごとのスレッドが読み続け、要求は古い待ち行列へ積まれる。ワーカーは古い待ち行列も
//!   空読みして捌く（受け入れのスレッドが居なくなった Server は [`RETIRE_TTL`] で手放す）。
//!   XNU の accept は EMFILE のとき取り出した接続を戻さずに捨てるので、救えるのは張り直した後に来る接続
//! - **手放しは背景で**（#3079 / #3098）: tiny_http の Server は drop で自分の待ち受けへ connect する。持ち手で
//!   同じソケットを共有しているので、待ち行列が埋まっていて受け入れのスレッドが居ないと、その connect が
//!   connect の期限まで返らない（macOS のループバックの実測で 1 本あたり約 8 秒。手放す本数ぶん重なる）。
//!   立て直し（`revive`）・TTL の手放し（`prune_locked`）・監督の drop はどれも呼び手のスレッドで drop せず、
//!   `local_endpoint::release_retired_detached` へ渡す
//!   （`prune_locked` の呼び手 `rearm` は状態の錠を持ったまま = 待つとワーカー全員が錠で止まる）
//! - **待ち受けの fd へ別のスレッドから syscall を当てない**（#3147）: XNU の close は、閉じる fd で別のスレッドが
//!   syscall の途中だと、持ち手と共有しているソケット本体を排出中（`SS_DRAINING`）にして二度と戻さない。以後
//!   そのソケットで眠った accept は最初の相手で ECONNABORTED を返して抜けるので、持ち手からの張り直しが効かなく
//!   なる。見張り（250 ms ごと）は fd でなく印を読み、開いている fd の走査（要求ごとの引き当て・受け入れた接続の
//!   列挙）は受け入れのスレッドに閉じるのを待たせる（`local_endpoint` の `FdScan`）。持ち手を捨てて bind し直す
//!   回復は入れていない（重なりが起きないので要らず、bind し直す間にポートを他へ取られうる）
//! - **降りる**: 張り直しても誤りが [`GIVE_UP_AFTER`] 続いたとき・張り直せない形（UDS で持ち手が無い）・
//!   張り直しが [`MAX_RETIRED`] を超えたときだけ降りる（[`GaveUp`]）。`run_daemon` が audit.log へ
//!   `daemon_serve_exit` を残し、state dir へ降りた理由（`tako-remote.exit`）を書く。GUI の 2 秒の確認が
//!   それと「起動していた」の記録を見て、起動時と同じバックオフで起こし直す（`remote_autostart::recover_decision`）
//! - Windows はハンドルを列挙できず持ち手を作らない（引き当てない）。誤りを受けたら同じポートへ張り直す
//!   （`local_endpoint::rebind_same`）。誤りを積まずに居なくなる形は見張れない（既知の制約）
//!
//! A/B（`TAKO_3060_LEGACY=1`）は修正前の形 = 誤り 1 回で全員が降り、理由を残さず、GUI も起こし直さない。
//! #3098 の A/B（`TAKO_3098_LEGACY=1`）は TTL の手放しと監督の drop を呼び手のスレッドで drop する修正前の形。
//! #3147 の A/B（`TAKO_3147_LEGACY=1`）は見張りと走査が待ち受けの fd へ閉じる瞬間でも syscall を当てる修正前の形。
//! A/B と諦めるまでの時間の注入（`TAKO_3060_GIVE_UP_MS`）は検証プロセスの門
//! （`tako_core::paths::is_verification_process`）の内側でだけ読む。番犬は
//! `tests/issue3060_daemon_accept_error_watchdog.rs` と `tests/issue3147_listener_fd_watchdog.rs`。

use std::io;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::platform::local_endpoint::{self, Endpoint, ListenerKeeper, ListenerWatch};
use tako_core::platform::fd_limit::SpareFd;

/// #3060 の A/B の env（`1` = 修正前の形 = 誤り 1 回で降りる）
pub const ISSUE3060_LEGACY_ENV: &str = "TAKO_3060_LEGACY";

/// #3098 の A/B の env（`1` = 修正前の形 = TTL を過ぎた張り直す前の Server と、監督の drop で残りの Server を
/// 呼び手のスレッドで drop する）
pub const ISSUE3098_LEGACY_ENV: &str = "TAKO_3098_LEGACY";

/// #3147 の A/B の env（`1` = 修正前の形 = 見張りが待ち受けの fd へ syscall を当て、開いている fd の走査が
/// 受け入れのスレッドの閉じる瞬間と重なりうる）
pub const ISSUE3147_LEGACY_ENV: &str = "TAKO_3147_LEGACY";

/// 諦めるまでの時間を縮める注入（ミリ秒。実経路の検証で 30 秒を待たないため）。検証プロセスの外では読まない。
/// 監督の共通の注入（remote daemon と MCP の HTTP の両方に効く）
pub const GIVE_UP_ENV: &str = "TAKO_3060_GIVE_UP_MS";

/// 最初の張り直しまでの間（`ECONNABORTED` の 1 回ならほぼすぐ戻る）
pub const BACKOFF_FIRST: Duration = Duration::from_millis(50);

/// 張り直しの間の上限（`EMFILE` が続く間、張り直しても同じ誤りで止まるので倍々で延ばす）
pub const BACKOFF_MAX: Duration = Duration::from_secs(2);

/// 張り直しても誤りがこれだけ続いたら降りる（新しいプロセスの空いた fd 表で GUI が起こし直す）
pub const GIVE_UP_AFTER: Duration = Duration::from_secs(30);

/// 張り直した待ち受けがこれだけ持てば、誤りの連続を数え直す（audit.log へ `http_accept_recovered`）
pub const SETTLE: Duration = Duration::from_secs(5);

/// 張り直す前の Server を手放すまでの時間（keep-alive の接続はこれより前に張り直される）
pub const RETIRE_TTL: Duration = Duration::from_secs(600);

/// 手放す前の Server をこれ以上持つ（= [`RETIRE_TTL`] の間にこれだけ張り直した）なら降りる
pub const MAX_RETIRED: usize = 32;

/// 受け入れのスレッドの生死を見る間（ワーカーの誰か 1 本が見る）
const WATCH_EVERY: Duration = Duration::from_millis(250);

/// 受け入れのスレッドの印を見てから「誤りを積まずに居なくなった」と決めるまでの猶予。
/// 誤りで抜けたときも印は立つので、その間にワーカーが積まれた誤り（errno）を受け取れるようにする
const DEAD_GRACE: Duration = Duration::from_secs(1);

/// 手放す前の Server があるときの 1 回の待ちの上限（古い待ち行列の要求を待たせすぎない）
const RETIRED_POLL: Duration = Duration::from_millis(50);

/// #3060 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3060_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3060_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// #3098 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3098_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3098_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// #3147 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）。
/// 見張り（[`AcceptConfig::watch_fd`]）と、境界 B4 の走査（`local_endpoint` の `FdScan`）が引く
pub fn issue3147_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3147_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// 注入された諦めるまでの時間（検証プロセスで [`GIVE_UP_ENV`] に正の整数があるときだけ）
fn injected_give_up() -> Option<Duration> {
    if !tako_core::paths::is_verification_process() {
        return None;
    }
    let ms: u64 = std::env::var(GIVE_UP_ENV).ok()?.trim().parse().ok()?;
    (ms > 0).then_some(Duration::from_millis(ms))
}

/// 張り直しの形（A/B の腕ごとの値）。本番は [`AcceptConfig::current`]、テストは [`AcceptConfig::for_arm`] で作る
#[derive(Debug, Clone)]
pub struct AcceptConfig {
    /// 修正前の形か（A/B の旧アーム = 誤り 1 回で降りる）
    pub legacy: bool,
    pub backoff_first: Duration,
    pub backoff_max: Duration,
    pub give_up_after: Duration,
    pub settle: Duration,
    /// 張り直す前の Server を呼び手のスレッドで手放すか（#3098 の A/B の旧アーム = 修正前の形。
    /// 既定は false = 背景で手放す）
    pub release_inline: bool,
    /// 見張りが待ち受けの fd へ syscall を当てるか（#3147 の A/B の旧アーム = 修正前の形。
    /// 既定は false = 受け入れのスレッドの側の印を読む）
    pub watch_fd: bool,
}

impl AcceptConfig {
    /// remote daemon の今のプロセスの形（#3060 の A/B の門と注入を引く。daemon は起動時に 1 回だけ呼ぶ）
    pub fn current() -> Self {
        Self::current_for(issue3060_legacy())
    }

    /// 腕を呼び手の A/B で決め、諦めるまでの時間の注入（[`GIVE_UP_ENV`]）・手放しの A/B（#3098）・
    /// 見張り方の A/B（#3147）は共通で引く
    /// （MCP の HTTP は `mcp::http::issue3067_legacy`）
    pub fn current_for(legacy: bool) -> Self {
        let mut cfg = Self::for_arm(legacy);
        if let Some(give_up) = injected_give_up() {
            cfg.give_up_after = give_up;
        }
        cfg.release_inline = issue3098_legacy();
        cfg.watch_fd = issue3147_legacy();
        cfg
    }

    /// 腕を指定して作る（値は既定）
    pub fn for_arm(legacy: bool) -> Self {
        Self {
            legacy,
            backoff_first: BACKOFF_FIRST,
            backoff_max: BACKOFF_MAX,
            give_up_after: GIVE_UP_AFTER,
            settle: SETTLE,
            release_inline: false,
            watch_fd: false,
        }
    }
}

/// `streak` 回目（1 始まり）の張り直しまでの間（倍々・上限つき）
pub fn backoff(cfg: &AcceptConfig, streak: u32) -> Duration {
    let factor = 1u32
        .checked_shl(streak.saturating_sub(1))
        .unwrap_or(u32::MAX);
    cfg.backoff_first
        .saturating_mul(factor)
        .min(cfg.backoff_max)
}

/// 待ち受けが止まった原因
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// `accept(2)` が誤りを返した（tiny_http の受け入れのスレッドは 1 回で抜ける）
    AcceptError { errno: String },
    /// 受け入れのスレッドが誤りを積まずに居なくなった（panic）
    AcceptThreadGone,
}

impl Cause {
    pub fn from_accept_error(e: &io::Error) -> Self {
        Self::AcceptError {
            errno: local_endpoint::os_error_name(e),
        }
    }

    /// audit.log 用の短い識別子
    pub fn code(&self) -> &'static str {
        match self {
            Self::AcceptError { .. } => "accept_error",
            Self::AcceptThreadGone => "accept_thread_gone",
        }
    }

    /// errno の名前（`EMFILE` 等。誤りを積まずに居なくなったときは無い）
    pub fn errno(&self) -> Option<&str> {
        match self {
            Self::AcceptError { errno } => Some(errno),
            Self::AcceptThreadGone => None,
        }
    }
}

/// 降りた理由の分類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GiveUpWhy {
    /// A/B の旧アーム（修正前の形 = 誤り 1 回で降りる）
    Legacy,
    /// 張り直せない形（UDS で持ち手が無い）
    CannotRearm,
    /// 張り直しても誤りが [`AcceptConfig::give_up_after`] 続いた
    Budget,
    /// [`RETIRE_TTL`] の間に [`MAX_RETIRED`] 回を超えて張り直した
    TooManyRearms,
}

impl GiveUpWhy {
    pub fn code(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::CannotRearm => "cannot_rearm",
            Self::Budget => "budget",
            Self::TooManyRearms => "too_many_rearms",
        }
    }

    /// 同じソケットで立て直せる諦めか（#3079 の [`AcceptSupervisor::revive`]）。修正前の形（A/B の旧アーム）と
    /// 張り直せない形（UDS で持ち手が無い）は立て直さない
    pub fn revivable(self) -> bool {
        matches!(self, Self::Budget | Self::TooManyRearms)
    }
}

/// daemon が待ち受けを諦めて降りる理由（`serve_http_requests` の戻り値の中身）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GaveUp {
    pub cause: Cause,
    pub why: GiveUpWhy,
    /// 連続した誤りの回数（張り直しの失敗を含む）
    pub streak: u32,
    /// 最後の張り直しの失敗の errno の名前
    pub rearm_error: Option<String>,
}

impl GaveUp {
    /// audit.log と降りた理由の記録へ載せる欄（パス・トークンは載せない）
    pub fn fields(&self) -> Value {
        json!({
            "cause": self.cause.code(),
            "errno": self.cause.errno(),
            "why": self.why.code(),
            "streak": self.streak,
            "rearm_error": self.rearm_error,
        })
    }

    /// 修正前の形（A/B の旧アーム）で降りたか。修正前は理由を残さなかったので、記録も書かない
    pub fn legacy(&self) -> bool {
        self.why == GiveUpWhy::Legacy
    }
}

/// [`AcceptSupervisor::next`] の答え
pub enum Next {
    /// 捌く要求
    Request(tiny_http::Request),
    /// 何も無かった（待ちの上限まで待った・張り直した・張り直しを待っている）
    Idle,
    /// 待ち受けを諦めた（[`AcceptSupervisor::gave_up`] が理由を返す）。全ワーカーが降りる
    Fatal,
}

/// 張り直しの予定
struct Pending {
    cause: Cause,
    due: Instant,
    delay: Duration,
}

/// 張り直す前の Server（手放すまで待ち行列を読む）
struct Retired {
    server: Arc<tiny_http::Server>,
    /// 張り直した時刻（[`RETIRE_TTL`]）
    since: Instant,
    /// その Server の待ち受けの見張り（受け入れのスレッドがまだ生きていれば手放さない）
    watch: Option<ListenerWatch>,
}

struct State {
    generation: u64,
    current: Arc<tiny_http::Server>,
    watch: Option<ListenerWatch>,
    /// 今の Server を立てた時刻
    gen_since: Instant,
    /// 見張りが受け入れのスレッドの居なくなったのを最初に見た時刻（[`DEAD_GRACE`]）
    dead_since: Option<Instant>,
    retired: Arc<Vec<Arc<Retired>>>,
    pending: Option<Pending>,
    /// 連続した誤りの回数（[`AcceptConfig::settle`] 持てば 0 へ戻る）
    streak: u32,
    streak_since: Option<Instant>,
    rearms: u64,
    fatal: Option<GaveUp>,
    /// 立て直しの何回目の結果を待っているか（#3079。立て直した待ち受けが [`AcceptConfig::settle`] 持てば消える）
    revive: Option<u32>,
}

type AuditSink = Box<dyn Fn(&str, Value) + Send + Sync>;

/// tiny_http の待ち受けの監督（#3060 / #3067）。受けのループは [`Self::next`] から要求を受ける
pub struct AcceptSupervisor {
    endpoint: Endpoint,
    cfg: AcceptConfig,
    /// 待ち受けの持ち手。**`state` より前に宣言する**（#3098）: フィールドは宣言の順に drop されるので、監督の
    /// drop では持ち手が先に閉じ、受け入れのスレッドが居なければソケットごと閉じる（待ち行列も捨てる）。
    /// その後で drop する今の Server（`state.current`）の self-connect は、埋まった待ち行列で待たずに断られる
    keeper: Option<ListenerKeeper>,
    state: Mutex<State>,
    epoch: Instant,
    last_watch_ms: AtomicU64,
    audit: AuditSink,
    /// fd 表が満杯でも理由の 1 行を書けるように取っておく予備の fd（修正前の形は持たない）
    spare: Mutex<Option<SpareFd>>,
    /// 持ち手が無く同じ場所へ張り直すとき（Windows）に待ち受けへ当てる送信の期限（既定は当てない）
    rebind_send_stall: Option<Duration>,
}

impl AcceptSupervisor {
    /// `local_endpoint::bind` で立てた Server を預かる（失敗しない = 待ち受けとガードの間に出口を作らない）。
    /// 持ち手を引き当てられなければ（Windows・引き当て損ね）、誤りを受けたら同じ場所へ張り直す
    pub fn new(server: tiny_http::Server, endpoint: &Endpoint, cfg: AcceptConfig) -> Self {
        // 修正前の形（A/B の旧アーム）は持ち手を作らない（fd を 1 本も増やさない）
        let adopted = if cfg.legacy {
            None
        } else {
            local_endpoint::adopt_listener(&server, endpoint)
        };
        let (keeper, watch) = match adopted {
            Some((keeper, watch)) => (Some(keeper), Some(watch)),
            None => (None, None),
        };
        let now = Instant::now();
        let legacy = cfg.legacy;
        Self {
            endpoint: endpoint.clone(),
            cfg,
            keeper,
            state: Mutex::new(State {
                generation: 0,
                current: Arc::new(server),
                watch,
                gen_since: now,
                dead_since: None,
                retired: Arc::new(Vec::new()),
                pending: None,
                streak: 0,
                streak_since: None,
                rearms: 0,
                fatal: None,
                revive: None,
            }),
            epoch: now,
            last_watch_ms: AtomicU64::new(0),
            audit: Box::new(|_, _| {}),
            spare: Mutex::new((!legacy).then(SpareFd::new)),
            rebind_send_stall: None,
        }
    }

    /// 張り直し・立ち直りの記録の書き先（daemon は audit.log。既定は捨てる）
    pub fn with_audit(mut self, sink: impl Fn(&str, Value) + Send + Sync + 'static) -> Self {
        self.audit = Box::new(sink);
        self
    }

    /// 同じ場所へ張り直すとき（持ち手が無い = Windows）に待ち受けへ当てる送信の期限。最初の bind と同じ値を渡す
    /// （remote daemon は #3047 の期限。MCP の HTTP は当てない = 既定のまま）
    pub fn with_rebind_send_stall(mut self, stall: Option<Duration>) -> Self {
        self.rebind_send_stall = stall;
        self
    }

    /// 持ち手を手放した形（Windows・引き当て損ねと同じ = 同じ場所へ張り直す）を unix でも作る
    #[cfg(test)]
    fn without_keeper(mut self) -> Self {
        self.keeper = None;
        self
    }

    /// 待ち受けの持ち手を持っているか（持てない OS・引き当て損ねは false）
    pub fn has_keeper(&self) -> bool {
        self.keeper.is_some()
    }

    /// 受け入れのスレッドの生死を見張っているか
    pub fn watching(&self) -> bool {
        self.lock().watch.is_some()
    }

    /// 今の Server の受け入れのスレッドが持つ待ち受けの fd（注入の的。#3147）
    #[cfg(all(test, unix))]
    pub fn watched_fd(&self) -> Option<i32> {
        self.lock().watch.as_ref().map(local_endpoint::watched_fd)
    }

    /// `watch` の受け入れのスレッドがまだ居るか（見張れなければ None）。受け入れのスレッドの側の印を読む。
    /// A/B の旧アーム（[`AcceptConfig::watch_fd`]）は待ち受けの fd へ syscall を当てる修正前の形（#3147）
    fn accept_alive(&self, watch: Option<&ListenerWatch>) -> Option<bool> {
        if self.cfg.watch_fd {
            return watch.and_then(local_endpoint::listener_fd_alive);
        }
        watch.and_then(local_endpoint::listener_alive)
    }

    /// 張り直した回数（今の Server が何代目か）
    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    /// 待ち受けを諦めた理由（諦めていなければ None）
    pub fn gave_up(&self) -> Option<GaveUp> {
        self.lock().fatal.clone()
    }

    /// 結果を待っている立て直しの回（#3079。立て直した待ち受けが持てば None に戻る。持つ前にまた諦めたら、
    /// 呼び手はこの回が失敗したと読む）
    pub fn revive_attempt(&self) -> Option<u32> {
        self.lock().revive
    }

    /// 諦めた監督を同じソケットで立て直す（#3079。`attempt` 回目の試行）。立て直せる諦め
    /// （[`GiveUpWhy::revivable`]）でなければ何もせず false。
    ///
    /// 諦めの印・誤りの連続を消し、張り直す前の Server のうち受け入れのスレッドが居ないものを手放し
    /// （`too_many_rearms` を数え直す）、持ち手からの張り直しをすぐ予定する。持ち手（待ち受けの複製）は
    /// 諦めている間も開いたままなので、ポートは変わらず、その間に来た接続は待ち行列で待っている。
    /// 立て直した待ち受けが [`AcceptConfig::settle`] 持てば `http_accept_revived` を 1 行残す。
    /// 呼ぶのは GUI 内蔵の MCP の HTTP だけ（remote daemon は降りて GUI が新しいプロセスで起こし直す）
    pub fn revive(&self, attempt: u32) -> bool {
        let mut st = self.lock();
        let Some(cause) = st
            .fatal
            .as_ref()
            .filter(|g| g.why.revivable())
            .map(|g| g.cause.clone())
        else {
            return false;
        };
        let mut keep = Vec::new();
        let mut release = Vec::new();
        for r in st.retired.iter() {
            if self.accept_alive(r.watch.as_ref()) == Some(true) {
                keep.push(Arc::clone(r));
            } else {
                release.push(Arc::clone(&r.server));
            }
        }
        st.retired = Arc::new(keep);
        st.fatal = None;
        st.streak = 0;
        st.streak_since = None;
        st.dead_since = None;
        st.revive = Some(attempt);
        st.pending = Some(Pending {
            cause,
            due: Instant::now(),
            delay: Duration::ZERO,
        });
        drop(st);
        // 手放す Server の drop は待ち行列が埋まっていると返らない（自分の待ち受けへ繋ぐ）。受けのスレッドで
        // 待つと、待ち行列を捌く新しい受け入れのスレッドを立てる張り直しまで止まるので、背景で手放す
        local_endpoint::release_retired_detached(release, &self.endpoint);
        true
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 予備の fd を手放して `f` を走らせる（fd 表が満杯でも、1 本ずつ開いて閉じる書き込みなら通る）。
    /// `run_daemon` は降りた理由（audit.log と降りた記録）をこの中で書く
    pub fn with_spare_fd<T>(&self, f: impl FnOnce() -> T) -> T {
        let mut spare = self.spare.lock().unwrap_or_else(PoisonError::into_inner);
        match spare.as_mut() {
            Some(spare) => spare.lend(f),
            None => f(),
        }
    }

    /// 張り直し・立ち直りの 1 行（張り直すのは fd 表が満杯のときなので、予備の fd を手放して書く）
    fn emit(&self, event: &str, fields: Value) {
        self.with_spare_fd(|| (self.audit)(event, fields));
    }

    /// 次の要求を最長 `wait` 待つ。accept の誤り・受け入れのスレッドの消失を見つけたら、間を置いて張り直す
    pub fn next(&self, wait: Duration) -> Next {
        let (generation, current, retired, due) = {
            let st = self.lock();
            if st.fatal.is_some() {
                return Next::Fatal;
            }
            (
                st.generation,
                Arc::clone(&st.current),
                Arc::clone(&st.retired),
                st.pending.as_ref().map(|p| p.due),
            )
        };
        // ① 張り直す前に受け入れた接続（keep-alive）の要求を先に拾う（読む者が居ないと相手は待ち続ける）
        for old in retired.iter() {
            if let Ok(Some(request)) = old.server.try_recv() {
                return Next::Request(request);
            }
        }
        let now = Instant::now();
        // ② 張り直しを待っている間も、今の Server の接続ごとのスレッドが積む要求は捌く
        if let Some(due) = due {
            if now >= due {
                return self.rearm(generation);
            }
            return match current.recv_timeout((due - now).min(wait)) {
                Ok(Some(request)) => Next::Request(request),
                Ok(None) => Next::Idle,
                Err(e) => {
                    self.refine(generation, &e);
                    Next::Idle
                }
            };
        }
        // ③ 誤りを積まずに居なくなった受け入れのスレッドを見つける
        if let Some(next) = self.watch(generation, now) {
            return next;
        }
        let wait = if retired.is_empty() {
            wait
        } else {
            wait.min(RETIRED_POLL)
        };
        match current.recv_timeout(wait) {
            Ok(Some(request)) => Next::Request(request),
            Ok(None) => Next::Idle,
            Err(e) => self.fault(generation, Cause::from_accept_error(&e)),
        }
    }

    /// 見張り（ワーカーの誰か 1 本が [`WATCH_EVERY`] ごとに見る）
    fn watch(&self, generation: u64, now: Instant) -> Option<Next> {
        if self.cfg.legacy {
            return None;
        }
        let ms = u64::try_from(now.saturating_duration_since(self.epoch).as_millis())
            .unwrap_or(u64::MAX);
        let last = self.last_watch_ms.load(Ordering::Relaxed);
        let every = u64::try_from(WATCH_EVERY.as_millis()).unwrap_or(u64::MAX);
        if ms.saturating_sub(last) < every
            || self
                .last_watch_ms
                .compare_exchange(last, ms, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            return None;
        }
        let mut st = self.lock();
        if st.generation != generation || st.pending.is_some() || st.fatal.is_some() {
            return None;
        }
        self.prune_locked(&mut st, now);
        if self.accept_alive(st.watch.as_ref()) == Some(false) {
            let since = *st.dead_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= DEAD_GRACE {
                drop(st);
                return Some(self.fault(generation, Cause::AcceptThreadGone));
            }
            return None;
        }
        st.dead_since = None;
        self.settle_locked(&mut st, now);
        None
    }

    /// 張り直した待ち受けが [`AcceptConfig::settle`] 持ったら、誤りの連続を数え直す
    fn settle_locked(&self, st: &mut State, now: Instant) {
        if (st.streak == 0 && st.revive.is_none())
            || st.pending.is_some()
            || now.saturating_duration_since(st.gen_since) < self.cfg.settle
        {
            return;
        }
        // 立て直し（#3079）の結果の 1 行。立ち直りの 1 行はこれに含める（同じ時点の 2 行にしない）
        if let Some(attempt) = st.revive.take() {
            self.emit(
                "http_accept_revived",
                json!({
                    "attempt": attempt,
                    "streak": st.streak,
                    "rearms": st.rearms,
                    "generation": st.generation,
                }),
            );
            st.streak = 0;
            st.streak_since = None;
            return;
        }
        self.emit(
            "http_accept_recovered",
            json!({
                "streak": st.streak,
                "rearms": st.rearms,
                "generation": st.generation,
            }),
        );
        st.streak = 0;
        st.streak_since = None;
    }

    /// 待ち受けが止まった。張り直しを予定する（A/B の旧アームは諦める）
    fn fault(&self, generation: u64, cause: Cause) -> Next {
        let mut st = self.lock();
        if st.fatal.is_some() {
            return Next::Fatal;
        }
        if st.generation != generation || st.pending.is_some() {
            // 別のワーカーが同じ止まりを受け持った
            return Next::Idle;
        }
        if self.cfg.legacy {
            return give_up(&mut st, cause, GiveUpWhy::Legacy, None);
        }
        let now = Instant::now();
        st.streak = st.streak.saturating_add(1);
        let since = *st.streak_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= self.cfg.give_up_after {
            return give_up(&mut st, cause, GiveUpWhy::Budget, None);
        }
        let delay = backoff(&self.cfg, st.streak);
        st.pending = Some(Pending {
            cause,
            due: now + delay,
            delay,
        });
        Next::Idle
    }

    /// 見張りが先に見つけた止まりに、後から受け取った accept の誤りの errno を足す
    fn refine(&self, generation: u64, e: &io::Error) {
        let mut st = self.lock();
        if st.generation != generation {
            return;
        }
        if let Some(pending) = st.pending.as_mut() {
            if pending.cause == Cause::AcceptThreadGone {
                pending.cause = Cause::from_accept_error(e);
            }
        }
    }

    /// 予定の時刻が来た張り直しを行う
    fn rearm(&self, generation: u64) -> Next {
        let mut st = self.lock();
        if st.fatal.is_some() {
            return Next::Fatal;
        }
        if st.generation != generation {
            return Next::Idle;
        }
        let Some(pending) = st.pending.take() else {
            return Next::Idle;
        };
        let now = Instant::now();
        self.prune_locked(&mut st, now);
        if st.retired.len() >= MAX_RETIRED {
            return give_up(&mut st, pending.cause, GiveUpWhy::TooManyRearms, None);
        }
        let via = if self.keeper.is_some() {
            "keeper"
        } else {
            "rebind"
        };
        // 持ち手を複製する（持ち手が無ければ同じ場所へ bind し直す = Windows。こちらは受け入れのスレッドも立つ）
        enum Made {
            Prepared(local_endpoint::PreparedServer),
            Bound(tiny_http::Server),
        }
        // tiny_http は受け入れのスレッドを立てられないと panic する（`thread::spawn`）。張り直しの失敗として扱う
        let thread_panic =
            || io::Error::other("待ち受けの受け入れのスレッドを立てられない（panic）");
        let made = std::panic::catch_unwind(AssertUnwindSafe(|| match &self.keeper {
            Some(keeper) => keeper.prepare_server().map(Made::Prepared),
            None => {
                local_endpoint::rebind_same(&self.endpoint, self.rebind_send_stall).map(Made::Bound)
            }
        }));
        let error = match made {
            Ok(Ok(made)) => {
                // 記録の 1 行は新しい受け入れのスレッドを立てる**前**に書く（#3067）: 待ち行列に接続が溜まっていると、
                // 立てた直後のスレッドの accept が、予備の fd を手放して空いた 1 本を先に取り、1 行が書けない
                // （修正前の順 = 立ててから書く、の実測: 隔離 GUI で張り直し 4 回に行 1 本・隔離 daemon で 4 回に 2 本）。
                // スレッドを立てられなかったら、続けて `http_accept_rearm_failed` を書く（まれ）
                self.emit(
                    "http_accept_rearm",
                    json!({
                        "cause": pending.cause.code(),
                        "errno": pending.cause.errno(),
                        "streak": st.streak,
                        "delay_ms": u64::try_from(pending.delay.as_millis()).unwrap_or(u64::MAX),
                        "generation": st.generation + 1,
                        "via": via,
                    }),
                );
                let started = match made {
                    Made::Prepared(prepared) => {
                        std::panic::catch_unwind(AssertUnwindSafe(|| prepared.start()))
                            .unwrap_or_else(|_| Err(thread_panic()))
                            .map(|(server, watch)| (server, Some(watch)))
                    }
                    Made::Bound(server) => Ok((server, None)),
                };
                match started {
                    Ok((server, watch)) => {
                        let old = std::mem::replace(&mut st.current, Arc::new(server));
                        let old_watch = std::mem::replace(&mut st.watch, watch);
                        let mut retired: Vec<Arc<Retired>> = st.retired.iter().cloned().collect();
                        retired.push(Arc::new(Retired {
                            server: old,
                            since: now,
                            watch: old_watch,
                        }));
                        st.retired = Arc::new(retired);
                        st.generation += 1;
                        st.gen_since = now;
                        st.dead_since = None;
                        st.rearms += 1;
                        return Next::Idle;
                    }
                    Err(e) => e,
                }
            }
            Ok(Err(e)) => e,
            Err(_) => thread_panic(),
        };
        let unsupported = error.kind() == io::ErrorKind::Unsupported;
        let name = local_endpoint::os_error_name(&error);
        self.emit(
            "http_accept_rearm_failed",
            json!({
                "cause": pending.cause.code(),
                "errno": pending.cause.errno(),
                "rearm_error": name,
                "streak": st.streak,
                "via": via,
            }),
        );
        if unsupported {
            return give_up(&mut st, pending.cause, GiveUpWhy::CannotRearm, Some(name));
        }
        st.streak = st.streak.saturating_add(1);
        let since = *st.streak_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= self.cfg.give_up_after {
            return give_up(&mut st, pending.cause, GiveUpWhy::Budget, Some(name));
        }
        let delay = backoff(&self.cfg, st.streak);
        st.pending = Some(Pending {
            cause: pending.cause,
            due: now + delay,
            delay,
        });
        Next::Idle
    }

    /// [`RETIRE_TTL`] を過ぎた、張り直す前の Server を手放す。
    ///
    /// 受け入れのスレッドがまだ生きている Server（見張りが「居る」と言う）は手放さない: 手放すと
    /// そのスレッドが受け入れた接続の要求を誰も読まなくなる（本番は受け入れのスレッドが居なくなってから
    /// 張り直すので起きない形だが、守りとして残す）。
    ///
    /// 呼び手（`rearm` / `watch`）は状態の錠を持っているので、手放しは背景で（[`Self::release_servers`]。#3098）。
    /// 呼び手のスレッドで drop すると、待ち行列が埋まっていれば錠を持ったまま connect の期限まで止まり、
    /// 待ち行列を捌く新しい受け入れのスレッド（`rearm` の続き）も立たない
    fn prune_locked(&self, st: &mut State, now: Instant) {
        let expired = |r: &Retired| {
            now.saturating_duration_since(r.since) >= RETIRE_TTL
                && self.accept_alive(r.watch.as_ref()) != Some(true)
        };
        if !st.retired.iter().any(|r| expired(r)) {
            return;
        }
        let mut keep = Vec::new();
        let mut release = Vec::new();
        for r in st.retired.iter() {
            if expired(r) {
                release.push(Arc::clone(&r.server));
            } else {
                keep.push(Arc::clone(r));
            }
        }
        // 古い並びを先に手放す（渡す複製が最後の持ち主になり、drop が渡した先で起きる。逆の順だと、背景が
        // 複製を手放し終えた後に古い並びが落ちて、ここで drop する）
        st.retired = Arc::new(keep);
        self.release_servers(release);
    }

    /// 張り直す前の Server を手放す（#3098。TTL を過ぎたもの = [`Self::prune_locked`]・監督の drop = 残り全部）。
    ///
    /// tiny_http の Server は drop で自分の待ち受けへ connect する（受け入れのスレッドを起こすため）。持ち手で
    /// 同じソケットを共有しているので、待ち行列が埋まっていて受け入れのスレッドが居ないと、その connect は
    /// connect の期限まで返らない（macOS のループバックの実測で 1 本あたり約 8 秒。手放す本数ぶん重なる）。
    /// 背景で手放す（`revive` と同じ口 `local_endpoint::release_retired_detached`。#3079）。A/B の旧アーム
    /// （[`AcceptConfig::release_inline`]）は修正前の形 = 呼び手のスレッドで drop する
    fn release_servers(&self, servers: Vec<Arc<tiny_http::Server>>) {
        if self.cfg.release_inline {
            for server in servers {
                local_endpoint::release_retired(server, &self.endpoint);
            }
            return;
        }
        local_endpoint::release_retired_detached(servers, &self.endpoint);
    }
}

fn give_up(st: &mut State, cause: Cause, why: GiveUpWhy, rearm_error: Option<String>) -> Next {
    st.pending = None;
    st.fatal = Some(GaveUp {
        cause,
        why,
        streak: st.streak,
        rearm_error,
    });
    Next::Fatal
}

impl Drop for AcceptSupervisor {
    fn drop(&mut self) {
        // 張り直す前の Server は背景で手放す（#3098。UDS は drop でパスを消すので drop しない）。remote daemon は
        // 降りた後すぐプロセスを終えられ、背景のスレッドはプロセスの終了で消える。持ち手はこの後のフィールドの
        // drop で閉じ、受け入れのスレッドが居なければソケットごと閉じるので、背景の connect も断られて終わる
        let st = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        let retired = std::mem::take(&mut st.retired);
        let release = retired.iter().map(|r| Arc::clone(&r.server)).collect();
        // 並びを先に手放す（渡す複製が最後の持ち主 = drop は渡した先で起きる。`prune_locked` と同じ順）
        drop(retired);
        self.release_servers(release);
    }
}

#[cfg(test)]
#[path = "remote_accept_tests.rs"]
mod tests;
