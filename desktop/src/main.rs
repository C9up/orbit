//! orbit on a desktop: the same Rust host as on Android (`orbit-host`), its
//! mount operations drawn by vello in a winit window instead of being applied
//! to Android views.
//!
//! One process, two threads. The main thread runs the window (macOS allows it
//! nowhere else). The app's JS runs in Hermes on its own thread: layout
//! happens there, and orbit-host's state is that thread's. Scrolling,
//! gestures and animations never wait for it.

mod field;
mod js;
mod modules;
mod paint;
mod scene;
mod text;
mod web;
mod window;

use std::time::Instant;

/// The app built into the executable (`ORBIT_APP`, see build.rs).
#[cfg(orbit_app)]
const APP: Option<&[u8]> = Some(include_bytes!(env!("ORBIT_APP")));
#[cfg(not(orbit_app))]
const APP: Option<&[u8]> = None;

const USAGE: &str = "usage: orbit-desktop [app.hbc] [--title=T] [--width=420] [--height=760] [--bench=600] [--uncapped]";

struct Args {
    /// Run this bytecode instead of the app built in.
    app: Option<String>,
    window: window::Options,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args {
        app: None,
        window: window::Options {
            title: "orbit".to_owned(),
            width: 420.0,
            height: 760.0,
            bench_frames: 0,
            uncapped: false,
        },
    };
    for arg in args {
        let (name, value) = arg.split_once('=').unwrap_or((&arg, ""));
        let bad = || format!("{arg}?\n{USAGE}");
        let window = &mut parsed.window;
        match name {
            "--title" => window.title = value.to_owned(),
            "--width" => window.width = value.parse().map_err(|_| bad())?,
            "--height" => window.height = value.parse().map_err(|_| bad())?,
            "--bench" => window.bench_frames = value.parse().map_err(|_| bad())?,
            "--uncapped" => window.uncapped = true,
            _ if !arg.starts_with('-') && parsed.app.is_none() => parsed.app = Some(arg),
            _ => return Err(bad()),
        }
    }
    Ok(parsed)
}

fn run(started: Instant) -> Result<i32, String> {
    let args = parse(std::env::args().skip(1))?;
    let (width, height) = (args.window.width as f32, args.window.height as f32);
    match (&args.app, APP) {
        (Some(path), _) => {
            let app = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
            js::start(&app, width, height)?;
        }
        (None, Some(app)) => js::start(app, width, height)?,
        (None, None) => return Err(USAGE.to_owned()),
    }
    let benching = args.window.bench_frames > 0;
    let report = window::run(args.window).map_err(|e| format!("the window failed: {e}"))?;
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
        "rssMb": rss_mb(),
        "pssMb": pss_mb(),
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

fn rss_mb() -> Option<u64> {
    use sysinfo::{Pid, ProcessesToUpdate, System};
    let me = Pid::from_u32(std::process::id());
    let mut system = System::new().ok()?;
    system.refresh_processes(ProcessesToUpdate::Some(&[me]), true);
    Some(system.process(me)?.memory() / 1_000_000)
}

/// Linux: shared pages divided among the processes that share them.
fn pss_mb() -> Option<u64> {
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").ok()?;
    let line = rollup.lines().find(|line| line.starts_with("Pss:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024 / 1_000_000)
}

fn main() {
    let started = Instant::now();
    let code = run(started).unwrap_or_else(|error| {
        eprintln!("{error}");
        1
    });
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, String> {
        parse(list.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn reads_the_app_and_the_options() {
        let parsed = args(&["app.hbc", "--title=a=b", "--bench=60", "--uncapped"]).unwrap();
        assert_eq!(parsed.app.as_deref(), Some("app.hbc"));
        assert_eq!(parsed.window.title, "a=b");
        assert_eq!(parsed.window.bench_frames, 60);
        assert!(parsed.window.uncapped);
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        assert!(args(&["--bensh=60"]).is_err());
        assert!(args(&["--bench=many"]).is_err());
        assert!(args(&["one.hbc", "two.hbc"]).is_err());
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
