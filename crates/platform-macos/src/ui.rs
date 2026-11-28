// objc2 0.6 made most AppKit calls safe; the blocks are kept so the few calls
// that are still unsafe read like the rest.
#![allow(unused_unsafe)]

//! Menu bar item and settings window.
//!
//! AppKit is main-thread only, so everything here runs on the main thread; the
//! gesture loop lives on a worker thread and shares [`Settings`] through `SHARED`.

use std::cell::RefCell;
use std::sync::{Arc, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType,
    NSBox, NSBoxType, NSButton, NSControlStateValueOff, NSControlStateValueOn, NSFont,
    NSImage, NSMenu, NSMenuItem, NSPopUpButton, NSSlider, NSStatusBar, NSStatusItem, NSTextField,
    NSTextAlignment, NSVariableStatusItemLength, NSView, NSWindow, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL};

use trackcontrol_core::settings::{Settings, SettingsHandle};
use trackcontrol_core::types::{Action, Side};

use crate::system;

/// How the settings are persisted; the app decides (defaults + file). The menu
/// bar icon travels with them because it lives in the same preferences.
pub type Saver = Arc<dyn Fn(&Settings, bool) + Send + Sync>;

struct SharedSettings {
    settings: Arc<SettingsHandle>,
    save: Saver,
}

static SHARED: OnceLock<Arc<SharedSettings>> = OnceLock::new();

fn with_settings<R>(body: impl FnOnce(&mut Settings) -> R) -> Option<R> {
    let shared = SHARED.get()?;
    let result = shared.settings.update(body)?;
    let icon_visible = UI.with(|ui| ui.borrow().icon_visible);
    (shared.save)(&shared.settings.snapshot(), icon_visible);
    Some(result)
}

fn read_settings<R>(body: impl FnOnce(&Settings) -> R) -> Option<R> {
    let shared = SHARED.get()?;
    Some(body(&shared.settings.snapshot()))
}

/// Everything the window owns; kept in a thread-local because it is main-thread
/// state, and rebuilt when the permission changes the window height.
#[derive(Default)]
struct Ui {
    status_item: Option<Retained<NSStatusItem>>,
    window: Option<Retained<NSWindow>>,
    popups: Vec<(Side, Retained<NSPopUpButton>)>,
    slider_value: Option<Retained<NSTextField>>,
    notice: Option<Retained<NSView>>,
    actions: Option<Retained<Actions>>,
    /// Whether the current window was built with the Accessibility notice.
    notice_shown: bool,
    /// Whether the menu bar icon is shown; UI state, not gesture config.
    icon_visible: bool,
    /// What the status item ended up showing, for `--ui-check`.
    status_icon: String,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

struct ActionsIvars;
define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[name = "TrackControlActions"]
    #[thread_kind = MainThreadOnly]
    #[ivars = ActionsIvars]
    struct Actions;

    impl Actions {
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: *mut AnyObject) {
            open_settings_window();
        }

        #[unsafe(method(quitApp:))]
        fn quit_app(&self, _sender: *mut AnyObject) {
            std::process::exit(0);
        }

        #[unsafe(method(actionChanged:))]
        fn action_changed(&self, sender: *mut AnyObject) {
            let side = UI.with(|ui| {
                ui.borrow()
                    .popups
                    .iter()
                    .find(|(_, popup)| std::ptr::eq(&**popup as *const NSPopUpButton, sender as *const NSPopUpButton))
                    .map(|(side, _)| *side)
            });
            let Some(side) = side else { return };
            let index = UI.with(|ui| {
                ui.borrow()
                    .popups
                    .iter()
                    .find(|(s, _)| *s == side)
                    .map(|(_, popup)| unsafe { popup.indexOfSelectedItem() })
                    .unwrap_or(0)
            });
            let Some(action) = Action::ALL.get(index as usize).copied() else {
                return;
            };
            with_settings(|settings| settings.set_action(side, action));
            if action.needs_accessibility() && !system::accessibility_granted() {
                system::request_accessibility();
            }
            refresh_notice();
        }

        #[unsafe(method(zoneChanged:))]
        fn zone_changed(&self, sender: *mut AnyObject) {
            let slider: &NSSlider = unsafe { &*(sender as *const NSSlider) };
            let zone = unsafe { slider.doubleValue() } as f32 / 100.0;
            let clamped = with_settings(|settings| {
                settings.set_edge_zone(zone);
                settings.edge_zone()
            })
            .unwrap_or(zone);
            UI.with(|ui| {
                if let Some(label) = ui.borrow().slider_value.as_ref() {
                    let text = NSString::from_str(&format!("{}%", (clamped * 100.0).round() as i32));
                    unsafe { label.setStringValue(&text) };
                }
            });
        }

