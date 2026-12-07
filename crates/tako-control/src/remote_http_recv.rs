//! remote daemon の受信の期限（#3068）
//!
//! ## 何が起きていたのか
//!
//! daemon（`tako remote serve`）は tiny_http 0.12.0 で待ち受ける。tiny_http は受け入れた接続ごとに fd を 2 本
//! （`RefinedTcpStream::new` の `try_clone`）と接続ごとのスレッド（`util/task_pool.rs`。本数の上限なし）を使い、
//! 要求のヘッダを**期限なしで**読む（`client.rs` の `read_next_line`）。接続を張ったまま要求を送らない相手
//! （壊れたクライアント・途中で止まった中継）が居ると、相手が閉じるまで fd とスレッドが戻らず、fd 表がそれで
//! 埋まった（#3060 の実経路 `scripts/test-remote-accept-error-3060.sh` で観測）。要求の頭の後の本文も期限なしで
//! 読むので、本文を止めた添付（`POST /api/upload`）は HTTP ワーカーを止め続け、ワーカーが要求を捨てるときの
//! 残りの本文の読み（tiny_http の `EqualReader` の drop）も同じく戻らなかった。
//!
//! ## いまの形
//!
//! 受信の期限は [`HTTP_RECV_STALL`]（= 送信の期限 `remote_http_send::HTTP_SEND_STALL` と同じ 30 秒）。
//! tiny_http は受け入れた接続を外から渡す口を持たないので、当て方は 3 つに分かれる:
//!
//! - **要求の頭が届くまで（unix のループバック TCP）**: 受け入れた接続の見張り（[`ConnWatch`] + [`spawn_watch`]）が
//!   開いている fd から受け入れた接続を列挙し（境界 B4 `local_endpoint::accepted_conns`）、**最初の要求の頭が
//!   期限のうちに届かない**接続と、**前の要求を捌き終えてから期限のあいだ次の要求の頭が届かない**接続
//!   （keep-alive で黙った相手）を `shutdown` で畳む（境界 B4 `CloseSlot`。fd 表が満杯でも畳めるよう、
//!   取っておいた fd へ `dup2` してから畳む）。tiny_http の接続ごとのスレッドは EOF を見て抜け、fd 2 本と
//!   スレッドが戻る。**期限は 1 回の読みではなく要求の頭全体**に掛かるので、ヘッダを 1 バイトずつ送り続ける
//!   相手も期限で畳む。要求を捌いている間（[`ConnWatch::begin`]）と、upgrade した `/ws`（[`ConnWatch::hold_ws`]）は
//!   見張りの外（`/ws` は何も送らない購読が正しい形 = #3047 が送り出しの合間に自分で受信を読む）。
//!   macOS は待ち受けに当てた期限を受け入れた接続が受け継がない（#3047 の実測）ので、この見張りが要る
//! - **要求の頭の後（unix のループバック TCP）**: `remote_http_send::serve` が要求の頭で引き当てたソケットへ
//!   送信の期限と一緒に受信の期限を当てる（`SendConfig::recv_stall`）。本文の読み・要求を捨てるときの残りの
//!   本文の読み・同じ接続の次の要求のヘッダの読みが期限で戻る（1 回の読みごとの期限 = ゆっくりでも送り続ける
//!   相手は切らない）
//! - **Windows**: 待ち受けに受信の期限（SO_RCVTIMEO）を当てて受け入れた接続へ受け継がせる（境界 B4 `bind`。
//!   #3047 の送信の期限と同じ形）。ハンドルを列挙する口が無いので見張りは無く、期限は 1 回の読みごとに効く
//!   （ヘッダを少しずつ送り続ける相手は畳めない = 既知の制約）。UDS（`TAKO_REMOTE_ENDPOINT=unix`）は相手の名前が
//!   無く引き当てられない（#3047 / #3056 と同じ既知の制約）
//!
//! 添付の受け口（`remote.rs` の `handle_upload`）は本文の読みを [`read_upload_body`] で行い、読みの誤りを
//! 本文の終わりにしない（期限は 408・ほかは 400 で理由つき）・Content-Length と読んだ量を突き合わせる・
//! 上限を 1 バイト超えたら 413 で断る。
//!
//! A/B（`TAKO_3068_LEGACY=1`）は修正前の形 = 受信の期限を当てない・見張らない・添付の読みは修正前のまま。
//! 期限の注入（`TAKO_3068_RECV_STALL_MS`）と A/B の env は検証プロセスの門
//! （`tako_core::paths::is_verification_process`）の内側でだけ読む。
//! 番犬は `tests/issue3068_daemon_recv_stall_watchdog.rs`。

