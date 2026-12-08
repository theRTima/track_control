use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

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
    fn CFRunLoopStop(run_loop: *mut c_void);
    fn CFRelease(value: *const c_void);
}

const SESSION_EVENT_TAP: u32 = 1;
const HEAD_INSERT_EVENT_TAP: u32 = 0;
const TAP_OPTION_DEFAULT: u32 = 0;
const SCROLL_WHEEL_EVENT: u32 = 22;
// The two notification kinds the system sends a tap when it turns it off.
const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

// CGEventField numbers: isContinuous, scrollPhase and momentumPhase.
const FIELD_IS_CONTINUOUS: u32 = 88;
const FIELD_SCROLL_PHASE: u32 = 99;
const FIELD_MOMENTUM_PHASE: u32 = 123;

// CGScrollPhase began, CGScrollMomentumPhase ended.
const PHASE_BEGAN: i64 = 1;
const MOMENTUM_ENDED: i64 = 4;

// A stream whose end never arrives must not block scrolling for good.
const STALE_STREAM: std::time::Duration = std::time::Duration::from_millis(300);

type TapCallback =
    unsafe extern "C" fn(proxy: *mut c_void, kind: u32, event: *mut c_void, refcon: *mut c_void)
        -> *mut c_void;

#[derive(Clone, Copy, Debug, Default)]
struct ScrollStream {
    continuous: bool,
    phase: i64,
    momentum: i64,
}

#[derive(Debug, Default)]
struct Suppression {
    stream_open: bool,
    last_drop: Option<Instant>,
}

impl Suppression {
    fn decide(&mut self, active: bool, event: ScrollStream, now: Instant) -> bool {
        if active {
            if event.continuous {
                self.stream_open = true;
            }
            self.last_drop = Some(now);
            return true;
        }

        // Momentum never carries a `began`, so this is a new scroll, not the tail.
        if event.phase == PHASE_BEGAN {
            self.stream_open = false;
            return false;
        }

        if !self.stream_open || !event.continuous {
            return false;
        }
        if self
            .last_drop
            .map(|at| now.duration_since(at) > STALE_STREAM)
            .unwrap_or(true)
        {
            self.stream_open = false;
            return false;
        }

        self.last_drop = Some(now);
        let finished =
            event.momentum == MOMENTUM_ENDED || (event.phase == 0 && event.momentum == 0);
        if finished {
            self.stream_open = false;
        }
        true
    }
}

struct TapState {
    tap: AtomicPtr<c_void>,
    active: Arc<AtomicBool>,
}

pub struct Suppressor {
    run_loop: *mut c_void,
    thread: Option<JoinHandle<()>>,
    state: usize,
}

impl Suppressor {
    pub fn start(active: Arc<AtomicBool>) -> Option<Self> {
        let state = Box::into_raw(Box::new(TapState {
            tap: AtomicPtr::new(null_mut()),
            active,
        }));
        let address = state as usize;
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<usize>();

        let thread = std::thread::Builder::new()
            .name("TrackControl.ScrollTap".into())
            .spawn(move || {
                let state = address as *mut TapState;
                let tap = unsafe {
                    CGEventTapCreate(
                        SESSION_EVENT_TAP,
                        HEAD_INSERT_EVENT_TAP,
                        TAP_OPTION_DEFAULT,
                        1 << SCROLL_WHEEL_EVENT,
                        tap_callback,
                        state as *mut c_void,
                    )
                };
                if tap.is_null() {
                    eprintln!("scroll suppressor: no event tap (Accessibility access needed)");
                    let _ = ready_tx.send(0);
                    return;
                }
                unsafe { &*state }.tap.store(tap, Ordering::SeqCst);

                let run_loop = unsafe { CFRunLoopGetCurrent() };
                let source = unsafe { CFMachPortCreateRunLoopSource(null_mut(), tap, 0) };
                unsafe {
                    CFRunLoopAddSource(run_loop, source, kCFRunLoopCommonModes);
                    CGEventTapEnable(tap, true);
                }
                let _ = ready_tx.send(run_loop as usize);
                unsafe { CFRunLoopRun() };
                unsafe {
                    CGEventTapEnable(tap, false);
                    CFRelease(source);
                }
            });
        let Ok(thread) = thread else {
            drop(unsafe { Box::from_raw(state) });
            return None;
        };

        let run_loop = ready_rx.recv().ok()? as *mut c_void;
        if run_loop.is_null() {
            return None;
        }
        Some(Self {
            run_loop,
            thread: Some(thread),
            state: address,
        })
    }