        #[unsafe(method(iconToggled:))]
        fn icon_toggled(&self, sender: *mut AnyObject) {
            let button: &NSButton = unsafe { &*(sender as *const NSButton) };
            let visible = unsafe { button.state() } == NSControlStateValueOn;
            UI.with(|ui| {
                let mut ui = ui.borrow_mut();
                ui.icon_visible = visible;
            });
            let icon_visible = UI.with(|ui| ui.borrow().icon_visible);
            if let Some(shared) = SHARED.get() {
                (shared.save)(&shared.settings.snapshot(), icon_visible);
            }
            apply_menu_bar_visibility();
        }

        #[unsafe(method(grantAccessibility:))]
        fn grant_accessibility(&self, _sender: *mut AnyObject) {
            system::request_accessibility();
            open_accessibility_pane();
            refresh_notice();
        }
    }
);

impl Actions {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm);
        let this = this.set_ivars(ActionsIvars);
        unsafe { msg_send![super(this), init] }
    }
}

struct DelegateIvars;
define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[name = "TrackControlAppDelegate"]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationDidBecomeActive:))]
        fn did_become_active(&self, _app: &NSApplication) {
            // The permission can be granted in System Settings while the window
            // is open; refreshing here takes the notice away without a relaunch.
            if std::env::var("TRACKCONTROL_DEBUG").as_deref() == Ok("1") {
                eprintln!("ui: became active, checking the notice");
            }
            refresh_notice();
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _app: &NSApplication, _flag: bool) -> bool {
            if !UI.with(|ui| ui.borrow().icon_visible) {
                open_settings_window();
            }
            true
        }
    }
);

impl AppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm);
        let this = this.set_ivars(DelegateIvars);
        unsafe { msg_send![super(this), init] }
    }
}

