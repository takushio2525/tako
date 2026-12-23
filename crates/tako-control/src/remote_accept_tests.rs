//! `remote_accept` の単体テスト（#3060）。fd 表の注入で accept の誤りを起こす実の待ち受けのテストは
//! `remote/accept_tests.rs`（`serve_http_requests` を通す）

use super::*;
#[cfg(unix)]
use crate::test_fd_fill as fill;
use std::io::{Read, Write};
use std::net::TcpStream;

type Events = Arc<Mutex<Vec<(String, Value)>>>;

fn sink(events: &Events) -> impl Fn(&str, Value) + Send + Sync + 'static {
    let events = events.clone();
    move |event, fields| {
        events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((event.to_string(), fields))
    }
}

fn events_named(events: &Events, name: &str) -> Vec<Value> {
    events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(e, _)| e == name)
        .map(|(_, v)| v.clone())
        .collect()
}

/// 状態で待つ（期限は CI の遅さを見込んだ上限。満たした時点で抜ける）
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

/// 状態を待つ上限（CI の遅さを見込む。満たせば待たない）
const BUDGET: Duration = Duration::from_secs(20);

fn loopback() -> (tiny_http::Server, Endpoint) {
    local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("待ち受けを開ける")
}

/// 監督から要求を受けて "ok" を返すワーカー（テストの間だけ回す）
struct Worker {
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<bool>>,
}

impl Worker {
    fn start(sup: &Arc<AcceptSupervisor>) -> Self {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (sup, flag) = (Arc::clone(sup), Arc::clone(&stop));
        let handle = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match sup.next(Duration::from_millis(50)) {
                    Next::Request(request) => {
                        let _ = request.respond(tiny_http::Response::from_string("ok"));
                    }
                    Next::Idle => {}
                    Next::Fatal => return true,
                }
            }
            false
        });
        Self {
            stop,
            handle: Some(handle),
        }
    }

    /// 止めて、監督が諦めて抜けたかを返す
    fn finish(mut self) -> bool {
        self.stop.store(true, Ordering::Relaxed);
        self.handle
            .take()
            .expect("回っている")
            .join()
            .expect("ワーカー")
    }

    /// 止めずに、ワーカーが自分で抜けるのを待つ（監督が諦めた = `Fatal` を受けて抜けたか）。
    /// 諦めた直後に `finish` で止めると、ワーカーが次の `next` を呼ぶ前に止まりの印を見て抜けうる
    fn exits_by_itself(self) -> bool {
        let done = wait_until(
            || self.handle.as_ref().is_none_or(|h| h.is_finished()),
            BUDGET,
        );
        done && self.finish()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // 途中で assert が落ちてもワーカーを残さない
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// keep-alive の 1 本の接続で GET を投げ、応答の本文を読む（Content-Length まで）
fn get_on(stream: &mut TcpStream) -> Option<String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    stream
        .write_all(b"GET /x HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        .ok()?;
    // 頭と本文の境目・Content-Length はバイト列で数える（本文を文字列の添字で切らない）
    let mut got: Vec<u8> = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        got.extend_from_slice(&buf[..n]);
        let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head: &[u8] = &got[..at];
        let len: usize = String::from_utf8_lossy(head)
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|v| v.trim().parse().unwrap_or(0))
            })
            .unwrap_or(0);
        let body: &[u8] = &got[at + 4..];
        if body.len() >= len {
            return Some(String::from_utf8_lossy(&body[..len]).into_owned());
        }
    }
}

fn get_fresh(port: u16) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    get_on(&mut stream)
}

#[test]
fn issue3060_張り直しの間は倍々で上限で止まる() {
    let cfg = AcceptConfig::for_arm(false);
    assert_eq!(backoff(&cfg, 1), BACKOFF_FIRST);
    assert_eq!(backoff(&cfg, 2), BACKOFF_FIRST * 2);
    assert_eq!(backoff(&cfg, 3), BACKOFF_FIRST * 4);
    assert_eq!(backoff(&cfg, 40), BACKOFF_MAX, "大きな回数で溢れず上限");
    assert_eq!(backoff(&cfg, u32::MAX), BACKOFF_MAX);
    assert_eq!(backoff(&cfg, 0), BACKOFF_FIRST, "0 回目は 1 回目と同じ");
}

#[test]
fn issue3060_降りた理由の記録はerrnoの名前を持ちパスを持たない() {
    let gave = GaveUp {
        cause: Cause::AcceptError {
            errno: "EMFILE".to_string(),
        },
        why: GiveUpWhy::Budget,
        streak: 7,
        rearm_error: Some("EMFILE".to_string()),
    };
    let fields = gave.fields();
    assert_eq!(fields["cause"], "accept_error");
    assert_eq!(fields["errno"], "EMFILE");
    assert_eq!(fields["why"], "budget");
    assert_eq!(fields["streak"], 7);
    assert!(!gave.legacy());
    let gone = GaveUp {
        cause: Cause::AcceptThreadGone,
        why: GiveUpWhy::Legacy,
        streak: 0,
        rearm_error: None,
    };
    assert!(gone.fields()["errno"].is_null());
    assert!(gone.legacy(), "A/B の旧アームで降りた（記録を書かない）");
}

#[test]
fn issue3060_ab_と注入は検証プロセスの中でだけ読む() {
    // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
    if tako_core::run_alone!(issue3060_ab_と注入は検証プロセスの中でだけ読む) {
        return;
    }
    assert!(tako_core::paths::is_verification_process());
    std::env::remove_var(ISSUE3060_LEGACY_ENV);
    std::env::remove_var(GIVE_UP_ENV);
    let cfg = AcceptConfig::current();
    assert!(!cfg.legacy);
    assert_eq!(cfg.give_up_after, GIVE_UP_AFTER);

    std::env::set_var(ISSUE3060_LEGACY_ENV, "1");
    std::env::set_var(GIVE_UP_ENV, "1500");
    let cfg = AcceptConfig::current();
    assert!(cfg.legacy);
    assert_eq!(cfg.give_up_after, Duration::from_millis(1500));

    // 解釈できない・0 の注入は既定へ倒す（諦めない口・すぐ諦める口にしない）
    for bad in ["0", "", "abc", "-5"] {
        std::env::set_var(GIVE_UP_ENV, bad);
        assert_eq!(
            AcceptConfig::current().give_up_after,
            GIVE_UP_AFTER,
            "{bad:?}"
        );
    }
}

