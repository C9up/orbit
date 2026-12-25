//! A text field: `<input>` and `<textarea>`, what OrbitInput.kt is on
//! Android. The field owns its text while the user types: each change goes to
//! JS, and JS's value comes back only with a newer `textVersion`, so typing
//! never waits for JS and the caret never jumps.
//!
//! parley's editor holds the text, the selection and the IME's composition.
//! A password's editor holds dots alone, and `secret` what they stand for.

use std::ops::Range;

use parley::editing::PlainEditorDriver;
use parley::editing::{Cursor, Selection};
use parley::{
    Affinity, Alignment, BoundingBox, FontFamily, FontStyle, FontWeight, GenericFamily, Layout,
    PlainEditor, StyleProperty,
};
use serde_json::Value;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::text::{self, Ink};

const DOT: &str = "•";
/// How many edits can be undone.
const PASTS: usize = 200;
const CARET_WIDTH: f32 = 1.5;

type Driver<'a> = PlainEditorDriver<'a, Ink>;

pub trait Clipboard {
    fn read(&mut self) -> Option<String>;
    fn write(&mut self, text: String);
    /// Hand the files it holds, an image included, to the app; false when it
    /// holds none.
    fn files(&mut self) -> bool {
        false
    }
}

/// What a key did.
#[derive(Debug, PartialEq, Eq)]
pub enum Pressed {
    /// Not for a field.
    Ignored,
    Done,
    /// Enter in a field of one line.
    Submit,
}

/// What a field's menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// Edits of one kind in a row are undone at once.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Typing,
    Deleting,
    Other,
}

struct Past {
    value: String,
    /// The selection's anchor and focus.
    selection: (usize, usize),
}

/// The words found wrong, in the text they were found in.
#[derive(Default)]
struct Spelling {
    /// The last text sent to be checked.
    asked: String,
    text: String,
    wrong: Vec<Range<usize>>,
}

impl Spelling {
    /// The text is `now`: keep the words that were not touched, where they are.
    fn follow(&mut self, now: &str) {
        if self.text == now {
            return;
        }
        let same = |(a, b): &(char, char)| a == b;
        let length = |c: (char, char)| c.0.len_utf8();
        let was = &self.text;
        let before: usize = was
            .chars()
            .zip(now.chars())
            .take_while(same)
            .map(length)
            .sum();
        let room = was.len().min(now.len()) - before;
        let mut after = 0;
        for (a, b) in was.chars().rev().zip(now.chars().rev()) {
            if a != b || after + a.len_utf8() > room {
                break;
            }
            after += a.len_utf8();
        }
        let (old, new) = (was.len(), now.len());
        // Beside what changed, it is the same word if a space parts them.
        let parted = |c: Option<char>| c.is_none_or(char::is_whitespace);
        let left = parted(now[..new - after].chars().next_back());
        let right = parted(now[before..].chars().next());
        self.wrong.retain_mut(|range| {
            let from = old - after;
            if range.start > from || (range.start == from && left) {
                *range = range.start + new - old..range.end + new - old;
                return true;
            }
            range.end < before || (range.end == before && right)
        });
        now.clone_into(&mut self.text);
    }
}

pub struct Field {
    editor: PlainEditor<Ink>,
    secret: Option<String>,
    pub multiline: bool,
    pub editable: bool,
    /// Its spelling is checked, and what was found.
    checks: bool,
    spelling: Spelling,
    /// The app listens to `@paste`: files go to it.
    takes_files: bool,
    max_length: usize,
    /// Left, top, right, bottom.
    padding: [f32; 4],
    align: Alignment,
    placeholder: Vec<u8>,
    placeholder_layout: Option<Layout<Ink>>,
    version: i64,
    /// The value JS knows.
    reported: String,
    undo: Vec<Past>,
    redo: Vec<Past>,
    last: Option<(Edit, usize)>,
    /// The view's size, and how far its text is scrolled in it.
    size: (f32, f32),
    scroll: (f32, f32),
    /// The width and the alignment the editor was given.
    lines: Option<(Option<f32>, Alignment)>,
    /// The caret moved: bring it into view.
    follow: bool,
    /// ARGB.
    ink: u32,
}