/// Builds the menu bar item and the settings window without running the app,
/// and prints what came out. Used by `trackcontrol --ui-check`, since a headless
/// session cannot look at the screen.
pub fn check(settings: Settings, icon_visible: bool) {
    let _ = SHARED.set(Arc::new(SharedSettings {
        settings: Arc::new(SettingsHandle::new(settings)),
        save: Arc::new(|_, _| {}),
    }));
    UI.with(|ui| ui.borrow_mut().icon_visible = icon_visible);
    let mtm = MainThreadMarker::new().expect("ui must be checked on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    unsafe { app.setActivationPolicy(NSApplicationActivationPolicy::Accessory) };

    let actions = Actions::new(mtm);
    UI.with(|ui| ui.borrow_mut().actions = Some(actions.clone()));
    build_status_item(mtm, &actions);
    let built = build_settings_window(mtm, &actions);

    let has_status_item = UI.with(|ui| ui.borrow().status_item.is_some());
    println!("status item: {has_status_item}");
    let icon = UI.with(|ui| ui.borrow().status_icon.clone());
    println!("status icon: {icon}");
    // What the button actually got, not only what the loader found.
    let on_button = UI.with(|ui| {
        let ui = ui.borrow();
        let item = ui.status_item.clone()?;
        let button = unsafe { item.button(mtm) }?;
        let image = unsafe { button.image() }?;
        let size = unsafe { image.size() };
        Some(format!(
            "{:.0}x{:.0} template {}",
            size.width,
            size.height,
            unsafe { image.isTemplate() }
        ))
    });
    println!(
        "status button image: {}",
        on_button.unwrap_or_else(|| "none".into())
    );
    let frame = unsafe { built.window.frame() };
    let title = unsafe { built.window.title() };
    println!(
        "window: \"{}\" {:.0}x{:.0} content",
        title,
        frame.size.width,
        frame.size.height
    );
    println!("popups: {}", built.popups.len());
    for (side, popup) in &built.popups {
        let index = unsafe { popup.indexOfSelectedItem() };
        let action = Action::ALL.get(index as usize).map(|a| a.title()).unwrap_or("?");
        println!("  {} -> {} (index {})", side.title(), action, index);
    }
    let zone = unsafe { built.slider_value.stringValue() };
    println!("edge zone label: {zone}");
    let notice_hidden = unsafe { built.notice.isHidden() };
    println!("notice hidden: {notice_hidden}");
}
pub fn start(settings: Arc<SettingsHandle>, icon_visible: bool, save: Saver) {
    let _ = SHARED.set(Arc::new(SharedSettings { settings, save }));
    UI.with(|ui| ui.borrow_mut().icon_visible = icon_visible);

    let mtm = MainThreadMarker::new().expect("ui::start must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    unsafe { app.setActivationPolicy(NSApplicationActivationPolicy::Accessory) };

    let actions = Actions::new(mtm);
    UI.with(|ui| ui.borrow_mut().actions = Some(actions.clone()));
    let delegate = AppDelegate::new(mtm);
    unsafe { app.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    // Leak the delegate: NSApplication does not retain it.
    std::mem::forget(delegate);

    build_status_item(mtm, &actions);
    apply_menu_bar_visibility();

    if !UI.with(|ui| ui.borrow().icon_visible) {
        open_settings_window();
    }

    unsafe { app.run() };
}

/// The app icon's glyph as a template image: macOS then tints it for the menu
/// bar, so it stays readable in both appearances. `NSImage` finds
/// `MenuBarIcon.png` and its `@2x` sibling inside the bundle's Resources; a bare
/// `cargo run` has no bundle, which is what the symbol fallback is for.
fn status_image() -> Option<Retained<NSImage>> {
    let name = NSString::from_str("MenuBarIcon");
    let image = unsafe { NSImage::imageNamed(&name) }?;
    unsafe {
        image.setTemplate(true);
        image.setSize(NSSize::new(18.0, 18.0));
    }
    let described = format!(
        "MenuBarIcon {:.0}x{:.0} template {}",
        unsafe { image.size() }.width,
        unsafe { image.size() }.height,
        unsafe { image.isTemplate() }
    );
    UI.with(|ui| ui.borrow_mut().status_icon = described);
    Some(image)
}

fn build_status_item(mtm: MainThreadMarker, actions: &Retained<Actions>) {
    let bar = unsafe { NSStatusBar::systemStatusBar() };
    let item = unsafe { bar.statusItemWithLength(NSVariableStatusItemLength) };
    if let Some(button) = unsafe { item.button(mtm) } {
        let image = status_image().or_else(|| {
            let name = NSString::from_str("rectangle.and.hand.point.up.left");
            let description = NSString::from_str("Track Control");
            let symbol = unsafe {
                NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, Some(&description))
            };
            UI.with(|ui| {
                ui.borrow_mut().status_icon =
                    "symbol rectangle.and.hand.point.up.left (no MenuBarIcon.png)".to_string();
            });
            symbol
        });
        if let Some(image) = image {
            unsafe {
                image.setTemplate(true);
                button.setImage(Some(&image));
            }
        }
        unsafe { button.setToolTip(Some(&NSString::from_str("Track Control"))) };
    }

    let menu = NSMenu::new(mtm);
    let settings_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("Settings…"),
            Some(sel!(openSettings:)),
            &NSString::from_str(","),
        )
    };
    unsafe {
        settings_item.setTarget(Some(actions));
        menu.addItem(&settings_item);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
    }
    let quit_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("Quit Track Control"),
            Some(sel!(quitApp:)),
            &NSString::from_str("q"),
        )
    };
    unsafe {
        quit_item.setTarget(Some(actions));
        menu.addItem(&quit_item);
        item.setMenu(Some(&menu));
    }

    UI.with(|ui| ui.borrow_mut().status_item = Some(item));
}

fn apply_menu_bar_visibility() {
    let visible = UI.with(|ui| ui.borrow().icon_visible);
    let actions = UI.with(|ui| ui.borrow().actions.clone());
    let Some(actions) = actions else { return };
    let Some(mtm) = MainThreadMarker::new() else { return };

    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        match (visible, ui.status_item.is_some()) {
            (false, true) => {
                if let Some(item) = ui.status_item.take() {
                    unsafe { NSStatusBar::systemStatusBar().removeStatusItem(&item) };
                }
            }
            (true, false) => {
                drop(ui);
                build_status_item(mtm, &actions);
            }
            _ => {}
        }
    });
}

