//! Bounded syntax analysis. Whole texts are analysed in the background; an edit of the Markdown
//! source colours a bounded number of lines again during render.
use ropey::Rope;
use std::{
    borrow::Cow,
    ops::Range,
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use syntect::{
    highlighting::{
        Color, HighlightIterator, HighlightState, Highlighter, StyleModifier, Theme, ThemeItem,
    },
    parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet},
};

pub(super) const MAX_BYTES: usize = 2 * 1024 * 1024;
pub(super) const MAX_LINE_BYTES: usize = 16 * 1024;
const MAX_SPANS: usize = 1_000_000;
/// The path that selects the Markdown grammar.
const MARKDOWN: &str = "document.md";
/// Lines between two saved states of the Markdown analysis.
const CHECKPOINT_LINES: usize = 32;
/// Lines that an edit colours again at most, about 2 ms, before a full analysis takes over.
const MAX_EDITED_LINES: usize = 160;
/// Suffixes and code block languages read with another grammar, found by
/// extension or name.
const ALIASES: &[(&str, &str)] = &[
    ("xaml", "xml"),
    ("csproj", "xml"),
    ("vcxproj", "xml"),
    // Code block languages that no grammar lists.
    ("batch", "bat"),
    ("csharp", "cs"),
    ("docker", "dockerfile"),
    ("golang", "go"),
    ("jsonc", "json"),
    ("objc", "objective-c"),
    ("pwsh", "ps1"),
    ("shell", "sh"),
];
/// Syntect reads these as Ruby Haml and Bash; bat has their own grammars.
const BAT_FIRST: &[&str] = &["sass", "fish"];
/// Each regex compiles on its first use, a few MiB for a rich grammar. A
/// grammar stays compiled between files, then is freed once unused this long.
const IDLE_RELEASE: Duration = Duration::from_secs(30);

/// The grammar packs, searched in order and never merged: linking them into one
/// set would load every grammar at once, while a pack loads a grammar on first use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pack {
    /// Syntect's own, searched first so that its grammars keep their colors where
    /// bat's pack has one too.
    Syntect,
    /// bat's, for the languages Syntect lacks.
    Bat,
}

const PACKS: [Pack; 2] = [Pack::Syntect, Pack::Bat];

impl Pack {
    fn load(self) -> SyntaxSet {
        match self {
            Self::Syntect => SyntaxSet::load_defaults_newlines(),
            Self::Bat => two_face::syntax::extra_newlines(),
        }
    }
}

/// One copy of each pack, in `PACKS` order, to find grammars.
type Packs = [Arc<SyntaxSet>; 2];

fn load_packs() -> Packs {
    PACKS.map(|pack| Arc::new(pack.load()))
}

/// The grammar `lookup` finds in `pack`, with its index.
fn locate(
    packs: &Packs,
    pack: Pack,
    lookup: impl Fn(&SyntaxSet) -> Option<&SyntaxReference>,
) -> Option<(Pack, usize)> {
    let set = &packs[pack as usize];
    let syntax = lookup(set)?;
    let index = set
        .syntaxes()
        .iter()
        .position(|item| std::ptr::eq(item, syntax))?;
    Some((pack, index))
}

/// The first pack where `lookup` finds a grammar, with that grammar's index.
fn search(
    packs: &Packs,
    lookup: impl Fn(&SyntaxSet) -> Option<&SyntaxReference>,
) -> Option<(Pack, usize)> {
    PACKS
        .into_iter()
        .find_map(|pack| locate(packs, pack, &lookup))
}

fn find(packs: &Packs, path: &str, text: &str) -> Option<(Pack, usize)> {
    let path = std::path::Path::new(path);
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    BAT_FIRST
        .iter()
        .any(|preferred| extension.eq_ignore_ascii_case(preferred))
        .then(|| {
            locate(packs, Pack::Bat, |set| {
                set.find_syntax_by_extension(extension)
            })
        })
        .flatten()
        .or_else(|| search(packs, |set| set.find_syntax_by_extension(name)))
        .or_else(|| {
            ALIASES
                .iter()
                .find(|(from, _)| extension.eq_ignore_ascii_case(from))
                .and_then(|(_, to)| search(packs, |set| set.find_syntax_by_token(to)))
        })
        .or_else(|| search(packs, |set| set.find_syntax_by_extension(extension)))
        .or_else(|| search(packs, |set| set.find_syntax_by_token(extension)))
        .or_else(|| {
            text.lines()
                .next()
                .filter(|line| line.len() <= MAX_LINE_BYTES)
                .and_then(|line| search(packs, |set| set.find_syntax_by_first_line(line)))
        })
}

