//! Spell checking of the Markdown prose with the checker of the system: Enchant on Linux and the
//! spell checking API on Windows.
//!
//! The checker runs on a thread of its own. The language of each block is detected from its
//! text, falling back to the language of the whole document, then to the system locale, unless
//! the user chose the language of the block.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::{Mutex, OnceLock, mpsc},
    thread,
};

use mden_core::{
    BlockKind, Document,
    html::{InlineHtml, InlineStyle},
};
use pulldown_cmark::{Event, LinkType, Tag, TagEnd};
use unicode_segmentation::UnicodeSegmentation;
use whatlang::Lang;

#[cfg(target_os = "linux")]
mod enchant;
#[cfg(windows)]
mod win32;

/// Fewer letters than this leave the language of a block to the document.
const DETECTION_LETTERS: usize = 40;
/// Fewer distinct words than this keep the dictionary of a block even when most are unknown.
const LANGUAGE_WORDS: usize = 8;
/// The text sampled to detect the language of the document.
const DOCUMENT_SAMPLE: usize = 16 * 1024;
/// Checked words remembered per dictionary.
const CACHED_WORDS: usize = 100_000;
/// Languages remembered per block content.
const CACHED_BLOCKS: usize = 20_000;
const SUGGESTIONS: usize = 6;
/// Words checked per request, so that suggestions need not wait for a whole document.
const CHECK_BATCH: usize = 256;

/// A spell checker of the system, used from the thread that opened it.
pub(crate) trait Backend {
    /// The tags of the installed dictionaries, such as `fr_FR` or `en-US`.
    fn dictionaries(&mut self) -> Vec<String>;
    /// Whether `word` is spelt correctly, or cannot be checked.
    fn check(&mut self, dictionary: &str, word: &str) -> bool;
    fn suggest(&mut self, dictionary: &str, word: &str) -> Vec<String>;
    /// Adds `word` to the personal dictionary of the user.
    fn add(&mut self, dictionary: &str, word: &str);
    /// Accepts `word` until the application exits.
    fn ignore(&mut self, dictionary: &str, word: &str);
}

fn open_system() -> Option<Box<dyn Backend>> {
    #[cfg(target_os = "linux")]
    return enchant::Enchant::open().map(|backend| Box::new(backend) as Box<dyn Backend>);
    #[cfg(windows)]
    return win32::SpellChecking::open().map(|backend| Box::new(backend) as Box<dyn Backend>);
    #[allow(unreachable_code)]
    None
}

type Request = Box<dyn FnOnce(&mut dyn Backend) + Send>;

/// The language found for a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Detected {
    Dictionary(usize),
    /// A language reliably detected without an installed dictionary, which is left unchecked.
    Unsupported,
    /// No language, or an unsure guess of one without a dictionary.
    Unknown,
}

/// A block about to be checked, with its words.
struct Planned<'p> {
    start: usize,
    dictionary: usize,
    /// Whether the user chose the dictionary, which is then kept.
    chosen: bool,
    /// Whether the block is written in a language without a dictionary.
    skipped: bool,
    words: Vec<(&'p Segment, Range<usize>)>,
}

pub(crate) struct Speller {
    requests: mpsc::Sender<Request>,
    dictionaries: Vec<String>,
    languages: HashMap<Lang, usize>,
    fallback: usize,
    words: Mutex<Vec<HashMap<String, bool>>>,
    /// Words remembered per dictionary before the cache is cleared.
    capacity: usize,
    blocks: Mutex<HashMap<u64, Detected>>,
}

/// The result of a check of the prose.
#[derive(Debug, Default)]
pub(crate) struct Checked {
    pub misspellings: Vec<Misspelling>,
    /// Where each checked block starts, with its dictionary, in document order.
    pub blocks: Vec<(usize, usize)>,
}

/// A misspelt word of the document, with the dictionary it was checked against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Misspelling {
    /// The source of the word, including any formatting marks inside it.
    pub range: Range<usize>,
    /// The word as displayed, without formatting marks.
    pub word: String,
    pub dictionary: usize,
}

