//! `OrbitFiles`: the app's own files (js/files.ts), under its data folder and
//! its cache folder. Paths are relative to those and cannot leave them.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::prelude::{Engine, BASE64_STANDARD};
use serde_json::{json, Value};

use crate::folders;
use crate::modules::{no_method, Answer, Failure, Module, Settle};
use crate::worker::Worker;

/// One thread: a read asked after a write sees what was written.
pub struct Files(Worker);

impl Files {
    pub fn new() -> Result<Files, String> {
        Worker::new("orbit-files")
            .map(Files)
            .map_err(|e| e.to_string())
    }
}

const METHODS: [&str; 9] = [
    "readText",
    "readBytes",
    "write",
    "append",
    "list",
    "info",
    "remove",
    "rename",
    "makeDirectory",
];

impl Module for Files {
    /// `path(root, path)`: where it is on the disk.
    fn methods(&self) -> &'static [&'static str] {
        &["path"]
    }

    fn call(&self, _method: usize, args: &[Value]) -> Result<Value, String> {
        Root::named(args.first().and_then(Value::as_str))
            .and_then(|root| root.entry(text(args, 1)))
            .map(|path| json!(path.to_string_lossy()))
            .map_err(|failure| failure.to_string())
    }

    fn promises(&self) -> &'static [&'static str] {
        &METHODS
    }

    /// Every method takes a root's name, then a path in it.
    fn start(&self, method: usize, args: Vec<Value>, settle: Settle) {
        self.0.run(
            move || {
                let root = Root::named(args.first().and_then(Value::as_str))?;
                root.run(METHODS.get(method).copied().unwrap_or(""), &args[1..])
            },
            settle,
        );
    }
}

pub struct Root {
    /// What the app sees.
    pub files: PathBuf,
    /// Where a file is written before it takes its place in `files`: beside
    /// it, so that it moves at once, and out of the app's sight.
    pub drafts: PathBuf,
}

pub fn failed(error: &std::io::Error, path: &str) -> Failure {
    let code = match error.kind() {
        ErrorKind::NotFound => "E_ORBIT_FILES_NOT_FOUND",
        _ => "E_ORBIT_FILES_FAILED",
    };
    Failure::new(code, format!("{path}: {error}"))
}

fn text(args: &[Value], at: usize) -> &str {
    args.get(at).and_then(Value::as_str).unwrap_or("")
}

/// A file's new content: `{text}` or `{base64}`.
pub fn content(value: Option<&Value>) -> Result<Vec<u8>, Failure> {
    let part = |key: &str| value.and_then(|value| value[key].as_str());
    if let Some(text) = part("text") {
        return Ok(text.as_bytes().to_vec());
    }
    part("base64")
        .and_then(|base64| BASE64_STANDARD.decode(base64).ok())
        .ok_or_else(|| Failure::new("E_ORBIT_FILES_FAILED", "neither text nor bytes"))
}

impl Root {
    fn named(name: Option<&str>) -> Result<Root, Failure> {
        let (files, drafts) = match name {
            Some("data") => (folders::data("files")?, folders::data("drafts")?),
            Some("cache") => (folders::cache("cache")?, folders::cache("drafts")?),
            _ => return Err(Failure::new("E_ORBIT_FILES_FAILED", "no such root")),
        };
        Ok(Root { files, drafts })
    }

    /// `path` in this root; "" is the root itself.
    fn resolve(&self, path: &str) -> Result<PathBuf, Failure> {
        if path.is_empty() {
            return Ok(self.files.clone());
        }
        if !path.split('/').all(folders::is_name) {
            return Err(Failure::new(
                "E_ORBIT_FILES_INVALID_PATH",
                format!("{path:?} is not a path every system takes: names joined by /, no . or .."),
            ));
        }
        Ok(path
            .split('/')
            .fold(self.files.clone(), |at, name| at.join(name)))
    }

    /// `resolve`, for what the root itself must not suffer.
    fn entry(&self, path: &str) -> Result<PathBuf, Failure> {
        if path.is_empty() {
            return Err(Failure::new("E_ORBIT_FILES_INVALID_PATH", "no path"));
        }
        self.resolve(path)
    }

