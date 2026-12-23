//! The desktop demo in a webview: same component, same window size, same
//! scroll as orbit's `--bench`, and the memory of every process it takes.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Instant;

use sysinfo::{Pid, ProcessesToUpdate, System};
use tauri::{AppHandle, State, WebviewUrl, WebviewWindowBuilder};

struct Bench {
    started: Instant,
    /// The processes already there at launch.
    before: HashSet<Pid>,
    frames: u32,
    first_frame_ms: Mutex<Option<u128>>,
}

#[tauri::command]
fn bench_frames(bench: State<'_, Bench>) -> u32 {
    bench.frames
}

#[tauri::command]
fn first_frame(bench: State<'_, Bench>) {
    if let Ok(mut at) = bench.first_frame_ms.lock() {
        at.get_or_insert(bench.started.elapsed().as_millis());
    }
}

#[tauri::command]
fn report(
    app: AppHandle,
    bench: State<'_, Bench>,
    frame_ms: serde_json::Value,
    frames: u32,
) -> Result<(), String> {
    let ours = processes(&bench.before)?;
    let rss: u64 = ours.iter().map(|(_, rss)| rss).sum();
    let result = serde_json::json!({
        "adapter": "webview",
        "frames": frames,
        "launchToFirstFrameMs": bench.first_frame_ms.lock().ok().and_then(|at| at.map(|ms| ms as u64)),
        "frameMs": frame_ms,
        "processes": ours.len(),
        "rssMb": rss / 1_000_000,
        "pssMb": pss_mb(&ours),
    });
    println!("{result:#}");
    app.exit(0);
    Ok(())
}

fn snapshot() -> Result<System, String> {
    let mut system = System::new().map_err(|e| e.to_string())?;
    system.refresh_processes(ProcessesToUpdate::All, true);
    Ok(system)
}

/// This process, those it started, and on macOS WebKit's, which launchd
/// starts for it: any of WebKit's that came since the launch. Close other
/// apps that could open a page meanwhile.
fn processes(before: &HashSet<Pid>) -> Result<Vec<(Pid, u64)>, String> {
    let system = snapshot()?;
    let me = Pid::from_u32(std::process::id());
    let ours = system
        .processes()
        .iter()
        // On Linux threads are listed too, each with its process's memory.
        .filter(|(_, process)| process.thread_kind().is_none())
        .filter(|(pid, process)| {
            let webkit = cfg!(target_os = "macos")
                && !before.contains(pid)
                && process
                    .name()
                    .to_string_lossy()
                    .starts_with("com.apple.WebKit");
            webkit || descends(&system, **pid, me)
        })
        .map(|(pid, process)| (*pid, process.memory()))
        .collect();
    Ok(ours)
}

fn descends(system: &System, pid: Pid, from: Pid) -> bool {
    let mut at = Some(pid);
    // Bounded: a reused pid could close a loop.
    for _ in 0..64 {
        match at {
            Some(pid) if pid == from => return true,
            Some(pid) => at = system.process(pid).and_then(|p| p.parent()),
            None => return false,
        }
    }
    false
}

/// Linux: shared pages divided among the processes that share them, where
/// summed RSS counts them once each.
fn pss_mb(processes: &[(Pid, u64)]) -> Option<u64> {
    let mut kb = 0;
    for (pid, _) in processes {
        let rollup = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
        let line = rollup.lines().find(|line| line.starts_with("Pss:"))?;
        kb += line.split_whitespace().nth(1)?.parse::<u64>().ok()?;
    }
    Some(kb * 1024 / 1_000_000)
}

fn main() {
    let started = Instant::now();
    let frames = std::env::args()
        .find_map(|arg| arg.strip_prefix("--bench=")?.parse().ok())
        .unwrap_or(0);
    let bench = Bench {
        started,
        before: if cfg!(target_os = "macos") {
            snapshot().map_or_else(
                |_| HashSet::new(),
                |s| s.processes().keys().copied().collect(),
            )
        } else {
            HashSet::new()
        },
        frames,
        first_frame_ms: Mutex::new(None),
    };
    let run = tauri::Builder::default()
        .manage(bench)
        .invoke_handler(tauri::generate_handler![bench_frames, first_frame, report])
        .setup(|app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("orbit webview")
                .inner_size(420.0, 760.0)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!());
    if let Err(error) = run {
        eprintln!("the window failed: {error}");
        std::process::exit(1);
    }
}
