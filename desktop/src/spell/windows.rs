//! Windows: its own spell checker, with the languages the user installed and
//! the words they taught it.

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Globalization::{ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

use super::Book;

struct System {
    language: String,
    checker: ISpellChecker,
}

pub fn books(languages: &[String]) -> Vec<Box<dyn Book>> {
    // SAFETY: on the thread that uses them, which lives as long as they do.
    let factory: windows::core::Result<ISpellCheckerFactory> = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)
    };
    let Ok(factory) = factory else {
        return Vec::new();
    };
    let open = |language: &String| -> Option<Box<dyn Book>> {
        let tag = HSTRING::from(language.as_str());
        // SAFETY: `tag` ends with a zero and outlives both calls.
        let checker = unsafe {
            if !factory.IsSupported(&tag).ok()?.as_bool() {
                return None;
            }
            factory.CreateSpellChecker(&tag).ok()?
        };
        Some(Box::new(System {
            language: language.clone(),
            checker,
        }))
    };
    languages.iter().filter_map(open).collect()
}

impl Book for System {
    fn language(&self) -> &str {
        &self.language
    }

    fn knows(&mut self, word: &str) -> bool {
        // SAFETY: the word ends with a zero and outlives the call.
        let errors = unsafe { self.checker.Check(&HSTRING::from(word)) };
        let Ok(errors) = errors else { return true };
        let mut error = None;
        // SAFETY: `error` takes the reference it gives, none at the end.
        let _ = unsafe { errors.Next(&raw mut error) };
        error.is_none()
    }

    fn fixes(&mut self, word: &str) -> Vec<String> {
        // SAFETY: the word ends with a zero and outlives the call.
        let Ok(all) = (unsafe { self.checker.Suggest(&HSTRING::from(word)) }) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        loop {
            let (mut next, mut count) = ([PWSTR::null()], 0);
            // SAFETY: room for the one string asked, ours to free.
            unsafe {
                let _ = all.Next(&mut next, Some(&raw mut count));
                if count == 0 || next[0].is_null() {
                    return out;
                }
                out.extend(next[0].to_string().ok());
                CoTaskMemFree(Some(next[0].as_ptr().cast()));
            }
        }
    }

    fn learn(&mut self, word: &str) {
        // SAFETY: the word ends with a zero and outlives the call.
        if let Err(failure) = unsafe { self.checker.Add(&HSTRING::from(word)) } {
            eprintln!("spelling: {failure}");
        }
    }
}
