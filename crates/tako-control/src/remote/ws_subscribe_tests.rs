//! #3074 の「動いている broadcaster へ後から来た購読」のテスト（`remote.rs` の子 = `PaneBroadcaster` と
//! 採取のループ `broadcaster_loop` を直に回す）。
//!
//! 3 層で確かめる:
//! - **購読キューの単位**: `broadcast_init("INIT@t0")` → `broadcast("U1")` → `broadcast("U2")` の後に来た購読の
//!   最初の 1 通（Issue の手順そのもの）
//! - **採取のループの単位**: 偽のペイン（[`FakePane`]。tmux の `#{history_size}` と `capture-pane -S -N` の
//!   振る舞いを写す）で本物の `broadcaster_loop` を回し、後から来た購読の最初の init の history / screen と、
//!   各購読が init + 差分から組み立てた履歴が偽のペインの全履歴と一致する（重複・欠けが無い）こと
//! - **実の tmux**（unix・本物の tmux があるときだけ。`tmux_test_gate`）: 隔離ソケットのペインで同じループを回し、
//!   ペインへ流した行が後から来た購読の最初の init に入ること
//!
//! 腕は `PaneBroadcaster::for_arm` で両方を同じテストの中で走らせる（旧アーム = 修正前の形 = 最後の init を積む）。

use super::*;
use crate::remote_ws_feed::{FeedConfig, FeedRx};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

/// 届くのを待つ上限（採取の間隔 250ms の数十倍。混み合った CI でも足りる長さ）
const WAIT: Duration = Duration::from_secs(10);
/// 「届かない」を見る窓（採取の 4 回ぶん）
const QUIET: Duration = Duration::from_millis(1000);

fn cfg() -> FeedConfig {
    FeedConfig::for_arm(false)
}

// ---- 偽のペイン ------------------------------------------------------------------------------------

/// 偽のペインの中身（端末のふるまい: 画面は `rows` 行。溢れた最上段は履歴へ押し出す）
struct FakeState {
    history: Vec<String>,
    screen: Vec<String>,
    cols: u32,
    rows: u32,
    fail: bool,
}

#[derive(Clone)]
struct FakePane(Arc<Mutex<FakeState>>);

impl FakePane {
    fn new(cols: u32, rows: u32) -> Self {
        Self(Arc::new(Mutex::new(FakeState {
            history: Vec::new(),
            screen: Vec::new(),
            cols,
            rows,
            fail: false,
        })))
    }

    /// 1 行出す（画面の下へ足し、溢れたら最上段を履歴へ押し出す）
    fn print(&self, line: &str) {
        let mut st = self.0.lock().unwrap();
        st.screen.push(line.to_string());
        while st.screen.len() > st.rows as usize {
            let top = st.screen.remove(0);
            st.history.push(top);
        }
    }

    fn print_n(&self, prefix: &str, n: usize) {
        for i in 1..=n {
            self.print(&format!("{prefix}-{i:03}"));
        }
    }

    fn resize(&self, cols: u32) {
        self.0.lock().unwrap().cols = cols;
    }

    fn set_fail(&self, fail: bool) {
        self.0.lock().unwrap().fail = fail;
    }

    /// 今の (履歴, 画面)
    fn content(&self) -> (Vec<String>, Vec<String>) {
        let st = self.0.lock().unwrap();
        (st.history.clone(), st.screen.clone())
    }

    /// `ws_snapshot` と同じ形のスナップショット（履歴は末尾から最大 `back` 行）
    fn snapshot(&self, back: u64) -> Result<PaneSnapshot, String> {
        let st = self.0.lock().unwrap();
        if st.fail {
            return Err("偽のペインが消えた".to_string());
        }
        let take = (back as usize).min(st.history.len());
        let mut lines = st.history[st.history.len() - take..].to_vec();
        lines.extend(st.screen.iter().cloned());
        Ok(PaneSnapshot {
            history_size: st.history.len() as u64,
            cursor_x: 0,
            cursor_y: st.screen.len().saturating_sub(1) as u32,
            cols: st.cols,
            rows: st.rows,
            lines,
            history_lines: take,
        })
    }
}

