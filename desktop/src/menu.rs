//! The menu of a text field, under the mouse's right button or the keyboard's
//! menu key. The window draws it: winit has none, and the systems' own would
//! each need code of its own.

use parley::Layout;

use crate::field::{Command, Field};
use crate::text::{self, Ink};

const ROW: f32 = 28.0;
/// The line between two groups, with the room around it.
const LINE: f32 = 9.0;
/// Above the first row and under the last.
const EDGE: f32 = 4.0;
/// Beside the texts, and at least between a label and its shortcut.
const SIDE: f32 = 12.0;
const GAP: f32 = 32.0;
const SIZE: f32 = 13.0;

/// The texts' of the page.
const READING: [Command; 2] = [Command::Copy, Command::SelectAll];

const COMMANDS: [Command; 6] = [
    Command::Undo,
    Command::Redo,
    Command::Cut,
    Command::Copy,
    Command::Paste,
    Command::SelectAll,
];

fn is_light(ink: u32) -> bool {
    let [_, r, g, b] = ink.to_be_bytes().map(u32::from);
    r * 299 + g * 587 + b * 114 > 128 * 1000
}

/// In `COMMANDS`' order.
fn labels(locale: &str) -> [&'static str; 6] {
    let language = locale.split(['-', '_', '.']).next().unwrap_or("");
    match language.to_ascii_lowercase().as_str() {
        "fr" => [
            "Annuler",
            "Rétablir",
            "Couper",
            "Copier",
            "Coller",
            "Tout sélectionner",
        ],
        "de" => [
            "Rückgängig",
            "Wiederholen",
            "Ausschneiden",
            "Kopieren",
            "Einfügen",
            "Alles auswählen",
        ],
        "es" => [
            "Deshacer",
            "Rehacer",
            "Cortar",
            "Copiar",
            "Pegar",
            "Seleccionar todo",
        ],
        "it" => [
            "Annulla",
            "Ripeti",
            "Taglia",
            "Copia",
            "Incolla",
            "Seleziona tutto",
        ],
        "pt" => [
            "Desfazer",
            "Refazer",
            "Recortar",
            "Copiar",
            "Colar",
            "Selecionar tudo",
        ],
        _ => ["Undo", "Redo", "Cut", "Copy", "Paste", "Select all"],
    }
}

const fn shortcut(command: Command) -> &'static str {
    if cfg!(target_os = "macos") {
        match command {
            Command::Undo => "⌘Z",
            Command::Redo => "⇧⌘Z",
            Command::Cut => "⌘X",
            Command::Copy => "⌘C",
            Command::Paste => "⌘V",
            Command::SelectAll => "⌘A",
        }
    } else {
        match command {
            Command::Undo => "Ctrl+Z",
            Command::Redo => "Ctrl+Y",
            Command::Cut => "Ctrl+X",
            Command::Copy => "Ctrl+C",
            Command::Paste => "Ctrl+V",
            Command::SelectAll => "Ctrl+A",
        }
    }
}

pub struct Item {
    pub command: Command,
    pub label: &'static str,
    pub enabled: bool,
    /// From the menu's corner.
    pub top: f32,
    pub text: Option<Layout<Ink>>,
    pub shortcut: Option<Layout<Ink>>,
}

/// The menu's colours, ARGB.
pub struct Colors {
    pub background: u32,
    pub border: u32,
    pub chosen: u32,
}

pub struct Menu {
    /// The field it is of; None for the page's texts.
    pub tag: Option<i32>,
    /// x, y, width, height in the window.
    pub area: [f32; 4],
    pub items: Vec<Item>,
    /// The item under the mouse, or the one the arrows are on.
    pub chosen: Option<usize>,
    pub colors: Colors,
}

impl Menu {
    pub const ROW: f32 = ROW;
    pub const SIDE: f32 = SIDE;

    /// The menu of `field` for a click at (x, y), or for its caret there,
    /// `below` high, in a window of this size.
    pub fn open(
        tag: i32,
        field: &Field,
        (x, y): (f32, f32),
        below: f32,
        window: (f32, f32),
        locale: &str,
    ) -> Menu {
        let can = COMMANDS.map(|command| Some(field.can(command)));
        let dark = is_light(field.ink());
        Menu::place(Some(tag), can, dark, (x, y), below, window, locale)
    }

