//! Linux backend: evdev contacts, sysfs backlights, PipeWire/PulseAudio volume.
//!
//! There is no menu bar to put an icon in, so the app runs as a daemon; the
//! settings are a text file in `~/.config/trackcontrol/settings.conf`, written by
//! hand or by `trackcontrol --settings`.

pub mod evdev;
pub mod tray;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use trackcontrol_core::runner::Controls;
use trackcontrol_core::types::Frame;

use evdev::Touchpad;

/// Volume moved by one swipe step, in per cent of the sink.
const VOLUME_STEP_PERCENT: i32 = 5;

/// Where the daemon keeps its settings when nothing else is asked for.
pub fn settings_path() -> PathBuf {
    let base = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            Path::new(&home).join(".config")
        });
    base.join("trackcontrol").join("settings.conf")
}

pub struct LinuxPlatform {
    touchpad: Option<Touchpad>,
}

impl LinuxPlatform {
    pub fn new() -> Self {
        Self { touchpad: None }
    }

    /// Starts the touchpad; every contact frame goes to `sink`, and the device is
    /// grabbed while `active` is set.
    pub fn start_touches(&mut self, sink: Sender<Frame>, active: Arc<AtomicBool>) -> bool {
        self.touchpad = Touchpad::start(sink, active);
        self.touchpad.is_some()
    }

    /// Nothing to grant: reading the touchpad and writing the backlight need no
    /// permission beyond the device file, which the user owns through `input`.
    pub fn accessibility_granted() -> bool {
        true
    }

    pub fn stop(&mut self) {
        if let Some(mut touchpad) = self.touchpad.take() {
            touchpad.stop();
        }
    }
}

impl Default for LinuxPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl Controls for LinuxPlatform {
    fn display_brightness(&mut self) -> Option<f32> {
        let entry = backlight_dir()?;
        let current: f32 = fs::read_to_string(entry.join("brightness"))
            .ok()?
            .trim()
            .parse()
            .ok()?;
        let maximum: f32 = fs::read_to_string(entry.join("max_brightness"))
            .ok()?
            .trim()
            .parse()
            .ok()?;
        (maximum > 0.0).then_some((current / maximum).clamp(0.0, 1.0))
    }

    fn set_display_brightness(&mut self, value: f32) {
        let Some(entry) = backlight_dir() else {
            return;
        };
        let Ok(maximum) = fs::read_to_string(entry.join("max_brightness"))
            .map(|text| text.trim().parse::<f32>())
        else {
            return;
        };
        let Ok(maximum) = maximum else { return };
        let target = (value.clamp(0.0, 1.0) * maximum).round() as i64;
        let _ = fs::write(entry.join("brightness"), format!("{target}\n"));
    }

    fn volume_steps(&mut self, steps: i32) {
        let percent = steps * VOLUME_STEP_PERCENT;
        let signed = if percent >= 0 {
            format!("+{percent}%")
        } else {
            format!("{percent}%")
        };

        // PipeWire first: it is what current desktops run, and wpctl keeps the
        // HUD of the shell in step.
        if run("wpctl", &["set-volume", "-l", "1.5", "@DEFAULT_AUDIO_SINK@", &signed]) {
            return;
        }
        if run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &signed]) {
            return;
        }
        let amixer_delta = if percent >= 0 {
            format!("{percent}%+")
        } else {
            format!("{}%", -percent)
        };
        let _ = run("amixer", &["-q", "sset", "Master", &amixer_delta]);
    }

    fn backlight_steps(&mut self, steps: i32) {
        let Some(entry) = keyboard_backlight() else {
            return;
        };
        let Ok(current) = fs::read_to_string(entry.join("brightness"))
            .map(|text| text.trim().parse::<i64>())
        else {
            return;
        };
        let Ok(current) = current else { return };
        let maximum = fs::read_to_string(entry.join("max_brightness"))
            .ok()
            .and_then(|text| text.trim().parse::<i64>().ok())
            .unwrap_or(0);
        // The LED class has no notion of a visible step, so use sixteen of them,
        // the same count the system volume keys use on macOS.
        let step = (maximum / 16).max(1);
        let target = (current + step * steps as i64).clamp(0, maximum);
        let _ = fs::write(entry.join("brightness"), format!("{target}\n"));
    }
}

fn run(program: &str, arguments: &[&str]) -> bool {
    Command::new(program)
        .args(arguments)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn first_entry(directory: &Path) -> Option<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(directory)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    entries.into_iter().next()
}

fn backlight_dir() -> Option<PathBuf> {
    first_entry(Path::new("/sys/class/backlight"))
}

fn keyboard_backlight() -> Option<PathBuf> {
    let leds = fs::read_dir("/sys/class/leds").ok()?;
    let mut names: Vec<PathBuf> = leds
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.contains("kbd_backlight") || name.contains("keyboard"))
                .unwrap_or(false)
        })
        .collect();
    names.sort();
    names.into_iter().next()
}
