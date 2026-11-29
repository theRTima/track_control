//! Drives the swipe path the app uses and reads the level back around it.
//!
//! `cargo run -p trackcontrol-platform-macos --example kb_steps -- 4`

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use trackcontrol_core::runner::Controls;
use trackcontrol_platform_macos::backlight::KeyboardBacklight;
use trackcontrol_platform_macos::MacPlatform;

fn main() {
    let steps: i32 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(4);
    let probe = KeyboardBacklight::new().expect("the client this test is about");
    let mut platform = MacPlatform::new(Arc::new(AtomicBool::new(false)));

    let before = probe.brightness().expect("a readable level");
    platform.backlight_steps(steps);
    std::thread::sleep(std::time::Duration::from_millis(250));
    let after = probe.brightness().expect("a readable level");

    println!("{before:.4} -> {after:.4} for {steps} step(s)");
    println!(
        "expected {:.4}",
        (before + steps as f32 / 16.0).clamp(0.0, 1.0)
    );
    probe.set_brightness(before);
}
