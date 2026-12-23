//! remote daemon のターミナル配信（`/ws`）の購読キューと送り出し（#3047）
//!
//! ## 何が起きていたのか
//!
//! `/ws` はペインごとの broadcaster（`remote::PaneBroadcaster`）が 250ms ごとに画面を採り、
//! 購読者ごとのキューへ積み、接続ごとの送り出しのスレッドが WebSocket へ書く。修正前は
//!
//! - 購読ごとのキューが**上限の無い** `mpsc::channel` だった
//! - 送り出しは**書き込みの期限なし**で `ws.send` し、**相手から一度も読まなかった**（Close / Ping を処理しない）
//! - 同じ端末のつなぎ直し（PWA は閉じると 3 秒でつなぎ直す）でも前の購読を外さなかった
//!
//! ので、スマホの受け取りが詰まると `ws.send` が戻らないまま採取のループが画面を積み続け、
//! daemon のメモリが際限なく増え、つなぎ直しのたびに購読とスレッドが重なった。
//!
//! ## いまの形
//!
//! - **キューは上限つき**（[`FEED_QUEUE_CAP`] 通）。溢れたら積んであった分を捨てて「init 待ち」にし、
//!   その購読へは差分（update）を積まない。broadcaster は次の採取で新しい init をその購読へだけ送る
//!   （ターミナル配信は最新の画面があればよい = 差分の取りこぼしは init で取り戻す）
//! - **書き込みの期限**は [`WS_WRITE_STALL`]（送信が 1 バイトも進まない時間の上限）。期限で抜けたら
//!   送り出しを終え、受け取り口を落として購読を外す。当て方は 2 通り（[`forward`]）:
//!   - unix のループバック TCP: upgrade 後のソケットを接続の 4 つ組から引き当て
//!     （`platform::local_endpoint::adopt_upgraded_socket`）、そのソケットに送信の期限を当てる
//!   - 引き当てられない（Windows・UDS）: 書き手を別スレッドへ出し、書けたバイト数が期限のあいだ進まなければ
//!     見切る。Windows は待ち受けに当てた送信の期限を受け入れた接続が受け継ぐので、詰まった書き手も OS の
//!     期限で戻る（macOS は受け継がない = 実測。だから unix は引き当てる）
//! - **受信を読む**: 引き当てたソケット（unix のループバック TCP）は受信の待ちを [`WS_READ_SLICE`] に縮め、
//!   送り出しの合間に読む。Close で抜け、Ping には tungstenite が Pong を返す。**Windows は upgrade 後の
//!   ソケットを安全に引き当てる口が無い**ので受信は読まない（相手が閉じたことは次の書き込みの失敗で知る）
//! - **つなぎ直しは前の購読を外す**: 同じ端末・同じペイン・同じ `client`（PWA のタブごとの印）の購読が
//!   来たら、前の購読を外す（前の送り出しはすぐ抜けて接続を閉じる）
//!
//! A/B（`TAKO_3047_LEGACY=1`）は修正前の形 = 上限の無いキュー・つなぎ直しで外さない・期限を当てない・
//! 受信を読まない。env は検証プロセスの門（`tako_core::paths::is_verification_process`）の内側でだけ読む。
//! 番犬は `tests/issue3047_ws_feed_bound_watchdog.rs`。
//!
//! ## 動いている broadcaster へ後から来た購読（#3074）
//!
//! 修正前の broadcaster は**最後に作った init**（何十分も前でありうる）を覚えておき、後から来た購読
//! （2 台目の端末・別のタブ・つなぎ直し）へそれをそのまま積んでいた。その後は差分しか送らないので、
//! その購読には最後の init より後に履歴へ押し出された行が永久に抜け、ペインが静かな間は古い画面のままだった。
//! いまは、init を 1 度でも配った broadcaster へ来た購読を**溢れた購読と同じ「init 待ち」**で始める
//! （[`FeedTx::await_init`]）。broadcaster は次の採取の回（250ms 以内）に履歴入りで 1 回だけ採り、
//! ほかの購読への差分とその購読への新しい init を同じ採取から組む（溢れた購読の resync と同じ 1 実装）。
//! A/B（`TAKO_3074_LEGACY=1`・[`issue3074_legacy`]）は修正前の形 = 最後の init を覚えて積む。
//! 番犬は `tests/issue3074_ws_subscribe_fresh_init_watchdog.rs`。

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::platform::local_endpoint::AdoptedSocket;

