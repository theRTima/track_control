// objc2 0.6 made most AppKit calls safe; the blocks are kept so the few calls
// that are still unsafe read like the rest.
#![allow(unused_unsafe)]

//! The overlay that follows a swipe: the system's own artwork and its sixteen
//! blocks, in a panel that fades away by itself.
//!
//! The system draws that panel only for its own brightness and volume keys, and
//! it ignores the synthetic ones the app posts, so the app draws it: the
//! pictures are the ones macOS uses, taken from `OSDUIHelper`.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSBox, NSBoxType, NSColor, NSImage, NSImageScaling, NSImageView, NSScreen,
    NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
    NSVisualEffectView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, NSTimer};


/// Which overlay to draw.
#[derive(Clone, Copy)]
pub enum Osd {
    DisplayBrightness,
    KeyboardBrightness,
    Volume,
}

const PICTURES: &str = "/System/Library/CoreServices/OSDUIHelper.app/Contents/Resources";
/// Wide enough for the picture and sixteen blocks; the keyboard's overlay is the
/// picture alone, so it gets a narrow plate.
const WIDTH: f64 = 296.0;
const NARROW_WIDTH: f64 = 100.0;
const HEIGHT: f64 = 92.0;
const ICON: f64 = 52.0;
const BLOCKS: usize = 16;
const BLOCK_WIDTH: f64 = 8.0;
const BLOCK_HEIGHT: f64 = 26.0;
const BLOCK_GAP: f64 = 3.0;
/// How long the overlay stays up, matching the system's own.
const STAY: Duration = Duration::from_millis(900);