/// ECONNABORTED 相当（相手が accept の前に切った）の誤りを受けた形。tiny_http の受け入れのスレッドが
/// 止まったものとして張り直し、張り直した後も答える。張り直す前に受け入れた keep-alive の接続の要求も
/// 古い待ち行列から拾って答える（tailscale serve は keep-alive の接続を使い回す）
#[test]
fn issue3060_誤りを受けたら同じポートで張り直しkeepaliveの接続にも答える() {
    let (server, endpoint) = loopback();
    let port = endpoint.port().expect("ポート");
    let events: Events = Arc::new(Mutex::new(Vec::new()));
    let sup = Arc::new(
        AcceptSupervisor::new(server, &endpoint, AcceptConfig::for_arm(false))
            .with_audit(sink(&events)),
    );
    assert_eq!(sup.has_keeper(), cfg!(unix), "unix は持ち手を引き当てる");
    let worker = Worker::start(&sup);

    // 張り直す前に受け入れた keep-alive の接続
    let mut kept = TcpStream::connect(("127.0.0.1", port)).expect("繋がる");
    assert_eq!(get_on(&mut kept).as_deref(), Some("ok"));

    // ワーカーが accept の誤りを受けた形
    let generation = sup.generation();
    let _ = sup.fault(
        generation,
        Cause::AcceptError {
            errno: "ECONNABORTED".to_string(),
        },
    );
    if cfg!(unix) {
        assert!(
            wait_until(|| sup.generation() > generation, BUDGET),
            "張り直さない"
        );
        let rearm = events_named(&events, "http_accept_rearm");
        assert_eq!(rearm.len(), 1, "{rearm:?}");
        assert_eq!(rearm[0]["errno"], "ECONNABORTED");
        assert_eq!(rearm[0]["cause"], "accept_error");
        assert_eq!(rearm[0]["via"], "keeper");
        assert_eq!(rearm[0]["generation"], 1);
    }
    // 新しい接続（同じポート）にも、張り直す前の keep-alive の接続にも答える
    for _ in 0..4 {
        assert_eq!(get_fresh(port).as_deref(), Some("ok"));
    }
    assert_eq!(
        get_on(&mut kept).as_deref(),
        Some("ok"),
        "張り直す前の接続の要求を拾わない"
    );
    assert!(sup.gave_up().is_none());
    assert!(!worker.finish(), "誤り 1 回で諦めた");
}

/// A/B の旧アーム（修正前の形）は誤り 1 回で諦め、張り直さず、記録も残さない
#[test]
fn issue3060_ab_の旧アームは誤り1回で諦める() {
    let (server, endpoint) = loopback();
    let events: Events = Arc::new(Mutex::new(Vec::new()));
    let sup = Arc::new(
        AcceptSupervisor::new(server, &endpoint, AcceptConfig::for_arm(true))
            .with_audit(sink(&events)),
    );
    assert!(!sup.has_keeper(), "修正前の形は持ち手を作らない");
    assert!(!sup.watching());
    let worker = Worker::start(&sup);
    let _ = sup.fault(
        0,
        Cause::AcceptError {
            errno: "ECONNABORTED".to_string(),
        },
    );
    assert!(wait_until(|| sup.gave_up().is_some(), BUDGET));
    let gave = sup.gave_up().expect("諦めた");
    assert_eq!(gave.why, GiveUpWhy::Legacy);
    assert_eq!(gave.cause.errno(), Some("ECONNABORTED"));
    assert!(worker.exits_by_itself(), "ワーカーが降りない");
    assert!(
        events.lock().unwrap().is_empty(),
        "修正前の形は理由を残さない"
    );
}

/// 張り直しそのものが失敗し続ける（持ち手が無く、同じポートを別のソケットが持っている = EADDRINUSE）と、
/// 間を置いてやり直し、諦めるまでの時間を過ぎたら理由（張り直しの errno）つきで諦める
#[test]
fn issue3060_張り直せないままなら理由つきで諦める() {
    let (server, endpoint) = loopback();
    let events: Events = Arc::new(Mutex::new(Vec::new()));
    let mut cfg = AcceptConfig::for_arm(false);
    let give_up_after = Duration::from_millis(400);
    cfg.give_up_after = give_up_after;
    // 持ち手が無い形（Windows と同じ = 同じポートへ張り直す）。元の待ち受けはまだ開いているので bind が断られる
    let sup = Arc::new(
        AcceptSupervisor::new(server, &endpoint, cfg)
            .with_audit(sink(&events))
            .without_keeper(),
    );
    let worker = Worker::start(&sup);
    let _ = sup.fault(
        0,
        Cause::AcceptError {
            errno: "EMFILE".to_string(),
        },
    );
    assert!(wait_until(|| sup.gave_up().is_some(), BUDGET), "諦めない");
    let gave = sup.gave_up().expect("諦めた");
    assert_eq!(gave.why, GiveUpWhy::Budget);
    assert_eq!(gave.cause.errno(), Some("EMFILE"), "最初の原因を残す");
    let failed = events_named(&events, "http_accept_rearm_failed");
    assert!(failed.len() >= 2, "やり直していない: {failed:?}");
    assert!(
        failed.iter().all(|f| f["via"] == "rebind"),
        "持ち手なしは同じポートへ張り直す: {failed:?}"
    );
    assert!(
        gave.rearm_error
            .as_deref()
            .is_some_and(|e| e.contains("EADDRINUSE")),
        "張り直しの誤りの名前: {gave:?}"
    );
    assert!(worker.exits_by_itself(), "ワーカーが降りない");
}

