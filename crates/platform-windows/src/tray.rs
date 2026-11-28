//! The interface on Windows: a notification-area icon whose menu holds the
//! settings.
//!
//! The menu is built every time it opens, straight from [`UiSnapshot`], so it
//! always shows what the gesture loop is using; a click turns into a
//! [`UiCommand`] and goes through `SettingsHandle::apply`.
//!
//! A hidden window owns the icon: the shell sends it `WM_APP + 1` for clicks and
//! a notice when the user asks for the menu, and the same window runs the message
//! pump that `TrackPopupMenu` needs.

use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use trackcontrol_core::settings::SettingsHandle;
use trackcontrol_core::types::{Action, Side};
use trackcontrol_core::ui::{side_index, UiCommand, UiSnapshot};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
    NOTIFYICONDATAW, NOTIFYICON_VERSION_4, NIN_SELECT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, LoadIconW, PostMessageW, PostQuitMessage,
    RegisterClassW, SetForegroundWindow, TrackPopupMenu, TranslateMessage, HMENU, IDI_APPLICATION,
    MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP,
    WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
};

/// The message the icon sends back through the window.
const TRAY_CALLBACK: u32 = WM_APP + 1;

/// Menu identifiers: one block per edge, then the zone entries, then quit.
const QUIT: usize = 1;
const ACTION_BASE: usize = 100;
const ACTION_STRIDE: usize = 10;
const ZONE_BASE: usize = 500;

/// The one tray this process has; the window callbacks read it from here.
static STATE: AtomicPtr<MenuState> = AtomicPtr::new(std::ptr::null_mut());

/// What the window callbacks need.
struct MenuState {
    settings: Arc<SettingsHandle>,
}

pub struct Tray {
    window: HWND,
    thread: Option<JoinHandle<()>>,
}

impl Tray {
    /// Adds the icon and starts the message pump on its own thread.
    pub fn start(settings: Arc<SettingsHandle>) -> Option<Self> {
        let (ready_tx, ready_rx) = channel::<usize>();
        let thread = std::thread::Builder::new()
            .name("TrackControl.Tray".into())
            .spawn(move || unsafe { run(settings, ready_tx) })
            .ok()?;

        let window = ready_rx.recv().ok()? as usize;
        if window == 0 {
            return None;
        }
        Some(Self {
            window: HWND(window as *mut _),
            thread: Some(thread),
        })
    }

