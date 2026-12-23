//! The spell checking API of Windows, with the languages installed in the system settings and
//! the personal dictionary shared with the other applications.

use std::{collections::HashMap, ops::Range};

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

/// The bytes of `word` that `len` UTF-16 units from the unit `start` cover, or the whole word
/// when they do not fall on characters.
fn bytes(word: &str, start: u32, len: u32) -> Range<usize> {
    let offset = |target: usize| {
        let mut units = 0;
        word.char_indices()
            .map(|(byte, c)| (byte, c.len_utf16()))
            .chain([(word.len(), 0)])
            .find_map(|(byte, len)| {
                let found = units == target;
                units += len;
                found.then_some(byte)
            })
    };
    let (start, len) = (start as usize, len as usize);
    match (offset(start), offset(start + len)) {
        (Some(start), Some(end)) if start < end => start..end,
        _ => 0..word.len(),
    }
}

impl super::Backend for SpellChecking {
    fn dictionaries(&mut self) -> Vec<String> {
        // SAFETY: the factory is live.
        unsafe { self.factory.SupportedLanguages() }
            .map(|list| strings(&list))
            .unwrap_or_default()
    }

    fn check(&mut self, dictionary: &str, word: &str) -> Option<Range<usize>> {
        let checker = self.checker(dictionary)?;
        // SAFETY: the checker is live and the word is a valid string.
        unsafe {
            let errors = checker.Check(&HSTRING::from(word)).ok()?;
            let mut error: Option<ISpellingError> = None;
            if errors.Next(&mut error) != S_OK {
                return None;
            }
            let error = error?;
            if error
                .CorrectiveAction()
                .is_ok_and(|action| action == CORRECTIVE_ACTION_NONE)
            {
                return None;
            }
            Some(match (error.StartIndex(), error.Length()) {
                (Ok(start), Ok(len)) => bytes(word, start, len),
                _ => 0..word.len(),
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

    #[test]
    fn locates_utf16_units_in_bytes() {
        assert_eq!(bytes("l’étté", 2, 4), 4..10);
        assert_eq!(bytes("étté", 0, 4), 0..6);
        // Inside a surrogate pair, past the end, or empty: the whole word.
        assert_eq!(bytes("😀a", 1, 2), 0..5);
        assert_eq!(bytes("mot", 1, 9), 0..3);
        assert_eq!(bytes("mot", 1, 0), 0..3);
    }

    #[test]
    #[ignore = "needs the French (France) language pack"]
    fn leaves_the_elided_article_out_of_the_misspelt_part() {
        let mut checking = SpellChecking::open().expect("spell checker");
        assert_eq!(checking.check("fr-FR", "l'aperçu"), None);
        for word in ["l'aperc", "l’aperc", "qu'aperc"] {
            let part = checking.check("fr-FR", word).expect("misspelt");
            assert_eq!(&word[part], "aperc");
        }
        assert_eq!(checking.check("fr-FR", "aujourd'huit"), Some(0..12));
        assert_eq!(checking.suggest("fr-FR", "aperc")[0], "aperçu");
    }

    /// Runs against the checker of the system, with English (United States) installed.
    #[test]
    #[ignore = "needs the English (United States) language pack"]
    fn checks_with_the_system_languages() {
        let mut checking = SpellChecking::open().expect("spell checker");
        assert!(checking.dictionaries().iter().any(|tag| tag == "en-US"));
        assert_eq!(checking.check("en-US", "garden"), None);
        assert_eq!(checking.check("en-US", "gardden"), Some(0..7));
        assert!(
            checking
                .suggest("en-US", "gardden")
                .iter()
                .any(|word| word == "garden")
        );
    }
}