/// 止めた（shutdown）後の誤りでも、張り直しの待ちで抜けられなくならない（ワーカーは毎回 shutdown を見る）
#[test]
fn issue3060_張り直しを待っている間もnextはすぐ返る() {
    let (server, endpoint) = loopback();
    let mut cfg = AcceptConfig::for_arm(false);
    // 張り直しの間を長くして「待っている」状態を作る
    cfg.backoff_first = Duration::from_secs(60);
    cfg.backoff_max = Duration::from_secs(60);
    let sup = Arc::new(AcceptSupervisor::new(server, &endpoint, cfg));
    let _ = sup.fault(
        0,
        Cause::AcceptError {
            errno: "EMFILE".to_string(),
        },
    );
    // 1 回の next は待ちの上限（100ms）で返る（張り直しの予定の 60 秒を待たない）。状態で待つ
    let one = {
        let sup = Arc::clone(&sup);
        std::thread::spawn(move || matches!(sup.next(Duration::from_millis(100)), Next::Idle))
    };
    assert!(
        wait_until(|| one.is_finished(), BUDGET),
        "張り直しの予定まで next が返らない"
    );
    assert!(one.join().expect("next"), "Idle で返る");
    assert_eq!(sup.generation(), 0, "予定の前に張り直した");
}

/// UDS（`TAKO_REMOTE_ENDPOINT=unix`）も持ち手から張り直し、張り直した後もソケットのパスが残って繋がる
/// （tiny_http の Server は drop でパスを消すので、張り直す前の Server を drop しない）
#[cfg(unix)]
#[test]
fn issue3060_udsも張り直した後にパスが残って繋がる() {
    use std::os::unix::net::UnixStream;
    // sun_path（104 バイト）に収まる短い置き場
    let dir = tako_core::test_residue::ScratchDir::new("ra3060");
    let sock = dir.path().join("s");
    let spec = local_endpoint::EndpointSpec::Unix(sock.clone());
    let (server, endpoint) = local_endpoint::bind(&spec).expect("UDS の待ち受け");
    let sup = Arc::new(AcceptSupervisor::new(
        server,
        &endpoint,
        AcceptConfig::for_arm(false),
    ));
    assert!(sup.has_keeper());
    let worker = Worker::start(&sup);
    let _ = sup.fault(
        0,
        Cause::AcceptError {
            errno: "ECONNABORTED".to_string(),
        },
    );
    assert!(wait_until(|| sup.generation() == 1, BUDGET));
    assert!(sock.exists(), "張り直しでパスが消えた");
    // この形（誤りを受けた扱いにしただけ）では張り直す前の受け入れのスレッドがまだ生きている。
    // TTL を過ぎても手放さない（手放すとそのスレッドが受け入れた接続に誰も答えなくなる）
    {
        let mut st = sup.lock();
        let aged: Vec<Arc<Retired>> = st
            .retired
            .iter()
            .map(|r| {
                Arc::new(Retired {
                    server: Arc::clone(&r.server),
                    since: Instant::now(),
                    watch: local_endpoint::adopt_listener(&r.server, &endpoint).map(|(_, w)| w),
                })
            })
            .collect();
        st.retired = Arc::new(aged);
        // TTL を過ぎた時刻で手放すかを決めさせる（`Instant` を巻き戻さない = #1627。先へ進めるのは溢れない）
        let later = Instant::now() + RETIRE_TTL + Duration::from_secs(1);
        sup.prune_locked(&mut st, later);
        assert_eq!(
            st.retired.len(),
            1,
            "受け入れのスレッドが生きている Server を手放した"
        );
    }
    for _ in 0..3 {
        let mut s = UnixStream::connect(&sock).expect("繋がる");
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(b"GET /x HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        assert!(out.ends_with("ok"), "{out:?}");
    }
    assert!(!worker.finish());
}

/// 受け入れのスレッドが居なくなった張り直す前の Server は TTL を過ぎたら手放し、TTL の前と生きている間は手放さない
#[cfg(unix)]
#[test]
fn issue3060_受け入れのスレッドが居ない張り直す前のserverはttlで手放す() {
    let (server, endpoint) = loopback();
    let sup = AcceptSupervisor::new(server, &endpoint, AcceptConfig::for_arm(false));
    // 受け入れのスレッドが居なくなった待ち受けの見張り（別の待ち受けを立てて捨てる）
    let (gone, gone_ep) = loopback();
    let (_keeper, dead) = local_endpoint::adopt_listener(&gone, &gone_ep).expect("引き当てる");
    drop(gone);
    assert!(
        wait_until(
            || local_endpoint::listener_alive(&dead) == Some(false),
            BUDGET
        ),
        "捨てた待ち受けが閉じない"
    );
    let (spare, _) = loopback();
    let mut st = sup.lock();
    st.retired = Arc::new(vec![Arc::new(Retired {
        server: Arc::new(spare),
        since: Instant::now(),
        watch: Some(dead),
    })]);
    // TTL の前は手放さない
    let now = Instant::now();
    sup.prune_locked(&mut st, now);
    assert_eq!(st.retired.len(), 1, "TTL の前に手放した");
    // TTL を過ぎたら手放す（`Instant` は巻き戻さず先へ進める = #1627）
    let later = Instant::now() + RETIRE_TTL + Duration::from_secs(1);
    sup.prune_locked(&mut st, later);
    assert!(
        st.retired.is_empty(),
        "受け入れのスレッドが居ないのに手放さない"
    );
}

/// #3079: 立て直す（`revive`）のは立て直せる諦めだけ。諦めていない・修正前の形（A/B の旧アーム）・
/// 張り直せない形は何もしない（諦めの印も残る）
#[test]
fn issue3079_立て直すのは立て直せる諦めだけ() {
    assert!(GiveUpWhy::Budget.revivable());
    assert!(GiveUpWhy::TooManyRearms.revivable());
    assert!(!GiveUpWhy::Legacy.revivable());
    assert!(!GiveUpWhy::CannotRearm.revivable());
    let (server, endpoint) = loopback();
    let sup = AcceptSupervisor::new(server, &endpoint, AcceptConfig::for_arm(true));
    assert!(!sup.revive(1), "諦めていないのに立て直した");
    let _ = sup.fault(
        0,
        Cause::AcceptError {
            errno: "EMFILE".to_string(),
        },
    );
    let gave = sup.gave_up().expect("旧アームは誤り 1 回で諦める");
    assert_eq!(gave.why, GiveUpWhy::Legacy);
    assert!(!sup.revive(1), "修正前の形を立て直した");
    assert_eq!(sup.gave_up(), Some(gave), "諦めの印が消えた");
    assert_eq!(sup.revive_attempt(), None);
}

/// #3079: 10 分に 32 回を超えて張り直して諦めた（`too_many_rearms`）後も、立て直すと張り直す前の Server を
/// 手放して数え直し、持ち手から同じポートで張り直して答える。立て直した待ち受けが持てば結果の 1 行
/// （`http_accept_revived`。立ち直りの行と 2 行にしない）を残し、結果を待つ回は消える
#[cfg(unix)]
#[test]
fn issue3079_too_many_rearmsで諦めても立て直せば同じポートで答える() {
    let (server, endpoint) = loopback();
    let port = endpoint.port().expect("ループバックのポート");
    let events: Events = Arc::new(Mutex::new(Vec::new()));
    let mut cfg = AcceptConfig::for_arm(false);
    cfg.settle = Duration::from_millis(200);
    let sup = Arc::new(AcceptSupervisor::new(server, &endpoint, cfg).with_audit(sink(&events)));
    assert!(sup.has_keeper());
    // 手放す前の Server を上限まで積む（受け入れのスレッドが居ない形 = 見張り無し。同じ 1 本を共有する）
    {
        let (spare, _) = loopback();
        let spare = Arc::new(spare);
        let mut st = sup.lock();
        st.retired = Arc::new(
            (0..MAX_RETIRED)
                .map(|_| {
                    Arc::new(Retired {
                        server: Arc::clone(&spare),
                        since: Instant::now(),
                        watch: None,
                    })
                })
                .collect(),
        );
    }
    let _ = sup.fault(
        0,
        Cause::AcceptError {
            errno: "EMFILE".to_string(),
        },
    );
    // 予定の時刻が来ると張り直そうとして、上限で諦める
    assert!(
        wait_until(
            || matches!(sup.next(Duration::from_millis(20)), Next::Fatal),
            BUDGET
        ),
        "上限で諦めない"
    );
    let gave = sup.gave_up().expect("諦めた");
    assert_eq!(gave.why, GiveUpWhy::TooManyRearms);
    assert_eq!(sup.revive_attempt(), None);
    // 立て直す: 諦めの印が消え、張り直す前の Server を手放して数え直す
    assert!(sup.revive(1), "too_many_rearms を立て直さない");
    assert!(sup.gave_up().is_none());
    assert_eq!(sup.revive_attempt(), Some(1));
    assert!(
        sup.lock().retired.is_empty(),
        "張り直す前の Server を手放さない（すぐまた上限で諦める）"
    );
    let worker = Worker::start(&sup);
    assert!(
        wait_until(|| sup.generation() == 1, BUDGET),
        "立て直しで張り直さない"
    );
    assert_eq!(
        get_fresh(port).as_deref(),
        Some("ok"),
        "同じポートで答えない"
    );
    assert!(
        wait_until(
            || !events_named(&events, "http_accept_revived").is_empty(),
            BUDGET
        ),
        "立て直しの結果を残さない: {:?}",
        events.lock().unwrap()
    );
    let revived = events_named(&events, "http_accept_revived");
    assert_eq!(revived.len(), 1, "{revived:?}");
    assert_eq!(revived[0]["attempt"], 1);
    assert_eq!(sup.revive_attempt(), None, "持ったのに結果を待ち続ける");
    assert!(
        events_named(&events, "http_accept_recovered").is_empty(),
        "立ち直りと結果の 2 行にした"
    );
    let rearm = events_named(&events, "http_accept_rearm");
    assert_eq!(rearm.len(), 1, "{rearm:?}");
    assert_eq!(rearm[0]["via"], "keeper");
    assert!(!worker.finish(), "立て直した後に諦めた");
}

// --- #3098: TTL の手放しと監督の drop は、待ち行列が埋まっていても呼び手を止めない ------------------------------
// tiny_http の Server は drop で自分の待ち受けへ connect する。持ち手で同じソケットを共有しているので、受け入れの
// スレッドが 1 本も居ないまま待ち行列が埋まっていると、その connect は SYN が捨てられて connect の期限
// （macOS のループバックの実測で 1 本あたり約 8 秒 = ETIMEDOUT）まで返らず、手放す本数ぶん重なる。
// 負荷は作らない: 受け入れのスレッドは fd 表を 0 本空きにして相手を 1 本ずつ
// 繋ぎ EMFILE で止め（`test_fd_fill`）、待ち受けの backlog を 1 に縮めて相手 2 本で待ち行列を埋める。
// fd の上限を下げるので、どれも `run_alone!` の子の中で走らせる

/// 手放しが返るまでの上限（背景へ渡すだけなら数ミリ秒。呼び手のスレッドで drop する形は connect の期限まで返らない）
#[cfg(unix)]
const RETURN_BOUND: Duration = Duration::from_secs(3);

/// 受け入れのスレッドを `watches` の本数だけ止める（どれも同じソケットで accept している）。fd 表を 0 本空きに
/// して相手を 1 本ずつ繋ぎ、accept に EMFILE を返させる（XNU は取り出した接続を捨てる）。1 本止まるごとに、
/// 止まったスレッドが閉じた fd を埋め直す（空きが 2 本あると accept と tiny_http の try_clone が通って止まらない）。
///
/// 止まったことは fd を埋め直せたことで知り、**全部止まるまで待ち受けの fd へ syscall を当てない**（見張り
/// `listener_alive` も当てない。#3140）。XNU の close は、閉じる fd で別のスレッドが syscall の途中だと、複製の fd が
/// 共有するソケット本体を「排出中」（`SS_DRAINING`）にし、二度と戻さない。以後そのソケットで眠る accept は、
/// 相手を待ち行列に残したまま ECONNABORTED で抜ける。残った相手で backlog 1 が先に埋まって [`fill_queue`] が
/// 1 本も入れられず、張り直した受け入れのスレッドも最初の相手で抜けて答えなくなっていた
#[cfg(unix)]
fn stop_accept_threads(port: u16, watches: &[&ListenerWatch]) {
    let pre: Vec<fill::PreSocket> = watches.iter().map(|_| fill::PreSocket::new()).collect();
    let mut filled = fill::fill();
    let mut refill: Vec<std::fs::File> = Vec::new();
    let mut held = Vec::new();
    for (round, socket) in pre.into_iter().enumerate() {
        held.push(socket.connect(port).expect("待ち行列へ繋がる"));
        // 空きは 0 本なので、開けるのは止まったスレッドが待ち受けの fd を閉じた後だけ
        assert!(
            wait_until(
                || {
                    while let Ok(f) = std::fs::File::open("/dev/null") {
                        refill.push(f);
                    }
                    refill.len() > round
                },
                BUDGET
            ),
            "{} 本目の受け入れのスレッドが止まらない",
            round + 1
        );
    }
    // もう閉じるスレッドは居ないので、ここからは待ち受けの fd を見てよい
    let alive = watches
        .iter()
        .filter(|w| local_endpoint::listener_alive(w) != Some(false))
        .count();
    assert_eq!(alive, 0, "止めたはずの受け入れのスレッドが残っている");
    drop(refill);
    filled.restore();
    assert!(
        !queue_has_peer(port),
        "止めた後の待ち行列に相手が残っている（受け入れのスレッドが相手を取り出さずに抜けた = 閉じる途中の fd を\
         別のスレッドが掴んでソケットが排出中になった。#3140）"
    );
    drop(held);
}

/// 待ち受け（127.0.0.1:`port`）の待ち行列に、まだ受け入れていない相手が居るか（待たずに見るだけ）
#[cfg(unix)]
fn queue_has_peer(port: u16) -> bool {
    let mut ready = libc::pollfd {
        fd: listening_fd(port),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: 自分のプロセスの fd を 1 つ渡し、待たずに読めるかだけを見る
    let n = unsafe { libc::poll(&mut ready, 1, 0) };
    assert!(n >= 0, "poll: {}", io::Error::last_os_error());
    n > 0
}

/// 待ち受け（127.0.0.1:`port`）の backlog を縮める。持ち手と複製は同じソケットなので、どの fd から呼んでも効く
/// （macOS は `qlen > 3 * qlimit / 2` で満杯 = backlog 1 なら相手 2 本で埋まる）
#[cfg(unix)]
fn shrink_backlog(port: u16, backlog: libc::c_int) {
    let fd = listening_fd(port);
    // SAFETY: 自分のプロセスの待ち受けの fd へ backlog を渡し直すだけ
    assert_eq!(
        unsafe { libc::listen(fd, backlog) },
        0,
        "backlog を縮められない"
    );
}

/// 待ち受け（127.0.0.1:`port`）のソケットの fd を 1 つ引き当てる（持ち手と複製は同じソケットなので、どれでもよい）
#[cfg(unix)]
fn listening_fd(port: u16) -> libc::c_int {
    let fds: Vec<libc::c_int> = std::fs::read_dir("/dev/fd")
        .expect("/dev/fd")
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    let in_len = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    for fd in fds {
        // SAFETY: sockaddr_in は全ゼロが有効な値。長さを渡して書いてもらうだけ（閉じた fd は EBADF が返る）
        let mut addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        let mut len = in_len;
        let named = unsafe {
            libc::getsockname(fd, (&mut addr as *mut libc::sockaddr_in).cast(), &mut len)
        } == 0;
        if !named
            || libc::c_int::from(addr.sin_family) != libc::AF_INET
            || u16::from_be(addr.sin_port) != port
        {
            continue;
        }
        // 待ち受けは相手を持たない（受け入れた接続・繋いだ接続は持つ）
        // SAFETY: 同上
        let mut peer: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        let mut peer_len = in_len;
        let connected = unsafe {
            libc::getpeername(
                fd,
                (&mut peer as *mut libc::sockaddr_in).cast(),
                &mut peer_len,
            )
        } == 0;
        if connected {
            continue;
        }
        return fd;
    }
    panic!("ポート {port} の待ち受けの fd が見つからない");
}

/// 待ち行列を埋める（繋がらなくなるまで繋ぐ = 次の connect は SYN が捨てられて期限まで返らない）。繋いだ接続を返す
#[cfg(unix)]
fn fill_queue(port: u16) -> Vec<TcpStream> {
    let addr = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
    let mut held = Vec::new();
    loop {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
            Ok(s) => held.push(s),
            Err(e) => {
                assert_eq!(
                    e.kind(),
                    io::ErrorKind::TimedOut,
                    "待ち行列が埋まる前に断られた: {e}"
                );
                return held;
            }
        }
        assert!(held.len() <= 8, "backlog 1 の待ち行列が埋まらない");
    }
}

/// ポートが閉じているか（新しい接続が断られる）。待ち行列が埋まったまま開いていれば期限で TimedOut
#[cfg(unix)]
fn refused(port: u16) -> bool {
    let addr = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
    matches!(
        TcpStream::connect_timeout(&addr, Duration::from_millis(300)),
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused
    )
}

/// 受け入れのスレッドが 1 本も居ないまま待ち行列が埋まった監督（#3098 の条件 1〜3 が揃った形）
#[cfg(unix)]
struct Jammed {
    sup: AcceptSupervisor,
    port: u16,
    /// 積んだ張り直す前の Server の弱い参照（背景の手放しが済んだかを、強い参照を作らずに見る）
    weak: Vec<std::sync::Weak<tiny_http::Server>>,
    /// 待ち行列を埋めた接続
    queued: Vec<TcpStream>,
}

/// 監督を作り、同じソケットの張り直す前の Server を `extra` 本積み（受け入れのスレッドは止める）、今の Server の
/// 受け入れのスレッドも止め、backlog を 1 に縮めて待ち行列を埋める。張り直しの予定は遠く（受け入れのスレッドが
/// 居ない状態を保つ）。`release_inline` = #3098 の A/B の旧アーム（呼び手のスレッドで drop する）
#[cfg(unix)]
fn jammed(release_inline: bool, extra: usize) -> Jammed {
    let (server, endpoint) = loopback();
    let port = endpoint.port().expect("ループバックのポート");
    let mut cfg = AcceptConfig::for_arm(false);
    cfg.release_inline = release_inline;
    cfg.backoff_first = Duration::from_secs(60);
    cfg.backoff_max = Duration::from_secs(60);
    let sup = AcceptSupervisor::new(server, &endpoint, cfg);
    let keeper = sup.keeper.as_ref().expect("unix は持ち手を引き当てる");
    let extra: Vec<(tiny_http::Server, ListenerWatch)> = (0..extra)
        .map(|_| {
            keeper
                .prepare_server()
                .expect("持ち手を複製する")
                .start()
                .expect("受け入れのスレッドを立てる")
        })
        .collect();
    {
        let st = sup.lock();
        let mut watches: Vec<&ListenerWatch> =
            vec![st.watch.as_ref().expect("今の Server の見張り")];
        watches.extend(extra.iter().map(|(_, w)| w));
        stop_accept_threads(port, &watches);
    }
    let since = Instant::now();
    let retired: Vec<Arc<Retired>> = extra
        .into_iter()
        .map(|(server, watch)| {
            Arc::new(Retired {
                server: Arc::new(server),
                since,
                watch: Some(watch),
            })
        })
        .collect();
    let weak = retired.iter().map(|r| Arc::downgrade(&r.server)).collect();
    sup.lock().retired = Arc::new(retired);
    shrink_backlog(port, 1);
    let queued = fill_queue(port);
    assert!(!queued.is_empty(), "待ち行列へ 1 本も入らない");
    Jammed {
        sup,
        port,
        weak,
        queued,
    }
}

/// TTL を過ぎた時刻で `prune_locked` を呼び（状態の錠を持ったまま = 呼び手 `rearm` / `watch` と同じ）、上限の
/// うちに返ればかかった時間を返す（返らなければ None。止まったスレッドは子のプロセスの終わりに消える）
#[cfg(unix)]
fn prune_after_ttl(sup: &Arc<AcceptSupervisor>) -> Option<Duration> {
    let (tx, rx) = std::sync::mpsc::channel();
    let sup = Arc::clone(sup);
    std::thread::spawn(move || {
        let mut st = sup.lock();
        // `Instant` は巻き戻さず先へ進める（#1627）
        let later = Instant::now() + RETIRE_TTL + Duration::from_secs(1);
        let started = Instant::now();
        sup.prune_locked(&mut st, later);
        let _ = tx.send(started.elapsed());
    });
    rx.recv_timeout(RETURN_BOUND).ok()
}

/// 監督を別のスレッドで drop し、上限のうちに返ればかかった時間を返す（返らなければ None）
#[cfg(unix)]
fn drop_in_thread(sup: AcceptSupervisor) -> Option<Duration> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let started = Instant::now();
        drop(sup);
        let _ = tx.send(started.elapsed());
    });
    rx.recv_timeout(RETURN_BOUND).ok()
}

