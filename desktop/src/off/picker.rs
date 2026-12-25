//! An app without `picker`: it gets none of the user's files.

use std::path::PathBuf;

use serde_json::{json, Value};
use winit::window::Window;

pub enum Dialog {}

impl Dialog {
    pub fn show(self, _window: Option<&Window>, _app: &str) {
        match self {}
    }
}

/// Files dropped or pasted: JS hears of the gesture, with none.
pub fn given(_paths: Vec<PathBuf>) -> Value {
    json!([])
}
