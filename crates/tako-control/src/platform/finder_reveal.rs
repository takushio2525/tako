//! 「Finder で表示」の macOS の実体（抽象境界 B8 の内側。Issue #2247 / #3014）
//!
//! tako 自身（押された・操作を受けたアプリ）から `NSWorkspace activateFileViewerSelectingURLs:`
//! を呼び、Finder の窓で対象を選んで前面へ出す。呼ぶ前に、今の前面のアプリである tako から
//! Finder へ前面を譲る（`NSApplication yieldActivationToApplicationWithBundleIdentifier:`。
//! macOS 14 以降だけが応答するので、応答しない OS では呼ばない）。
//!
//! 以前は子プロセスの `open -R` に任せていた。本番では `open` が成功（終了状態 0）していたのに
//! 「Finder が出てこない」と報告された（#2247）。macOS 14 からのアプリの協調的な
//! アクティベーション（cooperative activation）では、前面へ出られるのは前面のアプリから
//! 譲られたアプリだけで、tako の子の `open` は tako ではないので譲れない、という見立て
//! （本物の Finder での確認は install 後。旧の形は `TAKO_2247_LEGACY=1` で残す）。
//!
//! ## AppKit を呼ぶのは gpui の App の借用の外（#3014）
//!
//! `activateFileViewerSelectingURLs:` は AppKit の Services の処理に入り、その中で
//! `nextEventMatchingMask:` の入れ子のイベントループを回す（本番の .ips 4 本で確定）。呼び手
//! （クリックのハンドラ・IPC の dispatch）は gpui の App を借用したままここへ来るので、同期で呼ぶと
//! 入れ子のループが走らせた gpui の前景タスクの `AsyncApp::update_entity` が `borrow_mut()` で
//! 二重借用の panic（`RefCell already borrowed`）を起こし、`extern "C"` を跨ぐので巻き戻せず
//! abort する（GUI ごと落ちる。#2441 で実体を子の `open -R` から替えた後から出ていた）。
//!
//! そこで [`reveal`] は 2 段に分ける:
//! 1. **準備（同期）**: AppKit の有無・URL の組み立て・NSWorkspace の取得。失敗はここで呼び手へ
//!    返す（存在しないパスは dispatch がさらに手前で断る）
//! 2. **AppKit の呼び出し（[`perform`]）は main dispatch queue へ後送り**（`dispatch_async_f`）。
//!    呼び手の借用が解けた後の run loop で、gpui の前景タスクと同じ main queue の callout として
//!    走る = そこでは App は借用されていない。さらに main queue の callout の中で回る入れ子の
//!    ループは main queue を drain しない（libdispatch の再入の防止。実測は #3014 のコメント）ので、
//!    AppKit の入れ子のループの最中に gpui の前景タスクが割り込むこと自体も起きない
//!
//! 応答（dispatch の `{"revealed": …}`）の意味は「Finder へ頼んだ」のまま変わらない
//! （`activateFileViewerSelectingURLs:` はもともと戻り値が無く、開けたかどうかは返らない）。
//! GUI でないプロセス（単体テスト。`NSApp` が無い = 回す run loop も gpui も無い）は同期で行う。
//! A/B: `TAKO_3014_LEGACY=1` = 修正前（呼び手の借用の内側で同期に呼ぶ）。`TAKO_2247_LEGACY=1`
//! （子の `open -R`）とは別の口。
//!
//! ## 検証の口
//!
//! `record` を渡すと、AppKit へ渡す**直前**に「渡す URL が指すパス」と「前面を譲れるか」を
//! 1 行書き、Finder は開かない（検証の口 = `TAKO_REVEAL_RECORD`。本物の Finder の窓を
//! ユーザーの画面に出さずに、どの入口がこの実体まで届いたかを数える）。記録も後送りの段で書く
//! （後送りの段まで届いたことの証拠になる）。
//!
//! 注入（#3014。**検証プロセスの門の内側だけ** = `os_integration::reveal_inject_nested_loop`）:
//! `TAKO_3014_INJECT_NESTED_LOOP=task|timer` で、`activateFileViewerSelectingURLs:` の代わりに
//! 偽物（[`fake_activate`]）を呼ぶ。偽物は gpui へ再入する口を 1 つ用意してから
//! `nextEventMatchingMask:` の入れ子のループを短く回す（本物の Finder を出さずに本番の落ち方を作る）。
//!
//! 外部クレートを足さず、必要な関数だけを手書きで宣言する（`file_clipboard` と同じ方針）。

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CStr, CString};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// 記録の 1 行の頭（OS に依らず読めるよう `os_integration` に置く）
pub use super::os_integration::REVEAL_RECORD_MARK as RECORD_MARK;

