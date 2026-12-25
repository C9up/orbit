//! The app's icon by the clock (js/tray.ts). While it shows, closing the app's
//! window leaves the app running: the icon opens it again.

use image::{Rgba, RgbaImage};
use serde_json::Value;

use crate::menu::Act;
use crate::menubar::{self, Asked};

#[cfg_attr(any(windows, target_os = "macos"), path = "tray/tray_icon.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "tray/linux.rs")]
mod system;

/// What it shows, as the app asked.
pub struct Look {
    /// What it says under the mouse.
    pub title: String,
    pub items: Vec<Asked>,
    /// Closing the window ends the app all the same.
    ends: bool,
}

/// The menu of an app that asks for none.
fn usual() -> Value {
    serde_json::json!([{ "role": "show" }, "separator", { "role": "quit" }])
}

impl Look {
    /// `{ title, items, keepRunning }`, or null for no icon.
    pub fn read(said: &Value, locale: &str) -> Result<Option<Look>, String> {
        if said.is_null() {
            return Ok(None);
        }
        let usual = usual();
        let items = &said["items"];
        let items = if items.is_array() { items } else { &usual };
        let mut items = menubar::read(items, locale)?;
        settle(&mut items)?;
        let title = said["title"].as_str().filter(|title| !title.is_empty());
        let title = title.or(crate::APP_NAME).unwrap_or("orbit");
        Ok(Some(Look {
            // No system takes a zero in a text.
            title: title.replace('\0', ""),
            items,
            ends: said["keepRunning"] == false,
        }))
    }
}

/// No window has the keyboard while this menu is open: no shortcuts, and
/// nothing about what the user is in.
fn settle(items: &mut [Asked]) -> Result<(), String> {
    for asked in items {
        match asked.entry.act {
            Act::App(_) | Act::More | Act::Show | Act::Quit => {}
            _ => return Err(format!("“{}” is for the menu bar", asked.entry.label)),
        }
        asked.shortcut = None;
        asked.written.clear();
        asked.entry.keys.clear();
        settle(&mut asked.items)?;
    }
    Ok(())
}

/// The app's icon, or a plain one for an app that has none.
fn icon(side: u32) -> RgbaImage {
    let Some(icon) = crate::splash::icon() else {
        return plain(side);
    };
    image::imageops::resize(&icon, side, side, image::imageops::FilterType::Triangle)
}

fn plain(side: u32) -> RgbaImage {
    let middle = side as f32 / 2.0;
    RgbaImage::from_fn(side, side, |x, y| {
        let away = (x as f32 + 0.5 - middle).hypot(y as f32 + 0.5 - middle);
        let inside = (middle - away).clamp(0.0, 1.0);
        Rgba([79, 70, 229, (inside * 255.0) as u8])
    })
}

#[derive(Default)]
pub struct Tray {
    icon: Option<system::Icon>,
    ends: bool,
}

impl Tray {
    /// Show this, instead of what it showed. On the window's thread.
    pub fn show(&mut self, look: Option<Look>) {
        let Some(look) = look else {
            self.icon = None;
            return;
        };
        self.ends = look.ends;
        let shown = match &mut self.icon {
            Some(icon) => icon.change(look),
            None => system::Icon::new(look).map(|icon| self.icon = Some(icon)),
        };
        if let Err(why) = shown {
            eprintln!("the icon by the clock failed: {why}");
        }
    }

    /// Whether the app stays once its window is closed: only where the user
    /// can see what opens it again.
    pub fn keeps(&self) -> bool {
        !self.ends && self.icon.as_ref().is_some_and(system::Icon::shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_what_the_app_asks_for() {
        assert!(Look::read(&Value::Null, "en").unwrap().is_none());
        let look = Look::read(&json!({ "title": "a\0b" }), "fr").unwrap();
        let look = look.unwrap();
        assert_eq!((look.title.as_str(), look.ends), ("ab", false));
        let items = look.items.iter().map(|asked| &asked.entry);
        let items: Vec<_> = items
            .map(|entry| (&entry.act, entry.label.as_str(), entry.line))
            .collect();
        assert_eq!(
            items,
            [
                (&Act::Show, "Afficher la fenêtre", false),
                (&Act::Quit, "Quitter", true)
            ]
        );
        // The menu bar's keys do not work from here.
        assert!(look.items[1].entry.keys.is_empty() && look.items[1].shortcut.is_none());
        let own = json!({ "keepRunning": false, "items": [{ "label": "A", "id": 3 }] });
        let own = Look::read(&own, "en").unwrap().unwrap();
        assert!(own.ends);
        assert_eq!(own.items[0].entry.act, Act::App(3));
    }

    #[test]
    fn refuses_what_needs_a_window() {
        let copy = json!({ "items": [{ "label": "A", "items": [{ "role": "copy" }] }] });
        assert!(Look::read(&copy, "en").is_err());
        assert!(!Tray::default().keeps());
    }

    #[test]
    fn a_plain_icon_is_round() {
        let icon = plain(24);
        assert_eq!(
            (icon.get_pixel(0, 0)[3], icon.get_pixel(12, 12)[3]),
            (0, 255)
        );
    }
}