use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::platform::local_endpoint::{self, Endpoint};

/// #3068 の A/B の env（`1` = 修正前の形 = 受信の期限を当てない）
pub const ISSUE3068_LEGACY_ENV: &str = "TAKO_3068_LEGACY";

/// 受信の期限を縮める注入（ミリ秒。実経路の検証で 30 秒を待たないため）。検証プロセスの外では読まない
pub const RECV_STALL_ENV: &str = "TAKO_3068_RECV_STALL_MS";

/// 受信の期限。
///
/// - 要求の頭（見張り）: 受け入れてから / 前の要求を捌き終えてから、**次の要求の頭が届き終えるまで**の上限
/// - 要求の頭の後（ソケットの SO_RCVTIMEO）: **受信が 1 バイトも進まない時間**の上限
///
/// 30 秒の根拠は送信の期限（`remote_ws_feed::WS_WRITE_STALL`）と同じ: 電波の切り替えで TCP が再送を待つ間
/// （再送の間隔は 1, 2, 4, 8, 16 秒と倍になり、5 回で約 31 秒）より短く切らない。daemon の相手は同じ機械の
/// 中継（tailscale serve）で、要求の頭はスマホから届き次第まとめて流れてくるので、30 秒届かない頭は止まっている。
/// PWA の添付は 60 秒で自分から打ち切る（`AbortSignal.timeout(60000)`）ので、その前に理由つきで返せる
pub const HTTP_RECV_STALL: Duration = crate::remote_http_send::HTTP_SEND_STALL;

/// 見張りの見回りの間隔の上限（期限を過ぎてから畳むまでの遅れはこれ以内）
const TICK_MAX: Duration = Duration::from_secs(1);

/// 見張りの見回りの間隔の下限（注入で期限を縮めたときも fd の列挙を回しすぎない）
const TICK_MIN: Duration = Duration::from_millis(50);

/// #3068 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3068_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3068_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// 注入された期限（検証プロセスで [`RECV_STALL_ENV`] に正の整数があるときだけ）
fn injected_stall() -> Option<Duration> {
    if !tako_core::paths::is_verification_process() {
        return None;
    }
    let ms: u64 = std::env::var(RECV_STALL_ENV).ok()?.trim().parse().ok()?;
    (ms > 0).then_some(Duration::from_millis(ms))
}

/// 受信の期限の形（A/B の腕ごとの値）。本番は [`RecvConfig::current`]、テストは [`RecvConfig::for_arm`] で作る
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecvConfig {
    /// 修正前の形か（A/B の旧アーム = 受信の期限を当てない・見張らない）
    pub legacy: bool,
    /// 受信の期限
    pub stall: Duration,
}

impl RecvConfig {
    /// 今のプロセスの形（A/B の門と注入を引く。daemon は起動時に 1 回だけ呼ぶ）
    pub fn current() -> Self {
        Self::for_arm(
            issue3068_legacy(),
            injected_stall().unwrap_or(HTTP_RECV_STALL),
        )
    }

    /// 腕と期限を指定して作る
    pub fn for_arm(legacy: bool, stall: Duration) -> Self {
        Self { legacy, stall }
    }

    /// 要求の頭で受け入れた接続へ当てる受信の期限（`remote_http_send::SendConfig::with_recv_stall` へ渡す）。
    /// 旧アームは当てない（= 修正前）
    pub fn request_stall(&self) -> Option<Duration> {
        (!self.legacy).then_some(self.stall)
    }

    /// 見張りの見回りの間隔（期限の 1/8。[`TICK_MIN`]〜[`TICK_MAX`]）
    pub fn tick(&self) -> Duration {
        (self.stall / 8).clamp(TICK_MIN, TICK_MAX)
    }
}

/// 待ち受けへ当てる受信の期限（当てるのは Windows だけ = `platform::local_endpoint::bind`）。旧アームは当てない
pub fn listener_recv_stall() -> Option<Duration> {
    RecvConfig::current().request_stall()
}

