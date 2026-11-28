//! Windows backend: Raw Input contacts, WMI display brightness, media keys.
//!
//! There is no menu bar to put an icon in, so the app runs as a daemon started
//! from the Startup folder or a shortcut; the settings are a text file in
//! `%APPDATA%\TrackControl\settings.conf`.

pub mod contacts;
pub mod tray;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use trackcontrol_core::runner::Controls;
use trackcontrol_core::types::Frame;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_VOLUME_DOWN, VK_VOLUME_UP,
};

use contacts::Contacts;

pub fn settings_path() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("TrackControl").join("settings.conf")
}

pub struct WindowsPlatform {
    contacts: Option<Contacts>,
}

impl WindowsPlatform {
    pub fn new() -> Self {
        Self { contacts: None }
    }

    /// Starts the touchpad reader; every contact frame goes to `sink`, and the
    /// scroll hook swallows wheel messages while `active` is set.
    pub fn start_touches(&mut self, sink: Sender<Frame>, active: Arc<AtomicBool>) -> bool {
        self.contacts = Contacts::start(sink, active);
        self.contacts.is_some()
    }

    /// Nothing to grant: Raw Input, the volume keys and WMI need no permission.
    pub fn accessibility_granted() -> bool {
        true
    }

    pub fn stop(&mut self) {
        if let Some(mut contacts) = self.contacts.take() {
            contacts.stop();
        }
    }
}

impl Default for WindowsPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl Controls for WindowsPlatform {
    fn display_brightness(&mut self) -> Option<f32> {
        let text = powershell(
            "(Get-CimInstance -Namespace root/wmi -ClassName WmiMonitorBrightness).CurrentBrightness",
        )?;
        let percent: f32 = text.lines().next()?.trim().parse().ok()?;
        Some((percent / 100.0).clamp(0.0, 1.0))
    }

    fn set_display_brightness(&mut self, value: f32) {
        // WMI takes whole per cent, 0..=100.
        let percent = (value.clamp(0.0, 1.0) * 100.0).round() as i32;
        let _ = powershell(&format!(
            "(Get-CimInstance -Namespace root/wmi -ClassName WmiMonitorBrightnessMethods).WmiSetBrightness(1, {percent})"
        ));
    }

    fn volume_steps(&mut self, steps: i32) {
        let key = if steps >= 0 {
            VK_VOLUME_UP
        } else {
            VK_VOLUME_DOWN
        };
        for _ in 0..steps.unsigned_abs() {
            press(key);
        }
    }

    fn backlight_steps(&mut self, _steps: i32) {
        // Windows has no API for the keyboard backlight; laptops that have one
        // drive it from their own vendor software.
    }
}

/// One tap of a media key through `SendInput`, which is what makes the system
/// draw its own volume HUD.
fn press(key: VIRTUAL_KEY) {
    let strokes = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    let _ = unsafe {
        SendInput(&strokes, std::mem::size_of::<INPUT>() as i32)
    };
}

fn powershell(command: &str) -> Option<String> {
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", command])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}