    /// The menu of the texts outside the fields, written in `ink`.
    pub fn read(copies: bool, ink: u32, at: (f32, f32), window: (f32, f32), locale: &str) -> Menu {
        let can = COMMANDS.map(|command| {
            let able = command == Command::SelectAll || copies;
            READING.contains(&command).then_some(able)
        });
        Menu::place(None, can, is_light(ink), at, 0.0, window, locale)
    }

    /// `can`: for each command, whether it can be used; None leaves it out.
    /// The window does not know the app's colour scheme: light text is written
    /// on `dark`.
    fn place(
        tag: Option<i32>,
        can: [Option<bool>; 6],
        dark: bool,
        (x, y): (f32, f32),
        below: f32,
        window: (f32, f32),
        locale: &str,
    ) -> Menu {
        let (ink, muted, faint) = if dark {
            (0xffe5_e7eb, 0xff9c_a3af, 0xff6b_7280)
        } else {
            (0xff11_1827, 0xff6b_7280, 0xff9c_a3af)
        };
        let write = |text: &str, color| {
            text::layout(&text::encode(text, color, SIZE, 400, 0), f32::INFINITY)
        };
        let mut top = EDGE;
        let items: Vec<Item> = COMMANDS
            .into_iter()
            .zip(labels(locale))
            .zip(can)
            .filter_map(|(named, can)| Some((named, can?)))
            .map(|((command, label), enabled)| {
                if matches!(command, Command::Cut | Command::SelectAll) {
                    top += LINE;
                }
                let at = top;
                top += ROW;
                Item {
                    command,
                    label,
                    enabled,
                    top: at,
                    text: write(label, if enabled { ink } else { faint }),
                    shortcut: write(shortcut(command), if enabled { muted } else { faint }),
                }
            })
            .collect();
        let widest = |of: fn(&Item) -> &Option<Layout<Ink>>| {
            let widths = items.iter().filter_map(|item| of(item).as_ref());
            widths.map(Layout::width).fold(0.0, f32::max).ceil()
        };
        let width = widest(|i| &i.text) + GAP + widest(|i| &i.shortcut) + SIDE * 2.0;
        let height = top + EDGE;
        // To the left, or above, where it would leave the window.
        let left = if x + width > window.0 { x - width } else { x };
        let under = y + below;
        let up = if under + height > window.1 {
            y - height
        } else {
            under
        };
        let hold = |at: f32, room: f32| at.min(room).max(0.0);
        let area = [
            hold(left, window.0 - width),
            hold(up, window.1 - height),
            width,
            height,
        ];
        let colors = if dark {
            Colors {
                background: 0xff1f_2937,
                border: 0xff37_4151,
                chosen: 0xff37_4151,
            }
        } else {
            Colors {
                background: 0xffff_ffff,
                border: 0xffd1_d5db,
                chosen: 0xffe5_e7eb,
            }
        };
        Menu {
            tag,
            area,
            items,
            chosen: None,
            colors,
        }
    }

    pub fn holds(&self, x: f32, y: f32) -> bool {
        let [left, top, width, height] = self.area;
        (left..left + width).contains(&x) && (top..top + height).contains(&y)
    }

    /// The mouse is at (x, y): it chooses what is under it.
    pub fn point(&mut self, x: f32, y: f32) {
        let y = y - self.area[1];
        let inside = self.holds(x, y + self.area[1]);
        self.chosen = self
            .items
            .iter()
            .position(|item| inside && item.enabled && (item.top..item.top + ROW).contains(&y));
    }

    /// The next item that can be used, or the previous one; round the ends.
    pub fn step(&mut self, back: bool) {
        let count = self.items.len();
        let from = match (self.chosen, back) {
            (Some(at), _) => at,
            (None, false) => count - 1,
            (None, true) => 0,
        };
        let by = if back { count - 1 } else { 1 };
        self.chosen = (1..=count)
            .map(|n| (from + n * by) % count)
            .find(|at| self.items[*at].enabled);
    }

    /// The first item that can be used, or the last.
    pub fn end(&mut self, last: bool) {
        self.chosen = None;
        self.step(last);
    }

