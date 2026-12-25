//! `OrbitClipboard`: the system's clipboard for the app (js/clipboard.ts). The
//! window's thread has it already, for its fields.

use serde_json::Value;

use crate::modules::{Module, Settle};
use crate::window::{post, Post};

pub struct ForApp;

impl Module for ForApp {
    fn promises(&self) -> &'static [&'static str] {
        &["readText", "writeText"]
    }

    fn start(&self, method: usize, args: Vec<Value>, settle: Settle) {
        let text = args.first().and_then(Value::as_str).unwrap_or("");
        post(Post::Clipboard {
            write: (method == 1).then(|| text.to_owned()),
            settle,
        });
    }
}
