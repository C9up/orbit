//! The menus the window draws: that of a text field or of the page's texts,
//! under the mouse's right button or the keyboard's menu key, and those of the
//! menu bar (menubar.rs). winit has none, and the systems' own would each need
//! code of its own.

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
pub const SIZE: f32 = 13.0;
/// Before the labels, when one of them has a check mark.
const MARKS: f32 = 18.0;

/// The texts' of the page.
const READING: [Command; 2] = [Command::Copy, Command::SelectAll];

pub const COMMANDS: [Command; 6] = [
    Command::Undo,
    Command::Redo,
    Command::Cut,
    Command::Copy,
    Command::Paste,
    Command::SelectAll,
];

pub fn is_light(ink: u32) -> bool {
    let [_, r, g, b] = ink.to_be_bytes().map(u32::from);
    r * 299 + g * 587 + b * 114 > 128 * 1000
}

/// What the user's language calls it.
pub fn label_of(command: Command, locale: &str) -> &'static str {
    let at = COMMANDS.iter().position(|known| *known == command);
    labels(locale)[at.unwrap_or(0)]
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

/// No suggestion, and Add to the dictionary.
fn spelling(locale: &str) -> [&'static str; 2] {
    let language = locale.split(['-', '_', '.']).next().unwrap_or("");
    match language.to_ascii_lowercase().as_str() {
        "fr" => ["Aucune suggestion", "Ajouter au dictionnaire"],
        "de" => ["Keine Vorschläge", "Zum Wörterbuch hinzufügen"],
        "es" => ["Sin sugerencias", "Añadir al diccionario"],
        "it" => ["Nessun suggerimento", "Aggiungi al dizionario"],
        "pt" => ["Sem sugestões", "Adicionar ao dicionário"],
        _ => ["No suggestions", "Add to dictionary"],
    }
}

pub const fn shortcut(command: Command) -> &'static str {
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

/// What an item does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// To the focused field, or to the page's texts.
    Do(Command),
    /// The app's own, by the number it gave it.
    App(i64),
    /// Write this instead of the wrong word the caret is in.
    Mend(String),
    /// This word is right.
    Learn(String),
    Close,
    Minimize,
    /// The app's window, closed or behind others.
    Show,
    Quit,
    /// It opens the menu it holds.
    More,
}

/// An item as it is asked for.
#[derive(Clone, Debug)]
pub struct Entry {
    pub act: Act,
    pub label: String,
    /// The keys written beside it.
    pub keys: String,
    pub enabled: bool,
    pub checked: Option<bool>,
    /// A line above it.
    pub line: bool,
    pub items: Vec<Entry>,
}

pub struct Item {
    pub entry: Entry,
    /// From the menu's corner.
    pub top: f32,
    pub text: Option<Layout<Ink>>,
    pub shortcut: Option<Layout<Ink>>,
}

/// The menu's colours, ARGB.
#[derive(Clone, Copy)]
pub struct Colors {
    pub ink: u32,
    pub muted: u32,
    pub faint: u32,
    pub background: u32,
    pub border: u32,
    pub chosen: u32,
}

impl Colors {
    pub const fn of(dark: bool) -> Colors {
        if dark {
            Colors {
                ink: 0xffe5_e7eb,
                muted: 0xff9c_a3af,
                faint: 0xff6b_7280,
                background: 0xff1f_2937,
                border: 0xff37_4151,
                chosen: 0xff37_4151,
            }
        } else {
            Colors {
                ink: 0xff11_1827,
                muted: 0xff6b_7280,
                faint: 0xff9c_a3af,
                background: 0xffff_ffff,
                border: 0xffd1_d5db,
                chosen: 0xffe5_e7eb,
            }
        }
    }
}

pub fn write(text: &str, color: u32) -> Option<Layout<Ink>> {
    text::layout(&text::encode(text, color, SIZE, 400, 0), f32::INFINITY)
}

pub struct Menu {
    /// The field it is of; None for the page's texts, and the menu bar's.
    pub tag: Option<i32>,
    /// x, y, width, height in the window.
    pub area: [f32; 4],
    pub items: Vec<Item>,
    /// The item under the mouse, or the one the arrows are on.
    pub chosen: Option<usize>,
    pub colors: Colors,
    /// Where the labels start.
    pub indent: f32,
    /// The menu open beside the chosen item.
    pub child: Option<Box<Menu>>,
    dark: bool,
    window: (f32, f32),
}

impl Menu {
    pub const ROW: f32 = ROW;
    pub const SIDE: f32 = SIDE;