impl Speller {
    /// The checker of the system, opened on first use, or `None` when it is unavailable.
    pub(crate) fn system() -> Option<&'static Self> {
        static SYSTEM: OnceLock<Option<Speller>> = OnceLock::new();
        SYSTEM
            .get_or_init(|| Self::new(open_system, sys_locale::get_locale().as_deref()))
            .as_ref()
    }

    fn new(
        open: impl FnOnce() -> Option<Box<dyn Backend>> + Send + 'static,
        locale: Option<&str>,
    ) -> Option<Self> {
        let (requests, received) = mpsc::channel::<Request>();
        let (ready, opened) = mpsc::channel();
        thread::Builder::new()
            .name("mden-spelling".into())
            .spawn(move || {
                let Some(mut backend) = open() else {
                    let _ = ready.send(None);
                    return;
                };
                let _ = ready.send(Some(backend.dictionaries()));
                while let Ok(request) = received.recv() {
                    request(backend.as_mut());
                }
            })
            .ok()?;
        let mut dictionaries = opened.recv().ok()??;
        dictionaries.sort();
        dictionaries.dedup();
        let (language, region) = locale.map(subtags).unwrap_or_default();
        let mut languages: HashMap<Lang, usize> = HashMap::new();
        let mut by_code: HashMap<String, usize> = HashMap::new();
        for (index, tag) in dictionaries.iter().enumerate() {
            let (code, _) = subtags(tag);
            let better = by_code.get(&code).is_none_or(|&chosen| {
                preference(tag, &code, &region) < preference(&dictionaries[chosen], &code, &region)
            });
            if better {
                by_code.insert(code.clone(), index);
                if let Some(lang) = lang(&code) {
                    languages.insert(lang, index);
                }
            }
        }
        let fallback = *by_code
            .get(&language)
            .or_else(|| by_code.get("en"))
            .or_else(|| by_code.values().min())?;
        Some(Self {
            requests,
            words: Mutex::new(vec![HashMap::new(); dictionaries.len()]),
            dictionaries,
            languages,
            fallback,
            capacity: CACHED_WORDS,
            blocks: Mutex::new(HashMap::new()),
        })
    }

    /// Runs `request` on the thread of the checker and waits for its result.
    fn run<R: Send + 'static>(
        &self,
        request: impl FnOnce(&mut dyn Backend) -> R + Send + 'static,
    ) -> Option<R> {
        let (reply, result) = mpsc::sync_channel(1);
        self.requests
            .send(Box::new(move |backend| {
                let _ = reply.send(request(backend));
            }))
            .ok()?;
        result.recv().ok()
    }

    /// The language of `text`. An unsure guess is kept when the language has a dictionary, since
    /// [`Self::check`] then verifies that most words are known.
    fn detect(&self, text: &str) -> Detected {
        let Some(info) = whatlang::detect(text) else {
            return Detected::Unknown;
        };
        match self.languages.get(&info.lang()) {
            Some(&index) => Detected::Dictionary(index),
            None if info.is_reliable() => Detected::Unsupported,
            None => Detected::Unknown,
        }
    }

    /// The detectable languages with a dictionary, sorted by name: the dictionary of each and
    /// its name in the language itself.
    pub(crate) fn languages(&self) -> Vec<(usize, &'static str)> {
        let mut languages: Vec<(usize, &'static str)> = self
            .languages
            .iter()
            .map(|(lang, &dictionary)| (dictionary, lang.name()))
            .collect();
        languages.sort_by_cached_key(|&(dictionary, name)| (name.to_lowercase(), dictionary));
        languages
    }

    /// The misspelt words of `prose`, in document order.
    #[cfg(test)]
    fn misspellings(&self, prose: &Prose, chosen: &[(Range<usize>, usize)]) -> Vec<Misspelling> {
        self.check(prose, chosen).misspellings
    }

    /// Checks `prose`. The blocks starting in one of the `chosen` source ranges are checked with
    /// its dictionary instead of a detected one. A block of which most words are unknown is
    /// checked with another installed dictionary that knows most of them, or left unchecked
    /// as written in a language without a dictionary.
    pub(crate) fn check(&self, prose: &Prose, chosen: &[(Range<usize>, usize)]) -> Checked {
        let mut sample = String::new();
        for segment in prose.blocks.iter().flat_map(|block| &block.segments) {
            if sample.len() >= DOCUMENT_SAMPLE {
                break;
            }
            sample.push_str(&segment.text);
            sample.push(' ');
        }
        let document = match self.detect(&sample) {
            Detected::Dictionary(index) => Some(index),
            Detected::Unsupported => None,
            Detected::Unknown => Some(self.fallback),
        };
        let mut plans: Vec<Planned> = Vec::new();
        {
            let mut blocks = self
                .blocks
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if blocks.len() > CACHED_BLOCKS {
                blocks.clear();
            }
            for block in &prose.blocks {
                let forced = chosen
                    .iter()
                    .find(|(range, _)| range.contains(&block.start))
                    .map(|&(_, dictionary)| dictionary);
                let dictionary = match forced {
                    Some(dictionary) => dictionary,
                    None => {
                        let detected = *blocks.entry(block.hash).or_insert_with(|| {
                            let text = block
                                .segments
                                .iter()
                                .map(|segment| segment.text.as_str())
                                .collect::<Vec<_>>()
                                .join(" ");
                            if text.chars().filter(|c| c.is_alphabetic()).count()
                                < DETECTION_LETTERS
                            {
                                Detected::Unknown
                            } else {
                                self.detect(&text)
                            }
                        });
                        match detected {
                            Detected::Dictionary(index) => index,
                            Detected::Unsupported => continue,
                            Detected::Unknown => match document {
                                Some(index) => index,
                                None => continue,
                            },
                        }
                    }
                };
                plans.push(Planned {
                    start: block.start,
                    dictionary,
                    chosen: forced.is_some(),
                    skipped: false,
                    words: block
                        .segments
                        .iter()
                        .flat_map(|segment| {
                            self::words(&segment.text).map(move |range| (segment, range))
                        })
                        .collect(),
                });
            }
        }
        let query: Vec<(usize, &str)> = plans
            .iter()
            .flat_map(|plan| {
                plan.words
                    .iter()
                    .map(|(segment, range)| (plan.dictionary, &segment.text[range.clone()]))
            })
            .collect();
        let mut verdicts: Vec<Vec<bool>> = Vec::with_capacity(plans.len());
        let mut answers = self.correct(&query).into_iter();
        for plan in &plans {
            verdicts.push(answers.by_ref().take(plan.words.len()).collect());
        }
        self.reconsider(&mut plans, &mut verdicts);
        let mut misspellings = Vec::new();
        let mut checked = Vec::new();
        for (plan, verdicts) in plans.iter().zip(&verdicts) {
            if plan.skipped {
                continue;
            }
            checked.push((plan.start, plan.dictionary));
            misspellings.extend(
                plan.words
                    .iter()
                    .zip(verdicts)
                    .filter(|(_, correct)| !**correct)
                    .map(|((segment, range), _)| Misspelling {
                        range: segment.source(range.start, false)..segment.source(range.end, true),
                        word: segment.text[range.clone()].to_owned(),
                        dictionary: plan.dictionary,
                    }),
            );
        }
        Checked {
            misspellings,
            blocks: checked,
        }
    }

    /// Checks the blocks of which most words are unknown with the other installed dictionaries,
    /// keeping the one that knows most of them, or leaves them out when none does.
    fn reconsider(&self, plans: &mut [Planned], verdicts: &mut [Vec<bool>]) {
        let suspicious: Vec<usize> = plans
            .iter()
            .zip(verdicts.iter())
            .enumerate()
            .filter(|(_, (plan, verdicts))| !plan.chosen && foreign(plan, verdicts))
            .map(|(index, _)| index)
            .collect();
        if suspicious.is_empty() {
            return;
        }
        let mut alternatives: Vec<usize> = self.languages.values().copied().collect();
        alternatives.sort_unstable();
        alternatives.dedup();
        let mut query = Vec::new();
        for &index in &suspicious {
            let plan = &plans[index];
            for &dictionary in &alternatives {
                if dictionary != plan.dictionary {
                    query.extend(
                        plan.words
                            .iter()
                            .map(|(segment, range)| (dictionary, &segment.text[range.clone()])),
                    );
                }
            }
        }
        let mut answers = self.correct(&query).into_iter();
        for &index in &suspicious {
            let plan = &mut plans[index];
            let mut best: Option<(usize, Vec<bool>)> = None;
            for &dictionary in &alternatives {
                if dictionary == plan.dictionary {
                    continue;
                }
                let found: Vec<bool> = answers.by_ref().take(plan.words.len()).collect();
                let (unknown, _) = unknown_words(plan, &found);
                if !foreign(plan, &found)
                    && best
                        .as_ref()
                        .is_none_or(|(_, best)| unknown < unknown_words(plan, best).0)
                {
                    best = Some((dictionary, found));
                }
            }
            match best {
                Some((dictionary, found)) => {
                    plan.dictionary = dictionary;
                    verdicts[index] = found;
                }
                // Written in a language without a dictionary.
                None => plan.skipped = true,
            }
        }
    }

    /// Whether each word is correct in its dictionary, asking the checker for those not cached.
    fn correct(&self, words: &[(usize, &str)]) -> Vec<bool> {
        // Verdicts are read once, so that clearing the cache during the check loses none.
        let mut verdicts = Vec::with_capacity(words.len());
        let mut unknown: Vec<(usize, String)> = Vec::new();
        {
            let cache = self.words.lock().unwrap_or_else(|error| error.into_inner());
            let mut seen = HashSet::new();
            for &(dictionary, word) in words {
                let verdict = cache[dictionary].get(word).copied();
                if verdict.is_none() && seen.insert((dictionary, word)) {
                    unknown.push((dictionary, word.to_owned()));
                }
                verdicts.push(verdict);
            }
        }
        let mut checked: Vec<HashMap<String, bool>> = vec![HashMap::new(); self.dictionaries.len()];
        for batch in unknown.chunks(CHECK_BATCH) {
            let tags = self.dictionaries.clone();
            let batch = batch.to_vec();
            let results = self
                .run(move |backend| {
                    batch
                        .into_iter()
                        .map(|(dictionary, word)| {
                            let correct = backend.check(&tags[dictionary], &word);
                            (dictionary, word, correct)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let mut cache = self.words.lock().unwrap_or_else(|error| error.into_inner());
            for (dictionary, word, correct) in results {
                if cache[dictionary].len() >= self.capacity {
                    cache[dictionary].clear();
                }
                // A word accepted meanwhile keeps its verdict.
                let correct = *cache[dictionary].entry(word.clone()).or_insert(correct);
                checked[dictionary].insert(word, correct);
            }
        }
        let cache = self.words.lock().unwrap_or_else(|error| error.into_inner());
        words
            .iter()
            .zip(verdicts)
            .map(|(&(dictionary, word), verdict)| {
                cache[dictionary]
                    .get(word)
                    .copied()
                    .or(verdict)
                    .or_else(|| checked[dictionary].get(word).copied())
                    // A word the checker could not answer for stays unmarked.
                    .unwrap_or(true)
            })
            .collect()
    }

    /// Replacements for `word`, best first.
    pub(crate) fn suggestions(&self, dictionary: usize, word: &str) -> Vec<String> {
        let tag = self.dictionaries[dictionary].clone();
        let word = word.to_owned();
        let mut suggestions = self
            .run(move |backend| backend.suggest(&tag, &word))
            .unwrap_or_default();
        suggestions.truncate(SUGGESTIONS);
        suggestions
    }

    /// Adds `word` to the personal dictionary, or only accepts it until exit when `ignore` is set.
    pub(crate) fn accept(&self, dictionary: usize, word: &str, ignore: bool) {
        {
            let mut cache = self.words.lock().unwrap_or_else(|error| error.into_inner());
            cache[dictionary].insert(word.to_owned(), true);
        }
        let tag = self.dictionaries[dictionary].clone();
        let word = word.to_owned();
        let _ = self.requests.send(Box::new(move |backend| {
            if ignore {
                backend.ignore(&tag, &word);
            } else {
                backend.add(&tag, &word);
            }
        }));
    }
}

/// The prose of a document, copied for checking away from the interface.
#[derive(Default)]
pub(crate) struct Prose {
    blocks: Vec<ProseBlock>,
}

struct ProseBlock {
    /// Where the block starts in the document.
    start: usize,
    hash: u64,
    segments: Vec<Segment>,
}

/// Displayed text that runs on across formatting marks, such as `pré*fé*rence`.
struct Segment {
    text: String,
    /// Where each piece of `text` starts, in `text` and in the document.
    pieces: Vec<(usize, usize)>,
}

impl Segment {
    /// The document offset of the text offset `offset`, which ends a word when `end` is set.
    fn source(&self, offset: usize, end: bool) -> usize {
        let index = self.pieces.partition_point(
            |&(start, _)| {
                if end { start < offset } else { start <= offset }
            },
        );
        let (start, source) = self.pieces[index.saturating_sub(1)];
        source + offset - start
    }
}

impl Prose {
    /// Collects the text of the blocks, leaving out code, HTML, metadata and bare links.
    pub(crate) fn new(document: &Document) -> Self {
        let rope = document.rope();
        let blocks = document
            .ast()
            .blocks
            .iter()
            .filter(|block| checked(block.kind))
            .filter_map(|block| {
                let mut skipped = 0usize;
                // Depth of inline `<code>` and `<samp>` tags.
                let mut code = 0usize;
                let mut segments = Vec::new();
                let mut current: Option<Segment> = None;
                // Whether only formatting marks separate the next text from `current`.
                let mut joined = false;
                for span in block.events() {
                    match span.event {
                        Event::Start(tag) if skipped > 0 || unchecked(tag) => {
                            skipped += 1;
                            joined = false;
                        }
                        Event::End(_) if skipped > 0 => {
                            skipped -= 1;
                            joined = false;
                        }
                        Event::Start(tag) => joined &= formatting(tag),
                        Event::End(tag) => joined &= formatting_end(*tag),
                        Event::InlineHtml(_) => match &span.html {
                            Some(InlineHtml::Start(InlineStyle::Code)) => {
                                code += 1;
                                joined = false;
                            }
                            Some(InlineHtml::End(InlineStyle::Code)) => {
                                code = code.saturating_sub(1);
                                joined = false;
                            }
                            // Other inline styles, like `<b>`, format the text around them.
                            Some(InlineHtml::Start(_) | InlineHtml::End(_)) => {}
                            _ => joined = false,
                        },
                        // Escapes and entities differ from their source and are left out.
                        Event::Text(text)
                            if code == 0
                                && rope
                                    .get_byte_slice(span.byte_range.clone())
                                    .is_some_and(|source| source == text.as_ref()) =>
                        {
                            let start = span.byte_range.start;
                            match &mut current {
                                Some(segment) if joined => {
                                    segment.pieces.push((segment.text.len(), start));
                                    segment.text.push_str(text);
                                }
                                _ => {
                                    segments.extend(current.take());
                                    current = Some(Segment {
                                        text: text.to_string(),
                                        pieces: vec![(0, start)],
                                    });
                                }
                            }
                            joined = true;
                        }
                        _ => joined = false,
                    }
                }
                segments.extend(current);
                (!segments.is_empty()).then_some(ProseBlock {
                    start: block.byte_range.start,
                    hash: block.content_hash,
                    segments,
                })
            })
            .collect();
        Self { blocks }
    }
}

/// Inline formatting that can split a displayed word.
fn formatting(tag: &Tag) -> bool {
    matches!(
        tag,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Superscript
            | Tag::Subscript
            | Tag::Link { .. }
    )
}

fn formatting_end(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::Link
    )
}

/// Whether blocks of `kind` can hold prose to check.
pub(crate) fn checked(kind: BlockKind) -> bool {
    !matches!(
        kind,
        BlockKind::CodeBlock
            | BlockKind::HtmlBlock
            | BlockKind::ThematicBreak
            | BlockKind::PageBreak
    )
}

fn unchecked(tag: &Tag) -> bool {
    matches!(
        tag,
        Tag::CodeBlock(_)
            | Tag::HtmlBlock
            | Tag::MetadataBlock(_)
            | Tag::Link {
                link_type: LinkType::Autolink | LinkType::Email,
                ..
            }
    )
}

/// The words of `text` worth checking: no numbers, acronyms, inner capitals, single letters,
/// file names, paths, addresses or e-mails.
///
/// Each run without whitespace is examined once, so that long runs stay linear.
pub(crate) fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    text.split(char::is_whitespace)
        .filter(|token| {
            !token.is_empty()
                && !(token.contains("://")
                    || token.contains(['@', '/', '\\'])
                    || token.starts_with("www."))
        })
        .flat_map(move |token| {
            let base = token.as_ptr() as usize - text.as_ptr() as usize;
            token
                .split_word_bound_indices()
                .filter(|(_, word)| checkable(word))
                .map(move |(start, word)| base + start..base + start + word.len())
        })
}

fn checkable(word: &str) -> bool {
    let mut letters = 0;
    for (index, c) in word.chars().enumerate() {
        if c.is_numeric() || c == '_' || c == '.' || (index > 0 && c.is_uppercase()) {
            return false;
        }
        letters += usize::from(c.is_alphabetic());
    }
    letters >= 2
}

/// The distinct words of `plan` unknown to its dictionary, and all its distinct words.
fn unknown_words(plan: &Planned, verdicts: &[bool]) -> (usize, usize) {
    let mut words: HashMap<&str, bool> = HashMap::new();
    for ((segment, range), &correct) in plan.words.iter().zip(verdicts) {
        words.insert(&segment.text[range.clone()], correct);
    }
    let unknown = words.values().filter(|correct| !**correct).count();
    (unknown, words.len())
}

/// Whether the dictionary of `plan` knows too few of its words for the block to be written in
/// its language: half of the distinct words or more, from [`LANGUAGE_WORDS`] words.
fn foreign(plan: &Planned, verdicts: &[bool]) -> bool {
    let (unknown, words) = unknown_words(plan, verdicts);
    words >= LANGUAGE_WORDS && unknown * 2 >= words
}

/// The language and region of a tag such as `fr_FR`, `en-US` or `sr-Latn-RS`.
fn subtags(tag: &str) -> (String, String) {
    let mut parts = tag.split(['_', '-', '.', '@']);
    let language = parts.next().unwrap_or_default().to_ascii_lowercase();
    let region = parts
        .find(|part| {
            (part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()))
                || (part.len() == 3 && part.chars().all(|c| c.is_ascii_digit()))
        })
        .unwrap_or_default()
        .to_ascii_uppercase();
    (language, region)
}

/// Orders the dictionaries of one language: the region of the user first, then the generic
/// dictionary, then the main region of the language.
fn preference(tag: &str, language: &str, user_region: &str) -> (u8, usize, String) {
    let (_, region) = subtags(tag);
    let main = match language {
        "en" => "US",
        "sv" => "SE",
        "da" => "DK",
        "nb" | "nn" | "no" => "NO",
        "cs" => "CZ",
        "el" => "GR",
        "uk" => "UA",
        "ca" => "ES",
        "sl" => "SI",
        "et" => "EE",
        "ja" => "JP",
        "ko" => "KR",
        "he" => "IL",
        "zh" => "CN",
        "vi" => "VN",
        "fa" => "IR",
        "sr" => "RS",
        "be" => "BY",
        "ka" => "GE",
        "hy" => "AM",
        "cy" => "GB",
        "af" => "ZA",
        "hi" => "IN",
        _ => "",
    };
    let rank = if !region.is_empty() && region == user_region {
        0
    } else if region.is_empty() {
        1
    } else if region == main || (main.is_empty() && region.eq_ignore_ascii_case(language)) {
        2
    } else {
        3
    };
    (rank, tag.len(), tag.to_owned())
}

/// The detectable language of an ISO 639-1 code.
fn lang(code: &str) -> Option<Lang> {
    Some(match code {
        "af" => Lang::Afr,
        "ak" => Lang::Aka,
        "am" => Lang::Amh,
        "ar" => Lang::Ara,
        "az" => Lang::Aze,
        "be" => Lang::Bel,
        "bg" => Lang::Bul,
        "bn" => Lang::Ben,
        "ca" => Lang::Cat,
        "cs" => Lang::Ces,
        "cy" => Lang::Cym,
        "da" => Lang::Dan,
        "de" => Lang::Deu,
        "el" => Lang::Ell,
        "en" => Lang::Eng,
        "eo" => Lang::Epo,
        "es" => Lang::Spa,
        "et" => Lang::Est,
        "fa" => Lang::Pes,
        "fi" => Lang::Fin,
        "fr" => Lang::Fra,
        "gu" => Lang::Guj,
        "he" => Lang::Heb,
        "hi" => Lang::Hin,
        "hr" => Lang::Hrv,
        "hu" => Lang::Hun,
        "hy" => Lang::Hye,
        "id" => Lang::Ind,
        "it" => Lang::Ita,
        "ja" => Lang::Jpn,
        "jv" => Lang::Jav,
        "ka" => Lang::Kat,
        "km" => Lang::Khm,
        "kn" => Lang::Kan,
        "ko" => Lang::Kor,
        "la" => Lang::Lat,
        "lt" => Lang::Lit,
        "lv" => Lang::Lav,
        "mk" => Lang::Mkd,
        "ml" => Lang::Mal,
        "mr" => Lang::Mar,
        "my" => Lang::Mya,
        "nb" | "no" => Lang::Nob,
        "ne" => Lang::Nep,
        "nl" => Lang::Nld,
        "or" => Lang::Ori,
        "pa" => Lang::Pan,
        "pl" => Lang::Pol,
        "pt" => Lang::Por,
        "ro" => Lang::Ron,
        "ru" => Lang::Rus,
        "si" => Lang::Sin,
        "sk" => Lang::Slk,
        "sl" => Lang::Slv,
        "sn" => Lang::Sna,
        "sr" => Lang::Srp,
        "sv" => Lang::Swe,
        "ta" => Lang::Tam,
        "te" => Lang::Tel,
        "th" => Lang::Tha,
        "tk" => Lang::Tuk,
        "tl" => Lang::Tgl,
        "tr" => Lang::Tur,
        "uk" => Lang::Ukr,
        "ur" => Lang::Urd,
        "uz" => Lang::Uzb,
        "vi" => Lang::Vie,
        "yi" => Lang::Yid,
        "zh" => Lang::Cmn,
        "zu" => Lang::Zul,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Knows a few French and English words, and suggests by swapping the first two letters.
    struct Fake {
        added: std::sync::Arc<Mutex<Vec<String>>>,
    }

    const FRENCH: &[&str] = &[
        "le",
        "la",
        "les",
        "un",
        "une",
        "chat",
        "dort",
        "sur",
        "canapé",
        "du",
        "salon",
        "pendant",
        "que",
        "pluie",
        "tombe",
        "doucement",
        "jardin",
        "préférence",
        "et",
        "il",
        "rêve",
        "de",
        "souris",
        "été",
        "texte",
        "en",
        "français",
        "voir",
        "lien",
        "ou",
    ];
    const ENGLISH: &[&str] = &[
        "the", "cat", "sleeps", "on", "sofa", "in", "living", "room", "while", "rain", "falls",
        "softly", "garden", "and", "it", "dreams", "of", "mice", "is", "english", "text",
    ];

    impl Backend for Fake {
        fn dictionaries(&mut self) -> Vec<String> {
            ["en_GB", "en_US", "fr_CA", "fr_FR", "fr_FR"]
                .map(String::from)
                .to_vec()
        }

        fn check(&mut self, dictionary: &str, word: &str) -> bool {
            let words = if dictionary.starts_with("fr") {
                FRENCH
            } else {
                ENGLISH
            };
            words.contains(&word.to_lowercase().as_str())
                || self.added.lock().unwrap().iter().any(|added| added == word)
        }

        fn suggest(&mut self, _: &str, word: &str) -> Vec<String> {
            let mut chars: Vec<char> = word.chars().collect();
            chars.swap(0, 1);
            vec![chars.into_iter().collect()]
        }

        fn add(&mut self, _: &str, word: &str) {
            self.added.lock().unwrap().push(word.to_owned());
        }

        fn ignore(&mut self, dictionary: &str, word: &str) {
            self.add(dictionary, word);
        }
    }

    fn speller(locale: &str) -> (Speller, std::sync::Arc<Mutex<Vec<String>>>) {
        let added = std::sync::Arc::default();
        let backend = Fake {
            added: std::sync::Arc::clone(&added),
        };
        (
            Speller::new(move || Some(Box::new(backend)), Some(locale)).unwrap(),
            added,
        )
    }

    fn misspelt(speller: &Speller, text: &str) -> Vec<(String, String)> {
        let document = Document::new(text, None);
        speller
            .misspellings(&Prose::new(&document), &[])
            .into_iter()
            .map(|misspelling| {
                (
                    misspelling.word,
                    speller.dictionaries[misspelling.dictionary].clone(),
                )
            })
            .collect()
    }

    #[test]
    fn chooses_the_dictionary_of_each_block() {
        let (speller, _) = speller("fr-FR");
        assert_eq!(speller.dictionaries, ["en_GB", "en_US", "fr_CA", "fr_FR"]);
        let text = "Le chat dort sur le canapé du salon pendant que la pluie tombe doucement sur le jardin, et il rêve de sourris.\n\n\
                    The cat sleeps on the sofa in the living room while the rain falls softly on the garden, and it dreams of mize.\n\n\
                    Un chatt.\n";
        assert_eq!(
            misspelt(&speller, text),
            [
                ("sourris".into(), "fr_FR".into()),
                ("mize".into(), "en_US".into()),
                ("chatt".into(), "fr_FR".into()),
            ]
        );
    }

    #[test]
    fn short_documents_use_the_system_locale() {
        let (speller, _) = speller("en-GB");
        assert_eq!(
            misspelt(&speller, "The catt"),
            [("catt".to_owned(), "en_GB".to_owned())]
        );
    }

    #[test]
    fn skips_code_links_and_technical_words() {
        let (speller, _) = speller("fr-FR");
        let text = "---\ntitle: Erreurr\n---\n\nUn `codde` et [lien](https://exemple.fr/chemn) voir <https://exemple.fr/autre> \
                    ou jean@exemple.fr, HTML, GitHub, v2, fichier.md, a/b.\n\n```\nfaute ici\n```\n\n<div>balisse</div>\n\n\\*échapé &amp; texte\n";
        assert_eq!(
            misspelt(&speller, text),
            [("échapé".to_owned(), "fr_FR".to_owned())]
        );
    }

    #[test]
    fn accepted_words_are_no_longer_misspelt() {
        let (speller, added) = speller("fr-FR");
        assert_eq!(misspelt(&speller, "Un chatt").len(), 1);
        assert_eq!(speller.suggestions(3, "chatt"), ["hcatt"]);
        speller.accept(3, "chatt", false);
        assert!(misspelt(&speller, "Un chatt").is_empty());
        speller.run(|_| ()).unwrap();
        assert_eq!(*added.lock().unwrap(), ["chatt"]);
    }

    #[test]
    fn long_runs_without_spaces_split_in_linear_time() {
        let text = "mot,".repeat(250_000);
        let started = std::time::Instant::now();
        assert_eq!(words(&text).count(), 250_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let words: Vec<_> = words("Un été, voir https://exemple.fr/a et a/b ou x@y.fr fin")
            .map(|range| range.start)
            .collect();
        assert_eq!(words, [0, 3, 10, 36, 43, 53]);
    }

    #[test]
    fn skips_inline_html_code() {
        let (speller, _) = speller("fr-FR");
        let text = "Un <code>chatt</code>, une <samp>sourris</samp> et un <b>chi</b>en.\n";
        assert_eq!(
            misspelt(&speller, text),
            [("chien".to_owned(), "fr_FR".to_owned())]
        );
    }

    #[test]
    fn words_run_on_across_formatting_marks() {
        let (speller, _) = speller("fr-FR");
        let text = "La pré*fé*rence du chat et une sour**ris** ou **Mark**down.\n";
        assert_eq!(
            misspelt(&speller, text),
            [
                ("sourris".to_owned(), "fr_FR".to_owned()),
                ("Markdown".to_owned(), "fr_FR".to_owned()),
            ]
        );
        let document = Document::new(text, None);
        let ranges: Vec<_> = speller
            .misspellings(&Prose::new(&document), &[])
            .into_iter()
            .map(|misspelling| &text[misspelling.range])
            .collect();
        assert_eq!(ranges, ["sour**ris", "Mark**down"]);
    }

    #[test]
    fn clearing_the_cache_loses_no_misspelling() {
        let (mut speller, _) = speller("fr-FR");
        speller.capacity = 2;
        // Enough known words for the block to stay in French.
        let text = "Le chat dort sur le canapé du salon pendant que la pluie tombe doucement \
                    sur le jardin, et il rêve: chatt, chiien, sourris, pluiie et jardinn.";
        let expected = ["chatt", "chiien", "sourris", "pluiie", "jardinn"];
        for _ in 0..2 {
            let found: Vec<String> = misspelt(&speller, text)
                .into_iter()
                .map(|(word, _)| word)
                .collect();
            assert_eq!(found, expected);
        }
    }

    #[test]
    fn checks_a_block_in_the_language_chosen_for_it() {
        let (speller, _) = speller("fr-FR");
        assert_eq!(
            speller
                .languages()
                .into_iter()
                .map(|(dictionary, name)| (speller.dictionaries[dictionary].as_str(), name))
                .collect::<Vec<_>>(),
            [("en_US", "English"), ("fr_FR", "Français")]
        );
        let text = "Le chat dort sur le canapé du salon pendant que la pluie tombe doucement sur le jardin, et il rêve de sourris.\n\nThe catt sleeps.\n";
        let document = Document::new(text, None);
        let english = speller.languages[&Lang::Eng];
        let second = text.find("The").unwrap();
        let found = |chosen: &[(Range<usize>, usize)]| -> Vec<String> {
            speller
                .misspellings(&Prose::new(&document), chosen)
                .into_iter()
                .map(|misspelling| misspelling.word)
                .collect()
        };
        assert_eq!(found(&[]), ["sourris", "The", "catt", "sleeps"]);
        assert_eq!(found(&[(second..text.len(), english)]), ["sourris", "catt"]);
        let french = speller.languages[&Lang::Fra];
        assert_eq!(
            speller
                .check(&Prose::new(&document), &[(second..text.len(), english)])
                .blocks,
            [(0, french), (second, english)]
        );
    }

    #[test]
    #[ignore = "requires the French dictionary of the system"]
    fn the_system_checker_leaves_italian_alone_but_not_french() {
        let speller = Speller::system().expect("the system has no spell checker");
        for italian in [
            "Il gatto dorme sul divano del salotto mentre la pioggia cade dolcemente sul giardino.",
            "Per installare il programma, aprire il terminale e digitare il comando.",
            "Oggi è una bella giornata e andiamo al mare con gli amici.",
        ] {
            let text = format!(
                "Le chat dort sur le canapé du salon pendant que la pluie tombe sur une sourris.\n\n{italian}\n"
            );
            let document = Document::new(&text, None);
            let found: Vec<String> = speller
                .misspellings(&Prose::new(&document), &[])
                .into_iter()
                .map(|misspelling| misspelling.word)
                .collect();
            assert_eq!(found, ["sourris"], "{italian}");
        }
    }

    #[test]
    fn keeps_the_dictionary_of_short_blocks_full_of_misspellings() {
        let (speller, _) = speller("fr-FR");
        let text = "Le chat dort sur le canapé du salon pendant que la pluie tombe doucement sur le jardin.\n\n\
                    Un chatt et sourris.\n";
        assert_eq!(
            misspelt(&speller, text),
            [
                ("chatt".to_owned(), "fr_FR".to_owned()),
                ("sourris".to_owned(), "fr_FR".to_owned()),
            ]
        );
    }

    #[test]
    fn leaves_paragraphs_in_languages_without_dictionary_unchecked() {
        let (speller, _) = speller("fr-FR");
        let text = "Le chat dort sur le canapé du salon pendant que la pluie tombe doucement sur le jardin, et il rêve de sourris.\n\n\
                    Il gatto dorme sul divano del salotto mentre la pioggia cade dolcemente sul giardino.\n\n\
                    The catt is on the sofa and it sleeps.\n";
        let document = Document::new(text, None);
        let checked = speller.check(&Prose::new(&document), &[]);
        let found: Vec<(&str, &str)> = checked
            .misspellings
            .iter()
            .map(|misspelling| {
                (
                    misspelling.word.as_str(),
                    speller.dictionaries[misspelling.dictionary].as_str(),
                )
            })
            .collect();
        // The short English sentence is checked in English, the Italian one not at all.
        assert_eq!(found, [("sourris", "fr_FR"), ("catt", "en_US")]);
        let starts: Vec<usize> = checked.blocks.iter().map(|&(start, _)| start).collect();
        assert_eq!(starts, [0, text.find("The").unwrap()]);
    }

    #[test]
    fn prefers_the_dictionary_of_the_user_region() {
        let (speller, _) = speller("fr-CA");
        assert_eq!(speller.dictionaries[speller.fallback], "fr_CA");
        assert_eq!(speller.dictionaries[speller.languages[&Lang::Eng]], "en_US");
    }
}