/// 受信の期限切れか（unix の `SO_RCVTIMEO` は EAGAIN = `WouldBlock`、Windows は WSAETIMEDOUT = `TimedOut`）
pub fn is_recv_stall(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

// ---- 受け入れた接続の見張り（unix のループバック TCP）---------------------------------------------

/// 見張っている接続 1 本の状態（相手の名前ごと）
#[derive(Debug, Clone)]
struct Entry {
    /// 期限を数え始めた時刻（見つけた時刻・最後に要求を捌き終えた時刻・`/ws` が終わった時刻）
    since: Instant,
    /// いま捌いている要求の数（0 でなければ見張りの外）
    busy: u32,
    /// upgrade した `/ws` の数（0 でなければ見張りの外）
    ws: u32,
    /// 捌き終えた要求の数（0 = 最初の要求の頭がまだ届いていない）
    served: u64,
}

impl Entry {
    fn new(now: Instant) -> Self {
        Self {
            since: now,
            busy: 0,
            ws: 0,
            served: 0,
        }
    }
}

/// 期限を過ぎた接続がどこで止まっていたか（audit.log の数え分け）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    /// 最初の要求の頭が届かない（受け入れてから何も届かない・ヘッダの途中で止まった）
    FirstHead,
    /// 前の要求を捌き終えてから次の要求の頭が届かない（keep-alive で黙った相手）
    NextHead,
}

/// 期限を過ぎて畳む接続
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Victim {
    pub peer: SocketAddr,
    pub waiting: Waiting,
}

/// 受け入れた接続の見張り（#3068。説明はモジュールの頭）。
///
/// 相手の名前（`127.0.0.1:<相手のポート>`）ごとに「いつから要求の頭を待っているか」を持つ。
/// HTTP ワーカーは要求の頭を受けたら [`Self::begin`]、`/ws` は upgrade の前に [`Self::hold_ws`] で印を付け、
/// 見張りのスレッドは [`Self::sweep`] で期限を過ぎた接続を選ぶ
pub struct ConnWatch {
    /// 見張る待ち受けの自分側の名前（unix のループバック TCP・新しい腕のときだけ。None = 見張らない）
    local: Option<SocketAddr>,
    stall: Duration,
    tick: Duration,
    table: Mutex<HashMap<SocketAddr, Entry>>,
}

impl ConnWatch {
    /// 待ち受け `endpoint` の見張りを作る。見張れない形（旧アーム・UDS・受け入れた接続を列挙できない OS）は
    /// 何もしない見張りになる（[`Self::begin`] / [`Self::hold_ws`] は印を付けず、[`spawn_watch`] は立てない）
    pub fn new(endpoint: &Endpoint, cfg: &RecvConfig) -> Arc<Self> {
        let local = match endpoint {
            Endpoint::Loopback(port) if !cfg.legacy && local_endpoint::can_list_accepted() => {
                Some(SocketAddr::from((Ipv4Addr::LOCALHOST, *port)))
            }
            _ => None,
        };
        Self::with_local(local, cfg)
    }

    /// 見張る名前を直に指定して作る（テストが待ち受けの名前を渡す）
    fn with_local(local: Option<SocketAddr>, cfg: &RecvConfig) -> Arc<Self> {
        Arc::new(Self {
            local,
            stall: cfg.stall,
            tick: cfg.tick(),
            table: Mutex::new(HashMap::new()),
        })
    }

