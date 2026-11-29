//! Watches the system-defined key events this process posts.
//!
//! `cargo run -p trackcontrol-platform-macos --example key_probe`
//!
//! An event tap listens for `NX_SYSDEFINED` at the session level, the volume and
//! illumination keys are posted through the same function the app uses, and every
//! event the tap sees is printed with its subtype, data1, flags and timestamp —
//! so the two can be compared field by field.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: TapCallback,
        user_info: *mut c_void,
    ) -> *mut c_void;
    fn CGEventTapEnable(tap: *mut c_void, enable: bool);
    fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
    fn CGEventGetTimestamp(event: *mut c_void) -> u64;
    static kCFRunLoopCommonModes: *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFMachPortCreateRunLoopSource(
        allocator: *const c_void,
        port: *mut c_void,
        order: isize,
    ) -> *mut c_void;
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopAddSource(run_loop: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopRun();
}

const SESSION_EVENT_TAP: u32 = 1;
const TAIL_APPEND: u32 = 1;
const SYSTEM_DEFINED: u32 = 14;
const FIELD_SUBTYPE: u32 = 83;
const FIELD_DATA1: u32 = 149;

static SEEN: AtomicUsize = AtomicUsize::new(0);

type TapCallback =
    unsafe extern "C" fn(proxy: *mut c_void, kind: u32, event: *mut c_void, refcon: *mut c_void)
        -> *mut c_void;

unsafe extern "C" fn watch(
    _proxy: *mut c_void,
    kind: u32,
    event: *mut c_void,
    _refcon: *mut c_void,
) -> *mut c_void {
    if kind == SYSTEM_DEFINED {
        let subtype = unsafe { CGEventGetIntegerValueField(event, FIELD_SUBTYPE) };
        let data1 = unsafe { CGEventGetIntegerValueField(event, FIELD_DATA1) };
        let timestamp = unsafe { CGEventGetTimestamp(event) };
        let key = data1 >> 16;
        let state = data1 & 0xffff;
        println!(
            "  event: subtype {subtype}, key {key}, state 0x{state:04x}, data1 0x{data1:016x}, timestamp {timestamp}"
        );
        SEEN.fetch_add(1, Ordering::Relaxed);
    }
    event
}

fn start_listener() {
    std::thread::spawn(|| {
        let tap = unsafe {
            CGEventTapCreate(
                SESSION_EVENT_TAP,
                TAIL_APPEND,
                0,
                1 << SYSTEM_DEFINED,
                watch,
                null_mut(),
            )
        };
        if tap.is_null() {
            eprintln!("listener: no event tap");
            return;
        }
        let run_loop = unsafe { CFRunLoopGetCurrent() };
        let source = unsafe { CFMachPortCreateRunLoopSource(null_mut(), tap, 0) };
        unsafe {
            CFRunLoopAddSource(run_loop, source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            CFRunLoopRun();
        }
    });
}

fn main() {
    start_listener();
    std::thread::sleep(Duration::from_millis(400));

    println!("volume down (this one changes the level):");
    trackcontrol_platform_macos::system::post_media_key(
        trackcontrol_platform_macos::system::SOUND_DOWN,
    );
    std::thread::sleep(Duration::from_millis(400));

    println!("keyboard backlight up (this one does not):");
    trackcontrol_platform_macos::system::post_media_key(
        trackcontrol_platform_macos::system::ILLUMINATION_UP,
    );
    std::thread::sleep(Duration::from_millis(600));

    println!("events seen: {}", SEEN.load(Ordering::Relaxed));
}
