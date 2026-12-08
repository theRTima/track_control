use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use trackcontrol_core::types::{Frame, TouchPoint};

const RESCAN: Duration = Duration::from_secs(2);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MtPoint {
    x: f32,
    y: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MtVector {
    position: MtPoint,
    velocity: MtPoint,
}

// Must match MTTouch in MultitouchSupport: the driver's bytes are read in place.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MtTouch {
    frame: i32,
    timestamp: f64,
    path_index: i32,
    state: u32,
    finger_id: i32,
    hand_id: i32,
    normalized: MtVector,
    z_total: f32,
    reserved0: i32,
    angle: f32,
    major_axis: f32,
    minor_axis: f32,
    absolute: MtVector,
    reserved1: i32,
    reserved2: i32,
    z_density: f32,
}

// MTTouchState 3 and 4: the finger is on the surface.
const TOUCHING: [u32; 2] = [3, 4];

type CreateListFn = unsafe extern "C" fn() -> *const c_void;
type RegisterFn =
    unsafe extern "C" fn(device: *mut c_void, callback: FrameCallback, refcon: *mut c_void);
type StartFn = unsafe extern "C" fn(device: *mut c_void, unknown: i32) -> i32;
type StopFn = unsafe extern "C" fn(device: *mut c_void) -> i32;
type IsBuiltInFn = unsafe extern "C" fn(device: *mut c_void) -> bool;
type IsRunningFn = unsafe extern "C" fn(device: *mut c_void) -> bool;
// MTDeviceGetDeviceID writes the id through the out pointer and returns a status.
type DeviceIdFn = unsafe extern "C" fn(device: *mut c_void, id: *mut u64) -> i32;

// A typed pointer cannot appear in a C-convention callback; cast inside instead.
type FrameCallback = unsafe extern "C" fn(
    device: *mut c_void,
    touches: *mut c_void,
    count: c_int,
    timestamp: f64,
    frame: c_int,
);

static SINK: AtomicPtr<Sender<Frame>> = AtomicPtr::new(null_mut());

extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
    fn CFRetain(value: *const c_void) -> *const c_void;
    fn CFRelease(value: *const c_void);
}

const RTLD_NOW: i32 = 0x2;

#[derive(Clone, Copy)]
pub struct Device {
    pub id: i64,
    pub built_in: bool,
}

enum Replacement {
    New,
    Replaces(*mut c_void),
}

struct Registry {
    devices: Vec<Device>,
    pointers: Vec<*mut c_void>,
    // A device pointer only lives while the array it came from does.
    arrays: Vec<*const c_void>,
    active: *mut c_void,
    last_frame: std::time::Instant,
}

unsafe impl Send for Registry {}

static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();

struct Api {
    create_list: CreateListFn,
    register: RegisterFn,
    start: StartFn,
    stop: StopFn,
    is_built_in: Option<IsBuiltInFn>,
    is_running: Option<IsRunningFn>,
    device_id: Option<DeviceIdFn>,
}

impl Api {
    fn scan(&self) -> usize {
        let list = unsafe { (self.create_list)() };
        if list.is_null() {
            return 0;
        }
        let count = unsafe { CFArrayGetCount(list) };
        let mut added = 0;

        for index in 0..count {
            let pointer = unsafe { CFArrayGetValueAtIndex(list, index) } as *mut c_void;
            if pointer.is_null() {
                continue;
            }
            let mut number: u64 = 0;
            let id = match self.device_id {
                Some(device_id) if unsafe { device_id(pointer, &mut number) } == 0 => {
                    number as i64
                }
                _ => index as i64,
            };
            let built_in = self
                .is_built_in
                .map(|is_built_in| unsafe { is_built_in(pointer) })
                .unwrap_or(true);

            let replaced = match self.lookup(pointer, id) {
                Some(Replacement::New) => None,
                Some(Replacement::Replaces(old)) => Some(old),
                None => continue,
            };
            if let Some(old) = replaced {
                unsafe { (self.stop)(old) };
                self.forget(old);
            }

            unsafe {
                (self.register)(pointer, frame_callback, null_mut());
            }
            let status = unsafe { (self.start)(pointer, 0) };
            if status != 0 {
                log_line(&format!(
                    "multitouch: {id} ({}) did not start: {status}",
                    describe(built_in)
                ));
                continue;
            }
            log_line(&format!(
                "multitouch: {id} ({}) started",
                describe(built_in)
            ));

            unsafe { CFRetain(list) };
            if let Some(shared) = REGISTRY.get() {
                let mut known = shared.lock().unwrap_or_else(|error| error.into_inner());
                known.devices.push(Device { id, built_in });
                known.pointers.push(pointer);
                known.arrays.push(list);
                added += 1;
            }
        }

        unsafe { CFRelease(list) };
        added
    }