    pub fn command(&self) -> Option<Command> {
        self.chosen.map(|at| self.items[at].command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const WINDOW: (f32, f32) = (400.0, 600.0);

    fn field(props: serde_json::Value) -> Field {
        let mut field = Field::default();
        field.apply(&props);
        field.arrange(200.0, 40.0);
        field
    }

    fn enabled(menu: &Menu) -> Vec<Command> {
        let items = menu.items.iter().filter(|item| item.enabled);
        items.map(|item| item.command).collect()
    }

    #[test]
    fn offers_what_the_field_can_do_now() {
        let mut f = field(json!({}));
        let open = |f: &Field| Menu::open(2, f, (10.0, 10.0), 0.0, WINDOW, "en");
        assert_eq!(enabled(&open(&f)), [Command::Paste]);
        f.insert("hello");
        assert_eq!(
            enabled(&open(&f)),
            [Command::Undo, Command::Paste, Command::SelectAll]
        );
        f.select_all();
        let all = [
            Command::Undo,
            Command::Cut,
            Command::Copy,
            Command::Paste,
            Command::SelectAll,
        ];
        assert_eq!(enabled(&open(&f)), all);
        let mut secret = field(json!({ "secure": true, "text": "hunter2", "textVersion": 1 }));
        secret.select_all();
        assert_eq!(
            enabled(&open(&secret)),
            [Command::Paste, Command::SelectAll]
        );
    }

    #[test]
    fn of_the_page_it_copies_and_selects_all() {
        let open = |copies| Menu::read(copies, 0xff00_0000, (10.0, 10.0), WINDOW, "fr");
        assert_eq!(enabled(&open(true)), [Command::Copy, Command::SelectAll]);
        assert_eq!(enabled(&open(false)), [Command::SelectAll]);
        let labels: Vec<_> = open(true).items.iter().map(|item| item.label).collect();
        assert_eq!(labels, ["Copier", "Tout sélectionner"]);
        assert_eq!(open(true).tag, None);
    }

    #[test]
    fn stays_in_the_window() {
        let f = field(json!({}));
        let area = |at, below, window| Menu::open(2, &f, at, below, window, "en").area;
        let [x, y, w, h] = area((10.0, 10.0), 0.0, WINDOW);
        assert_eq!((x, y), (10.0, 10.0));
        let [x, y, ..] = area((395.0, 590.0), 0.0, WINDOW);
        assert_eq!((x, y), (395.0 - w, 590.0 - h));
        // Under a caret, or above it.
        assert_eq!(area((10.0, 10.0), 20.0, WINDOW)[1], 30.0);
        assert_eq!(area((10.0, 500.0), 20.0, WINDOW)[1], 500.0 - h);
        // No room anywhere: its top shows.
        assert_eq!(area((50.0, 50.0), 0.0, (60.0, 60.0))[..2], [0.0, 0.0]);
    }

    #[test]
    fn the_arrows_skip_what_cannot_be_used_and_go_round() {
        let mut f = field(json!({}));
        f.insert("hello");
        let mut menu = Menu::open(2, &f, (10.0, 10.0), 0.0, WINDOW, "en");
        let mut walk = |back| {
            menu.step(back);
            menu.command().unwrap()
        };
        assert_eq!(
            [walk(false), walk(false), walk(false), walk(false)],
            [
                Command::Undo,
                Command::Paste,
                Command::SelectAll,
                Command::Undo
            ]
        );
        assert_eq!(walk(true), Command::SelectAll);
        menu.end(false);
        assert_eq!(menu.command(), Some(Command::Undo));
        menu.end(true);
        assert_eq!(menu.command(), Some(Command::SelectAll));
    }

    #[test]
    fn the_mouse_chooses_what_it_is_over() {
        let f = field(json!({}));
        let mut menu = Menu::open(2, &f, (10.0, 10.0), 0.0, WINDOW, "en");
        let row = |menu: &Menu, at: usize| 10.0 + menu.items[at].top + 5.0;
        menu.point(20.0, row(&menu, 4));
        assert_eq!(menu.command(), Some(Command::Paste));
        // Copy is there, and has nothing to copy.
        menu.point(20.0, row(&menu, 3));
        assert_eq!(menu.command(), None);
        menu.point(5.0, row(&menu, 4));
        assert_eq!(menu.command(), None);
    }

    #[test]
    fn speaks_the_system_s_language() {
        let f = field(json!({}));
        let cut = |locale| Menu::open(2, &f, (0.0, 0.0), 0.0, WINDOW, locale).items[2].label;
        assert_eq!(
            ["fr-CH", "fr", "de_DE.UTF-8", "C", "ja-JP"].map(cut),
            ["Couper", "Couper", "Ausschneiden", "Cut", "Cut"]
        );
    }
}