use super::os_integration::{
    OsIntegrationError, RevealReentry, REVEAL_FAKE_MARK, REVEAL_REENTRY_MARK,
};

/// 前面を譲る相手（ファイルビューア = Finder）
const FINDER_BUNDLE_ID: &str = "com.apple.finder";

/// 偽物（#3014 の注入）が回す入れ子のイベントループの長さ
const FAKE_NESTED_LOOP: Duration = Duration::from_millis(300);

/// `NSEventMaskApplicationDefined`。偽物の入れ子のループが待つ種類（tako も gpui も積まないので、
/// 利用者の打鍵・クリックを吸い込まずに run loop だけを回せる）
const NS_EVENT_MASK_APPLICATION_DEFINED: u64 = 1 << 15;

type Id = *const c_void;
type Sel = *const c_void;

// 宣言は `file_clipboard` / `sleep_guard` の同名の宣言と同じ形にそろえる（食い違うと
// `clashing_extern_declarations` で警告になる）
#[link(name = "objc", kind = "dylib")]
extern "C" {
    fn objc_getClass(name: *const u8) -> *const c_void;
    fn sel_registerName(name: *const u8) -> *const c_void;
    fn objc_msgSend(receiver: *const c_void, sel: *const c_void, ...) -> *const c_void;
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

/// libdispatch の main queue の実体（`dispatch_get_main_queue()` はこの記号のアドレスを返すマクロ）
#[repr(C)]
struct DispatchQueueStatic {
    _opaque: [u8; 0],
}

// libdispatch は libSystem の一部（Rust の std が常に結ぶ）
extern "C" {
    static _dispatch_main_q: DispatchQueueStatic;
    fn dispatch_async_f(
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}

/// `CFRunLoopTimerCallBack`
type TimerCallback = extern "C" fn(timer: *const c_void, info: *mut c_void);

// 宣言は `power::iokit` の同名の宣言と同じ形にそろえる（CFRelease）
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopCommonModes: *const c_void;
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFRunLoopGetMain() -> *const c_void;
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFRunLoopTimerCreate(
        allocator: *const c_void,
        fire_date: f64,
        interval: f64,
        flags: usize,
        order: isize,
        callout: TimerCallback,
        context: *mut c_void,
    ) -> *const c_void;
    fn CFRunLoopAddTimer(run_loop: *const c_void, timer: *const c_void, mode: *const c_void);
    fn CFRunLoopTimerInvalidate(timer: *const c_void);
    fn CFRelease(cf: *const c_void);
}

/// 自動解放プール（UI スレッドの外 = テストから呼ばれても漏らさない）
struct Pool(*mut c_void);

impl Pool {
    fn new() -> Self {
        // SAFETY: 引数なし。返り値は Drop で 1 回だけ戻す
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: new で積んだプールを積んだスレッドで 1 回だけ戻す
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}

fn class(name: &CStr) -> Id {
    // SAFETY: NUL 終端の名前を渡すだけ（無ければ null）
    unsafe { objc_getClass(name.as_ptr() as *const u8) }
}

fn sel(name: &CStr) -> Sel {
    // SAFETY: NUL 終端の名前を渡すだけ
    unsafe { sel_registerName(name.as_ptr() as *const u8) }
}

// ARM64 では可変長引数の呼び出しは引数をスタックへ置くので、`objc_msgSend` は
// 型付きの関数ポインタへ写してから呼ぶ（レジスタ渡しを保証する。file_clipboard と同じ）
unsafe fn send(recv: Id, name: &CStr) -> Id {
    let f: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
    f(recv, sel(name))
}

unsafe fn send1(recv: Id, name: &CStr, a: Id) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, Id) -> Id =
        std::mem::transmute(objc_msgSend as *const c_void);
    f(recv, sel(name), a)
}

