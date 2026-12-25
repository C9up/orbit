//! The app's other windows, its menu bar and its icon by the clock, as it asks
//! for them (js/window.ts, js/menubar.ts, js/tray.ts).

use std::sync::OnceLock;

use serde_json::{json, Value};

use crate::links;
use crate::menubar::Bar;
use crate::modules::{Emit, Module};
use crate::tray::Look;
use crate::window::{post, Post};

static EMIT: OnceLock<Emit> = OnceLock::new();

pub struct Windows;

/// A window to open: `Post::Open`.
pub struct Asked {
    /// The app's number for it, above 0.
    pub id: i32,
    pub title: String,
    pub width: f64,
    pub height: f64,
    /// The size it cannot go under; 0 is none.
    pub least: (f64, f64),
    pub resizable: bool,
    /// The name its place is kept under, if it is.
    pub remember: Option<String>,
}

impl Windows {
    pub fn new(emit: Emit) -> Windows {
        let _ = EMIT.set(emit);
        Windows
    }
}

fn emit(event: &str, payload: Value) {
    if let Some(emit) = EMIT.get() {
        emit(event, payload);
    }
}

/// The user closes a window: the app has the last word.
pub fn asked_to_close(id: i32) {
    emit("close", json!(id));
}

pub fn failed(id: i32, why: &str) {
    emit("failed", json!({ "id": id, "message": why }));
}

/// An item of the app's menus was chosen.
pub fn chosen(id: i64) {
    emit("menu", json!(id));
}

impl Module for Windows {
    fn methods(&self) -> &'static [&'static str] {
        &[
            "open", "close", "focus", "title", "menuBar", "least", "browse", "tray",
        ]
    }

    fn call(&self, method: usize, args: &[Value]) -> Result<Value, String> {
        let first = args.first().unwrap_or(&Value::Null);
        if method == 4 {
            let locale = sys_locale::get_locale().unwrap_or_default();
            // Read twice: here for what is wrong with it, and by the window.
            Bar::read(first, &locale)?;
            post(Post::MenuBar(first.clone()));
            return Ok(Value::Null);
        }
        if method == 6 {
            let url = links::read(first.as_str().unwrap_or(""))?;
            links::open(&url).map_err(|why| format!("{url}: {why}"))?;
            return Ok(Value::Null);
        }
        if method == 7 {
            let locale = sys_locale::get_locale().unwrap_or_default();
            post(Post::Tray(Look::read(first, &locale)?));
            return Ok(Value::Null);
        }
        let id = first.as_i64().and_then(|id| i32::try_from(id).ok());
        let id = id.ok_or("no such window")?;
        let more = args.get(1).unwrap_or(&Value::Null);
        let least = || {
            let side = |name: &str| more[name].as_f64().unwrap_or(0.0).max(0.0);
            (side("minWidth"), side("minHeight"))
        };
        post(match method {
            0 => Post::Open(Asked {
                id,
                title: more["title"].as_str().unwrap_or("").to_owned(),
                width: more["width"].as_f64().unwrap_or(420.0),
                height: more["height"].as_f64().unwrap_or(420.0),
                least: least(),
                resizable: more["resizable"].as_bool().unwrap_or(true),
                remember: more["remember"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
            }),
            1 => Post::Close(id),
            2 => Post::Raise(id),
            5 => Post::Least(id, least()),
            _ => Post::Title(id, more.as_str().unwrap_or("").to_owned()),
        });
        Ok(Value::Null)
    }
}
