//! Lists windows that sit above the normal ones, which is where a bezel overlay
//! lives, so it can be seen without a picture of the screen.
//!
//! `cargo run -p trackcontrol-platform-macos --example osd_windows`

use std::ffi::{c_char, c_void, CStr};

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative: u32) -> *const c_void;
    static kCGWindowOwnerName: *const c_void;
    static kCGWindowLayer: *const c_void;
    static kCGWindowBounds: *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
    fn CFDictionaryGetValue(dictionary: *const c_void, key: *const c_void) -> *const c_void;
    fn CFDictionaryGetCount(dictionary: *const c_void) -> isize;
    fn CFNumberGetValue(number: *const c_void, kind: u32, out: *mut c_void) -> bool;
    fn CFStringGetCString(string: *const c_void, buffer: *mut c_char, size: isize, encoding: u32) -> bool;
    fn CFRelease(value: *const c_void);
}

const ON_SCREEN_ONLY: u32 = 1;
const UTF8: u32 = 0x0800_0100;
const SINT32: u32 = 3;

fn text(value: *const c_void) -> String {
    if value.is_null() {
        return String::new();
    }
    let mut buffer = [0 as c_char; 256];
    if !unsafe { CFStringGetCString(value, buffer.as_mut_ptr(), 256, UTF8) } {
        return String::new();
    }
    unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy().into_owned()
}

fn integer(value: *const c_void) -> i32 {
    if value.is_null() {
        return 0;
    }
    let mut out: i32 = 0;
    let _ = unsafe { CFNumberGetValue(value, SINT32, &mut out as *mut i32 as *mut c_void) };
    out
}

fn main() {
    let list = unsafe { CGWindowListCopyWindowInfo(ON_SCREEN_ONLY, 0) };
    if list.is_null() {
        println!("no window list");
        return;
    }
    let count = unsafe { CFArrayGetCount(list) };
    for index in 0..count {
        let entry = unsafe { CFArrayGetValueAtIndex(list, index) };
        let layer = integer(unsafe { CFDictionaryGetValue(entry, kCGWindowLayer) });
        let bounds = unsafe { CFDictionaryGetValue(entry, kCGWindowBounds) };
        let fields = if bounds.is_null() {
            0
        } else {
            unsafe { CFDictionaryGetCount(bounds) }
        };
        if layer <= 0 {
            continue;
        }
        let owner = text(unsafe { CFDictionaryGetValue(entry, kCGWindowOwnerName) });
        println!("layer {layer:>3} {owner:<24} bounds fields {fields}");
    }
    unsafe { CFRelease(list) };
}