unsafe fn send_cstr(recv: Id, name: &CStr, a: *const c_char) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id =
        std::mem::transmute(objc_msgSend as *const c_void);
    f(recv, sel(name), a)
}

/// `recv` がそのセレクタに応答するか（新しい OS にだけある API を呼ぶ前の確かめ）
unsafe fn responds(recv: Id, name: &CStr) -> bool {
    let f: unsafe extern "C" fn(Id, Sel, Sel) -> u8 =
        std::mem::transmute(objc_msgSend as *const c_void);
    f(recv, sel(c"respondsToSelector:"), sel(name)) != 0
}

/// AppKit を読み込む（GUI では読み込み済み。テストから呼ばれたときだけ効く）
fn ensure_appkit() -> bool {
    static LOADED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LOADED.get_or_init(|| {
        if !class(c"NSWorkspace").is_null() {
            return true;
        }
        // SAFETY: システムのフレームワークを名前で開くだけ（閉じない = プロセスの寿命まで）
        let handle = unsafe {
            libc::dlopen(
                c"/System/Library/Frameworks/AppKit.framework/AppKit".as_ptr(),
                libc::RTLD_LAZY | libc::RTLD_GLOBAL,
            )
        };
        !handle.is_null() && !class(c"NSWorkspace").is_null()
    })
}

/// このプロセスの `NSApp`（GUI でなければ null）。`sharedApplication` は呼ばない
/// （GUI でないプロセスにアプリを作ってしまう）
unsafe fn ns_app() -> Id {
    let slot = libc::dlsym(libc::RTLD_DEFAULT, c"NSApp".as_ptr()) as *const Id;
    if slot.is_null() {
        std::ptr::null()
    } else {
        *slot
    }
}

unsafe fn ns_string(text: &str) -> Result<Id, OsIntegrationError> {
    let c = CString::new(text).map_err(|_| OsIntegrationError::NulInString)?;
    let s = send_cstr(class(c"NSString"), c"stringWithUTF8String:", c.as_ptr());
    if s.is_null() {
        return Err(OsIntegrationError::NsStringFailed);
    }
    Ok(s)
}

/// パスのバイト列そのままでファイルの URL を作る（空白・日本語・UTF-8 でない名前も崩さない）
unsafe fn file_url(path: &Path) -> Result<Id, OsIntegrationError> {
    let c = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| OsIntegrationError::NulInPath(path.display().to_string()))?;
    let is_dir = std::fs::metadata(path).is_ok_and(|m| m.is_dir());
    let f: unsafe extern "C" fn(Id, Sel, *const c_char, u8, Id) -> Id =
        std::mem::transmute(objc_msgSend as *const c_void);
    let url = f(
        class(c"NSURL"),
        sel(c"fileURLWithFileSystemRepresentation:isDirectory:relativeToURL:"),
        c.as_ptr(),
        u8::from(is_dir),
        std::ptr::null(),
    );
    if url.is_null() {
        return Err(OsIntegrationError::FileUrlFailed(
            path.display().to_string(),
        ));
    }
    Ok(url)
}

/// 後送りの判断（#3014。純関数）: GUI のプロセス（`NSApp` がある = gpui が run loop を回している）では
/// AppKit の呼び出しを main queue へ後送りする。GUI でない（単体テスト）か修正前の形（A/B）なら同期
pub(crate) fn defer_decision(gui: bool, legacy: bool) -> bool {
    gui && !legacy
}

