//! スリープ防止（境界 B9）の macOS の腕が使う IOKit / CoreFoundation / ObjC runtime の FFI（#2857）。
//!
//! #2857 で `sleep_guard.rs` の `mod iokit` をそのまま移した（中身は移設の前後でトークン列が一致）。
//! 電源アサーション（#173）・AC 判定（#212）・バッテリー残量（#1473）・thermal（#218）は
//! [`super`]（`platform::power`）の macOS の腕が、蓋の開閉・`disablesleep` の現在値（#218）と
//! ディスプレイ消灯（#311）・つながっているディスプレイの列挙（#3142）は `platform::lid` の macOS の腕が呼ぶ。
//! **UI スレッドから 2 秒ごとに呼ばれる**ので、読み取りはサブプロセスを起こさない（#212）

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::platform::lid::display_sleep::{ExternalDisplays, OnlineDisplay};

type IOPMAssertionID = u32;
type CFStringRef = *const c_void;
type CFStringEncoding = u32;
type CFBooleanRef = *const c_void;

const K_CFSTRING_ENCODING_UTF8: CFStringEncoding = 0x08000100;
const K_IOPM_ASSERTION_LEVEL_ON: u32 = 255;

/// `CFNumberGetValue` の型指定（kCFNumberSInt32Type）
const K_CFNUMBER_SINT32_TYPE: i32 = 3;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(
        alloc: *const c_void,
        c_str: *const u8,
        encoding: CFStringEncoding,
    ) -> CFStringRef;
    fn CFRelease(cf: *const c_void);
    fn CFBooleanGetValue(boolean: CFBooleanRef) -> bool;
    // バッテリー残量の読み取り（#1473）
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFNumberGetValue(number: *const c_void, the_type: i32, value: *mut c_void) -> bool;
    // ディスプレイの属性の読み取り（#3142）
    fn CFGetTypeID(cf: *const c_void) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
}

/// AC 接続時の IOPSGetTimeRemainingEstimate 戻り値（kIOPSTimeRemainingUnlimited）
const K_IOPS_TIME_REMAINING_UNLIMITED: f64 = -2.0;

type IOReturn = i32;
type MachPort = u32;

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMAssertionCreateWithName(
        assertion_type: CFStringRef,
        assertion_level: u32,
        reason_for_activity: CFStringRef,
        assertion_id: *mut IOPMAssertionID,
    ) -> IOReturn;
    fn IOPMAssertionRelease(assertion_id: IOPMAssertionID) -> IOReturn;
    fn IOPSGetTimeRemainingEstimate() -> f64;
    // バッテリー残量の読み取り（#1473）。Copy で返るものは CFRelease が要る
    fn IOPSCopyPowerSourcesInfo() -> *const c_void;
    fn IOPSCopyPowerSourcesList(blob: *const c_void) -> *const c_void;
    fn IOPSGetPowerSourceDescription(blob: *const c_void, ps: *const c_void) -> *const c_void;

    fn IOServiceGetMatchingService(main_port: MachPort, matching: *const c_void) -> u32;
    fn IOServiceMatching(name: *const u8) -> *mut c_void;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> *const c_void;
    fn IOObjectRelease(object: u32) -> IOReturn;
}

static ASSERTION_ID: AtomicU32 = AtomicU32::new(0);
static ASSERTION_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn cf_string(s: &str) -> CFStringRef {
    let c_str = std::ffi::CString::new(s).unwrap_or_default();
    unsafe {
        CFStringCreateWithCString(
            std::ptr::null(),
            c_str.as_ptr() as *const u8,
            K_CFSTRING_ENCODING_UTF8,
        )
    }
}

