//! Trackpad contacts from evdev, the Linux input layer.
//!
//! The touchpad is found by looking for a device that reports
//! `ABS_MT_POSITION_X`/`Y`, its reported ranges are read with `EVIOCGABS`, and
//! the multi-touch slots are turned into [`Frame`]s on every `SYN_REPORT`.
//! While a gesture runs the device is grabbed with `EVIOCGRAB`, so the compositor
//! stops receiving the scroll that would otherwise move the window underneath.

use std::fs::File;
use std::io::Read;
use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::JoinHandle;

use trackcontrol_core::types::{Frame, TouchPoint};

const EV_SYN: u16 = 0x00;
const EV_ABS: u16 = 0x03;
const SYN_REPORT: u16 = 0x00;

const ABS_MT_SLOT: u16 = 0x2f;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;
const ABS_CNT: u16 = 0x40;

const IOC_READ: u64 = 2;
const IOC_WRITE: u64 = 1;

const fn ioc(dir: u64, nr: u16, size: usize) -> libc::c_ulong {
    ((dir << 30) | ((b'E' as u64) << 8) | (nr as u64) | ((size as u64) << 16)) as libc::c_ulong
}

/// `EVIOCGBIT(ev, len)`: bitmask of the event codes a device reports.
const fn eviocgbit(ev: u16, len: usize) -> libc::c_ulong {
    ioc(IOC_READ, 0x20 + ev, len)
}

/// `EVIOCGABS(abs)`: the value range of one absolute axis.
const fn eviocgabs(abs: u16) -> libc::c_ulong {
    ioc(IOC_READ, 0x40 + abs, std::mem::size_of::<libc::input_absinfo>())
}

/// `EVIOCGRAB`: exclusive delivery to this file descriptor.
const EVIOCGRAB: libc::c_ulong = ioc(IOC_WRITE, 0x90, std::mem::size_of::<libc::c_int>());

/// Slots the kernel keeps per device; more than a palm cannot produce.
const MAX_SLOTS: usize = 10;

fn has_bit(bits: &[u8], bit: u16) -> bool {
    let byte = (bit / 8) as usize;
    bits.get(byte)
        .map(|value| value & (1 << (bit % 8)) != 0)
        .unwrap_or(false)
}

/// Opens the touchpad and reports whether it can be read as a multi-touch device.
fn open_touchpad() -> Option<File> {
    for index in 0..32 {
        let path = format!("/dev/input/event{index}");
        let Ok(file) = File::open(&path) else {
            continue;
        };
        let descriptor = file.as_raw_fd();

        let mut events = [0u8; 8];
        let ok = unsafe {
            libc::ioctl(descriptor, eviocgbit(0, events.len()), events.as_mut_ptr())
        };
        if ok < 0 || !has_bit(&events, EV_ABS) {
            continue;
        }

        let mut axes = [0u8; ABS_CNT as usize / 8];
        let ok = unsafe {
            libc::ioctl(descriptor, eviocgbit(EV_ABS, axes.len()), axes.as_mut_ptr())
        };
        if ok < 0 {
            continue;
        }
        if has_bit(&axes, ABS_MT_POSITION_X) && has_bit(&axes, ABS_MT_POSITION_Y) {
            log_line(&format!("touchpad: {path}"));
            return Some(file);
        }
    }
    None
}

fn axis_range(descriptor: libc::c_int, axis: u16) -> (f32, f32) {
    let mut info: libc::input_absinfo = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::ioctl(descriptor, eviocgabs(axis), &mut info) };
    if ok < 0 || info.maximum <= info.minimum {
        return (0.0, 1.0);
    }
    (info.minimum as f32, info.maximum as f32)
}

fn normalize(value: i32, range: (f32, f32)) -> f32 {
    ((value as f32 - range.0) / (range.1 - range.0)).clamp(0.0, 1.0)
}

fn log_line(message: &str) {
    eprintln!("{message}");
}

pub struct Touchpad {
    grab: Arc<File>,
    thread: Option<JoinHandle<()>>,
}

