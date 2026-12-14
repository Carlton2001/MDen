//! The spell checking API of Windows, with the languages installed in the system settings and
//! the personal dictionary shared with the other applications.

use std::collections::HashMap;

use windows::{
    Win32::{
        Foundation::S_OK,
        Globalization::{
            CORRECTIVE_ACTION_NONE, ISpellChecker, ISpellCheckerFactory, ISpellingError,
            SpellCheckerFactory,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, IEnumString,
        },
    },
    core::{HSTRING, PWSTR},
};

pub(super) struct SpellChecking {
    factory: ISpellCheckerFactory,
    checkers: HashMap<String, Option<ISpellChecker>>,
}

impl SpellChecking {
    /// Opens the checker on the calling thread, which joins the multithreaded apartment.
    pub(super) fn open() -> Option<Self> {
        // SAFETY: COM is initialised on this thread, which owns the checker until exit.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
            let factory: ISpellCheckerFactory =
                CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            Some(Self {
                factory,
                checkers: HashMap::new(),
            })
        }
    }

    fn checker(&mut self, tag: &str) -> Option<&ISpellChecker> {
        let factory = &self.factory;
        self.checkers
            .entry(tag.to_owned())
            // SAFETY: the factory is live and the tag is a valid string.
            .or_insert_with(|| unsafe { factory.CreateSpellChecker(&HSTRING::from(tag)).ok() })
            .as_ref()
    }
}

/// Collects and frees the strings of a COM enumeration.
fn strings(list: &IEnumString) -> Vec<String> {
    let mut strings = Vec::new();
    loop {
        let mut item = [PWSTR::null()];
        let mut fetched = 0u32;
        // SAFETY: each string returned is owned by the caller and freed with CoTaskMemFree.
        unsafe {
            if list.Next(&mut item, Some(&mut fetched)) != S_OK || fetched == 0 {
                break;
            }
            if !item[0].is_null() {
                strings.push(item[0].to_string().unwrap_or_default());
                CoTaskMemFree(Some(item[0].0 as *const _));
            }
        }
    }
    strings
}

impl super::Backend for SpellChecking {
    fn dictionaries(&mut self) -> Vec<String> {
        // SAFETY: the factory is live.
        unsafe { self.factory.SupportedLanguages() }
            .map(|list| strings(&list))
            .unwrap_or_default()
    }

    fn check(&mut self, dictionary: &str, word: &str) -> bool {
        let Some(checker) = self.checker(dictionary) else {
            return true;
        };
        // SAFETY: the checker is live and the word is a valid string.
        unsafe {
            let Ok(errors) = checker.Check(&HSTRING::from(word)) else {
                return true;
            };
            let mut error: Option<ISpellingError> = None;
            if errors.Next(&mut error) != S_OK {
                return true;
            }
            error.is_none_or(|error| {
                error
                    .CorrectiveAction()
                    .is_ok_and(|action| action == CORRECTIVE_ACTION_NONE)
            })
        }
    }

    fn suggest(&mut self, dictionary: &str, word: &str) -> Vec<String> {
        let Some(checker) = self.checker(dictionary) else {
            return Vec::new();
        };
        // SAFETY: the checker is live and the word is a valid string.
        unsafe { checker.Suggest(&HSTRING::from(word)) }
            .map(|list| strings(&list))
            .unwrap_or_default()
    }

    fn add(&mut self, dictionary: &str, word: &str) {
        if let Some(checker) = self.checker(dictionary) {
            // SAFETY: the checker is live and the word is a valid string.
            let _ = unsafe { checker.Add(&HSTRING::from(word)) };
        }
    }

    fn ignore(&mut self, dictionary: &str, word: &str) {
        if let Some(checker) = self.checker(dictionary) {
            // SAFETY: the checker is live and the word is a valid string.
            let _ = unsafe { checker.Ignore(&HSTRING::from(word)) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::Backend, *};

    /// Runs against the checker of the system, with English (United States) installed.
    #[test]
    #[ignore = "needs the English (United States) language pack"]
    fn checks_with_the_system_languages() {
        let mut checking = SpellChecking::open().expect("spell checker");
        assert!(checking.dictionaries().iter().any(|tag| tag == "en-US"));
        assert!(checking.check("en-US", "garden"));
        assert!(!checking.check("en-US", "gardden"));
        assert!(
            checking
                .suggest("en-US", "gardden")
                .iter()
                .any(|word| word == "garden")
        );
    }
}
