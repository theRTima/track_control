//! Trackpad contacts from the Raw Input API.
//!
//! A message-only window registers for the HID digitizer (`UsagePage 0x0D`,
//! `Usage 0x05`), and every `WM_INPUT` is decoded as a Windows Precision
//! Touchpad report: a contact count, then five bytes per contact holding the tip
//! switch, the contact id and the two 14-bit positions. The layout is the one the
//! Windows PTP specification describes; a touchpad that reports something else
//! can be seen with `trackcontrol --probe`, which prints the raw bytes.
//!
//! While a swipe runs a low-level mouse hook swallows `WM_MOUSEWHEEL`, so the
//! window underneath does not scroll.

use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::JoinHandle;

use trackcontrol_core::types::{Frame, TouchPoint};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
    RAWINPUTHEADER, RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEHID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HC_ACTION, HHOOK, MSG, WH_MOUSE_LL,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_MOUSEWHEEL, WNDCLASSW,
};

/// Precision touchpad usage page and usage.
const DIGITIZER_PAGE: u16 = 0x0d;
const TOUCHPAD_USAGE: u16 = 0x05;

/// Positions are 14-bit in the PTP report.
const POSITION_MAX: f32 = 16383.0;

static SINK: AtomicPtr<Sender<Frame>> = AtomicPtr::new(std::ptr::null_mut());
static ACTIVE: AtomicBool = AtomicBool::new(false);

fn log_line(message: &str) {
    eprintln!("{message}");
}

pub struct Contacts {
    hook: HHOOK,
    thread: Option<JoinHandle<()>>,
}

impl Contacts {
    pub fn start(sink: Sender<Frame>, active: Arc<AtomicBool>) -> Option<Self> {
        ACTIVE.store(false, Ordering::SeqCst);
        let boxed = Box::into_raw(Box::new(sink));
        SINK.store(boxed, Ordering::SeqCst);

        let flag = active.clone();
        let thread = std::thread::Builder::new()
            .name("TrackControl.RawInput".into())
            .spawn(move || unsafe { run_message_loop(flag) })
            .ok()?;

        Some(Self {
            hook: HHOOK::default(),
            thread: Some(thread),
        })
    }

    pub fn stop(&mut self) {
        if !self.hook.is_invalid() {
            let _ = unsafe { UnhookWindowsHookEx(self.hook) };
            self.hook = HHOOK::default();
        }
        self.thread = None;
        let sink = SINK.swap(std::ptr::null_mut(), Ordering::SeqCst);
        if !sink.is_null() {
            drop(unsafe { Box::from_raw(sink) });
        }
    }
}

impl Drop for Contacts {
    fn drop(&mut self) {
        self.stop();
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_INPUT {
        unsafe { handle_input(HRAWINPUT(lparam.0 as *mut _)) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && wparam.0 as u32 == WM_MOUSEWHEEL
        && ACTIVE.load(Ordering::SeqCst)
    {
        // Swallow the scroll while a swipe runs.
        return LRESULT(1);
    }
    unsafe { CallNextHookEx(HHOOK::default(), code, wparam, lparam) }
}

unsafe fn run_message_loop(active: Arc<AtomicBool>) {
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
        log_line("raw input: no module handle");
        return;
    };
    let instance = HINSTANCE(module.0);
    let class = w!("TrackControlRawInput");

    let window_class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        log_line("raw input: cannot register the window class");
        return;
    }

    let Ok(window) = (unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(w!("TrackControl").as_ptr()),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            instance,
            None,
        )
    }) else {
        log_line("raw input: cannot create the window");
        return;
    };

    let device = RAWINPUTDEVICE {
        usUsagePage: DIGITIZER_PAGE,
        usUsage: TOUCHPAD_USAGE,
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: window,
    };
    if unsafe { RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32) }
        .is_err()
    {
        log_line("raw input: no precision touchpad reported");
        return;
    }

    // The low-level hook needs a message queue, which the window just gave us.
    let _hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), instance, 0) };

    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        // The flag lives in the shared Arc; the hook reads the static copy.
        ACTIVE.store(active.load(Ordering::Relaxed), Ordering::Relaxed);
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe fn handle_input(input: HRAWINPUT) {
    let mut size = 0u32;
    let header = std::mem::size_of::<RAWINPUTHEADER>() as u32;
    let first = unsafe {
        GetRawInputData(input, RID_INPUT, None, &mut size, header)
    };
    if first == u32::MAX || size as usize <= std::mem::size_of::<RAWINPUT>() {
        return;
    }

    let mut buffer = vec![0u8; size as usize];
    let read = unsafe {
        GetRawInputData(
            input,
            RID_INPUT,
            Some(buffer.as_mut_ptr() as *mut _),
            &mut size,
            header,
        )
    };
    if read == u32::MAX {
        return;
    }

    let raw = buffer.as_ptr() as *const RAWINPUT;
    if unsafe { (*raw).header.dwType } != RIM_TYPEHID.0 {
        return;
    }

    let hid = unsafe { &(*raw).data.hid };
    let length = hid.dwCount as usize;
    if length == 0 {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(hid.bRawData.as_ptr(), length) };

    if let Some(frame) = decode(bytes) {
        let sink = SINK.load(Ordering::SeqCst);
        if !sink.is_null() {
            let sender = unsafe { &*sink };
            let _ = sender.send(frame);
        }
    }
}

/// Windows Precision Touchpad report: report id, contact count, then five bytes
/// per contact — tip switch and id, then the two positions, little endian.
fn decode(bytes: &[u8]) -> Option<Frame> {
    if bytes.len() < 2 {
        return None;
    }
    let count = (bytes[1] & 0x1f) as usize;
    if count == 0 || bytes.len() < 2 + count * 5 {
        return Some(Frame::default());
    }

    let mut frame = Frame::default();
    for index in 0..count {
        let base = 2 + index * 5;
        let touching = bytes[base] & 0x01 != 0;
        if !touching {
            continue;
        }
        let x = u16::from_le_bytes([bytes[base + 1], bytes[base + 2]]);
        let y = u16::from_le_bytes([bytes[base + 3], bytes[base + 4]]);
        frame.push(TouchPoint::new(
            (x as f32 / POSITION_MAX).clamp(0.0, 1.0),
            // Windows reports the origin at the top-left; the recognizer expects
            // the bottom-left, as on macOS.
            1.0 - (y as f32 / POSITION_MAX).clamp(0.0, 1.0),
        ));
    }
    Some(frame)
}
