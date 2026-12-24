//! 主スレッドのスタックの写し（境界 B40。**診断専用**。#2666 段 2）
//!
//! 画面構成の変更の近くで UI が止まったとき、perf.log は「tako の計測区間の外」までしか言えなかった。
//! 止まっている関数（`nextDrawable` / `CVDisplayLink…` / AppKit / tako の関数）を名指すため、監視スレッドが
//! **塞がりの最中に**主スレッドの番地の並びを写す。いつ・何回採るかと perf.log の行は [`crate::stall_stack`]。
//!
//! ## `/usr/bin/sample` を起こさない理由（実測 2026-12-24・macOS 26.4・待機スレッド 100 本の対象）
//!
//! `sample` は起こしてから最初の 1 枚までに 0.16〜0.86 秒かかった（見出しの Date/Time は採り始めの時刻では
//! ない）。期限を 0.5 秒過ぎてから起こすので、本番の 10 件のうち確実に間に合うのは 3 件しか無い。関数名の質は
//! 変わらない: 同じ番地を `dladdr` に引かせると、macOS 26 では Objective-C のメソッドと private な関数まで
//! `sample` と同じ名前が返った（C++ は修飾されたまま）。子プロセス・一時ファイルも要らない。
//!
//! ## 作り（macOS arm64）
//!
//! `thread_suspend` → レジスタを読む → フレームポインタを辿る → `thread_resume`。
//!
//! - **止めている間は割り当て・錠・出力をしない**: 主スレッドが malloc や標準出力の錠を持ったまま
//!   止まっていることがあり、こちらが同じ錠を取ると 2 本とも止まる。器は止める前に用意し、名前は動かしてから引く。
//!   止めている間に呼ぶ関数の番地も先に引いておく（配布物は遅延束縛の形なので、最初の呼び出しが dyld の錠を取りうる）
//! - **読むのは主スレッドのスタックの範囲だけ**: sp から底までの間で、向きと並びが正しいフレームだけを辿る。
//!   外れたらそこで打ち切る（壊れた番地を読みに行かない）
//! - 待ちは中断しない（`thread_suspend` は眠っている system call を起こさない = `sample` と同じ）
//!
//! tako-app の release は strip 済みなので、tako 自身の関数は名前の代わりに `tako-app+0x…`（実行ファイルの頭からの
//! 距離）で残す。距離はビルドごとに変わるので、どのビルドのものかを [`executable_id`] で添える。
//!
//! ## それ以外の OS
//!
//! 何もしない（[`SUPPORTED`] が偽で、監視スレッドは採ろうとしない）。画面構成の変更の通知（境界 B33）も macOS だけ。
//! macOS の x86_64 も対象外（配布していない = 確かめられない）。

use std::time::Duration;

/// この OS / CPU で採れるか
pub const SUPPORTED: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

/// 1 枚で写す段の上限
pub const MAX_FRAMES: usize = 128;

/// 写したスタック（番地の並び。手前 = 止まっている関数が先頭）。番地のままでは出力しない（[`frames`] で直す）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawStack(Vec<usize>);

impl RawStack {
    /// テストが番地を並べて作る口
    #[cfg(test)]
    pub(crate) fn of(addresses: &[usize]) -> Self {
        Self(addresses.to_vec())
    }
}

/// 1 枚ぶんの写し
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    pub stack: RawStack,
    /// 主スレッドを止めていた長さ
    pub held: Duration,
}

/// 採れなかった理由
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureError {
    /// 主スレッドが登録されていない（[`register_current_thread`] の前）
    Unregistered,
    /// 主スレッド自身から呼んだ（自分は止められない）
    OwnThread,
    /// 主スレッドを止められない（`kern_return_t`）
    Suspend(i32),
    /// レジスタを読めない（`kern_return_t`）
    State(i32),
    /// 主スレッドが自分のスタックの外で動いている（シグナルの代替スタックなど）
    OutOfStack,
    /// この OS / CPU では採れない
    Unsupported,
    /// 検証の注入（[`crate::diag::Issue2666Step::NoStack`]）
    Injected,
}

impl CaptureError {
    /// perf.log に書く理由（診断ログなので日本語だけ）
    pub fn text(&self) -> String {
        match self {
            Self::Unregistered => "主スレッドが登録されていない".into(),
            Self::OwnThread => "主スレッド自身からは採れない".into(),
            Self::Suspend(kr) => format!("主スレッドを止められない（kern_return {kr}）"),
            Self::State(kr) => format!("主スレッドのレジスタを読めない（kern_return {kr}）"),
            Self::OutOfStack => "主スレッドが自分のスタックの外で動いている".into(),
            Self::Unsupported => "この OS / CPU では採れない".into(),
            Self::Injected => "検証の注入".into(),
        }
    }
}

