use super::*;

/// A language of a few words.
struct Few(&'static str, Vec<String>, &'static [&'static str]);

impl Book for Few {
    fn language(&self) -> &str {
        self.0
    }
    fn knows(&mut self, word: &str) -> bool {
        self.1.contains(&word.to_lowercase())
    }
    fn fixes(&mut self, _: &str) -> Vec<String> {
        self.2.iter().map(|fix| (*fix).to_owned()).collect()
    }
    fn learn(&mut self, word: &str) {
        self.1.push(word.to_owned());
    }
}

fn few(language: &'static str, words: &str, fixes: &'static [&'static str]) -> Box<dyn Book> {
    let words = words.split(' ').map(str::to_owned).collect();
    Box::new(Few(language, words, fixes))
}

fn two() -> Speller {
    Speller {
        books: vec![
            few("fr-CH", "le chat aujourd'hui noir", &["chat", "l'eau"]),
            few("en-US", "the cat don't", &["cat", "chat"]),
        ],
        ..Speller::default()
    }
}

fn wrong(speller: &mut Speller, text: &str) -> Vec<String> {
    let found = speller.check(1, text.to_owned(), usize::MAX);
    let cut = |range: Range<usize>| found.text[range].to_owned();
    found.wrong.into_iter().map(cut).collect()
}

#[test]
fn cuts_a_text_in_words() {
    let of = |text: &str| -> Vec<String> {
        words(text)
            .into_iter()
            .map(|r| text[r].to_owned())
            .collect()
    };
    assert_eq!(
        of("«\u{a0}L’été, peut-être\u{a0}» (l'an…)"),
        ["L’été", "peut-être", "l'an"]
    );
    assert_eq!(of("'quoted' rock- end-"), ["quoted", "rock", "end"]);
    assert_eq!(
        of("e\u{301}te\u{301}\n\tfin."),
        ["e\u{301}te\u{301}", "fin"]
    );
    for skipped in [
        "a@b.ch",
        "https://c9up.com/x",
        "example.com",
        "/usr/share",
        "C:\\Temp",
        "#tag",
        "some_name",
        "h264",
        "2e",
        "HTTP",
        "iPhone",
        "a",
        "12:30",
        "…",
    ] {
        assert!(of(skipped).is_empty(), "{skipped}");
    }
}

#[test]
fn a_word_is_wrong_when_no_language_has_it() {
    let mut speller = two();
    assert_eq!(wrong(&mut speller, "Le chta, the cat"), ["chta"]);
    assert!(wrong(&mut speller, "aujourd’hui don't chat-noir").is_empty());
    assert_eq!(wrong(&mut speller, "chat-nior"), ["chat-nior"]);
    // Neither reads it: neither can tell.
    assert!(wrong(&mut speller, "кошка 猫です").is_empty());
}

#[test]
fn suggests_from_each_language_and_learns() {
    let mut speller = two();
    assert_eq!(speller.fixes("chta"), ["chat", "cat", "l'eau"]);
    assert_eq!(speller.fixes("l’eua")[2], "l’eau");
    assert_eq!(wrong(&mut speller, "zorglub"), ["zorglub"]);
    speller.learn("zorglub");
    assert!(wrong(&mut speller, "zorglub").is_empty());
}

#[test]
fn stops_after_enough_new_words_and_goes_on() {
    let mut speller = two();
    let mut ask = || speller.check(1, "le xa xb xc".to_owned(), 2);
    let first = ask();
    assert!(first.more && first.wrong.len() == 1);
    let second = ask();
    assert!(!second.more && second.wrong.len() == 3);
}

#[cfg(not(any(windows, target_os = "macos")))]
mod hunspell {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn reads_the_dictionaries_installed_and_keeps_the_user_s_words() {
        let folder = std::env::temp_dir().join(format!("orbit-spell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, bytes: &[u8]| std::fs::write(folder.join(name), bytes).unwrap();
        // In Latin-1, as many are.
        write(
            "fr.aff",
            b"SET ISO8859-1\nTRY esianrtolucdmp\nSFX S Y 1\nSFX S 0 s .\n",
        );
        write("fr.dic", b"2\n\xe9t\xe9/S\nchat/S\n");
        write("en_GB.aff", b"SET UTF-8\n");
        write("en_GB.dic", b"1\ncolour\n");
        write("hyph_fr.dic", b"x");
        write("hyph_fr.aff", b"x");
        let folders: [PathBuf; 1] = [folder.clone()];
        let open = |languages: &[&str]| Speller {
            books: system::books_in(
                &folders,
                &languages
                    .iter()
                    .map(|l| (*l).to_owned())
                    .collect::<Vec<_>>(),
                Some(folder.join("own")),
            ),
            ..Speller::default()
        };
        assert!(open(&["C", "de-DE"]).books.is_empty());
        let mut speller = open(&["fr-CH", "fr", "en-US"]);
        assert_eq!(speller.books.len(), 2);
        assert_eq!(wrong(&mut speller, "Étés chats colour chta"), ["chta"]);
        assert!(speller.fixes("chta").contains(&"chat".to_owned()));
        speller.learn("chta");
        assert!(wrong(&mut open(&["fr"]), "chta Chta").is_empty());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
