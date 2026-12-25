use serde_json::json;

use super::*;

#[derive(Default)]
struct Pocket(Option<String>);

impl Clipboard for Pocket {
    fn read(&mut self) -> Option<String> {
        self.0.clone()
    }
    fn write(&mut self, text: String) {
        self.0 = Some(text);
    }
}

struct Typist {
    field: Field,
    pocket: Pocket,
}

const NONE: ModifiersState = ModifiersState::empty();
const SHIFT: ModifiersState = ModifiersState::SHIFT;
/// What shortcuts and jumps by word take.
const COMMAND: ModifiersState = if cfg!(target_os = "macos") {
    ModifiersState::SUPER
} else {
    ModifiersState::CONTROL
};
const WORD: ModifiersState = if cfg!(target_os = "macos") {
    ModifiersState::ALT
} else {
    ModifiersState::CONTROL
};

impl Typist {
    fn new(props: Value) -> Typist {
        let mut field = Field::default();
        field.apply(&props);
        field.arrange(200.0, 40.0);
        Typist {
            field,
            pocket: Pocket::default(),
        }
    }
    fn types(&mut self, text: &str) -> &mut Self {
        for c in text.chars() {
            let c = c.to_string();
            let key = Key::Character(c.as_str().into());
            self.field.key(&key, Some(&c), NONE, &mut self.pocket);
        }
        self
    }
    fn press(&mut self, key: NamedKey, mods: ModifiersState) -> &mut Self {
        self.field
            .key(&Key::Named(key), None, mods, &mut self.pocket);
        self
    }
    fn command(&mut self, letter: &str) -> &mut Self {
        let key = Key::Character(letter.into());
        self.field
            .key(&key, Some(letter), COMMAND, &mut self.pocket);
        self
    }
    fn value(&self) -> String {
        self.field.value()
    }
}

#[test]
fn types_moves_and_deletes_by_character_and_by_word() {
    let mut t = Typist::new(json!({}));
    t.types("héllo wörld");
    assert_eq!(t.value(), "héllo wörld");
    t.press(NamedKey::ArrowLeft, WORD).types("big ");
    assert_eq!(t.value(), "héllo big wörld");
    t.press(NamedKey::Backspace, WORD);
    assert_eq!(t.value(), "héllo wörld");
    t.press(NamedKey::Home, NONE).press(NamedKey::Delete, NONE);
    assert_eq!(t.value(), "éllo wörld");
    t.press(NamedKey::End, SHIFT).types("x");
    assert_eq!(t.value(), "x");
}

#[test]
fn an_emoji_goes_whole() {
    let mut t = Typist::new(json!({}));
    t.field.insert("a👨‍👩‍👧");
    t.press(NamedKey::ArrowLeft, NONE)
        .press(NamedKey::ArrowRight, SHIFT)
        .command("c");
    assert_eq!(t.pocket.0.as_deref(), Some("👨‍👩‍👧"));
    t.press(NamedKey::Backspace, NONE);
    assert_eq!(t.value(), "a");
}

#[test]
fn copies_cuts_and_pastes() {
    let mut t = Typist::new(json!({}));
    t.types("abc").command("a").command("x");
    assert_eq!(
        (t.value().as_str(), t.pocket.0.as_deref()),
        ("", Some("abc"))
    );
    // On one line, a pasted text loses its line breaks.
    t.pocket.0 = Some("one\r\ntwo\u{0}".to_owned());
    t.command("v").command("v");
    assert_eq!(t.value(), "onetwoonetwo");
}

#[test]
fn undoes_and_redoes_what_was_typed_in_a_row() {
    let mut t = Typist::new(json!({}));
    t.types("abc").press(NamedKey::Backspace, NONE);
    t.press(NamedKey::Backspace, NONE).types("z");
    assert_eq!(t.value(), "az");
    t.command("z");
    assert_eq!(t.value(), "a");
    t.command("z");
    assert_eq!(t.value(), "abc");
    t.command("z");
    assert_eq!(t.value(), "");
    let redo = Key::Character("Z".into());
    for value in ["abc", "a", "az", "az"] {
        t.field.key(&redo, None, COMMAND | SHIFT, &mut t.pocket);
        assert_eq!(t.value(), value);
    }
}

#[test]
fn a_password_shows_dots_and_is_not_copied() {
    let mut t = Typist::new(json!({ "secure": true, "text": "é😀b", "textVersion": 0 }));
    assert_eq!(t.field.editor.raw_text(), "•••");
    t.press(NamedKey::ArrowLeft, NONE).types("X");
    assert_eq!(t.value(), "é😀Xb");
    t.press(NamedKey::Backspace, NONE)
        .press(NamedKey::Backspace, NONE);
    assert_eq!(t.value(), "éb");
    t.press(NamedKey::Delete, NONE);
    assert_eq!(t.value(), "é");
    t.command("z");
    assert_eq!(t.value(), "é😀Xb");
    t.command("a").command("c").command("x");
    assert_eq!((t.value().as_str(), t.pocket.0.as_deref()), ("é😀Xb", None));
    t.types("n");
    assert_eq!(t.value(), "n");
}

