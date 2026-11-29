//! Posts keyboard-brightness steps the way a swipe does and times it:
//! `cargo run -p trackcontrol-platform-macos --example backlight_timing -- -8`

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use trackcontrol_core::runner::Controls;
use trackcontrol_platform_macos::MacPlatform;

fn main() {
    let steps: i32 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(-8);
    let mut platform = MacPlatform::new(Arc::new(AtomicBool::new(false)));
    let began = Instant::now();
    platform.backlight_steps(steps);
    let spent = began.elapsed().as_secs_f64() * 1000.0;
    println!("{steps} step(s) posted in {spent:.2} ms");
}
