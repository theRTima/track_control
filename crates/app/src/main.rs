//! Track Control on Windows: swipes on the trackpad edges change system settings.
//!
//! There is no menu bar, so the app is a daemon. `--probe` prints what the
//! platform layer can see, `--settings` prints the settings file, and without an
//! argument it runs the gesture loop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use trackcontrol_core::recognizer::Recognizer;
use trackcontrol_core::runner::ActionRunner;
use trackcontrol_core::settings::Settings;
use trackcontrol_core::types::SwipeEvent;
use trackcontrol_platform_windows::{settings_path, WindowsPlatform};

const WATCHDOG: Duration = Duration::from_millis(500);

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => probe(),
        Some("--settings") => print_settings(),
        Some("--help" | "-h") => usage(),
        Some(other) => {
            eprintln!("unknown argument: {other}");
            usage();
            std::process::exit(2);
        }
        None => run_daemon(),
    }
}

fn usage() {
    println!("trackcontrol [--probe | --settings | --help]");
    println!();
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
    let mut platform = WindowsPlatform::new();
    if !platform.start_touches(tx, active) {
        println!("touchpad: not available");
        return;
    }
    {
        use trackcontrol_core::runner::Controls;
        println!("display brightness: {:?}", platform.display_brightness());
    }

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

fn run_daemon() {
    let path = settings_path();
    let mut settings = Settings::load(&path);
    if let Err(error) = settings.save(&path) {
        eprintln!("settings: cannot write {}: {error}", path.display());
    }
    let mut modified = std::fs::metadata(&path).and_then(|meta| meta.modified()).ok();

    let active = Arc::new(AtomicBool::new(false));
    let mut platform = WindowsPlatform::new();
    let (tx, rx) = channel();
    if !platform.start_touches(tx, active.clone()) {
        eprintln!("trackpad: not available");
        return;
    }

    let mut recognizer = Recognizer::default();
    recognizer.set_edge_zone(settings.edge_zone());
    let mut runner = ActionRunner::new();
    let mut last_frame = Instant::now();
    // One buffer for the whole run, so a moving finger never allocates.
    let mut events = Vec::with_capacity(2);

    eprintln!("track control: running from {}", path.display());

    loop {
        match rx.recv_timeout(WATCHDOG) {
            Ok(frame) => {
                last_frame = Instant::now();
                events.clear();
                recognizer.process_into(frame.points(), &mut events);
                for event in &events {
                    match *event {
                        SwipeEvent::Began(side) => {
                            active.store(true, Ordering::SeqCst);
                            runner.began(side, &settings, &mut platform);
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
                // Pick up a settings file edited by hand.
                let now = std::fs::metadata(&path).and_then(|meta| meta.modified()).ok();
                if now.is_some() && now != modified {
                    modified = now;
                    settings = Settings::load(&path);
                    recognizer.set_edge_zone(settings.edge_zone());
                    eprintln!("settings: reloaded");
                }
                // If the frames stop mid-gesture, end it instead of leaving the
                // scroll hook swallowing wheel messages.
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
