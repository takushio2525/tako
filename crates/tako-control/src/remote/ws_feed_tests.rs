//! #3047 の配信の購読と送り出しのテスト（`remote.rs` の子 = `PaneBroadcaster` を直に触る）。
//!
//! 腕は `FeedConfig::current()`（A/B の門）で決まる。`TAKO_3047_LEGACY=1` を付けて走らせると修正前の形
//! （上限の無いキュー・つなぎ直しで外さない・期限なし・受信を読まない）になり、ここのテストは落ちる
//! （= 修正前に落ちることの確かめ）。書き込みの期限だけはテストの時計を短くするために縮める
//! （本番は `remote_ws_feed::WS_WRITE_STALL` = 30 秒。意味は同じ「送信が 1 バイトも進まない時間の上限」）

use super::*;
use crate::remote_ws_feed::{self as feed, FeedConfig, ForwardEnd, FEED_QUEUE_CAP};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};
use tungstenite::protocol::{Role, WebSocket};
use tungstenite::Message;

/// テストの書き込みの期限
const TEST_STALL: Duration = Duration::from_millis(300);
/// 送り出しが抜けるのを待つ上限（テストの時計）
const END_WAIT: Duration = Duration::from_secs(10);
/// 詰まった相手へ積む画面 1 枚の大きさ（ループバックの送受信のバッファを少ない通数で埋める）
const BIG: usize = 256 * 1024;
const WS_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

/// 今の腕の設定（書き込みの期限だけ縮める）
fn cfg() -> FeedConfig {
    let mut c = FeedConfig::current();
    c.write_stall = TEST_STALL;
    c
}

/// 実の待ち受け（`local_endpoint::bind_with_send_stall`）へ WS で繋ぎ、サーバー側で upgrade した箱と、
/// 本番と同じ口で引き当てたソケットを持つ
struct WsPair {
    client: TcpStream,
    stream: Box<dyn tiny_http::ReadWrite + Send>,
    sock: Option<local_endpoint::AdoptedSocket>,
    _server: tiny_http::Server,
}

fn ws_pair(cfg: &FeedConfig) -> WsPair {
    let stall = crate::remote_ws_feed::listener_send_stall().map(|_| cfg.write_stall);
    let (server, ep) =
        local_endpoint::bind_with_send_stall(&local_endpoint::EndpointSpec::Loopback, stall)
            .expect("待ち受けを開ける");
    let port = ep.port().expect("ループバックのポート");
    let mut client = TcpStream::connect(("127.0.0.1", port)).expect("繋がる");
    client
        .write_all(
            format!(
                "GET /ws?pane=1&client=tab1 HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\n\
                 Connection: Upgrade\r\nSec-WebSocket-Key: {WS_KEY}\r\nSec-WebSocket-Version: 13\r\n\
                 Sec-WebSocket-Protocol: {WS_PROTOCOL}\r\n\r\n"
            )
            .as_bytes(),
        )
        .expect("upgrade を送れる");
    let request = server
        .recv_timeout(Duration::from_secs(10))
        .expect("受け取れる")
        .expect("upgrade の要求が届く");
    let peer = request.remote_addr().copied();
    let accept = tungstenite::handshake::derive_accept_key(WS_KEY.as_bytes());
    let response = tiny_http::Response::empty(101)
        .with_header(
            tiny_http::Header::from_bytes(&b"Sec-WebSocket-Accept"[..], accept.as_bytes())
                .expect("固定ヘッダ"),
        )
        .with_header(
            tiny_http::Header::from_bytes(&b"Sec-WebSocket-Protocol"[..], WS_PROTOCOL.as_bytes())
                .expect("固定ヘッダ"),
        );
    let stream = request.upgrade("websocket", response);
    read_head(&mut client);
    // 本番（handle_ws_v2）と同じ: 新しい形だけ引き当てる
    let sock = if cfg.legacy {
        None
    } else {
        local_endpoint::adopt_upgraded_socket(
            SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port)),
            peer.expect("ループバック TCP の相手"),
        )
    };
    WsPair {
        client,
        stream,
        sock,
        _server: server,
    }
}