/// `maxlength` counts UTF-16 units.
fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The first `room` UTF-16 units of `text`, no character cut.
fn fitting(text: &str, room: usize) -> &str {
    let mut left = room;
    let end = text.char_indices().find_map(|(at, c)| {
        let over = c.len_utf16() > left;
        left = left.saturating_sub(c.len_utf16());
        over.then_some(at)
    });
    &text[..end.unwrap_or(text.len())]
}

/// The byte where character `index` of `text` starts.
fn byte_of(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(at, _)| at)
}

impl Default for Field {
    fn default() -> Self {
        let mut editor = PlainEditor::new(14.0);
        // Laid out in dp and scaled when drawn: whole dp are not whole px.
        editor.set_quantize(false);
        Field {
            editor,
            secret: None,
            multiline: false,
            editable: true,
            checks: false,
            spelling: Spelling::default(),
            takes_files: false,
            max_length: 0,
            padding: [0.0; 4],
            align: Alignment::Start,
            placeholder: Vec::new(),
            placeholder_layout: None,
            version: -1,
            reported: String::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
            size: (0.0, 0.0),
            scroll: (0.0, 0.0),
            lines: None,
            follow: false,
            ink: 0xff00_0000,
        }
    }
}

impl Field {
    /// orbit-host's INPUT payload.
    pub fn apply(&mut self, props: &Value) {
        let string = |key: &str| props[key].as_str().unwrap_or("");
        let flag = |key: &str| props[key].as_bool().unwrap_or(false);
        let color = |key: &str, or: u32| props[key].as_i64().map_or(or, |c| c as u32);
        let size = props["fontSize"].as_f64().unwrap_or(14.0) as f32;
        let ink = color("color", 0xff00_0000);
        self.ink = ink;
        let weight = match string("fontWeight") {
            "bold" => 700.0,
            weight => weight.parse().unwrap_or(400.0),
        };
        let italic = string("fontStyle") == "italic";

        let styles = self.editor.edit_styles();
        styles.insert(StyleProperty::FontFamily(if flag("mono") {
            FontFamily::from(text::MONOSPACED)
        } else {
            FontFamily::from(GenericFamily::SystemUi)
        }));
        styles.insert(StyleProperty::FontSize(size));
        styles.insert(StyleProperty::Brush(text::argb(ink)));
        styles.insert(StyleProperty::FontWeight(FontWeight::new(weight)));
        styles.insert(StyleProperty::FontStyle(if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        }));

        self.align = match string("textAlign") {
            "center" => Alignment::Center,
            "right" | "end" => Alignment::End,
            _ => Alignment::Start,
        };
        let muted = color("placeholderColor", (ink & 0x00ff_ffff) | 0x8000_0000);
        self.placeholder = text::encode(string("placeholder"), muted, size, weight as i32, 0);
        self.placeholder_layout = None;
        for (side, value) in self.padding.iter_mut().enumerate() {
            *value = props["padding"][side].as_f64().unwrap_or(0.0) as f32;
        }
        self.multiline = flag("multiline");
        self.editable = props["editable"].as_bool().unwrap_or(true);
        self.takes_files = flag("takesFiles");
        // As a browser, but not what is filled in for the user: names, streets.
        let filled = !matches!(string("autocomplete"), "" | "on" | "off");
        let prose = matches!(string("keyboard"), "" | "text" | "search");
        let asked = props["spellcheck"].as_bool();
        self.checks = asked.unwrap_or(prose && !filled) && !flag("secure") && self.editable;
        if !self.checks {
            self.spelling = Spelling::default();
        }
        self.max_length = props["maxLength"].as_u64().unwrap_or(0) as usize;