/// IOKit 電源アサーションを取得する。既に保持中の場合は何もしない
pub fn create_assertion(reason: &str) -> bool {
    if ASSERTION_HELD.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    let assertion_type = cf_string("PreventUserIdleSystemSleep");
    let reason_str = cf_string(reason);
    let mut assertion_id: IOPMAssertionID = 0;
    let result = unsafe {
        IOPMAssertionCreateWithName(
            assertion_type,
            K_IOPM_ASSERTION_LEVEL_ON,
            reason_str,
            &mut assertion_id,
        )
    };
    unsafe {
        CFRelease(assertion_type);
        CFRelease(reason_str);
    }
    if result == 0 {
        ASSERTION_ID.store(assertion_id, Ordering::Relaxed);
        ASSERTION_HELD.store(true, std::sync::atomic::Ordering::Relaxed);
        true
    } else {
        false
    }
}

/// IOKit 電源アサーションを解放する。保持していない場合は何もしない
pub fn release_assertion() {
    if !ASSERTION_HELD.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let id = ASSERTION_ID.load(Ordering::Relaxed);
    unsafe {
        IOPMAssertionRelease(id);
    }
    ASSERTION_HELD.store(false, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_held() -> bool {
    ASSERTION_HELD.load(std::sync::atomic::Ordering::Relaxed)
}

/// AC 電源に接続されているか（IOKit IOPSGetTimeRemainingEstimate 経由）。
/// UI スレッドから 2 秒毎に呼ばれるため、サブプロセス（pmset）は使えない
/// （fork+exec は 1 回 20〜30ms、CPU 飽和時は秒級までブロックする。#212）
pub fn on_ac_power() -> bool {
    unsafe { IOPSGetTimeRemainingEstimate() == K_IOPS_TIME_REMAINING_UNLIMITED }
}

/// CFNumber を i32 として読む（#1473）
fn cf_number_i32(value: *const c_void) -> Option<i32> {
    if value.is_null() {
        return None;
    }
    let mut out: i32 = 0;
    let ok = unsafe {
        CFNumberGetValue(
            value,
            K_CFNUMBER_SINT32_TYPE,
            std::ptr::addr_of_mut!(out) as *mut c_void,
        )
    };
    ok.then_some(out)
}

/// バッテリー残量（%。IOPowerSources。root 不要、#1473）。
///
/// デスクトップ機・電源が 1 つも列挙されない環境は `None`。
/// `on_ac_power` と同じく **UI スレッドから 2 秒毎に呼ばれる**ので
/// サブプロセス（`pmset -g batt`）は使わない（#212）
pub fn battery_percent() -> Option<u8> {
    unsafe {
        let blob = IOPSCopyPowerSourcesInfo();
        if blob.is_null() {
            return None;
        }
        let list = IOPSCopyPowerSourcesList(blob);
        if list.is_null() {
            CFRelease(blob);
            return None;
        }
        let mut result = None;
        for i in 0..CFArrayGetCount(list) {
            let source = CFArrayGetValueAtIndex(list, i);
            if source.is_null() {
                continue;
            }
            // Get = 所有権は blob 側（CFRelease しない）
            let desc = IOPSGetPowerSourceDescription(blob, source);
            if desc.is_null() {
                continue;
            }
            let current_key = cf_string("Current Capacity");
            let max_key = cf_string("Max Capacity");
            let current = cf_number_i32(CFDictionaryGetValue(desc, current_key));
            let max = cf_number_i32(CFDictionaryGetValue(desc, max_key));
            CFRelease(current_key);
            CFRelease(max_key);
            if let (Some(current), Some(max)) = (current, max) {
                if max > 0 {
                    let ratio = f64::from(current) / f64::from(max) * 100.0;
                    result = Some(ratio.round().clamp(0.0, 100.0) as u8);
                    break;
                }
            }
        }
        CFRelease(list);
        CFRelease(blob);
        result
    }
}

/// 蓋が閉じているか（IORegistry AppleClamshellState。root 不要、#218）。
/// IOKit FFI なのでサブプロセスを使わず UI スレッドで安全に呼べる
pub fn clamshell_closed() -> bool {
    unsafe {
        let name = b"IOPMrootDomain\0";
        let matching = IOServiceMatching(name.as_ptr());
        if matching.is_null() {
            return false;
        }
        let service = IOServiceGetMatchingService(0, matching);
        // IOServiceMatching の戻り値は IOServiceGetMatchingService が消費する（CFRelease 不要）
        if service == 0 {
            return false;
        }
        let key = cf_string("AppleClamshellState");
        let value = IORegistryEntryCreateCFProperty(service, key, std::ptr::null(), 0);
        CFRelease(key);
        IOObjectRelease(service);
        if value.is_null() {
            return false;
        }
        let result = CFBooleanGetValue(value as CFBooleanRef);
        CFRelease(value);
        result
    }
}

/// pmset disablesleep の現在値を IORegistry から読む（root 不要、#218）
pub fn sleep_disabled() -> bool {
    unsafe {
        let name = b"IOPMrootDomain\0";
        let matching = IOServiceMatching(name.as_ptr());
        if matching.is_null() {
            return false;
        }
        let service = IOServiceGetMatchingService(0, matching);
        if service == 0 {
            return false;
        }
        let key = cf_string("SleepDisabled");
        let value = IORegistryEntryCreateCFProperty(service, key, std::ptr::null(), 0);
        CFRelease(key);
        IOObjectRelease(service);
        if value.is_null() {
            return false;
        }
        let result = CFBooleanGetValue(value as CFBooleanRef);
        CFRelease(value);
        result
    }
}

/// NSProcessInfo.thermalState を取得（ObjC runtime 経由、#218）
pub fn thermal_state() -> super::ThermalState {
    #[link(name = "objc", kind = "dylib")]
    extern "C" {
        fn objc_getClass(name: *const u8) -> *const c_void;
        fn sel_registerName(name: *const u8) -> *const c_void;
        fn objc_msgSend(receiver: *const c_void, sel: *const c_void, ...) -> *const c_void;
    }

    unsafe {
        let cls = objc_getClass(c"NSProcessInfo".as_ptr() as *const u8);
        if cls.is_null() {
            return super::ThermalState::Nominal;
        }
        let sel_pi = sel_registerName(c"processInfo".as_ptr() as *const u8);
        let pi = objc_msgSend(cls, sel_pi);
        if pi.is_null() {
            return super::ThermalState::Nominal;
        }
        let sel_ts = sel_registerName(c"thermalState".as_ptr() as *const u8);
        let state = objc_msgSend(pi, sel_ts);
        match state as isize {
            0 => super::ThermalState::Nominal,
            1 => super::ThermalState::Fair,
            2 => super::ThermalState::Serious,
            3 => super::ThermalState::Critical,
            _ => super::ThermalState::Nominal,
        }
    }
}

/// つながっているディスプレイの列挙に使う CoreGraphics / CoreDisplay の関数（#3142）
struct DisplayApi {
    /// `CGGetOnlineDisplayList`（眠っている面も入る。active の一覧は眠ると空になるので使わない）
    online: unsafe extern "C" fn(u32, *mut u32, *mut u32) -> i32,
    /// `CGDisplayIsBuiltin`
    is_builtin: unsafe extern "C" fn(u32) -> u32,
    /// `CoreDisplay_DisplayCreateInfoDictionary`（非公開の関数。無ければ `None` = 物理か仮想かを読めない）
    info: Option<unsafe extern "C" fn(u32) -> *const c_void>,
}

/// [`DisplayApi`] を実行時に引く。`None` = CoreGraphics を開けない。
///
/// リンクしないのは 2 つの理由から: tako-control は CLI にも入り、CLI は CoreGraphics を読み込まずに
/// 起きる（リンクすると全コマンドの起動に載る）。非公開の関数は、将来の macOS で消えたときに
/// リンクしていると**起動そのものが失敗する**。GUI では既に読み込まれているので開き直しは起きない
fn display_api() -> Option<&'static DisplayApi> {
    static API: std::sync::OnceLock<Option<DisplayApi>> = std::sync::OnceLock::new();
    API.get_or_init(|| {
        // SAFETY: システムのフレームワークを名前で開くだけ（閉じない = プロセスの寿命まで）。
        // 引いた番地は、その名前の関数の宣言どおりの型へ読み替える
        unsafe {
            let handle = libc::dlopen(
                c"/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics".as_ptr(),
                libc::RTLD_LAZY | libc::RTLD_GLOBAL,
            );
            if handle.is_null() {
                return None;
            }
            let find = |name: &std::ffi::CStr| {
                let at = libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr());
                (!at.is_null()).then_some(at)
            };
            Some(DisplayApi {
                online: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(u32, *mut u32, *mut u32) -> i32,
                >(find(c"CGGetOnlineDisplayList")?),
                is_builtin: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(u32) -> u32>(
                    find(c"CGDisplayIsBuiltin")?,
                ),
                info: find(c"CoreDisplay_DisplayCreateInfoDictionary").map(|at| {
                    std::mem::transmute::<*mut c_void, unsafe extern "C" fn(u32) -> *const c_void>(
                        at,
                    )
                }),
            })
        }
    })
    .as_ref()
}

