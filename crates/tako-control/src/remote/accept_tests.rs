//! #3060 の accept の誤りで daemon が降りないことのテスト（実の待ち受け + fd 表の注入）。
//!
//! 負荷は作らない。`run_alone!` の子で fd の soft 上限を「いま開いている fd の最大 + 余裕」まで下げ、
//! 残りを `/dev/null` で埋めてから、決めた本数だけ空けて接続する:
//!
//! - 空き 1 本: 相手の接続がその 1 本を使い、daemon の `accept(2)` が **EMFILE** を返す（誤りを積む形）
//! - 空き 2 本: accept は成功し、直後の tiny_http の `try_clone` が EMFILE で **panic** する
//!   （受け入れのスレッドが誤りを積まずに居なくなる形 = Issue の根拠 5 と同じ止まり方）
//!
//! 修正前の形（A/B の旧アーム）は 1 つ目で `serve_http_requests` が返り（= daemon が降りる）、2 つ目で
//! 上限を戻しても何も受けない

use super::*;
use crate::remote_accept::{AcceptConfig, AcceptSupervisor, GiveUpWhy};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// fd 表を埋める注入（#3067 で MCP の HTTP のテストと共有するため `crate::test_fd_fill` へ移した）
use crate::test_fd_fill as fill;

type Events = Arc<Mutex<Vec<(String, Value)>>>;

/// 状態を待つ上限（CI の遅さを見込む。満たせば待たない）
const BUDGET: Duration = Duration::from_secs(30);

fn wait_until(mut cond: impl FnMut() -> bool, budget: Duration) -> bool {
    let deadline = Instant::now() + budget;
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

fn events_named(events: &Events, name: &str) -> Vec<Value> {
    events
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|(e, _)| e == name)
        .map(|(_, v)| v.clone())
        .collect()
}

/// 本番と同じ口（`local_endpoint::bind` → 監督）で待ち受け、`serve_http_requests` を別スレッドで回す
struct Daemon {
    port: u16,
    sup: Arc<AcceptSupervisor>,
    events: Events,
    /// 本番と同じ書き手（`remote_auth::append_audit` = 1 行ごとにファイルを開く）で書いた audit.log
    audit_log: std::path::PathBuf,
    _scratch: tako_core::test_residue::ScratchDir,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<ServeExit>>,
}

impl Daemon {
    fn start(cfg: AcceptConfig) -> Self {
        let scratch = tako_core::test_residue::ScratchDir::new("accept-3060");
        let audit_log = scratch.path().join("audit.log");
        let (server, endpoint) =
            local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("待ち受け");
        let port = endpoint.port().expect("ポート");
        let events: Events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let log = audit_log.clone();
        let sup = Arc::new(AcceptSupervisor::new(server, &endpoint, cfg).with_audit(
            move |event, fields| {
                // 本番の audit.log と同じ書き手（fd 表が満杯なら開けずに 1 行が消える形も同じ）
                crate::remote_auth::append_audit(&log, event, fields.clone());
                sink.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push((event.to_string(), fields))
            },
        ));
        let shutdown = Arc::new(AtomicBool::new(false));
        let handle = {
            let (sup, shutdown) = (Arc::clone(&sup), Arc::clone(&shutdown));
            std::thread::spawn(move || {
                serve_http_requests(
                    &sup,
                    &shutdown,
                    2,
                    |request: tiny_http::Request| {
                        // 応答を書くだけ（fd を新しく開かない = 注入の本数を狂わせない）
                        let _ = request.respond(tiny_http::Response::from_string("ok"));
                    },
                    |_, _| {},
                )
            })
        };
        Self {
            port,
            sup,
            events,
            audit_log,
            _scratch: scratch,
            shutdown,
            handle: Some(handle),
        }
    }