/// 101 の応答の頭を読み切る（ここから先の WebSocket のフレームは読まない）
fn read_head(client: &mut TcpStream) {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        client.read_exact(&mut b).expect("101 を読める");
        head.push(b[0]);
    }
    assert!(
        head.starts_with(b"HTTP/1.1 101"),
        "{}",
        String::from_utf8_lossy(&head)
    );
}

/// 送り出しのスレッドを立てる
fn spawn_forward(
    pair_stream: Box<dyn tiny_http::ReadWrite + Send>,
    sock: Option<local_endpoint::AdoptedSocket>,
    rx: feed::FeedRx,
    cfg: &FeedConfig,
) -> std::thread::JoinHandle<ForwardEnd> {
    let cfg = cfg.clone();
    std::thread::spawn(move || feed::forward(pair_stream, sock, rx, &cfg))
}

/// 送り出しが抜けるまで（上限つきで）待つ
fn wait_end(handle: &std::thread::JoinHandle<ForwardEnd>, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while !handle.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    handle.is_finished()
}

// ---- AC1: キューの上限と、溢れた後の init ----------------------------------------------------------

#[test]
fn issue3047_読まない購読は上限で頭打ちになり溢れた後の次の1通はinit() {
    let cfg = cfg();
    let mut bc = PaneBroadcaster::new();
    let rx = bc.subscribe("dev-a", Some("tab1"), &cfg);
    bc.broadcast_init("INIT0");
    let n = FEED_QUEUE_CAP * 4;
    for i in 0..n {
        bc.broadcast(&format!("U{i}"));
    }
    let queued = bc.subscribers[0].tx.queued();
    assert!(
        queued <= FEED_QUEUE_CAP,
        "読まない受け取り口へ {n} 通配ると {queued} 通溜まる（上限 {FEED_QUEUE_CAP} で頭打ちにならない）"
    );
    assert!(bc.needs_resync(), "溢れた購読が init を待っていない");
    // broadcaster の次の採取の回: init を待つ購読へだけ新しい init を積む
    bc.resync("INIT1");
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(50)).as_deref(),
        Ok("INIT1"),
        "溢れた後の次の 1 通が init でない = 画面を取り戻せない"
    );
    // その後は差分に戻る
    bc.broadcast("U-after");
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(50)).as_deref(),
        Ok("U-after")
    );
    assert!(!bc.needs_resync());
}

#[test]
fn issue3047_溢れた購読へのinitはほかの購読へ届かない() {
    let cfg = cfg();
    let mut bc = PaneBroadcaster::new();
    let reader = bc.subscribe("dev-a", Some("tab1"), &cfg);
    let stalled = bc.subscribe("dev-b", Some("tab1"), &cfg);
    for i in 0..FEED_QUEUE_CAP * 2 {
        bc.broadcast(&format!("U{i}"));
        // 読む側は毎回受け取る
        assert_eq!(
            reader.recv_timeout(Duration::from_millis(50)),
            Ok(format!("U{i}"))
        );
    }
    assert!(bc.needs_resync(), "読まない側が溢れていない");
    bc.resync("INIT1");
    bc.broadcast("U-next");
    // 読む側には init は届かず、差分がそのまま続く（巻き戻らない）
    assert_eq!(
        reader.recv_timeout(Duration::from_millis(50)).as_deref(),
        Ok("U-next")
    );
    assert_eq!(
        reader.recv_timeout(Duration::from_millis(20)),
        Err(RecvTimeoutError::Timeout)
    );
    // 溢れた側は init → 差分
    assert_eq!(
        stalled.recv_timeout(Duration::from_millis(50)).as_deref(),
        Ok("INIT1")
    );
    assert_eq!(
        stalled.recv_timeout(Duration::from_millis(50)).as_deref(),
        Ok("U-next")
    );
}

// ---- AC3: つなぎ直しで前の購読を外す --------------------------------------------------------------

