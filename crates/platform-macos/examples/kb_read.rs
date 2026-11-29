//! Prints the keyboard backlight level without touching it.
//!
//! `cargo run -p trackcontrol-platform-macos --example kb_read`

use trackcontrol_platform_macos::backlight::KeyboardBacklight;

fn main() {
    match KeyboardBacklight::new().and_then(|client| client.brightness()) {
        Some(level) => println!("{level:.4}"),
        None => println!("unavailable"),
    }
}