#[test]
fn maxlength_limits_what_is_typed_not_what_the_app_sets() {
    let mut t = Typist::new(json!({ "maxLength": 3 }));
    t.types("ab");
    // An emoji is two units: it does not fit, nor does half of it.
    t.field.insert("😀");
    assert_eq!(t.value(), "ab");
    t.field.insert("cde");
    assert_eq!(t.value(), "abc");
    t.command("a");
    t.field.insert("😀zz");
    assert_eq!(t.value(), "😀z");

    let mut long = Typist::new(json!({ "maxLength": 3, "text": "abcdef", "textVersion": 0 }));
    long.types("g");
    assert_eq!(long.value(), "abcdef");
    long.press(NamedKey::ArrowLeft, SHIFT).types("g");
    assert_eq!(long.value(), "abcdeg");
}

#[test]
fn enter_submits_one_line_and_breaks_several() {
    let mut pocket = Pocket::default();
    let enter = Key::Named(NamedKey::Enter);
    let mut one = Typist::new(json!({}));
    let pressed = one.field.key(&enter, Some("\r"), NONE, &mut pocket);
    assert_eq!((pressed, one.value().as_str()), (Pressed::Submit, ""));
    let mut several = Typist::new(json!({ "multiline": true }));
    several.types("a").press(NamedKey::Enter, NONE).types("b");
    assert_eq!(several.value(), "a\nb");
    several.press(NamedKey::ArrowUp, NONE).types("c");
    assert_eq!(several.value(), "ac\nb");
}

#[test]
fn what_an_ime_composes_is_no_value_until_it_commits() {
    let mut t = Typist::new(json!({}));
    t.types("ab").press(NamedKey::ArrowLeft, NONE);
    t.field.take_change();
    t.field.compose("に", Some((3, 3)));
    t.field.compose("にほ", Some((6, 6)));
    assert_eq!(t.field.editor.raw_text(), "aにほb");
    assert_eq!((t.value().as_str(), t.field.take_change()), ("ab", None));
    t.field.compose("", None);
    t.field.insert("日本");
    assert_eq!(t.field.take_change().as_deref(), Some("a日本b"));
    // The focus leaves while composing: it is kept.
    t.field.compose("´", Some((2, 2)));
    t.field.settle();
    assert_eq!(t.value(), "a日本´b");
    t.command("z");
    assert_eq!(t.value(), "a日本b");
}

#[test]
fn the_app_s_value_comes_with_a_newer_version_only() {
    let mut t = Typist::new(json!({ "text": "a", "textVersion": 0 }));
    t.types("b");
    assert_eq!(t.field.take_change().as_deref(), Some("ab"));
    // Restyled: the props still hold the value of that version.
    t.field
        .apply(&json!({ "text": "a", "textVersion": 0, "fontSize": 20 }));
    assert_eq!(t.value(), "ab");
    t.field.apply(&json!({ "text": "", "textVersion": 1 }));
    assert_eq!((t.value().as_str(), t.field.take_change()), ("", None));
    t.command("z");
    assert_eq!(t.value(), "");
}

#[test]
fn a_disabled_field_takes_nothing() {
    let mut t = Typist::new(json!({ "editable": false, "text": "a", "textVersion": 0 }));
    t.types("b")
        .press(NamedKey::Backspace, NONE)
        .command("a")
        .command("x");
    assert_eq!(t.value(), "a");
}

#[test]
fn the_caret_stays_in_view() {
    let shown = |field: &mut Field| {
        field.arrange(100.0, 40.0);
        let picture = field.picture();
        let (caret, [left, top, w, h]) = (picture.caret.unwrap(), picture.clip);
        let x = picture.origin.0 + caret.x0 as f32;
        let y = picture.origin.1 + caret.y0 as f32;
        (left..=left + w).contains(&x) && (top - 0.5..=top + h).contains(&y)
    };
    let padding = json!([10, 5, 10, 5]);
    let mut one = Typist::new(json!({ "padding": padding }));
    // An empty field has a caret too.
    assert!(shown(&mut one.field));
    one.types("a text that is much wider than its field");
    assert!(shown(&mut one.field) && one.field.scroll.0 > 50.0);
    one.press(NamedKey::Home, NONE);
    assert!(shown(&mut one.field) && one.field.scroll.0 == 0.0);

    let mut several = Typist::new(json!({ "padding": padding, "multiline": true }));
    several.types("a text that is much taller than its field, whatever the font");
    assert!(shown(&mut several.field) && several.field.scroll.1 > 20.0);
    assert!(several.field.wheel(-1000.0) && !several.field.wheel(-1.0));
}

