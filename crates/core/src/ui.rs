//! What an interface shows, and what it can ask for.
//!
//! The macOS menu bar item and settings window, the Linux and Windows trays, and
//! whatever comes next all draw the same four edges and the same zone, and all of
//! them change the same settings. Keeping that shape in the core means a new
//! interface is a renderer over [`UiSnapshot`] that emits [`UiCommand`]s, not
//! another copy of the rules.

use crate::settings::{SettingsHandle, MAX_EDGE_ZONE, MIN_EDGE_ZONE};
use crate::types::{Action, Side};

/// The state an interface draws itself from.
#[derive(Clone, Debug, PartialEq)]
pub struct UiSnapshot {
    /// How much of the trackpad counts as the edge.
    pub edge_zone: f32,
    /// One action per side, in [`Side::ALL`] order.
    pub actions: [Action; 4],
    /// Whether the interface shows its icon.
    pub icon_visible: bool,
    /// Whether the permission this platform needs has been granted.
    pub accessibility_granted: bool,
}

/// Everything an interface can ask the app to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UiCommand {
    SetAction(Side, Action),
    SetEdgeZone(f32),
    /// Interface-only: the window keeps this flag and persists it.
    SetIconVisible(bool),
    /// Interface-only: ask the system for its permission.
    RequestAccessibility,
    /// Interface-only: show the settings, where the platform has a window.
    OpenSettings,
    Quit,
}

/// The index a side has in the settings and in [`UiSnapshot::actions`].
pub fn side_index(side: Side) -> usize {
    match side {
        Side::Top => 0,
        Side::Right => 1,
        Side::Bottom => 2,
        Side::Left => 3,
    }
}

impl UiSnapshot {
    pub fn action(&self, side: Side) -> Action {
        self.actions[side_index(side)]
    }

    /// The zone limits, so every interface draws the same range.
    pub fn edge_zone_range() -> (f32, f32) {
        (MIN_EDGE_ZONE, MAX_EDGE_ZONE)
    }
}

impl SettingsHandle {
    /// What an interface should draw, given the state only it knows about.
    pub fn view(&self, icon_visible: bool, accessibility_granted: bool) -> UiSnapshot {
        let settings = self.snapshot();
        let mut actions = [Action::None; 4];
        for side in Side::ALL {
            actions[side_index(side)] = settings.action(side);
        }
        UiSnapshot {
            edge_zone: settings.edge_zone(),
            actions,
            icon_visible,
            accessibility_granted,
        }
    }

    /// Applies the commands that are settings. The rest belong to the interface,
    /// which owns the icon flag, the permission prompt and its own windows; for
    /// those this returns `false`.
    pub fn apply(&self, command: UiCommand) -> bool {
        match command {
            UiCommand::SetAction(side, action) => {
                self.update(|settings| settings.set_action(side, action))
                    .is_some()
            }
            UiCommand::SetEdgeZone(zone) => {
                self.update(|settings| settings.set_edge_zone(zone)).is_some()
            }
            UiCommand::SetIconVisible(_)
            | UiCommand::RequestAccessibility
            | UiCommand::OpenSettings
            | UiCommand::Quit => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn handle() -> SettingsHandle {
        SettingsHandle::new(Settings::default())
    }

    #[test]
    fn a_view_reports_the_settings_and_the_flags() {
        let handle = handle();
        let view = handle.view(false, true);
        assert_eq!(view.edge_zone, Settings::default().edge_zone());
        assert_eq!(view.action(Side::Left), Action::Volume);
        assert_eq!(view.action(Side::Bottom), Action::None);
        assert!(!view.icon_visible);
        assert!(view.accessibility_granted);
    }

    #[test]
    fn setting_an_action_is_visible_in_the_next_view() {
        let handle = handle();
        assert!(handle.apply(UiCommand::SetAction(Side::Top, Action::Volume)));
        assert_eq!(handle.view(true, true).action(Side::Top), Action::Volume);
    }

    #[test]
    fn the_zone_is_clamped_to_the_range_every_interface_draws() {
        let handle = handle();
        let (min, max) = UiSnapshot::edge_zone_range();
        handle.apply(UiCommand::SetEdgeZone(9.0));
        assert_eq!(handle.view(true, true).edge_zone, max);
        handle.apply(UiCommand::SetEdgeZone(0.0001));
        assert_eq!(handle.view(true, true).edge_zone, min);
    }

    #[test]
    fn interface_only_commands_change_no_setting() {
        let handle = handle();
        let before = handle.view(true, true);
        for command in [
            UiCommand::SetIconVisible(false),
            UiCommand::RequestAccessibility,
            UiCommand::OpenSettings,
            UiCommand::Quit,
        ] {
            assert!(!handle.apply(command));
        }
        assert_eq!(handle.view(true, true), before);
    }
}