/// CFBoolean / CFNumber を真偽として読む（どちらの型で入るかは公開されていない）
unsafe fn cf_truth(value: *const c_void) -> Option<bool> {
    if value.is_null() {
        return None;
    }
    let kind = CFGetTypeID(value);
    if kind == CFBooleanGetTypeID() {
        Some(CFBooleanGetValue(value))
    } else if kind == CFNumberGetTypeID() {
        cf_number_i32(value).map(|n| n != 0)
    } else {
        None
    }
}

/// 1 枚の種類。仮想かどうかは属性の辞書の `kCGDisplayIsVirtualDevice` で見る（実測 2026-12-22・
/// macOS 26.4: HDMI の外部 2 枚は偽・仮想ディスプレイ `tako-vd` は真）
fn display_kind(api: &DisplayApi, id: u32) -> OnlineDisplay {
    // SAFETY: 引いた関数を宣言どおりに呼ぶ。Create が返した辞書は自分で放す（Get した値は辞書のもの）
    unsafe {
        if (api.is_builtin)(id) != 0 {
            return OnlineDisplay::Builtin;
        }
        let Some(info) = api.info else {
            return OnlineDisplay::Unreadable;
        };
        let dict = info(id);
        if dict.is_null() {
            return OnlineDisplay::Unreadable;
        }
        let key = cf_string("kCGDisplayIsVirtualDevice");
        let is_virtual = cf_truth(CFDictionaryGetValue(dict, key));
        CFRelease(key);
        CFRelease(dict);
        match is_virtual {
            Some(true) => OnlineDisplay::Virtual,
            Some(false) => OnlineDisplay::Physical,
            None => OnlineDisplay::Unreadable,
        }
    }
}

