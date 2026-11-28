//! The `com.rtima.trackcontrol` user defaults: the keys the settings window
//! writes and the gesture loop reads.

use std::ffi::{c_char, c_double, c_void, CStr, CString};
use std::sync::OnceLock;
use std::ptr::null;

use trackcontrol_core::settings::Settings;
use trackcontrol_core::types::{Action, Side};

type CFStringRef = *const c_void;
type CFTypeRef = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        bytes: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFStringGetCString(
        string: CFStringRef,
        buffer: *mut c_char,
        size: isize,
        encoding: u32,
    ) -> bool;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFStringGetLength(string: CFStringRef) -> isize;
    fn CFNumberCreate(allocator: *const c_void, kind: i32, value: *const c_void) -> CFTypeRef;
    fn CFNumberGetValue(number: CFTypeRef, kind: i32, value: *mut c_void) -> bool;
    fn CFBooleanGetValue(value: CFTypeRef) -> bool;
    fn CFGetTypeID(value: CFTypeRef) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFRelease(value: CFTypeRef);
    static kCFBooleanTrue: CFTypeRef;
    static kCFBooleanFalse: CFTypeRef;

    fn CFPreferencesCopyAppValue(key: CFStringRef, application: CFStringRef) -> CFTypeRef;
    fn CFPreferencesSetAppValue(key: CFStringRef, value: CFTypeRef, application: CFStringRef);
    fn CFPreferencesAppSynchronize(application: CFStringRef) -> bool;
}

const UTF8: u32 = 0x0800_0100;
const NUMBER_FLOAT64: i32 = 6;

const DOMAIN: &str = "com.rtima.trackcontrol";
const KEY_EDGE_ZONE: &str = "edgeZone";
const KEY_MENU_ICON: &str = "showMenuBarIcon";

/// A `CFString` for `value`, or `None` if it cannot be made. Nothing here may
/// panic: the app is built with `panic = "abort"`, so an assert would kill it.
fn cf(value: &str) -> Option<CFStringRef> {
    let c_string = CString::new(value).ok()?;
    let string = unsafe { CFStringCreateWithCString(null(), c_string.as_ptr(), UTF8) };
    (!string.is_null()).then_some(string)
}

/// The preferences domain, made once and kept: `CFPreferences` takes a string
/// for every call, and making it per call leaked one for each load and save.
fn domain() -> CFStringRef {
    static DOMAIN_REF: OnceLock<usize> = OnceLock::new();
    let address = *DOMAIN_REF.get_or_init(|| cf(DOMAIN).map_or(0, |string| string as usize));
    address as CFStringRef
}

unsafe fn string_of(value: CFTypeRef) -> Option<String> {
    if value.is_null() || unsafe { CFGetTypeID(value) } != unsafe { CFStringGetTypeID() } {
        return None;
    }
    let string = value as CFStringRef;
    let length = unsafe { CFStringGetLength(string) };
    let capacity = unsafe { CFStringGetMaximumSizeForEncoding(length, UTF8) } + 1;
    let mut buffer = vec![0i8; capacity as usize];
    let ok = unsafe { CFStringGetCString(string, buffer.as_mut_ptr(), capacity, UTF8) };
    if !ok {
        return None;
    }
    Some(unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy().into_owned())
}

unsafe fn number_of(value: CFTypeRef) -> Option<f64> {
    if value.is_null() || unsafe { CFGetTypeID(value) } != unsafe { CFNumberGetTypeID() } {
        return None;
    }
    let mut number: c_double = 0.0;
    let ok = unsafe {
        CFNumberGetValue(
            value,
            NUMBER_FLOAT64,
            &mut number as *mut c_double as *mut c_void,
        )
    };
    ok.then_some(number)
}

unsafe fn boolean_of(value: CFTypeRef) -> Option<bool> {
    if value.is_null() || unsafe { CFGetTypeID(value) } != unsafe { CFBooleanGetTypeID() } {
        return None;
    }
    Some(unsafe { CFBooleanGetValue(value) })
}

unsafe fn copy_value(key: &str) -> Option<CFTypeRef> {
    let key = cf(key)?;
    let domain = domain();
    let value = if domain.is_null() {
        std::ptr::null()
    } else {
        unsafe { CFPreferencesCopyAppValue(key, domain) }
    };
    unsafe { CFRelease(key) };
    (!value.is_null()).then_some(value)
}

/// Reads the domain; `None` when nothing was ever written to it.
/// The menu bar icon is UI state, so it comes back separately.
pub fn load() -> Option<(Settings, bool)> {
    let mut settings = Settings::default();
    let mut icon_visible = true;
    let mut found = false;

    if let Some(value) = unsafe { copy_value(KEY_EDGE_ZONE) } {
        if let Some(zone) = unsafe { number_of(value) } {
            settings.set_edge_zone(zone as f32);
            found = true;
        }
        unsafe { CFRelease(value) };
    }
    if let Some(value) = unsafe { copy_value(KEY_MENU_ICON) } {
        if let Some(visible) = unsafe { boolean_of(value) } {
            icon_visible = visible;
            found = true;
        }
        unsafe { CFRelease(value) };
    }
    for side in Side::ALL {
        let key = format!("action.{}", side.key());
        if let Some(value) = unsafe { copy_value(&key) } {
            if let Some(name) = unsafe { string_of(value) } {
                if let Some(action) = Action::from_key(&name) {
                    settings.set_action(side, action);
                    found = true;
                }
            }
            unsafe { CFRelease(value) };
        }
    }
    found.then_some((settings, icon_visible))
}

fn set_string(key: &str, value: &str) {
    let (Some(key), Some(value), domain) = (cf(key), cf(value), domain()) else {
        return;
    };
    if domain.is_null() {
        return;
    }
    unsafe {
        CFPreferencesSetAppValue(key, value, domain);
        CFRelease(key);
        CFRelease(value);
    }
}

fn set_double(key: &str, value: f64) {
    let Some(key) = cf(key) else { return };
    let domain = domain();
    if domain.is_null() {
        unsafe { CFRelease(key) };
        return;
    }
    let number = unsafe {
        CFNumberCreate(
            null(),
            NUMBER_FLOAT64,
            &value as *const c_double as *const c_void,
        )
    };
    unsafe {
        CFPreferencesSetAppValue(key, number, domain);
        CFRelease(key);
        CFRelease(number);
    }
}

fn set_bool(key: &str, value: bool) {
    let Some(key) = cf(key) else { return };
    let domain = domain();
    if domain.is_null() {
        unsafe { CFRelease(key) };
        return;
    }
    let flag = if value {
        unsafe { kCFBooleanTrue }
    } else {
        unsafe { kCFBooleanFalse }
    };
    unsafe {
        CFPreferencesSetAppValue(key, flag, domain);
        CFRelease(key);
    }
}

/// Writes every value, then flushes the domain.
pub fn save(settings: &Settings, icon_visible: bool) {
    set_double(KEY_EDGE_ZONE, settings.edge_zone() as f64);
    set_bool(KEY_MENU_ICON, icon_visible);
    for side in Side::ALL {
        set_string(
            &format!("action.{}", side.key()),
            settings.action(side).key(),
        );
    }
    unsafe { CFPreferencesAppSynchronize(domain()) };
}
