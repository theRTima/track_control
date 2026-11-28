//! Per-edge action mapping and the edge-zone width, stored as a small text
//! file so the format is readable on every platform.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::fs;
use std::path::Path;

use crate::types::{Action, Side};

/// Fraction of the trackpad that counts as "on the edge".
pub const DEFAULT_EDGE_ZONE: f32 = 0.12;
pub const MIN_EDGE_ZONE: f32 = 0.02;
pub const MAX_EDGE_ZONE: f32 = 0.30;

pub const DEFAULT_ACTIONS: [Action; 4] = [
    Action::Volume,            // left
    Action::DisplayBrightness, // right
    Action::KeyboardBrightness, // top
    Action::None,              // bottom
];

/// Settings shared by the window and the gesture loop.
///
/// The loop runs at the trackpad's frame rate, so it must not take a lock for
/// every frame: it asks whether anything changed since it last looked.
pub struct SettingsHandle {
    settings: Mutex<Settings>,
    version: AtomicU64,
}

impl SettingsHandle {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings: Mutex::new(settings),
            version: AtomicU64::new(1),
        }
    }

    /// A copy of the settings, taken when a gesture starts or a window is built.
    pub fn snapshot(&self) -> Settings {
        self.settings
            .lock()
            .map(|settings| settings.clone())
            .unwrap_or_default()
    }

    /// A copy only when something changed since `seen`; `seen` moves forward.
    pub fn changed_since(&self, seen: &mut u64) -> Option<Settings> {
        let version = self.version.load(Ordering::Acquire);
        if version == *seen {
            return None;
        }
        let settings = self.snapshot();
        *seen = version;
        Some(settings)
    }

    /// Applies a change from the window and publishes a new version.
    pub fn update<R>(&self, change: impl FnOnce(&mut Settings) -> R) -> Option<R> {
        let mut guard = self.settings.lock().ok()?;
        let result = change(&mut guard);
        self.version.fetch_add(1, Ordering::Release);
        Some(result)
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    edge_zone: f32,
    actions: [Action; 4],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            edge_zone: DEFAULT_EDGE_ZONE,
            actions: DEFAULT_ACTIONS,
        }
    }
}

impl Settings {
    pub fn edge_zone(&self) -> f32 {
        self.edge_zone
    }

    pub fn set_edge_zone(&mut self, value: f32) {
        self.edge_zone = value.clamp(MIN_EDGE_ZONE, MAX_EDGE_ZONE);
    }

    pub fn action(&self, side: Side) -> Action {
        self.actions[side_index(side)]
    }

    pub fn set_action(&mut self, side: Side, action: Action) {
        self.actions[side_index(side)] = action;
    }

    /// Reads the file, falling back to defaults for anything missing or broken.
    pub fn load(path: &Path) -> Self {
        let mut settings = Self::default();
        let Ok(text) = fs::read_to_string(path) else {
            return settings;
        };
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            match key {
                "edge_zone" => {
                    if let Ok(zone) = value.parse::<f32>() {
                        settings.set_edge_zone(zone);
                    }
                }
                _ => {
                    if let Some(name) = key.strip_prefix("action.") {
                        if let Some(side) = Side::ALL.into_iter().find(|s| s.key() == name) {
                            if let Some(action) = Action::from_key(value) {
                                settings.set_action(side, action);
                            }
                        }
                    }
                }
            }
        }
        settings
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.to_string())
    }
}

impl fmt::Display for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "edge_zone={}", self.edge_zone)?;
        for side in Side::ALL {
            writeln!(f, "action.{}={}", side.key(), self.action(side).key())?;
        }
        Ok(())
    }
}

fn side_index(side: Side) -> usize {
    match side {
        Side::Left => 0,
        Side::Right => 1,
        Side::Top => 2,
        Side::Bottom => 3,
    }
}