/// 受け入れ条件 1（#3098）: 受け入れのスレッドが居ないまま待ち行列が埋まっていても、TTL を過ぎた張り直す前の
/// Server の手放し（`prune_locked`。`rearm` が状態の錠を持ったまま呼ぶ）は上限のうちに返る。上限（32 本）まで
/// 積んでも同じ。返った後の張り直しで新しい受け入れのスレッドが立って待ち行列の接続に答え、背景の手放しも済む
#[cfg(unix)]
#[test]
fn issue3098_ttlの手放しは待ち行列が埋まっていても錠を持ったまま止まらない() {
    if tako_core::run_alone!(issue3098_ttlの手放しは待ち行列が埋まっていても錠を持ったまま止まらない)
    {
        return;
    }
    let Jammed {
        sup,
        port,
        weak,
        mut queued,
    } = jammed(false, MAX_RETIRED);
    let sup = Arc::new(sup);
    let took = prune_after_ttl(&sup);
    eprintln!(
        "#3098: TTL の手放し（{} 本）が返るまで {took:?}",
        weak.len()
    );
    assert!(
        took.is_some(),
        "TTL の手放しが {RETURN_BOUND:?} のうちに返らない（錠を持ったまま self-connect で止まった）"
    );
    assert!(sup.lock().retired.is_empty(), "TTL を過ぎたのに手放さない");
    // 背景の手放しは埋まった待ち行列への connect で待っている（= 条件が本当に揃っている。呼び手は待たない）
    std::thread::sleep(Duration::from_millis(500));
    let held = weak.iter().filter(|w| w.strong_count() > 0).count();
    assert!(
        held > 0,
        "背景の手放しが待たずに済んだ（待ち行列が埋まっていない = 条件が揃っていない）"
    );
    // 張り直す（錠は止まっていない）。新しい受け入れのスレッドが待ち行列を捌く
    sup.lock().pending = Some(Pending {
        cause: Cause::AcceptThreadGone,
        due: Instant::now(),
        delay: Duration::ZERO,
    });
    let _ = sup.next(Duration::from_millis(50));
    assert_eq!(sup.generation(), 1, "手放しの後に張り直さない");
    let worker = Worker::start(&sup);
    for (i, s) in queued.iter_mut().enumerate() {
        assert_eq!(
            get_on(s).as_deref(),
            Some("ok"),
            "待ち行列の {i} 本目に答えない"
        );
    }
    assert_eq!(get_fresh(port).as_deref(), Some("ok"));
    assert!(
        wait_until(|| weak.iter().all(|w| w.strong_count() == 0), BUDGET),
        "背景の手放しが済まない（残り {} 本）",
        weak.iter().filter(|w| w.strong_count() > 0).count()
    );
    assert!(!worker.finish(), "諦めた");
}