    fn lookup(&self, pointer: *mut c_void, id: i64) -> Option<Replacement> {
        let shared = REGISTRY.get()?;
        let known = shared.lock().unwrap_or_else(|error| error.into_inner());
        if known.pointers.contains(&pointer) {
            return None;
        }
        let Some(old) = known.devices.iter().position(|device| device.id == id) else {
            return Some(Replacement::New);
        };
        let running = self
            .is_running
            .map(|is_running| unsafe { is_running(known.pointers[old]) })
            .unwrap_or(false);
        if running {
            None
        } else {
            Some(Replacement::Replaces(known.pointers[old]))
        }
    }

    fn forget(&self, pointer: *mut c_void) {
        let Some(shared) = REGISTRY.get() else {
            return;
        };
        let mut known = shared.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(index) = known.pointers.iter().position(|old| *old == pointer) {
            known.devices.remove(index);
            known.pointers.remove(index);
        }
        if known.active == pointer {
            known.active = null_mut();
        }
    }

    fn stop_all(&self) {
        let Some(shared) = REGISTRY.get() else {
            return;
        };
        let pointers = {
            let mut known = shared.lock().unwrap_or_else(|error| error.into_inner());
            known.active = null_mut();
            std::mem::take(&mut known.pointers)
        };
        for pointer in pointers {
            unsafe { (self.stop)(pointer) };
        }
    }
}

fn describe(built_in: bool) -> &'static str {
    if built_in {
        "built-in"
    } else {
        "external"
    }
}

pub struct Bridge {
    api: Arc<Api>,
    running: Arc<AtomicBool>,
    scanner: Option<JoinHandle<()>>,
}