#[link(name = "System")]
extern "C" {
    /// `dispatch_get_main_queue()` is a macro over this object, which is the
    /// symbol the linker actually has.
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(queue: *mut c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

/// Sent from the gesture worker; the panel itself is main-thread only.
struct Request {
    kind: Osd,
    level: f32,
}

/// Draws the overlay for one change. Called from any thread.
pub fn show(kind: Osd, level: f32) {
    let request = Box::into_raw(Box::new(Request { kind, level }));
    unsafe {
        let queue = &_dispatch_main_q as *const c_void as *mut c_void;
        dispatch_async_f(queue, request as *mut c_void, run);
    }
}

extern "C" fn run(context: *mut c_void) {
    let request = unsafe { Box::from_raw(context as *mut Request) };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    PANEL.with(|slot| {
        if let Some(panel) = slot.borrow().as_ref() {
            panel.show(mtm, request.kind, request.level);
            return;
        }
        let panel = OsdPanel::new(mtm);
        panel.show(mtm, request.kind, request.level);
        *slot.borrow_mut() = Some(panel);
    });
}

thread_local! {
    static PANEL: RefCell<Option<Retained<OsdPanel>>> = const { RefCell::new(None) };
}

struct PanelIvars {
    window: Retained<NSWindow>,
    plate: Retained<NSVisualEffectView>,
    icon: Retained<NSImageView>,
    blocks: Vec<Retained<NSBox>>,
    expires: Cell<Option<Instant>>,
    keyboard: Cell<bool>,
}

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[name = "TrackControlOsd"]
    #[thread_kind = MainThreadOnly]
    #[ivars = PanelIvars]
    struct OsdPanel;

    impl OsdPanel {
        /// Runs a few times a second and takes the panel away once its time is up.
        #[unsafe(method(fire:))]
        fn fire(&self, _timer: *mut AnyObject) {
            let expired = self
                .ivars()
                .expires
                .get()
                .is_some_and(|expires| Instant::now() >= expires);
            if expired {
                self.ivars().expires.set(None);
                self.ivars().window.orderOut(None);
            }
        }
    }
);

impl OsdPanel {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, HEIGHT));
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe {
            window.setReleasedWhenClosed(false);
            window.setOpaque(false);
            window.setBackgroundColor(Some(&NSColor::clearColor()));
            window.setIgnoresMouseEvents(true);
            window.setLevel(1000);
        }

        let view = unsafe { NSView::initWithFrame(NSView::alloc(mtm), rect) };
        unsafe { window.setContentView(Some(&view)) };

        // The dark plate the system draws behind its pictures: the same material
        // its own HUD uses, rounded at the corners.
        let plate = unsafe { NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), rect) };
        unsafe {
            plate.setMaterial(NSVisualEffectMaterial::HUDWindow);
            plate.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            plate.setState(NSVisualEffectState::Active);
            let _: () = msg_send![&*plate, setWantsLayer: true];
            let layer: *mut AnyObject = msg_send![&*plate, layer];
            let _: () = msg_send![layer, setCornerRadius: 18.0f64];
            let _: () = msg_send![layer, setMasksToBounds: true];
            view.addSubview(&plate);
        }

        let icon_frame = NSRect::new(
            NSPoint::new(24.0, (HEIGHT - ICON) / 2.0),
            NSSize::new(ICON, ICON),
        );
        let icon = unsafe { NSImageView::initWithFrame(NSImageView::alloc(mtm), icon_frame) };
        unsafe {
            icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            view.addSubview(&icon);
        }

        let mut blocks = Vec::with_capacity(BLOCKS);
        let step = BLOCK_WIDTH + BLOCK_GAP;
        let first = 24.0 + ICON + 20.0;
        for index in 0..BLOCKS {
            let frame = NSRect::new(
                NSPoint::new(first + index as f64 * step, (HEIGHT - BLOCK_HEIGHT) / 2.0),
                NSSize::new(BLOCK_WIDTH, BLOCK_HEIGHT),
            );
            let block = unsafe { NSBox::initWithFrame(NSBox::alloc(mtm), frame) };
            unsafe {
                block.setBoxType(NSBoxType::Custom);
                block.setFillColor(&NSColor::whiteColor());
                block.setBorderWidth(0.0);
                block.setCornerRadius(2.0);
                view.addSubview(&block);
            }
            blocks.push(block);
        }

        let this = Self::alloc(mtm).set_ivars(PanelIvars {
            window,
            plate,
            icon,
            blocks,
            expires: Cell::new(None),
            keyboard: Cell::new(false),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };

        unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                0.12,
                &this,
                sel!(fire:),
                None,
                true,
            )
        };
        this
    }

    fn show(&self, mtm: MainThreadMarker, kind: Osd, level: f32) {
        let ivars = self.ivars();
        let picture = match kind {
            Osd::DisplayBrightness => "Brightness.pdf",
            Osd::Volume if level <= 0.0 => "Mute.pdf",
            Osd::Volume => "Volume.pdf",
            Osd::KeyboardBrightness => {
                if level > 0.0 {
                    "kBright.pdf"
                } else {
                    "kBrightOff.pdf"
                }
            }
        };
        let path = format!("{PICTURES}/{picture}");
        let image = unsafe {
            NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(&path))
        };
        if let Some(image) = image {
            // The pictures are black glyphs with alpha; tinted, they read white on
            // the dark plate the way the system draws them.
            unsafe { image.setTemplate(true) };
            unsafe { ivars.icon.setImage(Some(&image)) };
        }
        unsafe { ivars.icon.setContentTintColor(Some(&NSColor::whiteColor())) };

        // The keyboard's overlay is the picture alone, as the system draws it.
        let keyboard = matches!(kind, Osd::KeyboardBrightness);
        ivars.keyboard.set(keyboard);
        let filled = if keyboard {
            0
        } else {
            (level.clamp(0.0, 1.0) * BLOCKS as f32).round() as usize
        };
        for (index, block) in ivars.blocks.iter().enumerate() {
            unsafe {
                block.setHidden(keyboard);
                block.setAlphaValue(if index < filled { 1.0 } else { 0.22 });
            }
        }

        // Centred across the screen the swipe happened on, high up like macOS.
        let width = if keyboard { NARROW_WIDTH } else { WIDTH };
        let screen = unsafe { NSScreen::mainScreen(mtm) };
        if let Some(screen) = screen {
            let bounds = unsafe { screen.visibleFrame() };
            let x = bounds.origin.x + (bounds.size.width - width) / 2.0;
            let y = bounds.origin.y + bounds.size.height - HEIGHT - 60.0;
            unsafe {
                ivars.window.setFrame_display(
                    NSRect::new(NSPoint::new(x, y), NSSize::new(width, HEIGHT)),
                    true,
                )
            };
        }
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, HEIGHT));
        unsafe {
            ivars.plate.setFrame(frame);
            if let Some(view) = ivars.window.contentView() {
                view.setFrame(frame);
            }
        }
        unsafe { ivars.window.orderFront(None) };
        ivars.expires.set(Some(Instant::now() + STAY));
    }
}