/// Finder の窓で `path` を選んで前面へ出す（`record` があれば記録だけして開かない）。
///
/// 失敗しうる準備は同期で済ませて呼び手へ返し、AppKit の呼び出し（[`perform`]）は GUI では
/// main queue へ後送りする（**呼び手 = クリックのハンドラ・IPC の dispatch は gpui の App を
/// 借用しているので、その内側で AppKit の入れ子のイベントループを回さない**。#3014）
pub(crate) fn reveal(path: &Path, record: Option<&Path>) -> Result<(), OsIntegrationError> {
    let job = prepare(path, record)?;
    if defer_decision(
        !job.app.is_null(),
        super::os_integration::reveal_legacy_3014(),
    ) {
        post_to_main_queue(job);
        return Ok(());
    }
    // GUI でない（単体テスト）か修正前の形（#3014 の A/B）: 呼び手の文脈で同期に呼ぶ
    perform(job)
}

/// 後送りする AppKit の呼び出し 1 回ぶん。準備で作ったものを持ち越す
/// （自動解放プールを跨ぐので retain し、Drop で release する）
struct Job {
    /// `[NSURL]`（retain 済み）
    urls: Id,
    /// `urls` の唯一の要素（`urls` が持っている間は生きている）
    url: Id,
    /// `NSWorkspace sharedWorkspace`（プロセスの寿命の共有物）
    workspace: Id,
    /// このプロセスの `NSApp`（GUI でなければ null）
    app: Id,
    /// 前面を譲る相手の名前（retain 済み。譲れない OS・GUI でないプロセスでは null）
    finder: Id,
    /// 記録の口（`TAKO_REVEAL_RECORD`）
    record: Option<PathBuf>,
    /// #3014 の注入（検証プロセスの門の内側だけで Some）
    inject: Option<RevealReentry>,
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: prepare で retain したものを 1 回ずつ戻す
        unsafe {
            send(self.urls, c"release");
            if !self.finder.is_null() {
                send(self.finder, c"release");
            }
        }
    }
}

/// 準備（同期）: 失敗はすべてここで返す（呼び手 = dispatch が理由つきで断れる）
fn prepare(path: &Path, record: Option<&Path>) -> Result<Job, OsIntegrationError> {
    let _pool = Pool::new();
    // SAFETY: AppKit の公開 API を、各セレクタの宣言どおりの型で呼ぶ。持ち越すものは retain する
    unsafe {
        if !ensure_appkit() {
            return Err(OsIntegrationError::AppKitUnavailable);
        }
        let url = file_url(path)?;
        let urls = send1(class(c"NSArray"), c"arrayWithObject:", url);
        let workspace = send(class(c"NSWorkspace"), c"sharedWorkspace");
        if urls.is_null() || workspace.is_null() {
            return Err(OsIntegrationError::WorkspaceUnavailable);
        }
        let app = ns_app();
        let can_yield =
            !app.is_null() && responds(app, c"yieldActivationToApplicationWithBundleIdentifier:");
        let finder = if can_yield {
            send(ns_string(FINDER_BUNDLE_ID)?, c"retain")
        } else {
            std::ptr::null()
        };
        send(urls, c"retain");
        Ok(Job {
            urls,
            url,
            workspace,
            app,
            finder,
            record: record.map(Path::to_path_buf),
            inject: super::os_integration::reveal_inject_nested_loop(),
        })
    }
}

/// main queue へ積む（呼び手の借用が解けた後の run loop で [`perform_on_main_queue`] が走る）
fn post_to_main_queue(job: Job) {
    let context = Box::into_raw(Box::new(job)).cast::<c_void>();
    // SAFETY: main queue はプロセスの寿命の静的な実体。context は perform_on_main_queue が
    // 1 回だけ取り戻す Box
    unsafe {
        dispatch_async_f(
            std::ptr::addr_of!(_dispatch_main_q).cast::<c_void>(),
            context,
            perform_on_main_queue,
        );
    }
}

