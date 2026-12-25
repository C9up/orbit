//! The app's native modules, as `@c9up/orbit/modules` finds them on
//! `globalThis.__orbitNative`: methods called by index with JSON arguments,
//! events sent back by name. OrbitModules.kt's counterpart.

use std::fmt;
use std::sync::OnceLock;

use base64::prelude::{Engine, BASE64_STANDARD};
use serde_json::{json, Value};

#[cfg(feature = "atlas")]
use crate::atlas::Atlas;
use crate::clipboard::ForApp;
#[cfg(feature = "chronos")]
use crate::engines::Chronos;
#[cfg(feature = "atlas")]
use crate::engines::Compiler;
#[cfg(feature = "files")]
use crate::files::Files;
use crate::js;
use crate::keyboard::Keyboard;
#[cfg(feature = "login")]
use crate::login::Login;
#[cfg(feature = "notifications")]
use crate::notify::Notifications;
#[cfg(feature = "picker")]
use crate::picker::Picker;
#[cfg(feature = "secure-store")]
use crate::secure_store::SecureStore;
#[cfg(feature = "sqlite")]
use crate::sqlite::Sqlite;
#[cfg(feature = "updates")]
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
const MODULES: &[Entry] = &[
    #[cfg(feature = "atlas")]
    ("AtlasDb", |_| Ok(Box::<Atlas>::default())),
    #[cfg(feature = "atlas")]
    ("AtlasQuery", |_| Ok(Box::new(Compiler))),
    #[cfg(feature = "chronos")]
    ("ChronosEngine", |_| Ok(Box::new(Chronos))),
    ("OrbitWeb", |emit| Ok(Box::new(Web::new(emit)?))),
    ("OrbitClipboard", |_| Ok(Box::new(ForApp))),
    #[cfg(feature = "files")]
    ("OrbitFiles", |_| Ok(Box::new(Files::new()?))),
    ("OrbitKeyboard", |emit| Ok(Box::new(Keyboard::new(emit)))),
    #[cfg(feature = "login")]
    ("OrbitLogin", |_| Ok(Box::new(Login))),
    #[cfg(feature = "notifications")]
    ("OrbitNotifications", |emit| {
        Ok(Box::new(Notifications::new(emit)?))
    }),
    #[cfg(feature = "picker")]
    ("OrbitPicker", |emit| Ok(Box::new(Picker::new(emit)?))),
    #[cfg(feature = "secure-store")]
    ("OrbitSecureStore", |_| Ok(Box::new(SecureStore::new()?))),
    #[cfg(feature = "sqlite")]
    ("OrbitSqlite", |_| Ok(Box::<Sqlite>::default())),
    #[cfg(feature = "updates")]
    ("OrbitUpdates", |emit| Ok(Box::new(Updates::new(emit)))),
    ("OrbitWindows", |emit| Ok(Box::new(Windows::new(emit)))),
];
/// The feature that has each module an app may be without.
const FEATURES: [(&str, &str); 10] = [
    ("AtlasDb", "atlas"),
    ("AtlasQuery", "atlas"),
    ("ChronosEngine", "chronos"),
    ("OrbitFiles", "files"),
    ("OrbitLogin", "login"),
    ("OrbitNotifications", "notifications"),
    ("OrbitPicker", "picker"),
    ("OrbitSecureStore", "secure-store"),
    ("OrbitSqlite", "sqlite"),
    ("OrbitUpdates", "updates"),
];

/// What to tell who asks for what the app was built without.
pub fn lacks(feature: &str) -> String {
    format!("the app was built without {feature}: add it to “features” in its desktop.json")
}

/// `crypto.getRandomValues`: as many as it allows, and no more.
pub fn random_bytes(args: &[Value]) -> Result<Value, String> {
    let count = args.first().and_then(Value::as_u64);
    let count = count.and_then(|n| usize::try_from(n).ok());
    let count = count.filter(|n| *n <= 65536);
    let mut bytes = vec![0; count.ok_or("too many random bytes")?];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(BASE64_STANDARD.encode(bytes).into())
}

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
    let Some(id) = MODULES.iter().position(|(known, _)| *known == name) else {
        if let Some((_, feature)) = FEATURES.iter().find(|(known, _)| *known == name) {
            eprintln!("{name}: {}", lacks(feature));
        }
        return None;
    };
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
