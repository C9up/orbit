//! The app's thread: Hermes (js.cpp), and what it asks of the window.

use orbit_host::OrbitBuf;

use crate::images;
use crate::modules;
use crate::text;
use crate::window::{self, Event, Post};

extern "C" {
    fn orbit_js_event(
        tag: i32,
        kind: *const u8,
        kind_len: usize,
        x: f64,
        y: f64,
        data: *const u8,
        data_len: usize,
    );
    fn orbit_js_emit(
        module: i32,
        event: *const u8,
        event_len: usize,
        payload: *const u8,
        payload_len: usize,
    );
    fn orbit_js_settle(call: f64, failed: bool, text: *const u8, len: usize);
    fn orbit_js_frame();
    fn orbit_js_runs(bundle: *const u8, len: usize) -> bool;
    fn orbit_js_run(bundle: *const u8, len: usize, width: f32, height: f32);
}

/// Hermes reads bytecode in place, 8-byte aligned.
fn aligned(bundle: &[u8]) -> &'static [u8] {
    let mut words = vec![0u64; bundle.len().div_ceil(8)];
    // SAFETY: `words` holds at least as many bytes as `bundle`.
    unsafe {
        std::ptr::copy_nonoverlapping(bundle.as_ptr(), words.as_mut_ptr().cast(), bundle.len());
        std::slice::from_raw_parts(Vec::leak(words).as_ptr().cast(), bundle.len())
    }
}

