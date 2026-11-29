//! Track Control on Linux: swipes on the trackpad edges change system settings.
//!
//! The interface is a tray item — every setting lives in its menu. `--probe`
//! prints what the platform layer can see, `--settings` prints the settings file,
//! `--no-tray` runs the daemon without an interface, and without an argument it
//! runs both.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use trackcontrol_core::recognizer::Recognizer;
use trackcontrol_core::runner::{ActionRunner, Controls};
use trackcontrol_core::settings::{Settings, SettingsHandle};
use trackcontrol_core::types::SwipeEvent;
use trackcontrol_platform_linux::{settings_path, tray::Tray, LinuxPlatform};

const WATCHDOG: Duration = Duration::from_millis(500);

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => probe(),
        Some("--settings") => print_settings(),
        Some("--no-tray") => run_daemon(false),
        Some("--help" | "-h") => usage(),
        Some(other) => {
            eprintln!("unknown argument: {other}");
            usage();
            std::process::exit(2);
        }
        None => run_daemon(true),
    }
}

fn usage() {
    println!("trackcontrol [--no-tray | --probe | --settings | --help]");
    println!();
    println!("  (no flag)   tray item with the settings in its menu");
    println!("  --no-tray   the gesture loop only");
    println!("  --probe     print what the platform layer sees, then exit");
    println!("  --settings  print the settings file and its path");
    println!("  --help      this text");
}

fn print_settings() {
    let path = settings_path();
    println!("settings: {}", path.display());
    match std::fs::read_to_string(&path) {
        Ok(text) => print!("{text}"),
        Err(_) => println!("(no file yet, defaults apply)\n{}", Settings::default()),
    }
}

fn probe() {
    let (tx, rx) = channel();
    let active = Arc::new(AtomicBool::new(false));
    let mut platform = LinuxPlatform::new();
    if !platform.start_touches(tx, active) {
        println!("touchpad: not available");
        return;
    }
<<<<<<< HEAD
    println!("display brightness: {:?}", platform.display_brightness());
=======
    let trackpads = platform.trackpads();
    let external = trackpads.iter().filter(|device| !device.built_in).count();
    println!(
        "trackpads: {} (built-in {}, external {external})",
        trackpads.len(),
        trackpads.len() - external
    );
    for device in &trackpads {
        println!(
            "  device {} ({})",
            device.id,
            if device.built_in { "built-in" } else { "external" }
        );
    }
    println!("scroll suppression: {}", platform.start_scroll_suppression());
>>>>>>> main

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut frames = 0usize;
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(frame) => {
                frames += 1;
                if frames <= 10 {
                    println!(
                        "frame {frames}: {} contact(s) {:?}",
                        frame.points().len(),
                        frame.points()
                    );
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    println!("frames in 5 s: {frames}");
    platform.stop();
}

fn modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

fn run_daemon(with_tray: bool) {
    let path = settings_path();
    let handle = Arc::new(SettingsHandle::new(Settings::load(&path)));
    let mut current = handle.snapshot();
    if let Err(error) = current.save(&path) {
        eprintln!("settings: cannot write {}: {error}", path.display());
    }
    let mut file_stamp = modified(&path);
    let mut seen = 0;

    // The tray only holds the settings handle, so it can outlive this frame and
    // its mutations arrive through `changed_since` like the file's do.
    let _tray = with_tray.then(|| Tray::start(handle.clone()));

    let active = Arc::new(AtomicBool::new(false));
    let mut platform = LinuxPlatform::new();
    let (tx, rx) = channel();
    if !platform.start_touches(tx, active.clone()) {
        eprintln!("trackpad: not available");
        return;
    }

    let mut recognizer = Recognizer::default();
    recognizer.set_edge_zone(current.edge_zone());
    let mut runner = ActionRunner::new();
    let mut last_frame = Instant::now();
    // One buffer for the whole run, so a moving finger never allocates.
    let mut events = Vec::with_capacity(2);

    eprintln!(
        "track control: running from {}",
        path.display()
    );

    loop {
        match rx.recv_timeout(WATCHDOG) {
            Ok(frame) => {
                last_frame = Instant::now();
                // The menu and the file both land here: same version bump.
                if let Some(settings) = handle.changed_since(&mut seen) {
                    recognizer.set_edge_zone(settings.edge_zone());
                    current = settings;
                    let _ = current.save(&path);
                }
                events.clear();
                recognizer.process_into(frame.points(), &mut events);
                for event in &events {
                    match *event {
                        SwipeEvent::Began(side) => {
                            active.store(true, Ordering::SeqCst);
                            runner.began(side, &current, &mut platform);
                        }
                        SwipeEvent::Changed(side, delta) => {
                            runner.changed(side, delta, &mut platform);
                        }
                        SwipeEvent::Ended(_) | SwipeEvent::Cancelled => {
                            active.store(false, Ordering::SeqCst);
                            runner.ended();
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                // A file edited by hand comes in the same way the menu does.
                let stamp = modified(&path);
                if stamp.is_some() && stamp != file_stamp {
                    file_stamp = stamp;
                    handle.update(|settings| *settings = Settings::load(&path));
                    eprintln!("settings: reloaded from the file");
                }
                // If the frames stop mid-gesture, end it instead of leaving the
                // device grabbed forever.
                if recognizer.is_active() && last_frame.elapsed() > WATCHDOG {
                    recognizer.reset();
                    active.store(false, Ordering::SeqCst);
                    runner.ended();
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    platform.stop();
}
