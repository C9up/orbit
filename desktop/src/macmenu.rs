//! The app's menu bar on a Mac: the system's, at the top of the screen.

use std::sync::{Arc, Once};

use muda::accelerator::Accelerator;
use muda::{CheckMenuItem, IsMenuItem, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

use crate::menu::{self, Act};
use crate::menubar::{Asked, Bar};
use crate::window::{post, Post};

fn id_of(act: &Act) -> String {
    match act {
        Act::App(id) => format!("app:{id}"),
        other => format!("{other:?}"),
    }
}

fn act_of(id: &str) -> Option<Act> {
    if let Some(id) = id.strip_prefix("app:") {
        return id.parse().ok().map(Act::App);
    }
    let known = [Act::Close, Act::Minimize, Act::Quit];
    let commands = menu::COMMANDS.map(Act::Do);
    known
        .into_iter()
        .chain(commands)
        .find(|act| id_of(act) == id)
}

/// The keys the fields give a command.
fn keys_of(asked: &Asked) -> Option<Accelerator> {
    use crate::field::Command;
    let written = match asked.entry.act {
        _ if !asked.written.is_empty() => asked.written.as_str(),
        Act::Do(Command::Undo) => "Mod+Z",
        Act::Do(Command::Redo) => "Mod+Shift+Z",
        Act::Do(Command::Cut) => "Mod+X",
        Act::Do(Command::Copy) => "Mod+C",
        Act::Do(Command::Paste) => "Mod+V",
        Act::Do(Command::SelectAll) => "Mod+A",
        _ => return None,
    };
    let keys = written.split('+').map(|key| match key.trim() {
        key if key.eq_ignore_ascii_case("mod") => "Cmd",
        key if key.eq_ignore_ascii_case("meta") => "Cmd",
        key => key,
    });
    keys.collect::<Vec<_>>().join("+").parse().ok()
}

fn fill(menu: &Submenu, items: &[Asked]) -> muda::Result<()> {
    for asked in items {
        let entry = &asked.entry;
        if entry.line {
            menu.append(&PredefinedMenuItem::separator())?;
        }
        let (id, label, enabled) = (id_of(&entry.act), &entry.label, entry.enabled);
        let item: Box<dyn IsMenuItem> = match (&entry.act, entry.checked) {
            (Act::More, _) => {
                let inner = Submenu::new(label, enabled);
                fill(&inner, &asked.items)?;
                Box::new(inner)
            }
            (_, Some(checked)) => Box::new(CheckMenuItem::with_id(
                id,
                label,
                enabled,
                checked,
                keys_of(asked),
            )),
            _ => Box::new(MenuItem::with_id(id, label, enabled, keys_of(asked))),
        };
        menu.append(&*item)?;
    }
    Ok(())
}

/// Show it, in place of the one before. On the main thread.
pub fn show(bar: Option<&Bar>, title: &str) -> Result<muda::Menu, String> {
    static LISTEN: Once = Once::new();
    LISTEN.call_once(|| {
        MenuEvent::set_event_handler(Some(Arc::new(|event: MenuEvent| {
            if let Some(act) = act_of(event.id().as_ref()) {
                post(Post::Chosen(act));
            }
        })));
    });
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
            fill(&of, &title.items)?;
            menu.append(&of)?;
        }
        muda::Result::Ok(menu)
    };
    let menu = build().map_err(|error| error.to_string())?;
    menu.init_for_nsapp();
    Ok(menu)
}
