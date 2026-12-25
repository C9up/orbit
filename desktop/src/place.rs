//! Where the user left a window, and its size: it opens there the next time.
//! Kept in `windows.json`, among the app's data.

use std::path::Path;

use serde_json::{json, Map, Value};

use crate::folders;

/// The app's own window, among the names it gives to the others.
pub const MAIN: &str = "";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// Its corner, frame included, in pixels. None where the system does not
    /// tell, as Wayland.
    pub at: Option<(i32, i32)>,
    /// In dp, when it is not maximized.
    pub size: (f64, f64),
    pub maximized: bool,
}

/// A screen: its corner, its size in pixels, and how many pixels a dp takes.
#[derive(Clone, Copy)]
pub struct Monitor {
    pub at: (i32, i32),
    pub size: (u32, u32),
    pub scale: f64,
}

/// What must be on a screen for the user to take the window by its title.
const HANDLE: (i64, i64) = (100, 20);

impl Monitor {
    /// How much of the title of a window there it shows, if enough.
    fn shows(&self, (x, y): (i32, i32), width: f64) -> Option<i64> {
        let [x, y, left, top] = [x, y, self.at.0, self.at.1].map(i64::from);
        let (right, bottom) = (left + i64::from(self.size.0), top + i64::from(self.size.1));
        let width = (width * self.scale) as i64;
        let shown = (x + width).min(right) - x.max(left);
        (shown >= HANDLE.0.min(width) && y >= top && y + HANDLE.1 <= bottom).then_some(shown)
    }
}

impl Place {
    /// On the screens there are now: one may have been unplugged since.
    pub fn on(mut self, monitors: &[Monitor]) -> Place {
        let holding = self.at.and_then(|at| {
            let showing = |one: &&Monitor| one.shows(at, self.size.0);
            let all = monitors.iter().filter(|one| showing(one).is_some());
            all.max_by_key(showing)
        });
        if holding.is_none() {
            self.at = None;
        }
        if let Some(on) = holding.or(monitors.first()) {
            let side = |dp: f64, pixels: u32| dp.min(f64::from(pixels) / on.scale);
            self.size = (side(self.size.0, on.size.0), side(self.size.1, on.size.1));
        }
        self
    }

    fn write(&self) -> Value {
        json!({
            "x": self.at.map(|at| at.0),
            "y": self.at.map(|at| at.1),
            "width": self.size.0,
            "height": self.size.1,
            "maximized": self.maximized,
        })
    }

    fn read(kept: &Value) -> Option<Place> {
        let side = |name: &str| kept[name].as_f64().filter(|&side| side >= 1.0);
        let corner = |name: &str| kept[name].as_i64().and_then(|at| i32::try_from(at).ok());
        Some(Place {
            at: corner("x").zip(corner("y")),
            size: (side("width")?, side("height")?),
            maximized: kept["maximized"] == true,
        })
    }
}

fn all(file: &Path) -> Map<String, Value> {
    let kept = std::fs::read(file).ok();
    match kept.and_then(|kept| serde_json::from_slice(&kept).ok()) {
        Some(Value::Object(all)) => all,
        _ => Map::new(),
    }
}

fn read(file: &Path, name: &str) -> Option<Place> {
    all(file).get(name).and_then(Place::read)
}

fn keep(file: &Path, name: &str, place: &Place) -> std::io::Result<()> {
    let mut all = all(file);
    let place = place.write();
    if all.get(name) == Some(&place) {
        return Ok(());
    }
    all.insert(name.to_owned(), place);
    if let Some(folder) = file.parent() {
        folders::make(folder)?;
    }
    // Whole, or as it was.
    let next = file.with_extension("json.new");
    std::fs::write(&next, Value::Object(all).to_string())?;
    std::fs::rename(next, file)
}

/// Where the window of this name was left. An app without an id keeps nothing.
pub fn of(name: &str) -> Option<Place> {
    read(&folders::data("windows.json").ok()?, name)
}

pub fn set(name: &str, place: &Place) {
    if let Ok(file) = folders::data("windows.json") {
        if let Err(why) = keep(&file, name, place) {
            eprintln!("{}: {why}", file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: Monitor = Monitor {
        at: (0, 0),
        size: (1920, 1080),
        scale: 1.0,
    };
    const LEFT: Monitor = Monitor {
        at: (-2560, 0),
        size: (2560, 1440),
        scale: 2.0,
    };

    fn at(x: i32, y: i32) -> Place {
        Place {
            at: Some((x, y)),
            size: (400.0, 300.0),
            maximized: false,
        }
    }

    #[test]
    fn a_window_opens_where_it_was_if_that_is_still_on_a_screen() {
        for place in [at(0, 0), at(1800, 1000), at(-300, 10), at(-2560, 0)] {
            assert_eq!(place.on(&[WIDE, LEFT]), place);
        }
        // The screen on the left is gone, or its title bar is out of reach.
        for place in [at(-2560, 0), at(1900, 10), at(10, -40), at(10, 1070)] {
            assert_eq!(place.on(&[WIDE]).at, None, "{place:?}");
        }
        assert_eq!(at(5, 5).on(&[]).at, None);
    }

    #[test]
    fn it_is_no_larger_than_the_screen() {
        let mut place = at(-2500, 10);
        place.size = (3000.0, 2000.0);
        assert_eq!(place.on(&[WIDE, LEFT]).size, (1280.0, 720.0));
        assert_eq!(place.on(&[WIDE]).size, (1920.0, 1080.0));
    }

    #[test]
    fn each_name_keeps_its_place() {
        let folder = std::env::temp_dir().join(format!("orbit-place-{}", std::process::id()));
        let file = folder.join("windows.json");
        assert_eq!(read(&file, MAIN), None);
        let maximized = Place {
            at: None,
            maximized: true,
            ..at(0, 0)
        };
        keep(&file, MAIN, &at(7, -8)).unwrap();
        keep(&file, "settings", &maximized).unwrap();
        assert_eq!(read(&file, MAIN), Some(at(7, -8)));
        assert_eq!(read(&file, "settings"), Some(maximized));
        // What another program left there is no place.
        std::fs::write(&file, "{\"\":{\"width\":0,\"height\":\"a\"}").unwrap();
        assert_eq!(read(&file, MAIN), None);
        keep(&file, MAIN, &at(1, 1)).unwrap();
        assert_eq!(read(&file, MAIN), Some(at(1, 1)));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