/// A/B（#3098 の旧アーム = 修正前の形）: 同じ条件で、TTL の手放しが呼び手のスレッドで drop して錠を持ったまま
/// 止まる。その間はワーカーの `next` も錠で待つ（remote daemon のワーカー全員・MCP の HTTP の受けのスレッド）
#[cfg(unix)]
#[test]
fn issue3098_ab_の旧アームはttlの手放しで錠を持ったまま止まる() {
    if tako_core::run_alone!(issue3098_ab_の旧アームはttlの手放しで錠を持ったまま止まる)
    {
        return;
    }
    let Jammed { sup, queued, .. } = jammed(true, 1);
    let sup = Arc::new(sup);
    assert!(
        prune_after_ttl(&sup).is_none(),
        "修正前の形なのに {RETURN_BOUND:?} のうちに返った（条件が揃っていない）"
    );
    let next = {
        let sup = Arc::clone(&sup);
        std::thread::spawn(move || {
            let _ = sup.next(Duration::from_millis(50));
        })
    };
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !next.is_finished(),
        "錠を持ったまま止まっているのに next が返った"
    );
    // 止まったスレッドは子のプロセスの終わりに消える
    drop(queued);
}

/// 受け入れ条件 1（#3098）: 監督の drop（remote daemon の終わり・MCP の HTTP の受けのループが抜けたとき）は、
/// 待ち行列が埋まっていても上限のうちに返り、待ち受けも閉じる（持ち手が閉じ、受け入れのスレッドも居ない）。
/// 背景の手放しも、ソケットが閉じて self-connect が断られて済む
#[cfg(unix)]
#[test]
fn issue3098_監督のdropは待ち行列が埋まっていても止まらずポートを閉じる() {
    if tako_core::run_alone!(issue3098_監督のdropは待ち行列が埋まっていても止まらずポートを閉じる)
    {
        return;
    }
    let Jammed {
        sup,
        port,
        weak,
        queued,
    } = jammed(false, MAX_RETIRED - 1);
    let took = drop_in_thread(sup);
    eprintln!(
        "#3098: 監督の drop（張り直す前 {} 本 + 今の 1 本）が返るまで {took:?}",
        weak.len()
    );
    assert!(
        took.is_some(),
        "監督の drop が {RETURN_BOUND:?} のうちに返らない（self-connect で止まった）"
    );
    let closing = Instant::now();
    assert!(
        wait_until(|| refused(port), BUDGET),
        "監督を drop しても待ち受けが閉じない"
    );
    eprintln!(
        "#3098: drop の後、待ち受けが閉じるまで {:?}",
        closing.elapsed()
    );
    assert!(
        wait_until(|| weak.iter().all(|w| w.strong_count() == 0), BUDGET),
        "背景の手放しが済まない（残り {} 本）",
        weak.iter().filter(|w| w.strong_count() > 0).count()
    );
    drop(queued);
}

