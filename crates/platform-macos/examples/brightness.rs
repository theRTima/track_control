//! Drives display brightness through the platform, the way a swipe does, and
//! reads the level back around it:
//! `cargo run -p trackcontrol-platform-macos --example brightness -- 0.125`

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use trackcontrol_core::runner::Controls;
use trackcontrol_platform_macos::system::display_brightness;
use trackcontrol_platform_macos::MacPlatform;

fn main() {
    let step: f32 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0625);
    let mut platform = MacPlatform::new(Arc::new(AtomicBool::new(false)));
    println!("accessibility: {}", MacPlatform::accessibility_granted());

    let before = platform.display_brightness().unwrap_or(0.5);
    println!("before: {before:.4}");
    platform.set_display_brightness(before + step);
    std::thread::sleep(std::time::Duration::from_millis(350));
    println!("after:  {:.4}", display_brightness().unwrap_or(0.0));
}