/// いまつながっているディスプレイ（眠っている面も含む）。`None` = 一覧を取れない。
/// 種類は取り出すときに 1 枚ずつ聞く（[`ExternalDisplays::of`] は物理が 1 枚見つかれば止まる）
fn online_displays() -> Option<impl Iterator<Item = OnlineDisplay>> {
    const MAX: usize = 32;
    let api = display_api()?;
    let mut ids = [0u32; MAX];
    let mut count = 0u32;
    // SAFETY: 渡した長さの配列へ書かせる
    let err = unsafe { (api.online)(MAX as u32, ids.as_mut_ptr(), &mut count) };
    (err == 0).then(|| {
        ids.into_iter()
            .take(count as usize)
            .map(move |id| display_kind(api, id))
    })
}

/// 物理の外部ディスプレイがつながっているか（#3142）。サブプロセスは起こさない
/// （実測: 3 枚の構成で平均 0.3 ms。呼ぶのは蓋閉じ + `disablesleep` の間の周期だけ）
pub fn external_displays() -> ExternalDisplays {
    online_displays().map_or(ExternalDisplays::Unknown, ExternalDisplays::of)
}

/// `pmset displaysleepnow` に使う実行ファイル。**検証プロセスには本物を返さない**（#3142）。
///
/// 検証プロセス（テスト・隔離起動・セルフテスト）は起動のたびに「1 回目」になるので、本物を渡すと
/// 蓋を閉じて使っている利用者の画面を起動のたびに消してロックする。偽の置き場に `pmset` があれば
/// それ（呼ばれたことの記録用）、無ければ `None` = 何も起こさない
fn display_sleep_program() -> Option<std::ffi::OsString> {
    if tako_core::paths::is_verification_process() {
        return crate::platform::lid::pmset::fake_display_sleep();
    }
    // GUI のスリープ防止の周期から起こすので PATH で引いた絶対パスで起こす（#2519）
    Some(tako_core::platform::exe::resolve_for_spawn("pmset").into())
}

