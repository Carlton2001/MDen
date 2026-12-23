//! Enchant, the spell checking library of GNOME and GTK, loaded when MDen starts checking.
//!
//! Enchant reads the dictionaries installed on the system (Hunspell, Nuspell, Aspell) and keeps
//! the personal dictionary shared with the other applications of the desktop.

use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    ops::Range,
    ptr,
};

use libloading::Library;

type Describe = unsafe extern "C" fn(
    tag: *const c_char,
    provider_name: *const c_char,
    provider_description: *const c_char,
    provider_file: *const c_char,
    data: *mut c_void,
);

struct Api {
    broker_init: unsafe extern "C" fn() -> *mut c_void,
    broker_free: unsafe extern "C" fn(*mut c_void),
    request_dict: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    free_dict: unsafe extern "C" fn(*mut c_void, *mut c_void),
    list_dicts: unsafe extern "C" fn(*mut c_void, Describe, *mut c_void),
    check: unsafe extern "C" fn(*mut c_void, *const c_char, isize) -> c_int,
    suggest:
        unsafe extern "C" fn(*mut c_void, *const c_char, isize, *mut usize) -> *mut *mut c_char,
    free_string_list: unsafe extern "C" fn(*mut c_void, *mut *mut c_char),
    add: unsafe extern "C" fn(*mut c_void, *const c_char, isize),
    add_to_session: unsafe extern "C" fn(*mut c_void, *const c_char, isize),
}

pub(super) struct Enchant {
    api: Api,
    broker: *mut c_void,
    dicts: HashMap<String, *mut c_void>,
    // Keeps the functions of `api` loaded.
    _library: Library,
}

impl Enchant {
    pub(super) fn open() -> Option<Self> {
        // SAFETY: Enchant has no initialisation side effects beyond its own state, and the
        // symbols are read with the signatures of the Enchant 2 headers.
        unsafe {
            let library = Library::new("libenchant-2.so.2").ok()?;
            macro_rules! symbol {
                ($name:literal) => {
                    *library.get($name).ok()?
                };
            }
            let api = Api {
                broker_init: symbol!(b"enchant_broker_init\0"),
                broker_free: symbol!(b"enchant_broker_free\0"),
                request_dict: symbol!(b"enchant_broker_request_dict\0"),
                free_dict: symbol!(b"enchant_broker_free_dict\0"),
                list_dicts: symbol!(b"enchant_broker_list_dicts\0"),
                check: symbol!(b"enchant_dict_check\0"),
                suggest: symbol!(b"enchant_dict_suggest\0"),
                free_string_list: symbol!(b"enchant_dict_free_string_list\0"),
                add: symbol!(b"enchant_dict_add\0"),
                add_to_session: symbol!(b"enchant_dict_add_to_session\0"),
            };
            let broker = (api.broker_init)();
            if broker.is_null() {
                return None;
            }
            Some(Self {
                api,
                broker,
                dicts: HashMap::new(),
                _library: library,
            })
        }
    }

    fn dict(&mut self, tag: &str) -> Option<*mut c_void> {
        if let Some(&dict) = self.dicts.get(tag) {
            return (!dict.is_null()).then_some(dict);
        }
        let name = CString::new(tag).ok()?;
        // SAFETY: the broker is live and `name` is a NUL-terminated tag.
        let dict = unsafe { (self.api.request_dict)(self.broker, name.as_ptr()) };
        // A missing dictionary is remembered as null so that it is requested once.
        self.dicts.insert(tag.to_owned(), dict);
        (!dict.is_null()).then_some(dict)
    }
}

unsafe extern "C" fn collect_tag(
    tag: *const c_char,
    _: *const c_char,
    _: *const c_char,
    _: *const c_char,
    data: *mut c_void,
) {
    if tag.is_null() {
        return;
    }
    // SAFETY: `data` is the vector passed to `enchant_broker_list_dicts` below, and Enchant
    // passes a NUL-terminated tag.
    unsafe {
        let tags = &mut *data.cast::<Vec<String>>();
        tags.push(CStr::from_ptr(tag).to_string_lossy().into_owned());
    }
}

impl super::Backend for Enchant {
    fn dictionaries(&mut self) -> Vec<String> {
        let mut tags: Vec<String> = Vec::new();
        // SAFETY: the callback only runs during the call, while `tags` is borrowed.
        unsafe {
            (self.api.list_dicts)(
                self.broker,
                collect_tag,
                ptr::from_mut(&mut tags).cast::<c_void>(),
            );
        }
        tags
    }

    fn check(&mut self, dictionary: &str, word: &str) -> Option<Range<usize>> {
        let dict = self.dict(dictionary)?;
        // SAFETY: the dictionary is live and the word is passed with its length.
        let result = unsafe { (self.api.check)(dict, word.as_ptr().cast(), word.len() as isize) };
        // Enchant checks and corrects the word as a whole, with any elided article.
        (result > 0).then_some(0..word.len())
    }

    fn suggest(&mut self, dictionary: &str, word: &str) -> Vec<String> {
        let Some(dict) = self.dict(dictionary) else {
            return Vec::new();
        };
        let mut count = 0usize;
        // SAFETY: Enchant returns `count` NUL-terminated strings, freed with the dictionary
        // that made them.
        unsafe {
            let list =
                (self.api.suggest)(dict, word.as_ptr().cast(), word.len() as isize, &mut count);
            if list.is_null() {
                return Vec::new();
            }
            let suggestions = (0..count)
                .map(|index| *list.add(index))
                .filter(|item| !item.is_null())
                .map(|item| CStr::from_ptr(item).to_string_lossy().into_owned())
                .collect();
            (self.api.free_string_list)(dict, list);
            suggestions
        }
    }

    fn add(&mut self, dictionary: &str, word: &str) {
        if let Some(dict) = self.dict(dictionary) {
            // SAFETY: the dictionary is live and the word is passed with its length.
            unsafe { (self.api.add)(dict, word.as_ptr().cast(), word.len() as isize) }
        }
    }

    fn ignore(&mut self, dictionary: &str, word: &str) {
        if let Some(dict) = self.dict(dictionary) {
            // SAFETY: the dictionary is live and the word is passed with its length.
            unsafe { (self.api.add_to_session)(dict, word.as_ptr().cast(), word.len() as isize) }
        }
    }
}

impl Drop for Enchant {
    fn drop(&mut self) {
        // SAFETY: each dictionary came from this broker, which is freed last.
        unsafe {
            for dict in self.dicts.values().copied().filter(|dict| !dict.is_null()) {
                (self.api.free_dict)(self.broker, dict);
            }
            (self.api.broker_free)(self.broker);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::Backend, *};

    /// Runs against the Enchant of the system, with a French dictionary installed.
    #[test]
    #[ignore = "needs Enchant and a French Hunspell dictionary"]
    fn checks_with_the_system_dictionaries() {
        let mut enchant = Enchant::open().expect("Enchant");
        let tags = enchant.dictionaries();
        let french = tags
            .iter()
            .find(|tag| tag.starts_with("fr"))
            .expect("French dictionary")
            .clone();
        assert_eq!(enchant.check(&french, "été"), None);
        assert_eq!(enchant.check(&french, "l'école"), None);
        assert_eq!(enchant.check(&french, "sourris"), Some(0..7));
        assert!(
            enchant
                .suggest(&french, "sourris")
                .iter()
                .any(|word| word == "souris")
        );
    }
}
