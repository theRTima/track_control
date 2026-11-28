//! The interface on Linux: a StatusNotifierItem in the desktop's tray, with the
//! settings in its menu.
//!
//! There is no window to open — the four edges, the zone and Quit live in the
//! menu, and the menu is drawn from [`UiSnapshot`] every time it opens, so the
//! tray never holds a second copy of the settings.

use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, SubMenu};
use trackcontrol_core::settings::SettingsHandle;
use trackcontrol_core::types::{Action, Side};
use trackcontrol_core::ui::{UiCommand, UiSnapshot};

/// How much one press of the zone entry moves the edge.
const ZONE_STEP: f32 = 0.02;

pub struct Tray {
    settings: Arc<SettingsHandle>,
    /// Tells the service thread that the menu it draws is out of date.
    refresh: Sender<()>,
}

impl Tray {
    /// Publishes the item on the session bus. The service runs on its own thread,
    /// so the caller keeps the gesture loop; `None` means the desktop has no tray
    /// (a bare session, or no StatusNotifierWatcher) and the app runs headless.
    pub fn start(settings: Arc<SettingsHandle>) -> Option<ksni::blocking::Handle<Tray>> {
        let (refresh, refreshes) = channel();
        let tray = Self { settings, refresh };
        let handle = match tray.spawn() {
            Ok(handle) => handle,
            Err(error) => {
                eprintln!("tray: not available ({error})");
                return None;
            }
        };

        let redraw = handle.clone();
        std::thread::Builder::new()
            .name("TrackControl.TrayRefresh".into())
            .spawn(move || {
                while refreshes.recv().is_ok() {
                    let _ = redraw.update(|_| ());
                }
            })
            .ok()?;
        Some(handle)
    }

    fn view(&self) -> UiSnapshot {
        // A tray is always there, and Linux needs no permission for any of this.
        self.settings.view(true, true)
    }

    /// Applies one command and asks for a redraw. A `Sender` is unbounded, so
    /// this is safe to call from a menu callback.
    fn change(&self, command: UiCommand) {
        if self.settings.apply(command) {
            let _ = self.refresh.send(());
        }
    }

    fn edge_items(&self, side: Side, current: Action) -> Vec<MenuItem<Self>> {
        Action::ALL
            .iter()
            .map(|action| {
                let action = *action;
                MenuItem::Checkmark(CheckmarkItem {
                    label: action.title().to_string(),
                    checked: current == action,
                    activate: Box::new(move |tray: &mut Tray| {
                        tray.change(UiCommand::SetAction(side, action));
                    }),
                    ..Default::default()
                })
            })
            .collect()
    }

    fn zone_items(&self, current: f32) -> Vec<MenuItem<Self>> {
        let (min, max) = UiSnapshot::edge_zone_range();
        let mut items = Vec::new();
        let mut zone = min;
        while zone <= max + 0.001 {
            let chosen = zone;
            items.push(MenuItem::Checkmark(CheckmarkItem {
                label: format!("{:.0} %", zone * 100.0),
                // The stored zone is a float; half a per cent is the same choice.
                checked: (current - zone).abs() < 0.005,
                activate: Box::new(move |tray: &mut Tray| {
                    tray.change(UiCommand::SetEdgeZone(chosen));
                }),
                ..Default::default()
            }));
            zone += ZONE_STEP;
        }
        items
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "com.rtima.trackcontrol".into()
    }

    fn title(&self) -> String {
        "Track Control".into()
    }

    fn icon_name(&self) -> String {
        // A themed icon from the desktop's own set: no bitmap to ship.
        "input-touchpad".into()
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let view = self.view();
        let mut items = Vec::new();
        for side in Side::ALL {
            items.push(MenuItem::SubMenu(SubMenu {
                label: format!("{} edge", side.title()),
                submenu: self.edge_items(side, view.action(side)),
                ..Default::default()
            }));
        }
        items.push(MenuItem::Separator);
        items.push(MenuItem::SubMenu(SubMenu {
            label: format!("Edge zone: {:.0} %", view.edge_zone * 100.0),
            submenu: self.zone_items(view.edge_zone),
            ..Default::default()
        }));
        items.push(MenuItem::Separator);
        items.push(MenuItem::Standard(StandardItem {
            label: "Quit".into(),
            activate: Box::new(|_| std::process::exit(0)),
            ..Default::default()
        }));
        items
    }
}