/// A/B（#3098 の旧アーム）: 同じ条件で、監督の drop が呼び手のスレッドで止まり、その間は待ち受けが開いたまま
/// （誰も受けない。修正前の remote daemon は後片付けの後にここで止まり、LISTEN のまま残りうる）
#[cfg(unix)]
#[test]
fn issue3098_ab_の旧アームは監督のdropで止まり待ち受けが残る() {
    if tako_core::run_alone!(issue3098_ab_の旧アームは監督のdropで止まり待ち受けが残る)
    {
        return;
    }
    let Jammed {
        sup, port, queued, ..
    } = jammed(true, 1);
    assert!(
        drop_in_thread(sup).is_none(),
        "修正前の形なのに {RETURN_BOUND:?} のうちに返った（条件が揃っていない）"
    );
    assert!(!refused(port), "止まっている間に待ち受けが閉じた");
    drop(queued);
}

/// エッジ（#3098）: 張り直す前の Server が 0 個でも、今の Server の drop（自分の待ち受けへ connect する）は待ち行列が
/// 埋まっていて止まらない。持ち手（`keeper`）を `state` より前に宣言してあり、先に閉じてソケットごと閉じるので
/// 断られる（フィールドの宣言の順の守り）。手放しの形（A/B）によらない
#[cfg(unix)]
#[test]
fn issue3098_張り直す前のserverが0個でも監督のdropは止まらない() {
    if tako_core::run_alone!(issue3098_張り直す前のserverが0個でも監督のdropは止まらない)
    {
        return;
    }
    for inline in [false, true] {
        let Jammed {
            sup,
            port,
            weak,
            queued,
        } = jammed(inline, 0);
        assert!(weak.is_empty());
        let took = drop_in_thread(sup);
        assert!(
            took.is_some(),
            "release_inline={inline}: 今の Server の drop で止まった"
        );
        assert!(
            wait_until(|| refused(port), BUDGET),
            "release_inline={inline}: 待ち受けが閉じない"
        );
        drop(queued);
    }
}