/// #3047 の A/B の env（`1` = 修正前の形）
pub const ISSUE3047_LEGACY_ENV: &str = "TAKO_3047_LEGACY";

/// #3047 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3047_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3047_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// #3074 の A/B の env（`1` = 修正前の形 = 動いている broadcaster へ来た購読へ最後の init を積む）
pub const ISSUE3074_LEGACY_ENV: &str = "TAKO_3074_LEGACY";

/// #3074 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3074_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3074_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// 購読ごとのキューの上限（通数）。
///
/// broadcaster は画面が変わったときだけ 250ms ごとに最大 1 通（+ 15 秒ごとの keepalive）を積むので、
/// 16 通 = 約 4 秒ぶんの送り出しの遅れを吸う。それを超えて詰まった相手は init で取り戻す。
/// 1 通は画面 1 枚（数 KB〜十数 KB。init は履歴 2000 行入りで 100 KB を超えうる）なので、
/// 購読 1 本が持つのは最悪でも 16 通ぶん
pub const FEED_QUEUE_CAP: usize = 16;

/// 書き込みの期限 = **送信が 1 バイトも進まない時間**の上限（1 通を書き終えるまでの時間ではない）。
///
/// 30 秒の根拠:
/// - 遅いが読み続けている相手は切らない: 中継（tailscale serve）は 32 KB ずつ読んでスマホへ流すので、
///   回線が 2 KB/s あれば 16 秒に 1 回は送信が進む。期限は「その間ずっと 0 バイト」のときだけ効く
/// - 電波の切り替えで TCP が再送を待つ間（再送の間隔は 1, 2, 4, 8, 16 秒と倍になり、5 回で約 31 秒）より
///   短く切らない程度の長さにする。それより長く進まない相手はつなぎ直し（PWA は 3 秒で戻る）の方が早い
/// - 修正前の送り出しの keepalive の間隔（30 秒）と同じ桁
pub const WS_WRITE_STALL: Duration = Duration::from_secs(30);

/// 送り出しの見回りの間隔（キューを待つ上限）。相手の Close はこの間隔で拾う。
/// broadcaster の採取の間隔（250ms）より短い
pub const WS_FEED_POLL: Duration = Duration::from_millis(200);

/// 受信の 1 回の待ちの上限（読むものが無ければここで戻る）。送り出しの合間に読むので短くする
pub const WS_READ_SLICE: Duration = Duration::from_millis(1);

/// 何も送らない時間がこれを超えたら keepalive を送る（修正前の送り出しと同じ 30 秒）
pub const WS_FORWARD_KEEPALIVE: Duration = Duration::from_secs(30);

/// 1 回の見回りで読む受信の上限（相手が送り続けても送り出しを止めない）
const READ_BURST: usize = 32;

/// 相手から受け取る 1 通の大きさの上限（Close / Ping の本文は 125 バイトまで。余裕を見て 64 KiB）
const INCOMING_MAX: usize = 64 * 1024;

/// PWA のタブごとの印（`/ws?client=`）の長さの上限
const CLIENT_KEY_MAX: usize = 64;

/// 配信の形（A/B の腕ごとの値）。本番は [`FeedConfig::current`]、テストは [`FeedConfig::for_arm`] で作る
#[derive(Clone, Debug)]
pub struct FeedConfig {
    /// 修正前の形か（A/B の旧アーム）
    pub legacy: bool,
    /// 購読ごとのキューの上限（旧アームは上限なし）
    pub queue_cap: usize,
    /// 書き込みの期限（旧アームは当てない）
    pub write_stall: Duration,
    /// キューを待つ上限
    pub poll: Duration,
    /// 受信の 1 回の待ちの上限
    pub read_slice: Duration,
    /// keepalive の間隔
    pub keepalive: Duration,
}

