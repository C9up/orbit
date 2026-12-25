//! Spelling, in the text fields: with the system's own checker on Windows
//! (`spell/windows.rs`) and macOS (`spell/macos.rs`), and with the hunspell
//! dictionaries installed on Linux (`spell/hunspell.rs`). In the languages the
//! user set the system to: a word is wrong when it is in none of them.
//!
//! Nothing is loaded until something is written in a field that is checked.
//! It is done on a thread of its own, but on macOS, where what comes from
//! AppKit is asked from the main thread: a few words at a time.

use std::collections::HashMap;
use std::ops::Range;

use crate::window::{post, Post};

#[cfg(not(any(windows, target_os = "macos")))]
#[path = "spell/hunspell.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "spell/macos.rs"]
mod system;
#[cfg(windows)]
#[path = "spell/windows.rs"]
mod system;

/// The most suggestions a menu shows.
const FIXES: usize = 5;
/// The words remembered, right or wrong.
const KNOWN: usize = 20_000;

/// The words of one language.
trait Book {
    /// Its language, as in `fr-CH`.
    fn language(&self) -> &str;
    fn knows(&mut self, word: &str) -> bool;
    /// The best first.
    fn fixes(&mut self, word: &str) -> Vec<String>;
    /// The user's own word from now on.
    fn learn(&mut self, word: &str);
}

/// What was found in a field's text.
pub struct Found {
    pub tag: i32,
    pub text: String,
    /// The words that are wrong, in bytes.
    pub wrong: Vec<Range<usize>>,
    /// It stopped before the end: to be asked again.
    pub more: bool,
}

#[derive(Default)]
struct Speller {
    books: Vec<Box<dyn Book>>,
    known: HashMap<String, bool>,
    /// The suggestions found.
    found: HashMap<String, Vec<String>>,
}

impl Speller {
    fn new() -> Speller {
        let languages: Vec<String> = sys_locale::get_locales().collect();
        Speller {
            books: system::books(&languages),
            ..Speller::default()
        }
    }

    /// Look at a text, and up at most `room` words not seen yet.
    fn check(&mut self, tag: i32, text: String, mut room: usize) -> Found {
        if self.known.len() > KNOWN {
            self.known.clear();
            self.found.clear();
        }
        let mut wrong = Vec::new();
        let mut more = false;
        for range in words(&text) {
            let word = &text[range.clone()];
            let right = match self.known.get(word) {
                Some(right) => *right,
                None if room == 0 => {
                    more = true;
                    true
                }
                None => {
                    room -= 1;
                    let right = self.knows(word);
                    self.known.insert(word.to_owned(), right);
                    right
                }
            };
            if !right {
                wrong.push(range);
            }
        }
        Found {
            tag,
            text,
            wrong,
            more,
        }
    }

    /// Those that can tell of a word: a French dictionary has no Russian.
    fn books_for(&mut self, word: &str) -> impl Iterator<Item = &mut Box<dyn Book>> {
        let script = word.chars().find_map(script_of);
        let reads = move |book: &&mut Box<dyn Book>| {
            script.is_some_and(|script| script == script_for(book.language()))
        };
        self.books.iter_mut().filter(reads)
    }

    fn knows(&mut self, word: &str) -> bool {
        let word = word.replace('’', "'");
        let mut asked = false;
        for book in self.books_for(&word) {
            asked = true;
            if book.knows(&word) {
                return true;
            }
        }
        // "chat-chien": each on its own.
        let parts = || word.split('-').filter(|part| part.chars().count() > 1);
        !asked || (word.contains('-') && parts().all(|part| self.knows(part)))
    }

    /// Each language's best, then each one's second, and so on.
    fn fixes(&mut self, word: &str) -> Vec<String> {
        if let Some(fixes) = self.found.get(word) {
            return fixes.clone();
        }
        let plain = word.replace('’', "'");
        let of_each: Vec<Vec<String>> = self
            .books_for(&plain)
            .map(|book| book.fixes(&plain))
            .collect();
        let longest = of_each.iter().map(Vec::len).max().unwrap_or(0);
        let mut fixes: Vec<String> = Vec::new();
        for fix in (0..longest).flat_map(|at| of_each.iter().filter_map(move |all| all.get(at))) {
            let fix = if word.contains('’') {
                fix.replace('\'', "’")
            } else {
                fix.clone()
            };
            if fix != word && !fixes.contains(&fix) {
                fixes.push(fix);
            }
        }
        fixes.truncate(FIXES);
        self.found.insert(word.to_owned(), fixes.clone());
        fixes
    }

