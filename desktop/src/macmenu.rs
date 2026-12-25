//! The app's menu bar on a Mac: the system's, at the top of the screen.

use muda::accelerator::Accelerator;
use muda::{MenuItem, PredefinedMenuItem, Submenu};

use crate::menu::Act;
use crate::menubar::Bar;
use crate::sysmenu::{fill, id_of, listen};

/// Show it, in place of the one before. On the main thread.
pub fn show(bar: Option<&Bar>, title: &str) -> Result<muda::Menu, String> {
    listen();
    let build = || {
        let menu = muda::Menu::new();
        // The first one is always the app's.
        let app = Submenu::new(title, true);
        app.append_items(&[
            &PredefinedMenuItem::hide(None),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::show_all(None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(
                id_of(&Act::Quit),
                crate::menubar::quit_label(),
                true,
                "Cmd+Q".parse::<Accelerator>().ok(),
            ),
        ])?;
        menu.append(&app)?;
        for title in bar.iter().flat_map(|bar| &bar.titles) {
            let of = Submenu::new(&title.label, true);
            fill(&title.items, &|item| of.append(item))?;
            menu.append(&of)?;
        }
        muda::Result::Ok(menu)
    };
    let menu = build().map_err(|error| error.to_string())?;
    menu.init_for_nsapp();
    Ok(menu)
}
