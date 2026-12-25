//! Menus the system draws: a Mac's menu bar (macmenu.rs), and what opens from
//! the icon by the clock (tray/tray_icon.rs) on Windows and on a Mac.

use std::sync::{Arc, Once};

use muda::accelerator::Accelerator;
use muda::{CheckMenuItem, IsMenuItem, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

use crate::menu::{self, Act};
use crate::menubar::Asked;
use crate::window::{post, Post};

pub fn id_of(act: &Act) -> String {
    match act {
        Act::App(id) => format!("app:{id}"),
        other => format!("{other:?}"),
    }
}

fn act_of(id: &str) -> Option<Act> {
    if let Some(id) = id.strip_prefix("app:") {
        return id.parse().ok().map(Act::App);
    }
    let known = [Act::Close, Act::Minimize, Act::Show, Act::Quit];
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

/// The items asked for, for `add` to put in their menu.
pub fn fill(
    items: &[Asked],
    add: &dyn Fn(&dyn IsMenuItem) -> muda::Result<()>,
) -> muda::Result<()> {
    for asked in items {
        let entry = &asked.entry;
        if entry.line {
            add(&PredefinedMenuItem::separator())?;
        }
        let (id, label, enabled) = (id_of(&entry.act), &entry.label, entry.enabled);
        let item: Box<dyn IsMenuItem> = match (&entry.act, entry.checked) {
            (Act::More, _) => {
                let inner = Submenu::new(label, enabled);
                fill(&asked.items, &|item| inner.append(item))?;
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
        add(&*item)?;
    }
    Ok(())
}

/// Hear what is chosen in them.
pub fn listen() {
    static LISTEN: Once = Once::new();
    LISTEN.call_once(|| {
        MenuEvent::set_event_handler(Some(Arc::new(|event: MenuEvent| {
            if let Some(act) = act_of(event.id().as_ref()) {
                post(Post::Chosen(act));
            }
        })));
    });
}