    fn learn(&mut self, word: &str) {
        let plain = word.replace('’', "'");
        if let Some(book) = self.books_for(&plain).next() {
            book.learn(&plain);
        }
        self.known.clear();
        self.found.clear();
        self.known.insert(word.to_owned(), true);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Script {
    Latin,
    Greek,
    Cyrillic,
    Hebrew,
    Arabic,
}

/// None for the scripts written without spaces, and those no word is cut in.
fn script_of(c: char) -> Option<Script> {
    match c {
        _ if !c.is_alphabetic() => None,
        '\0'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' => Some(Script::Latin),
        '\u{370}'..='\u{3ff}' | '\u{1f00}'..='\u{1fff}' => Some(Script::Greek),
        '\u{400}'..='\u{52f}' => Some(Script::Cyrillic),
        '\u{590}'..='\u{5ff}' => Some(Script::Hebrew),
        '\u{600}'..='\u{6ff}' => Some(Script::Arabic),
        _ => None,
    }
}

fn script_for(language: &str) -> Script {
    let tag = language.to_ascii_lowercase().replace('_', "-");
    match tag.split('-').next().unwrap_or("") {
        _ if tag.contains("latn") => Script::Latin,
        "el" => Script::Greek,
        "ru" | "uk" | "be" | "bg" | "mk" | "sr" | "kk" | "ky" | "mn" | "tg" => Script::Cyrillic,
        "he" | "yi" => Script::Hebrew,
        "ar" | "fa" | "ur" => Script::Arabic,
        _ => Script::Latin,
    }
}

/// The words to look up: not addresses, names of files, tags, what has a
/// digit, ACRONYMS nor camelCase.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;
    for chunk in text.split(char::is_whitespace) {
        let start = from;
        from += chunk.len();
        // What it was split at is one character.
        from += text[from..].chars().next().map_or(0, char::len_utf8);
        if !is_address(chunk) {
            words_of(chunk, start, &mut out);
        }
    }
    out
}

fn is_address(chunk: &str) -> bool {
    let inside = |c: char| {
        let mut rest = chunk;
        std::iter::from_fn(move || {
            let (before, after) = rest.split_once(c)?;
            rest = after;
            Some((before, after))
        })
        .any(|(before, after)| {
            before.ends_with(char::is_alphanumeric) && after.starts_with(char::is_alphanumeric)
        })
    };
    chunk.contains(['@', '\\', '_'])
        || chunk.contains("://")
        || chunk.starts_with(['/', '#', '~'])
        || inside('.')
        || inside(':')
}

fn words_of(chunk: &str, start: usize, out: &mut Vec<Range<usize>>) {
    let is_mark = |c: char| ('\u{300}'..='\u{36f}').contains(&c);
    let is_letter = |c: char| c.is_alphanumeric() || is_mark(c);
    let mut chars = chunk.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !is_letter(c) {
            continue;
        }
        let mut end = at + c.len_utf8();
        while let Some((next, c)) = chars.next_if(|(_, c)| is_letter(*c) || "'’-".contains(*c)) {
            // Between two letters only.
            if is_letter(c) {
                end = next + c.len_utf8();
            } else if !chars.peek().is_some_and(|(_, c)| is_letter(*c)) {
                break;
            }
        }
        let word = &chunk[at..end];
        let letters = || word.chars().filter(|c| c.is_alphabetic());
        let camel = word
            .chars()
            .zip(word.chars().skip(1))
            .any(|(a, b)| a.is_lowercase() && b.is_uppercase());
        let acronym = letters().all(char::is_uppercase);
        if letters().nth(1).is_some() && !word.contains(char::is_numeric) && !camel && !acronym {
            out.push(start + at..start + end);
        }
    }
}

pub use asking::{check, fixes, learn};

#[cfg(not(target_os = "macos"))]
mod asking {
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
    use std::sync::{Mutex, OnceLock, PoisonError};
    use std::time::Duration;

