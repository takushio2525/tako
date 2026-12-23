//! 画面構成の変更の近くで塞がったとき、止まっている関数の並びが 1 行だけ残るか（#2666 段 2）
//!
//! GUI と同じ口を通す: タイマーは `diag::arm_stall_timer`、通知は `diag::record_display_reconfig`、
//! 監視スレッドの 1 周は `stall_stack::Watch::tick`（中で本物の採取 `platform::main_stack` を呼ぶ）。
//! 代わりにしているのは「主スレッド」だけで、このテストのスレッドを `diag::mark_main_thread` で登録する。
//!
//! 時刻・間隔・上限の判断は `stall_stack` の単体テストが時計を渡して縛るので、ここでは所要を見ない
//! （塞ぐ長さは期限の 0.5 秒後を必ず越える値にしてある）。タイマー・通知・登録はプロセスに 1 つなので 1 本にまとめる。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tako_control::diag::{self, ReconfigEvent, ReconfigPhase};
use tako_control::platform::main_stack;
use tako_control::stall_stack::Watch;

fn notify(phase: ReconfigPhase) {
    diag::record_display_reconfig(ReconfigEvent {
        phase,
        display: 1,
        flags: if phase == ReconfigPhase::Begin {
            1
        } else {
            1 << 12
        },
        main_thread: true,
        synthetic: true,
    });
}

/// 監視スレッドの代わり。`tick` を回し続け、出た行を溜める
struct Watcher {
    lines: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watcher {
    fn start() -> Self {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (lines, stop) = (lines.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut watch = Watch::default();
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(20));
                    if let Some(line) = watch.tick() {
                        lines.lock().unwrap().push(line);
                    }
                }
            })
        };
        Self {
            lines,
            stop,
            thread: Some(thread),
        }
    }

    /// 塞がりを 1 回通して、その間に出た行を返す。`block` は期限から塞ぐ
    fn stall(&self, block: impl FnOnce()) -> Vec<String> {
        diag::arm_stall_timer(Duration::ZERO);
        block();
        // 監視ループがタイマーを掛け直した = 塞がりが終わった（期限は先に置く）
        diag::arm_stall_timer(Duration::from_secs(3600));
        // 行を書くのは次の 1 周
        std::thread::sleep(Duration::from_millis(500));
        std::mem::take(&mut *self.lines.lock().unwrap())
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[test]
fn 再構成の近くの塞がりだけ_止まっている関数の並びを_1_行残す() {
    assert!(
        !diag::issue2666_legacy(),
        "A/B の env（TAKO_2666_LEGACY）を外して走らせる"
    );
    diag::mark_main_thread();
    let block = || std::thread::sleep(Duration::from_millis(1500));
    let watcher = Watcher::start();

    // 再構成が無ければ、どれだけ塞がっても採らない
    assert_eq!(watcher.stall(block), Vec::<String>::new());

    // begin → 塞ぐ → end
    let lines = watcher.stall(|| {
        notify(ReconfigPhase::Begin);
        block();
        notify(ReconfigPhase::End);
    });
    if !main_stack::SUPPORTED {
        assert_eq!(lines, Vec::<String>::new(), "対象外の OS では何も書かない");
        return;
    }
    assert_eq!(lines.len(), 1, "塞がり 1 回につき 1 行: {lines:?}");
    let line = &lines[0];
    assert!(
        line.starts_with("塞がりの最中のスタック（画面構成の変更の近く）: 期限の "),
        "{line}"
    );
    // 塞いでいるのは std の sleep（nanosleep → kernel）。手前から並ぶ
    let names = line.split("[1] ").nth(1).expect("1 つめの場所がある");
    let first = names.split("): ").nth(1).unwrap_or(names);
    assert!(first.contains("(libsystem_kernel.dylib) ← "), "{line}");
    assert!(first.contains("nanosleep (libsystem_c.dylib)"), "{line}");
    assert!(line.contains("・塞がりが終わるまで・"), "{line}");
    assert!(line.contains("・検証の合成"), "{line}");
    // パスは書かない（テストの実行ファイルもシステムのライブラリも、置き場は `/` を含む）
    assert!(!line.contains('/'), "{line}");
    assert!(!line.contains('\n'), "{line}");

    // 期限の 0.5 秒後に届かない塞がりは、再構成が重なっていても採らない（猶予の内）
    let lines = watcher.stall(|| {
        notify(ReconfigPhase::Begin);
        notify(ReconfigPhase::End);
    });
    assert_eq!(lines, Vec::<String>::new());
}

/// 行に添えるビルドの印が、案内している道具の出力と突き合わせられること（どのビルドの距離かを決める鍵）
#[test]
fn ビルドの印は_dwarfdump_の_uuid_の先頭と同じ() {
    let id = main_stack::executable_id();
    assert_eq!(id.is_some(), main_stack::SUPPORTED);
    let Some(id) = id else { return };
    // Xcode の道具が無い機では形だけを見る（単体テストの側）
    let Ok(out) = std::process::Command::new("/usr/bin/dwarfdump")
        .arg("--uuid")
        .arg(std::env::current_exe().unwrap())
        .output()
    else {
        return;
    };
    let out = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.is_empty() || out.starts_with(&format!("UUID: {id}")),
        "{id} / {out}"
    );
}