#[test]
fn issue3047_同じ端末の同じペインのつなぎ直しは前の購読を外す() {
    let cfg = cfg();
    let mut bc = PaneBroadcaster::new();
    // 印なし（修正前の PWA）同士
    let old = bc.subscribe("dev-a", None, &cfg);
    let new = bc.subscribe("dev-a", None, &cfg);
    assert_eq!(
        bc.subscriber_count(),
        1,
        "同じ device_id・同じペインの 2 回目の subscribe で前の購読が外れない"
    );
    assert_eq!(
        old.recv_timeout(Duration::from_millis(20)),
        Err(RecvTimeoutError::Disconnected),
        "前の受け取り口が閉じたと知らない = 前の送り出しが抜けない"
    );
    // 同じタブの印のつなぎ直しも同じ
    let tab_old = bc.subscribe("dev-a", Some("tab1"), &cfg);
    let tab_new = bc.subscribe("dev-a", Some("tab1"), &cfg);
    assert_eq!(
        tab_old.recv_timeout(Duration::from_millis(20)),
        Err(RecvTimeoutError::Disconnected)
    );
    // 別のタブ・別の端末は外さない（同じ端末の 2 つのタブが互いを外し合わない）
    let other_tab = bc.subscribe("dev-a", Some("tab2"), &cfg);
    let other_dev = bc.subscribe("dev-b", Some("tab1"), &cfg);
    assert_eq!(bc.subscriber_count(), 4);
    bc.broadcast("V");
    for rx in [&new, &tab_new, &other_tab, &other_dev] {
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(50)).as_deref(),
            Ok("V")
        );
    }
}

#[test]
fn issue3047_失効した端末の購読は積んであった画面を渡さずに閉じる() {
    let cfg = cfg();
    let mut bc = PaneBroadcaster::new();
    let rx = bc.subscribe("dev-a", Some("tab1"), &cfg);
    bc.broadcast("SECRET");
    bc.drop_device("dev-a");
    assert_eq!(bc.subscriber_count(), 0);
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(20)),
        Err(RecvTimeoutError::Disconnected),
        "revoke の後に積んであった画面を渡している"
    );
}

// ---- AC2: 書き込みの期限 ---------------------------------------------------------------------------

#[test]
fn issue3047_読まない相手への書き込みは期限で抜けて購読も外れる() {
    let cfg = cfg();
    let pair = ws_pair(&cfg);
    #[cfg(unix)]
    assert!(
        cfg.legacy || pair.sock.is_some(),
        "unix のループバック TCP は upgrade 後のソケットを 4 つ組から引き当てられる"
    );
    stalled_peer_case(&cfg, pair);
}

/// 引き当てられない経路（Windows・UDS の形 = 書き手を別スレッドへ出して進みを見張る）を、
/// どの OS でも通す（unix でも引き当てたソケットを捨てて同じ経路へ入れる）
#[test]
fn issue3047_引き当てられない接続も書き込みの期限で抜けて購読も外れる() {
    let cfg = cfg();
    let mut pair = ws_pair(&cfg);
    pair.sock = None;
    stalled_peer_case(&cfg, pair);
}

/// 読まない相手へ画面を積み続け、送り出しが書き込みの期限で抜けて購読が外れるのを確かめる
fn stalled_peer_case(cfg: &FeedConfig, pair: WsPair) {
    let bc = Arc::new(Mutex::new(PaneBroadcaster::new()));
    let rx = bc.lock().unwrap().subscribe("dev-a", Some("tab1"), cfg);
    let handle = spawn_forward(pair.stream, pair.sock, rx, cfg);
    // 採取のループの代わりに画面を積み続ける（init を待つ購読へは init = broadcaster と同じ振る舞い）。
    // 相手は 101 の後は一切読まないので、ループバックのバッファが埋まると送信が進まなくなる
    // キューが上限の 2 倍を超えて伸びた（= 上限が効いていない旧アームの形が見えた）ら、それ以上は積まない
    // （メモリを実際に膨らませない。上限が効いていればここへは来ない）
    let big = "x".repeat(BIG);
    let started = Instant::now();
    let mut pushed = 0usize;
    while !handle.is_finished() && started.elapsed() < END_WAIT {
        let mut g = bc.lock().unwrap();
        let grown = g
            .subscribers
            .first()
            .is_some_and(|s| s.tx.queued() > FEED_QUEUE_CAP * 2);
        if grown {
            // 積まずに待つ
        } else if g.needs_resync() {
            g.resync(&big);
            pushed += 1;
        } else {
            g.broadcast(&big);
            pushed += 1;
        }
        drop(g);
        std::thread::sleep(Duration::from_millis(20));
    }
    let finished = handle.is_finished();
    let queued = bc
        .lock()
        .unwrap()
        .subscribers
        .first()
        .map(|s| s.tx.queued())
        .unwrap_or(0);
    // 後片付け（旧アームで落ちる場合も送り出しを抜けさせる）: 相手を閉じれば書き込みが失敗する
    let _ = pair.client.shutdown(std::net::Shutdown::Both);
    drop(pair.client);
    assert!(
        finished,
        "{END_WAIT:?} 待っても ws.send が戻らない（書き込みの期限 {TEST_STALL:?} が効いていない）。\
         積んだ {pushed} 回・キューに {queued} 通"
    );
    assert_eq!(handle.join().expect("送り出し"), ForwardEnd::WriteFailed);
    assert!(
        queued <= FEED_QUEUE_CAP,
        "詰まっている間にキューが {queued} 通まで伸びた"
    );
    let mut g = bc.lock().unwrap();
    assert_eq!(g.subscriber_count(), 0, "送り出しが抜けたのに購読が残る");
    // 次の配信で一覧からも消える
    g.broadcast("after");
    assert!(g.subscribers.is_empty());
}