/// main queue の callout（gpui の前景タスクと同じ段 = App を借用していない）
extern "C" fn perform_on_main_queue(context: *mut c_void) {
    // SAFETY: post_to_main_queue が積んだ Box を 1 回だけ取り戻す
    let job = unsafe { Box::from_raw(context.cast::<Job>()) };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || perform(*job)));
    // 後送りの段で落ちうるのは記録の口（検証）の書き込みだけ。呼び手はもう応答を返しているので
    // 返せない理由は stderr の診断へ残す（黙って捨てない。診断なので日本語のまま）
    let reason = match outcome {
        Ok(Ok(())) => return,
        Ok(Err(e)) => e.text_in(tako_core::i18n::Lang::Ja),
        Err(_) => DEFERRED_PANICKED.to_string(),
    };
    eprintln!("[tako] Finder で表示: 後送りの段で失敗した（#3014）: {reason}");
}

/// 後送りの段が panic したときの診断の 1 語（stderr だけに出る）
const DEFERRED_PANICKED: &str = "panic した";

/// AppKit の呼び出しそのもの（GUI では main queue の callout = **gpui の App の借用の外**で呼ぶ。#3014）
fn perform(job: Job) -> Result<(), OsIntegrationError> {
    let _pool = Pool::new();
    let can_yield = !job.finder.is_null();
    // SAFETY: 準備で作って retain したものを、各セレクタの宣言どおりの型で渡す
    unsafe {
        if let Some(kind) = job.inject {
            return fake_activate(&job, kind, can_yield);
        }
        if let Some(record) = &job.record {
            return write_record(record, job.url, can_yield);
        }
        if can_yield {
            send1(
                job.app,
                c"yieldActivationToApplicationWithBundleIdentifier:",
                job.finder,
            );
        }
        // 戻り値は void（Finder へ頼むだけで、開けたかどうかは返らない）
        send1(job.workspace, c"activateFileViewerSelectingURLs:", job.urls);
    }
    Ok(())
}

/// #3014 の注入の受け口（偽物が入れ子のループの中から gpui へ再入する口）
type ReentryProbe = Rc<dyn Fn(RevealReentry)>;

/// run loop の素の文脈から走らせる仕事 1 つ
type EventLoopJob = Box<dyn FnOnce()>;

thread_local! {
    /// #3014 の注入の受け口（GUI が起動時に繋ぐ。検証プロセスだけ）
    static REENTRY_PROBE: RefCell<Option<ReentryProbe>> = const { RefCell::new(None) };
    /// 偽物の入れ子のループの最中か
    static IN_NESTED_LOOP: Cell<bool> = const { Cell::new(false) };
    /// run loop の素の文脈から走らせる仕事（visual-test の押下。#3014）
    static EVENT_LOOP_JOBS: RefCell<VecDeque<EventLoopJob>> = const { RefCell::new(VecDeque::new()) };
}

/// 注入の受け口を繋ぐ（`os_integration::set_reveal_reentry_probe` の macOS の実体）
pub(crate) fn set_reentry_probe(probe: Box<dyn Fn(RevealReentry)>) {
    REENTRY_PROBE.with(|p| *p.borrow_mut() = Some(Rc::from(probe)));
}

fn call_reentry_probe(kind: RevealReentry) {
    // 借りたまま呼ばない（受け口の中から再入しても二重借用にしない）
    let probe = REENTRY_PROBE.with(|p| p.borrow().clone());
    if let Some(probe) = probe {
        probe(kind);
    }
}

