//! The keyboard backlight through the private CoreBrightness framework.
//!
//! `KeyboardBrightnessClient` is what the keyboard's brightness keys end up
//! calling: it reads the level and sets it in one go, so a swipe moves the light
//! smoothly instead of pressing a key sixteen times with pauses in between. The
//! framework is loaded at runtime; if the class is missing the caller falls back
//! to the media keys.

use std::ffi::{c_char, c_void, CStr};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::msg_send;

extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
}

const RTLD_LAZY: i32 = 1;

fn load() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let path = b"/System/Library/PrivateFrameworks/CoreBrightness.framework/CoreBrightness\0";
        let _ = unsafe { dlopen(path.as_ptr() as *const c_char, RTLD_LAZY) };
    });
}

pub struct KeyboardBacklight {
    client: Retained<AnyObject>,
}

impl KeyboardBacklight {
    /// Binds to the private client, or `None` where the framework does not have
    /// it (another macOS, or a Mac without a backlit keyboard).
    pub fn new() -> Option<Self> {
        load();
        let name = CStr::from_bytes_with_nul(b"KeyboardBrightnessClient\0").ok()?;
        let class = AnyClass::get(name)?;
        let client: *mut AnyObject = unsafe { msg_send![class, alloc] };
        let client: *mut AnyObject = unsafe { msg_send![client, init] };
        let client = unsafe { Retained::from_raw(client) }?;
        Some(Self { client })
    }

    /// The identifier of the built-in keyboard; the methods take it as a plain
    /// `unsigned long long`, not as an object.
    fn keyboard(&self) -> Option<u64> {
        let ids: *mut AnyObject = unsafe { msg_send![&*self.client, copyKeyboardBacklightIDs] };
        let ids = unsafe { Retained::from_raw(ids) }?;
        let count: usize = unsafe { msg_send![&*ids, count] };
        if count == 0 {
            return None;
        }
        let first: *mut AnyObject = unsafe { msg_send![&*ids, objectAtIndex: 0usize] };
        if first.is_null() {
            return None;
        }
        Some(unsafe { msg_send![first, unsignedLongLongValue] })
    }

    /// The current level, `0.0..=1.0`.
    pub fn brightness(&self) -> Option<f32> {
        let keyboard = self.keyboard()?;
        let value: f32 = unsafe { msg_send![&*self.client, brightnessForKeyboard: keyboard] };
        value.is_finite().then_some(value.clamp(0.0, 1.0))
    }

    /// Sets the level, clamped the way the system does.
    pub fn set_brightness(&self, value: f32) {
        let Some(keyboard) = self.keyboard() else {
            return;
        };
        let value = value.clamp(0.0, 1.0);
        let _: bool = unsafe {
            msg_send![&*self.client, setBrightness: value, forKeyboard: keyboard]
        };
    }

    /// Whether macOS is currently dimming the keyboard for ambient light.
    pub fn is_dimmed(&self) -> bool {
        let Some(keyboard) = self.keyboard() else {
            return false;
        };
        let dimmed: bool =
            unsafe { msg_send![&*self.client, isBacklightDimmedOnKeyboard: keyboard] };
        dimmed
    }
}
