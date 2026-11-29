//! Cost of one contact frame: allocations and nanoseconds, measured with a
//! counting allocator.
//!
//! `cargo run --release -p trackcontrol-core --example frame_cost`

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use trackcontrol_core::recognizer::Recognizer;
use trackcontrol_core::types::{Frame, SwipeEvent, TouchPoint};

struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn frame(step: usize) -> Frame {
    // Two fingers hugging the left edge and moving up, which is the path that
    // produces a `Changed` event on every frame.
    let along = 0.2 + (step % 200) as f32 * 0.003;
    let mut frame = Frame::default();
    frame.push(TouchPoint::new(0.03, along));
    frame.push(TouchPoint::new(0.05, along + 0.02));
    frame
}

fn main() {
    const FRAMES: usize = 1_000_000;

    let mut recognizer = Recognizer::default();
    recognizer.set_edge_zone(0.12);
    let mut events = Vec::with_capacity(2);
    let mut produced = 0usize;

    let before = ALLOCATIONS.load(Ordering::Relaxed);
    let start = Instant::now();
    for step in 0..FRAMES {
        let frame = frame(step);
        events.clear();
        recognizer.process_into(frame.points(), &mut events);
        produced += events.len();
    }
    let elapsed = start.elapsed();
    let allocations = ALLOCATIONS.load(Ordering::Relaxed) - before;

    println!(
        "{FRAMES} frames in {:.1} ms: {:.0} ns per frame, {allocations} allocations, {produced} events",
        elapsed.as_secs_f64() * 1000.0,
        elapsed.as_secs_f64() * 1e9 / FRAMES as f64
    );

    // The same frames through the allocating entry point, for comparison.
    let mut recognizer = Recognizer::default();
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    let start = Instant::now();
    let mut produced = 0usize;
    for step in 0..FRAMES {
        let frame = frame(step);
        produced += recognizer.process(frame.points()).len();
    }
    let elapsed = start.elapsed();
    println!(
        "process(): {:.0} ns per frame, {} allocations, {produced} events",
        elapsed.as_secs_f64() * 1e9 / FRAMES as f64,
        ALLOCATIONS.load(Ordering::Relaxed) - before
    );

    let _ = SwipeEvent::Cancelled;
}