fn open_settings_window() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // A window built before the permission was granted would still show its
    // notice; rebuild it first so what opens matches what is allowed.
    refresh_notice();
    let Some(actions) = UI.with(|ui| ui.borrow().actions.clone()) else {
        return;
    };

    let missing = UI.with(|ui| ui.borrow().window.is_none());
    if missing {
        let built = build_settings_window(mtm, &actions);
        UI.with(|ui| {
            let mut ui = ui.borrow_mut();
            ui.popups = built.popups;
            ui.slider_value = Some(built.slider_value);
            ui.notice = Some(built.notice);
            ui.notice_shown = !system::accessibility_granted();
            ui.window = Some(built.window);
        });
    }

    if let Some(window) = UI.with(|ui| ui.borrow().window.clone()) {
        unsafe {
            window.makeKeyAndOrderFront(None);
            NSApplication::sharedApplication(mtm).activate();
        }
    }
}

/// Window height depends on whether the Accessibility notice is shown.
fn window_height() -> f64 {
    if system::accessibility_granted() {
        240.0
    } else {
        324.0
    }
}

/// What the window owns, handed back to the caller so no `RefCell` borrow is
/// held while AppKit allocates the controls.
struct BuiltWindow {
    window: Retained<NSWindow>,
    popups: Vec<(Side, Retained<NSPopUpButton>)>,
    slider_value: Retained<NSTextField>,
    notice: Retained<NSView>,
}

fn build_settings_window(mtm: MainThreadMarker, actions: &Retained<Actions>) -> BuiltWindow {
    let width = 380.0;
    let height = window_height();
    let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect,
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe {
        window.setTitle(&NSString::from_str("Track Control"));
        window.setReleasedWhenClosed(false);
    }
    let view = unsafe { NSView::initWithFrame(NSView::alloc(mtm), rect) };
    unsafe { window.setContentView(Some(&view)) };

    // Header.
    let header = label(
        mtm,
        "Swipe with two fingers along the edge of the trackpad.",
        11.0,
    );
    unsafe {
        header.setFrame(NSRect::new(NSPoint::new(20.0, height - 34.0), NSSize::new(width - 40.0, 16.0)));
        header.setTextColor(Some(&objc2_app_kit::NSColor::secondaryLabelColor()));
        view.addSubview(&header);
    }

    // One row per edge.
    let mut popups: Vec<(Side, Retained<NSPopUpButton>)> = Vec::new();
    let mut y = height - 66.0;
    for side in Side::ALL {
        let name = label(mtm, side.title(), 13.0);
        unsafe {
            name.setFrame(NSRect::new(NSPoint::new(20.0, y + 5.0), NSSize::new(64.0, 16.0)));
            view.addSubview(&name);
        }
        let popup = unsafe {
            NSPopUpButton::initWithFrame_pullsDown(
                NSPopUpButton::alloc(mtm),
                NSRect::new(NSPoint::new(96.0, y), NSSize::new(210.0, 26.0)),
                false,
            )
        };
        for action in Action::ALL {
            unsafe { popup.addItemWithTitle(&NSString::from_str(action.title())) };
        }
        let selected = read_settings(|settings| settings.action(side)).unwrap_or(Action::None);
        let index = Action::ALL.iter().position(|a| *a == selected).unwrap_or(0);
        unsafe {
            popup.selectItemAtIndex(index as isize);
            popup.setAction(Some(sel!(actionChanged:)));
            popup.setTarget(Some(actions));
            view.addSubview(&popup);
        }
        popups.push((side, popup));
        y -= 30.0;
    }

    // Edge zone.
    y -= 4.0;
    let zone_label = label(mtm, "Edge zone", 13.0);
    unsafe {
        zone_label.setFrame(NSRect::new(NSPoint::new(20.0, y + 5.0), NSSize::new(64.0, 16.0)));
        view.addSubview(&zone_label);
    }
    let zone = read_settings(|settings| settings.edge_zone()).unwrap_or(0.12);
    let slider = unsafe {
        NSSlider::initWithFrame(
            NSSlider::alloc(mtm),
            NSRect::new(NSPoint::new(96.0, y), NSSize::new(180.0, 24.0)),
        )
    };
    unsafe {
        slider.setMinValue(2.0);
        slider.setMaxValue(30.0);
        slider.setDoubleValue((zone * 100.0) as f64);
        slider.setContinuous(true);
        slider.setAction(Some(sel!(zoneChanged:)));
        slider.setTarget(Some(actions));
        view.addSubview(&slider);
    }
    let value_label = label(mtm, &format!("{}%", (zone * 100.0).round() as i32), 13.0);
    unsafe {
        value_label.setFrame(NSRect::new(
            NSPoint::new(width - 56.0, y + 5.0),
            NSSize::new(36.0, 16.0),
        ));
        value_label.setAlignment(NSTextAlignment::Right);
        value_label.setTextColor(Some(&objc2_app_kit::NSColor::secondaryLabelColor()));
        view.addSubview(&value_label);
    }
    let slider_value = value_label;

    // Menu bar icon.
    y -= 34.0;
    let checkbox = unsafe {
        NSButton::checkboxWithTitle_target_action(
            &NSString::from_str("Show icon in the menu bar"),
            Some(actions),
            Some(sel!(iconToggled:)),
            mtm,
        )
    };
    let visible = UI.with(|ui| ui.borrow().icon_visible);
    unsafe {
        checkbox.setFrame(NSRect::new(NSPoint::new(18.0, y), NSSize::new(width - 36.0, 22.0)));
        checkbox.setState(if visible { NSControlStateValueOn } else { NSControlStateValueOff });
        view.addSubview(&checkbox);
    }

    // Accessibility notice.
    let notice = unsafe {
        NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, 96.0)),
        )
    };
    let separator = unsafe {
        NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(NSPoint::new(20.0, 88.0), NSSize::new(width - 40.0, 1.0)),
        )
    };
    unsafe {
        separator.setBoxType(NSBoxType::Separator);
        notice.addSubview(&separator);
    }
    let text = wrapping_label(
        mtm,
        "Accessibility access is needed to keep the window from scrolling while you swipe, \
         and for keyboard brightness, which presses the brightness keys for you.",
        11.0,
        width - 40.0,
    );
    unsafe {
        text.setFrame(NSRect::new(NSPoint::new(20.0, 36.0), NSSize::new(width - 40.0, 46.0)));
        text.setTextColor(Some(&objc2_app_kit::NSColor::secondaryLabelColor()));
        notice.addSubview(&text);
    }
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("Open Accessibility settings…"),
            Some(actions),
            Some(sel!(grantAccessibility:)),
            mtm,
        )
    };
    unsafe {
        button.setFrame(NSRect::new(NSPoint::new(18.0, 6.0), NSSize::new(230.0, 24.0)));
        notice.addSubview(&button);
        // With the permission granted the block is unnecessary, and the window
        // is 84 pt shorter, so the controls sit where the notice would be.
        notice.setHidden(system::accessibility_granted());
        view.addSubview(&notice);
    }
    unsafe { window.center() };

    BuiltWindow { window, popups, slider_value, notice }
}