/// 名前を引いた 1 段。持つのは関数名・モジュール名（ファイル名だけ）・モジュールの頭からの距離だけで、
/// パス・引数・メモリの中身は持たない
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    name: Option<String>,
    module: String,
    offset: usize,
    /// 実行ファイル自身（tako-app）の段か
    pub(crate) own: bool,
}

/// 名前・モジュール名の長さの上限（Rust のシンボルは長い）
const NAME_MAX: usize = 120;

/// 名前として出してよい字だけにする（パスの区切りと制御文字・ASCII の外は `_`）
fn clean(name: &str) -> String {
    name.chars()
        .take(NAME_MAX)
        .map(|c| match c {
            '/' | '\\' => '_',
            ' '..='~' => c,
            _ => '_',
        })
        .collect()
}

impl Frame {
    /// `image` はモジュールのファイルのパス（**ファイル名だけを使う**）
    #[cfg_attr(
        not(all(target_os = "macos", target_arch = "aarch64")),
        allow(dead_code)
    )]
    pub(crate) fn new(name: Option<&str>, image: &str, offset: usize, own: bool) -> Self {
        let file = image.rsplit(['/', '\\']).next().unwrap_or_default();
        Self {
            // strip 済みの実行ファイルは頭の印だけが残り、どの番地にもそれが返る（関数の名前ではない）
            name: name
                .filter(|n| !n.is_empty() && *n != "_mh_execute_header" && *n != "<redacted>")
                .map(clean),
            module: clean(if file.is_empty() { "?" } else { file }),
            offset,
            own,
        }
    }

    /// perf.log に書く形。自分の実行ファイルの段は、後で引けるように必ず距離を付ける
    pub fn text(&self) -> String {
        match (&self.name, self.own) {
            (Some(name), false) => format!("{name} ({})", self.module),
            (Some(name), true) => format!("{name} ({}+{:#x})", self.module, self.offset),
            (None, _) => format!("{}+{:#x}", self.module, self.offset),
        }
    }

    /// 同じ場所かを見る鍵。先頭の段（`leaf`）は動いている関数の中で番地が 1 枚ごとに変わるので、
    /// 距離を見ない
    pub fn key(&self, leaf: bool) -> String {
        match (&self.name, leaf) {
            (Some(name), true) => format!("{name} ({})", self.module),
            (None, true) => self.module.clone(),
            _ => self.text(),
        }
    }
}

/// 呼んだスレッドを採る相手として登録する（[`crate::diag::mark_main_thread`] から = GUI の起動時に 1 回）
pub fn register_current_thread() {
    imp::register_current_thread();
}

/// 登録したスレッドのスタックを 1 枚写す（**相手とは別のスレッドで**呼ぶ）
pub fn capture() -> Result<Shot, CaptureError> {
    imp::capture()
}

/// 実行ファイルのビルドの印（`LC_UUID` の頭 8 桁 = `dwarfdump --uuid` の先頭と突き合わせる）
pub fn executable_id() -> Option<String> {
    imp::executable_id()
}

