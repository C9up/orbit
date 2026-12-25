//! macOS: its own spell checker, with the words the user taught it. Used from
//! the main thread, as the rest of AppKit.

use objc2::rc::Retained;
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{NSRange, NSString};

use super::Book;

struct System {
    language: String,
    /// As the checker names it.
    name: Retained<NSString>,
    checker: Retained<NSSpellChecker>,
}

pub fn books(languages: &[String]) -> Vec<Box<dyn Book>> {
    let checker = NSSpellChecker::sharedSpellChecker();
    let known: Vec<String> = checker
        .availableLanguages()
        .iter()
        .map(|l| l.to_string())
        .collect();
    let mut chosen: Vec<&String> = Vec::new();
    for language in languages {
        let whole = language.replace('-', "_");
        let short = whole.split('_').next().unwrap_or("");
        let found = known.iter().find(|name| **name == whole);
        let found = found.or_else(|| known.iter().find(|name| *name == short));
        chosen.extend(found.filter(|name| !chosen.contains(name)));
    }
    let open = |language: &String| -> Box<dyn Book> {
        Box::new(System {
            language: language.clone(),
            name: NSString::from_str(language),
            checker: checker.clone(),
        })
    };
    chosen.into_iter().map(open).collect()
}

impl Book for System {
    fn language(&self) -> &str {
        &self.language
    }

    fn knows(&mut self, word: &str) -> bool {
        let word = NSString::from_str(word);
        // SAFETY: a null word count is allowed: it is not told.
        let wrong = unsafe {
            self.checker
                .checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
                    &word,
                    0,
                    Some(&self.name),
                    false,
                    0,
                    std::ptr::null_mut(),
                )
        };
        wrong.length == 0
    }

    fn fixes(&mut self, word: &str) -> Vec<String> {
        let word = NSString::from_str(word);
        let whole = NSRange::new(0, word.length());
        let guesses = self
            .checker
            .guessesForWordRange_inString_language_inSpellDocumentWithTag(
                whole,
                &word,
                Some(&self.name),
                0,
            );
        guesses.map_or_else(Vec::new, |all| all.iter().map(|g| g.to_string()).collect())
    }

    fn learn(&mut self, word: &str) {
        self.checker.learnWord(&NSString::from_str(word));
    }
}