/// エッジ（#3098）: 背景の手放しが埋まった待ち行列への connect で待っている間にプロセスが終わっても、終わりは
/// それを待たない（remote daemon は降りた後すぐプロセスを終える）。子のプロセスの時間を親で測る。
/// 測る軸は子の寿命そのもの（機構の観測値へ置き換えられない）なので、通る側（2 秒前後）と落ちる側（上限の
/// 32 本 × connect の期限 = ループバックの実測で約 8 秒 × 32 = 約 4 分）を桁で離し、予算は 30 秒
/// （`test_timing_watchdog` の許可リストに根拠つきで載せてある）
#[cfg(unix)]
#[test]
fn issue3098_背景の手放しが待っている間でもプロセスは終われる() {
    let started = Instant::now();
    if tako_core::run_alone!(issue3098_背景の手放しが待っている間でもプロセスは終われる)
    {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "子のプロセスが背景の手放しを待った: {:?}",
            started.elapsed()
        );
        return;
    }
    let Jammed {
        sup, weak, queued, ..
    } = jammed(false, MAX_RETIRED);
    let sup = Arc::new(sup);
    assert!(prune_after_ttl(&sup).is_some(), "TTL の手放しが返らない");
    // 1 本目の drop が connect で待ち、残りはまだ背景が持っている
    assert!(
        wait_until(|| weak[0].strong_count() == 0, BUDGET),
        "背景の手放しが始まらない"
    );
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        weak[1..].iter().all(|w| w.strong_count() > 0),
        "背景の手放しが待たずに済んだ"
    );
    // 持ち手を開いたまま（= 待ち行列を残したまま）終わる
    std::mem::forget(sup);
    std::mem::forget(queued);
}

