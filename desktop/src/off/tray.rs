//! An app without `tray`: closing its window ends it.

use serde_json::Value;

pub enum Look {}

impl Look {
    pub fn read(said: &Value, _locale: &str) -> Result<Option<Look>, String> {
        match said.is_null() {
            true => Ok(None),
            false => Err(crate::modules::lacks("tray")),
        }
    }
}

#[derive(Default)]
pub struct Tray;

impl Tray {
    pub fn show(&mut self, _look: Option<Look>) {}

    pub const fn keeps(&self) -> bool {
        false
    }
}
