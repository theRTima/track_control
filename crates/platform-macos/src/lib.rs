//! macOS backend: the system calls behind the core's `Controls` trait.

pub mod audio;
pub mod backlight;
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

/// The keyboard's own sixteen steps, the count the system keys use.
const BACKLIGHT_STEPS: f32 = 16.0;

pub struct MacPlatform {
    bridge: Option<multitouch::Bridge>,
    suppressor: Option<scroll::Suppressor>,
    /// The private CoreBrightness client, when this Mac has one.
    backlight: Option<backlight::KeyboardBacklight>,
    /// Handed in by the caller: it says when a swipe runs, and the scroll tap
    /// reads it. The platform never exposes the flag, only uses it.
    gesture_active: Arc<AtomicBool>,
}

impl MacPlatform {
    pub fn new(gesture_active: Arc<AtomicBool>) -> Self {
        Self {
            bridge: None,
            suppressor: None,
            backlight: backlight::KeyboardBacklight::new(),
            gesture_active,
        }
    }

    /// Starts the built-in trackpad; every frame is sent to `sink`.
    pub fn start_touches(&mut self, sink: Sender<Frame>) -> bool {
        self.bridge = multitouch::Bridge::start(sink);
        self.bridge.is_some()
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
        // The system's own client sets the level in one call, which is what makes
        // the light follow the finger instead of a queue of key presses.
        if let Some(backlight) = &self.backlight {
            if let Some(current) = backlight.brightness() {
                let target = current + steps as f32 / BACKLIGHT_STEPS;
                backlight.set_brightness(target);
                return;
            }
        }

        // Fallback for a Mac where that client is missing: paced key presses,
        // which take up to half a second, so they run off the gesture loop. One
        // worker takes the batches in order.
        static QUEUE: std::sync::OnceLock<std::sync::mpsc::Sender<i32>> =
            std::sync::OnceLock::new();
        let queue = QUEUE.get_or_init(|| {
            let (sender, receiver) = std::sync::mpsc::channel::<i32>();
            std::thread::Builder::new()
                .name("TrackControl.Backlight".into())
                .spawn(move || {
                    let debug = std::env::var("TRACKCONTROL_DEBUG").as_deref() == Ok("1");
                    while let Ok(steps) = receiver.recv() {
                        let key = if steps > 0 {
                            system::ILLUMINATION_UP
                        } else {
                            system::ILLUMINATION_DOWN
                        };
                        if !system::accessibility_granted() {
                            if debug {
                                eprintln!("keyboard brightness: {steps} step(s) dropped, no permission");
                            }
                            continue;
                        }
                        if debug {
                            eprintln!("keyboard brightness: {steps} step(s), key {key}");
                        }
                        for _ in 0..steps.abs() {
                            system::post_media_key(key);
                            std::thread::sleep(std::time::Duration::from_millis(30));
                        }
                    }
                })
                .ok();
            sender
        });
        let _ = queue.send(steps);
    }
}