    pub fn stop(&mut self) {
        if !self.run_loop.is_null() {
            unsafe { CFRunLoopStop(self.run_loop) };
            self.run_loop = null_mut();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if self.state != 0 {
            drop(unsafe { Box::from_raw(self.state as *mut TapState) });
            self.state = 0;
        }
    }
}

impl Drop for Suppressor {
    fn drop(&mut self) {
        self.stop();
    }
}

thread_local! {
    static SUPPRESSION: std::cell::RefCell<Suppression> =
        std::cell::RefCell::new(Suppression::default());
}

unsafe extern "C" fn tap_callback(
    _proxy: *mut c_void,
    kind: u32,
    event: *mut c_void,
    refcon: *mut c_void,
) -> *mut c_void {
    if refcon.is_null() {
        return event;
    }
    let state = unsafe { &*(refcon as *const TapState) };

    if kind == TAP_DISABLED_BY_TIMEOUT || kind == TAP_DISABLED_BY_USER_INPUT {
        let tap = state.tap.load(Ordering::SeqCst);
        if !tap.is_null() {
            unsafe { CGEventTapEnable(tap, true) };
        }
        return event;
    }

    let stream = ScrollStream {
        continuous: unsafe { CGEventGetIntegerValueField(event, FIELD_IS_CONTINUOUS) } != 0,
        phase: unsafe { CGEventGetIntegerValueField(event, FIELD_SCROLL_PHASE) },
        momentum: unsafe { CGEventGetIntegerValueField(event, FIELD_MOMENTUM_PHASE) },
    };
    let active = state.active.load(Ordering::Relaxed);
    let swallow = SUPPRESSION
        .with(|suppression| suppression.borrow_mut().decide(active, stream, Instant::now()));

    if swallow {
        null_mut() // dropping the event swallows the scroll
    } else {
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn trackpad(phase: i64, momentum: i64) -> ScrollStream {
        ScrollStream {
            continuous: true,
            phase,
            momentum,
        }
    }

    #[test]
    fn drops_the_stream_that_starts_during_the_swipe() {
        let mut suppression = Suppression::default();
        let now = Instant::now();

        assert!(suppression.decide(true, trackpad(PHASE_BEGAN, 0), now));
        assert!(suppression.decide(true, trackpad(2, 0), now));
        assert!(suppression.decide(true, trackpad(4, 0), now));
        assert!(suppression.decide(false, trackpad(0, PHASE_BEGAN), now));
        assert!(suppression.decide(false, trackpad(0, 2), now));
        assert!(suppression.decide(false, trackpad(0, MOMENTUM_ENDED), now));
        assert!(!suppression.decide(false, trackpad(PHASE_BEGAN, 0), now));
    }

    #[test]
    fn lets_normal_scrolling_through() {
        let mut suppression = Suppression::default();
        let now = Instant::now();

        assert!(!suppression.decide(false, trackpad(PHASE_BEGAN, 0), now));
        assert!(!suppression.decide(false, trackpad(2, 0), now));
        assert!(!suppression.decide(false, trackpad(0, PHASE_BEGAN), now));
    }

    #[test]
    fn a_mouse_wheel_is_dropped_during_a_swipe_but_opens_no_stream() {
        let mut suppression = Suppression::default();
        let now = Instant::now();
        let wheel = ScrollStream {
            continuous: false,
            phase: 0,
            momentum: 0,
        };

        assert!(suppression.decide(true, wheel, now));
        assert!(!suppression.decide(false, wheel, now));
    }

    #[test]
    fn gives_a_missed_end_time_out() {
        let mut suppression = Suppression::default();
        let start = Instant::now();
        assert!(suppression.decide(true, trackpad(PHASE_BEGAN, 0), start));
        let late = start + STALE_STREAM + Duration::from_millis(100);
        assert!(!suppression.decide(false, trackpad(2, 0), late));
        assert!(!suppression.decide(false, trackpad(2, 0), late));
    }

    #[test]
    fn the_next_scroll_after_a_swipe_is_the_persons_again() {
        let mut suppression = Suppression::default();
        let start = Instant::now();
        assert!(suppression.decide(true, trackpad(PHASE_BEGAN, 0), start));
        assert!(suppression.decide(true, trackpad(2, 0), start));
        assert!(!suppression.decide(false, trackpad(PHASE_BEGAN, 0), start));
        assert!(!suppression.decide(false, trackpad(2, 0), start));
        assert!(!suppression.decide(false, trackpad(4, 0), start));
    }

    #[test]
    fn a_scroll_that_started_before_the_swipe_stays_its_own() {
        let mut suppression = Suppression::default();
        let now = Instant::now();
        assert!(!suppression.decide(false, trackpad(PHASE_BEGAN, 0), now));
        assert!(suppression.decide(true, trackpad(2, 0), now));
        assert!(suppression.decide(false, trackpad(4, 0), now));
        assert!(suppression.decide(false, trackpad(0, MOMENTUM_ENDED), now));
        assert!(!suppression.decide(false, trackpad(PHASE_BEGAN, 0), now));
    }
}
