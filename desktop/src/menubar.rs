//! The app's menu bar (js/menubar.ts). The window draws it above the app on
//! Linux and Windows, and answers for it: it opens while the app's JS is
//! busy. A Mac has its own (macmenu.rs).

use parley::Layout;
use serde_json::Value;
use winit::event::KeyEvent;
use winit::keyboard::ModifiersState;

use crate::field::Command;
use crate::keyboard::Shortcut;
use crate::menu::{self, Act, Colors, Entry, Menu};
use crate::text::Ink;

pub const HEIGHT: f32 = 30.0;
/// Beside a title, and before the first.
const SIDE: f32 = 10.0;
const EDGE: f32 = 4.0;

/// An item as the app asked for it.
#[derive(Clone, Debug)]
pub struct Asked {
    pub entry: Entry,
    pub shortcut: Option<Shortcut>,
    /// As written, for the Mac's own menu.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub written: String,
    pub items: Vec<Asked>,
}

pub struct Title {
    pub label: String,
    pub left: f32,
    pub width: f32,
    pub text: Option<Layout<Ink>>,
    pub items: Vec<Asked>,
}

pub struct Bar {
    pub titles: Vec<Title>,
    /// The title whose menu is open.
    pub open: Option<usize>,
    /// The one under the mouse.
    pub over: Option<usize>,
    pub colors: Colors,
    dark: bool,
}

fn language(locale: &str) -> String {
    let language = locale.split(['-', '_', '.']).next().unwrap_or("");
    language.to_ascii_lowercase()
}

/// Close, Minimize, Show and Quit.
fn labels(locale: &str) -> [&'static str; 4] {
    match language(locale).as_str() {
        "fr" => [
            "Fermer la fenêtre",
            "Réduire",
            "Afficher la fenêtre",
            "Quitter",
        ],
        "de" => [
            "Fenster schließen",
            "Minimieren",
            "Fenster anzeigen",
            "Beenden",
        ],
        "es" => ["Cerrar ventana", "Minimizar", "Mostrar ventana", "Salir"],
        "it" => [
            "Chiudi finestra",
            "Riduci a icona",
            "Mostra finestra",
            "Esci",
        ],
        "pt" => ["Fechar janela", "Minimizar", "Mostrar janela", "Sair"],
        _ => ["Close window", "Minimize", "Show window", "Quit"],
    }
}

#[cfg(target_os = "macos")]
pub fn quit_label() -> &'static str {
    labels(&sys_locale::get_locale().unwrap_or_default())[3]
}

/// What a `role` does, its label, and the keys it has unless it is given some.
fn role(name: &str, locale: &str) -> Option<(Act, &'static str, &'static str)> {
    let [close, minimize, show, quit] = labels(locale);
    let command = match name {
        "undo" => Command::Undo,
        "redo" => Command::Redo,
        "cut" => Command::Cut,
        "copy" => Command::Copy,
        "paste" => Command::Paste,
        "selectAll" => Command::SelectAll,
        "close" => return Some((Act::Close, close, "Mod+W")),
        "minimize" => return Some((Act::Minimize, minimize, "")),
        "show" => return Some((Act::Show, show, "")),
        "quit" => return Some((Act::Quit, quit, "Mod+Q")),
        _ => return None,
    };
    Some((Act::Do(command), menu::label_of(command, locale), ""))
}

/// The items of a menu.
pub fn read(said: &Value, locale: &str) -> Result<Vec<Asked>, String> {
    let mut line = false;
    let mut out = Vec::new();
    for item in said.as_array().map_or(&[][..], Vec::as_slice) {
        if item.as_str() == Some("separator") {
            line = true;
            continue;
        }
        let name = item["role"].as_str();
        let known = name.map(|name| role(name, locale).ok_or(format!("“{name}” is no role")));
        let known = known.transpose()?;
        let items = read(&item["items"], locale)?;
        let label = item["label"].as_str();
        let written = item["shortcut"].as_str();
        let written = written.or(known.as_ref().map(|(_, _, keys)| *keys));
        let written = written.unwrap_or("").to_owned();
        let shortcut = Some(written.as_str()).filter(|keys| !keys.is_empty());
        let shortcut = shortcut.map(Shortcut::read).transpose()?;
        let act = if item["items"].is_array() {
            Act::More
        } else if let Some((act, ..)) = &known {
            act.clone()
        } else {
            Act::App(item["id"].as_i64().unwrap_or(0))
        };
        let keys = match (&shortcut, &act) {
            (Some(shortcut), _) => shortcut.shown(),
            // The fields' own.
            (None, Act::Do(command)) => menu::shortcut(*command).to_owned(),
            _ => String::new(),
        };
        let label = label.or(known.map(|(_, label, _)| label)).unwrap_or("");
        out.push(Asked {
            entry: Entry {
                act,
                label: label.to_owned(),
                keys,
                enabled: !item["disabled"].as_bool().unwrap_or(false),
                checked: item["checked"].as_bool(),
                line: std::mem::take(&mut line),
                items: Vec::new(),
            },
            shortcut,
            written,
            items,
        });
    }
    Ok(out)
}

/// `can`: whether a command has something to act on now.
fn entries(asked: &[Asked], can: &dyn Fn(Command) -> bool) -> Vec<Entry> {
    let entry = |asked: &Asked| {
        let mut entry = asked.entry.clone();
        if let Act::Do(command) = entry.act {
            entry.enabled &= can(command);
        }
        entry.items = entries(&asked.items, can);
        entry.enabled &= entry.act != Act::More || !entry.items.is_empty();
        entry
    };
    asked.iter().map(entry).collect()
}