    /// audit.log（ファイル）に書けた `event` の行数
    fn logged(&self, event: &str) -> usize {
        std::fs::read_to_string(&self.audit_log)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains(&format!("\"event\":\"{event}\"")))
            .count()
    }

    /// `serve_http_requests` が返ったか（= daemon が降りたか）
    fn returned(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }

    /// 止めて、返った理由を受け取る
    fn stop(mut self) -> ServeExit {
        self.shutdown.store(true, Ordering::SeqCst);
        self.handle
            .take()
            .expect("回っている")
            .join()
            .expect("受信ループ")
    }

    /// 返るのを待って理由を受け取る（止めない）
    fn join(mut self) -> ServeExit {
        self.handle
            .take()
            .expect("回っている")
            .join()
            .expect("受信ループ")
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // 途中で assert が落ちても受信ループを残さない（ハングではなく FAILED にする）
        self.shutdown.store(true, Ordering::SeqCst);
    }
}

/// GET を送る（読むのは [`read_ok`]）。送るだけなら fd は要らない
fn send_get(stream: &mut TcpStream) {
    stream
        .write_all(b"GET /x HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .expect("送れる");
}

/// 応答の本文が "ok" か（相手が閉じるまで読む）
fn read_ok(stream: &mut TcpStream) -> bool {
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .expect("読みの期限");
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    out.starts_with("HTTP/1.1 200") && out.ends_with("ok")
}

fn get_ok(port: u16) -> bool {
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else {
        return false;
    };
    send_get(&mut s);
    read_ok(&mut s)
}

/// 受け入れ条件 1・2: accept が EMFILE を返しても `serve_http_requests` は返らず、待ち受けを張り直すたびに
/// 理由（errno の名前）を残す。上限を戻すと新しい接続に答える。
///
/// EMFILE を起こした接続そのものは救えない: macOS（XNU）の accept は fd を取れなかった接続を待ち行列へ戻さずに
/// 捨てる（`rdar://problem/8554930` の注記がある箇所）。救うのは張り直した後に来る接続
#[test]
fn issue3060_acceptがemfileを返しても降りず上限を戻すと答える() {
    if tako_core::run_alone!(issue3060_acceptがemfileを返しても降りず上限を戻すと答える)
    {
        return;
    }
    let daemon = Daemon::start(AcceptConfig::for_arm(false));
    assert!(daemon.sup.has_keeper() && daemon.sup.watching());
    assert!(get_ok(daemon.port), "注入の前に答える");

    let mut pre = [fill::PreSocket::new(), fill::PreSocket::new()].into_iter();
    let mut filled = fill::fill();
    // 空きは 0 本。相手が繋ぐたびに daemon の accept が EMFILE を返す（張り直した待ち受けでも）
    let mut held = Vec::new();
    for round in 1..=2 {
        held.push(
            pre.next()
                .expect("相手のソケット")
                .connect(daemon.port)
                .expect("待ち行列へ繋がる"),
        );
        assert!(
            wait_until(
                || events_named(&daemon.events, "http_accept_rearm").len() >= round,
                BUDGET
            ),
            "{round} 回目の accept の誤りで張り直さない: {:?}",
            daemon.events.lock().unwrap()
        );
        assert!(
            !daemon.returned(),
            "accept の誤りで serve_http_requests が返った（daemon が降りた）"
        );
    }
    let rearm = events_named(&daemon.events, "http_accept_rearm");
    assert!(
        rearm.iter().all(|r| r["errno"] == "EMFILE"
            && r["cause"] == "accept_error"
            && r["via"] == "keeper"),
        "{rearm:?}"
    );
    assert!(
        rearm
            .windows(2)
            .all(|w| w[1]["delay_ms"].as_u64() > w[0]["delay_ms"].as_u64()),
        "張り直しの間が倍々に延びない: {rearm:?}"
    );

    filled.restore();
    // fd 表が満杯の間も、張り直すたびに理由の 1 行が audit.log（ファイル）へ届いている（予備の fd を手放して書く）
    let generation = daemon.sup.generation();
    assert_eq!(
        daemon.logged("http_accept_rearm") as u64,
        generation,
        "fd 表が満杯の間の張り直しの記録が audit.log から消えた（{generation} 回張り直した）"
    );
    assert!(get_ok(daemon.port), "上限を戻した後の新しい接続に答えない");
    assert!(
        wait_until(
            || !events_named(&daemon.events, "http_accept_recovered").is_empty(),
            BUDGET
        ),
        "立ち直りを残さない"
    );
    assert!(!daemon.returned());
    assert_eq!(daemon.stop(), ServeExit::Shutdown);
}

/// A/B: 修正前の形は accept の誤り 1 回で `serve_http_requests` が返る（= daemon が降りる）。理由も残さない
#[test]
fn issue3060_ab_の旧アームはemfile1回で降りる() {
    if tako_core::run_alone!(issue3060_ab_の旧アームはemfile1回で降りる) {
        return;
    }
    let daemon = Daemon::start(AcceptConfig::for_arm(true));
    assert!(get_ok(daemon.port));
    let mut filled = fill::fill();
    filled.free(1);
    let _waiting = TcpStream::connect(("127.0.0.1", daemon.port)).expect("待ち行列へ繋がる");
    assert!(
        wait_until(|| daemon.returned(), BUDGET),
        "修正前の形なのに降りない"
    );
    filled.restore();
    let events = daemon.events.clone();
    match daemon.join() {
        ServeExit::AcceptFailed(gave) => {
            assert_eq!(gave.why, GiveUpWhy::Legacy);
            assert_eq!(gave.cause.errno(), Some("EMFILE"));
        }
        other => panic!("{other:?}"),
    }
    assert!(
        events.lock().unwrap().is_empty(),
        "修正前の形は理由を残さない"
    );
}

/// 受け入れのスレッドが誤りを積まずに居なくなる形（accept の後の tiny_http の `try_clone` が EMFILE で panic）。
/// 見張りが待ち受けの fd の閉じたのを見つけて張り直し、上限を戻すと答える
#[test]
fn issue3060_受け入れのスレッドがpanicで居なくなっても張り直して答える() {
    if tako_core::run_alone!(issue3060_受け入れのスレッドがpanicで居なくなっても張り直して答える)
    {
        return;
    }
    let daemon = Daemon::start(AcceptConfig::for_arm(false));
    assert!(get_ok(daemon.port));
    let generation = daemon.sup.generation();
    let mut filled = fill::fill();
    filled.free(2);
    // 相手の接続が 1 本・daemon の accept が 1 本を使い、tiny_http の try_clone が EMFILE で panic する
    let _lost = TcpStream::connect(("127.0.0.1", daemon.port)).expect("繋がる");
    assert!(
        wait_until(
            || !events_named(&daemon.events, "http_accept_rearm").is_empty(),
            BUDGET
        ),
        "誤りを積まずに居なくなった受け入れのスレッドを見つけない: {:?}",
        daemon.events.lock().unwrap()
    );
    let rearm = events_named(&daemon.events, "http_accept_rearm");
    assert_eq!(rearm[0]["cause"], "accept_thread_gone", "{rearm:?}");
    assert!(daemon.sup.generation() > generation);
    assert!(!daemon.returned());
    filled.restore();
    assert!(get_ok(daemon.port), "張り直した後の新しい接続に答えない");
    assert_eq!(daemon.stop(), ServeExit::Shutdown);
}

/// EMFILE が続いて張り直しても直らないまま諦めるまでの時間を過ぎたら、理由つきで降りる（GUI が起こし直す）
#[test]
fn issue3060_誤りが続けば理由つきで降りる() {
    if tako_core::run_alone!(issue3060_誤りが続けば理由つきで降りる) {
        return;
    }
    let mut cfg = AcceptConfig::for_arm(false);
    let give_up_after = Duration::from_millis(600);
    cfg.give_up_after = give_up_after;
    let daemon = Daemon::start(cfg);
    let pre: Vec<fill::PreSocket> = (0..60).map(|_| fill::PreSocket::new()).collect();
    let mut filled = fill::fill();
    // 空きは 0 本のまま相手が繋ぎ続ける（張り直すたびに EMFILE）
    let mut held = Vec::new();
    for socket in pre {
        if daemon.returned() {
            break;
        }
        held.push(socket.connect(daemon.port).expect("待ち行列へ繋がる"));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(wait_until(|| daemon.returned(), BUDGET), "諦めない");
    filled.restore();
    match daemon.join() {
        ServeExit::AcceptFailed(gave) => {
            assert_eq!(gave.why, GiveUpWhy::Budget);
            // EMFILE の止まり方は fd の空きの偶奇で 2 つに分かれる（accept が EMFILE を返す /
            // accept の直後の tiny_http の try_clone が EMFILE で panic する）。どちらでも理由を持って降りる
            assert!(
                matches!(
                    &gave.cause,
                    crate::remote_accept::Cause::AcceptError { errno } if errno == "EMFILE"
                ) || gave.cause == crate::remote_accept::Cause::AcceptThreadGone,
                "{gave:?}"
            );
            assert!(gave.streak >= 2, "{gave:?}");
            assert!(!gave.legacy(), "理由を残す形で降りる");
        }
        other => panic!("{other:?}"),
    }
}

/// 張り直しを待っている最中に止められたら、理由は「止めた」で返る（誤りの最中でも待たされない）
#[test]
fn issue3060_誤りの最中に止めると止めたで返る() {
    if tako_core::run_alone!(issue3060_誤りの最中に止めると止めたで返る) {
        return;
    }
    let daemon = Daemon::start(AcceptConfig::for_arm(false));
    let mut filled = fill::fill();
    filled.free(1);
    let _waiting = TcpStream::connect(("127.0.0.1", daemon.port)).expect("待ち行列へ繋がる");
    assert!(wait_until(
        || !events_named(&daemon.events, "http_accept_rearm").is_empty(),
        BUDGET
    ));
    daemon.shutdown.store(true, Ordering::SeqCst);
    assert!(wait_until(|| daemon.returned(), BUDGET), "止めても返らない");
    filled.restore();
    assert_eq!(daemon.join(), ServeExit::Shutdown);
}

// --- #3147: 受け入れのスレッドが抜ける瞬間に、別のスレッドが待ち受けの fd の上で syscall の途中でも、張り直しが効く ---
// macOS だけの形（XNU の close がソケット本体を排出中にする）。注入の説明は `test_listener_drain`

/// 新しい接続で GET を 1 回送り、`limit` のうちに "ok" が返るか
#[cfg(target_os = "macos")]
fn asks_ok(port: u16, limit: Duration) -> bool {
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else {
        return false;
    };
    send_get(&mut s);
    s.set_read_timeout(Some(limit)).expect("読みの期限");
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out.starts_with("HTTP/1.1 200") && out.ends_with("ok")
}

/// 受け入れのスレッドが持つ待ち受けの fd を `toucher` が掴んでいる間に accept の誤りで抜けさせ、張り直した後を
/// `then` で確かめる（daemon は本番と同じ口 = `AcceptConfig::current` の腕）
#[cfg(target_os = "macos")]
fn drained_daemon(
    toucher: impl FnOnce(u16) -> crate::test_listener_drain::Toucher,
    then: impl FnOnce(&crate::test_listener_drain::Side<'_>),
) {
    use crate::test_listener_drain as drain;
    let mut cfg = AcceptConfig::current();
    cfg.backoff_first = drain::BACKOFF;
    cfg.backoff_max = drain::BACKOFF;
    let daemon = Daemon::start(cfg);
    let port = daemon.port;
    assert!(get_ok(port), "注入の前に答える");
    let fd = daemon.sup.watched_fd().expect("unix は見張る");
    let rearms = || events_named(&daemon.events, "http_accept_rearm");
    let ask = |limit| asks_ok(port, limit);
    let side = drain::Side {
        port,
        rearms: &rearms,
        ask: &ask,
    };
    drain::rearm_while_touched(&side, &[fd], toucher(port));
    then(&side);
    assert!(!daemon.returned(), "daemon が降りた");
    assert_eq!(daemon.stop(), ServeExit::Shutdown);
}

/// 受け入れた接続の列挙（受信の見張り `remote_http_recv::ConnWatch` の周期）
#[cfg(target_os = "macos")]
fn scan_accepted(port: u16) -> crate::test_listener_drain::Toucher {
    crate::test_listener_drain::Toucher::Scan(Box::new(move || {
        let local = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
        drop(local_endpoint::accepted_conns(local));
    }))
}

/// 要求ごとの引き当て（`remote_http_send::arm`・`/ws` の開始・MCP の HTTP の断り）。相手は居ない名前 =
/// 開いている fd を最後まで突き合わせる
#[cfg(target_os = "macos")]
fn scan_adopt(port: u16) -> crate::test_listener_drain::Toucher {
    crate::test_listener_drain::Toucher::Scan(Box::new(move || {
        let local = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
        let nobody = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 1));
        assert!(local_endpoint::adopt_upgraded_socket(local, nobody).is_none());
    }))
}

/// 受け入れ条件 1（#3147・remote daemon）: 見張りは待ち受けの fd に触れず、張り直した待ち受けは暇な後の
/// 新しい接続に毎回答える
#[cfg(target_os = "macos")]
#[test]
fn issue3147_見張りは待ち受けのfdに触れず張り直した後も答える() {
    if tako_core::run_alone!(issue3147_見張りは待ち受けのfdに触れず張り直した後も答える)
    {
        return;
    }
    drained_daemon(
        |_| crate::test_listener_drain::Toucher::Watch { touches: false },
        crate::test_listener_drain::assert_answers,
    );
}

/// 受け入れ条件 1（#3147・remote daemon）: 受け入れた接続の列挙が待ち受けの fd の上で syscall の途中でも、
/// 受け入れのスレッドは列挙が終わってから閉じ、張り直した待ち受けは答える
#[cfg(target_os = "macos")]
#[test]
fn issue3147_列挙が待ち受けのfdを掴んでいる間に抜けても張り直した後に答える() {
    if tako_core::run_alone!(issue3147_列挙が待ち受けのfdを掴んでいる間に抜けても張り直した後に答える)
    {
        return;
    }
    drained_daemon(scan_accepted, crate::test_listener_drain::assert_answers);
}

/// 受け入れ条件 1（#3147・remote daemon）: 要求ごとの引き当てでも同じ
#[cfg(target_os = "macos")]
#[test]
fn issue3147_引き当てが待ち受けのfdを掴んでいる間に抜けても張り直した後に答える() {
    if tako_core::run_alone!(issue3147_引き当てが待ち受けのfdを掴んでいる間に抜けても張り直した後に答える)
    {
        return;
    }
    drained_daemon(scan_adopt, crate::test_listener_drain::assert_answers);
}

/// A/B（#3147 の旧アーム = 修正前の形・remote daemon）: 見張りの syscall が受け入れのスレッドの閉じる瞬間と
/// 重なると、張り直した待ち受けは暇な後の新しい接続で ECONNABORTED で抜けて答えない
#[cfg(target_os = "macos")]
#[test]
fn issue3147_ab_の旧アームは見張りが重なると張り直しても答えない() {
    if tako_core::run_alone!(issue3147_ab_の旧アームは見張りが重なると張り直しても答えない)
    {
        return;
    }
    std::env::set_var(crate::remote_accept::ISSUE3147_LEGACY_ENV, "1");
    drained_daemon(
        |_| crate::test_listener_drain::Toucher::Watch { touches: true },
        crate::test_listener_drain::assert_drained,
    );
}

/// A/B（#3147 の旧アーム）: 受け入れた接続の列挙が重なっても同じ
#[cfg(target_os = "macos")]
#[test]
fn issue3147_ab_の旧アームは列挙が重なると張り直しても答えない() {
    if tako_core::run_alone!(issue3147_ab_の旧アームは列挙が重なると張り直しても答えない)
    {
        return;
    }
    std::env::set_var(crate::remote_accept::ISSUE3147_LEGACY_ENV, "1");
    drained_daemon(scan_accepted, crate::test_listener_drain::assert_drained);
}

/// A/B（#3147 の旧アーム）: 要求ごとの引き当てが重なっても同じ
#[cfg(target_os = "macos")]
#[test]
fn issue3147_ab_の旧アームは引き当てが重なると張り直しても答えない() {
    if tako_core::run_alone!(issue3147_ab_の旧アームは引き当てが重なると張り直しても答えない)
    {
        return;
    }
    std::env::set_var(crate::remote_accept::ISSUE3147_LEGACY_ENV, "1");
    drained_daemon(scan_adopt, crate::test_listener_drain::assert_drained);
}