/// 再入の結果を記録の口へ 1 行書く（`os_integration::note_reveal_reentry` の macOS の実体）。
/// `<REENTRY_MARK>\t<task|timer>\tnested=<0|1>\tok=<0|1>`
pub(crate) fn note_reentry(kind: RevealReentry, ok: bool) {
    let Some(record) = super::os_integration::reveal_record() else {
        return;
    };
    let line = format!(
        "{REVEAL_REENTRY_MARK}\t{}\tnested={}\tok={}\n",
        kind.as_str(),
        u8::from(IN_NESTED_LOOP.with(Cell::get)),
        u8::from(ok)
    );
    if let Err(e) = append_record(&record, line.as_bytes()) {
        eprintln!(
            "[tako] Finder で表示の注入: 再入の記録を書けない（#3014）: {}",
            e.text_in(tako_core::i18n::Lang::Ja)
        );
    }
}

/// 偽物の入れ子のループの最中の印（panic で抜けても戻す）
struct NestedLoopMark;

impl NestedLoopMark {
    fn enter() -> Self {
        IN_NESTED_LOOP.with(|n| n.set(true));
        Self
    }
}

impl Drop for NestedLoopMark {
    fn drop(&mut self) {
        IN_NESTED_LOOP.with(|n| n.set(false));
    }
}

/// 偽の `activateFileViewerSelectingURLs:`（#3014 の注入。検証プロセスの門の内側だけ）。
///
/// 本物の Services の処理と同じく `nextEventMatchingMask:` の入れ子のイベントループを短く回し、
/// その前に gpui へ再入する口を 1 つ用意する:
/// - `task`: gpui の前景タスクを 1 本積む（本番の .ips と同じ形。入れ子のループが main queue を
///   drain すればそこで走る = 呼び手が main queue の callout の外 = クリックのハンドラのとき）
/// - `timer`: run loop のタイマーの callout から同期で App を借りる（窓のコールバック等の再入と
///   同じ形。main queue の再入の防止を受けないので、呼び手を問わず借用の内側なら落ちる）
///
/// 本物の Finder は開かず、前面も譲らない。呼ばれたことは記録の口へ
/// `<REVEAL_FAKE_MARK>\t<パス>\tyield=<0|1>\t<task|timer>` で 1 行書く（ループの前 = 落ちても残る）
unsafe fn fake_activate(
    job: &Job,
    kind: RevealReentry,
    can_yield: bool,
) -> Result<(), OsIntegrationError> {
    if let Some(record) = &job.record {
        let repr = send(job.url, c"fileSystemRepresentation") as *const c_char;
        if repr.is_null() {
            return Err(OsIntegrationError::RecordPathUnreadable);
        }
        let mut line = Vec::new();
        line.extend_from_slice(REVEAL_FAKE_MARK.as_bytes());
        line.push(b'\t');
        line.extend_from_slice(CStr::from_ptr(repr).to_bytes());
        line.extend_from_slice(
            format!("\tyield={}\t{}\n", u8::from(can_yield), kind.as_str()).as_bytes(),
        );
        append_record(record, &line)?;
    }
    let _mark = NestedLoopMark::enter();
    let timer = match kind {
        RevealReentry::Task => {
            call_reentry_probe(RevealReentry::Task);
            std::ptr::null()
        }
        RevealReentry::Timer => add_main_timer(reentry_timer_fired),
    };
    nested_event_loop(job.app, FAKE_NESTED_LOOP);
    if !timer.is_null() {
        CFRunLoopTimerInvalidate(timer);
        CFRelease(timer);
    }
    Ok(())
}

/// `timer` の再入の口（run loop のタイマーの callout）
extern "C" fn reentry_timer_fired(_timer: *const c_void, _info: *mut c_void) {
    call_reentry_probe(RevealReentry::Timer);
}

/// main run loop に今すぐ発火する 1 回きりのタイマーを足す（共通モード = 入れ子のループでも発火する）。
/// 返り値は作ったタイマー（呼び手が `CFRelease` する。失敗は null）
unsafe fn add_main_timer(callout: TimerCallback) -> *const c_void {
    let timer = CFRunLoopTimerCreate(
        std::ptr::null(),
        CFAbsoluteTimeGetCurrent(),
        0.0,
        0,
        0,
        callout,
        std::ptr::null_mut(),
    );
    if !timer.is_null() {
        CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes);
    }
    timer
}

