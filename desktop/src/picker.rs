//! `OrbitPicker`: the system's Open and Save As dialogs (js/picker.ts), and
//! the user's files chosen in them. JS reaches a file by the number it got
//! when the user chose it, never by a path: it cannot name another one.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use base64::prelude::{Engine, BASE64_STANDARD};
use rfd::{AsyncFileDialog, FileHandle};
use serde_json::{json, Value};
use winit::window::Window;

use crate::files::{content, failed, info};
use crate::modules::{no_method, Answer, Emit, Failure, Module, Settle};
use crate::opened;
use crate::window::{post, Post};
use crate::worker::Worker;

/// What JS may read at once: a file crosses to it whole.
const MAX_READ: u64 = 256 << 20;

const METHODS: [&str; 6] = ["open", "save", "readText", "readBytes", "write", "info"];

pub struct Picker {
    worker: Worker,
    picked: Arc<Mutex<Picked>>,
    /// A dialog is on screen.
    open: Arc<AtomicBool>,
}

/// The files the user chose since the app started.
#[derive(Default)]
struct Picked {
    last: u64,
    paths: HashMap<u64, PathBuf>,
}

/// Those of the whole app: chosen in a dialog, dropped on the window, or opened
/// with the app.
fn all() -> &'static Arc<Mutex<Picked>> {
    static ALL: OnceLock<Arc<Mutex<Picked>>> = OnceLock::new();
    ALL.get_or_init(Arc::default)
}

/// What JS gets for files the user gave otherwise than in a dialog; folders are left out.
pub fn given(paths: Vec<PathBuf>) -> Value {
    let mut picked = lock(all());
    let files = paths.into_iter().filter(|path| path.is_file());
    Value::Array(files.map(|path| picked.add(path)).collect())
}

fn lock(picked: &Mutex<Picked>) -> MutexGuard<'_, Picked> {
    picked.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Picked {
    /// What JS gets for a chosen file.
    fn add(&mut self, path: PathBuf) -> Value {
        self.last += 1;
        let described = json!({
            "id": self.last,
            "name": name_of(&path),
            "path": path.to_string_lossy(),
            // A file to save to may not be there yet.
            "info": fs::metadata(&path).ok().map(|found| info(&found)),
        });
        self.paths.insert(self.last, path);
        described
    }
}

impl Picker {
    pub fn new(emit: Emit) -> Result<Picker, String> {
        opened::listen(emit);
        no_dialog::watch();
        Ok(Picker {
            worker: Worker::new("orbit-picker").map_err(|e| e.to_string())?,
            picked: all().clone(),
            open: Arc::default(),
        })
    }
}

impl Module for Picker {
    fn methods(&self) -> &'static [&'static str] {
        &["opened"]
    }

    /// The files opened with the app since it last asked.
    fn call(&self, _method: usize, _args: &[Value]) -> Result<Value, String> {
        Ok(given(opened::take()))
    }

    fn promises(&self) -> &'static [&'static str] {
        &METHODS
    }

    fn start(&self, method: usize, args: Vec<Value>, settle: Settle) {
        let method = METHODS.get(method).copied().unwrap_or("");
        if !matches!(method, "open" | "save") {
            let picked = self.picked.clone();
            return self.worker.run(move || run(&picked, method, &args), settle);
        }
        if self.open.swap(true, Ordering::AcqRel) {
            return settle(Err(Failure::new(
                "E_ORBIT_PICKER_BUSY",
                "another dialog is open",
            )));
        }
        post(Post::Dialog(Dialog {
            asked: Asked::read(method == "save", args.first().unwrap_or(&Value::Null)),
            picked: self.picked.clone(),
            open: self.open.clone(),
            settle,
        }));
    }
}

#[derive(Debug, Default, PartialEq)]
struct Asked {
    save: bool,
    multiple: bool,
    title: String,
    name: String,
    /// Names, and the extensions of each.
    filters: Vec<(String, Vec<String>)>,
}

