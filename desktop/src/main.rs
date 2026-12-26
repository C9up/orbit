//! orbit on a desktop: the same Rust host as on Android (`orbit-host`), its
//! mount operations drawn by vello in a winit window instead of being applied
//! to Android views.
//!
//! One process, two threads. The main thread runs the window (macOS allows it
//! nowhere else). The app's JS runs in Hermes on its own thread: layout
//! happens there, and orbit-host's state is that thread's. Scrolling,
//! gestures and animations never wait for it.

// On Windows, no console opens beside the window.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
// Some is there for features that the app was built without.
#![cfg_attr(not(feature = "full"), allow(dead_code, unused_imports))]

mod access;
mod assets;
#[cfg(feature = "atlas")]
mod atlas;
mod clipboard;
#[cfg(feature = "chronos")]
mod engines;
mod field;
mod files;
mod finish;
mod folders;
mod gradient;
mod images;
#[cfg(feature = "single-instance")]
mod instance;
mod js;
mod keyboard;
mod links;
#[cfg(feature = "login")]
mod login;
#[cfg(target_os = "macos")]
mod macmenu;
#[cfg(target_os = "macos")]
mod macopen;
mod memory;
mod menu;
mod menubar;
mod modules;
#[cfg(feature = "notifications")]
mod notify;
mod opened;
mod paint;
mod pasted;
#[cfg_attr(not(feature = "picker"), path = "off/picker.rs")]
mod picker;
mod place;
mod pointer;
mod room;
mod scene;
#[cfg(feature = "secure-store")]
mod secure_store;
mod selection;
#[cfg_attr(not(feature = "spellcheck"), path = "off/spell.rs")]
mod spell;
mod splash;
#[cfg(feature = "sqlite")]
mod sqlite;
#[cfg(any(target_os = "macos", all(windows, feature = "tray")))]
mod sysmenu;
mod text;
#[cfg_attr(not(feature = "tray"), path = "off/tray.rs")]
mod tray;
#[cfg(feature = "updates")]
mod updates;
#[cfg(feature = "vault")]
mod vault;
#[cfg_attr(not(feature = "network"), path = "off/web.rs")]
mod web;
mod window;
mod windows;
mod worker;

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The app built into the executable (`ORBIT_APP`, see build.rs).
#[cfg(orbit_app)]
const APP: Option<&[u8]> = Some(include_bytes!(env!("ORBIT_APP")));
#[cfg(not(orbit_app))]
const APP: Option<&[u8]> = None;

/// The built-in app's id, which names its folders (folders.rs).
const APP_ID: Option<&str> = option_env!("ORBIT_APP_ID");

/// The built-in app's name and the size of its window.
const APP_NAME: Option<&str> = option_env!("ORBIT_APP_NAME");
/// "0": without the system's title bar and borders.
const APP_FRAME: Option<&str> = option_env!("ORBIT_APP_FRAME");
const APP_WIDTH: Option<&str> = option_env!("ORBIT_APP_WIDTH");
const APP_HEIGHT: Option<&str> = option_env!("ORBIT_APP_HEIGHT");

const USAGE: &str = "usage: orbit-desktop [app.hbc] [file…] [--id=com.example.app] [--assets=DIR] [--title=T] [--width=420] [--height=760] [--bench=600] [--uncapped] [--hidden] [--no-frame]";

struct Args {
    /// Run this bytecode instead of the app built in.
    app: Option<String>,
    id: Option<String>,
    /// The user's, to open with the app.
    files: Vec<PathBuf>,
    /// Where the app's assets are, instead of in the executable.
    assets: Option<PathBuf>,
    /// A size is asked for: not the one the user left.
    sized: bool,
    window: window::Options,
}

fn parse(args: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let size = |built: Option<&str>, usual| built.and_then(|s| s.parse().ok()).unwrap_or(usual);
    let mut parsed = Args {
        app: None,
        id: None,
        files: Vec::new(),
        assets: None,
        sized: false,
        window: window::Options {
            title: APP_NAME.unwrap_or("orbit").to_owned(),
            width: size(APP_WIDTH, 420.0),
            height: size(APP_HEIGHT, 760.0),
            place: None,
            bench_frames: 0,
            uncapped: false,
            hidden: false,
            frame: APP_FRAME != Some("0"),
        },
    };
    for arg in args {
        let option = arg.to_str().filter(|arg| arg.starts_with("--"));
        let Some(arg) = option.map(str::to_owned) else {
            // Another app than the one built in, or a file to open with it.
            match arg.to_str() {
                Some(app) if app.ends_with(".hbc") && parsed.app.is_none() => {
                    parsed.app = Some(app.to_owned());
                }
                _ => parsed.files.push(opened::from_arg(arg)),
            }
            continue;
        };
        let (name, value) = arg.split_once('=').unwrap_or((&arg, ""));
        let bad = || format!("{arg}?\n{USAGE}");
        let window = &mut parsed.window;
        match name {
            "--id" if folders::is_id(value) => parsed.id = Some(value.to_owned()),
            "--assets" if !value.is_empty() => parsed.assets = Some(value.into()),
            "--title" => window.title = value.to_owned(),
            "--width" | "--height" => {
                let side = value.parse().map_err(|_| bad())?;
                if name == "--width" {
                    window.width = side;
                } else {
                    window.height = side;
                }
                parsed.sized = true;
            }
            "--bench" => window.bench_frames = value.parse().map_err(|_| bad())?,
            "--uncapped" => window.uncapped = true,
            "--hidden" => window.hidden = true,
            "--no-frame" => window.frame = false,
            _ => return Err(bad()),
        }
    }
    Ok(parsed)
}