/// ディスプレイだけをスリープさせる（#311）。root 不要。打ったら `true`、検証プロセスで
/// 起こさなかったら `false`。**いつ打つかは決めない**（`lid::display_sleep` の判定を通った
/// `lid::sync_display_sleep` だけが呼ぶ）
pub fn force_display_sleep() -> bool {
    let Some(program) = display_sleep_program() else {
        return false;
    };
    let _ = std::process::Command::new(program)
        .arg("displaysleepnow")
        .output();
    true
}

// 実機の FFI が落ちない・速いこと（#2857 で `sleep_guard.rs` のテストから移した。中身は同じ）
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_ac_power_does_not_panic() {
        let _ = on_ac_power();
    }

    #[test]
    fn clamshell_closed_does_not_panic() {
        let _ = clamshell_closed();
    }

    #[test]
    fn sleep_disabled_does_not_panic() {
        let _ = sleep_disabled();
    }

    #[test]
    fn thermal_state_does_not_panic() {
        let _ = thermal_state();
    }

    /// 門（`is_verification_process`）を外すと落ちる。**実行はしない**ので、落ちるときも画面は消えない
    #[test]
    fn 検証プロセスには本物のpmsetを渡さない() {
        assert!(tako_core::paths::is_verification_process(), "前提");
        assert_eq!(
            display_sleep_program(),
            None,
            "検証プロセスが本物の pmset displaysleepnow を打てる = 利用者の画面が消えてロックされる（#3142）"
        );
    }

    /// 実機の列挙が落ちず、一覧の種類と結論が食い違わない（`--nocapture` でこの機械の構成が読める）
    #[test]
    fn つながっているディスプレイを読める() {
        let Some(displays) = online_displays() else {
            assert_eq!(external_displays(), ExternalDisplays::Unknown);
            println!("TAKO_3142: ディスプレイの一覧を取れない機械");
            return;
        };
        let displays: Vec<_> = displays.collect();
        println!(
            "TAKO_3142: 蓋閉じ={} 一覧={displays:?} 物理の外部={:?}",
            clamshell_closed(),
            external_displays()
        );
        assert_eq!(external_displays(), ExternalDisplays::of(displays));
    }

    #[test]
    fn iokit_ffi_calls_are_fast() {
        // #212: UI スレッドから 2 秒毎に呼ばれるため、サブプロセス実装への回帰を検出する
        let t0 = std::time::Instant::now();
        for _ in 0..100 {
            let _ = on_ac_power();
            let _ = clamshell_closed();
            let _ = sleep_disabled();
            let _ = thermal_state();
        }
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(1),
            "IOKit FFI ×100 が {:?} かかった（サブプロセス実装への回帰の疑い）",
            t0.elapsed()
        );
    }
}
