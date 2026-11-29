//! Reads and moves the keyboard backlight through the client the system uses.
//!
//! `cargo run -p trackcontrol-platform-macos --example kb_client`

use trackcontrol_platform_macos::backlight::KeyboardBacklight;

fn main() {
    let Some(backlight) = KeyboardBacklight::new() else {
        println!("KeyboardBrightnessClient: not available");
        return;
    };
    let start = backlight.brightness();
    println!("current: {start:?}, dimmed: {}", backlight.is_dimmed());

    let target = start.map(|value| if value > 0.5 { 0.25 } else { 0.75 });
    if let Some(target) = target {
        backlight.set_brightness(target);
        std::thread::sleep(std::time::Duration::from_millis(300));
        println!("set {target}, now: {:?}", backlight.brightness());
        // Put it back the way it was.
        if let Some(start) = start {
            backlight.set_brightness(start);
            std::thread::sleep(std::time::Duration::from_millis(200));
            println!("restored: {:?}", backlight.brightness());
        }
    }
}
