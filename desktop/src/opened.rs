//! The user's files opened with the app: double-clicked, or given on its
//! command line. They wait here until the app asks for them (js/picker.ts), and
//! go from a second launch to the one that runs (instance.rs) by a file.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use reqwest::Url;

use crate::modules::Emit;

static WAITING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static EMIT: OnceLock<Emit> = OnceLock::new();

/// One left longer ago than that was asked of an app that crashed.
const FRESH: Duration = Duration::from_secs(60);

fn waiting() -> MutexGuard<'static, Vec<PathBuf>> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn listen(emit: Emit) {
    let _ = EMIT.set(emit);
}

pub fn add(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    waiting().extend(paths);
    if let Some(emit) = EMIT.get() {
        emit("opened", serde_json::Value::Null);
    }
}

pub fn take() -> Vec<PathBuf> {
    std::mem::take(&mut waiting())
}

/// A file as a command line gives it: a path, from where the command is run,
/// or its `file:` address.
pub fn from_arg(arg: OsString) -> PathBuf {
    let address = arg.to_str().filter(|arg| arg.starts_with("file:"));
    let path = address
        .and_then(|address| Url::parse(address).ok()?.to_file_path().ok())
        .unwrap_or_else(|| arg.into());
    std::path::absolute(&path).unwrap_or(path)
}

fn asking(folder: &Path) -> PathBuf {
    folder.join(format!("open-{}.json", std::process::id()))
}

/// Leave these for the app that runs. One whose name is not Unicode is lost.
pub fn ask(folder: &Path, paths: &[PathBuf]) -> std::io::Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let names: Vec<_> = paths.iter().filter_map(|path| path.to_str()).collect();
    let file = asking(folder);
    // Seen whole, or not at all.
    let draft = file.with_extension("new");
    std::fs::write(&draft, serde_json::json!(names).to_string())?;
    std::fs::rename(draft, file)
}

/// It did not answer: this one opens them itself.
pub fn unask(folder: &Path) {
    let _ = std::fs::remove_file(asking(folder));
}

/// What other launches left.
pub fn asked(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("open-") && name.ends_with(".json")) {
            continue;
        }
        let made = entry.metadata().and_then(|found| found.modified()).ok();
        let old = made
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|ago| ago > FRESH);
        let read = std::fs::read(entry.path()).ok();
        // Who removes it opens them.
        if std::fs::remove_file(entry.path()).is_err() || old {
            continue;
        }
        let names = read.and_then(|read| serde_json::from_slice::<Vec<PathBuf>>(&read).ok());
        paths.extend(names.unwrap_or_default());
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_launch_s_files_are_opened_once() {
        let folder = std::env::temp_dir().join(format!("orbit-opened-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let files = [folder.join("été 1.txt"), folder.join("b.txt")];
        ask(&folder, &[]).unwrap();
        assert!(asked(&folder).is_empty());
        ask(&folder, &files).unwrap();
        assert_eq!(asked(&folder), files);
        assert!(asked(&folder).is_empty());
        ask(&folder, &files).unwrap();
        unask(&folder);
        assert!(asked(&folder).is_empty());
        // One that asked before a crash long ago, and what is no request.
        ask(&folder, &files).unwrap();
        let long_ago = std::time::SystemTime::now() - 2 * FRESH;
        let file = std::fs::File::options().append(true).open(asking(&folder));
        file.unwrap().set_modified(long_ago).unwrap();
        std::fs::write(folder.join("open-1.json"), "{").unwrap();
        assert!(asked(&folder).is_empty());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_is_a_path_or_an_address() {
        let here = std::env::current_dir().unwrap();
        assert_eq!(from_arg("a b.txt".into()), here.join("a b.txt"));
        let there = here.join("été 1.txt");
        let address = Url::from_file_path(&there).unwrap();
        assert_eq!(from_arg(address.as_str().into()), there);
    }
}