impl Asked {
    fn read(save: bool, options: &Value) -> Asked {
        // The system's dialogs take C strings.
        let clean = |value: &Value| -> String {
            let text = value.as_str().unwrap_or("");
            text.chars().filter(|c| !c.is_control()).collect()
        };
        let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
        let filters = list(&options["filters"]).into_iter().filter_map(|filter| {
            let extensions = list(&filter["extensions"]);
            let extensions: Vec<_> = extensions
                .iter()
                .map(|e| clean(e).trim_start_matches('.').to_owned())
                .filter(|e| !e.is_empty())
                .collect();
            (!extensions.is_empty()).then(|| (clean(&filter["name"]), extensions))
        });
        Asked {
            save,
            multiple: options["multiple"].as_bool().unwrap_or(false),
            title: clean(&options["title"]),
            // A name, not a way to another folder.
            name: clean(&options["name"]).replace(['/', '\\'], "-"),
            filters: filters.collect(),
        }
    }

    /// The file to save to, with the first filter's extension when it has none:
    /// not every dialog adds it. Not over a file that is there, which the user
    /// was not asked about.
    fn target(&self, chosen: PathBuf) -> PathBuf {
        let first = self.filters.first().and_then(|(_, all)| all.first());
        let Some(extension) = first.filter(|e| *e != "*" && chosen.extension().is_none()) else {
            return chosen;
        };
        let full = chosen.with_extension(extension);
        if chosen.exists() || full.exists() {
            chosen
        } else {
            full
        }
    }
}

/// A dialog to show, from the window's thread: macOS allows no other.
pub struct Dialog {
    asked: Asked,
    picked: Arc<Mutex<Picked>>,
    open: Arc<AtomicBool>,
    settle: Settle,
}

impl Dialog {
    /// Above `window`, which goes on drawing. Its answer is waited for on a
    /// thread of its own.
    pub fn show(self, window: Option<&Window>, app: &str) {
        let Dialog {
            asked,
            picked,
            open,
            settle,
        } = self;
        let mut dialog = AsyncFileDialog::new();
        if let Some(window) = window {
            dialog = dialog.set_parent(window);
        }
        if !asked.title.is_empty() {
            dialog = dialog.set_title(&asked.title);
        } else if cfg!(target_os = "linux") {
            // Elsewhere the system has a title of its own.
            dialog = dialog.set_title(app);
        }
        if asked.save && !asked.name.is_empty() {
            dialog = dialog.set_file_name(&asked.name);
        }
        for (name, extensions) in &asked.filters {
            dialog = dialog.add_filter(name, extensions);
        }
        no_dialog::forget();
        let (save, multiple) = (asked.save, asked.multiple);
        let answered = move |chosen: Option<Vec<FileHandle>>| {
            let chosen = chosen.filter(|files| !files.is_empty());
            let answer = match (chosen, no_dialog::why()) {
                (Some(files), _) => {
                    let mut picked = lock(&picked);
                    let paths = files.iter().map(|file| file.path().to_owned());
                    let files =
                        paths.map(|path| picked.add(if save { asked.target(path) } else { path }));
                    Ok(Value::Array(files.collect()))
                }
                (None, Some(why)) => Err(Failure::new("E_ORBIT_PICKER_UNAVAILABLE", why)),
                (None, None) => Ok(Value::Null),
            };
            open.store(false, Ordering::Release);
            settle(answer);
        };
        // Made here, waited for there.
        let chosen: Pin<Box<dyn Future<Output = Option<Vec<FileHandle>>> + Send>> =
            match (save, multiple) {
                (true, _) => {
                    let file = dialog.save_file();
                    Box::pin(async { file.await.map(|file| vec![file]) })
                }
                (_, true) => Box::pin(dialog.pick_files()),
                _ => {
                    let file = dialog.pick_file();
                    Box::pin(async { file.await.map(|file| vec![file]) })
                }
            };
        std::thread::spawn(move || answered(pollster::block_on(chosen)));
    }
}