// ---- AC4: 相手の Close / Ping ----------------------------------------------------------------------

/// 受信を読むのは upgrade 後のソケットを引き当てられたときだけ（unix のループバック TCP）。
/// Windows は引き当てない（`local_endpoint::adopt_upgraded_socket` の説明）ので、相手の Close は
/// 次の書き込みの失敗で知る（このテストの対象外）
#[cfg(unix)]
#[test]
fn issue3047_相手のcloseで送り出しが抜けて購読が外れる() {
    let cfg = cfg();
    let pair = ws_pair(&cfg);
    let bc = Arc::new(Mutex::new(PaneBroadcaster::new()));
    let rx = bc.lock().unwrap().subscribe("dev-a", Some("tab1"), &cfg);
    let handle = spawn_forward(pair.stream, pair.sock, rx, &cfg);
    // クライアントは WebSocket の Close だけ送る（TCP は閉じない = 書き込みの失敗では気づけない形）
    let mut client = WebSocket::from_raw_socket(pair.client, Role::Client, None);
    client.close(None).expect("Close を送れる");
    let ended = wait_end(&handle, Duration::from_secs(5));
    if !ended {
        // 旧アームで落ちる場合の後片付け: 購読を外せば送り出しは抜ける
        bc.lock().unwrap().drop_device("dev-a");
    }
    assert!(
        ended,
        "相手の Close から 5 秒たっても送り出しが抜けない（受信を読んでいない）"
    );
    assert_eq!(handle.join().expect("送り出し"), ForwardEnd::PeerClosed);
    assert_eq!(
        bc.lock().unwrap().subscriber_count(),
        0,
        "相手が閉じたのに購読が残る"
    );
    // Close の返事が届く（クライアント側の閉じる手順が終わる）
    client
        .get_mut()
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("読みの上限");
    loop {
        match client.read() {
            Ok(Message::Close(_)) | Err(tungstenite::Error::ConnectionClosed) => break,
            Ok(_) => continue,
            Err(e) => panic!("Close の返事が届かない: {e}"),
        }
    }
}

#[cfg(unix)]
#[test]
fn issue3047_相手のpingにpongを返す() {
    let cfg = cfg();
    let pair = ws_pair(&cfg);
    let bc = Arc::new(Mutex::new(PaneBroadcaster::new()));
    let rx = bc.lock().unwrap().subscribe("dev-a", Some("tab1"), &cfg);
    let handle = spawn_forward(pair.stream, pair.sock, rx, &cfg);
    let mut client = WebSocket::from_raw_socket(pair.client, Role::Client, None);
    client
        .send(Message::Ping(b"tako-3047".to_vec().into()))
        .expect("Ping を送れる");
    client
        .get_mut()
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("読みの上限");
    let pong = loop {
        match client.read() {
            Ok(Message::Pong(p)) => break Some(p),
            Ok(_) => continue,
            Err(_) => break None,
        }
    };
    bc.lock().unwrap().drop_device("dev-a");
    assert!(wait_end(&handle, END_WAIT));
    assert_eq!(
        pong.as_deref(),
        Some(&b"tako-3047"[..]),
        "Ping に Pong が返らない（受信を読んでいない）"
    );
}