impl FeedConfig {
    /// 今のプロセスの形（A/B の門を引く）
    pub fn current() -> Self {
        Self::for_arm(issue3047_legacy())
    }

    /// 腕を指定して作る。旧アームは修正前の送り出しと同じ形（キューを 30 秒待ち、来なければ keepalive）
    pub fn for_arm(legacy: bool) -> Self {
        Self {
            legacy,
            queue_cap: if legacy { usize::MAX } else { FEED_QUEUE_CAP },
            write_stall: WS_WRITE_STALL,
            poll: if legacy {
                WS_FORWARD_KEEPALIVE
            } else {
                WS_FEED_POLL
            },
            read_slice: WS_READ_SLICE,
            keepalive: WS_FORWARD_KEEPALIVE,
        }
    }
}

/// 待ち受けへ当てる送信の期限（当てるのは Windows だけ = `platform::local_endpoint::bind`）。
/// 旧アームは当てない（= 修正前）
pub fn listener_send_stall() -> Option<Duration> {
    (!issue3047_legacy()).then_some(WS_WRITE_STALL)
}

/// PWA のタブごとの印（`/ws?client=`）を受け付ける形か（英数字・`-`・`_` の 1〜64 文字）。
/// 受け付けない形は印なし（= 同じ端末・同じペインの印なし同士でつなぎ直しと見なす）として扱う
pub fn valid_client_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= CLIENT_KEY_MAX
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// ---- 購読キュー --------------------------------------------------------------------------------

struct FeedState {
    items: VecDeque<String>,
    /// 溢れて差分を捨てた = 次は init でなければ画面を戻せない
    awaiting_init: bool,
    /// どちらかの端が落ちた
    closed: bool,
}

struct FeedQueue {
    state: Mutex<FeedState>,
    ready: Condvar,
    cap: usize,
    /// 購読を明示して外した（revoke・つなぎ直し = [`FeedTx::cancel`]）とき、積んであった分を捨てる
    /// （新しい形 = 失効した端末へ画面を出さない）。旧アームは修正前の mpsc と同じく渡し切ってから閉じる
    discard_on_cancel: bool,
}

impl FeedQueue {
    fn lock(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 閉じる。`discard` なら積んであった分も捨てる（受け取り口はすぐ `Disconnected` を見る）
    fn close(&self, discard: bool) {
        let mut st = self.lock();
        st.closed = true;
        if discard {
            st.items.clear();
        }
        drop(st);
        self.ready.notify_all();
    }
}

/// 購読キューを作る。送り口（broadcaster が持つ）と受け取り口（送り出しのスレッドが持つ）の対
pub fn feed(cfg: &FeedConfig) -> (FeedTx, FeedRx) {
    let q = Arc::new(FeedQueue {
        state: Mutex::new(FeedState {
            items: VecDeque::new(),
            awaiting_init: false,
            closed: false,
        }),
        ready: Condvar::new(),
        cap: cfg.queue_cap.max(1),
        discard_on_cancel: !cfg.legacy,
    });
    (FeedTx { q: q.clone() }, FeedRx { q })
}

/// 積んだ結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Push {
    /// 積んだ
    Queued,
    /// init 待ちなので差分は積まなかった（init が来るまで差分は意味を持たない）
    AwaitingInit,
    /// 上限を超えた: 積んであった分を捨てて init 待ちにした（この 1 通も捨てた）
    Overflowed,
    /// 受け取り口が落ちている（購読を外してよい）
    Closed,
}

/// 購読キューの送り口。drop すると受け取り口へ「閉じた」が届く（積んであった分を渡し切ってから。
/// broadcaster の終了で最後の `error` を届けるため = 修正前の mpsc と同じ）。
/// 購読を明示して外すときは [`FeedTx::cancel`]
pub struct FeedTx {
    q: Arc<FeedQueue>,
}

impl FeedTx {
    /// 購読を外す（revoke・つなぎ直し）。新しい形は積んであった分を捨て、送り出しはすぐ抜ける
    pub fn cancel(self) {
        self.q.close(self.q.discard_on_cancel);
    }