/// 番地の並びを名前へ直す（相手は動いたまま。写した後に呼ぶ）
pub fn frames(stack: &RawStack) -> Vec<Frame> {
    imp::frames(stack)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod imp {
    use super::{CaptureError, Frame, RawStack, Shot, MAX_FRAMES};
    use std::ffi::CStr;
    use std::sync::Mutex;
    use std::time::Instant;

    /// `ARM_THREAD_STATE64`（`mach/arm/thread_status.h`）
    const ARM_THREAD_STATE64: i32 = 6;

    /// `arm_thread_state64_t`
    #[repr(C)]
    #[derive(Default)]
    struct ArmThreadState64 {
        x: [u64; 29],
        fp: u64,
        lr: u64,
        sp: u64,
        pc: u64,
        cpsr: u32,
        pad: u32,
    }

    /// `ARM_THREAD_STATE64_COUNT`（u32 の数）
    const STATE_COUNT: u32 = (std::mem::size_of::<ArmThreadState64>() / 4) as u32;

    /// `MH_EXECUTE`（`mach-o/loader.h`。実行ファイル自身の印）
    const MH_EXECUTE: u32 = 2;

    type GetState = unsafe extern "C" fn(libc::mach_port_t, i32, *mut u32, *mut u32) -> i32;
    type Resume = unsafe extern "C" fn(libc::mach_port_t) -> i32;

    // libSystem（常に結ばれている）
    unsafe extern "C" {
        fn thread_suspend(thread: libc::mach_port_t) -> i32;
        fn thread_resume(thread: libc::mach_port_t) -> i32;
        fn thread_get_state(
            thread: libc::mach_port_t,
            flavor: i32,
            state: *mut u32,
            count: *mut u32,
        ) -> i32;
        fn _dyld_image_count() -> u32;
        fn _dyld_get_image_header(index: u32) -> *const u8;
    }

    /// 採る相手（スレッドの port と、スタックの範囲 `lo..hi`）
    #[derive(Clone, Copy)]
    struct Target {
        thread: libc::mach_port_t,
        lo: usize,
        hi: usize,
    }

    static TARGET: Mutex<Option<Target>> = Mutex::new(None);

    pub(super) fn register_current_thread() {
        let target = unsafe {
            let me = libc::pthread_self();
            let hi = libc::pthread_get_stackaddr_np(me) as usize;
            Target {
                thread: libc::pthread_mach_thread_np(me),
                lo: hi.saturating_sub(libc::pthread_get_stacksize_np(me)),
                hi,
            }
        };
        *TARGET.lock().unwrap_or_else(|e| e.into_inner()) = Some(target);
    }

    /// 戻り番地の署名（PAC）を落とす（arm64 の利用者空間は 47 ビット）
    fn strip(address: usize) -> usize {
        address & 0x0000_7fff_ffff_ffff
    }

    /// 止めた相手のレジスタとフレームポインタの鎖を写す。**止めている間に走る**ので、割り当て・錠・
    /// 出力・panic をしない（器 `state` / `out` と関数の番地は呼び手が先に用意する・配列の添字は
    /// `n < out.len()` の内側だけ・足し算は桁あふれで落ちない形）
    unsafe fn walk(
        target: Target,
        get_state: GetState,
        state: &mut ArmThreadState64,
        out: &mut [usize; MAX_FRAMES],
    ) -> Result<usize, CaptureError> {
        let mut count = STATE_COUNT;
        let kr = unsafe {
            get_state(
                target.thread,
                ARM_THREAD_STATE64,
                std::ptr::from_mut(state).cast(),
                &mut count,
            )
        };
        if kr != 0 {
            return Err(CaptureError::State(kr));
        }
        let sp = state.sp as usize;
        if sp < target.lo || sp >= target.hi {
            return Err(CaptureError::OutOfStack);
        }
        out[0] = strip(state.pc as usize);
        out[1] = strip(state.lr as usize);
        let mut n = 2;
        let mut floor = sp;
        let mut fp = strip(state.fp as usize);
        while n < out.len()
            && fp >= floor
            && fp.is_multiple_of(8)
            && fp.wrapping_add(16) <= target.hi
        {
            let (next, ret) = unsafe {
                (
                    std::ptr::read_volatile(fp as *const usize),
                    std::ptr::read_volatile(fp.wrapping_add(8) as *const usize),
                )
            };
            let ret = strip(ret);
            if ret == 0 {
                break;
            }
            out[n] = ret;
            n += 1;
            // 鎖は底（番地の大きいほう）へ進む。進まなければ終わり
            floor = fp.wrapping_add(16);
            fp = strip(next);
        }
        Ok(n)
    }

    pub(super) fn capture() -> Result<Shot, CaptureError> {
        let target = (*TARGET.lock().unwrap_or_else(|e| e.into_inner()))
            .ok_or(CaptureError::Unregistered)?;
        if target.thread == unsafe { libc::pthread_mach_thread_np(libc::pthread_self()) } {
            return Err(CaptureError::OwnThread);
        }
        // 止めている間に使うものを先に用意する（冒頭の「作り」）
        let mut buf = [0usize; MAX_FRAMES];
        let mut state = ArmThreadState64::default();
        let (get_state, resume) =
            std::hint::black_box((thread_get_state as GetState, thread_resume as Resume));
        let t0 = Instant::now();
        let kr = unsafe { thread_suspend(target.thread) };
        if kr != 0 {
            return Err(CaptureError::Suspend(kr));
        }
        // ここから `resume` まで: 割り当て・錠・出力をしない（冒頭の「作り」）
        let walked = unsafe { walk(target, get_state, &mut state, &mut buf) };
        unsafe { resume(target.thread) };
        let held = t0.elapsed();
        let n = walked?;
        Ok(Shot {
            stack: RawStack(buf[..n].to_vec()),
            held,
        })
    }

    /// `LC_UUID`（`mach-o/loader.h`）
    const LC_UUID: u32 = 0x1b;

    pub(super) fn executable_id() -> Option<String> {
        let word = |at: usize| unsafe { std::ptr::read_unaligned(at as *const u32) };
        // `mach_header_64` = magic・cputype・cpusubtype・filetype・ncmds・sizeofcmds・flags・reserved（32 バイト）
        let header = (0..unsafe { _dyld_image_count() })
            .map(|i| unsafe { _dyld_get_image_header(i) } as usize)
            .find(|&h| h != 0 && word(h + 12) == MH_EXECUTE)?;
        let mut at = header + 32;
        for _ in 0..word(header + 16) {
            if word(at) == LC_UUID {
                let id = unsafe { std::ptr::read_unaligned((at + 8) as *const [u8; 4]) };
                return Some(id.iter().map(|b| format!("{b:02X}")).collect());
            }
            at += word(at + 4) as usize;
        }
        None
    }

    /// 番地 1 つの名前と、その関数の頭の番地
    fn look(address: usize, is_return: bool) -> (Frame, usize) {
        // 戻り番地は呼び出しの次の命令を指す。呼び出しが関数の最後の命令だと次の関数の名前になるので 1 つ戻す
        let at = address.wrapping_sub(usize::from(is_return));
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        let found = unsafe { libc::dladdr(at as *const libc::c_void, &mut info) } != 0;
        if !found || info.dli_fbase.is_null() {
            return (Frame::new(None, "?", at, false), 0);
        }
        let text = |p: *const libc::c_char| {
            (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy())
        };
        let base = info.dli_fbase as usize;
        // Mach-O の頭の 4 つめの u32 = filetype
        let filetype = unsafe { std::ptr::read_volatile((base as *const u32).add(3)) };
        let frame = Frame::new(
            text(info.dli_sname).as_deref(),
            text(info.dli_fname).as_deref().unwrap_or("?"),
            at.wrapping_sub(base),
            filetype == MH_EXECUTE,
        );
        (frame, info.dli_saddr as usize)
    }

    pub(super) fn frames(stack: &RawStack) -> Vec<Frame> {
        let addresses = &stack.0;
        let mut out = Vec::with_capacity(addresses.len());
        let Some((&pc, rest)) = addresses.split_first() else {
            return out;
        };
        let (leaf, leaf_start) = look(pc, false);
        let leaf_named = leaf.name.is_some();
        out.push(leaf);
        for (i, &address) in rest.iter().enumerate() {
            let (frame, start) = look(address, true);
            // 先頭の次は lr レジスタ。フレームを作らない関数（system call の入口など）の呼び手はここにしか無いが、
            // フレームを作った後は鎖の 1 段目と同じか、同じ関数の中の古い値になる
            let stale = i == 0
                && (rest.get(1) == Some(&address)
                    || address == 0
                    || (leaf_named && start == leaf_start));
            if !stale {
                out.push(frame);
            }
        }
        out
    }
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
mod imp {
    use super::{CaptureError, Frame, RawStack, Shot};

    pub(super) fn register_current_thread() {}

    pub(super) fn capture() -> Result<Shot, CaptureError> {
        Err(CaptureError::Unsupported)
    }

    pub(super) fn executable_id() -> Option<String> {
        None
    }

    pub(super) fn frames(_stack: &RawStack) -> Vec<Frame> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 段の文はモジュールのファイル名だけを使い_パスと制御文字を通さない() {
        let f = Frame::new(
            Some("-[CAMetalLayer nextDrawable]"),
            "/System/Library/Frameworks/QuartzCore.framework/Versions/A/QuartzCore",
            0x1234,
            false,
        );
        assert_eq!(f.text(), "-[CAMetalLayer nextDrawable] (QuartzCore)");
        // 実行ファイルの段は名前があっても距離を付け、strip 済みなら距離だけ
        let app = "/Users/testuser/dev/x/target/debug/tako-app";
        assert_eq!(
            Frame::new(Some("draw"), app, 0x10, true).text(),
            "draw (tako-app+0x10)"
        );
        assert_eq!(
            Frame::new(Some("_mh_execute_header"), app, 0x20, true).text(),
            "tako-app+0x20"
        );
        assert_eq!(
            Frame::new(Some("<redacted>"), "/usr/lib/libobjc.A.dylib", 0x30, false).text(),
            "libobjc.A.dylib+0x30"
        );
        // 名前にパスや改行が紛れても、区切りと制御文字は残らない
        let odd = Frame::new(Some("a/Users/testuser/b\n日本\tc"), "", 0, false).text();
        assert_eq!(odd, "a_Users_testuser_b____c (?)");
        // 長い名前は切る
        let long = Frame::new(Some(&"x".repeat(500)), "m", 0, false).text();
        assert_eq!(long.len(), NAME_MAX + " (m)".len());
    }

    #[test]
    fn 同じ場所の鍵は先頭の段の距離だけを見ない() {
        let at = |offset| Frame::new(None, "/x/tako-app", offset, true);
        assert_eq!(at(1).key(true), at(2).key(true));
        assert_ne!(at(1).key(false), at(2).key(false));
        let named = |offset| Frame::new(Some("f"), "/x/tako-app", offset, true);
        assert_eq!(named(1).key(true), named(2).key(true));
        assert_ne!(named(1).key(false), named(2).key(false));
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    mod real {
        use super::*;
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        use std::sync::{mpsc, Arc, Mutex};

        /// 採る相手の登録はプロセスに 1 つなので、このモジュールのテストどうしを直列にする
        static LOCK: Mutex<()> = Mutex::new(());

        #[inline(never)]
        #[unsafe(no_mangle)]
        extern "C" fn t2666_blocked_here(gate: &mpsc::Receiver<()>) {
            let _ = gate.recv();
            std::hint::black_box(());
        }

        #[test]
        fn 止まっているスレッドの関数を名指す() {
            let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let (open, gate) = mpsc::channel::<()>();
            let (ready, started) = mpsc::channel::<()>();
            let blocked = std::thread::spawn(move || {
                register_current_thread();
                ready.send(()).unwrap();
                t2666_blocked_here(&gate);
            });
            started.recv().unwrap();
            // 相手が待ちに入るまで写し直す（回数の上限は、入らないまま終わる形を落とすため）
            let mut last = Vec::new();
            let found = (0..2000).any(|_| {
                let shot = capture().expect("止まっているスレッドは採れる");
                last = frames(&shot.stack).iter().map(Frame::text).collect();
                let hit = last.iter().any(|f| f.contains("t2666_blocked_here"))
                    && last[0].contains("libsystem_kernel");
                if !hit {
                    std::thread::sleep(Duration::from_millis(1));
                }
                hit
            });
            open.send(()).unwrap();
            blocked.join().unwrap();
            assert!(found, "塞いでいる関数の名前が無い: {last:?}");
            assert!(
                last.iter().all(|f| !f.contains('/')),
                "パスが混ざった: {last:?}"
            );
        }

        #[test]
        fn 動いているスレッドを何度写しても相手は壊れず進み続ける() {
            let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let stop = Arc::new(AtomicBool::new(false));
            let turns = Arc::new(AtomicU64::new(0));
            let (ready, started) = mpsc::channel::<()>();
            let busy = {
                let (stop, turns) = (stop.clone(), turns.clone());
                std::thread::spawn(move || {
                    register_current_thread();
                    ready.send(()).unwrap();
                    let mut sum = 0usize;
                    // 割り当て・解放（malloc の錠）を繰り返す相手 = 止めている間に錠を取る形なら固まる
                    while !stop.load(Ordering::Relaxed) {
                        let v: Vec<usize> = (0..64).collect();
                        sum = sum.wrapping_add(v.iter().sum::<usize>());
                        turns.fetch_add(1, Ordering::Relaxed);
                        std::thread::yield_now();
                    }
                    sum
                })
            };
            started.recv().unwrap();
            for _ in 0..500 {
                let shot = capture().expect("動いているスレッドも採れる");
                assert!(!frames(&shot.stack).is_empty());
            }
            let before = turns.load(Ordering::Relaxed);
            while turns.load(Ordering::Relaxed) == before {
                std::thread::yield_now();
            }
            stop.store(true, Ordering::Relaxed);
            busy.join().unwrap();
        }

        #[test]
        fn ビルドの印は_16_進_8_桁() {
            let id = executable_id().expect("テストの実行ファイルにも LC_UUID がある");
            assert_eq!(id.len(), 8, "{id}");
            assert!(id.chars().all(|c| c.is_ascii_hexdigit()), "{id}");
        }

        #[test]
        fn 自分自身と終わったスレッドは理由つきで断る() {
            let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            register_current_thread();
            assert_eq!(capture(), Err(CaptureError::OwnThread));
            std::thread::spawn(register_current_thread).join().unwrap();
            let err = capture().expect_err("終わったスレッドは採れない");
            assert!(!err.text().is_empty());
        }
    }
}
