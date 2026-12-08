use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::fs;
use std::path::Path;

use crate::types::{Action, Side};

pub const DEFAULT_EDGE_ZONE: f32 = 0.12;
pub const MIN_EDGE_ZONE: f32 = 0.02;
pub const MAX_EDGE_ZONE: f32 = 0.30;

pub const DEFAULT_ACTIONS: [Action; 4] = [
    Action::KeyboardBrightness, // top
    Action::DisplayBrightness,  // right
    Action::None,               // bottom
    Action::Volume,             // left
];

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

    pub fn snapshot(&self) -> Settings {
        self.settings
            .lock()
            .map(|settings| settings.clone())
            .unwrap_or_default()
    }

    pub fn changed_since(&self, seen: &mut u64) -> Option<Settings> {
        let version = self.version.load(Ordering::Acquire);
        if version == *seen {
            return None;
        }
        let settings = self.snapshot();
        *seen = version;
        Some(settings)
    }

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
        self.actions[side.index()]
    }

    pub fn set_action(&mut self, side: Side, action: Action) {
        self.actions[side.index()] = action;
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_action_sits_on_the_side_it_is_meant_for() {
        let settings = Settings::default();
        assert_eq!(settings.action(Side::Left), Action::Volume);
        assert_eq!(settings.action(Side::Right), Action::DisplayBrightness);
        assert_eq!(settings.action(Side::Top), Action::KeyboardBrightness);
        assert_eq!(settings.action(Side::Bottom), Action::None);
    }

    #[test]
    fn every_side_has_its_own_slot() {
        let mut slots: Vec<usize> = Side::ALL.into_iter().map(Side::index).collect();
        slots.sort_unstable();
        assert_eq!(slots, vec![0, 1, 2, 3]);
    }
}