/// Start the app's thread on `bundle`, Hermes bytecode.
pub fn start(bundle: &[u8], width: f32, height: f32) -> Result<(), String> {
    let bundle = aligned(bundle);
    // SAFETY: live, aligned bytes.
    if !unsafe { orbit_js_runs(bundle.as_ptr(), bundle.len()) } {
        return Err("the app is not bytecode of this version of Hermes".to_owned());
    }
    std::thread::Builder::new()
        .name("js".to_owned())
        // What a process's main thread has: deep recursion is JS's to report.
        .stack_size(8 << 20)
        .spawn(move || {
            orbit_host::orbit_set_measure(text::measure_c);
            // SAFETY: aligned bytes that are never freed.
            unsafe { orbit_js_run(bundle.as_ptr(), bundle.len(), width, height) };
            window::post(Post::Quit(1));
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn event(event: &Event) {
    // SAFETY: live strings, copied before it returns.
    unsafe {
        orbit_js_event(
            event.tag,
            event.kind.as_ptr(),
            event.kind.len(),
            event.x,
            event.y,
            event.data.as_ptr(),
            event.data.len(),
        );
    }
}

/// A module's event, its payload as JSON.
pub fn emit(module: i32, event: &str, payload: &str) {
    // SAFETY: live strings, copied before it returns.
    unsafe {
        orbit_js_emit(
            module,
            event.as_ptr(),
            event.len(),
            payload.as_ptr(),
            payload.len(),
        );
    }
}

/// The answer to a `callAsync`: its value or its error, as JSON.
fn settle(call: f64, failed: bool, json: &str) {
    // SAFETY: a live string, copied before it returns.
    unsafe { orbit_js_settle(call, failed, json.as_ptr(), json.len()) }
}

pub fn frame() {
    // SAFETY: callable from any thread.
    unsafe { orbit_js_frame() }
}

#[no_mangle]
extern "C" fn desktop_ops(ops: OrbitBuf) {
    // SAFETY: orbit-host filled it from a Vec with these parts, and js.cpp
    // hands it over once.
    let ops = unsafe { Vec::from_raw_parts(ops.ptr, ops.len, ops.cap) };
    if !ops.is_empty() {
        window::post(Post::Ops(ops));
    }
}

#[no_mangle]
extern "C" fn desktop_scroll_to(tag: i32, y: f32, smooth: bool) {
    window::post(Post::ScrollTo { tag, y, smooth });
}

#[no_mangle]
extern "C" fn desktop_scroll(tag: i32, by: f32, to_end: bool) {
    window::post(Post::Scroll { tag, by, to_end });
}

/// # Safety
/// `name` must point to `len` readable bytes.
#[no_mangle]
unsafe extern "C" fn desktop_cursor(name: *const u8, len: usize) {
    // SAFETY: the caller's contract; js.cpp's string is never null.
    let name = unsafe { std::slice::from_raw_parts(name, len) };
    // What CSS has and no system does shows the usual arrow.
    let icon = std::str::from_utf8(name)
        .ok()
        .filter(|name| !name.is_empty());
    window::post(Post::Cursor(icon.map(|n| n.parse().unwrap_or_default())));
}

#[no_mangle]
extern "C" fn desktop_key_answer(id: i32, prevented: bool) {
    window::post(Post::KeyAnswer { id, prevented });
}

/// # Safety
/// `data` must point to `len` readable bytes.
#[no_mangle]
unsafe extern "C" fn desktop_image_bytes(tag: i32, data: *const u8, len: usize) {
    let data = if len == 0 {
        Vec::new()
    } else {
        // SAFETY: the caller's contract.
        unsafe { std::slice::from_raw_parts(data, len) }.to_vec()
    };
    images::put(tag, data);
}

#[no_mangle]
extern "C" fn desktop_wake() {
    window::wake();
}

#[no_mangle]
extern "C" fn desktop_request_frame() {
    window::request_js_frame();
}

#[no_mangle]
extern "C" fn desktop_listening() {
    window::listen();
}

/// A buffer `orbit_buf_free` takes back.
fn give(text: String) -> OrbitBuf {
    let mut bytes = std::mem::ManuallyDrop::new(text.into_bytes());
    OrbitBuf {
        ptr: bytes.as_mut_ptr(),
        len: bytes.len(),
        cap: bytes.capacity(),
    }
}

/// # Safety
/// `text` must point to `len` readable bytes that outlive the result.
unsafe fn read<'a>(text: *const u8, len: usize) -> std::borrow::Cow<'a, str> {
    // SAFETY: the caller's contract.
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(text, len) })
}

/// # Safety
/// `name` must point to `len` readable bytes, `out` to a buffer to write.
#[no_mangle]
unsafe extern "C" fn desktop_module_describe(
    name: *const u8,
    len: usize,
    out: *mut OrbitBuf,
) -> bool {
    // SAFETY: the caller's contract.
    let description = modules::describe(&unsafe { read(name, len) });
    let found = description.is_some();
    if let Some(description) = description {
        // SAFETY: the caller's contract.
        unsafe { out.write(give(description)) };
    }
    found
}

/// # Safety
/// `args` must point to `len` readable bytes, `out` to a buffer to write.
#[no_mangle]
unsafe extern "C" fn desktop_module_call(
    module: i32,
    method: i32,
    args: *const u8,
    len: usize,
    out: *mut OrbitBuf,
) {
    // SAFETY: the caller's contract.
    let args = unsafe { read(args, len) };
    let result = modules::call(module as usize, method as usize, &args);
    // SAFETY: the caller's contract.
    unsafe { out.write(give(result)) };
}

/// # Safety
/// `args` must point to `len` readable bytes.
#[no_mangle]
unsafe extern "C" fn desktop_module_start(
    module: i32,
    method: i32,
    args: *const u8,
    len: usize,
    call: f64,
) {
    // SAFETY: the caller's contract.
    let args = unsafe { read(args, len) };
    modules::start(
        module as usize,
        method as usize,
        &args,
        Box::new(move |answer| match answer {
            Ok(value) => settle(call, false, &value.to_string()),
            Err(failure) => settle(call, true, &failure.to_string()),
        }),
    );
}

/// `console`: levels 2 and 3 (warn, error) to stderr.
///
/// # Safety
/// `text` must point to `len` readable bytes.
#[no_mangle]
unsafe extern "C" fn desktop_log(level: i32, text: *const u8, len: usize) {
    use std::io::Write;
    // SAFETY: the caller's contract.
    let text = unsafe { read(text, len) };
    // A closed terminal is no reason to stop the app.
    let _ = if level >= 2 {
        writeln!(std::io::stderr(), "{text}")
    } else {
        writeln!(std::io::stdout(), "{text}")
    };
}
