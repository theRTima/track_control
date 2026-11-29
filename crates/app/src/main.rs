//! Track Control: gestures on the trackpad edges, in Rust.
//!
//! By default the daemon runs together with the menu bar item and the settings
//! window. `--headless` runs only the daemon, `--probe` prints what the platform
//! layer can see, `--settings` shows the settings file.

use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use trackcontrol_core::recognizer::Recognizer;
use trackcontrol_core::runner::{ActionRunner, Controls};
use trackcontrol_core::settings::{Settings, SettingsHandle};
use trackcontrol_core::types::SwipeEvent;
use trackcontrol_platform_macos::{defaults, ui, MacPlatform};

const WATCHDOG: Duration = Duration::from_millis(500);

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => probe(),
        Some("--settings") => print_settings(),
        Some("--ui-check") => {
            let (settings, icon_visible) = load_settings();
            ui::check(settings, icon_visible);
        }
        Some("--headless") => {
            let (settings, _) = load_settings();
            gestures(Arc::new(SettingsHandle::new(settings)));
        }
        Some("--test-backlight") => {
            // Posts the illumination keys the way the app does when it runs
            // normally, so the result can be compared with a swipe.
            let steps: i32 = std::env::args()
                .nth(2)
                .and_then(|count| count.parse().ok())
                .unwrap_or(3);
            let mut platform = MacPlatform::new(Arc::new(AtomicBool::new(false)));
            use trackcontrol_core::runner::Controls;
            println!(
                "accessibility {}, posting {steps} step(s)",
                MacPlatform::accessibility_granted()
            );
            platform.backlight_steps(steps);
            std::thread::sleep(std::time::Duration::from_millis(1200));
            println!("posted");
        }
        Some("--help" | "-h") => usage(),
        None => run_app(),
        Some(other) => {
            eprintln!("unknown argument: {other}");
            usage();
            std::process::exit(2);
        }
    }
}

fn usage() {
    println!(
        "trackcontrol [--probe | --settings | --headless]\n\
         \n\
         \x20 (no flag)   run with the menu bar item and the settings window\n\
         \x20 --headless  run the gestures only, no UI\n\
         \x20 --ui-check  build the menu bar item and the window, print what came out\n\
         \x20 --probe     report the platform layer and the first contact frames\n\
         \x20 --settings  print the settings file path and its contents"
    );
}

/// Settings live in the `com.rtima.trackcontrol` domain; the file is the fallback
/// for a machine where that domain does not exist yet.
fn load_settings() -> (Settings, bool) {
    defaults::load().unwrap_or_else(|| (Settings::load(&settings_path()), true))
}

fn save_settings(settings: &Settings, icon_visible: bool) {
    let path = settings_path();
    if let Err(error) = settings.save(&path) {
        eprintln!("settings: cannot write {}: {error}", path.display());
    }
    defaults::save(settings, icon_visible);
}

fn settings_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
        .join("Library/Application Support/TrackControl")
        .join("settings.conf")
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
    println!("accessibility granted: {}", MacPlatform::accessibility_granted());
    let gesture_active = Arc::new(AtomicBool::new(false));
    println!(
        "display brightness: {:?}",
        MacPlatform::new(gesture_active.clone()).display_brightness()
    );

    let (tx, rx) = channel();
    let mut platform = MacPlatform::new(gesture_active);
    if !platform.start_touches(tx) {
        println!("trackpad: not available");
        return;
    }
    println!("scroll suppression: {}", platform.start_scroll_suppression());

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

/// One line per launch, in the folder the settings live in: the app cannot print
/// anywhere when the system starts it, and "does the bundle itself have the
/// permission" is the question every odd report starts with.
fn note_launch(accessibility: bool) {
    use std::io::Write;
    let path = settings_path().with_file_name("last-launch.log");
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0);
    let line = format!(
        "{seconds} version {} accessibility {accessibility}\n",
        env!("CARGO_PKG_VERSION")
    );
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Menu bar app: the gesture loop on a worker thread, AppKit on the main one.
fn run_app() {
    note_launch(MacPlatform::accessibility_granted());
    let (settings, icon_visible) = load_settings();
    save_settings(&settings, icon_visible);
    let shared = Arc::new(SettingsHandle::new(settings));

    let worker = shared.clone();
    std::thread::Builder::new()
        .name("TrackControl.Gestures".into())
        .spawn(move || gestures(worker))
        .expect("gesture thread");

    let saver: ui::Saver = Arc::new(|settings: &Settings, icon_visible: bool| {
        save_settings(settings, icon_visible)
    });
    ui::start(shared, icon_visible, saver);
}

/// Read once: `std::env::var` allocates, and the frame loop must not.
fn debug_logging() -> bool {
    static DEBUG: OnceLock<bool> = OnceLock::new();
    *DEBUG.get_or_init(|| std::env::var("TRACKCONTROL_DEBUG").as_deref() == Ok("1"))
}

fn gestures(shared: Arc<SettingsHandle>) {
    let gesture_active = Arc::new(AtomicBool::new(false));
    let mut platform = MacPlatform::new(gesture_active.clone());
    let (tx, rx) = channel();
    if !platform.start_touches(tx) {
        eprintln!("trackpad: not available");
        return;
    }
    let mut suppressed = platform.start_scroll_suppression();
    let mut recognizer = Recognizer::default();
    let mut runner = ActionRunner::new();
    let mut last_frame = Instant::now();
    // One buffer for the whole run, so a moving finger never allocates.
    let mut events = Vec::with_capacity(2);
    let mut current = shared.snapshot();
    let mut seen = 0;
    let debug = debug_logging();

    eprintln!(
        "track control: running (scroll suppression {}, accessibility {})",
        suppressed,
        MacPlatform::accessibility_granted()
    );

    loop {
        // A grant made while the app runs takes effect without a relaunch.
        if !suppressed && MacPlatform::accessibility_granted() {
            suppressed = platform.start_scroll_suppression();
        }

        match rx.recv_timeout(WATCHDOG) {
            Ok(frame) => {
                last_frame = Instant::now();
                // The lock is taken only when the window actually saved something.
                if let Some(settings) = shared.changed_since(&mut seen) {
                    recognizer.set_edge_zone(settings.edge_zone());
                    current = settings;
                }

                if debug {
                    eprintln!("frame: {} contact(s)", frame.points().len());
                }
                events.clear();
                recognizer.process_into(frame.points(), &mut events);
                for event in &events {
                    match *event {
                        SwipeEvent::Began(side) => {
                            gesture_active.store(true, Ordering::SeqCst);
                            runner.began(side, &current, &mut platform);
                        }
                        SwipeEvent::Changed(side, delta) => {
                            runner.changed(side, delta, &mut platform);
                        }
                        SwipeEvent::Ended(_) | SwipeEvent::Cancelled => {
                            gesture_active.store(false, Ordering::SeqCst);
                            runner.ended();
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                // The driver stops sending frames mid-gesture: end it instead of
                // leaving scrolling blocked forever.
                if recognizer.is_active() && last_frame.elapsed() > WATCHDOG {
                    recognizer.reset();
                    gesture_active.store(false, Ordering::SeqCst);
                    runner.ended();
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    platform.stop();
}
