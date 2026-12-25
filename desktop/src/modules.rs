//! The app's native modules, as `@c9up/orbit/modules` finds them on
//! `globalThis.__orbitNative`: methods called by index with JSON arguments,
//! events sent back by name. OrbitModules.kt's counterpart.

use std::fmt;
use std::sync::OnceLock;

use serde_json::{json, Value};

use crate::atlas::Atlas;
use crate::clipboard::ForApp;
use crate::engines::{Chronos, Compiler};
use crate::files::Files;
use crate::js;
use crate::keyboard::Keyboard;
use crate::notify::Notifications;
use crate::picker::Picker;
use crate::secure_store::SecureStore;
use crate::sqlite::Sqlite;
use crate::updates::Updates;
use crate::web::Web;
use crate::windows::Windows;

/// Sends one of a module's events to JS. From any thread.
pub type Emit = Box<dyn Fn(&str, Value) + Send + Sync>;

/// What a promise is rejected with: an `Error` with this `code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Failure {
        Failure {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for Failure {
    /// As src/modules.ts reads it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        json!({ "code": self.code, "message": self.message }).fmt(f)
    }
}

pub type Answer = Result<Value, Failure>;
/// Settles a method's promise. From any thread.
pub type Settle = Box<dyn FnOnce(Answer) + Send>;

/// A module's methods answer at once (`methods`, `call`) or with a promise
/// (`promises`, `start`); each gets an index into its list of names.
pub trait Module: Send + Sync {
    fn methods(&self) -> &'static [&'static str] {
        &[]
    }
    fn call(&self, _method: usize, _args: &[Value]) -> Result<Value, String> {
        Err("no such method".to_owned())
    }
    fn promises(&self) -> &'static [&'static str] {
        &[]
    }
    fn start(&self, _method: usize, _args: Vec<Value>, settle: Settle) {
        settle(Err(no_method()));
    }
}

pub fn no_method() -> Failure {
    Failure::new("E_ORBIT_MODULE", "no such method")
}

/// The modules by name, each made when the app first asks for it.
type Entry = (&'static str, fn(Emit) -> Result<Box<dyn Module>, String>);
const MODULES: [Entry; 13] = [
    ("AtlasDb", |_| Ok(Box::<Atlas>::default())),
    ("AtlasQuery", |_| Ok(Box::new(Compiler))),
    ("ChronosEngine", |_| Ok(Box::new(Chronos))),
    ("OrbitWeb", |emit| Ok(Box::new(Web::new(emit)?))),
    ("OrbitClipboard", |_| Ok(Box::new(ForApp))),
    ("OrbitFiles", |_| Ok(Box::new(Files::new()?))),
    ("OrbitKeyboard", |emit| Ok(Box::new(Keyboard::new(emit)))),
    ("OrbitNotifications", |emit| {
        Ok(Box::new(Notifications::new(emit)?))
    }),
    ("OrbitPicker", |emit| Ok(Box::new(Picker::new(emit)?))),
    ("OrbitSecureStore", |_| Ok(Box::new(SecureStore::new()?))),
    ("OrbitSqlite", |_| Ok(Box::<Sqlite>::default())),
    ("OrbitUpdates", |emit| Ok(Box::new(Updates::new(emit)))),
    ("OrbitWindows", |emit| Ok(Box::new(Windows::new(emit)))),
];
static MADE: [OnceLock<Result<Box<dyn Module>, String>>; MODULES.len()] =
    [const { OnceLock::new() }; MODULES.len()];

fn module(id: usize) -> Option<&'static Result<Box<dyn Module>, String>> {
    let (_, make) = MODULES.get(id)?;
    let emit = Box::new(move |event: &str, payload: Value| {
        js::emit(id as i32, event, &payload.to_string());
    });
    Some(MADE.get(id)?.get_or_init(|| make(emit)))
}

/// `{"id", "methods"}`, or None when the app has no such module.
pub fn describe(name: &str) -> Option<String> {
    let id = MODULES.iter().position(|(known, _)| *known == name)?;
    let made = module(id)?
        .as_ref()
        .map_err(|error| eprintln!("{name}: {error}"))
        .ok()?;
    let list = |names: &[&str], kind: &str| -> Vec<Value> {
        names.iter().map(|name| json!([name, kind])).collect()
    };
    let mut methods = list(made.methods(), "sync");
    methods.extend(list(made.promises(), "promise"));
    Some(json!({ "id": id, "methods": methods }).to_string())
}

/// `v` and the result as JSON, or `e` and what went wrong.
pub fn call(id: usize, method: usize, args: &str) -> String {
    let called = match (module(id), arguments(args)) {
        (Some(Ok(module)), Ok(args)) => module.call(method, &args),
        (_, Err(error)) => Err(error.to_string()),
        _ => Err("no such module".to_owned()),
    };
    match called {
        Ok(Value::Null) => "v".to_owned(),
        Ok(value) => format!("v{value}"),
        Err(error) => format!("e{error}"),
    }
}

/// The promise methods come after the others in `describe`'s list.
pub fn start(id: usize, method: usize, args: &str, settle: Settle) {
    let started = match (module(id), arguments(args)) {
        (Some(Ok(module)), Ok(args)) => method
            .checked_sub(module.methods().len())
            .map(|method| (module, method, args))
            .ok_or_else(no_method),
        (_, Err(error)) => Err(Failure::new("E_ORBIT_MODULE", error.to_string())),
        _ => Err(Failure::new("E_ORBIT_MODULE", "no such module")),
    };
    match started {
        Ok((module, method, args)) => module.start(method, args, settle),
        Err(failure) => settle(Err(failure)),
    }
}

fn arguments(json: &str) -> serde_json::Result<Vec<Value>> {
    serde_json::from_str(json).or_else(|_| serde_json::from_str(&well_formed(json)))
}

/// JS strings may hold half of a surrogate pair, which `JSON.stringify`
/// escapes and no Rust string can hold: U+FFFD instead, as a browser sends.
fn well_formed(json: &str) -> String {
    let unit = |at: usize| -> Option<u32> {
        let hex = json.get(at..at + 6)?.strip_prefix("\\u")?;
        u32::from_str_radix(hex, 16).ok()
    };
    let mut out = String::with_capacity(json.len());
    let mut at = 0;
    while let Some(next) = json[at..].chars().next() {
        let len = match (next, unit(at)) {
            ('\\', Some(0xd800..=0xdbff)) if matches!(unit(at + 6), Some(0xdc00..=0xdfff)) => 12,
            ('\\', Some(0xd800..=0xdfff)) => {
                out.push('\u{fffd}');
                at += 6;
                continue;
            }
            // An escape goes whole: the backslash it may escape starts none.
            ('\\', _) => 1 + json[at + 1..].chars().next().map_or(0, char::len_utf8),
            _ => next.len_utf8(),
        };
        out.push_str(&json[at..at + len]);
        at += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_lone_surrogates_only() {
        let read = |json: &str| arguments(json).unwrap()[0].as_str().unwrap().to_owned();
        assert_eq!(read(r#"["a\ud800b"]"#), "a\u{fffd}b");
        assert_eq!(
            read(r#"["\udc00\ud83d\ude00\ud83d"]"#),
            "\u{fffd}😀\u{fffd}"
        );
        assert_eq!(read(r#"["\\ud800 é\ud800"]"#), "\\ud800 é\u{fffd}");
        assert!(arguments("[").is_err());
        assert!(arguments("[\"\\").is_err());
    }
}