/// 回っている採取のループ（drop で止めて待つ）
struct Running {
    bc: Arc<Mutex<PaneBroadcaster>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    _map: BroadcasterMap,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// `get_or_create_broadcaster` と同じ組み立て（broadcaster を map に置き、1 本目を購読し、採取のループを起こす）を、
/// 腕と採取の口を指定して行う
fn start_loop(
    pane: &str,
    legacy: bool,
    snapshot: impl FnMut(u64) -> Result<PaneSnapshot, String> + Send + 'static,
    first: (&str, Option<&str>),
) -> (Running, FeedRx) {
    let map = new_broadcaster_map();
    let bc = Arc::new(Mutex::new(PaneBroadcaster::for_arm(legacy)));
    map.lock().unwrap().insert(pane.to_string(), bc.clone());
    let rx = bc.lock().unwrap().subscribe(first.0, first.1, &cfg());
    let shutdown = Arc::new(AtomicBool::new(false));
    let handle = {
        let bc = bc.clone();
        let shutdown = shutdown.clone();
        let map_weak = Arc::downgrade(&map);
        let pane = pane.to_string();
        std::thread::spawn(move || broadcaster_loop(bc, &pane, snapshot, shutdown, map_weak))
    };
    (
        Running {
            bc,
            shutdown,
            handle: Some(handle),
            _map: map,
        },
        rx,
    )
}

// ---- 受け取った側の組み立て ----------------------------------------------------------------------------

/// 購読 1 本が受け取ったものから組み立てた端末（PWA と同じ: init で作り直し、update の pushed を履歴へ足し画面を置き換える）
#[derive(Default)]
struct Model {
    history: Vec<String>,
    screen: Vec<String>,
    /// 受け取った init の本文（順に）
    inits: Vec<String>,
    /// 受け取った update の数
    updates: usize,
    errors: usize,
}

fn lines_of(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|s| s.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

impl Model {
    fn apply(&mut self, raw: &str) {
        let v: Value = serde_json::from_str(raw).expect("配信は JSON");
        match v["type"].as_str() {
            Some("init") => {
                self.history = lines_of(&v["history"]);
                self.screen = lines_of(&v["screen"]);
                self.inits.push(raw.to_string());
            }
            Some("update") => {
                self.history.extend(lines_of(&v["pushed"]));
                self.screen = lines_of(&v["screen"]);
                self.updates += 1;
            }
            Some("error") => self.errors += 1,
            _ => {}
        }
    }

    /// 届いている分をすべて当てる（`wait` だけ待つ）
    fn drain(&mut self, rx: &FeedRx, wait: Duration) {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left.max(Duration::from_millis(1))) {
                Ok(msg) => self.apply(&msg),
                Err(_) => return,
            }
            if Instant::now() >= deadline {
                return;
            }
        }
    }