#[test]
fn the_mouse_places_the_caret_and_selects() {
    let mut t =
        Typist::new(json!({ "text": "one two", "textVersion": 0, "padding": [10, 0, 10, 0] }));
    t.field.click(0.0, 20.0, 1, false);
    t.types("^");
    assert_eq!(t.value(), "^one two");
    t.field.click(190.0, 20.0, 1, false);
    t.field.drag(-50.0, 20.0);
    t.command("c");
    assert_eq!(t.pocket.0.as_deref(), Some("^one two"));
    // In "one", past the "^", in any font.
    t.field.click(28.0, 20.0, 2, false);
    t.command("c");
    assert!(t.pocket.0.as_deref().unwrap().contains("one"));
    assert!(!t.pocket.0.as_deref().unwrap().contains("two"));
}

#[test]
fn the_right_button_keeps_the_selection_it_is_on() {
    let mut t = Typist::new(json!({ "text": "hello world", "textVersion": 1 }));
    t.field.arrange(200.0, 40.0);
    t.field.select(0, 5);
    t.field.arrange(200.0, 40.0);
    t.field.right_click(5.0, 1.0);
    assert_eq!(t.field.selection(), (0, 5));
    // Past the text: the caret goes there.
    t.field.right_click(190.0, 20.0);
    let (anchor, focus) = t.field.selection();
    assert_eq!(focus, 11);
    assert_eq!(anchor, if cfg!(target_os = "macos") { 6 } else { 11 });
}

#[test]
fn files_are_pasted_only_where_the_app_takes_them() {
    /// Holds a file, and its path as a text.
    struct Files(u32);
    impl Clipboard for Files {
        fn read(&mut self) -> Option<String> {
            Some("/a.png".to_owned())
        }
        fn write(&mut self, _: String) {}
        fn files(&mut self) -> bool {
            self.0 += 1;
            true
        }
    }
    let mut files = Files(0);
    let mut field = Field::default();
    field.run(Command::Paste, &mut files);
    assert_eq!((field.value().as_str(), files.0), ("/a.png", 0));
    field.apply(&serde_json::json!({ "text": "", "textVersion": 1, "takesFiles": true }));
    field.run(Command::Paste, &mut files);
    assert_eq!((field.value().as_str(), files.0), ("", 1));
    let off = serde_json::json!({ "textVersion": 1, "takesFiles": true, "editable": false });
    field.apply(&off);
    field.run(Command::Paste, &mut files);
    assert_eq!((field.value().as_str(), files.0), ("", 1));
}

/// Checked as `spell.rs` does, `words` being wrong.
fn check(field: &mut Field, words: &[&str]) {
    let Some(text) = field.take_unchecked() else {
        return;
    };
    let find = |word: &&str| text.find(word).map(|at| at..at + word.len());
    let wrong = words.iter().filter_map(find).collect();
    field.checked(text, wrong, false);
}

/// The words with a wave under them.
fn waves(field: &mut Field) -> usize {
    field.arrange(300.0, 60.0);
    field.picture().wrong.len()
}

#[test]
fn a_wrong_word_is_marked_once_it_is_written() {
    let mut f = Field::default();
    f.apply(&json!({}));
    f.arrange(300.0, 60.0);
    for letter in ["c", "h", "t", "a"] {
        f.insert(letter);
        check(&mut f, &["chta"]);
        assert_eq!(waves(&mut f), 0);
    }
    f.insert(" ");
    check(&mut f, &["chta"]);
    assert_eq!(waves(&mut f), 1);
    assert_eq!(f.take_unchecked(), None);
    // What is written elsewhere moves it, before it is checked again.
    f.select(0, 0);
    f.insert("un ");
    assert_eq!(waves(&mut f), 1);
    f.select(1, 1);
    assert_eq!(f.misspelt(), None);
    f.select(5, 5);
    assert_eq!(f.misspelt(), Some((3..7, "chta".to_owned())));
    f.insert("x");
    assert_eq!(f.misspelt(), None);
}

#[test]
fn a_wrong_word_is_mended_and_that_can_be_undone() {
    let mut f = Field::default();
    f.apply(&json!({}));
    f.arrange(300.0, 60.0);
    f.insert("été chta noir");
    check(&mut f, &["chta"]);
    f.select(8, 8);
    f.mend("chat");
    assert_eq!((f.value().as_str(), waves(&mut f)), ("été chat noir", 0));
    f.run(Command::Undo, &mut Pocket::default());
    assert_eq!(f.value(), "été chta noir");
    check(&mut f, &["chta"]);
    f.learnt("chta");
    assert_eq!(waves(&mut f), 0);
}

#[test]
fn checks_what_is_prose() {
    let checks = |props: serde_json::Value| {
        let mut f = Field::default();
        f.apply(&props);
        f.insert("chta");
        f.take_unchecked().is_some()
    };
    assert!(checks(json!({ "keyboard": "text" })));
    assert!(checks(json!({ "keyboard": "email", "spellcheck": true })));
    for off in [
        json!({ "keyboard": "text", "spellcheck": false }),
        json!({ "keyboard": "email" }),
        json!({ "autocomplete": "username" }),
        json!({ "secure": true, "spellcheck": true }),
        json!({ "editable": false }),
    ] {
        assert!(!checks(off.clone()), "{off}");
    }
}
