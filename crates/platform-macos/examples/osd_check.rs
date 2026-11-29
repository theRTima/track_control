//! Drives each action through the platform with a real application behind it,
//! the way a swipe does, so the overlay can be watched:
//! `cargo run -p trackcontrol-platform-macos --example osd_check`

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

use trackcontrol_core::runner::Controls;
use trackcontrol_platform_macos::{audio, system, MacPlatform};

fn main() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    std::thread::spawn(|| {
        let mut platform = MacPlatform::new(Arc::new(AtomicBool::new(false)));
        std::thread::sleep(std::time::Duration::from_millis(300));

        let brightness = platform.display_brightness().unwrap_or(0.5);
        println!("display: {brightness:.3} -> one step down");
        platform.set_display_brightness(brightness - 0.0625);
        std::thread::sleep(std::time::Duration::from_millis(1500));

        println!("keyboard: one step up");
        platform.backlight_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(1500));

        let volume = audio::volume().unwrap_or(0.5);
        println!("volume: {volume:.3} -> one step down");
        platform.volume_steps(-1);
        std::thread::sleep(std::time::Duration::from_millis(1500));

        platform.set_display_brightness(brightness);
        platform.volume_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(800));
        println!("accessibility: {}", system::accessibility_granted());
        std::process::exit(0);
    });

    app.run();
}