    /// The menu of `field` for a click at (x, y), or for its caret there,
    /// `below` high, in a window of this size. `wrong`: the misspelt word it
    /// is on, and what could be written instead.
    pub fn open(
        tag: i32,
        field: &Field,
        at: (f32, f32),
        below: f32,
        window: (f32, f32),
        locale: &str,
        wrong: Option<(String, Vec<String>)>,
    ) -> Menu {
        let mut entries =
            wrong.map_or_else(Vec::new, |(word, fixes)| Menu::mending(word, fixes, locale));
        let first = entries.len();
        entries.extend(Menu::entries(&COMMANDS, |c| field.can(c), locale));
        entries[first].line = true;
        let dark = is_light(field.ink());
        Menu {
            tag: Some(tag),
            ..Menu::place(&entries, dark, at, below, window)
        }
    }

    /// The menu of the texts outside the fields, written in `ink`.
    pub fn read(copies: bool, ink: u32, at: (f32, f32), window: (f32, f32), locale: &str) -> Menu {
        let can = |command| command == Command::SelectAll || copies;
        let entries = Menu::entries(&READING, can, locale);
        Menu::place(&entries, is_light(ink), at, 0.0, window)
    }

    fn mending(word: String, fixes: Vec<String>, locale: &str) -> Vec<Entry> {
        let [none, learn] = spelling(locale);
        let entry = |act, label: &str| Entry {
            act,
            label: label.to_owned(),
            keys: String::new(),
            enabled: true,
            checked: None,
            line: false,
            items: Vec::new(),
        };
        let mend = |fix: &String| entry(Act::Mend(fix.clone()), fix);
        let mut all: Vec<Entry> = fixes.iter().map(mend).collect();
        if all.is_empty() {
            all.push(Entry {
                enabled: false,
                ..entry(Act::Mend(String::new()), none)
            });
        }
        all.push(Entry {
            line: true,
            ..entry(Act::Learn(word), learn)
        });
        all
    }

    fn entries(commands: &[Command], can: impl Fn(Command) -> bool, locale: &str) -> Vec<Entry> {
        let entry = |command: &Command| Entry {
            act: Act::Do(*command),
            label: label_of(*command, locale).to_owned(),
            keys: shortcut(*command).to_owned(),
            enabled: can(*command),
            checked: None,
            line: matches!(command, Command::Cut | Command::SelectAll),
            items: Vec::new(),
        };
        commands.iter().map(entry).collect()
    }