    /// 差分（update / keepalive / error）を積む。init 待ちの間は積まない
    pub fn push(&self, msg: &str) -> Push {
        self.push_inner(msg, false)
    }

    /// init を積む（init 待ちを下ろす）
    pub fn push_init(&self, msg: &str) -> Push {
        self.push_inner(msg, true)
    }

    fn push_inner(&self, msg: &str, init: bool) -> Push {
        let mut st = self.q.lock();
        if st.closed {
            return Push::Closed;
        }
        if !init && st.awaiting_init {
            return Push::AwaitingInit;
        }
        if init {
            // init は画面を作り直す = それより前の差分は要らない
            st.items.clear();
            st.awaiting_init = false;
        } else if st.items.len() >= self.q.cap {
            // 送り出しが追いつかない: 積んであった差分は捨て、次の init で取り戻す（#3047）
            st.items.clear();
            st.awaiting_init = true;
            return Push::Overflowed;
        }
        st.items.push_back(msg.to_string());
        drop(st);
        self.q.ready.notify_one();
        Push::Queued
    }

    /// 「init 待ち」にする（#3074。動いている broadcaster へ後から来た購読を、溢れた購読と同じ形で始める）。
    /// 積んであった分は捨てる（init が来るまで差分は意味を持たない）。閉じた購読には何もしない
    pub fn await_init(&self) {
        let mut st = self.q.lock();
        if st.closed {
            return;
        }
        st.items.clear();
        st.awaiting_init = true;
    }

    /// init 待ちか（broadcaster が「この購読へ新しい init を作る」を決める）
    pub fn awaiting_init(&self) -> bool {
        let st = self.q.lock();
        st.awaiting_init && !st.closed
    }

    /// 受け取り口が落ちたか
    pub fn is_closed(&self) -> bool {
        self.q.lock().closed
    }

    /// 積んである通数（テスト・診断用）
    pub fn queued(&self) -> usize {
        self.q.lock().items.len()
    }
}

impl Drop for FeedTx {
    fn drop(&mut self) {
        self.q.close(false);
    }
}

/// 購読キューの受け取り口。drop すると送り口から「閉じた」が見える（broadcaster が購読を外す）
pub struct FeedRx {
    q: Arc<FeedQueue>,
}

