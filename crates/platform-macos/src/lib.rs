//! macOS backend: the system calls behind the core's `Controls` trait.

pub mod audio;
pub mod defaults;
pub mod multitouch;
pub mod ui;
pub mod scroll;
pub mod system;

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use trackcontrol_core::runner::Controls;
use trackcontrol_core::types::Frame;


pub struct MacPlatform {
    bridge: Option<multitouch::Bridge>,
    suppressor: Option<scroll::Suppressor>,
    /// Handed in by the caller: it says when a swipe runs, and the scroll tap
    /// reads it. The platform never exposes the flag, only uses it.
    gesture_active: Arc<AtomicBool>,
}

impl MacPlatform {
    pub fn new(gesture_active: Arc<AtomicBool>) -> Self {
        // The first posted key costs the system a setup it only does once; paying
        // it now keeps it off the first swipe.
        system::prepare_media_keys();
        Self {
            bridge: None,
            suppressor: None,
            gesture_active,
        }
    }

    /// Starts every trackpad the system has — the built-in one and any Magic
    /// Trackpad — and sends every frame to `sink`.
    pub fn start_touches(&mut self, sink: Sender<Frame>) -> bool {
        self.bridge = multitouch::Bridge::start(sink);
        self.bridge.is_some()
    }

    /// The trackpads being listened to, for `--probe`.
    pub fn trackpads(&self) -> Vec<multitouch::Device> {
        self.bridge
            .as_ref()
            .map(|bridge| bridge.devices())
            .unwrap_or_default()
    }

    /// Starts the scroll tap if Accessibility access is available; otherwise the
    /// app still runs, scrolling just goes through during a swipe.
    pub fn start_scroll_suppression(&mut self) -> bool {
        if self.suppressor.is_none() {
            self.suppressor = scroll::Suppressor::start(self.gesture_active.clone());
        }
        self.suppressor.is_some()
    }

    pub fn accessibility_granted() -> bool {
        system::accessibility_granted()
    }

    pub fn stop(&mut self) {
        if let Some(mut bridge) = self.bridge.take() {
            bridge.stop();
        }
        if let Some(mut suppressor) = self.suppressor.take() {
            suppressor.stop();
        }
    }
}



impl Controls for MacPlatform {
    fn display_brightness(&mut self) -> Option<f32> {
        system::display_brightness()
    }

    /// The system's brightness keys ignore posted events, so the level is written
    /// straight through DisplayServices, the framework the brightness slider uses.
    fn set_display_brightness(&mut self, value: f32) {
        system::set_display_brightness(value);
    }

    fn volume_steps(&mut self, steps: i32) {
        if steps == 0 {
            return;
        }
        // Without Accessibility the media keys are dropped, so fall back to
        // writing the level directly (no HUD, same level change). The check is
        // once per gesture: `post_media_key` no longer asks per press.
        let direct = std::env::var("TRACKCONTROL_DIRECT_VOLUME").as_deref() == Ok("1")
            || !system::accessibility_granted();
        if direct {
            audio::adjust_volume(steps);
            return;
        }
        let key = if steps > 0 {
            system::SOUND_UP
        } else {
            system::SOUND_DOWN
        };
        for _ in 0..steps.abs() {
            system::post_media_key(key);
        }
    }

    fn backlight_steps(&mut self, steps: i32) {
        if steps == 0 {
            return;
        }
        // The keys are the system's own path — the light moves and the overlay
        // comes up — so they are posted here and now, the way the volume keys
        // are, with no queue in between and nothing left running afterwards.
        let key = if steps > 0 {
            system::ILLUMINATION_UP
        } else {
            system::ILLUMINATION_DOWN
        };
        for _ in 0..steps.abs() {
            system::post_media_key(key);
        }
    }
}