    /// 見張っているか（見張りのスレッドを立てる形か）
    pub fn watching(&self) -> bool {
        self.local.is_some()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<SocketAddr, Entry>> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 要求の頭を受けた（捌き終えるまで見張りの外。返した印を落とした時刻から次の要求の頭の期限を数え直す）
    pub fn begin(self: &Arc<Self>, peer: Option<SocketAddr>) -> Busy {
        let peer = peer.filter(|_| self.watching());
        if let Some(p) = peer {
            let now = Instant::now();
            let mut t = self.lock();
            let e = t.entry(p).or_insert_with(|| Entry::new(now));
            e.busy += 1;
        }
        Busy {
            watch: peer.map(|p| (self.clone(), p)),
        }
    }

    /// upgrade する `/ws`（購読が続く間は見張りの外。返した印を `/ws` の送り出しが終わるまで持つ）
    pub fn hold_ws(self: &Arc<Self>, peer: Option<SocketAddr>) -> WsHold {
        let peer = peer.filter(|_| self.watching());
        if let Some(p) = peer {
            let now = Instant::now();
            let mut t = self.lock();
            let e = t.entry(p).or_insert_with(|| Entry::new(now));
            e.ws += 1;
        }
        WsHold {
            watch: peer.map(|p| (self.clone(), p)),
        }
    }

    /// 1 回の見回り: いま開いている受け入れた接続（`live` = 相手の名前）を突き合わせ、期限を過ぎた接続を選ぶ。
    /// 選んだ接続は表から外す（畳んだ後もまだ開いていれば、次の見回りで見つけ直して数え直す）
    pub fn sweep(&self, now: Instant, live: &[SocketAddr]) -> Vec<Victim> {
        let live: HashSet<SocketAddr> = live.iter().copied().collect();
        let mut t = self.lock();
        // 新しく見つけた接続は今から数える（受け入れた時刻は見回りの間隔のぶん前 = 期限が短くなることはない）
        for p in &live {
            t.entry(*p).or_insert_with(|| Entry::new(now));
        }
        // 閉じた接続を忘れる（捌いている最中・購読中の印は、印を落としたときに外す）
        t.retain(|p, e| live.contains(p) || e.busy > 0 || e.ws > 0);
        let victims: Vec<Victim> = t
            .iter()
            .filter(|(p, e)| {
                live.contains(*p)
                    && e.busy == 0
                    && e.ws == 0
                    && now.saturating_duration_since(e.since) >= self.stall
            })
            .map(|(p, e)| Victim {
                peer: *p,
                waiting: if e.served == 0 {
                    Waiting::FirstHead
                } else {
                    Waiting::NextHead
                },
            })
            .collect();
        for v in &victims {
            t.remove(&v.peer);
        }
        victims
    }

    /// 印を落とした（`busy` / `ws` を 1 減らし、期限を今から数え直す）
    fn release(&self, peer: SocketAddr, served: bool) {
        let mut t = self.lock();
        if let Some(e) = t.get_mut(&peer) {
            if served {
                e.busy = e.busy.saturating_sub(1);
                e.served += 1;
            } else {
                e.ws = e.ws.saturating_sub(1);
            }
            e.since = Instant::now();
        }
    }
}

/// 要求を捌いている間の印（[`ConnWatch::begin`]）。落とすと次の要求の頭の期限を数え始める
pub struct Busy {
    watch: Option<(Arc<ConnWatch>, SocketAddr)>,
}

impl Drop for Busy {
    fn drop(&mut self) {
        if let Some((w, p)) = self.watch.take() {
            w.release(p, true);
        }
    }
}

/// upgrade した `/ws` の間の印（[`ConnWatch::hold_ws`]）。`/ws` の送り出しが終わったら落とす
pub struct WsHold {
    watch: Option<(Arc<ConnWatch>, SocketAddr)>,
}

impl Drop for WsHold {
    fn drop(&mut self) {
        if let Some((w, p)) = self.watch.take() {
            w.release(p, false);
        }
    }
}

/// 1 回の見回りで畳んだ数（audit.log の 1 行）
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Reaped {
    /// 最初の要求の頭が届かずに畳んだ
    pub first_head: usize,
    /// keep-alive で次の要求の頭が届かずに畳んだ
    pub next_head: usize,
    /// 畳もうとして畳めなかった（見回りの後に相手が閉じた・番号が別のものに使い回された等）
    pub failed: usize,
    /// 見回りの時点で開いていた受け入れた接続の数
    pub open: usize,
}

impl Reaped {
    /// audit.log の `http_recv_stall` の行（相手の名前・パス・トークンは載せない）
    pub fn record(&self, stall: Duration) -> Value {
        json!({
            "phase": "head",
            "closed": self.first_head + self.next_head,
            "first_head": self.first_head,
            "next_head": self.next_head,
            "failed": self.failed,
            "open": self.open,
            "stall_ms": u64::try_from(stall.as_millis()).unwrap_or(u64::MAX),
        })
    }
}

/// 1 回の見回り（列挙 → 選ぶ → 畳む）。畳んだものが無ければ None
fn sweep_once(
    watch: &ConnWatch,
    local: SocketAddr,
    slot: Option<&local_endpoint::CloseSlot>,
) -> Option<Reaped> {
    // tiny_http は 1 接続に fd を 2 本（同じ 4 つ組）持つので、接続は相手の名前で数える
    let conns = local_endpoint::accepted_conns(local);
    let peers: Vec<SocketAddr> = conns
        .iter()
        .map(local_endpoint::AcceptedConn::peer)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let victims = watch.sweep(Instant::now(), &peers);
    if victims.is_empty() {
        return None;
    }
    let mut reaped = Reaped {
        open: peers.len(),
        ..Reaped::default()
    };
    for v in &victims {
        let closed = conns
            .iter()
            .find(|c| c.peer() == v.peer)
            .is_some_and(|c| local_endpoint::shutdown_accepted(c, local, slot).is_ok());
        match (closed, v.waiting) {
            (true, Waiting::FirstHead) => reaped.first_head += 1,
            (true, Waiting::NextHead) => reaped.next_head += 1,
            (false, _) => reaped.failed += 1,
        }
    }
    Some(reaped)
}

/// 見張りのスレッドを立てる（見張れない形なら立てずに false）。`shutdown` が立つまで回り、畳んだ回だけ
/// `audit` へ `http_recv_stall` の 1 行を渡す（daemon は fd 表が満杯でも書けるよう監督の予備の fd を手放して書く）
pub fn spawn_watch(
    watch: Arc<ConnWatch>,
    shutdown: Arc<AtomicBool>,
    audit: impl Fn(&str, Value) + Send + 'static,
) -> bool {
    let Some(local) = watch.local else {
        return false;
    };
    std::thread::Builder::new()
        .name("remote-http-recv-watch".into())
        .spawn(move || {
            // fd 表が満杯でも畳めるよう、取っておいた fd へ複製してから畳む（取れなければ空き fd へ複製する形）
            let slot = local_endpoint::CloseSlot::new().ok();
            while !shutdown.load(Ordering::Relaxed) {
                std::thread::sleep(watch.tick);
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(reaped) = sweep_once(&watch, local, slot.as_ref()) {
                    audit("http_recv_stall", reaped.record(watch.stall));
                }
            }
        })
        .is_ok()
}

// ---- 添付の本文の読み（`POST /api/upload`）-----------------------------------------------------

/// 添付の本文を読めなかった理由（`remote.rs` の `handle_upload` が状態コードと断りへ写す）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadBodyError {
    /// 上限を超えた（413）
    TooLarge,
    /// Content-Length より手前で本文が終わった（400。相手が途中で閉じた）
    Incomplete { expected: u64, received: u64 },
    /// 受信の期限のあいだ本文が 1 バイトも届かなかった（408）
    Stalled { received: u64 },
    /// 本文の読みが失敗した（400。OS の誤りの文）
    Read { received: u64, error: String },
}