fn run(started: Instant) -> Result<i32, String> {
    let mut args = parse(std::env::args_os().skip(1))?;
    // Another app's bytecode does not get the built-in one's folders.
    let own = APP_ID.filter(|_| args.app.is_none()).map(str::to_owned);
    if let Some(id) = args.id.clone().or(own) {
        folders::set_id(id);
    }
    // The bench measures the same window each time, next to another app.
    let benching = args.window.bench_frames > 0;
    if APP.is_some() && args.app.is_none() && !benching {
        #[cfg(feature = "single-instance")]
        if !instance::enter(&args.files, args.window.hidden) {
            return Ok(0);
        }
        #[cfg(feature = "login")]
        login::start(folders::program());
    }
    opened::add(std::mem::take(&mut args.files));
    if !benching && !args.sized {
        args.window.place = place::of(place::MAIN);
    }
    if let Some(place) = args.window.place {
        (args.window.width, args.window.height) = place.size;
    }
    if let Some(folder) = args.assets.clone() {
        assets::set_folder(folder);
    }
    let (width, height) = (args.window.width as f32, args.window.height as f32);
    match (&args.app, APP) {
        (Some(path), _) => {
            let app = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
            js::start(&app, width, height)?;
        }
        (None, Some(app)) => js::start(app, width, height)?,
        (None, None) => return Err(USAGE.to_owned()),
    }
    let report = window::run(args.window);
    #[cfg(feature = "single-instance")]
    instance::leaving();
    let report = report.map_err(|e| format!("the window failed: {e}"))?;
    // What the app asked to keep is kept, even asked right before closing.
    worker::finish(Duration::from_secs(5));
    if benching && report.code == 0 {
        println!("{:#}", result(&report, started));
    }
    Ok(report.code)
}

fn result(report: &window::Report, started: Instant) -> serde_json::Value {
    serde_json::json!({
        "adapter": report.adapter,
        "frames": report.intervals.len(),
        "launchToFirstFrameMs": report
            .first_frame
            .map(|at| at.duration_since(started).as_millis() as u64),
        "frameMs": spread(&report.intervals),
        "windowThreadMs": spread(&report.busy),
        "processes": 1,
        "rssMb": report.memory.0,
        "pssMb": report.memory.1,
    })
}

fn spread(samples: &[f64]) -> serde_json::Value {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = |q: f64| {
        let index = (q * sorted.len().saturating_sub(1) as f64) as usize;
        let ms = sorted.get(index).copied().unwrap_or(0.0);
        (ms * 100.0).round() / 100.0
    };
    serde_json::json!({ "p50": at(0.5), "p95": at(0.95), "p99": at(0.99), "max": at(1.0) })
}

/// glibc raises by itself the size from which a block is given back to the
/// system once freed, up to 32 MB: an image decoded once would stay for good.
/// Set, it stays as it is.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_memory_back() {
    // SAFETY: called before any other thread starts.
    unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20) };
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
const fn give_memory_back() {}

/// What is printed still shows in the terminal the app is run from.
#[cfg(windows)]
fn join_terminal() {
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process: u32) -> i32;
    }
    // SAFETY: it takes no pointer, and fails when there is no terminal.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

#[cfg(not(windows))]
const fn join_terminal() {}

fn main() {
    let started = Instant::now();
    join_terminal();
    give_memory_back();
    let code = run(started).unwrap_or_else(|error| {
        eprintln!("{error}");
        1
    });
    pasted::forget();
    #[cfg(feature = "notifications")]
    notify::leave();
    // An update opens the app again.
    #[cfg(feature = "single-instance")]
    instance::left();
    #[cfg(feature = "updates")]
    updates::install();
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, String> {
        parse(list.iter().map(OsString::from))
    }

    #[test]
    fn reads_the_app_and_the_options() {
        let parsed = args(&[
            "app.hbc",
            "--id=com.example.app",
            "--title=a=b",
            "--bench=60",
            "--uncapped",
            "--hidden",
        ])
        .unwrap();
        assert_eq!(parsed.app.as_deref(), Some("app.hbc"));
        assert_eq!(parsed.id.as_deref(), Some("com.example.app"));
        assert_eq!(parsed.window.title, "a=b");
        assert_eq!(parsed.window.bench_frames, 60);
        assert!(parsed.window.uncapped && parsed.window.hidden);
    }

    #[test]
    fn what_is_no_app_is_a_file_to_open() {
        let parsed = args(&["app.hbc", "a.txt", "-b.hbc"]).unwrap();
        assert_eq!(parsed.app.as_deref(), Some("app.hbc"));
        let here = std::env::current_dir().unwrap();
        assert_eq!(parsed.files, [here.join("a.txt"), here.join("-b.hbc")]);
        assert_eq!(args(&["a.txt"]).unwrap().app, None);
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        assert!(args(&["--bensh=60"]).is_err());
        assert!(args(&["--bench=many"]).is_err());
        assert!(args(&["--id=../elsewhere"]).is_err());
    }

    #[test]
    fn spreads_samples_by_rank() {
        let samples: Vec<f64> = (1..=101).rev().map(f64::from).collect();
        let spread = spread(&samples);
        assert_eq!(spread["p50"], 51.0);
        assert_eq!(spread["p99"], 100.0);
        assert_eq!(spread["max"], 101.0);
    }

    #[test]
    fn refuses_a_bundle_that_is_not_bytecode() {
        assert!(js::start(b"console.log('source, not bytecode')", 1.0, 1.0).is_err());
        assert!(js::start(b"", 1.0, 1.0).is_err());
    }
}