    /// 偽のペインの今の中身（履歴 + 画面）に揃うまで受け取る（`wait` まで）。揃えば true
    fn catch_up(&mut self, rx: &FeedRx, pane: &FakePane, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        loop {
            let (history, screen) = pane.content();
            if self.history == history && self.screen == screen {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            if let Ok(msg) = rx.recv_timeout(Duration::from_millis(50)) {
                self.apply(&msg);
            }
        }
    }
}

/// 最初の 1 通（keepalive は読み飛ばす）を待つ
fn first_message(rx: &FeedRx, wait: Duration) -> Option<String> {
    let deadline = Instant::now() + wait;
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(msg) if msg.contains("\"keepalive\"") => continue,
            Ok(msg) => return Some(msg),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
    None
}

// ---- AC1: 購読キューの単位（Issue の手順） --------------------------------------------------------

#[test]
fn issue3074_後から来た購読の最初の1通は最後のinitではなく次の採取のinit() {
    let cfg = cfg();

    // 旧アーム（修正前の形）: 最初の 1 通が最後の init（U1・U2 を含まない）
    let mut old = PaneBroadcaster::for_arm(true);
    let _a = old.subscribe("dev-a", Some("tab1"), &cfg);
    old.broadcast_init("INIT@t0");
    old.broadcast("U1");
    old.broadcast("U2");
    let b = old.subscribe("dev-b", Some("tab2"), &cfg);
    assert_eq!(
        b.recv_timeout(Duration::from_millis(20)).as_deref(),
        Ok("INIT@t0"),
        "旧アームは修正前と同じく最後の init をそのまま渡す（A/B の前提）"
    );
    assert!(!old.needs_resync(), "旧アームは新しい init を作らせない");

    // 新しい形: 最後の init は渡さず「init 待ち」で始める
    let mut bc = PaneBroadcaster::for_arm(false);
    let a = bc.subscribe("dev-a", Some("tab1"), &cfg);
    bc.broadcast_init("INIT@t0");
    bc.broadcast("U1");
    bc.broadcast("U2");
    let b = bc.subscribe("dev-b", Some("tab2"), &cfg);
    assert_eq!(
        b.recv_timeout(Duration::from_millis(20)),
        Err(RecvTimeoutError::Timeout),
        "後から来た購読へ最後の init（U1・U2 を含まない古い画面）を渡している"
    );
    assert!(
        bc.needs_resync(),
        "後から来た購読が init を待っていない = 採取のループが新しい init を作らない"
    );
    // init を待つ間の差分は積まない（init より前の差分は意味を持たない）
    bc.broadcast("U3");
    // 採取のループの次の回: 同じ採取から、ほかの購読への差分とこの購読への init を組む
    bc.broadcast("U4");
    bc.resync("INIT@t4");
    assert_eq!(
        b.recv_timeout(Duration::from_millis(50)).as_deref(),
        Ok("INIT@t4"),
        "後から来た購読の最初の 1 通が次の採取の init でない"
    );
    assert!(!bc.needs_resync());
    // その後は差分
    bc.broadcast("U5");
    assert_eq!(
        b.recv_timeout(Duration::from_millis(50)).as_deref(),
        Ok("U5")
    );
    // 先に居た購読には init が重ねて届かない（差分が順に続く）
    let got: Vec<String> =
        std::iter::from_fn(|| a.recv_timeout(Duration::from_millis(20)).ok()).collect();
    assert_eq!(got, ["INIT@t0", "U1", "U2", "U3", "U4", "U5"]);
}

#[test]
fn issue3074_initをまだ配っていないbroadcasterの最初の購読はそのまま最初のinitを受け取る() {
    // 採取のループの 1 回目より前に来た購読（get_or_create_broadcaster が作った直後）は init 待ちにしない
    // （1 回目の init をそのまま受け取る。init 待ちだと 1 回目の採取が失敗したときの error が届かない）
    for legacy in [false, true] {
        let mut bc = PaneBroadcaster::for_arm(legacy);
        let a = bc.subscribe("dev-a", Some("tab1"), &cfg());
        assert!(!bc.needs_resync(), "legacy={legacy}");
        bc.broadcast(r#"{"type":"error","message":"x"}"#);
        assert_eq!(
            a.recv_timeout(Duration::from_millis(20)).as_deref(),
            Ok(r#"{"type":"error","message":"x"}"#),
            "legacy={legacy}: 最初の購読へ 1 回目の採取の失敗が届かない"
        );
    }
}

#[test]
fn issue3074_同じタブのつなぎ直しも最後のinitではなく次の採取のinitから始まる() {
    let cfg = cfg();
    let mut bc = PaneBroadcaster::for_arm(false);
    let old = bc.subscribe("dev-a", Some("tab1"), &cfg);
    bc.broadcast_init("INIT@t0");
    bc.broadcast("U1");
    let new = bc.subscribe("dev-a", Some("tab1"), &cfg);
    assert_eq!(
        old.recv_timeout(Duration::from_millis(20)),
        Err(RecvTimeoutError::Disconnected),
        "つなぎ直しで前の購読が外れていない（#3047）"
    );
    assert_eq!(
        new.recv_timeout(Duration::from_millis(20)),
        Err(RecvTimeoutError::Timeout),
        "つなぎ直した購読へ最後の init を渡している"
    );
    bc.resync("INIT@t1");
    assert_eq!(
        new.recv_timeout(Duration::from_millis(20)).as_deref(),
        Ok("INIT@t1")
    );
}

#[test]
fn issue3074_新しい形はinitの本文を抱えない() {
    let mut bc = PaneBroadcaster::for_arm(false);
    let _a = bc.subscribe("dev-a", None, &cfg());
    bc.broadcast_init(&"x".repeat(64 * 1024));
    bc.resync("INIT@t1");
    assert!(bc.init_made);
    assert!(
        bc.legacy_last_init.is_none(),
        "新しい形が init の本文を覚えている（ペインごとに履歴 2000 行ぶんを抱え続ける）"
    );
    let mut old = PaneBroadcaster::for_arm(true);
    old.broadcast_init("INIT@t0");
    assert_eq!(old.legacy_last_init.as_deref(), Some("INIT@t0"));
}

// ---- AC1 / AC3: 採取のループの単位（偽のペイン） ----------------------------------------------------

/// 1 本目を購読 → ペインへ行を流す → 2 本目を購読 → さらに流す、の顛末
struct LateCase {
    /// 1 本目の最初の init
    first_init: String,
    /// 2 本目の最初の 1 通
    late_first: Option<String>,
    first: Model,
    late: Model,
    /// 1 本目・2 本目がペインの中身（履歴 + 画面）に揃ったか
    first_caught_up: bool,
    late_caught_up: bool,
    /// 2 本目を購読した時点のペインの (履歴, 画面)
    at_subscribe: (Vec<String>, Vec<String>),
}

fn late_case(legacy: bool) -> LateCase {
    let pane = FakePane::new(40, 5);
    pane.print_n("h0", 8);
    let snap = pane.clone();
    let (run, a) = start_loop(
        "p3074",
        legacy,
        move |b| snap.snapshot(b),
        ("dev-a", Some("tab1")),
    );
    let first_init = first_message(&a, WAIT).expect("1 本目に init が届く");
    let mut first = Model::default();
    first.apply(&first_init);
    assert_eq!(first.inits.len(), 1, "1 本目の最初の 1 通が init でない");

    // ペインへ流す（U1・U2 … = 最後の init より後に履歴へ押し出される行）。1 本目が追いつくのを待つ
    pane.print_n("U", 30);
    assert!(
        first.catch_up(&a, &pane, WAIT),
        "1 本目が流した行に追いつかない"
    );

    // 2 本目（別の端末）を購読
    let at_subscribe = pane.content();
    let b = run
        .bc
        .lock()
        .unwrap()
        .subscribe("dev-b", Some("tab2"), &cfg());
    let late_first = first_message(&b, WAIT);
    let mut late = Model::default();
    if let Some(m) = &late_first {
        late.apply(m);
    }

    // さらに流す（2 本目が来た後の差分の順序・重複・欠け）
    pane.print_n("V", 12);
    let first_caught_up = first.catch_up(&a, &pane, WAIT);
    // 旧アームの 2 本目は履歴が抜けたまま揃わない（= 修正前の形）ので、待つのは採取の数回ぶんにとどめる
    let late_wait = if legacy { QUIET * 2 } else { WAIT };
    let late_caught_up = late.catch_up(&b, &pane, late_wait);
    // 落ち着いた後に init が重ねて届いていないか
    first.drain(&a, QUIET);
    late.drain(&b, QUIET);
    drop(run);
    LateCase {
        first_init,
        late_first,
        first,
        late,
        first_caught_up,
        late_caught_up,
        at_subscribe,
    }
}

#[test]
fn issue3074_採取のループで後から来た購読の最初のinitに流した行と今の画面が入る() {
    // 修正前の形: 2 本目の最初の 1 通は 1 本目の最初の init（流した行の前）そのもの
    let old = late_case(true);
    let old_first = old
        .late_first
        .as_deref()
        .expect("旧アームも 2 本目に何か届く");
    assert_eq!(
        old_first, old.first_init,
        "旧アームの 2 本目の最初の 1 通が最後の init でない（A/B の前提）"
    );
    assert!(
        !old.late.history.iter().any(|l| l == "U-001"),
        "旧アームの 2 本目の履歴に流した行が入っている（A/B の前提が崩れた）"
    );
    assert!(
        !old.late_caught_up,
        "旧アームの 2 本目がペインの全履歴に揃った（修正前は抜けたまま = A/B の前提が崩れた）"
    );

    // 新しい形: 2 本目の最初の 1 通は、購読した時点の採取から作った init
    let new = late_case(false);
    let late_first = new.late_first.as_deref().expect("2 本目に init が届かない");
    let v: Value = serde_json::from_str(late_first).expect("JSON");
    assert_eq!(
        v["type"], "init",
        "2 本目の最初の 1 通が init でない: {late_first}"
    );
    let (history, screen) = &new.at_subscribe;
    assert_eq!(
        lines_of(&v["history"]),
        *history,
        "2 本目の最初の init の history が購読した時点のペインの履歴と違う（流した行が抜けている）"
    );
    assert!(
        lines_of(&v["history"]).iter().any(|l| l == "U-001"),
        "流した行（U-001）が 2 本目の最初の init に無い"
    );
    assert_eq!(
        lines_of(&v["screen"]),
        *screen,
        "2 本目の最初の init の screen が今の画面でない"
    );
    assert_ne!(
        late_first, new.first_init,
        "2 本目へ最後の init を渡している"
    );

    // AC3: どちらの購読も init + 差分でペインの全履歴と画面に揃う（重複・欠けが無い）
    assert!(
        new.first_caught_up,
        "1 本目の履歴がペインと揃わない（2 本目の購読で差分が重なったか抜けた）: 組み立て {} 行 / ペイン {} 行",
        new.first.history.len(),
        new.at_subscribe.0.len()
    );
    assert!(
        new.late_caught_up,
        "2 本目の履歴がペインと揃わない: 組み立て {} 行",
        new.late.history.len()
    );
    // AC3: 2 本目が来ても 1 本目に init は重ねて届かない
    assert_eq!(
        new.first.inits.len(),
        1,
        "2 本目の購読で 1 本目にも init が届いた（1 本目の画面が作り直される）"
    );
    assert_eq!(new.late.inits.len(), 1, "2 本目に init が 2 回届いた");
    assert_eq!(new.first.errors + new.late.errors, 0);
}

#[test]
fn issue3074_購読がすべて外れた直後の再購読も次の採取のinitから始まる() {
    let pane = FakePane::new(40, 5);
    pane.print_n("h0", 8);
    let snap = pane.clone();
    let (run, a) = start_loop(
        "p3074r",
        false,
        move |b| snap.snapshot(b),
        ("dev-a", Some("tab1")),
    );
    let mut first = Model::default();
    first.apply(&first_message(&a, WAIT).expect("1 本目に init"));
    pane.print_n("U", 10);
    assert!(first.catch_up(&a, &pane, WAIT));
    // 最後の購読が抜けたのと同じ採取の回のうちに再購読する（ループは購読 0 を見る前 = broadcaster はまだ回っている）
    let b = {
        let mut g = run.bc.lock().unwrap();
        drop(a);
        g.subscribe("dev-a", Some("tab9"), &cfg())
    };
    let msg = first_message(&b, WAIT).expect("再購読に init が届かない");
    let mut late = Model::default();
    late.apply(&msg);
    assert_eq!(
        late.inits.len(),
        1,
        "再購読の最初の 1 通が init でない: {msg}"
    );
    let (history, screen) = pane.content();
    assert_eq!(
        late.history, history,
        "再購読の init が古い（流した行が抜けている）"
    );
    assert_eq!(late.screen, screen);
}

#[test]
fn issue3074_大きさが変わった直後の購読はinitを1回だけ受け取る() {
    let pane = FakePane::new(40, 5);
    pane.print_n("h0", 8);
    let snap = pane.clone();
    let (run, a) = start_loop(
        "p3074s",
        false,
        move |b| snap.snapshot(b),
        ("dev-a", Some("tab1")),
    );
    let mut first = Model::default();
    first.apply(&first_message(&a, WAIT).expect("1 本目に init"));
    // ループが大きさの変化を見る前に購読する（同じロックの中で変えて購読する）
    let b = {
        let mut g = run.bc.lock().unwrap();
        pane.resize(60);
        g.subscribe("dev-b", Some("tab2"), &cfg())
    };
    let msg = first_message(&b, WAIT).expect("2 本目に init");
    let v: Value = serde_json::from_str(&msg).expect("JSON");
    assert_eq!(v["type"], "init");
    assert_eq!(
        v["size"]["cols"], 60,
        "2 本目の最初の init が変わる前の大きさ（古い init）: {msg}"
    );
    let mut late = Model::default();
    late.apply(&msg);
    late.drain(&b, QUIET);
    assert_eq!(late.inits.len(), 1, "2 本目に init が重ねて届いた");
    // 1 本目は大きさの変化で作り直す init を 1 回受け取る（修正前と同じ）
    first.drain(&a, QUIET);
    assert_eq!(first.inits.len(), 2);
    drop(run);
}

#[test]
fn issue3074_採取の失敗はinitを待つ前の最初の購読へ届く() {
    // broadcaster が作られた直後（init をまだ配っていない）の購読は、1 回目の採取の失敗を error で受け取る（修正前と同じ）
    let pane = FakePane::new(40, 5);
    pane.set_fail(true);
    let snap = pane.clone();
    let (run, a) = start_loop(
        "p3074e",
        false,
        move |b| snap.snapshot(b),
        ("dev-a", Some("tab1")),
    );
    let msg = first_message(&a, WAIT).expect("error が届く");
    assert!(msg.contains("\"error\""), "{msg}");
    drop(run);
}

// ---- AC2: 実の tmux（隔離ソケット）で同じループを回す ----------------------------------------------

/// 実の tmux の 1 ペイン（隔離ソケット・`-f /dev/null`・シェルは `/bin/sh`）
#[cfg(unix)]
struct RealTmux {
    socket: String,
}

#[cfg(unix)]
impl RealTmux {
    fn tmux(&self, args: &[&str]) -> std::process::Output {
        tako_core::tmux::tmux_command(Some(&self.socket))
            .args(args)
            .env("SHELL", "/bin/sh")
            .env_remove("ENV")
            .output()
            .expect("tmux を実行できる")
    }

    fn new_session(&self, name: &str) {
        let out = self.tmux(&[
            "-f",
            tako_core::tmux::NO_USER_CONF,
            "new-session",
            "-d",
            "-x",
            "80",
            "-y",
            "24",
            "-s",
            name,
            "env PS1='$ ' /bin/sh",
        ]);
        assert!(
            out.status.success(),
            "tmux new-session が失敗した: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn send(&self, target: &str, keys: &str) {
        let out = self.tmux(&["send-keys", "-t", target, keys, "Enter"]);
        assert!(out.status.success(), "send-keys が失敗した");
    }

    /// 今の (履歴, 画面)（ループと同じ `capture-pane -e`）
    fn content(&self, target: &str) -> (Vec<String>, Vec<String>) {
        let snap = ws_snapshot(&self.socket, target, 100_000).expect("採れる");
        (snap.history().to_vec(), snap.screen().to_vec())
    }
}

#[cfg(unix)]
impl Drop for RealTmux {
    fn drop(&mut self) {
        // サーバーごと落とし、ソケットファイルも消す（残骸を /tmp へ溜めない。#1192）
        tako_core::tmux_backend::kill_server(&self.socket);
    }
}

/// 実の tmux での顛末
#[cfg(unix)]
struct RealLate {
    /// 1 本目の最初の init
    first_init: Value,
    /// 2 本目の最初の 1 通
    late_first: Value,
    /// 2 本目を購読した時点のペインの (履歴, 画面)
    at_subscribe: (Vec<String>, Vec<String>),
    /// 1 本目が受け取ったもの（2 本目の購読の後まで）
    first: Model,
}

/// 1 本目を購読 → ペインへ 50 行流す → 2 本目を購読、の 2 本目の最初の 1 通と、そのときのペインの中身
#[cfg(unix)]
fn real_late_case(tmux: &RealTmux, session: &str, legacy: bool) -> RealLate {
    tmux.new_session(session);
    let target = tako_core::tmux::exact_target(&format!("{session}:0.0"));
    // プロンプトが出るまで待つ（シェルの起動前の空の画面で init を作らない）
    let deadline = Instant::now() + WAIT;
    while !tmux.content(&target).1.iter().any(|l| l.starts_with('$')) {
        assert!(Instant::now() < deadline, "シェルのプロンプトが出ない");
        std::thread::sleep(Duration::from_millis(50));
    }
    let socket = tmux.socket.clone();
    let snap_target = target.clone();
    let (run, a) = start_loop(
        &format!("{session}:0.0"),
        legacy,
        move |back| ws_snapshot(&socket, &snap_target, back),
        ("dev-a", Some("tab1")),
    );
    let first_init = first_message(&a, WAIT).expect("1 本目に init が届く");
    let mut first = Model::default();
    first.apply(&first_init);

    // 50 行流し、ペインが落ち着いて 1 本目が追いつくのを待つ
    tmux.send(
        &target,
        "i=1; while [ $i -le 50 ]; do echo L3074-$i; i=$((i+1)); done",
    );
    let deadline = Instant::now() + WAIT;
    loop {
        let (history, screen) = tmux.content(&target);
        let done = screen.iter().any(|l| l == "L3074-50")
            && screen.last().is_some_and(|l| l.starts_with('$'));
        if done && first.history == history && first.screen == screen {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "1 本目が流した 50 行に追いつかない（組み立て {} 行 / ペイン {} 行）",
            first.history.len(),
            history.len()
        );
        if let Ok(msg) = a.recv_timeout(Duration::from_millis(50)) {
            first.apply(&msg);
        }
    }
    let at_subscribe = tmux.content(&target);
    let b = run
        .bc
        .lock()
        .unwrap()
        .subscribe("dev-b", Some("tab2"), &cfg());
    let late_first = first_message(&b, WAIT).expect("2 本目に何か届く");
    first.drain(&a, QUIET);
    drop(run);
    RealLate {
        first_init: serde_json::from_str(&first_init).expect("JSON"),
        late_first: serde_json::from_str(&late_first).expect("JSON"),
        at_subscribe,
        first,
    }
}

#[cfg(unix)]
#[test]
fn issue3074_実のtmuxで後から来た購読の最初のinitに流した行が入る() {
    if !tako_core::tmux_test_gate::real_tmux() {
        return;
    }
    let tmux = RealTmux {
        socket: format!("tako-e2e-3074-{}", std::process::id()),
    };

    // 修正前の形: 2 本目の最初の 1 通は 1 本目の最初の init（流す前）= 流した行が無い
    let old = real_late_case(&tmux, "s3074old", true);
    assert_eq!(
        old.late_first, old.first_init,
        "旧アームの 2 本目の最初の 1 通が最後の init でない（A/B の前提）"
    );
    assert!(
        !lines_of(&old.late_first["history"])
            .iter()
            .chain(lines_of(&old.late_first["screen"]).iter())
            .any(|l| l == "L3074-1"),
        "旧アームの 2 本目の最初の init に流した行がある（A/B の前提が崩れた）"
    );

    // 新しい形: 2 本目の最初の 1 通は、購読した時点の採取から作った init
    let new = real_late_case(&tmux, "s3074new", false);
    let late = &new.late_first;
    let (history, screen) = &new.at_subscribe;
    assert_eq!(
        late["type"], "init",
        "2 本目の最初の 1 通が init でない: {late}"
    );
    let late_history = lines_of(&late["history"]);
    assert_eq!(
        late_history, *history,
        "2 本目の最初の init の history が購読した時点のペインの履歴と違う"
    );
    assert!(
        late_history.iter().any(|l| l == "L3074-1"),
        "流した行（L3074-1）が 2 本目の最初の init の history に無い: 末尾 {:?}",
        late_history.iter().rev().take(5).collect::<Vec<_>>()
    );
    assert_eq!(
        lines_of(&late["screen"]),
        *screen,
        "2 本目の最初の init の screen が今の画面でない"
    );
    assert_ne!(*late, new.first_init, "2 本目へ最後の init を渡している");
    // 2 本目が来ても 1 本目に init は重ねて届かない
    assert_eq!(
        new.first.inits.len(),
        1,
        "2 本目の購読で 1 本目にも init が届いた"
    );
}
