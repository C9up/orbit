//! Linux: the dictionaries its packages install (`hunspell-fr`), those that
//! LibreOffice and Firefox use. The user's own words are the app's.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::Book;
use crate::folders;

/// A dictionary: its language, and its file without `.aff` or `.dic`.
type Found = (String, PathBuf);

fn folders() -> Vec<PathBuf> {
    let named = std::env::var_os("DICPATH");
    let mut all: Vec<PathBuf> = named.iter().flat_map(std::env::split_paths).collect();
    all.extend(dirs::data_dir().map(|own| own.join("hunspell")));
    let shared = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let shared = shared.split(':').filter(|folder| !folder.is_empty());
    for data in shared.chain(["/usr/local/share", "/usr/share"]) {
        let data = Path::new(data);
        all.extend(["hunspell", "myspell", "myspell/dicts"].map(|name| data.join(name)));
    }
    all
}

fn installed(folders: &[PathBuf]) -> Vec<Found> {
    let files = folders
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok());
    let mut all: Vec<Found> = files
        .flat_map(|files| files.flatten())
        .filter_map(|file| {
            let path = file.path();
            let named = path.extension()? == "dic" && path.with_extension("aff").exists();
            let name = path.file_stem()?.to_str()?.to_owned();
            // `hyph_fr` is of another kind.
            (named && !name.starts_with("hyph")).then(|| (name, path.with_extension("")))
        })
        .collect();
    all.sort();
    all
}

/// The one of each of these languages: the country's, else that of the
/// language, else another country's.
fn choose(installed: &[Found], languages: &[String]) -> Vec<Found> {
    let mut chosen: Vec<Found> = Vec::new();
    for language in languages {
        let language = language.split(['.', '@']).next().unwrap_or("");
        let whole = language.replace('-', "_");
        let short = whole.split('_').next().unwrap_or("").to_owned();
        if short.len() < 2 {
            continue;
        }
        let home = format!("{short}_{}", short.to_uppercase());
        let usual = if short == "en" { "en_US" } else { &home };
        let named = |name: &str| installed.iter().find(|(known, _)| known == name);
        let country = format!("{short}_");
        let found = named(&whole)
            .or_else(|| named(&short))
            .or_else(|| named(usual))
            .or_else(|| {
                installed
                    .iter()
                    .find(|(name, _)| name.starts_with(&country))
            });
        // `fr_CH` is often another name of `fr`.
        let real = |found: &Found| fs::canonicalize(found.1.with_extension("dic")).ok();
        if let Some(found) = found {
            if !chosen.iter().any(|known| real(known) == real(found)) {
                chosen.push(found.clone());
            }
        }
    }
    chosen
}

pub fn books(languages: &[String]) -> Vec<Box<dyn Book>> {
    books_in(&folders(), languages, folders::data("spelling").ok())
}

/// `own`: the folder of the user's words, if they can be kept.
pub fn books_in(
    folders: &[PathBuf],
    languages: &[String],
    own: Option<PathBuf>,
) -> Vec<Box<dyn Book>> {
    let own = own.map(|folder| folder.join("words.txt"));
    let learnt = own.as_ref().and_then(|file| fs::read_to_string(file).ok());
    let learnt: HashSet<String> = learnt
        .iter()
        .flat_map(|all| all.lines())
        .map(str::to_owned)
        .collect();
    let open = |(language, path): Found| -> Option<Box<dyn Book>> {
        let words = read(&path)?;
        Some(Box::new(Hunspell {
            language,
            words,
            learnt: learnt.clone(),
            own: own.clone(),
        }))
    };
    let chosen = choose(&installed(folders), languages);
    chosen.into_iter().filter_map(open).collect()
}

fn read(path: &Path) -> Option<spellbook::Dictionary> {
    let aff = fs::read(path.with_extension("aff")).ok()?;
    let dic = fs::read(path.with_extension("dic")).ok()?;
    // Its first lines say how both are written: `SET ISO8859-1`.
    let set = aff.split(|b| *b == b'\n').find_map(|line| {
        let line = std::str::from_utf8(line).ok()?;
        line.trim_start_matches('\u{feff}').strip_prefix("SET ")
    });
    let set = set.unwrap_or("ISO8859-1").trim().to_ascii_lowercase();
    let label = set.trim_start_matches("microsoft-");
    let encoding = encoding_rs::Encoding::for_label(label.as_bytes())?;
    let words = spellbook::Dictionary::new(&encoding.decode(&aff).0, &encoding.decode(&dic).0);
    let said = |failure| eprintln!("spelling: {}: {failure}", path.display());
    words.map_err(said).ok()
}

struct Hunspell {
    language: String,
    words: spellbook::Dictionary,
    learnt: HashSet<String>,
    own: Option<PathBuf>,
}

impl Book for Hunspell {
    fn language(&self) -> &str {
        &self.language
    }

    fn knows(&mut self, word: &str) -> bool {
        self.words.check(word)
            || self.learnt.contains(word)
            // Learnt small, it starts a sentence too.
            || self.learnt.contains(&word.to_lowercase())
    }

    fn fixes(&mut self, word: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.words.suggest(word, &mut out);
        out
    }

    fn learn(&mut self, word: &str) {
        if !self.learnt.insert(word.to_owned()) {
            return;
        }
        let Some(file) = &self.own else { return };
        let add = || {
            file.parent().map_or(Ok(()), folders::make)?;
            let mut to = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(file)?;
            to.write_all(format!("{word}\n").as_bytes())
        };
        if let Err(failure) = add() {
            eprintln!("spelling: {}: {failure}", file.display());
        }
    }
}
