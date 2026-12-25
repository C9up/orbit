//! The keyboard as the app listens to it: `@keydown` and `@keyup`, its
//! shortcuts, and the focus it gives (js/keyboard.ts).

use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::{json, Value};
use winit::event::KeyEvent;
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

use crate::modules::{Emit, Module};
use crate::window::{post, Post};

static SHORTCUTS: Mutex<Vec<Shortcut>> = Mutex::new(Vec::new());
static EMIT: OnceLock<Emit> = OnceLock::new();

pub struct Keyboard;

impl Keyboard {
    pub fn new(emit: Emit) -> Keyboard {
        let _ = EMIT.set(emit);
        Keyboard
    }
}

impl Module for Keyboard {
    fn methods(&self) -> &'static [&'static str] {
        &["shortcuts", "focus", "focusIn"]
    }

    fn call(&self, method: usize, args: &[Value]) -> Result<Value, String> {
        let first = args.first().unwrap_or(&Value::Null);
        if method > 0 {
            let id = first.as_str().map(str::to_owned);
            post(Post::Focus {
                id,
                inside: method == 2,
            });
            return Ok(Value::Null);
        }
        let written = first.as_array().map_or(&[][..], Vec::as_slice);
        let read = written.iter().filter_map(Value::as_str).map(Shortcut::read);
        let read = read.collect::<Result<Vec<_>, _>>()?;
        *SHORTCUTS.lock().unwrap_or_else(PoisonError::into_inner) = read;
        Ok(Value::Null)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shortcut {
    written: String,
    key: Key,
    modifiers: ModifiersState,
}

const NAMED: [NamedKey; 15] = [
    NamedKey::Enter,
    NamedKey::Escape,
    NamedKey::Tab,
    NamedKey::Space,
    NamedKey::Backspace,
    NamedKey::Delete,
    NamedKey::Insert,
    NamedKey::Home,
    NamedKey::End,
    NamedKey::PageUp,
    NamedKey::PageDown,
    NamedKey::ArrowUp,
    NamedKey::ArrowDown,
    NamedKey::ArrowLeft,
    NamedKey::ArrowRight,
];
const FUNCTIONS: [NamedKey; 12] = [
    NamedKey::F1,
    NamedKey::F2,
    NamedKey::F3,
    NamedKey::F4,
    NamedKey::F5,
    NamedKey::F6,
    NamedKey::F7,
    NamedKey::F8,
    NamedKey::F9,
    NamedKey::F10,
    NamedKey::F11,
    NamedKey::F12,
];

/// The digit or the letter written on a key of an American keyboard.
fn engraved(code: PhysicalKey) -> Option<char> {
    let PhysicalKey::Code(code) = code else {
        return None;
    };
    let name = format!("{code:?}");
    let of = name
        .strip_prefix("Key")
        .or_else(|| name.strip_prefix("Digit"))?;
    of.chars().next().map(|c| c.to_ascii_lowercase())
}

impl Shortcut {
    /// `Mod+Shift+S`. `Mod` is Command on a Mac and Ctrl elsewhere.
    pub fn read(written: &str) -> Result<Shortcut, String> {
        let unknown = || format!("“{written}” is no shortcut: write it as Mod+Shift+S or F5");
        // The last `+` of `Mod++` is the key.
        let (held, key) = if written == "+" || written.ends_with("++") {
            (written.trim_end_matches('+'), "+")
        } else {
            written.rsplit_once('+').unwrap_or(("", written))
        };
        let mut modifiers = ModifiersState::empty();
        for name in held.split('+').filter(|name| !name.is_empty()) {
            modifiers |= match name.trim().to_ascii_lowercase().as_str() {
                "mod" if cfg!(target_os = "macos") => ModifiersState::SUPER,
                "mod" | "ctrl" | "control" => ModifiersState::CONTROL,
                "shift" => ModifiersState::SHIFT,
                "alt" | "option" => ModifiersState::ALT,
                "meta" | "cmd" | "command" => ModifiersState::SUPER,
                _ => return Err(unknown()),
            };
        }
        let key = key.trim();
        let mut letters = key.chars();
        let key = match (letters.next(), letters.next()) {
            (Some(_), None) => Key::Character(key.to_lowercase().into()),
            _ => NAMED
                .iter()
                .chain(&FUNCTIONS)
                .find(|named| format!("{named:?}").eq_ignore_ascii_case(key))
                .map(|named| Key::Named(*named))
                .ok_or_else(unknown)?,
        };
        Ok(Shortcut {
            written: written.to_owned(),
            key,
            modifiers,
        })
    }

    /// As a menu writes it.
    pub fn shown(&self) -> String {
        let mut keys = Vec::new();
        for (held, name) in [
            (ModifiersState::CONTROL, "Ctrl"),
            (ModifiersState::ALT, "Alt"),
            (ModifiersState::SHIFT, "Shift"),
            (ModifiersState::SUPER, "Super"),
        ] {
            if self.modifiers.contains(held) {
                keys.push(name.to_owned());
            }
        }
        keys.push(match &self.key {
            Key::Character(typed) => typed.to_uppercase(),
            Key::Named(NamedKey::ArrowUp) => "↑".to_owned(),
            Key::Named(NamedKey::ArrowDown) => "↓".to_owned(),
            Key::Named(NamedKey::ArrowLeft) => "←".to_owned(),
            Key::Named(NamedKey::ArrowRight) => "→".to_owned(),
            Key::Named(named) => format!("{named:?}"),
            _ => String::new(),
        });
        keys.join("+")
    }

    pub fn typed(&self, event: &KeyEvent, modifiers: ModifiersState, in_field: bool) -> bool {
        self.is(&event.logical_key, event.physical_key, modifiers, in_field)
    }

    fn is(&self, key: &Key, code: PhysicalKey, modifiers: ModifiersState, in_field: bool) -> bool {
        // In a field a plain key is the field's, Escape and F1 to F12 aside.
        let plain = !modifiers.control_key() && !modifiers.alt_key() && !modifiers.super_key();
        if in_field && plain {
            let free = matches!(self.key, Key::Named(named)
                if named == NamedKey::Escape || FUNCTIONS.contains(&named));
            if !free {
                return false;
            }
        }
        let Key::Character(wanted) = &self.key else {
            return self.key == *key && self.modifiers == modifiers;
        };
        let Key::Character(typed) = key else {
            return false;
        };
        let typed = typed.to_lowercase();
        let mut wants = wanted.chars();
        let letter = wants.next().is_some_and(char::is_alphabetic);
        if *wanted == typed {
            // Some keyboards take Shift to write `?` or `1`, others do not.
            let shift = ModifiersState::SHIFT;
            return self.modifiers == modifiers
                || (!letter && self.modifiers - shift == modifiers - shift);
        }
        // A digit where a French keyboard writes `&`, a letter where a Greek
        // or a Russian one writes its own.
        let elsewhere = if letter {
            typed.chars().all(|c| c.is_alphabetic() && !c.is_ascii())
        } else {
            wanted.chars().all(|c| c.is_ascii_digit())
        };
        elsewhere
            && self.modifiers == modifiers
            && engraved(code).is_some_and(|c| wanted.chars().eq([c]))
    }
}

/// Whether the key is one of the app's shortcuts, which then hears of it.
pub fn take(event: &KeyEvent, modifiers: ModifiersState, in_field: bool) -> bool {
    let shortcuts = SHORTCUTS.lock().unwrap_or_else(PoisonError::into_inner);
    let taken = shortcuts
        .iter()
        .find(|shortcut| shortcut.typed(event, modifiers, in_field));
    let Some(taken) = taken else { return false };
    // Held down, it is asked for once.
    if let Some(emit) = EMIT.get().filter(|_| !event.repeat) {
        emit("shortcut", json!(taken.written));
    }
    true
}

/// Whether what the key does waits for the app that hears of it. In a field
/// what is typed never does.
pub fn waits(key: &Key, in_field: bool) -> bool {
    let Key::Named(key) = key else { return false };
    match key {
        NamedKey::Enter | NamedKey::Tab | NamedKey::ArrowUp | NamedKey::ArrowDown => true,
        NamedKey::Space
        | NamedKey::ArrowLeft
        | NamedKey::ArrowRight
        | NamedKey::PageUp
        | NamedKey::PageDown
        | NamedKey::Home
        | NamedKey::End => !in_field,
        _ => false,
    }
}

/// The DOM's name for a key.
fn name_of(key: &Key) -> String {
    match key {
        Key::Character(typed) => typed.to_string(),
        Key::Named(NamedKey::Space) => " ".to_owned(),
        Key::Named(NamedKey::Super) => "Meta".to_owned(),
        Key::Named(named) => format!("{named:?}"),
        Key::Dead(_) => "Dead".to_owned(),
        Key::Unidentified(_) => "Unidentified".to_owned(),
    }
}

fn code_of(code: PhysicalKey) -> String {
    match code {
        PhysicalKey::Code(KeyCode::SuperLeft) => "MetaLeft".to_owned(),
        PhysicalKey::Code(KeyCode::SuperRight) => "MetaRight".to_owned(),
        PhysicalKey::Code(code) => format!("{code:?}"),
        PhysicalKey::Unidentified(_) => String::new(),
    }
}

/// The key as src/keys.ts reads it. `id`: what its answer is awaited under.
pub fn describe(
    event: &KeyEvent,
    modifiers: ModifiersState,
    id: i32,
    value: Option<&str>,
) -> String {
    json!({
        "id": id,
        "key": name_of(&event.logical_key),
        "code": code_of(event.physical_key),
        "ctrlKey": modifiers.control_key(),
        "shiftKey": modifiers.shift_key(),
        "altKey": modifiers.alt_key(),
        "metaKey": modifiers.super_key(),
        "repeat": event.repeat,
        "value": value.unwrap_or(""),
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: ModifiersState = ModifiersState::empty();
    const CTRL: ModifiersState = ModifiersState::CONTROL;
    const SHIFT: ModifiersState = ModifiersState::SHIFT;

    fn typed(text: &str) -> Key {
        Key::Character(text.into())
    }

    fn is(written: &str, key: Key, code: KeyCode, modifiers: ModifiersState) -> bool {
        let code = PhysicalKey::Code(code);
        Shortcut::read(written)
            .unwrap()
            .is(&key, code, modifiers, false)
    }

    #[test]
    fn reads_shortcuts_and_refuses_what_is_none() {
        let read = |written| Shortcut::read(written).map(|s| (s.key, s.modifiers));
        let command = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            CTRL
        };
        assert_eq!(read("Mod+S"), Ok((typed("s"), command)));
        assert_eq!(read("ctrl+shift+a"), Ok((typed("a"), CTRL | SHIFT)));
        assert_eq!(read("Ctrl++"), Ok((typed("+"), CTRL)));
        assert_eq!(read("+"), Ok((typed("+"), NONE)));
        assert_eq!(read("F5"), Ok((Key::Named(NamedKey::F5), NONE)));
        assert_eq!(read("escape"), Ok((Key::Named(NamedKey::Escape), NONE)));
        for wrong in ["", "Ctrl+", "Hyper+S", "Ctrl+Save"] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_shortcut_takes_its_modifiers_and_no_other() {
        assert!(is("Ctrl+S", typed("s"), KeyCode::KeyS, CTRL));
        assert!(!is("Ctrl+S", typed("S"), KeyCode::KeyS, CTRL | SHIFT));
        assert!(is("Ctrl+Shift+S", typed("S"), KeyCode::KeyS, CTRL | SHIFT));
        assert!(!is("Ctrl+S", typed("s"), KeyCode::KeyS, NONE));
    }

    #[test]
    fn a_shortcut_is_found_on_other_keyboards() {
        // `?` with Shift, `1` where a French keyboard writes `&`.
        assert!(is("Ctrl+?", typed("?"), KeyCode::Slash, CTRL | SHIFT));
        assert!(is("Ctrl+1", typed("&"), KeyCode::Digit1, CTRL));
        assert!(!is("Ctrl+1", typed("&"), KeyCode::Digit2, CTRL));
        assert!(is("Ctrl+S", typed("ы"), KeyCode::KeyS, CTRL));
        // An A is where a French keyboard has it, not where Q is written.
        assert!(is("Ctrl+A", typed("a"), KeyCode::KeyQ, CTRL));
        assert!(!is("Ctrl+A", typed("q"), KeyCode::KeyA, CTRL));
    }

    #[test]
    fn a_field_keeps_its_plain_keys() {
        let in_field = |written, key, modifiers| {
            let code = PhysicalKey::Code(KeyCode::Slash);
            Shortcut::read(written)
                .unwrap()
                .is(&key, code, modifiers, true)
        };
        assert!(!in_field("/", typed("/"), NONE));
        assert!(!in_field("Home", Key::Named(NamedKey::Home), NONE));
        assert!(in_field("Escape", Key::Named(NamedKey::Escape), NONE));
        assert!(in_field("F5", Key::Named(NamedKey::F5), NONE));
        assert!(in_field("Ctrl+/", typed("/"), CTRL));
        assert!(!waits(&typed("a"), true) && !waits(&Key::Named(NamedKey::Home), true));
        assert!(waits(&Key::Named(NamedKey::Enter), true));
    }
}
