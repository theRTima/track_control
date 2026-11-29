//! Looks for the private CoreBrightness API that owns the keyboard backlight.
//!
//! `cargo run -p trackcontrol-platform-macos --example kb_probe`

use std::ffi::{c_char, c_void, CStr};

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> *mut c_void;
    fn class_getName(class: *mut c_void) -> *const c_char;
    fn class_copyMethodList(class: *mut c_void, out_count: *mut u32) -> *mut *mut c_void;
    fn method_getName(method: *mut c_void) -> *mut c_void;
    fn sel_getName(selector: *mut c_void) -> *const c_char;
}

#[link(name = "System")]
extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
}

fn main() {
    let path = std::ffi::CString::new(
        "/System/Library/PrivateFrameworks/CoreBrightness.framework/CoreBrightness",
    )
    .unwrap();
    let handle = unsafe { dlopen(path.as_ptr(), 2) };
    println!("CoreBrightness loaded: {}", !handle.is_null());
    if handle.is_null() {
        return;
    }

    for name in [
        "KeyboardBrightnessClient",
        "CBKeyboardBacklight",
        "CBAdaptiveKeyboardBrightnessClient",
    ] {
        let c_name = std::ffi::CString::new(name).unwrap();
        let class = unsafe { objc_getClass(c_name.as_ptr()) };
        if class.is_null() {
            println!("{name}: not found");
            continue;
        }
        let real = unsafe { CStr::from_ptr(class_getName(class)) }
            .to_string_lossy()
            .into_owned();
        let mut count = 0u32;
        let methods = unsafe { class_copyMethodList(class, &mut count) };
        println!("{real}: {count} methods");
        for index in 0..count.min(40) {
            let method = unsafe { *methods.add(index as usize) };
            let name = unsafe { CStr::from_ptr(sel_getName(method_getName(method))) }
                .to_string_lossy()
                .into_owned();
            println!("  {name}");
        }
    }
}
