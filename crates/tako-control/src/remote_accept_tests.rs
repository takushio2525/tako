//! `remote_accept` の単体テスト（#3060）。fd 表の注入で accept の誤りを起こす実の待ち受けのテストは
//! `remote/accept_tests.rs`（`serve_http_requests` を通す）

use super::*;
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
                    watch: local_endpoint::adopt_listener(&endpoint).map(|(_, w)| w),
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
    let (_keeper, dead) = local_endpoint::adopt_listener(&gone_ep).expect("引き当てる");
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
