//! One app at a time: launched again, it brings the window already open to the
//! front instead of opening another, on the same files and the same database.
//!
//! Who runs holds a lock, which the system frees however the app ends, and
//! listens: on a socket on Unix, for a named event on Windows.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::folders;
use crate::opened;
use crate::window::{post, Post};

static LOCK: Mutex<Option<File>> = Mutex::new(None);
/// The window is closed: whoever calls has to wait, then opens its own.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// How long one that closes, or does not answer, is waited for: it has 5 s to
/// finish its work.
const PATIENCE: Duration = Duration::from_secs(8);

enum Turn {
    Mine(File),
    Theirs,
    /// The folder takes no lock: nothing can be said.
    Unknown,
}

fn turn(file: &Path) -> Turn {
    let opened = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file);
    let Ok(lock) = opened else {
        return Turn::Unknown;
    };
    match lock.try_lock() {
        Ok(()) => Turn::Mine(lock),
        Err(TryLockError::WouldBlock) => Turn::Theirs,
        Err(TryLockError::Error(_)) => Turn::Unknown,
    }
}

/// Whether this one is to run. If not, the one that does is in front.
/// `files` are to be opened: by it, then. `hidden`: it stays where it is.
pub fn enter(files: &[PathBuf], hidden: bool) -> bool {
    let Ok(folder) = folders::data("instance") else {
        return true;
    };
    if folders::make(&folder).is_err() {
        return true;
    }
    let since = Instant::now();
    let mut asked = false;
    let alone = |asked: bool| {
        if asked {
            opened::unask(&folder);
        }
        true
    };
    loop {
        match turn(&folder.join("lock")) {
            Turn::Mine(lock) => {
                *LOCK.lock().unwrap() = Some(lock);
                if let Err(why) = calls::listen(&folder, called) {
                    eprintln!("another launch will not find this one: {why}");
                }
                alone(asked);
                // Several files at once are as many launches on Windows.
                opened::add(opened::asked(&folder));
                return true;
            }
            Turn::Unknown => return alone(asked),
            Turn::Theirs if hidden => return false,
            Turn::Theirs => {
                if !asked {
                    if let Err(why) = opened::ask(&folder, files) {
                        eprintln!("{}: {why}", folder.display());
                    }
                    asked = true;
                }
                if calls::call(&folder) {
                    return false;
                }
                if since.elapsed() > PATIENCE {
                    return alone(asked);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Another launch calls: whether it is answered.
fn called() -> bool {
    let here = !LEAVING.load(Ordering::Acquire);
    if here {
        if let Ok(folder) = folders::data("instance") {
            opened::add(opened::asked(&folder));
        }
        post(Post::Raise(0));
    }
    here
}

/// The window is closed, its work is not done.
pub fn leaving() {
    LEAVING.store(true, Ordering::Release);
    calls::stop();
}

/// Nothing is left to do: another can run.
pub fn left() {
    drop(LOCK.lock().unwrap().take());
}

#[cfg(unix)]
mod calls {
    use std::io::{self, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::time::Duration;

    pub fn listen(folder: &Path, called: fn() -> bool) -> io::Result<()> {
        let socket = folder.join("socket");
        // Left by one that did not end well: the lock says that none listens.
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(socket)?;
        std::thread::Builder::new()
            .name("orbit-instance".to_owned())
            .spawn(move || {
                for mut call in listener.incoming().flatten() {
                    if called() {
                        let _ = call.write_all(&[1]);
                    }
                }
            })?;
        Ok(())
    }

    pub fn call(folder: &Path) -> bool {
        UnixStream::connect(folder.join("socket")).is_ok_and(|mut call| {
            let _ = call.set_read_timeout(Some(Duration::from_secs(1)));
            call.read_exact(&mut [0]).is_ok()
        })
    }

    /// It does not answer any more.
    pub const fn stop() {}
}

#[cfg(windows)]
mod calls {
    use std::io;
    use std::path::Path;
    use std::ptr::null;
    use std::sync::atomic::{AtomicIsize, Ordering};

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

    static EVENT: AtomicIsize = AtomicIsize::new(0);

    /// Of this user's session, for this folder. A name has no `\` in it.
    fn name(folder: &Path) -> Vec<u16> {
        let folder = folder.to_string_lossy().replace(['\\', '/'], "|");
        // 260 characters at most: its end is what tells apps apart.
        let from = folder.chars().count().saturating_sub(200);
        let folder: String = folder.chars().skip(from).collect();
        format!("Local\\orbit {folder}")
            .encode_utf16()
            .chain([0])
            .collect()
    }

    pub fn listen(folder: &Path, called: fn() -> bool) -> io::Result<()> {
        let name = name(folder);
        // SAFETY: the name ends with a 0 and outlives the call.
        let event = unsafe { CreateEventW(null(), 0, 0, name.as_ptr()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        let event = event as isize;
        EVENT.store(event, Ordering::Release);
        std::thread::Builder::new()
            .name("orbit-instance".to_owned())
            .spawn(move || {
                let event = event as HANDLE;
                // SAFETY: the event is closed once, here, when none waits.
                unsafe {
                    while WaitForSingleObject(event, INFINITE) == WAIT_OBJECT_0 && called() {}
                    CloseHandle(event);
                }
            })?;
        Ok(())
    }

    pub fn call(folder: &Path) -> bool {
        let name = name(folder);
        // SAFETY: as above; the handle is closed after its only use.
        unsafe {
            let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            if event.is_null() {
                return false;
            }
            // Only who was just launched may give the front to another.
            AllowSetForegroundWindow(ASFW_ANY);
            let told = SetEvent(event) != 0;
            CloseHandle(event);
            told
        }
    }

    /// Without the event, a call fails.
    pub fn stop() {
        let event = EVENT.swap(0, Ordering::AcqRel);
        if event != 0 {
            // SAFETY: open until the thread that this wakes closes it.
            unsafe { SetEvent(event as HANDLE) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    static CALLS: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn one_runs_and_hears_the_next() {
        let folder = std::env::temp_dir().join(format!("orbit-instance-{}", std::process::id()));
        folders::make(&folder).unwrap();
        let lock = folder.join("lock");
        assert!(!calls::call(&folder));
        let Turn::Mine(first) = turn(&lock) else {
            panic!("nobody runs");
        };
        assert!(matches!(turn(&lock), Turn::Theirs));
        // It answers twice, then closes.
        calls::listen(&folder, || CALLS.fetch_add(1, Ordering::AcqRel) < 2).unwrap();
        for call in 1..=2 {
            assert!(calls::call(&folder));
            while CALLS.load(Ordering::Acquire) < call {
                std::thread::yield_now();
            }
        }
        calls::stop();
        let since = Instant::now();
        while calls::call(&folder) {
            assert!(since.elapsed() < Duration::from_secs(5));
        }
        drop(first);
        assert!(matches!(turn(&lock), Turn::Mine(_)));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