/// A grammar and the pack copy holding its compiled regexes.
struct Grammar {
    set: Arc<SyntaxSet>,
    index: usize,
}

impl Grammar {
    fn syntax(&self) -> &SyntaxReference {
        &self.set.syntaxes()[self.index]
    }
}

struct Entry {
    pack: Pack,
    grammar: Arc<Grammar>,
    used: Instant,
}

/// Each grammar compiles in a pack copy of its own, so that it is freed alone
/// once unused, whatever the others do. The search packs serve the first
/// grammar of each pack: a copy costs at most 1.5 ms and 1.2 MiB.
struct Cache {
    /// The search packs and when a grammar was last looked up.
    packs: Option<(Packs, Instant)>,
    grammars: Vec<Entry>,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    packs: None,
    grammars: Vec::new(),
});

fn cache() -> MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn grammar(path: &str, text: &str) -> Option<Arc<Grammar>> {
    let mut cache = cache();
    let now = Instant::now();
    if cache.packs.is_none() && cache.grammars.is_empty() {
        release_when_idle();
    }
    let packs = match &mut cache.packs {
        Some((packs, searched)) => {
            *searched = now;
            packs.clone()
        }
        None => cache.packs.insert((load_packs(), now)).0.clone(),
    };
    let (pack, index) = find(&packs, path, text)?;
    // Colors nothing: no need to keep it.
    if packs[pack as usize].syntaxes()[index].name == "Plain Text" {
        return None;
    }
    let position = cache
        .grammars
        .iter()
        .position(|entry| entry.pack == pack && entry.grammar.index == index);
    let entry = match position {
        Some(position) => &mut cache.grammars[position],
        None => {
            let search = &packs[pack as usize];
            let set = if cache
                .grammars
                .iter()
                .any(|entry| Arc::ptr_eq(&entry.grammar.set, search))
            {
                Arc::new(pack.load())
            } else {
                search.clone()
            };
            cache.grammars.push(Entry {
                pack,
                grammar: Arc::new(Grammar { set, index }),
                used: now,
            });
            cache.grammars.last_mut().expect("grammar just added")
        }
    };
    entry.used = now;
    Some(entry.grammar.clone())
}

/// What `expire` took out of the cache, to drop once it is unlocked.
struct Released {
    grammars: Vec<Arc<Grammar>>,
    packs: Option<Packs>,
}

/// Takes out the grammars that no analysis holds and none asked for during
/// `IDLE_RELEASE`, then the search packs once unused as long, or at once if a
/// released grammar compiled in them. Returns how long until the next check,
/// or `None` once the cache is empty.
fn expire(cache: &mut Cache, now: Instant) -> (Released, Option<Duration>) {
    let idle = |used: Instant| now.saturating_duration_since(used) >= IDLE_RELEASE;
    let mut grammars = Vec::new();
    cache.grammars.retain(|entry| {
        let unused = idle(entry.used) && Arc::strong_count(&entry.grammar) == 1;
        if unused {
            grammars.push(entry.grammar.clone());
        }
        !unused
    });
    let packs = cache
        .packs
        .take_if(|(packs, searched)| {
            idle(*searched)
                || grammars
                    .iter()
                    .any(|grammar| packs.iter().any(|search| Arc::ptr_eq(search, &grammar.set)))
        })
        .map(|(packs, _)| packs);
    let next = cache
        .grammars
        .iter()
        .map(|entry| entry.used)
        .chain(cache.packs.as_ref().map(|(_, searched)| *searched))
        .min()
        .map(|used| {
            IDLE_RELEASE
                .saturating_sub(now.saturating_duration_since(used))
                .max(Duration::from_secs(1))
        });
    (Released { grammars, packs }, next)
}

/// Frees each grammar `IDLE_RELEASE` after its last use, while the cache holds
/// any. The next analysis loads it again in a few milliseconds and compiles it
/// anew. Should the thread not start, compiled grammars stay until exit.
fn release_when_idle() {
    let _watcher = std::thread::Builder::new()
        .name("syntax-release".into())
        .spawn(|| {
            loop {
                let (released, next) = expire(&mut cache(), Instant::now());
                if !released.grammars.is_empty() || released.packs.is_some() {
                    drop(released);
                    return_freed_memory();
                }
                let Some(wait) = next else {
                    return;
                };
                std::thread::sleep(wait);
            }
        });
}

/// Hands freed heap pages back to the system: glibc keeps them mapped until
/// asked, other allocators need no call.
fn return_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim only releases free pages and reads no caller memory.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Span {
    pub(super) range: Range<usize>,
    pub(super) kind: u8,
}

