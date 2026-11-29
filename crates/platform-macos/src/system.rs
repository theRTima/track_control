//! Display brightness, the system media keys, and the Accessibility check.

use std::ffi::{c_char, c_void, CString};
use std::sync::OnceLock;

type BrightnessGetter = unsafe extern "C" fn(u32, *mut f32) -> i32;
type BrightnessSetter = unsafe extern "C" fn(u32, f32) -> i32;

struct DisplayServices {
    get: BrightnessGetter,
    set: BrightnessSetter,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGEventCreateKeyboardEvent(source: *mut c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventSourceCreate(state: i32) -> *mut c_void;
    fn CGEventCreate(source: *mut c_void) -> *mut c_void;
    fn CGEventSetType(event: *mut c_void, kind: u32);
    fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    fn CGEventPost(tap: u32, event: *mut c_void);
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CFRelease(value: *const c_void);
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    static kAXTrustedCheckOptionPrompt: *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFBooleanTrue: *const c_void;
    static kCFTypeDictionaryKeyCallBacks: *const c_void;
    static kCFTypeDictionaryValueCallBacks: *const c_void;
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *const c_void;
}

extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

const RTLD_NOW: i32 = 0x2;
const NX_SYSTEM_DEFINED: u32 = 14;
const HID_EVENT_TAP: u32 = 0;

// Field numbers taken from the CGEvent an `NSEvent.otherEvent(type: .systemDefined)`
// produces: subtype, data1 and data2 are not the public field names.
const FIELD_SUBTYPE: u32 = 83;
const FIELD_DATA1: u32 = 149;
const FIELD_DATA2: u32 = 150;

/// Volume keys, as the Fn row presses them.
pub const SOUND_UP: i32 = 0;
pub const SOUND_DOWN: i32 = 1;
pub const ILLUMINATION_UP: i32 = 21;
pub const ILLUMINATION_DOWN: i32 = 22;

fn display_services() -> Option<&'static DisplayServices> {
    static API: OnceLock<Option<DisplayServices>> = OnceLock::new();
    API.get_or_init(|| {
        let path = CString::new(
            "/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices",
        )
        .ok()?;
        let handle = unsafe { dlopen(path.as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            eprintln!("brightness: DisplayServices unavailable");
            return None;
        }
        let get: BrightnessGetter = unsafe { symbol(handle, "DisplayServicesGetBrightness") }?;
        let set: BrightnessSetter = unsafe { symbol(handle, "DisplayServicesSetBrightness") }?;
        Some(DisplayServices { get, set })
    })
    .as_ref()
}

unsafe fn symbol<T>(handle: *mut c_void, name: &str) -> Option<T> {
    let name = CString::new(name).ok()?;
    let pointer = unsafe { dlsym(handle, name.as_ptr()) };
    if pointer.is_null() {
        None
    } else {
        Some(unsafe { std::mem::transmute_copy(&pointer) })
    }
}

pub fn display_brightness() -> Option<f32> {
    let api = display_services()?;
    let mut value: f32 = 0.0;
    let display = unsafe { CGMainDisplayID() };
    match unsafe { (api.get)(display, &mut value) } {
        0 => Some(value),
        _ => None,
    }
}

pub fn set_display_brightness(value: f32) {
    let Some(api) = display_services() else {
        return;
    };
    let display = unsafe { CGMainDisplayID() };
    unsafe { (api.set)(display, value.clamp(0.0, 1.0)) };
}

/// Accessibility ("control other apps") permission: needed for the media keys
/// and for the scroll event tap. Reading the trackpad and display brightness
/// work without it.
pub fn accessibility_granted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Asks macOS to show the "add Track Control to Accessibility" prompt.
pub fn request_accessibility() {
    let keys = [unsafe { kAXTrustedCheckOptionPrompt }];
    let values = [unsafe { kCFBooleanTrue }];
    let dictionary = unsafe {
        CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks as *const _ as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const _ as *const c_void,
        )
    };
    if dictionary.is_null() {
        return;
    }
    unsafe {
        AXIsProcessTrustedWithOptions(dictionary);
        CFRelease(dictionary);
    }
}

/// The source every posted key comes from. A key event built without one drags
/// the system through a setup it only does once per event, about ten milliseconds
/// each — a swipe posts sixteen of them — while an event from a shared source
/// costs nothing. This is the difference between a swipe that trails the finger
/// and one that does not.
fn event_source() -> *mut c_void {
    static SOURCE: OnceLock<usize> = OnceLock::new();
    *SOURCE.get_or_init(|| unsafe {
        let source = CGEventSourceCreate(0);
        if source.is_null() {
            return 0;
        }
        // The first event built from a source pays for that setup — tens of
        // milliseconds — so it is paid once here, at launch, on an event that is
        // thrown away, and the first swipe does not see it.
        let warm = CGEventCreateKeyboardEvent(source, 0, true);
        if !warm.is_null() {
            CFRelease(warm as *const c_void);
        }
        source as usize
    }) as *mut c_void
}

/// Pays the one-time costs of the event machinery — building an event from a
/// source, and the first post to the tap — so the first swipe after launch is as
/// quick as the ones after it. The event posted here is a null one, which the
/// system ignores. Called when the platform is built.
pub fn prepare_media_keys() {
    let source = event_source();
    if source.is_null() {
        return;
    }
    let event = unsafe { CGEventCreate(source) };
    if event.is_null() {
        return;
    }
    unsafe {
        CGEventPost(HID_EVENT_TAP, event);
        CFRelease(event as *const c_void);
    }
}

/// Posts one press and release of a system-defined key.
///
/// The permission is not checked here: a gesture presses the key up to sixteen
/// times and `AXIsProcessTrusted` asks the system each time. Callers check once
/// and use [`accessibility_granted`] for it.
pub fn post_media_key(key: i32) {
    for down in [true, false] {
        let event = unsafe { CGEventCreateKeyboardEvent(event_source(), 0, down) };
        if event.is_null() {
            continue;
        }
        let data1 = ((key as i64) << 16) | if down { 0x0A00 } else { 0x0B00 };
        let modifier_flags: u64 = if down { 0x0A00 } else { 0x0B00 };
        unsafe {
            CGEventSetType(event, NX_SYSTEM_DEFINED);
            CGEventSetIntegerValueField(event, FIELD_SUBTYPE, 8);
            CGEventSetIntegerValueField(event, FIELD_DATA1, data1);
            CGEventSetIntegerValueField(event, FIELD_DATA2, -1);
            CGEventSetFlags(event, modifier_flags);
            CGEventPost(HID_EVENT_TAP, event);
            CFRelease(event as *const c_void);
        }
    }
}