/// `nextEventMatchingMask:untilDate:inMode:dequeue:` の入れ子のループを `length` だけ回す
/// （AppKit の Services の処理の `_checkForCancellationUntilDate` と同じ形。GUI でなければ何もしない）
unsafe fn nested_event_loop(app: Id, length: Duration) {
    if app.is_null() {
        return;
    }
    let next: unsafe extern "C" fn(Id, Sel, u64, Id, Id, u8) -> Id =
        std::mem::transmute(objc_msgSend as *const c_void);
    let date_after: unsafe extern "C" fn(Id, Sel, f64) -> Id =
        std::mem::transmute(objc_msgSend as *const c_void);
    let deadline = Instant::now() + length;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let _pool = Pool::new();
        let date = date_after(
            class(c"NSDate"),
            sel(c"dateWithTimeIntervalSinceNow:"),
            left.as_secs_f64(),
        );
        next(
            app,
            sel(c"nextEventMatchingMask:untilDate:inMode:dequeue:"),
            NS_EVENT_MASK_APPLICATION_DEFINED,
            date,
            kCFRunLoopDefaultMode,
            1,
        );
    }
}

/// run loop の素の文脈（main queue の callout の外 = クリックのハンドラと同じ段）から `job` を走らせる
/// （`os_integration::reveal_inject_run_from_event_loop` の macOS の実体。visual-test の押下）。
/// UI スレッドから呼ぶ。積めなければ偽
pub(crate) fn run_from_event_loop(job: EventLoopJob) -> bool {
    EVENT_LOOP_JOBS.with(|q| q.borrow_mut().push_back(job));
    // SAFETY: 1 回きりのタイマー。run loop が発火まで自分で保持するので、作った参照はすぐ戻す
    let timer = unsafe { add_main_timer(event_loop_job_fired) };
    if timer.is_null() {
        EVENT_LOOP_JOBS.with(|q| q.borrow_mut().pop_back());
        return false;
    }
    // SAFETY: add_main_timer が作ったタイマーの自分の参照を 1 回だけ戻す
    unsafe { CFRelease(timer) };
    true
}

extern "C" fn event_loop_job_fired(_timer: *const c_void, _info: *mut c_void) {
    // 借りたまま走らせない（仕事の中から次の仕事を積んでも二重借用にしない）
    let job = EVENT_LOOP_JOBS.with(|q| q.borrow_mut().pop_front());
    if let Some(job) = job {
        job();
    }
}

/// 記録の口へ 1 行足す
fn append_record(record: &Path, line: &[u8]) -> Result<(), OsIntegrationError> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(record)
        .and_then(|mut f| f.write_all(line))
        .map_err(|e| OsIntegrationError::RecordWrite {
            path: record.display().to_string(),
            error: e.to_string(),
        })
}

