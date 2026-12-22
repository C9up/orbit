//! orbit on a desktop: the same Rust host as on Android (`orbit-host`), its
//! mount operations drawn by vello in a winit window instead of being applied
//! to Android views.
//!
//! One process, two threads, one native library loaded in both. Node's main
//! thread runs the window (macOS allows it nowhere else) in `run_window`,
//! which blocks. The app runs in a worker, where the other functions are
//! called: layout happens there, and orbit-host's state is that thread's.
//! Scrolling, gestures and animations never wait for the worker.

mod paint;
mod scene;
mod text;
mod window;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use napi::bindgen_prelude::*;
use napi::threadsafe_function::ThreadsafeFunctionCallMode;
use napi_derive::napi;
use orbit_host::motion;

use window::Post;

#[napi(object)]
pub struct WindowOptions {
    pub title: String,
    pub width: f64,
    pub height: f64,
    /// Scroll for this many frames, then close and report.
    pub bench_frames: Option<u32>,
    /// Benchmark: do not wait for the screen.
    pub uncapped: Option<bool>,
}

#[napi(object)]
pub struct WindowReport {
    pub code: i32,
    pub adapter: String,
    /// From the call to the first frame showing the app's views, in ms.
    pub first_frame_ms: Option<f64>,
    pub intervals: Vec<f64>,
    pub busy: Vec<f64>,
}

/// Open the window and run it until it closes.
#[napi]
pub fn run_window(options: WindowOptions) -> Result<WindowReport> {
    let called = Instant::now();
    let report = window::run(window::Options {
        title: options.title,
        width: options.width,
        height: options.height,
        bench_frames: options.bench_frames.unwrap_or(0) as usize,
        uncapped: options.uncapped.unwrap_or(false),
    })
    .map_err(Error::from_reason)?;
    Ok(WindowReport {
        code: report.code,
        adapter: report.adapter,
        first_frame_ms: report
            .first_frame
            .map(|at| at.duration_since(called).as_secs_f64() * 1e3),
        intervals: report.intervals,
        busy: report.busy,
    })
}

/// Close the window from the app's thread.
#[napi]
pub fn quit(code: i32) {
    window::post(Post::Quit(code));
}

#[napi]
pub fn set_viewport(width: f64, height: f64) {
    orbit_host::orbit_set_viewport(width as f32, height as f32);
}

static MEASURED: AtomicBool = AtomicBool::new(false);

fn owned(buf: orbit_host::OrbitBuf) -> Vec<u8> {
    // SAFETY: orbit-host filled it from a Vec with these parts, and it is
    // taken back once, here.
    unsafe { Vec::from_raw_parts(buf.ptr, buf.len, buf.cap) }
}

const fn empty() -> orbit_host::OrbitBuf {
    orbit_host::OrbitBuf {
        ptr: std::ptr::NonNull::dangling().as_ptr(),
        len: 0,
        cap: 0,
    }
}

fn json(buf: orbit_host::OrbitBuf) -> Result<String> {
    String::from_utf8(owned(buf)).map_err(|e| Error::from_reason(e.to_string()))
}

/// Apply a JSON batch; returns the host's report, `{"error": …}` included.
#[napi]
pub fn commit(ops: String) -> Result<String> {
    if !MEASURED.swap(true, Ordering::Relaxed) {
        orbit_host::orbit_set_measure(text::measure_c);
    }
    let (mut mount_ops, mut info) = (empty(), empty());
    // SAFETY: a live string, and two buffers to write to.
    unsafe {
        orbit_host::orbit_commit(ops.as_ptr(), ops.len(), &mut mount_ops, &mut info);
    }
    let mount_ops = owned(mount_ops);
    if !mount_ops.is_empty() {
        window::post(Post::Ops(mount_ops));
    }
    json(info)
}

#[napi]
pub fn layout(tags: String) -> Result<String> {
    let mut out = empty();
    // SAFETY: a live string, and a buffer to write to.
    unsafe {
        orbit_host::orbit_layout(tags.as_ptr(), tags.len(), &mut out);
    }
    json(out)
}

#[napi]
pub fn scroll(tag: i32, by: f64, to_end: bool) {
    window::post(Post::Scroll {
        tag,
        by: by as f32,
        to_end,
    });
}

/// tag, type, x, y, data (`OrbitHost.setEventHandler`).
type EventArgs = FnArgs<(i32, String, f64, f64, String)>;

#[napi]
pub fn set_event_handler(handler: Function<'_, EventArgs, ()>) -> Result<()> {
    // It keeps the worker alive as long as the window can send events.
    let handler = handler.build_threadsafe_function().build()?;
    window::listen(Box::new(move |event| {
        handler.call(
            (event.tag, event.kind, event.x, event.y, event.data).into(),
            ThreadsafeFunctionCallMode::NonBlocking,
        );
    }));
    Ok(())
}

fn moved(change: impl FnOnce(&mut motion::Motion)) {
    motion::with(change);
    window::wake();
}

#[napi]
pub fn motion_value(tag: i32, initial: f64) {
    motion::with(|m| m.value(tag, initial));
}

#[napi]
pub fn motion_interpolate(tag: i32, input: i32, from: Vec<f64>, to: Vec<f64>) {
    motion::with(|m| m.interpolation(tag, input, from, to));
}

#[napi]
pub fn motion_set(tag: i32, value: f64) {
    moved(|m| m.set(tag, value));
}

#[napi]
pub fn motion_stop(tag: i32) {
    motion::with(|m| m.stop(tag));
}

#[napi]
pub fn motion_frames(tag: i32, frames: Vec<f64>, to: f64, looping: bool) {
    moved(|m| m.frames(tag, frames, to, looping));
}

#[napi]
pub fn motion_spring(tag: i32, to: f64, stiffness: f64, damping: f64, mass: f64) {
    moved(|m| m.spring(tag, to, stiffness, damping, mass));
}

#[napi]
pub fn motion_dispose(tag: i32) {
    motion::with(|m| m.dispose(tag));
}

#[napi]
pub fn motion_bind(view: i32, prop: u8, node: i32) {
    moved(|m| m.bind(view, prop, node));
}

#[napi]
pub fn motion_bind_scroll(scroll_view: i32, value: i32) {
    moved(|m| m.bind_scroll(scroll_view, value));
}