        let value = self.value();
        let secure = flag("secure");
        if secure != self.secret.is_some() {
            self.secret = secure.then(String::new);
            self.set_value(&value);
        }
        let version = props["textVersion"].as_i64().unwrap_or(0);
        if version > self.version {
            self.version = version;
            // Kept whole, as HTML keeps a value set by script: `maxlength`
            // limits what the user types.
            let next = string("text");
            if next != value {
                self.set_value(next);
            }
            self.undo.clear();
            self.redo.clear();
            self.last = None;
            self.reported = self.value();
        }
    }

    /// The text, without what an IME is still composing.
    pub fn value(&self) -> String {
        match &self.secret {
            Some(secret) => secret.clone(),
            None => self.editor.text().to_string(),
        }
    }

    pub const fn is_secret(&self) -> bool {
        self.secret.is_some()
    }

    /// The value, when JS does not know it yet.
    pub fn take_change(&mut self) -> Option<String> {
        let value = self.value();
        if value == self.reported {
            return None;
        }
        self.reported.clone_from(&value);
        Some(value)
    }

    /// Replaces the text; the caret goes to its end.
    fn set_value(&mut self, value: &str) {
        if let Some(secret) = &mut self.secret {
            value.clone_into(secret);
            self.editor.set_text(&DOT.repeat(value.chars().count()));
        } else {
            self.editor.set_text(value);
        }
        self.drive(|d| d.move_to_text_end());
        self.follow = true;
    }

    fn drive<T>(&mut self, act: impl FnOnce(&mut Driver<'_>) -> T) -> T {
        text::with_contexts(|fonts, layouts| {
            self.editor.refresh_layout(fonts, layouts);
            act(&mut self.editor.driver(fonts, layouts))
        })
    }

    /// A movement of the caret or of the selection's end.
    fn go(&mut self, act: impl FnOnce(&mut Driver<'_>)) {
        self.drive(act);
        self.follow = true;
        self.last = None;
    }

    fn past(&self) -> Past {
        let selection = self.editor.raw_selection();
        Past {
            value: self.value(),
            selection: (selection.anchor().index(), selection.focus().index()),
        }
    }

    /// Keep `past` for undo, unless `edit` goes on with the last one.
    fn remember(&mut self, edit: Edit, past: Past) {
        let (anchor, focus) = past.selection;
        let goes_on = edit != Edit::Other && anchor == focus && self.last == Some((edit, focus));
        if !goes_on {
            self.undo.push(past);
            if self.undo.len() > PASTS {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = Some((edit, self.editor.raw_selection().focus().index()));
        self.follow = true;
    }

    /// Type or paste `text` over the selection, as far as the field takes it.
    pub fn insert(&mut self, text: &str) {
        if !self.editable {
            return;
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let kept: String = text
            .chars()
            .filter(|c| match c {
                '\n' => self.multiline,
                '\t' => true,
                c => !c.is_control(),
            })
            .collect();
        let range = self.editor.raw_selection().text_range();
        let value = self.value();
        let selected = match &self.secret {
            Some(_) => {
                let at = |byte: usize| byte_of(&value, byte / DOT.len());
                at(range.start)..at(range.end)
            }
            None => range,
        };
        let kept = if self.max_length > 0 {
            // It may stay as long as it is when the app set it longer.
            let now = units(&value);
            let over = units(value.get(selected.clone()).unwrap_or(""));
            fitting(&kept, self.max_length.max(now) - (now - over))
        } else {
            &kept
        };
        if kept.is_empty() {
            return;
        }
        let typing = selected.is_empty() && kept.chars().count() == 1;
        let past = self.past();
        if let Some(secret) = &mut self.secret {
            secret.replace_range(selected, kept);
            let dots = DOT.repeat(kept.chars().count());
            self.drive(|d| d.insert_or_replace_selection(&dots));
        } else {
            self.drive(|d| d.insert_or_replace_selection(kept));
        }
        self.remember(if typing { Edit::Typing } else { Edit::Other }, past);
    }

    /// A deletion: `act` removes what it does from the editor.
    fn remove(&mut self, act: impl FnOnce(&mut Driver<'_>)) {
        if !self.editable {
            return;
        }
        let past = self.past();
        let before = self.editor.raw_text().len();
        self.drive(act);
        let removed = before - self.editor.raw_text().len();
        if removed == 0 {
            return;
        }
        if let Some(secret) = &mut self.secret {
            // The caret is where the removed dots were.
            let from = self.editor.raw_selection().text_range().start / DOT.len();
            let to = from + removed / DOT.len();
            let range = byte_of(secret, from)..byte_of(secret, to);
            secret.replace_range(range, "");
        }
        self.remember(Edit::Deleting, past);
    }

    /// Undo, or redo.
    fn travel(&mut self, back: bool) {
        let from = if back { &mut self.undo } else { &mut self.redo };
        let Some(past) = from.pop() else { return };
        let now = self.past();
        if back {
            self.redo.push(now);
        } else {
            self.undo.push(now);
        }
        self.set_value(&past.value);
        let (anchor, focus) = past.selection;
        self.go(|d| d.select_byte_range(anchor, focus));
    }

    /// An IME's text under way; empty when it gives up or is about to commit.
    pub fn compose(&mut self, text: &str, cursor: Option<(usize, usize)>) {
        if !self.editable || self.is_secret() {
            return;
        }
        if text.is_empty() {
            self.drive(|d| d.clear_compose());
        } else {
            if !self.editor.is_composing() && !self.editor.raw_selection().is_collapsed() {
                // It takes the selection's place, for good.
                let past = self.past();
                self.drive(|d| d.delete_selection());
                self.remember(Edit::Other, past);
            }
            let cursor =
                cursor.filter(|(a, b)| text.is_char_boundary(*a) && text.is_char_boundary(*b));
            self.drive(|d| d.set_compose(text, cursor));
        }
        self.follow = true;
    }

    /// Keep what an IME was composing: the field loses the focus.
    pub fn settle(&mut self) {
        if let Some(range) = self.editor.raw_compose().clone() {
            let text = self.editor.raw_text()[range].to_owned();
            self.compose("", None);
            self.insert(&text);
        }
        self.last = None;
    }

    pub fn select_all(&mut self) {
        self.go(|d| d.select_all());
    }

    fn copy(&self, clipboard: &mut dyn Clipboard) -> bool {
        let selected = self.editor.selected_text().filter(|_| !self.is_secret());
        if let Some(text) = selected {
            clipboard.write(text.to_owned());
        }
        selected.is_some()
    }

    /// Whether `command` would do something now. Not whether there is
    /// something to paste: another program may take long to say.
    pub fn can(&self, command: Command) -> bool {
        let selected = !self.editor.raw_selection().is_collapsed();
        match command {
            Command::Undo => self.editable && !self.undo.is_empty(),
            Command::Redo => self.editable && !self.redo.is_empty(),
            Command::Cut => self.editable && selected && !self.is_secret(),
            Command::Copy => selected && !self.is_secret(),
            Command::Paste => self.editable,
            Command::SelectAll => !self.editor.raw_text().is_empty(),
        }
    }

    pub fn run(&mut self, command: Command, clipboard: &mut dyn Clipboard) {
        match command {
            Command::Undo => self.travel(true),
            Command::Redo => self.travel(false),
            Command::Cut => {
                if self.editable && self.copy(clipboard) {
                    self.remove(|d| d.delete_selection());
                }
            }
            Command::Copy => {
                self.copy(clipboard);
            }
            Command::Paste if self.editable && self.takes_files && clipboard.files() => {}
            Command::Paste => {
                if let Some(text) = clipboard.read() {
                    self.insert(&text);
                    self.last = None;
                }
            }
            Command::SelectAll => self.select_all(),
        }
    }

    /// The text, when its spelling is to be checked.
    pub fn take_unchecked(&mut self) -> Option<String> {
        let text = self.editor.raw_text();
        if !self.checks || self.editor.is_composing() || self.spelling.asked == text {
            return None;
        }
        text.clone_into(&mut self.spelling.asked);
        Some(text.to_owned())
    }

    /// What is wrong in `text`, which it had. `more`: it is to be checked again.
    pub fn checked(&mut self, text: String, wrong: Vec<Range<usize>>, more: bool) {
        if !self.checks {
            return;
        }
        self.spelling.text = text;
        self.spelling.wrong = wrong;
        self.spelling.follow(self.editor.raw_text());
        if more {
            self.spelling.asked.clear();
        }
    }

    /// The word is right from now on.
    pub fn learnt(&mut self, word: &str) {
        let Spelling { text, wrong, .. } = &mut self.spelling;
        wrong.retain(|range| &text[range.clone()] != word);
    }

    /// The wrong word that the caret is in, or that is selected.
    pub fn misspelt(&mut self) -> Option<(Range<usize>, String)> {
        self.spelling.follow(self.editor.raw_text());
        let on = self.editor.raw_selection().text_range();
        let holds = |range: &&Range<usize>| range.start <= on.start && on.end <= range.end;
        let range = self.spelling.wrong.iter().find(holds)?.clone();
        Some((range.clone(), self.spelling.text[range].to_owned()))
    }

    /// Write `fix` instead of the wrong word the caret is in.
    pub fn mend(&mut self, fix: &str) {
        if let Some((range, _)) = self.misspelt() {
            self.go(|d| d.select_byte_range(range.start, range.end));
            self.insert(fix);
            self.last = None;
        }
    }

    /// Where to draw under the wrong words: left, right, top, from the text's
    /// origin. Not under the one being written.
    fn wavy(&mut self) -> Vec<[f32; 3]> {
        self.spelling.follow(self.editor.raw_text());
        let Some(layout) = self.editor.try_layout() else {
            return Vec::new();
        };
        let at = self.editor.raw_selection().focus().index();
        let writing = matches!(self.last, Some((Edit::Typing | Edit::Deleting, _)));
        let (shown, height) = (self.scroll.1, self.content()[3]);
        let mut out = Vec::new();
        for range in &self.spelling.wrong {
            if writing && (range.start..=range.end).contains(&at) {
                continue;
            }
            let end = |at| Cursor::from_byte_index(layout, at, Affinity::Downstream);
            let word = Selection::new(end(range.start), end(range.end));
            for (area, line) in word.geometry(layout) {
                let seen = area.y1 as f32 >= shown && area.y0 as f32 <= shown + height;
                if let Some(line) = layout.get(line).filter(|_| seen || !self.multiline) {
                    let top = line.metrics().baseline + 2.5;
                    out.push([area.x0 as f32, area.x1 as f32, top]);
                }
            }
        }
        out
    }

    /// Its text's colour, ARGB.
    pub fn ink(&self) -> u32 {
        self.ink
    }

    /// `text` is what the key types, if anything.
    pub fn key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
        clipboard: &mut dyn Clipboard,
    ) -> Pressed {
        let mac = cfg!(target_os = "macos");
        let command = if mac {
            mods.super_key()
        } else {
            // With Alt it is AltGr, which types.
            mods.control_key() && !mods.alt_key()
        };
        let word = if mac { mods.alt_key() } else { command };
        // macOS: Command and an arrow go to the end of the line, or the text.
        let far = mac && command;
        let shift = mods.shift_key();

        /// The selecting movement with Shift, the plain one without.
        macro_rules! go {
            ($select:ident, $move:ident) => {
                self.go(|d| if shift { d.$select() } else { d.$move() })
            };
        }
        match key {
            Key::Named(named) => match named {
                NamedKey::ArrowLeft if far => go!(select_to_line_start, move_to_line_start),
                NamedKey::ArrowRight if far => go!(select_to_line_end, move_to_line_end),
                NamedKey::ArrowUp if far => go!(select_to_text_start, move_to_text_start),
                NamedKey::ArrowDown if far => go!(select_to_text_end, move_to_text_end),
                NamedKey::ArrowLeft if word => go!(select_word_left, move_word_left),
                NamedKey::ArrowRight if word => go!(select_word_right, move_word_right),
                NamedKey::ArrowLeft => go!(select_left, move_left),
                NamedKey::ArrowRight => go!(select_right, move_right),
                NamedKey::ArrowUp => go!(select_up, move_up),
                NamedKey::ArrowDown => go!(select_down, move_down),
                NamedKey::Home if command => go!(select_to_text_start, move_to_text_start),
                NamedKey::End if command => go!(select_to_text_end, move_to_text_end),
                NamedKey::Home => go!(select_to_line_start, move_to_line_start),
                NamedKey::End => go!(select_to_line_end, move_to_line_end),
                NamedKey::Backspace if word => self.remove(|d| d.backdelete_word()),
                NamedKey::Backspace => self.remove(|d| d.backdelete()),
                NamedKey::Delete if shift && !mac => {
                    self.run(Command::Cut, clipboard);
                }
                NamedKey::Delete if word => self.remove(|d| d.delete_word()),
                NamedKey::Delete => self.remove(|d| d.delete()),
                NamedKey::Insert if shift => self.run(Command::Paste, clipboard),
                NamedKey::Enter if self.multiline => self.insert("\n"),
                NamedKey::Enter => return Pressed::Submit,
                NamedKey::Space if !command => self.insert(" "),
                _ => return Pressed::Ignored,
            },
            Key::Character(letter) if command => match letter.to_lowercase().as_str() {
                "a" => self.run(Command::SelectAll, clipboard),
                "c" => self.run(Command::Copy, clipboard),
                "x" => self.run(Command::Cut, clipboard),
                "v" => self.run(Command::Paste, clipboard),
                "z" if shift => self.run(Command::Redo, clipboard),
                "z" => self.run(Command::Undo, clipboard),
                "y" if !mac => self.run(Command::Redo, clipboard),
                _ => return Pressed::Ignored,
            },
            _ => match text {
                Some(text) if !text.is_empty() && !mods.super_key() => self.insert(text),
                _ => return Pressed::Ignored,
            },
        }
        Pressed::Done
    }

    /// The mouse went down at (x, y) in the view, for the `clicks`th time.
    pub fn click(&mut self, x: f32, y: f32, clicks: u32, shift: bool) {
        self.settle();
        let (left, top) = self.origin();
        let (x, y) = (x - left, y - top);
        self.go(|d| match clicks {
            _ if shift => d.shift_click_extension(x, y),
            1 => d.move_to_point(x, y),
            2 => d.select_word_at_point(x, y),
            _ => d.select_hard_line_at_point(x, y),
        });
    }

    /// The right button went down at (x, y) in the view: on the selection it
    /// is about it, elsewhere it places the caret (macOS: selects the word).
    pub fn right_click(&mut self, x: f32, y: f32) {
        self.settle();
        let (left, top) = self.origin();
        let (text_x, text_y) = (f64::from(x - left), f64::from(y - top));
        let on_selection = self.editor.selection_geometry().iter().any(|(b, _)| {
            (b.x0..=b.x1).contains(&text_x) && (!self.multiline || (b.y0..=b.y1).contains(&text_y))
        });
        if !on_selection {
            let clicks = if cfg!(target_os = "macos") { 2 } else { 1 };
            self.click(x, y, clicks, false);
        }
    }

    /// The mouse, still down, is at (x, y) in the view.
    pub fn drag(&mut self, x: f32, y: f32) {
        let (left, top) = self.origin();
        self.go(|d| d.extend_selection_to_point(x - left, y - top));
    }

    /// The box the text shows in: x, y, width, height in the view.
    fn content(&self) -> [f32; 4] {
        let [left, top, right, bottom] = self.padding;
        let (width, height) = self.size;
        [
            left,
            top,
            (width - left - right).max(0.0),
            (height - top - bottom).max(0.0),
        ]
    }

    /// Lay the text out for a view of this size, the caret in it.
    pub fn arrange(&mut self, width: f32, height: f32) {
        if self.size != (width, height) {
            self.size = (width, height);
            self.placeholder_layout = None;
            self.follow = true;
        }
        let [_, _, w, h] = self.content();
        // One line scrolls sideways; several wrap.
        let wrap = self.multiline.then_some(w);
        let align = if self.multiline {
            self.align
        } else {
            Alignment::Start
        };
        if self.lines != Some((wrap, align)) {
            self.lines = Some((wrap, align));
            self.editor.set_width(wrap);
            self.editor.set_alignment(align);
        }
        self.drive(|d| d.refresh_layout());
        if std::mem::take(&mut self.follow) {
            if let Some(caret) = self.editor.cursor_geometry(CARET_WIDTH) {
                let bring = |scroll: f32, from: f64, to: f64, room: f32| {
                    scroll.max(to as f32 - room).min(from as f32)
                };
                self.scroll.0 = bring(self.scroll.0, caret.x0, caret.x1, w);
                self.scroll.1 = bring(self.scroll.1, caret.y0, caret.y1, h);
            }
        }
        let (text_w, text_h) = self.extent();
        self.scroll.0 = self.scroll.0.clamp(0.0, (text_w - w).max(0.0));
        self.scroll.1 = self.scroll.1.clamp(0.0, (text_h - h).max(0.0));
    }

    /// The text's size, the caret after its last letter included.
    fn extent(&self) -> (f32, f32) {
        let layout = self.editor.try_layout();
        let (w, h) = layout.map_or((0.0, 0.0), |l| (l.full_width(), l.height()));
        // Wrapped lines hold in the box, the space that ends one aside.
        let w = if self.multiline { 0.0 } else { w + CARET_WIDTH };
        (w, h)
    }

    /// Where the text's origin is in the view.
    fn origin(&self) -> (f32, f32) {
        let [left, top, w, h] = self.content();
        let (text_w, text_h) = self.extent();
        if self.multiline {
            return (left, top - self.scroll.1);
        }
        let free = (w - text_w).max(0.0);
        let shift = match self.align {
            Alignment::Center => free / 2.0,
            Alignment::End => free,
            _ => 0.0,
        };
        // A box too short for a line shows the middle of it, as an input does.
        let middle = (h - text_h) / 2.0;
        (left + shift - self.scroll.0, top + middle)
    }

    /// The wheel over a text taller than its box. True when it took it.
    pub fn wheel(&mut self, dy: f32) -> bool {
        let room = self.content()[3];
        let before = self.scroll.1;
        let last = (self.extent().1 - room).max(0.0);
        self.scroll.1 = (before + dy).clamp(0.0, last);
        self.multiline && self.scroll.1 != before
    }

    /// What an IME's window must not cover: x, y, width, height in the view.
    pub fn ime_area(&self) -> [f32; 4] {
        let (left, top) = self.origin();
        let area = self.editor.ime_cursor_area();
        [
            left + area.x0 as f32,
            top + area.y0 as f32,
            (area.x1 - area.x0) as f32,
            (area.y1 - area.y0) as f32,
        ]
    }

    /// The placeholder.
    pub fn hint(&self) -> String {
        text::plain(&self.placeholder)
    }

    /// The selection's anchor and focus, in bytes of the shown text.
    pub fn selection(&self) -> (usize, usize) {
        let selection = self.editor.raw_selection();
        (selection.anchor().index(), selection.focus().index())
    }

    /// Selects from a byte of the shown text to another.
    pub fn select(&mut self, anchor: usize, focus: usize) {
        self.settle();
        let text = self.editor.raw_text();
        if text.is_char_boundary(anchor) && text.is_char_boundary(focus) {
            self.go(|d| {
                d.move_to_byte(anchor);
                d.extend_selection_to_byte(focus);
            });
        }
    }

    /// The shown text line by line, after `arrange`: one at least.
    pub fn lines(&self) -> Vec<Line> {
        let text = self.editor.raw_text();
        let (left, top) = self.origin();
        let mut out: Vec<Line> = Vec::new();
        if let Some(layout) = self.editor.try_layout() {
            for line in layout.lines() {
                let metrics = line.metrics();
                let mut clusters: Vec<_> = line
                    .runs()
                    .flat_map(|run| run.clusters().collect::<Vec<_>>())
                    .map(|c| {
                        (
                            c.text_range(),
                            c.advance(),
                            c.is_word_boundary(),
                            c.is_rtl(),
                        )
                    })
                    .collect();
                let rtl = clusters.iter().any(|(_, _, _, rtl)| *rtl);
                clusters.sort_by_key(|(range, ..)| range.start);
                let mut described = Line::new(line.text_range(), text);
                let (mut at, mut x) = (described.range.start, 0.0);
                for (range, advance, word, _) in clusters {
                    // What has no glyph, as a line break, is a character too.
                    described.push(&text[at..range.start.max(at)], x);
                    if range.start < at || range.is_empty() {
                        continue;
                    }
                    let blank = text[range.clone()].trim().is_empty();
                    described.character(range.len(), x, advance, word && !blank);
                    at = range.end;
                    x += advance;
                }
                described.push(&text[at..described.range.end.max(at)], x);
                if rtl {
                    described.places = None;
                }
                described.area = [
                    left + metrics.offset,
                    top + metrics.block_min_coord,
                    x,
                    metrics.block_max_coord - metrics.block_min_coord,
                ];
                out.push(described);
            }
        }
        if out.is_empty() {
            out.push(Line::new(0..0, ""));
        }
        out
    }

    /// What to draw, after `arrange`.
    pub fn picture(&mut self) -> Picture<'_> {
        let clip = self.content();
        let origin = self.origin();
        let wrong = self.wavy();
        if self.editor.raw_text().is_empty() && self.placeholder_layout.is_none() {
            let width = if self.multiline {
                clip[2]
            } else {
                f32::INFINITY
            };
            self.placeholder_layout = text::layout(&self.placeholder, width);
        }
        let hint = self
            .placeholder_layout
            .as_ref()
            .filter(|_| self.editor.raw_text().is_empty());
        // The empty text's origin is the caret's: a hint is aligned by itself.
        let hint = hint.map(|hint| {
            let free = (clip[2] - hint.width()).max(0.0);
            let x = match self.align {
                Alignment::Center => clip[0] + free / 2.0,
                Alignment::End => clip[0] + free,
                _ => clip[0],
            };
            let y = if self.multiline {
                clip[1]
            } else {
                clip[1] + (clip[3] - hint.height()) / 2.0
            };
            (hint, (x, y))
        });
        Picture {
            clip,
            origin,
            text: self.editor.try_layout(),
            hint,
            selection: self
                .editor
                .selection_geometry()
                .into_iter()
                .map(|(rect, _)| rect)
                .collect(),
            caret: self.editor.cursor_geometry(CARET_WIDTH),
            wrong,
        }
    }
}

/// A line of text as a screen reader follows it.
pub struct Line {
    /// In the shown text.
    pub range: Range<usize>,
    pub text: String,
    /// Of each character, in bytes.
    pub lengths: Vec<u8>,
    /// The characters that start a word. accesskit counts to 255: past that a
    /// line has no more words.
    pub words: Vec<u8>,
    /// Where each character is, and its width; not for right-to-left text.
    pub places: Option<(Vec<f32>, Vec<f32>)>,
    /// x, y, width, height in the view.
    pub area: [f32; 4],
}

impl Line {
    fn new(range: Range<usize>, text: &str) -> Line {
        Line {
            text: text[range.clone()].to_owned(),
            range,
            lengths: Vec::new(),
            words: Vec::new(),
            places: Some((Vec::new(), Vec::new())),
            area: [0.0; 4],
        }
    }

    fn character(&mut self, len: usize, x: f32, width: f32, word: bool) {
        if let (true, Ok(index)) = (word, u8::try_from(self.lengths.len())) {
            self.words.push(index);
        }
        self.lengths.push(u8::try_from(len).unwrap_or(u8::MAX));
        if let Some((positions, widths)) = &mut self.places {
            positions.push(x);
            widths.push(width);
        }
    }

    /// Characters without a glyph.
    fn push(&mut self, text: &str, x: f32) {
        for c in text.chars() {
            self.character(c.len_utf8(), x, 0.0, false);
        }
    }

    /// The character at a byte of the shown text.
    pub fn character_at(&self, byte: usize) -> usize {
        let mut at = self.range.start;
        let before = self.lengths.iter().take_while(|len| {
            at += usize::from(**len);
            at <= byte
        });
        before.count()
    }

    /// And back.
    pub fn byte_at(&self, character: usize) -> usize {
        let before = self.lengths.iter().take(character);
        self.range.start + before.map(|len| usize::from(*len)).sum::<usize>()
    }
}

pub struct Picture<'a> {
    /// x, y, width, height in the view.
    pub clip: [f32; 4],
    pub origin: (f32, f32),
    pub text: Option<&'a Layout<Ink>>,
    /// The placeholder, while it shows, and where.
    pub hint: Option<(&'a Layout<Ink>, (f32, f32))>,
    /// From the text's origin.
    pub selection: Vec<BoundingBox>,
    pub caret: Option<BoundingBox>,
    /// Under the words that are wrong: left, right, top.
    pub wrong: Vec<[f32; 3]>,
}

#[cfg(test)]
mod tests;