/// 送りの失敗が「サーバーが先に切った」ことによるものか（#3058）。
///
/// サーバーは上限を超えるフレームの頭を読んだ時点で、読み残しのあるソケットを閉じる。カーネルは RST を返すので、
/// クライアントがまだ書き終えていなければ書き込みが ECONNRESET / EPIPE で失敗する（Windows は
/// WSAECONNRESET / WSAECONNABORTED）。書き終えるのと切られるのとどちらが先かはソケットのバッファと
/// スケジューリング次第なので、この 3 種類は許し、それ以外の失敗だけを落とす
#[cfg(unix)]
fn cut_by_server(e: &tungstenite::Error) -> bool {
    use std::io::ErrorKind;
    matches!(
        e,
        tungstenite::Error::Io(io) if matches!(
            io.kind(),
            ErrorKind::ConnectionReset | ErrorKind::BrokenPipe | ErrorKind::ConnectionAborted
        )
    )
}

/// 受信を読むようにしたので、相手からの大きなフレームは組み立てずに切る（プッシュ専用 = 来るのは Close / Ping だけ）。
/// 送りは書き終える前に切られうる（#3058）ので、切られた失敗は許し、切ったことは送り出しの終わり方で確かめる
#[cfg(unix)]
#[test]
fn issue3047_相手からの大きなフレームは組み立てずに切る() {
    let cfg = cfg();
    let pair = ws_pair(&cfg);
    let bc = Arc::new(Mutex::new(PaneBroadcaster::new()));
    let rx = bc.lock().unwrap().subscribe("dev-a", Some("tab1"), &cfg);
    let handle = spawn_forward(pair.stream, pair.sock, rx, &cfg);
    let mut client = WebSocket::from_raw_socket(pair.client, Role::Client, None);
    match client.send(Message::text("x".repeat(256 * 1024))) {
        Ok(()) => {}
        // クライアントが書き終える前にサーバーが切った（#3058）。切ったこと自体は下の判定（ReadFailed・購読 0）で確かめる
        Err(e) if cut_by_server(&e) => {}
        Err(e) => panic!("サーバーが切った以外の理由で送れない: {e:?}"),
    }
    let ended = wait_end(&handle, Duration::from_secs(5));
    if !ended {
        bc.lock().unwrap().drop_device("dev-a");
    }
    assert!(ended, "上限を超えるフレームを受けても送り出しが抜けない");
    assert_eq!(handle.join().expect("送り出し"), ForwardEnd::ReadFailed);
    assert_eq!(bc.lock().unwrap().subscriber_count(), 0);
}

// ---- AC6: ふつうに読む相手には同じ順序・内容で届く ------------------------------------------------

#[test]
fn issue3047_ふつうに読む相手には同じ順序と内容で届く() {
    let cfg = cfg();
    let pair = ws_pair(&cfg);
    let bc = Arc::new(Mutex::new(PaneBroadcaster::new()));
    let rx = bc.lock().unwrap().subscribe("dev-a", Some("tab1"), &cfg);
    let handle = spawn_forward(pair.stream, pair.sock, rx, &cfg);
    let mut client = WebSocket::from_raw_socket(pair.client, Role::Client, None);
    client
        .get_mut()
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("読みの上限");
    let mut sent = Vec::new();
    let mut got = Vec::new();
    {
        let mut g = bc.lock().unwrap();
        let init = json!({ "type": "init", "history": ["h"], "screen": ["s0"] }).to_string();
        g.broadcast_init(&init);
        sent.push(init);
    }
    for round in 0..8 {
        // 1 回に積むのは上限より少ない数（読む相手の普段の流れ）
        for i in 0..8 {
            let msg = json!({ "type": "update", "pushed": [format!("r{round}-{i}")], "screen": [format!("s{round}-{i}")] })
                .to_string();
            bc.lock().unwrap().broadcast(&msg);
            sent.push(msg);
        }
        while got.len() < sent.len() {
            match client.read().expect("届く") {
                Message::Text(t) => got.push(t.to_string()),
                _ => continue,
            }
        }
    }
    bc.lock().unwrap().drop_device("dev-a");
    assert!(wait_end(&handle, END_WAIT));
    assert_eq!(handle.join().expect("送り出し"), ForwardEnd::Unsubscribed);
    assert_eq!(got, sent, "読む相手へ届く順序・内容が変わった");
}
