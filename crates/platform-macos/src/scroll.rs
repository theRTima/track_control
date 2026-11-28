//! Drops scroll events while a swipe is running, so adjusting the volume does
//! not also scroll the window underneath.
//!
//! Two things make this harder than "drop while the gesture is active":
//!
//! * a two-finger swipe is a *scroll stream* — `began`, `changed`, `ended` — and
//!   its momentum keeps arriving after the fingers leave the edge. Dropping only
//!   the events that arrive while the gesture is active lets that tail through,
//!   which is what panned the window sideways just after a horizontal swipe;
//! * macOS disables an event tap it thinks is slow, and the tap then stops
//!   seeing events until it is enabled again.
//!
//! So the tap remembers the stream that started inside a gesture and swallows it
//! to its end, leaves discrete mouse wheels alone, and re-enables itself when
//! the system turns it off.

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
const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

/// `CGEventField` values that describe a scroll stream.
const FIELD_IS_CONTINUOUS: u32 = 88;
const FIELD_SCROLL_PHASE: u32 = 99;
const FIELD_MOMENTUM_PHASE: u32 = 123;

#[cfg_attr(not(test), allow(dead_code))]
const PHASE_BEGAN: i64 = 1;
const MOMENTUM_ENDED: i64 = 4;

/// A stream is given up on when no event follows for this long: the system
/// normally ends it, but a missed "ended" must not block scrolling for good.
const STALE_STREAM: std::time::Duration = std::time::Duration::from_millis(1500);

type TapCallback =
    unsafe extern "C" fn(proxy: *mut c_void, kind: u32, event: *mut c_void, refcon: *mut c_void)
        -> *mut c_void;

/// What one scroll event says about the stream it belongs to.
#[derive(Clone, Copy, Debug, Default)]
struct ScrollStream {
    /// Trackpad scrolling is continuous; a mouse wheel is not.
    continuous: bool,
    phase: i64,
    momentum: i64,
}

/// The decision itself, kept apart from the plumbing so it can be tested.
#[derive(Debug, Default)]
struct Suppression {
    /// A stream began while a swipe was running, so it is swallowed to its end.
    stream_open: bool,
    last_drop: Option<Instant>,
}

impl Suppression {
    fn decide(&mut self, active: bool, event: ScrollStream, now: Instant) -> bool {
        if active {
            // Whatever stream is in flight is the swipe's own: the `began` event
            // arrives before the recognizer has seen enough frames to call it a
            // gesture, so waiting for that phase would let the tail through.
            // Only a continuous stream has momentum to swallow afterwards.
            if event.continuous {
                self.stream_open = true;
            }
            self.last_drop = Some(now);
            return true;
        }

        // The tail of the swipe's own stream: its `ended` event and the momentum
        // that follows the fingers. A mouse wheel has none of that.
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

/// The tap handle and the flag it reads; both live in the tap's refcon.
struct TapState {
    tap: AtomicPtr<c_void>,
    active: Arc<AtomicBool>,
}

/// The tap itself; the "is a gesture running" flag belongs to the platform and
/// is shared with it, so nothing outside needs to know this type's state.
pub struct Suppressor {
    run_loop: *mut c_void,
    thread: Option<JoinHandle<()>>,
    /// The refcon the callbacks read, freed once the tap has stopped.
    state: usize,
}

impl Suppressor {
    pub fn start(active: Arc<AtomicBool>) -> Option<Self> {
        let state = Box::into_raw(Box::new(TapState {
            tap: AtomicPtr::new(null_mut()),
            active,
        }));
        // A raw pointer is not Send; the address travels as a number.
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
                // The callback needs the handle to re-enable a tap that the
                // system turned off.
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
            // Nothing runs, so the refcon has no reader: free it here.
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

    // The system disables a tap that looks slow. Without this the tap stays dead
    // and scrolling quietly stops being suppressed.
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
        // Momentum follows the fingers and belongs to the same stream.
        assert!(suppression.decide(false, trackpad(0, PHASE_BEGAN), now));
        assert!(suppression.decide(false, trackpad(0, 2), now));
        // The end of the momentum is dropped too, then scrolling is the person's.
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
        // Nothing to swallow once the gesture is over.
        assert!(!suppression.decide(false, wheel, now));
    }

    #[test]
    fn gives_a_missed_end_time_out() {
        let mut suppression = Suppression::default();
        let start = Instant::now();
        assert!(suppression.decide(true, trackpad(PHASE_BEGAN, 0), start));
        // No "ended" arrives: the stream must not block scrolling forever.
        let late = start + Duration::from_millis(1600);
        assert!(!suppression.decide(false, trackpad(2, 0), late));
        assert!(!suppression.decide(false, trackpad(2, 0), late));
    }

    #[test]
    fn a_scroll_that_started_before_the_swipe_stays_its_own() {
        let mut suppression = Suppression::default();
        let now = Instant::now();
        // The person was already scrolling; the swipe interrupts it.
        assert!(!suppression.decide(false, trackpad(PHASE_BEGAN, 0), now));
        assert!(suppression.decide(true, trackpad(2, 0), now));
        assert!(suppression.decide(false, trackpad(4, 0), now));
        assert!(suppression.decide(false, trackpad(0, MOMENTUM_ENDED), now));
        assert!(!suppression.decide(false, trackpad(PHASE_BEGAN, 0), now));
    }
}