impl UploadBodyError {
    /// HTTP の状態コード
    pub fn status(&self) -> u16 {
        match self {
            Self::TooLarge => 413,
            Self::Stalled { .. } => 408,
            Self::Incomplete { .. } | Self::Read { .. } => 400,
        }
    }
}

/// 添付の本文を上限 `max` バイトまで読む（`declared` = Content-Length。無い・読めないなら None）。
///
/// - 上限は `max + 1` バイトまで読んで判定する（`max` ちょうどは受け、1 バイト超えたら [`UploadBodyError::TooLarge`]）
/// - 読みの誤りを本文の終わりにしない: 受信の期限切れは [`UploadBodyError::Stalled`]、ほかは [`UploadBodyError::Read`]
///   （`Interrupted` は読み直す）
/// - Content-Length があれば、読んだ量が一致しなければ [`UploadBodyError::Incomplete`]
///
/// `legacy` は修正前の形（A/B の旧アーム）= `max` バイトで読みを打ち切る（上限の判定が真にならない）・
/// 読みの誤りを本文の終わりとして扱う・Content-Length と突き合わせない
pub fn read_upload_body(
    reader: &mut dyn Read,
    declared: Option<u64>,
    max: u64,
    legacy: bool,
) -> Result<Vec<u8>, UploadBodyError> {
    if legacy {
        return read_upload_body_legacy(reader, max);
    }
    let mut body = Vec::new();
    let mut buf = [0u8; 8192];
    let mut limited = reader.take(max.saturating_add(1));
    loop {
        match limited.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                body.extend_from_slice(&buf[..n]);
                if body.len() as u64 > max {
                    return Err(UploadBodyError::TooLarge);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                let received = body.len() as u64;
                return Err(if is_recv_stall(&e) {
                    UploadBodyError::Stalled { received }
                } else {
                    UploadBodyError::Read {
                        received,
                        error: e.to_string(),
                    }
                });
            }
        }
    }
    if let Some(expected) = declared {
        let received = body.len() as u64;
        if received != expected {
            return Err(UploadBodyError::Incomplete { expected, received });
        }
    }
    Ok(body)
}