fn find(
    asked: &[Asked],
    event: &KeyEvent,
    modifiers: ModifiersState,
    in_field: bool,
) -> Option<Act> {
    asked.iter().filter(|a| a.entry.enabled).find_map(|asked| {
        let shortcut = asked.shortcut.as_ref();
        if shortcut.is_some_and(|keys| keys.typed(event, modifiers, in_field)) {
            return Some(asked.entry.act.clone());
        }
        find(&asked.items, event, modifiers, in_field)
    })
}

impl Bar {
    /// `{ dark, menus: [{ label, items }] }`; None when there are no menus.
    pub fn read(said: &Value, locale: &str) -> Result<Option<Bar>, String> {
        let dark = said["dark"].as_bool().unwrap_or(false);
        let colors = Colors::of(dark);
        let mut left = EDGE;
        let mut titles = Vec::new();
        for menu in said["menus"].as_array().map_or(&[][..], Vec::as_slice) {
            let label = menu["label"].as_str().unwrap_or("").to_owned();
            let text = menu::write(&label, colors.ink);
            let width = text.as_ref().map_or(0.0, |text| text.width().ceil()) + 2.0 * SIDE;
            titles.push(Title {
                items: read(&menu["items"], locale)?,
                label,
                left,
                width,
                text,
            });
            left += width;
        }
        Ok((!titles.is_empty()).then_some(Bar {
            titles,
            open: None,
            over: None,
            colors,
            dark,
        }))
    }

    /// The title at (x, y), `y` from the app's top: the bar is above it.
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        let on = |title: &Title| (title.left..title.left + title.width).contains(&x);
        self.titles
            .iter()
            .position(on)
            .filter(|_| (-HEIGHT..0.0).contains(&y))
    }

    pub const SIDE: f32 = SIDE;

    /// The title whose first letter this is.
    pub fn lettered(&self, typed: &str) -> Option<usize> {
        let first = typed.to_lowercase().chars().next()?;
        let starts = |title: &Title| title.label.to_lowercase().starts_with(first);
        self.titles.iter().position(starts)
    }

    /// The menu of a title, right under the bar.
    pub fn menu(&self, at: usize, can: &dyn Fn(Command) -> bool, window: (f32, f32)) -> Menu {
        let title = &self.titles[at];
        let entries = entries(&title.items, can);
        Menu::place(&entries, self.dark, (title.left, 0.0), 0.0, window)
    }

    /// What the keys typed ask for, if they are one of its shortcuts.
    pub fn typed(
        &self,
        event: &KeyEvent,
        modifiers: ModifiersState,
        in_field: bool,
    ) -> Option<Act> {
        let titles = self.titles.iter();
        titles
            .map(|title| &title.items)
            .find_map(|items| find(items, event, modifiers, in_field))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bar() -> Bar {
        let said = json!({ "menus": [
            { "label": "File", "items": [
                { "label": "Save", "shortcut": "Ctrl+Shift+S", "id": 4 },
                { "label": "Recent", "items": [{ "label": "a.txt", "id": 5 }] },
                { "label": "None", "items": [] },
                "separator",
                { "role": "quit" },
            ] },
            { "label": "Édition", "items": [
                { "role": "copy" },
                { "role": "paste", "label": "Insert", "disabled": true },
                { "label": "Wrap", "checked": true, "id": 6 },
            ] },
        ] });
        Bar::read(&said, "fr").unwrap().unwrap()
    }

    #[test]
    fn reads_what_the_app_asks_for() {
        let bar = bar();
        let menu = bar.menu(0, &|_| true, (400.0, 600.0));
        let shown: Vec<_> = menu
            .items
            .iter()
            .map(|item| {
                let entry = &item.entry;
                (
                    entry.label.as_str(),
                    entry.keys.as_str(),
                    entry.enabled,
                    entry.line,
                )
            })
            .collect();
        let quit = if cfg!(target_os = "macos") {
            "Super+Q"
        } else {
            "Ctrl+Q"
        };
        assert_eq!(
            shown,
            [
                ("Save", "Ctrl+Shift+S", true, false),
                ("Recent", "", true, false),
                ("None", "", false, false),
                ("Quitter", quit, true, true),
            ]
        );
        assert_eq!(menu.area[..2], [bar.titles[0].left, 0.0]);
    }

    #[test]
    fn its_commands_are_what_can_be_done_now() {
        let bar = bar();
        let enabled = |can: bool| {
            let menu = bar.menu(1, &|_| can, (400.0, 600.0));
            let items = menu.items.iter();
            items.map(|item| item.entry.enabled).collect::<Vec<_>>()
        };
        assert_eq!(enabled(true), [true, false, true]);
        assert_eq!(enabled(false), [false, false, true]);
        assert_eq!(bar.titles[1].items[0].entry.label, "Copier");
        assert_eq!(bar.titles[1].items[1].entry.label, "Insert");
    }

    #[test]
    fn finds_a_title() {
        let bar = bar();
        let second = bar.titles[1].left + 3.0;
        assert_eq!(bar.at(second, -5.0), Some(1));
        assert_eq!(bar.at(second, 5.0), None);
        assert_eq!(bar.at(390.0, -5.0), None);
        assert_eq!(bar.lettered("é"), Some(1));
        assert_eq!(bar.lettered("x"), None);
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        let read = |item: Value| {
            Bar::read(
                &json!({ "menus": [{ "label": "A", "items": [item] }] }),
                "en",
            )
            .map(|_| ())
        };
        assert!(read(json!({ "role": "explode" })).is_err());
        assert!(read(json!({ "label": "x", "shortcut": "Hyper+S" })).is_err());
        assert!(Bar::read(&json!({ "menus": [] }), "en").unwrap().is_none());
    }
}