    use super::{post, Post, Speller};

    /// How long a menu waits for its suggestions, before it opens without.
    const PATIENCE: Duration = Duration::from_millis(600);
    /// Nothing written for that long: suggestions are looked for ahead, which
    /// takes a French dictionary up to half a second a word.
    const IDLE: Duration = Duration::from_millis(400);
    /// For so many wrong words of a text, its last ones.
    const AHEAD: usize = 20;

    enum Job {
        Check(i32, String),
        Fixes(String, Sender<Vec<String>>),
        Learn(String),
    }

    fn ask(job: Job) {
        static JOBS: OnceLock<Option<Mutex<Sender<Job>>>> = OnceLock::new();
        let jobs = JOBS.get_or_init(|| {
            let (jobs, asked) = channel();
            let name = "orbit-spell".to_owned();
            let thread = std::thread::Builder::new().name(name);
            thread.spawn(move || work(&asked)).ok()?;
            Some(Mutex::new(jobs))
        });
        if let Some(jobs) = jobs {
            let jobs = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            // It ended: there is no dictionary.
            let _ = jobs.send(job);
        }
    }

    fn work(asked: &Receiver<Job>) {
        let mut speller = Speller::new();
        if speller.books.is_empty() {
            return;
        }
        let mut ahead: Vec<String> = Vec::new();
        let mut patience = IDLE;
        loop {
            let job = if ahead.is_empty() {
                asked.recv().map_err(RecvTimeoutError::from)
            } else {
                asked.recv_timeout(patience)
            };
            patience = IDLE;
            let job = match job {
                Ok(job) => job,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(word) = ahead.pop() {
                        speller.fixes(&word);
                    }
                    // The next one at once, if nothing was asked meanwhile.
                    patience = Duration::ZERO;
                    continue;
                }
            };
            let mut jobs = vec![job];
            jobs.extend(asked.try_iter());
            for at in 0..jobs.len() {
                let newer = |job: &Job, tag| matches!(job, Job::Check(other, _) if *other == tag);
                match &jobs[at] {
                    Job::Check(tag, _) if jobs[at + 1..].iter().any(|job| newer(job, *tag)) => {}
                    Job::Check(tag, text) => {
                        let found = speller.check(*tag, text.clone(), usize::MAX);
                        let last = found.wrong.iter().rev().take(AHEAD).rev();
                        ahead = last
                            .map(|word| found.text[word.clone()].to_owned())
                            .collect();
                        post(Post::Spelled(found));
                    }
                    Job::Fixes(word, to) => {
                        let _ = to.send(speller.fixes(word));
                    }
                    Job::Learn(word) => speller.learn(word),
                }
            }
        }
    }

    /// Look for what is wrong in a field's text: `Post::Spelled` tells.
    pub fn check(tag: i32, text: String) {
        ask(Job::Check(tag, text));
    }

    /// What could be written instead of a wrong word.
    pub fn fixes(word: &str) -> Vec<String> {
        let (to, from) = channel();
        ask(Job::Fixes(word.to_owned(), to));
        from.recv_timeout(PATIENCE).unwrap_or_default()
    }

    pub fn learn(word: &str) {
        ask(Job::Learn(word.to_owned()));
    }
}

#[cfg(target_os = "macos")]
mod asking {
    use std::cell::RefCell;

    use super::{post, Post, Speller};

    /// The new words looked up at once, not to hold a frame.
    const AT_ONCE: usize = 60;

    thread_local! {
        static SPELLER: RefCell<Option<Speller>> = const { RefCell::new(None) };
    }

    fn with<T>(act: impl FnOnce(&mut Speller) -> T) -> T {
        SPELLER.with_borrow_mut(|speller| act(speller.get_or_insert_with(Speller::new)))
    }

    /// Look for what is wrong in a field's text: `Post::Spelled` tells.
    pub fn check(tag: i32, text: String) {
        post(Post::Spelled(with(|s| s.check(tag, text, AT_ONCE))));
    }

    /// What could be written instead of a wrong word.
    pub fn fixes(word: &str) -> Vec<String> {
        with(|speller| speller.fixes(word))
    }

    pub fn learn(word: &str) {
        with(|speller| speller.learn(word));
    }
}

#[cfg(test)]
mod tests;