impl FeedRx {
    /// 1 通を最大 `timeout` 待って受け取る。送り口が閉じたら `Disconnected`
    pub fn recv_timeout(&self, timeout: Duration) -> Result<String, RecvTimeoutError> {
        let deadline = Instant::now() + timeout;
        let mut st = self.q.lock();
        loop {
            if let Some(msg) = st.items.pop_front() {
                return Ok(msg);
            }
            if st.closed {
                return Err(RecvTimeoutError::Disconnected);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(RecvTimeoutError::Timeout);
            }
            st = self
                .q
                .ready
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

impl Drop for FeedRx {
    fn drop(&mut self) {
        // 受け取り手が居ない = 積んであった分は誰も読まないので捨てる（メモリを残さない）
        self.q.close(true);
    }
}

// ---- 送り出し ----------------------------------------------------------------------------------

/// 送り出しが終わった理由
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardEnd {
    /// 購読が外れた（revoke・つなぎ直し・broadcaster の終了）
    Unsubscribed,
    /// 相手が Close を送ってきた / 接続を閉じた
    PeerClosed,
    /// 書き込みに失敗した（期限切れを含む）
    WriteFailed,
    /// 受信が壊れていた（プロトコル違反など）
    ReadFailed,
}

/// upgrade 後のソケットへ期限を当てる。当てられれば true（受信も読める）。
/// `sock` は upgrade 後のストリームと同じソケットの複製（期限はソケットに付くので両方に効く）
fn arm_socket(sock: &TcpStream, cfg: &FeedConfig) -> bool {
    sock.set_write_timeout(Some(cfg.write_stall)).is_ok()
        && sock.set_read_timeout(Some(cfg.read_slice)).is_ok()
}

/// 購読キューから WebSocket へ送り出す（接続ごとのスレッドの本体）。
///
/// - `stream`: upgrade 後のストリーム（tiny_http が返す箱）
/// - `sock`: 同じソケットの複製（`platform::local_endpoint::adopt_upgraded_socket`。閉じ方は包みの drop = #3162）
///
/// 腕は 3 つ:
/// - 引き当てたソケットに期限を当てられた（unix のループバック TCP）: このスレッドで期限つきで書き、
///   合間に受信を読む（[`forward_inline`]）
/// - 引き当てられなかった（Windows・UDS）: 書き手を別スレッドへ出し、送信が期限のあいだ 1 バイトも
///   進まなければ見切る（[`forward_detached`]）。受信は読まない
/// - A/B の旧アーム: 修正前の形 = 期限なしで書き、受信を読まない
///
/// 抜けるときは受け取り口を落として購読を外す
pub fn forward<S: Read + Write + Send + 'static>(
    stream: S,
    sock: Option<AdoptedSocket>,
    rx: FeedRx,
    cfg: &FeedConfig,
) -> ForwardEnd {
    if cfg.legacy {
        return forward_inline(stream, None, rx, cfg);
    }
    match sock {
        Some(sock) if arm_socket(&sock, cfg) => forward_inline(stream, Some(sock), rx, cfg),
        _ => forward_detached(stream, rx, cfg),
    }
}

/// このスレッドで書く送り出し。`sock` があれば（期限を当て済み）合間に受信を読む。
/// 旧アームは `sock` = None で修正前と同じ形（期限なし・受信を読まない・30 秒ごとに keepalive）
fn forward_inline<S: Read + Write>(
    stream: S,
    sock: Option<AdoptedSocket>,
    rx: FeedRx,
    cfg: &FeedConfig,
) -> ForwardEnd {
    use tungstenite::protocol::{Role, WebSocket, WebSocketConfig};

    let can_read = sock.is_some();
    // 受信を読むなら、相手からの 1 通の大きさに上限を付ける（プッシュ専用で、来るのは Close / Ping だけ。
    // 既定の上限（64 MiB）のままだと大きなフレームを組み立てる間メモリを抱える）
    let config = can_read.then(|| {
        WebSocketConfig::default()
            .max_message_size(Some(INCOMING_MAX))
            .max_frame_size(Some(INCOMING_MAX))
    });
    let mut ws = WebSocket::from_raw_socket(stream, Role::Server, config);
    let mut last_write = Instant::now();
    let end = loop {
        if can_read {
            if let Some(end) = drain_incoming(&mut ws) {
                break end;
            }
        }
        let msg = match next_message(&rx, cfg, last_write) {
            Next::Send(msg) => msg,
            Next::Idle => continue,
            Next::Unsubscribed => break ForwardEnd::Unsubscribed,
        };
        if ws.send(tungstenite::Message::text(msg)).is_err() {
            break ForwardEnd::WriteFailed;
        }
        last_write = Instant::now();
    };
    // 受け取り口を落とす = broadcaster はこの購読を数えない（購読が外れる）
    drop(rx);
    // Close を送る（相手の Close への返事もここで出る）。期限を当てているので詰まった相手でも戻る
    let _ = ws.close(None);
    drop(ws);
    drop(sock);
    end
}

/// 書き手を別スレッドへ出す送り出し（upgrade 後のソケットを引き当てられないとき）。
///
/// 書き手には 1 通ずつ渡し、書いたバイト数（[`Counted`]）が [`FeedConfig::write_stall`] のあいだ
/// 1 バイトも進まなければ見切る: 受け取り口を落として購読を外し、このスレッドは抜ける。
/// 詰まった書き手は手元の 1 通を持ったまま、相手が落ちて書き込みが失敗するまで残る
/// （Windows は待ち受けから受け継いだ送信の期限で戻る。持つのは 1 通ぶんだけで、キューは積まれない）
fn forward_detached<S: Read + Write + Send + 'static>(
    stream: S,
    rx: FeedRx,
    cfg: &FeedConfig,
) -> ForwardEnd {
    use std::sync::atomic::AtomicU64;
    use std::sync::mpsc::sync_channel;
    use tungstenite::protocol::{Role, WebSocket};

    let written = Arc::new(AtomicU64::new(0));
    let counted = Counted {
        inner: stream,
        written: written.clone(),
    };
    // 1 通ずつ（書き手の手元に積まない）
    let (job_tx, job_rx) = sync_channel::<String>(0);
    let (done_tx, done_rx) = sync_channel::<bool>(1);
    let spawned = std::thread::Builder::new()
        .name("tako-remote-ws-writer".into())
        .spawn(move || {
            let mut ws = WebSocket::from_raw_socket(counted, Role::Server, None);
            while let Ok(msg) = job_rx.recv() {
                let ok = ws.send(tungstenite::Message::text(msg)).is_ok();
                // 送り出しが見切った後（受け手が居ない）・書けなかったら抜ける
                if done_tx.send(ok).is_err() || !ok {
                    return;
                }
            }
            // 送り出しが終えた: Close を送って閉じる
            let _ = ws.close(None);
        });
    if spawned.is_err() {
        return ForwardEnd::WriteFailed;
    }
    let mut last_write = Instant::now();
    let end = loop {
        let msg = match next_message(&rx, cfg, last_write) {
            Next::Send(msg) => msg,
            Next::Idle => continue,
            Next::Unsubscribed => break ForwardEnd::Unsubscribed,
        };
        if job_tx.send(msg).is_err() || !wait_written(&done_rx, &written, cfg.write_stall) {
            break ForwardEnd::WriteFailed;
        }
        last_write = Instant::now();
    };
    drop(rx);
    drop(job_tx);
    end
}

/// 次に送るもの
enum Next {
    Send(String),
    /// 何も来なかった（keepalive もまだ）
    Idle,
    Unsubscribed,
}

/// キューから次の 1 通を待つ。来なければ、最後に書いてから keepalive の間隔を過ぎたとき keepalive
fn next_message(rx: &FeedRx, cfg: &FeedConfig, last_write: Instant) -> Next {
    match rx.recv_timeout(cfg.poll) {
        Ok(msg) => Next::Send(msg),
        Err(RecvTimeoutError::Timeout) if last_write.elapsed() >= cfg.keepalive => {
            Next::Send(serde_json::json!({ "type": "keepalive" }).to_string())
        }
        Err(RecvTimeoutError::Timeout) => Next::Idle,
        // broadcaster の終了・revoke・つなぎ直しで購読が外れた
        Err(RecvTimeoutError::Disconnected) => Next::Unsubscribed,
    }
}

/// 書き手の「書き終えた」を待つ。書いたバイト数が `stall` のあいだ進まなければ見切って false
fn wait_written(
    done: &std::sync::mpsc::Receiver<bool>,
    written: &std::sync::atomic::AtomicU64,
    stall: Duration,
) -> bool {
    use std::sync::atomic::Ordering;
    // 進みを見る間隔（期限の 1/10・上限 1 秒）
    let tick = (stall / 10).clamp(Duration::from_millis(10), Duration::from_secs(1));
    let mut seen = written.load(Ordering::Relaxed);
    let mut since = Instant::now();
    loop {
        match done.recv_timeout(tick) {
            Ok(ok) => return ok,
            Err(RecvTimeoutError::Disconnected) => return false,
            Err(RecvTimeoutError::Timeout) => {
                let now = written.load(Ordering::Relaxed);
                if now != seen {
                    seen = now;
                    since = Instant::now();
                } else if since.elapsed() >= stall {
                    return false;
                }
            }
        }
    }
}

/// 書けたバイト数を数える包み（[`forward_detached`] が書き手の進みを外から見る）
struct Counted<S> {
    inner: S,
    written: Arc<std::sync::atomic::AtomicU64>,
}

impl<S: Read> Read for Counted<S> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl<S: Write> Write for Counted<S> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.written
            .fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// 受信を読めるだけ読む（読むものが無ければすぐ戻る）。抜けるべきなら理由を返す
fn drain_incoming<S: Read + Write>(
    ws: &mut tungstenite::protocol::WebSocket<S>,
) -> Option<ForwardEnd> {
    use std::io::ErrorKind;
    use tungstenite::{Error, Message};
    for _ in 0..READ_BURST {
        match ws.read() {
            Ok(Message::Close(_)) => return Some(ForwardEnd::PeerClosed),
            // Ping には tungstenite が Pong を積み、次の read / write で送る。
            // このチャンネルはプッシュ専用なので Text / Binary / Pong は読み捨てる
            Ok(_) => continue,
            Err(Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                return None
            }
            Err(Error::ConnectionClosed | Error::AlreadyClosed) => {
                return Some(ForwardEnd::PeerClosed)
            }
            Err(_) => return Some(ForwardEnd::ReadFailed),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue3047_上限で頭打ちになり溢れた後の次はinitを待つ() {
        // 新しい形: 読まない受け取り口に N 通積んでも上限で頭打ち。溢れたら差分は積まない
        let cfg = FeedConfig::for_arm(false);
        let (tx, rx) = feed(&cfg);
        let n = FEED_QUEUE_CAP * 4;
        let mut overflowed = 0;
        for i in 0..n {
            if tx.push(&format!("u{i}")) == Push::Overflowed {
                overflowed += 1;
            }
        }
        assert!(
            tx.queued() <= FEED_QUEUE_CAP,
            "上限 {FEED_QUEUE_CAP} で頭打ちにならない: {}",
            tx.queued()
        );
        assert!(overflowed >= 1, "溢れを知らせていない");
        assert!(tx.awaiting_init(), "溢れた後に init 待ちになっていない");
        // init 待ちの間は差分を積まない
        assert_eq!(tx.push("late-update"), Push::AwaitingInit);
        // init を積むと init 待ちが下りて、受け取りの次の 1 通が init
        assert_eq!(tx.push_init("INIT"), Push::Queued);
        assert!(!tx.awaiting_init());
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(10)).as_deref(),
            Ok("INIT")
        );

        // 旧アーム: 上限が無い = N 通溜まる（修正前の形）
        let old = FeedConfig::for_arm(true);
        let (tx, _rx) = feed(&old);
        for i in 0..n {
            assert_eq!(tx.push(&format!("u{i}")), Push::Queued);
        }
        assert_eq!(tx.queued(), n, "旧アームは修正前と同じく N 通溜まる");
    }

    #[test]
    fn issue3047_購読を外すと受け取り口はすぐ閉じたと知る() {
        let cfg = FeedConfig::for_arm(false);
        // 明示して外す（revoke・つなぎ直し）: 新しい形は積んであった分を渡さない（失効した端末へ画面を出さない）
        let (tx, rx) = feed(&cfg);
        tx.push("a");
        tx.cancel();
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(10)),
            Err(RecvTimeoutError::Disconnected)
        );
        // 送り口を落とす（broadcaster の終了）: 積んであった分（最後の error）を渡し切ってから閉じる
        let (tx, rx) = feed(&cfg);
        tx.push("error");
        drop(tx);
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(10)).as_deref(),
            Ok("error")
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(10)),
            Err(RecvTimeoutError::Disconnected)
        );
        // 受け取り口を落とすと送り口は閉じたと知り、積んであった分も残さない（broadcaster が購読を外す）
        let (tx, rx) = feed(&cfg);
        tx.push("x");
        drop(rx);
        assert!(tx.is_closed());
        assert_eq!(tx.queued(), 0);
        assert_eq!(tx.push("y"), Push::Closed);

        // 旧アームは明示して外しても修正前の mpsc と同じく渡し切ってから閉じる
        let (tx, rx) = feed(&FeedConfig::for_arm(true));
        tx.push("a");
        tx.cancel();
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(10)).as_deref(),
            Ok("a")
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(10)),
            Err(RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn issue3047_タブの印は英数字と記号2つの64文字まで() {
        assert!(valid_client_key("a1B2-_"));
        assert!(valid_client_key(&"a".repeat(64)));
        assert!(!valid_client_key(""));
        assert!(!valid_client_key(&"a".repeat(65)));
        assert!(!valid_client_key("a b"));
        assert!(!valid_client_key("a/b"));
        assert!(!valid_client_key("あ"));
    }
}