impl Bridge {
    pub fn start(sink: Sender<Frame>) -> Option<Self> {
        let path = CString::new(
            "/System/Library/PrivateFrameworks/MultitouchSupport.framework/MultitouchSupport",
        )
        .ok()?;
        let handle = unsafe { dlopen(path.as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            log_line("multitouch: framework not available");
            return None;
        }

        let api = Api {
            create_list: unsafe { symbol(handle, "MTDeviceCreateList") }?,
            register: unsafe { symbol(handle, "MTRegisterContactFrameCallbackWithRefcon") }?,
            start: unsafe { symbol(handle, "MTDeviceStart") }?,
            stop: unsafe { symbol(handle, "MTDeviceStop") }?,
            is_built_in: unsafe { symbol(handle, "MTDeviceIsBuiltIn") },
            is_running: unsafe { symbol(handle, "MTDeviceIsRunning") },
            device_id: unsafe { symbol(handle, "MTDeviceGetDeviceID") },
        };
        let _ = REGISTRY.set(Mutex::new(Registry {
            devices: Vec::new(),
            pointers: Vec::new(),
            arrays: Vec::new(),
            active: null_mut(),
            last_frame: std::time::Instant::now(),
        }));

        let sink = Box::into_raw(Box::new(sink));
        SINK.store(sink, Ordering::SeqCst);

        let api = Arc::new(api);
        if api.scan() == 0 {
            log_line("multitouch: no trackpad found");
            let sink = SINK.swap(null_mut(), Ordering::SeqCst);
            if !sink.is_null() {
                drop(unsafe { Box::from_raw(sink) });
            }
            return None;
        }

        let running = Arc::new(AtomicBool::new(true));
        let scanner = {
            let api = Arc::clone(&api);
            let running = Arc::clone(&running);
            std::thread::Builder::new()
                .name("TrackControl.Devices".into())
                .spawn(move || {
                    while running.load(Ordering::SeqCst) {
                        std::thread::sleep(RESCAN);
                        if running.load(Ordering::SeqCst) {
                            api.scan();
                        }
                    }
                })
                .ok()
        };

        Some(Self {
            api,
            running,
            scanner,
        })
    }

    pub fn devices(&self) -> Vec<Device> {
        REGISTRY
            .get()
            .map(|registry| {
                let registry = registry.lock().unwrap_or_else(|error| error.into_inner());
                registry.devices.clone()
            })
            .unwrap_or_default()
    }

    pub fn stop(&mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(scanner) = self.scanner.take() {
            let _ = scanner.join();
        }
        let sink = SINK.swap(null_mut(), Ordering::SeqCst);
        self.api.stop_all();
        if !sink.is_null() {
            drop(unsafe { Box::from_raw(sink) });
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn claim(
    active: &mut *mut c_void,
    last_frame: &mut std::time::Instant,
    device: *mut c_void,
    touching: bool,
    now: std::time::Instant,
) -> bool {
    if !touching {
        if *active != device {
            return false;
        }
        *active = null_mut();
        return true;
    }
    if active.is_null() || now.duration_since(*last_frame).as_secs() >= 1 {
        *active = device;
    }
    if *active != device {
        return false;
    }
    *last_frame = now;
    true
}

unsafe extern "C" fn frame_callback(
    device: *mut c_void,
    touches: *mut c_void,
    count: c_int,
    _timestamp: f64,
    _frame: c_int,
) {
    let mut frame = Frame::default();
    if count > 0 && !touches.is_null() {
        let touches = touches as *const MtTouch;
        for index in 0..count as usize {
            let touch = unsafe { *touches.add(index) };
            if !TOUCHING.contains(&touch.state) {
                continue;
            }
            frame.push(TouchPoint::new(
                touch.normalized.position.x,
                touch.normalized.position.y,
            ));
        }
    }

    if let Some(registry) = REGISTRY.get() {
        let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
        let now = std::time::Instant::now();
        let touching = !frame.points().is_empty();
        let (mut active, mut last_frame) = (registry.active, registry.last_frame);
        let allowed = claim(&mut active, &mut last_frame, device, touching, now);
        registry.active = active;
        registry.last_frame = last_frame;
        if !allowed {
            return;
        }
    }

    let sink = SINK.load(Ordering::SeqCst);
    if !sink.is_null() {
        let sender = unsafe { &*sink };
        let _ = sender.send(frame);
    }
}

unsafe fn symbol<T>(handle: *mut c_void, name: &str) -> Option<T> {
    let name = CString::new(name).ok()?;
    let pointer = unsafe { dlsym(handle, name.as_ptr()) };
    if pointer.is_null() {
        let error = unsafe { dlerror() };
        if !error.is_null() {
            let text = unsafe { CStr::from_ptr(error) }.to_string_lossy();
            log_line(&format!("multitouch: symbol missing: {text}"));
        }
        return None;
    }
    Some(unsafe { std::mem::transmute_copy(&pointer) })
}

fn log_line(message: &str) {
    eprintln!("{message}");
}

#[cfg(test)]
mod tests {
    use super::claim;
    use std::ptr::null_mut;
    use std::time::{Duration, Instant};

    fn device(number: usize) -> *mut std::ffi::c_void {
        number as *mut std::ffi::c_void
    }

    #[test]
    fn the_first_device_to_touch_owns_the_swipe() {
        let (mut active, mut last) = (null_mut(), Instant::now());
        let now = Instant::now();
        assert!(claim(&mut active, &mut last, device(1), true, now));
        assert_eq!(active, device(1));
    }

    #[test]
    fn a_second_trackpad_does_not_take_over_a_running_swipe() {
        let (mut active, mut last) = (null_mut(), Instant::now());
        let now = Instant::now();
        assert!(claim(&mut active, &mut last, device(1), true, now));
        assert!(!claim(&mut active, &mut last, device(2), true, now));
        assert_eq!(active, device(1));
    }

    #[test]
    fn lifting_a_finger_hands_the_swipe_back() {
        let (mut active, mut last) = (null_mut(), Instant::now());
        let now = Instant::now();
        assert!(claim(&mut active, &mut last, device(1), true, now));
        assert!(claim(&mut active, &mut last, device(1), false, now));
        assert!(active.is_null());
        assert!(claim(&mut active, &mut last, device(2), true, now));
    }

    #[test]
    fn a_trackpad_that_goes_quiet_loses_the_swipe() {
        let (mut active, mut last) = (null_mut(), Instant::now());
        let start = Instant::now();
        assert!(claim(&mut active, &mut last, device(1), true, start));
        let later = start + Duration::from_millis(1200);
        assert!(claim(&mut active, &mut last, device(2), true, later));
        assert_eq!(active, device(2));
    }

    #[test]
    fn an_idle_device_ending_a_swipe_is_ignored() {
        let (mut active, mut last) = (null_mut(), Instant::now());
        let now = Instant::now();
        assert!(claim(&mut active, &mut last, device(1), true, now));
        assert!(!claim(&mut active, &mut last, device(2), false, now));
        assert_eq!(active, device(1));
    }
}
