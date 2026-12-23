//! The app's native modules, as `@c9up/orbit/modules` finds them on
//! `globalThis.__orbitNative`: methods called by index with JSON arguments,
//! events sent back by name. OrbitModules.kt's counterpart.

use std::sync::OnceLock;

use serde_json::{json, Value};

use crate::js;
use crate::web::Web;

/// Sends one of a module's events to JS. From any thread.
pub type Emit = Box<dyn Fn(&str, Value) + Send + Sync>;

pub trait Module: Send + Sync {
    /// Its methods' names; `call` gets an index into them.
    fn methods(&self) -> &'static [&'static str];
    fn call(&self, method: usize, args: &[Value]) -> Result<Value, String>;
}

/// The modules by name, each made when the app first asks for it.
type Entry = (&'static str, fn(Emit) -> Result<Box<dyn Module>, String>);
const MODULES: [Entry; 1] = [("OrbitWeb", |emit| Ok(Box::new(Web::new(emit)?)))];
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
    let methods: Vec<Value> = made
        .methods()
        .iter()
        .map(|method| json!([method, "sync"]))
        .collect();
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