/// #3098 の A/B（`TAKO_3098_LEGACY`）は検証プロセスの中でだけ読み、remote daemon と MCP の HTTP の両方の形
/// （`current_for`）へ効く
#[test]
fn issue3098_ab_の門は検証プロセスの内側だけ() {
    if tako_core::run_alone!(issue3098_ab_の門は検証プロセスの内側だけ) {
        return;
    }
    assert!(tako_core::paths::is_verification_process());
    std::env::remove_var(ISSUE3098_LEGACY_ENV);
    assert!(!issue3098_legacy());
    assert!(!AcceptConfig::current().release_inline);
    assert!(
        !AcceptConfig::for_arm(false).release_inline,
        "既定は背景で手放す"
    );
    std::env::set_var(ISSUE3098_LEGACY_ENV, "1");
    assert!(issue3098_legacy());
    assert!(AcceptConfig::current().release_inline);
    assert!(AcceptConfig::current_for(false).release_inline);
    assert!(
        !AcceptConfig::for_arm(false).release_inline,
        "テストの腕は env を読まない"
    );
    for off in ["0", "", "off"] {
        std::env::set_var(ISSUE3098_LEGACY_ENV, off);
        assert!(!issue3098_legacy(), "{off:?}");
    }
}

/// #3147: 受け入れのスレッドが抜けたことを見つけるまでの猶予は、印を読む形でも fd を見る形（修正前）でも同じ
/// （[`DEAD_GRACE`] = 1 秒。見に行く間は [`WATCH_EVERY`] = 250 ms ごと）。実時間は測らず、見張りへ時刻を渡す
#[cfg(unix)]
#[test]
fn issue3147_抜けたことは修正前と同じ猶予で見つける() {
    // 旧アームは待ち受けの fd の番号へ syscall を当てるので、ほかのテストの待ち受けに当たらない子で走らせる
    if tako_core::run_alone!(issue3147_抜けたことは修正前と同じ猶予で見つける) {
        return;
    }
    for watch_fd in [false, true] {
        let (server, endpoint) = loopback();
        let mut cfg = AcceptConfig::for_arm(false);
        cfg.watch_fd = watch_fd;
        let sup = AcceptSupervisor::new(server, &endpoint, cfg);
        // 受け入れのスレッドが居なくなった見張り（別の待ち受けを立てて捨てる）
        let (gone, gone_ep) = loopback();
        let (_keeper, dead) = local_endpoint::adopt_listener(&gone, &gone_ep).expect("引き当てる");
        assert_eq!(sup.accept_alive(Some(&dead)), Some(true), "{watch_fd}");
        drop(gone);
        assert!(
            wait_until(|| sup.accept_alive(Some(&dead)) == Some(false), BUDGET),
            "watch_fd={watch_fd}: 抜けたことが分からない"
        );
        sup.lock().watch = Some(dead);
        let first = sup.epoch + WATCH_EVERY;
        assert!(sup.watch(0, first).is_none(), "{watch_fd}");
        assert!(
            sup.watch(0, first + DEAD_GRACE - WATCH_EVERY).is_none(),
            "watch_fd={watch_fd}: 猶予の前に決めた"
        );
        assert!(sup.lock().pending.is_none());
        assert!(
            matches!(sup.watch(0, first + DEAD_GRACE), Some(Next::Idle)),
            "watch_fd={watch_fd}: 猶予を過ぎても見つけない"
        );
        let cause = sup.lock().pending.as_ref().map(|p| p.cause.clone());
        assert_eq!(cause, Some(Cause::AcceptThreadGone), "{watch_fd}");
    }
}

/// #3147 の A/B（`TAKO_3147_LEGACY`）は検証プロセスの中でだけ読み、remote daemon と MCP の HTTP の両方の形
/// （`current_for`）へ効く。ほかの A/B の腕は変えない
#[test]
fn issue3147_ab_の門は検証プロセスの内側だけ() {
    if tako_core::run_alone!(issue3147_ab_の門は検証プロセスの内側だけ) {
        return;
    }
    assert!(tako_core::paths::is_verification_process());
    std::env::remove_var(ISSUE3147_LEGACY_ENV);
    assert!(!issue3147_legacy());
    assert!(!AcceptConfig::current().watch_fd, "既定は印を読む");
    std::env::set_var(ISSUE3147_LEGACY_ENV, "1");
    assert!(issue3147_legacy());
    assert!(AcceptConfig::current().watch_fd);
    let cfg = AcceptConfig::current_for(false);
    assert!(cfg.watch_fd && !cfg.legacy && !cfg.release_inline);
    assert!(
        !AcceptConfig::for_arm(false).watch_fd,
        "テストの腕は env を読まない"
    );
    for off in ["0", "", "off"] {
        std::env::set_var(ISSUE3147_LEGACY_ENV, off);
        assert!(!issue3147_legacy(), "{off:?}");
    }
}
