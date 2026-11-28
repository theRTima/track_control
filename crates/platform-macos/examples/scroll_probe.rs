//! Checks the scroll tap against synthetic scroll streams.
//!
//! `cargo run -p trackcontrol-platform-macos --example scroll_probe`
//!
//! A second tap behind ours counts what survives, so the output says how many
//! events of each kind reached the rest of the system.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::Arc;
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
    fn CGEventCreateScrollWheelEvent(
        source: *const c_void,
        units: u32,
        wheel_count: u32,
        ...
    ) -> *mut c_void;
    fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
    fn CGEventPost(location: u32, event: *mut c_void);
    fn CFRelease(value: *const c_void);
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
const HID_EVENT_TAP: u32 = 0;
const SCROLL_WHEEL_EVENT: u32 = 22;
const UNIT_LINE: u32 = 1;

const FIELD_IS_CONTINUOUS: u32 = 88;
const FIELD_SCROLL_PHASE: u32 = 99;
const FIELD_MOMENTUM_PHASE: u32 = 123;

type TapCallback =
    unsafe extern "C" fn(proxy: *mut c_void, kind: u32, event: *mut c_void, refcon: *mut c_void)
        -> *mut c_void;

struct Counters {
    vertical: AtomicUsize,
    horizontal: AtomicUsize,
    momentum: AtomicUsize,
    wheel: AtomicUsize,
    last_delta_axis1: AtomicI64,
    last_delta_axis2: AtomicI64,
}

static COUNTERS: Counters = Counters {
    vertical: AtomicUsize::new(0),
    horizontal: AtomicUsize::new(0),
    momentum: AtomicUsize::new(0),
    wheel: AtomicUsize::new(0),
    last_delta_axis1: AtomicI64::new(0),
    last_delta_axis2: AtomicI64::new(0),
};

unsafe extern "C" fn count_callback(
    _proxy: *mut c_void,
    kind: u32,
    event: *mut c_void,
    _refcon: *mut c_void,
) -> *mut c_void {
    if kind == SCROLL_WHEEL_EVENT {
        let continuous = unsafe { CGEventGetIntegerValueField(event, FIELD_IS_CONTINUOUS) } != 0;
        let momentum = unsafe { CGEventGetIntegerValueField(event, FIELD_MOMENTUM_PHASE) };
        // Line-unit events carry the deltas in 11/12; the system converts some
        // to fixed point in 93/94, so read whichever is filled.
        let mut delta1 = unsafe { CGEventGetIntegerValueField(event, 11) };
        let mut delta2 = unsafe { CGEventGetIntegerValueField(event, 12) };
        if delta1 == 0 && delta2 == 0 {
            delta1 = unsafe { CGEventGetIntegerValueField(event, 93) };
            delta2 = unsafe { CGEventGetIntegerValueField(event, 94) };
        }
        COUNTERS.last_delta_axis1.store(delta1, Ordering::Relaxed);
        COUNTERS.last_delta_axis2.store(delta2, Ordering::Relaxed);
        if !continuous {
            COUNTERS.wheel.fetch_add(1, Ordering::Relaxed);
        } else if momentum != 0 {
            COUNTERS.momentum.fetch_add(1, Ordering::Relaxed);
        } else if delta2 != 0 {
            COUNTERS.horizontal.fetch_add(1, Ordering::Relaxed);
        } else {
            COUNTERS.vertical.fetch_add(1, Ordering::Relaxed);
        }
    }
    event
}

