//! Round-trips the `com.rtima.trackcontrol` defaults:
//! `cargo run -p trackcontrol-platform-macos --example defaults`

use trackcontrol_core::{Action, Side};
use trackcontrol_platform_macos::defaults;

fn main() {
    let mut settings = defaults::load().unwrap_or_default();
    println!("read: zone {:.3}, left {:?}", settings.edge_zone(), settings.action(Side::Left));
    let previous = settings.edge_zone();
    settings.set_edge_zone(previous + 0.01);
    settings.set_action(Side::Bottom, Action::DisplayBrightness);
    defaults::save(&settings);
    let readback = defaults::load().unwrap_or_default();
    println!("after save: zone {:.3}, bottom {:?}", readback.edge_zone(), readback.action(Side::Bottom));
    // Restore what was there before.
    settings.set_edge_zone(previous);
    settings.set_action(Side::Bottom, Action::Volume);
    defaults::save(&settings);
    println!("restored: zone {:.3}", defaults::load().unwrap_or_default().edge_zone());
}