/// RGB values encode categories only; render resolves the current MDen theme on every frame, so
/// switching themes never requires another parse.
static THEME: LazyLock<Theme> = LazyLock::new(|| {
    let mut theme = Theme::default();
    for (scope, kind) in [
        ("comment", 1),
        ("string", 2),
        ("constant", 3),
        ("keyword, storage", 4),
        ("entity.name, support", 5),
        ("variable", 7),
        ("invalid", 6),
        (
            "markup.heading, markup.list.numbered.bullet, markup.list.unnumbered.bullet, punctuation.definition.blockquote",
            8,
        ),
        ("markup.bold", 9),
        ("markup.italic", 10),
        ("markup.raw.inline", 2),
        ("meta.link, meta.image, markup.underline.link", 4),
        (
            "punctuation.definition.bold, punctuation.definition.italic, punctuation.definition.raw.code-fence",
            1,
        ),
        ("entity.name.section.markdown", 8),
        ("text.html.markdown meta.tag", 1),
        ("text.html.markdown entity.name.tag", 4),
        ("text.html.markdown entity.other.attribute-name", 7),
    ] {
        theme.scopes.push(ThemeItem {
            scope: scope.parse().expect("static syntax selector"),
            style: StyleModifier {
                foreground: Some(Color {
                    r: kind,
                    g: 0,
                    b: 0,
                    a: 255,
                }),
                ..Default::default()
            },
        });
    }
    theme
});
static HIGHLIGHTER: LazyLock<Highlighter<'static>> = LazyLock::new(|| Highlighter::new(&THEME));

/// Colours the lines of a text one after another.
struct Session {
    grammar: Arc<Grammar>,
    parse: ParseState,
    highlight: HighlightState,
}

impl Session {
    fn start(grammar: Arc<Grammar>) -> Self {
        Self {
            parse: ParseState::new(grammar.syntax()),
            highlight: HighlightState::new(&HIGHLIGHTER, ScopeStack::new()),
            grammar,
        }
    }

    fn resume(grammar: Arc<Grammar>, checkpoint: &Checkpoint) -> Self {
        Self {
            grammar,
            parse: checkpoint.parse.clone(),
            highlight: checkpoint.highlight.clone(),
        }
    }

    fn checkpoint(&self, byte: usize) -> Checkpoint {
        Checkpoint {
            byte,
            parse: self.parse.clone(),
            highlight: self.highlight.clone(),
        }
    }

    fn matches(&self, checkpoint: &Checkpoint) -> bool {
        self.parse == checkpoint.parse && self.highlight == checkpoint.highlight
    }

    /// Colours `line`, found at byte `offset`. Returns false for a line beyond the limits, or
    /// when the grammar fails.
    fn line(&mut self, line: &str, offset: usize, spans: &mut Vec<Span>) -> bool {
        if line.len() > MAX_LINE_BYTES || spans.len() >= MAX_SPANS {
            return false;
        }
        let Ok(operations) = self.parse.parse_line(line, &self.grammar.set) else {
            return false;
        };
        let mut start = offset;
        for (style, part) in
            HighlightIterator::new(&mut self.highlight, &operations, line, &HIGHLIGHTER)
        {
            let end = start + part.len();
            if style.foreground.g == 0
                && style.foreground.b == 0
                && (1..=10).contains(&style.foreground.r)
            {
                spans.push(Span {
                    range: start..end,
                    kind: style.foreground.r,
                });
            }
            start = end;
        }
        true
    }
}

pub(super) fn analyse(language: &str, text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    if text.len() > MAX_BYTES {
        return spans;
    }
    let Some(grammar) = grammar(&format!("block.{language}"), text) else {
        return spans;
    };
    let mut session = Session::start(grammar);
    let mut offset = 0;
    for line in syntect::util::LinesWithEndings::from(text) {
        // Stop at a whole logical line: a partial parse cannot preserve context.
        if !session.line(line, offset, &mut spans) {
            break;
        }
        offset += line.len();
    }
    spans
}

/// Syntect's state at the start of a line.
#[derive(Clone)]
struct Checkpoint {
    byte: usize,
    parse: ParseState,
    highlight: HighlightState,
}

// SAFETY: with Oniguruma, a parse state can keep the captures of a match in an `onig::Region`,
// which owns its buffers and frees them when dropped. Nothing ties them to the creating thread,
// so a full analysis can hand its checkpoints over to the thread that renders.
unsafe impl Send for Checkpoint {}

/// Colours of a Markdown source, which an edit updates from the line before it to the first
/// line where syntect is in the same state as before.
pub(super) struct Markdown {
    pub(super) spans: Vec<Span>,
    /// The state every `CHECKPOINT_LINES` lines or so, starting at the first line.
    checkpoints: Vec<Checkpoint>,
}