/// A tap behind ours, so it sees only what we let through.
fn start_listener() -> std::thread::JoinHandle<()> {
    std::thread::spawn(|| {
        let tap = unsafe {
            CGEventTapCreate(
                SESSION_EVENT_TAP,
                TAIL_APPEND,
                0,
                1 << SCROLL_WHEEL_EVENT,
                count_callback,
                null_mut(),
            )
        };
        if tap.is_null() {
            eprintln!("listener: no event tap (Accessibility access needed)");
            return;
        }
        let run_loop = unsafe { CFRunLoopGetCurrent() };
        let source = unsafe { CFMachPortCreateRunLoopSource(null_mut(), tap, 0) };
        unsafe {
            CFRunLoopAddSource(run_loop, source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            CFRunLoopRun();
        }
    })
}

fn post(continuous: bool, phase: i64, momentum: i64, vertical: i32, horizontal: i32) {
    unsafe {
        let event = CGEventCreateScrollWheelEvent(null_mut(), UNIT_LINE, 2, vertical, horizontal);
        CGEventSetIntegerValueField(event, FIELD_IS_CONTINUOUS, if continuous { 1 } else { 0 });
        CGEventSetIntegerValueField(event, FIELD_SCROLL_PHASE, phase);
        CGEventSetIntegerValueField(event, FIELD_MOMENTUM_PHASE, momentum);
        // Posted below the session tap, so our own filter sees it the way it
        // sees a real trackpad.
        CGEventPost(HID_EVENT_TAP, event);
        CFRelease(event as *const c_void);
    }
}

fn report(label: &str) {
    println!(
        "{label}: vertical {}, horizontal {}, momentum {}, mouse wheel {}",
        COUNTERS.vertical.load(Ordering::Relaxed),
        COUNTERS.horizontal.load(Ordering::Relaxed),
        COUNTERS.momentum.load(Ordering::Relaxed),
        COUNTERS.wheel.load(Ordering::Relaxed),
    );
}

fn reset() {
    COUNTERS.vertical.store(0, Ordering::Relaxed);
    COUNTERS.horizontal.store(0, Ordering::Relaxed);
    COUNTERS.momentum.store(0, Ordering::Relaxed);
    COUNTERS.wheel.store(0, Ordering::Relaxed);
}

fn main() {
    let _listener = start_listener();
    std::thread::sleep(Duration::from_millis(300));

    let active = Arc::new(AtomicBool::new(false));
    let _suppressor = trackcontrol_platform_macos::scroll::Suppressor::start(active.clone())
        .expect("scroll tap");

    // A vertical swipe stream with nobody swiping: everything must arrive.
    reset();
    post(true, 1, 0, -3, 0);
    post(true, 2, 0, -5, 0);
    post(true, 4, 0, -2, 0);
    std::thread::sleep(Duration::from_millis(300));
    report("idle, vertical stream posted");

    // The same stream while a swipe runs: nothing must arrive. The flag has to
    // stay set while the events are being delivered, not only while posting.
    reset();
    active.store(true, Ordering::SeqCst);
    post(true, 1, 0, -3, 0);
    post(true, 2, 0, -5, 0);
    post(true, 4, 0, -2, 0);
    post(true, 0, 1, -4, 0);
    post(true, 0, 2, -3, 0);
    std::thread::sleep(Duration::from_millis(300));
    report("swipe, stream plus its momentum, flag still set");
    active.store(false, Ordering::SeqCst);
    post(true, 0, 4, -1, 0);
    std::thread::sleep(Duration::from_millis(300));
    report("gesture over, momentum end arrives");

    // A horizontal stream the person starts afterwards must arrive again.
    reset();
    post(true, 1, 0, 0, -6);
    post(true, 2, 0, 0, -4);
    post(true, 4, 0, 0, -1);
    std::thread::sleep(Duration::from_millis(300));
    report("after the swipe, horizontal stream");

    // A mouse wheel during a swipe is the person scrolling, not our gesture.
    reset();
    active.store(true, Ordering::SeqCst);
    post(false, 0, 0, -1, 0);
    post(false, 0, 0, -1, 0);
    std::thread::sleep(Duration::from_millis(300));
    active.store(false, Ordering::SeqCst);
    report("swipe, mouse wheel");

    // Field numbers: what the tap reads back has to be what was set.
    post(true, 2, 0, 0, -5);
    std::thread::sleep(Duration::from_millis(200));
    println!(
        "field check: axis1 {}, axis2 {}",
        COUNTERS.last_delta_axis1.load(Ordering::Relaxed),
        COUNTERS.last_delta_axis2.load(Ordering::Relaxed)
    );
}