/// 修正前の添付の本文の読み（#3068 の A/B の旧アームだけが使う）: `take(max)` で読むので `body.len() > max` は
/// 真にならない・読みの誤りを本文の終わりとして扱う・Content-Length と突き合わせない
fn read_upload_body_legacy(reader: &mut dyn Read, max: u64) -> Result<Vec<u8>, UploadBodyError> {
    let mut body = Vec::new();
    let mut buf = [0u8; 8192];
    let mut limited = reader.take(max);
    loop {
        match limited.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                body.extend_from_slice(&buf[..n]);
                if body.len() as u64 > max {
                    return Err(UploadBodyError::TooLarge);
                }
            }
            Err(_) => break,
        }
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(stall_ms: u64) -> RecvConfig {
        RecvConfig::for_arm(false, Duration::from_millis(stall_ms))
    }

    fn peer(port: u16) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, port))
    }

    fn local() -> Option<SocketAddr> {
        Some(peer(40000))
    }

    #[test]
    fn issue3068_期限は送信の期限と同じ30秒() {
        assert_eq!(HTTP_RECV_STALL, Duration::from_secs(30));
        assert_eq!(HTTP_RECV_STALL, crate::remote_http_send::HTTP_SEND_STALL);
        let c = RecvConfig::for_arm(false, Duration::from_millis(250));
        assert_eq!(c.request_stall(), Some(Duration::from_millis(250)));
        assert_eq!(c.tick(), TICK_MIN, "期限が短いときの見回りは下限");
        assert_eq!(RecvConfig::for_arm(false, HTTP_RECV_STALL).tick(), TICK_MAX);
        assert_eq!(
            RecvConfig::for_arm(true, HTTP_RECV_STALL).request_stall(),
            None,
            "旧アームは当てない"
        );
    }

    #[test]
    fn issue3068_受信の期限切れの種類だけを拾う() {
        assert!(is_recv_stall(&io::Error::from(io::ErrorKind::WouldBlock)));
        assert!(is_recv_stall(&io::Error::from(io::ErrorKind::TimedOut)));
        for kind in [
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::UnexpectedEof,
            io::ErrorKind::Other,
        ] {
            assert!(!is_recv_stall(&io::Error::from(kind)), "{kind:?}");
        }
    }

    #[test]
    fn issue3068_要求の頭が届かないまま期限を過ぎた接続を選ぶ() {
        let w = ConnWatch::with_local(local(), &cfg(1000));
        let t0 = Instant::now();
        assert!(
            w.sweep(t0, &[peer(1), peer(2)]).is_empty(),
            "見つけた時点では数え始めるだけ"
        );
        assert!(w
            .sweep(t0 + Duration::from_millis(999), &[peer(1), peer(2)])
            .is_empty());
        let v = w.sweep(t0 + Duration::from_millis(1000), &[peer(1), peer(2)]);
        let mut got: Vec<_> = v.iter().map(|v| (v.peer, v.waiting)).collect();
        got.sort_by_key(|(p, _)| p.port());
        assert_eq!(
            got,
            vec![(peer(1), Waiting::FirstHead), (peer(2), Waiting::FirstHead)]
        );
        // 選んだ接続は表から外れる。まだ開いていれば見つけ直して数え直す（すぐには選ばない）
        assert!(w
            .sweep(t0 + Duration::from_millis(1001), &[peer(1)])
            .is_empty());
    }

    #[test]
    fn issue3068_捌いている間とws_の購読は見張りの外() {
        let w = ConnWatch::with_local(local(), &cfg(1000));
        let t0 = Instant::now();
        w.sweep(t0, &[peer(1), peer(2)]);
        let busy = w.begin(Some(peer(1)));
        let ws = w.hold_ws(Some(peer(2)));
        let late = t0 + Duration::from_secs(60);
        assert!(
            w.sweep(late, &[peer(1), peer(2)]).is_empty(),
            "捌いている要求と /ws は期限を過ぎても畳まない"
        );
        drop(busy);
        drop(ws);
        // 印を落とした時刻から数え直す（捌き終えた直後には畳まない）
        assert!(w.sweep(Instant::now(), &[peer(1), peer(2)]).is_empty());
        let v = w.sweep(
            Instant::now() + Duration::from_millis(1000),
            &[peer(1), peer(2)],
        );
        let mut got: Vec<_> = v.iter().map(|v| (v.peer, v.waiting)).collect();
        got.sort_by_key(|(p, _)| p.port());
        assert_eq!(
            got,
            vec![(peer(1), Waiting::NextHead), (peer(2), Waiting::FirstHead)],
            "要求を捌いた接続は keep-alive で黙った相手・/ws は要求を捌いた数に入らない"
        );
    }

    #[test]
    fn issue3068_閉じた接続は忘れる_印のある間は残す() {
        let w = ConnWatch::with_local(local(), &cfg(1000));
        let t0 = Instant::now();
        w.sweep(t0, &[peer(1), peer(2)]);
        let busy = w.begin(Some(peer(2)));
        w.sweep(t0, &[]);
        assert_eq!(
            w.lock().len(),
            1,
            "閉じた接続は忘れ、捌いている最中の印は残す"
        );
        drop(busy);
        w.sweep(t0, &[]);
        assert!(w.lock().is_empty());
    }

    #[test]
    fn issue3068_見張らない形は印を付けない() {
        let w = ConnWatch::with_local(None, &cfg(1000));
        assert!(!w.watching());
        let _busy = w.begin(Some(peer(1)));
        let _ws = w.hold_ws(Some(peer(2)));
        assert!(w.lock().is_empty());
        // 旧アーム・UDS は見張らない
        let legacy = RecvConfig::for_arm(true, HTTP_RECV_STALL);
        assert!(!ConnWatch::new(&Endpoint::Loopback(40000), &legacy).watching());
        let uds = Endpoint::Unix(std::path::PathBuf::from("/tmp/x.sock"));
        assert!(!ConnWatch::new(&uds, &cfg(1000)).watching());
        assert_eq!(
            ConnWatch::new(&Endpoint::Loopback(40000), &cfg(1000)).watching(),
            local_endpoint::can_list_accepted(),
            "ループバックは受け入れた接続を列挙できる OS でだけ見張る"
        );
    }

    #[test]
    fn issue3068_記録は数だけで相手の名前を載せない() {
        let r = Reaped {
            first_head: 2,
            next_head: 1,
            failed: 0,
            open: 5,
        };
        let v = r.record(Duration::from_millis(3000));
        assert_eq!(v["closed"], 3);
        assert_eq!(v["phase"], "head");
        assert_eq!(v["stall_ms"], 3000);
        assert!(!v.to_string().contains("127.0.0.1"));
    }

    /// 決まった量を返した後で決まった誤りを返す読み手
    struct Then {
        data: std::io::Cursor<Vec<u8>>,
        err: Option<io::ErrorKind>,
    }

    impl Read for Then {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.data.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            match self.err.take() {
                Some(kind) => Err(io::Error::new(kind, "注入")),
                None => Ok(0),
            }
        }
    }

    fn then(bytes: &[u8], err: Option<io::ErrorKind>) -> Then {
        Then {
            data: std::io::Cursor::new(bytes.to_vec()),
            err,
        }
    }

    #[test]
    fn issue3068_読みの期限切れは408で本文の終わりにしない() {
        let mut r = then(b"--b\r\nhead", Some(io::ErrorKind::WouldBlock));
        let got = read_upload_body(&mut r, None, 100, false);
        assert_eq!(got, Err(UploadBodyError::Stalled { received: 9 }));
        assert_eq!(got.unwrap_err().status(), 408);
        // Windows の期限切れ（TimedOut）も同じ
        let mut r = then(b"x", Some(io::ErrorKind::TimedOut));
        assert_eq!(
            read_upload_body(&mut r, None, 100, false),
            Err(UploadBodyError::Stalled { received: 1 })
        );
        // 修正前の形は誤りを本文の終わりにして、途中までの本文を返していた
        let mut r = then(b"--b\r\nhead", Some(io::ErrorKind::WouldBlock));
        assert_eq!(
            read_upload_body(&mut r, None, 100, true),
            Ok(b"--b\r\nhead".to_vec())
        );
    }

    #[test]
    fn issue3068_ほかの読みの誤りは400で理由を返す() {
        let mut r = then(b"abc", Some(io::ErrorKind::ConnectionReset));
        match read_upload_body(&mut r, Some(10), 100, false) {
            Err(e @ UploadBodyError::Read { received: 3, .. }) => assert_eq!(e.status(), 400),
            other => panic!("{other:?}"),
        }
        // Interrupted は読み直す
        let mut r = then(b"", Some(io::ErrorKind::Interrupted));
        assert_eq!(read_upload_body(&mut r, None, 100, false), Ok(Vec::new()));
    }

    #[test]
    fn issue3068_content_lengthと読んだ量が食い違えば400() {
        let mut r = then(b"12345", None);
        let got = read_upload_body(&mut r, Some(8), 100, false);
        assert_eq!(
            got,
            Err(UploadBodyError::Incomplete {
                expected: 8,
                received: 5
            })
        );
        assert_eq!(got.unwrap_err().status(), 400);
        let mut r = then(b"12345", None);
        assert_eq!(
            read_upload_body(&mut r, Some(5), 100, false),
            Ok(b"12345".to_vec())
        );
        // 修正前の形は突き合わせない
        let mut r = then(b"12345", None);
        assert_eq!(
            read_upload_body(&mut r, Some(8), 100, true),
            Ok(b"12345".to_vec())
        );
    }

    #[test]
    fn issue3068_上限ちょうどは受けて1バイト超えは413() {
        let max = 16u64;
        let exact = vec![b'a'; max as usize];
        let mut r = then(&exact, None);
        assert_eq!(
            read_upload_body(&mut r, None, max, false),
            Ok(exact.clone())
        );
        let over = vec![b'a'; max as usize + 1];
        let mut r = then(&over, None);
        let got = read_upload_body(&mut r, None, max, false);
        assert_eq!(got, Err(UploadBodyError::TooLarge));
        assert_eq!(got.unwrap_err().status(), 413);
        // 修正前の形は上限で読みを打ち切るので、超えた本文の頭を上限ぶんだけ受けてしまう
        let mut r = then(&over, None);
        assert_eq!(read_upload_body(&mut r, None, max, true), Ok(exact));
    }

    #[test]
    fn issue3068_注入と_ab_は検証プロセスの中でだけ読む() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue3068_注入と_ab_は検証プロセスの中でだけ読む)
        {
            return;
        }
        assert!(tako_core::paths::is_verification_process());
        std::env::remove_var(ISSUE3068_LEGACY_ENV);
        std::env::remove_var(RECV_STALL_ENV);
        let c = RecvConfig::current();
        assert!(!c.legacy);
        assert_eq!(c.stall, HTTP_RECV_STALL);
        assert_eq!(listener_recv_stall(), Some(HTTP_RECV_STALL));

        std::env::set_var(ISSUE3068_LEGACY_ENV, "1");
        std::env::set_var(RECV_STALL_ENV, "1500");
        let c = RecvConfig::current();
        assert!(c.legacy);
        assert_eq!(c.stall, Duration::from_millis(1500));
        assert_eq!(
            listener_recv_stall(),
            None,
            "旧アームは待ち受けにも当てない"
        );

        // 解釈できない・0 の注入は既定へ倒す（期限を外す口にしない）
        std::env::remove_var(ISSUE3068_LEGACY_ENV);
        for bad in ["0", "", "abc", "-5"] {
            std::env::set_var(RECV_STALL_ENV, bad);
            assert_eq!(RecvConfig::current().stall, HTTP_RECV_STALL, "{bad:?}");
        }
    }
}