    pub fn stop(&mut self) {
        if !self.window.is_invalid() {
            unsafe {
                let _ = PostMessageW(self.window, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            self.window = HWND::default();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.stop();
    }
}

unsafe fn run(settings: Arc<SettingsHandle>, ready: Sender<usize>) {
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
        let _ = ready.send(0);
        return;
    };
    let class = windows::core::w!("TrackControlTray");
    let window_class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: HINSTANCE::from(module),
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        eprintln!("tray: cannot register the window class");
        let _ = ready.send(0);
        return;
    }

    let state = Box::into_raw(Box::new(MenuState { settings }));
    STATE.store(state, Ordering::Release);
    let window = match unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class.as_ptr()),
            PCWSTR(windows::core::w!("Track Control").as_ptr()),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            HINSTANCE::from(module),
            Some(state as *const _),
        )
    } {
        Ok(window) => window,
        Err(error) => {
            eprintln!("tray: cannot create the window ({error})");
            let _ = ready.send(0);
            return;
        }
    };

    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default();
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY_CALLBACK,
        hIcon: icon,
        ..Default::default()
    };
    let tip: Vec<u16> = "Track Control"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    data.szTip[..tip.len()].copy_from_slice(&tip);

    if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
        eprintln!("tray: the shell refused the icon");
        let _ = ready.send(0);
        return;
    }
    let version = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_MESSAGE,
        uCallbackMessage: TRAY_CALLBACK,
        Anonymous: windows::Win32::UI::Shell::NOTIFYICONDATAW_0 {
            uVersion: NOTIFYICON_VERSION_4,
        },
        ..Default::default()
    };
    let _ = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &version) };

    let _ = ready.send(window.0 as usize);

    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        let _ = DestroyWindow(window);
        STATE.store(std::ptr::null_mut(), Ordering::Release);
        drop(Box::from_raw(state));
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        TRAY_CALLBACK => {
            // v4 reports the mouse message in the low word of lParam.
            let mouse = (lparam.0 & 0xffff) as u32;
            if mouse == WM_RBUTTONUP || mouse == WM_LBUTTONUP || mouse == NIN_SELECT {
                unsafe { show_menu(window) };
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xffff;
            unsafe { handle_command(window, id) };
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = unsafe { DestroyWindow(window) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

fn state() -> Option<&'static MenuState> {
    let pointer = STATE.load(Ordering::Acquire);
    (!pointer.is_null()).then(|| unsafe { &*pointer })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn show_menu(window: HWND) {
    let Some(state) = state() else {
        return;
    };
    let view = state.settings.view(true, true);

    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    for side in Side::ALL {
        let Ok(submenu) = (unsafe { CreatePopupMenu() }) else {
            continue;
        };
        let current = view.action(side);
        for (index, action) in Action::ALL.iter().enumerate() {
            let flags = MF_STRING
                | if current == *action {
                    MF_CHECKED
                } else {
                    windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(0)
                };
            let label = wide(action.title());
            let id = ACTION_BASE + side_index(side) * ACTION_STRIDE + index;
            unsafe {
                let _ = AppendMenuW(submenu, flags, id, PCWSTR(label.as_ptr()));
            }
        }
        let label = wide(&format!("{} edge", side.title()));
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_POPUP,
                submenu_to_id(submenu),
                PCWSTR(label.as_ptr()),
            );
        }
    }

    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }

    let Ok(zone_menu) = (unsafe { CreatePopupMenu() }) else {
        unsafe {
            let _ = DestroyMenu(menu);
        };
        return;
    };
    let (min, max) = UiSnapshot::edge_zone_range();
    let mut zone = min;
    let mut index = 0;
    while zone <= max + 0.001 {
        let flags = MF_STRING
            | if (view.edge_zone - zone).abs() < 0.005 {
                MF_CHECKED
            } else {
                windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(0)
            };
        let label = wide(&format!("{:.0} %", zone * 100.0));
        unsafe {
            let _ = AppendMenuW(zone_menu, flags, ZONE_BASE + index, PCWSTR(label.as_ptr()));
        }
        zone += 0.02;
        index += 1;
    }
    let zone_label = wide(&format!("Edge zone: {:.0} %", view.edge_zone * 100.0));
    unsafe {
        let _ = AppendMenuW(
            menu,
            MF_POPUP,
            submenu_to_id(zone_menu),
            PCWSTR(zone_label.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }

    let quit = wide("Quit");
    unsafe {
        let _ = AppendMenuW(menu, MF_STRING, QUIT, PCWSTR(quit.as_ptr()));
    }

    let mut point = Default::default();
    unsafe {
        let _ = GetCursorPos(&mut point);
        // Without the foreground window the menu would not close when the user
        // clicks elsewhere, which is the documented quirk of tray menus.
        let _ = SetForegroundWindow(window);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            window,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(menu);
        if id != 0 {
            let _ = PostMessageW(window, WM_COMMAND, WPARAM(id), LPARAM(0));
        }
    }
}

/// Submenus are passed by handle in the low bits of the identifier argument.
fn submenu_to_id(menu: HMENU) -> usize {
    menu.0 as usize
}

unsafe fn handle_command(_window: HWND, id: usize) {
    let Some(state) = state() else {
        return;
    };
    let command = if id == QUIT {
        std::process::exit(0);
    } else if id >= ZONE_BASE {
        let index = id - ZONE_BASE;
        let (min, _) = UiSnapshot::edge_zone_range();
        Some(UiCommand::SetEdgeZone(min + index as f32 * 0.02))
    } else if id >= ACTION_BASE {
        let rest = id - ACTION_BASE;
        let side = Side::ALL.get(rest / ACTION_STRIDE).copied();
        let action = Action::ALL.get(rest % ACTION_STRIDE).copied();
        match (side, action) {
            (Some(side), Some(action)) => Some(UiCommand::SetAction(side, action)),
            _ => None,
        }
    } else {
        None
    };

    if let Some(command) = command {
        // The daemon sees the version bump through `changed_since`, applies the
        // new zone to the recognizer and writes the file.
        state.settings.apply(command);
    }
}