    fn run(&self, method: &str, args: &[Value]) -> Answer {
        let path = text(args, 0);
        let failing = |error: std::io::Error| failed(&error, path);
        match method {
            "readText" => {
                let bytes = fs::read(self.entry(path)?).map_err(failing)?;
                String::from_utf8(bytes).map(Value::String).map_err(|_| {
                    Failure::new("E_ORBIT_FILES_FAILED", format!("{path}: not UTF-8 text"))
                })
            }
            "readBytes" => {
                let bytes = fs::read(self.entry(path)?).map_err(failing)?;
                Ok(Value::String(BASE64_STANDARD.encode(bytes)))
            }
            "write" => {
                let (to, bytes) = (self.entry(path)?, content(args.get(1))?);
                self.write(&to, &bytes).map_err(failing)?;
                Ok(Value::Null)
            }
            "append" => {
                let (to, bytes) = (self.entry(path)?, content(args.get(1))?);
                make_parent(&to).map_err(failing)?;
                let file = fs::OpenOptions::new().append(true).create(true).open(to);
                file.and_then(|mut file| file.write_all(&bytes))
                    .map_err(failing)?;
                Ok(Value::Null)
            }
            "list" => self.list(path),
            "info" => match fs::metadata(self.resolve(path)?) {
                Ok(found) => Ok(info(&found)),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(Value::Null),
                Err(error) => Err(failing(error)),
            },
            "remove" => {
                let (at, recursive) = (self.entry(path)?, args.get(1) == Some(&json!(true)));
                match remove(&at, recursive) {
                    Err(error) if error.kind() != ErrorKind::NotFound => Err(failing(error)),
                    _ => Ok(Value::Null),
                }
            }
            "rename" => {
                let to = self.entry(text(args, 1))?;
                let from = self.entry(path)?;
                fs::symlink_metadata(&from).map_err(failing)?;
                make_parent(&to).map_err(failing)?;
                fs::rename(from, to).map_err(failing)?;
                Ok(Value::Null)
            }
            "makeDirectory" => {
                folders::make(&self.entry(path)?).map_err(failing)?;
                Ok(Value::Null)
            }
            _ => Err(no_method()),
        }
    }

    /// The whole file or none of it: a crash midway leaves the old one.
    pub fn write(&self, to: &Path, bytes: &[u8]) -> std::io::Result<()> {
        static DRAFTS: AtomicU32 = AtomicU32::new(0);
        let n = DRAFTS.fetch_add(1, Ordering::Relaxed);
        if n == 0 {
            self.forget_old_drafts();
        }
        make_parent(to)?;
        folders::make(&self.drafts)?;
        let draft = self.drafts.join(format!("{}-{n}", std::process::id()));
        let written = File::create(&draft)
            .and_then(|mut file| {
                file.write_all(bytes)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&draft, to));
        if written.is_err() {
            let _ = fs::remove_file(&draft);
        }
        written
    }

    /// What a crash left. A recent one may be another window's, at work.
    fn forget_old_drafts(&self) {
        const OLD: Duration = Duration::from_secs(24 * 3600);
        for draft in fs::read_dir(&self.drafts).into_iter().flatten().flatten() {
            let written = draft.metadata().and_then(|draft| draft.modified());
            if written.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > OLD)) {
                let _ = fs::remove_file(draft.path());
            }
        }
    }

    fn list(&self, path: &str) -> Answer {
        let entries = match fs::read_dir(self.resolve(path)?) {
            // Nothing was written yet.
            Err(error) if path.is_empty() && error.kind() == ErrorKind::NotFound => {
                return Ok(json!([]))
            }
            entries => entries.map_err(|error| failed(&error, path))?,
        };
        let mut listed = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| failed(&error, path))?;
            // One that is gone since, or that the app could not name back.
            let (Ok(found), Ok(name)) =
                (fs::metadata(entry.path()), entry.file_name().into_string())
            else {
                continue;
            };
            let mut described = info(&found);
            described["name"] = Value::String(name);
            listed.push(described);
        }
        listed.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(Value::Array(listed))
    }
}

fn make_parent(path: &Path) -> std::io::Result<()> {
    path.parent().map_or(Ok(()), folders::make)
}

fn remove(at: &Path, recursive: bool) -> std::io::Result<()> {
    // A link goes, not what it leads to.
    if !fs::symlink_metadata(at)?.is_dir() {
        fs::remove_file(at)
    } else if recursive {
        fs::remove_dir_all(at)
    } else {
        fs::remove_dir(at)
    }
}

