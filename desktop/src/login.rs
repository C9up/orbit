//! The app opened by the system when the user logs in (js/login.ts), if the
//! user wants it: by this user's own settings, that no administrator is asked
//! for. Told to, it opens without its window, in its icon by the clock.

use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::Value;

use crate::folders;
use crate::modules::Module;

#[cfg_attr(windows, path = "login/windows.rs")]
#[cfg_attr(not(windows), path = "login/files.rs")]
mod system;

/// What the system runs the app with, for it not to open its window: main.rs reads it.
pub const HIDDEN: &str = "--hidden";

/// The app's own program: where it was when it started, for an update may put
/// another in its place. None when it runs an app that is not built in.
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// What the system has about the app.
#[derive(Debug, PartialEq, Eq)]
struct Kept {
    /// Not turned off in the system's own settings.
    on: bool,
    hidden: bool,
    /// It is this program that is to be opened.
    ours: bool,
}

/// The app built in starts. Moved since it was asked for, as an AppImage may
/// be, it is opened from where it now is.
pub fn start(program: PathBuf) {
    let program = PROGRAM.get_or_init(|| program);
    let Some(id) = folders::id() else { return };
    if let Some(Kept {
        on: true,
        hidden,
        ours: false,
    }) = system::read(id, program)
    {
        if let Err(why) = system::write(id, program, hidden) {
            eprintln!("opening at login: {why}");
        }
    }
}

fn own() -> Option<(&'static str, &'static PathBuf)> {
    folders::id().zip(PROGRAM.get())
}

fn opens() -> bool {
    own().is_some_and(|(id, program)| system::read(id, program).is_some_and(|kept| kept.on))
}

fn open(on: bool, hidden: bool) -> Result<(), String> {
    let Some((id, program)) = own() else {
        return match on {
            true => Err("only a packaged app can open at login".to_owned()),
            false => Ok(()),
        };
    };
    match on {
        true => system::write(id, program, hidden),
        false => system::remove(id),
    }
}

pub struct Login;

impl Module for Login {
    fn methods(&self) -> &'static [&'static str] {
        &["opens", "open"]
    }

    fn call(&self, method: usize, args: &[Value]) -> Result<Value, String> {
        let is = |at: usize| args.get(at) == Some(&Value::Bool(true));
        match method {
            0 => Ok(opens().into()),
            _ => open(is(0), is(1)).map(|()| Value::Null),
        }
    }
}
