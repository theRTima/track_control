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
    gesture_active: Arc<AtomicBool>,
    direct_volume: bool,
}

impl MacPlatform {
    pub fn new(gesture_active: Arc<AtomicBool>) -> Self {
        system::prepare_media_keys();
        let direct_volume =
            std::env::var("TRACKCONTROL_DIRECT_VOLUME").as_deref() == Ok("1");
        Self {
            bridge: None,
            suppressor: None,
            gesture_active,
            direct_volume,
        }
    }

    pub fn start_touches(&mut self, sink: Sender<Frame>) -> bool {
        self.bridge = multitouch::Bridge::start(sink);
        self.bridge.is_some()
    }

    pub fn trackpads(&self) -> Vec<multitouch::Device> {
        self.bridge
            .as_ref()
            .map(|bridge| bridge.devices())
            .unwrap_or_default()
    }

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

    fn set_display_brightness(&mut self, value: f32) {
        system::set_display_brightness(value);
    }

    fn volume_steps(&mut self, steps: i32) {
        if steps == 0 {
            return;
        }
        if self.direct_volume || !system::accessibility_granted() {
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