pub fn info(found: &fs::Metadata) -> Value {
    let modified = found
        .modified()
        .unwrap_or(SystemTime::UNIX_EPOCH)
        .duration_since(UNIX_EPOCH)
        .map_or(0, |at| at.as_millis() as u64);
    json!({
        "kind": if found.is_dir() { "directory" } else { "file" },
        "size": if found.is_dir() { 0 } else { found.len() },
        "modified": modified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A root of its own in the system's temporary folder, removed after.
    struct Scratch(Root);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let at =
                std::env::temp_dir().join(format!("orbit-files-{}-{name}", std::process::id()));
            Scratch(Root {
                files: at.join("files"),
                drafts: at.join("drafts"),
            })
        }
        fn run(&self, method: &str, args: Value) -> Answer {
            self.0.run(method, args.as_array().unwrap())
        }
        fn code(&self, method: &str, args: Value) -> &'static str {
            self.run(method, args).unwrap_err().code
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.files.parent().unwrap());
        }
    }

    #[test]
    fn writes_reads_and_lists() {
        let s = Scratch::new("rw");
        assert_eq!(s.run("list", json!([""])), Ok(json!([])));
        s.run("write", json!(["notes/été.txt", { "text": "one" }]))
            .unwrap();
        s.run("write", json!(["notes/été.txt", { "text": "two" }]))
            .unwrap();
        s.run("append", json!(["notes/été.txt", { "text": "é" }]))
            .unwrap();
        s.run("append", json!(["b.bin", { "base64": "AP8=" }]))
            .unwrap();
        assert_eq!(
            s.run("readText", json!(["notes/été.txt"])),
            Ok(json!("twoé"))
        );
        assert_eq!(s.run("readBytes", json!(["b.bin"])), Ok(json!("AP8=")));
        assert_eq!(s.code("readText", json!(["b.bin"])), "E_ORBIT_FILES_FAILED");
        let listed = s.run("list", json!([""])).unwrap();
        assert_eq!(listed[0]["name"], "b.bin");
        assert_eq!(
            (&listed[0]["size"], &listed[1]["kind"]),
            (&json!(2), &json!("directory"))
        );
        // No draft stays behind.
        assert_eq!(fs::read_dir(&s.0.drafts).unwrap().count(), 0);
    }

    #[test]
    fn renames_and_removes() {
        let s = Scratch::new("rm");
        s.run("write", json!(["a/b.txt", { "text": "b" }])).unwrap();
        s.run("rename", json!(["a/b.txt", "c/d.txt"])).unwrap();
        assert_eq!(s.run("info", json!(["a/b.txt"])), Ok(Value::Null));
        assert_eq!(
            s.code("rename", json!(["a/b.txt", "e"])),
            "E_ORBIT_FILES_NOT_FOUND"
        );
        assert_eq!(s.code("remove", json!(["c"])), "E_ORBIT_FILES_FAILED");
        s.run("remove", json!(["c", true])).unwrap();
        s.run("remove", json!(["c", true])).unwrap();
        assert_eq!(
            s.code("readText", json!(["c/d.txt"])),
            "E_ORBIT_FILES_NOT_FOUND"
        );
        assert_eq!(s.code("list", json!(["c"])), "E_ORBIT_FILES_NOT_FOUND");
    }

    #[test]
    fn no_path_leaves_the_root() {
        let s = Scratch::new("out");
        for path in [
            "..",
            "../x",
            "a/../../x",
            "/etc/passwd",
            "a//b",
            "C:/x",
            "a\\..\\b",
            "./a",
        ] {
            for method in [
                "readText",
                "write",
                "list",
                "remove",
                "info",
                "makeDirectory",
            ] {
                let args = json!([path, { "text": "" }]);
                assert_eq!(
                    s.code(method, args),
                    "E_ORBIT_FILES_INVALID_PATH",
                    "{method} {path}"
                );
            }
            assert_eq!(
                s.code("rename", json!(["a", path])),
                "E_ORBIT_FILES_INVALID_PATH"
            );
        }
        // Nor does the root itself go.
        assert_eq!(
            s.code("remove", json!(["", true])),
            "E_ORBIT_FILES_INVALID_PATH"
        );
    }
}