impl Markdown {
    /// Colours `text`, or returns None when it is beyond the limits of the analysis.
    pub(super) fn analyse(text: &Rope) -> Option<Self> {
        if text.len_bytes() > MAX_BYTES {
            return None;
        }
        let mut session = Session::start(grammar(MARKDOWN, "")?);
        let mut markdown = Self {
            spans: Vec::new(),
            checkpoints: vec![session.checkpoint(0)],
        };
        let mut byte = 0;
        for (index, line) in text.lines().enumerate() {
            if line.len_bytes() == 0 {
                break;
            }
            if index > 0 && index % CHECKPOINT_LINES == 0 {
                markdown.checkpoints.push(session.checkpoint(byte));
            }
            let line = Cow::from(line);
            if !session.line(&line, byte, &mut markdown.spans) {
                return None;
            }
            byte += line.len();
        }
        Some(markdown)
    }

    /// Updates the colours after `old` became the text ending at `new_end` in `text`. Returns
    /// the range coloured again, and whether the colours after it still hold. When they do
    /// not, the colours from that range on keep their place but may be wrong.
    pub(super) fn edit(
        &mut self,
        text: &Rope,
        old: Range<usize>,
        new_end: usize,
    ) -> (Range<usize>, bool) {
        let delta = new_end as isize - old.end as isize;
        // States before the edit still hold, such as the first one, at the start of the text.
        let valid = self
            .checkpoints
            .partition_point(|checkpoint| checkpoint.byte <= old.start);
        let Some(restart) = valid.checked_sub(1).map(|index| &self.checkpoints[index]) else {
            return (0..0, false);
        };
        let begin = restart.byte;
        let Some(grammar) = grammar(MARKDOWN, "") else {
            return (begin..begin, false);
        };
        let mut session = Session::resume(grammar, restart);
        // Checkpoints whose line break follows the edit, where the colouring can stop.
        let mut next = self
            .checkpoints
            .partition_point(|checkpoint| checkpoint.byte <= old.end);
        let mut spans = Vec::new();
        let mut checkpoints = Vec::new();
        let mut byte = begin;
        let mut index = text.byte_to_line(begin);
        let mut lines = 0;
        let (end, converged) = loop {
            while self
                .checkpoints
                .get(next)
                .is_some_and(|checkpoint| checkpoint.byte.wrapping_add_signed(delta) < byte)
            {
                next += 1;
            }
            if let Some(checkpoint) = self.checkpoints.get(next)
                && checkpoint.byte.wrapping_add_signed(delta) == byte
                && session.matches(checkpoint)
            {
                break (byte, true);
            }
            if byte >= text.len_bytes() {
                next = self.checkpoints.len();
                break (byte, true);
            }
            if lines == MAX_EDITED_LINES {
                break (byte, false);
            }
            if lines > 0 && lines % CHECKPOINT_LINES == 0 {
                checkpoints.push(session.checkpoint(byte));
            }
            let line = Cow::from(text.line(index));
            if !session.line(&line, byte, &mut spans) {
                break (byte, false);
            }
            byte += line.len();
            index += 1;
            lines += 1;
        };

        // Colours after the edit move with their text.
        let after = if converged { end } else { end.max(new_end) }.wrapping_add_signed(-delta);
        let first = self.spans.partition_point(|span| span.range.start < begin);
        let last = self.spans.partition_point(|span| span.range.start < after);
        let mut moved = self.spans.split_off(last);
        for span in &mut moved {
            span.range.start = span.range.start.wrapping_add_signed(delta);
            span.range.end = span.range.end.wrapping_add_signed(delta);
        }
        self.spans.truncate(first);
        self.spans.append(&mut spans);
        self.spans.append(&mut moved);

        let mut kept = if converged {
            self.checkpoints.split_off(next)
        } else {
            Vec::new()
        };
        for checkpoint in &mut kept {
            checkpoint.byte = checkpoint.byte.wrapping_add_signed(delta);
        }
        self.checkpoints.truncate(valid);
        self.checkpoints.append(&mut checkpoints);
        self.checkpoints.append(&mut kept);
        (begin..end, converged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grammar_name(language: &str) -> Option<String> {
        grammar(&format!("block.{language}"), "").map(|grammar| grammar.syntax().name.clone())
    }

    #[test]
    fn each_pack_resolves_its_links() {
        for pack in PACKS {
            assert!(pack.load().find_unlinked_contexts().is_empty(), "{pack:?}");
        }
        let packs = load_packs();
        assert_eq!(find(&packs, "block.rust", "").unwrap().0, Pack::Syntect);
        assert_eq!(find(&packs, "block.toml", "").unwrap().0, Pack::Bat);
    }

    #[test]
    fn code_block_languages_resolve_through_names_and_aliases() {
        for (language, name) in [
            ("rust", "Rust"),
            ("rs", "Rust"),
            ("python", "Python"),
            ("javascript", "JavaScript"),
            ("jsx", "JavaScript (Babel)"),
            ("TS", "TypeScript"),
            ("mts", "TypeScript"),
            ("cts", "TypeScript"),
            ("typescript", "TypeScript"),
            ("TSX", "TypeScriptReact"),
            ("TypeScriptReact", "TypeScriptReact"),
            ("bash", "Bourne Again Shell (bash)"),
            ("shell", "Bourne Again Shell (bash)"),
            ("json", "JSON"),
            ("jsonc", "JSON"),
            ("toml", "TOML"),
            ("yaml", "YAML"),
            ("c", "C"),
            ("cpp", "C++"),
            ("c++", "C++"),
            ("cs", "C#"),
            ("c#", "C#"),
            ("csharp", "C#"),
            ("sql", "SQL"),
            ("html", "HTML"),
            ("css", "CSS"),
            ("sass", "Sass"),
            ("fish", "Fish"),
            ("ps1", "PowerShell"),
            ("powershell", "PowerShell"),
            ("pwsh", "PowerShell"),
            ("go", "Go"),
            ("golang", "Go"),
            ("java", "Java"),
            ("lua", "Lua"),
            ("ruby", "Ruby"),
            ("docker", "Dockerfile"),
            ("objc", "Objective-C"),
            ("batch", "Batch File"),
            ("xaml", "XML"),
        ] {
            assert_eq!(grammar_name(language).as_deref(), Some(name), "{language}");
        }
        // Plain text colors nothing, so no grammar is kept for it.
        assert!(grammar_name("txt").is_none());
        assert!(grammar_name("mden-unknown").is_none());
        let source = "interface User { id: number } // note";
        let kinds: Vec<_> = analyse("ts", source)
            .into_iter()
            .map(|span| (&source[span.range], span.kind))
            .collect();
        for expected in [("interface", 4), ("User", 5), ("//", 1)] {
            assert!(kinds.contains(&expected), "{expected:?} in {kinds:?}");
        }
    }

    fn entry(grammar: &Arc<Grammar>, used: Instant) -> Entry {
        Entry {
            pack: Pack::Syntect,
            grammar: grammar.clone(),
            used,
        }
    }

    #[test]
    fn idle_grammars_are_released_one_by_one() {
        let start = Instant::now();
        let search = Arc::new(SyntaxSet::new());
        let packs: Packs = [search.clone(), Arc::new(SyntaxSet::new())];
        let own = |index| {
            Arc::new(Grammar {
                set: Arc::new(SyntaxSet::new()),
                index,
            })
        };
        let (first, second) = (own(0), own(1));
        let mut cache = Cache {
            packs: Some((packs, start + Duration::from_secs(8))),
            grammars: vec![
                entry(&first, start),
                entry(&second, start + Duration::from_secs(8)),
            ],
        };
        drop((first, second));
        let (released, next) = expire(&mut cache, start + IDLE_RELEASE);
        assert_eq!(
            (released.grammars.len(), released.packs.is_some()),
            (1, false)
        );
        assert_eq!(cache.grammars[0].grammar.index, 1);
        assert_eq!(next, Some(Duration::from_secs(8)));
        // A grammar an analysis still holds stays, however long unused; the idle
        // search packs go.
        let held = cache.grammars[0].grammar.clone();
        let late = start + IDLE_RELEASE + Duration::from_secs(8);
        let (released, _) = expire(&mut cache, late);
        assert_eq!(
            (released.grammars.len(), released.packs.is_some()),
            (0, true)
        );
        drop(held);
        let (released, next) = expire(&mut cache, late);
        assert_eq!(released.grammars.len(), 1);
        assert_eq!(next, None);

        // A released grammar that compiled in a search pack takes the packs along.
        let shared = Arc::new(Grammar {
            set: search.clone(),
            index: 0,
        });
        let mut cache = Cache {
            packs: Some(([search, Arc::new(SyntaxSet::new())], late)),
            grammars: vec![entry(&shared, start)],
        };
        drop(shared);
        let (released, next) = expire(&mut cache, late);
        assert_eq!(
            (released.grammars.len(), released.packs.is_some()),
            (1, true)
        );
        assert_eq!(next, None);
    }
}