/// 検証の記録: `<RECORD_MARK>\t<URL が指すパス>\tyield=<0|1>` を 1 行足す。
/// パスは作った NSURL から読み戻したバイト列（AppKit へ渡すものそのもの）
unsafe fn write_record(record: &Path, url: Id, can_yield: bool) -> Result<(), OsIntegrationError> {
    let repr = send(url, c"fileSystemRepresentation") as *const c_char;
    if repr.is_null() {
        return Err(OsIntegrationError::RecordPathUnreadable);
    }
    let mut line = Vec::new();
    line.extend_from_slice(RECORD_MARK.as_bytes());
    line.push(b'\t');
    line.extend_from_slice(CStr::from_ptr(repr).to_bytes());
    line.extend_from_slice(format!("\tyield={}\n", u8::from(can_yield)).as_bytes());
    append_record(record, &line)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テストごとの一時 dir（終わったら消す）
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("tako-reveal-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("一時 dir");
            Self(tako_core::platform::path::canonicalize(&dir).expect("正規化"))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// 記録の行を (パス, yield) で読む
    fn records(log: &Path) -> Vec<(String, String)> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(|l| {
                let mut cols = l.split('\t');
                assert_eq!(cols.next(), Some(RECORD_MARK), "{l}");
                (
                    cols.next().unwrap_or_default().to_string(),
                    cols.next().unwrap_or_default().to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn 渡すurlは空白と日本語の名前とディレクトリをそのまま指す() {
        let dir = Scratch::new("url");
        let root = dir.0.clone();
        let spaced = root.join("空白 と 日本語.md");
        std::fs::write(&spaced, "x").expect("fixture");
        let sub = root.join("sub dir");
        std::fs::create_dir(&sub).expect("fixture の dir");
        let log = root.join("reveal.log");
        reveal(&spaced, Some(&log)).expect("記録できる");
        reveal(&sub, Some(&log)).expect("記録できる");
        // テストのプロセスは GUI ではない（NSApp が無い）ので前面は譲らない
        assert_eq!(
            records(&log),
            vec![
                (spaced.display().to_string(), "yield=0".to_string()),
                (sub.display().to_string(), "yield=0".to_string()),
            ]
        );
    }

    /// GUI（`NSApp` がある）では AppKit の呼び出しを main queue へ後送りし、修正前の A/B と
    /// GUI でないプロセスだけが同期で呼ぶ（#3014）
    #[test]
    fn issue3014_guiではappkitの呼び出しを後送りする() {
        assert!(defer_decision(true, false), "GUI の既定は後送り");
        assert!(
            !defer_decision(true, true),
            "TAKO_3014_LEGACY=1 は修正前（同期）"
        );
        assert!(
            !defer_decision(false, false),
            "GUI でない（run loop が無い）は同期"
        );
        assert!(!defer_decision(false, true));
    }

    /// 後送りの段（`perform`）を同期で呼んだときの記録は、`reveal` の同期の経路と同じ 1 行
    /// （テストのプロセスは GUI ではないので、`reveal` そのものも同期で記録まで進む）
    #[test]
    fn issue3014_準備と後送りの段を分けても記録は1回() {
        let dir = Scratch::new("split");
        let target = dir.0.join("a b.md");
        std::fs::write(&target, "x").expect("fixture");
        let log = dir.0.join("reveal.log");
        let job = prepare(&target, Some(&log)).expect("準備できる");
        assert!(job.app.is_null(), "テストのプロセスは GUI ではない");
        assert!(
            job.finder.is_null(),
            "GUI でなければ前面を譲る相手を持たない"
        );
        assert!(!log.exists(), "準備の段では書かない");
        perform(job).expect("記録できる");
        assert_eq!(
            records(&log),
            vec![(target.display().to_string(), "yield=0".to_string())]
        );
    }

    /// 存在しない dir の中のパスでも、準備（URL の組み立て）は通る = 存在の確かめは呼び手
    /// （dispatch）が同期で行う。NUL を含むパスは準備の段で理由つきで断る
    #[test]
    fn issue3014_準備の段の失敗は同期で返る() {
        let err = match prepare(Path::new("/tmp/a\0b"), None) {
            Err(e) => e,
            Ok(_) => panic!("NUL を含むパスは準備で断る"),
        };
        assert!(matches!(err, OsIntegrationError::NulInPath(_)), "{err:?}");
    }

    #[test]
    fn 記録を書けないときは理由を返す() {
        let dir = Scratch::new("unwritable");
        let target = dir.0.join("a.md");
        std::fs::write(&target, "x").expect("fixture");
        let err = reveal(&target, Some(&dir.0.join("無い dir").join("reveal.log")))
            .expect_err("書けない記録先");
        assert!(
            matches!(err, OsIntegrationError::RecordWrite { .. }),
            "{err:?}"
        );
        let ja = err.text_in(tako_core::i18n::Lang::Ja);
        assert!(ja.starts_with("記録を書けない"), "{ja}");
        let en = err.text_in(tako_core::i18n::Lang::En);
        assert!(en.starts_with("cannot write the record"), "{en}");
    }
}