    /// The window does not know the app's colour scheme: light text is written
    /// on `dark`.
    pub fn place(
        entries: &[Entry],
        dark: bool,
        (x, y): (f32, f32),
        below: f32,
        window: (f32, f32),
    ) -> Menu {
        let colors = Colors::of(dark);
        let mut top = EDGE;
        let items: Vec<Item> = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                if entry.line && index > 0 {
                    top += LINE;
                }
                let at = top;
                top += ROW;
                let ink = |color| if entry.enabled { color } else { colors.faint };
                Item {
                    entry: entry.clone(),
                    top: at,
                    text: write(&entry.label, ink(colors.ink)),
                    shortcut: write(&entry.keys, ink(colors.muted)),
                }
            })
            .collect();
        let widest = |of: fn(&Item) -> &Option<Layout<Ink>>| {
            let widths = items.iter().filter_map(|item| of(item).as_ref());
            widths.map(Layout::width).fold(0.0, f32::max).ceil()
        };
        let marked = entries.iter().any(|entry| entry.checked.is_some());
        let indent = SIDE + if marked { MARKS } else { 0.0 };
        let width = indent + widest(|i| &i.text) + GAP + widest(|i| &i.shortcut) + SIDE;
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
        Menu {
            tag: None,
            area,
            items,
            chosen: None,
            colors,
            indent,
            child: None,
            dark,
            window,
        }
    }

    pub fn holds(&self, x: f32, y: f32) -> bool {
        let [left, top, width, height] = self.area;
        let within = (left..left + width).contains(&x) && (top..top + height).contains(&y);
        within || self.child.as_ref().is_some_and(|child| child.holds(x, y))
    }

    /// The mouse is at (x, y): it chooses what is under it, and opens the menu
    /// that holds. True when that changed.
    pub fn point(&mut self, x: f32, y: f32) -> bool {
        let out = !self.holds_itself(x, y);
        if let Some(child) = &mut self.child {
            // On its way there it leaves the item: the menu stays open.
            if out || child.holds(x, y) {
                return child.point(x, y);
            }
        }
        let (inside, y) = (self.holds_itself(x, y), y - self.area[1]);
        let on = self.items.iter().position(|item| {
            inside && item.entry.enabled && (item.top..item.top + ROW).contains(&y)
        });
        let changed = self.chosen != on;
        if changed {
            self.chosen = on;
            self.child = None;
            self.open_child();
        }
        changed
    }

    fn holds_itself(&self, x: f32, y: f32) -> bool {
        let [left, top, width, height] = self.area;
        (left..left + width).contains(&x) && (top..top + height).contains(&y)
    }

    /// The last menu opened, which has the keyboard.
    fn last(&mut self) -> &mut Menu {
        match self.child {
            Some(ref mut child) => child.last(),
            None => self,
        }
    }

    /// Open the menu of the chosen item, if it has one.
    fn open_child(&mut self) -> bool {
        let Some(item) = self.chosen.map(|at| &self.items[at]) else {
            return false;
        };
        if item.entry.act != Act::More {
            return false;
        }
        let [x, y, width, _] = self.area;
        // Its first row beside the item.
        let top = (y + item.top - EDGE).max(0.0);
        let beside = |x| Menu::place(&item.entry.items, self.dark, (x, top), 0.0, self.window);
        let mut child = beside(x + width - EDGE);
        let wide = child.area[2];
        if x + width - EDGE + wide > self.window.0 {
            child.area[0] = (x - wide + EDGE).max(0.0);
        }
        self.child = Some(Box::new(child));
        true
    }

    /// Into the menu of the chosen item, its first item chosen. False when it
    /// has none.
    pub fn enter(&mut self) -> bool {
        let menu = self.last();
        let opened = menu.open_child();
        if let Some(child) = &mut menu.child {
            child.end(false);
        }
        opened
    }

    /// Out of the last menu opened. False when there is but one.
    pub fn leave(&mut self) -> bool {
        match &mut self.child {
            Some(child) => {
                if !child.leave() {
                    self.child = None;
                }
                true
            }
            None => false,
        }
    }

    /// The next item that can be used, or the previous one; round the ends.
    pub fn step(&mut self, back: bool) {
        self.last().step_here(back);
    }

    fn step_here(&mut self, back: bool) {
        let count = self.items.len();
        if count == 0 {
            return;
        }
        let from = match (self.chosen, back) {
            (Some(at), _) => at,
            (None, false) => count - 1,
            (None, true) => 0,
        };
        let by = if back { count - 1 } else { 1 };
        self.chosen = (1..=count)
            .map(|n| (from + n * by) % count)
            .find(|at| self.items[*at].entry.enabled);
    }

    /// The first item that can be used, or the last.
    pub fn end(&mut self, last: bool) {
        let menu = self.last();
        menu.chosen = None;
        menu.step_here(last);
    }

    /// What the chosen item does; None too when it is in a menu above the last.
    pub fn act(&self) -> Option<Act> {
        match &self.child {
            Some(child) => child.act(),
            None => self.chosen.map(|at| self.items[at].entry.act.clone()),
        }
    }

    /// The menus open, this one first.
    pub fn open_ones(&self) -> Vec<&Menu> {
        let mut all = vec![self];
        while let Some(child) = all.last().and_then(|menu| menu.child.as_deref()) {
            all.push(child);
        }
        all
    }

    /// The item chosen in the last menu that has one, among those of all the
    /// open ones.
    pub fn chosen_of_all(&self) -> Option<usize> {
        let (mut before, mut chosen) = (0, None);
        for menu in self.open_ones() {
            chosen = menu.chosen.map(|at| before + at).or(chosen);
            before += menu.items.len();
        }
        chosen
    }

    /// Choose it by that number, if it can be used.
    pub fn choose_of_all(&mut self, index: usize) -> bool {
        let count = self.items.len();
        if index >= count {
            let child = self.child.as_mut();
            return child.is_some_and(|child| child.choose_of_all(index - count));
        }
        let enabled = self.items[index].entry.enabled;
        if enabled && self.chosen != Some(index) {
            self.chosen = Some(index);
            self.child = None;
        }
        enabled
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

    fn command_of(act: &Act) -> Command {
        match act {
            Act::Do(command) => *command,
            other => panic!("{other:?} is no command"),
        }
    }

    fn chosen(menu: &Menu) -> Option<Command> {
        menu.act().as_ref().map(command_of)
    }

    fn enabled(menu: &Menu) -> Vec<Command> {
        let items = menu.items.iter().filter(|item| item.entry.enabled);
        items.map(|item| command_of(&item.entry.act)).collect()
    }

    #[test]
    fn offers_what_the_field_can_do_now() {
        let mut f = field(json!({}));
        let open = |f: &Field| Menu::open(2, f, (10.0, 10.0), 0.0, WINDOW, "en", None);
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
        let labels: Vec<_> = open(true)
            .items
            .iter()
            .map(|item| item.entry.label.clone())
            .collect();
        assert_eq!(labels, ["Copier", "Tout sélectionner"]);
        assert_eq!(open(true).tag, None);
    }

    #[test]
    fn stays_in_the_window() {
        let f = field(json!({}));
        let area = |at, below, window| Menu::open(2, &f, at, below, window, "en", None).area;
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
        let mut menu = Menu::open(2, &f, (10.0, 10.0), 0.0, WINDOW, "en", None);
        let mut walk = |back| {
            menu.step(back);
            chosen(&menu).unwrap()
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
        assert_eq!(chosen(&menu), Some(Command::Undo));
        menu.end(true);
        assert_eq!(chosen(&menu), Some(Command::SelectAll));
    }

    #[test]
    fn the_mouse_chooses_what_it_is_over() {
        let f = field(json!({}));
        let mut menu = Menu::open(2, &f, (10.0, 10.0), 0.0, WINDOW, "en", None);
        let row = |menu: &Menu, at: usize| 10.0 + menu.items[at].top + 5.0;
        menu.point(20.0, row(&menu, 4));
        assert_eq!(chosen(&menu), Some(Command::Paste));
        // Copy is there, and has nothing to copy.
        menu.point(20.0, row(&menu, 3));
        assert_eq!(chosen(&menu), None);
        menu.point(5.0, row(&menu, 4));
        assert_eq!(chosen(&menu), None);
    }

    #[test]
    fn speaks_the_system_s_language() {
        let f = field(json!({}));
        let cut = |locale| {
            Menu::open(2, &f, (0.0, 0.0), 0.0, WINDOW, locale, None).items[2]
                .entry
                .label
                .clone()
        };
        assert_eq!(
            ["fr-CH", "fr", "de_DE.UTF-8", "C", "ja-JP"].map(cut),
            ["Couper", "Couper", "Ausschneiden", "Cut", "Cut"]
        );
    }

    #[test]
    fn a_wrong_word_s_menu_starts_with_what_to_write() {
        let f = field(json!({}));
        let open = |fixes: &[&str]| {
            let fixes = fixes.iter().map(|fix| (*fix).to_owned()).collect();
            let wrong = Some(("chta".to_owned(), fixes));
            Menu::open(2, &f, (0.0, 0.0), 0.0, WINDOW, "fr", wrong)
        };
        let mut menu = open(&["chat", "tcha"]);
        assert_eq!(menu.items.len(), 9);
        menu.end(false);
        assert_eq!(menu.act(), Some(Act::Mend("chat".to_owned())));
        assert_eq!(menu.items[2].entry.act, Act::Learn("chta".to_owned()));
        assert!(menu.items[3].entry.line);
        let mut menu = open(&[]);
        assert_eq!(menu.items[0].entry.label, "Aucune suggestion");
        menu.end(false);
        assert_eq!(menu.act(), Some(Act::Learn("chta".to_owned())));
    }

    fn entry(act: Act, items: Vec<Entry>) -> Entry {
        Entry {
            label: format!("{act:?}"),
            act,
            keys: String::new(),
            enabled: true,
            checked: None,
            line: false,
            items,
        }
    }

    fn nested() -> Menu {
        let inner = vec![entry(Act::App(2), vec![]), entry(Act::App(3), vec![])];
        let entries = [entry(Act::App(1), vec![]), entry(Act::More, inner)];
        Menu::place(&entries, false, (10.0, 10.0), 0.0, WINDOW)
    }

    #[test]
    fn a_menu_opens_from_an_item_with_the_keyboard() {
        let mut menu = nested();
        menu.end(false);
        assert!(!menu.enter());
        menu.step(false);
        assert_eq!(menu.act(), Some(Act::More));
        assert!(menu.enter());
        assert_eq!(menu.act(), Some(Act::App(2)));
        menu.step(false);
        assert_eq!(menu.act(), Some(Act::App(3)));
        // The last of the four items shown.
        assert_eq!(menu.chosen_of_all(), Some(3));
        assert!(menu.leave());
        assert_eq!(menu.act(), Some(Act::More));
        assert!(!menu.leave());
    }

    #[test]
    fn a_menu_opens_from_an_item_under_the_mouse() {
        let mut menu = nested();
        let y = |menu: &Menu, at: usize| menu.area[1] + menu.items[at].top + 5.0;
        assert!(menu.point(20.0, y(&menu, 1)));
        let child = menu.child.as_deref().unwrap();
        let (x, inside) = (child.area[0] + 20.0, y(child, 1));
        assert!(child.area[0] > 20.0);
        // Out of both on the way: it stays open.
        menu.point(1.0, 590.0);
        assert!(menu.child.is_some());
        assert!(menu.point(x, inside));
        assert_eq!(menu.act(), Some(Act::App(3)));
        assert!(menu.holds(x, inside));
        assert!(menu.point(20.0, y(&menu, 0)));
        assert!(menu.child.is_none());
        assert_eq!(menu.act(), Some(Act::App(1)));
        assert!(menu.choose_of_all(1) && !menu.choose_of_all(2));
    }
}
