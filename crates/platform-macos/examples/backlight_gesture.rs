//! Drives a left-edge swipe through the real recognizer, runner and platform, so
//! the keyboard-backlight path can be watched from the outside:
//!
//! ```text
//! log stream --predicate 'subsystem == "com.apple.CoreBrightness.KeyboardBacklight"'
//! cargo run -p trackcontrol-platform-macos --example backlight_gesture
//! ```

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use trackcontrol_core::recognizer::Recognizer;
use trackcontrol_core::runner::ActionRunner;
use trackcontrol_core::settings::Settings;
use trackcontrol_core::types::{Action, Side, TouchPoint};
use trackcontrol_platform_macos::MacPlatform;

fn main() {
    let mut settings = Settings::default();
    settings.set_action(Side::Left, Action::KeyboardBrightness);

    let active = Arc::new(AtomicBool::new(false));
    let mut platform = MacPlatform::new(active.clone());
    println!("accessibility: {}", MacPlatform::accessibility_granted());

    let mut recognizer = Recognizer::default();
    recognizer.set_edge_zone(settings.edge_zone());
    let mut runner = ActionRunner::new();

    // Two fingers hugging the left edge, moving up over most of the edge.
    let mut events = Vec::with_capacity(2);
    let mut steps = 0;
    for step in 0..40 {
        let along = 0.2 + step as f32 * 0.017;
        let fingers = [TouchPoint::new(0.03, along), TouchPoint::new(0.05, along + 0.02)];
        events.clear();
        recognizer.process_into(&fingers, &mut events);
        for event in &events {
            match *event {
                trackcontrol_core::types::SwipeEvent::Began(side) => {
                    active.store(true, std::sync::atomic::Ordering::SeqCst);
                    runner.began(side, &settings, &mut platform);
                }
                trackcontrol_core::types::SwipeEvent::Changed(side, delta) => {
                    runner.changed(side, delta, &mut platform);
                    steps += 1;
                }
                trackcontrol_core::types::SwipeEvent::Ended(_)
                | trackcontrol_core::types::SwipeEvent::Cancelled => {
                    active.store(false, std::sync::atomic::Ordering::SeqCst);
                    runner.ended();
                }
            }
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    // Lift the fingers, which ends the gesture.
    events.clear();
    recognizer.process_into(&[], &mut events);
    for event in &events {
        if let trackcontrol_core::types::SwipeEvent::Ended(_) = event {
            runner.ended();
        }
    }
    println!("frames with a delta: {steps}");
    std::thread::sleep(Duration::from_millis(900));
    println!("done");
}