/// The user's file, by its number.
fn run(picked: &Mutex<Picked>, method: &str, args: &[Value]) -> Answer {
    let id = args.first().and_then(Value::as_u64).unwrap_or(0);
    let path = lock(picked).paths.get(&id).cloned();
    let path = path
        .ok_or_else(|| Failure::new("E_ORBIT_FILES_NOT_FOUND", "not a file chosen by the user"))?;
    let name = name_of(&path);
    let failing = |error: io::Error| failed(&error, &name);
    match method {
        "readText" => String::from_utf8(read(&path, &name)?)
            .map(Value::String)
            .map_err(|_| Failure::new("E_ORBIT_FILES_FAILED", format!("{name}: not UTF-8 text"))),
        "readBytes" => Ok(Value::String(BASE64_STANDARD.encode(read(&path, &name)?))),
        "write" => {
            write(&path, &content(args.get(1))?).map_err(failing)?;
            Ok(Value::Null)
        }
        "info" => match fs::metadata(&path) {
            Ok(found) => Ok(info(&found)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Value::Null),
            Err(error) => Err(failing(error)),
        },
        _ => Err(no_method()),
    }
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

fn read(path: &Path, name: &str) -> Result<Vec<u8>, Failure> {
    let failing = |error: io::Error| failed(&error, name);
    if !fs::metadata(path).map_err(failing)?.is_file() {
        return Err(Failure::new(
            "E_ORBIT_FILES_FAILED",
            format!("{name}: not a file"),
        ));
    }
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(failing)?;
    file.take(MAX_READ + 1)
        .read_to_end(&mut bytes)
        .map_err(failing)?;
    if bytes.len() as u64 > MAX_READ {
        return Err(Failure::new(
            "E_ORBIT_FILES_TOO_LARGE",
            format!("{name}: larger than {} MB", MAX_READ >> 20),
        ));
    }
    Ok(bytes)
}

/// The whole file or none of it, as in files.rs, where the file allows it.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // A link stays one: what it leads to is written.
    let to = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let old = match fs::metadata(&to) {
        Ok(old) => Some(old),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if old.is_some() {
        // A file that must not be written is not replaced either.
        OpenOptions::new().write(true).open(&to)?;
    }
    if old.as_ref().is_none_or(replaceable) {
        if let Some((draft, file)) = draft_beside(&to) {
            let written = fill(file, bytes)
                .and_then(|()| match &old {
                    Some(old) => fs::set_permissions(&draft, old.permissions()),
                    None => Ok(()),
                })
                .and_then(|()| fs::rename(&draft, &to));
            if written.is_err() {
                let _ = fs::remove_file(&draft);
            }
            return written;
        }
    }
    fill(File::create(&to)?, bytes)
}

fn fill(mut file: File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}

/// None in a folder that takes no new file.
fn draft_beside(to: &Path) -> Option<(PathBuf, File)> {
    static DRAFTS: AtomicU32 = AtomicU32::new(0);
    let n = DRAFTS.fetch_add(1, Ordering::Relaxed);
    let draft = to
        .parent()?
        .join(format!(".orbit-{}-{n}.tmp", std::process::id()));
    let file = OpenOptions::new().write(true).create_new(true).open(&draft);
    Some((draft, file.ok()?))
}

/// Whether another file can take its place unnoticed: it has one name, and is
/// the user's own.
#[cfg(unix)]
fn replaceable(old: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: takes nothing, cannot fail.
    let user = unsafe { libc::geteuid() };
    old.is_file() && old.nlink() == 1 && old.uid() == user
}

#[cfg(not(unix))]
fn replaceable(old: &fs::Metadata) -> bool {
    old.is_file()
}

/// Whether the system had no dialog to show. rfd answers as if the user had
/// cancelled, and only logs it.
mod no_dialog {
    use std::sync::{Mutex, PoisonError};

    static WHY: Mutex<Option<String>> = Mutex::new(None);

    struct Log;

    impl log::Log for Log {
        fn enabled(&self, about: &log::Metadata) -> bool {
            about.level() == log::Level::Error && about.target().starts_with("rfd")
        }
        fn log(&self, record: &log::Record) {
            // The portal's failures come first, then zenity is tried.
            let said = record.args().to_string();
            if self.enabled(record.metadata()) && said.contains("zenity") {
                set(Some(format!(
                    "no xdg-desktop-portal answers, and zenity is not there either ({said})"
                )));
            }
        }
        fn flush(&self) {}
    }

    fn set(why: Option<String>) {
        *WHY.lock().unwrap_or_else(PoisonError::into_inner) = why;
    }

    pub fn watch() {
        if log::set_logger(&Log).is_ok() {
            log::set_max_level(log::LevelFilter::Error);
        }
    }

    pub fn forget() {
        set(None);
    }

    pub fn why() -> Option<String> {
        WHY.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let at =
                std::env::temp_dir().join(format!("orbit-picker-{}-{name}", std::process::id()));
            fs::create_dir_all(&at).unwrap();
            Scratch(at)
        }
        fn file(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reaches_chosen_files_only() {
        let s = Scratch::new("chosen");
        let picked = Mutex::new(Picked::default());
        let file = lock(&picked).add(s.file("été.txt", "un"));
        assert_eq!((&file["id"], &file["name"]), (&json!(1), &json!("été.txt")));
        let run = |method: &str, args: Value| run(&picked, method, args.as_array().unwrap());
        assert_eq!(run("readText", json!([1])), Ok(json!("un")));
        run("write", json!([1, { "text": "deux" }])).unwrap();
        assert_eq!(run("readBytes", json!([1])), Ok(json!("ZGV1eA==")));
        assert_eq!(run("info", json!([1])).unwrap()["size"], 4);
        for id in [json!(2), json!("/etc/passwd"), json!(null)] {
            let refused = run("readText", json!([id])).unwrap_err();
            assert_eq!(refused.code, "E_ORBIT_FILES_NOT_FOUND");
        }
        // No draft stays behind.
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_written_file_stays_what_it_was() {
        use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
        let s = Scratch::new("kept");
        let file = s.file("a", "old");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        let link = s.0.join("link");
        symlink(&file, &link).unwrap();
        write(&link, b"new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read(&file).unwrap(), b"new");
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o640);
        // One with two names keeps both.
        let twin = s.0.join("twin");
        fs::hard_link(&file, &twin).unwrap();
        write(&file, b"both").unwrap();
        assert_eq!(fs::read(&twin).unwrap(), b"both");
        // Shorter content leaves nothing of the longer.
        write(&file, b"x").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"x");
    }

    #[test]
    fn options_are_cleaned() {
        let asked = Asked::read(
            true,
            &json!({ "title": "A\0b\n", "name": "../x.txt", "filters": [
                { "name": "Te\0xt", "extensions": [".txt", "", "md"] },
                { "name": "none", "extensions": [] },
            ] }),
        );
        assert_eq!((&*asked.title, &*asked.name), ("Ab", "..-x.txt"));
        let text = ("Text".to_owned(), vec!["txt".to_owned(), "md".to_owned()]);
        assert_eq!(asked.filters, [text]);
        assert_eq!(Asked::read(false, &Value::Null), Asked::default());
    }

    #[test]
    fn the_extension_is_added_unless_it_would_overwrite() {
        let s = Scratch::new("extension");
        let filters = json!({ "filters": [{ "name": "Text", "extensions": ["txt"] }] });
        let asked = Asked::read(true, &filters);
        assert_eq!(asked.target(s.0.join("new")), s.0.join("new.txt"));
        assert_eq!(asked.target(s.0.join("new.md")), s.0.join("new.md"));
        s.file("there.txt", "");
        assert_eq!(asked.target(s.0.join("there")), s.0.join("there"));
        let any = Asked::read(true, &Value::Null);
        assert_eq!(any.target(s.0.join("new")), s.0.join("new"));
    }
}