/// Shows or hides the notice, rebuilding the window when its height has to change.
fn refresh_notice() {
    let granted = system::accessibility_granted();
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(actions) = UI.with(|ui| ui.borrow().actions.clone()) else { return };

    let (has_window, notice_shown) = UI.with(|ui| {
        let ui = ui.borrow();
        (ui.window.is_some(), ui.notice_shown)
    });
    if !has_window {
        return;
    }
    if notice_shown == !granted {
        return;
    }

    let was_visible = UI.with(|ui| {
        ui.borrow()
            .window
            .as_ref()
            .map(|w| unsafe { w.isVisible() })
            .unwrap_or(false)
    });
    if let Some(old) = UI.with(|ui| ui.borrow_mut().window.take()) {
        unsafe { old.close() };
    }
    let built = build_settings_window(mtm, &actions);
    if was_visible {
        unsafe {
            built.window.makeKeyAndOrderFront(None);
            NSApplication::sharedApplication(mtm).activate();
        }
    }
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        ui.popups = built.popups;
        ui.slider_value = Some(built.slider_value);
        ui.notice = Some(built.notice);
        ui.notice_shown = !granted;
        ui.window = Some(built.window);
    });
}

fn open_accessibility_pane() {
    let string = NSString::from_str(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
    );
    if let Some(url) = NSURL::URLWithString(&string) {
        unsafe { NSWorkspace::sharedWorkspace().openURL(&url) };
    }
}

fn label(mtm: MainThreadMarker, text: &str, size: f64) -> Retained<NSTextField> {
    let field = unsafe { NSTextField::labelWithString(&NSString::from_str(text), mtm) };
    unsafe { field.setFont(Some(&NSFont::systemFontOfSize(size))) };
    field
}

fn wrapping_label(mtm: MainThreadMarker, text: &str, size: f64, width: f64) -> Retained<NSTextField> {
    let field = unsafe { NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm) };
    unsafe {
        field.setFont(Some(&NSFont::systemFontOfSize(size)));
        field.setPreferredMaxLayoutWidth(width);
    }
    field
}