impl Touchpad {
    /// Starts the reader; `active` says when a swipe runs, which is when the
    /// device is grabbed so that scrolling stays with the app.
    pub fn start(sink: Sender<Frame>, active: Arc<AtomicBool>) -> Option<Self> {
        let file = open_touchpad()?;
        let x_range = axis_range(file.as_raw_fd(), ABS_MT_POSITION_X);
        let y_range = axis_range(file.as_raw_fd(), ABS_MT_POSITION_Y);
        log_line(&format!(
            "touchpad: x {:.0}..{:.0}, y {:.0}..{:.0}",
            x_range.0, x_range.1, y_range.0, y_range.1
        ));

        let grab = Arc::new(file);
        let reader = grab.clone();
        let thread = std::thread::Builder::new()
            .name("TrackControl.Evdev".into())
            .spawn(move || read_events(reader, sink, x_range, y_range, active))
            .ok()?;

        Some(Self {
            grab,
            thread: Some(thread),
        })
    }

    pub fn stop(&mut self) {
        let _ = unsafe { libc::ioctl(self.grab.as_raw_fd(), EVIOCGRAB, 0 as libc::c_int) };
        self.thread = None;
        let _ = &self.grab;
    }
}

impl Drop for Touchpad {
    fn drop(&mut self) {
        self.stop();
    }
}

fn read_events(
    file: Arc<File>,
    sink: Sender<Frame>,
    x_range: (f32, f32),
    y_range: (f32, f32),
    active: Arc<AtomicBool>,
) {
    let descriptor = file.as_raw_fd();
    let mut pending = [TouchPoint::new(0.0, 0.0); MAX_SLOTS];
    let mut positions = [None::<(i32, i32)>; MAX_SLOTS];
    let mut slot = 0usize;
    let mut grabbed = false;
    // `input_event` is 24 bytes on 64-bit Linux: timeval, type, code, value.
    let mut buffer = [0u8; 24 * 64];
    let mut reader = &*file;

    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => return,
            Ok(read) => read,
            Err(_) => return,
        };
        for chunk in buffer[..read].chunks_exact(24) {
            let kind = u16::from_ne_bytes([chunk[16], chunk[17]]);
            let code = u16::from_ne_bytes([chunk[18], chunk[19]]);
            let value = i32::from_ne_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]);

            match (kind, code) {
                (EV_ABS, ABS_MT_SLOT) => slot = (value as usize).min(MAX_SLOTS - 1),
                (EV_ABS, ABS_MT_TRACKING_ID) => {
                    if value < 0 {
                        positions[slot] = None;
                    }
                }
                (EV_ABS, ABS_MT_POSITION_X) => {
                    let (_, y) = positions[slot].unwrap_or((0, 0));
                    positions[slot] = Some((value, y));
                }
                (EV_ABS, ABS_MT_POSITION_Y) => {
                    let (x, _) = positions[slot].unwrap_or((0, 0));
                    positions[slot] = Some((x, value));
                }
                (EV_SYN, SYN_REPORT) => {
                    let mut count = 0;
                    for position in positions.iter().flatten() {
                        if count == MAX_SLOTS {
                            break;
                        }
                        pending[count] = TouchPoint::new(
                            normalize(position.0, x_range),
                            normalize(position.1, y_range),
                        );
                        count += 1;
                    }
                    let mut frame = Frame::default();
                    for point in &pending[..count] {
                        frame.push(*point);
                    }
                    let _ = sink.send(frame);

                    // Grab exactly while a gesture runs: the compositor then sees
                    // no scroll until the fingers leave the edge.
                    let wanted = active.load(Ordering::Relaxed);
                    if wanted != grabbed {
                        let value = if wanted { 1 } else { 0 } as libc::c_int;
                        let _ = unsafe { libc::ioctl(descriptor, EVIOCGRAB, value) };
                        grabbed = wanted;
                    }
                }
                _ => {}
            }
        }
    }
}
