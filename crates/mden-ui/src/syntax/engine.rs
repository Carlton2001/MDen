//! Bounded syntax analysis. Whole texts are analysed in the background; an edit of the Markdown
//! source colours a bounded number of lines again during render.
use ropey::Rope;
use std::{
    borrow::Cow,
    ops::Range,
    sync::{Arc, LazyLock, Mutex, PoisonError},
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
/// Lines between two saved states of the Markdown analysis.
const CHECKPOINT_LINES: usize = 32;
/// Lines that an edit colours again at most, about 2 ms, before a full analysis takes over.
const MAX_EDITED_LINES: usize = 160;
/// Suffixes and Markdown fence names read with another grammar.
const ALIASES: &[(&str, &str)] = &[
    ("xaml", "xml"),
    ("csproj", "xml"),
    ("vcxproj", "xml"),
    ("jsx", "js"),
    ("javascript", "js"),
    ("powershell", "ps1"),
    ("pwsh", "ps1"),
    ("c++", "cpp"),
    ("c#", "cs"),
    ("shell", "sh"),
    ("rs", "rust"),
];
/// Syntect reads these as Ruby Haml and Bash; bat has their own grammars.
const BAT_FIRST: &[&str] = &["sass", "fish"];
/// Each regex compiles on its first use, up to tens of MiB for a rich grammar.
/// They stay compiled between files, then are freed once unused this long.
const IDLE_RELEASE: Duration = Duration::from_secs(30);

fn canonical(language: &str) -> String {
    let key = language.trim_start_matches('.').to_ascii_lowercase();
    ALIASES
        .iter()
        .find(|(from, _)| *from == key)
        .map_or(key, |(_, to)| to.to_string())
}

// A linked set owns its lazily compiled regexes. Isolate each language so
// activity in one grammar cannot keep another grammar alive.
struct Grammar {
    set: SyntaxSet,
    index: usize,
}

impl Grammar {
    fn load(key: &str) -> Option<Self> {
        let loaders: [fn() -> SyntaxSet; 2] = if BAT_FIRST.contains(&key) {
            [
                two_face::syntax::extra_newlines,
                SyntaxSet::load_defaults_newlines,
            ]
        } else {
            [
                SyntaxSet::load_defaults_newlines,
                two_face::syntax::extra_newlines,
            ]
        };
        for load in loaders {
            let set = load();
            if let Some(syntax) = set.find_syntax_by_token(key) {
                let index = set
                    .syntaxes()
                    .iter()
                    .position(|item| std::ptr::eq(item, syntax))?;
                return Some(Self { set, index });
            }
        }
        None
    }

    fn syntax(&self) -> &SyntaxReference {
        &self.set.syntaxes()[self.index]
    }
}

struct Entry {
    key: String,
    grammar: Option<Arc<Grammar>>,
    used: Instant,
}

const CAPACITY: usize = 2;
static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

fn expire(entries: &mut Vec<Entry>, now: Instant) {
    entries.retain(|entry| now.duration_since(entry.used) < IDLE_RELEASE);
}

fn grammar(language: &str) -> Option<Arc<Grammar>> {
    let key = canonical(language);
    let mut entries = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(index) = entries.iter().position(|entry| entry.key == key) {
        let mut entry = entries.remove(index);
        entry.used = Instant::now();
        let grammar = entry.grammar.clone();
        entries.push(entry);
        return grammar;
    }
    if entries.len() == CAPACITY {
        entries.remove(0);
    }
    let grammar = Grammar::load(&key).map(Arc::new);
    if entries.is_empty()
        && std::thread::Builder::new()
            .name("syntax-release".into())
            .spawn(|| {
                loop {
                    let wait = {
                        let mut entries = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
                        let now = Instant::now();
                        expire(&mut entries, now);
                        let Some(first) = entries.first() else { return };
                        IDLE_RELEASE.saturating_sub(now.duration_since(first.used))
                    };
                    std::thread::sleep(wait);
                }
            })
            .is_err()
    {
        return grammar;
    }
    entries.push(Entry {
        key,
        grammar: grammar.clone(),
        used: Instant::now(),
    });
    grammar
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
    let Some(grammar) = grammar(language) else {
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
        let mut session = Session::start(grammar("md")?);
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
        let Some(grammar) = grammar("md") else {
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

    #[test]
    fn supported_languages_and_lightweight_aliases() {
        for language in [
            "rust",
            "python",
            "javascript",
            "typescript",
            "tsx",
            "bash",
            "json",
            "toml",
            "yaml",
            "c",
            "cpp",
            "sql",
            "html",
            "css",
            "ps1",
            "go",
            "cs",
            "java",
            "lua",
            "ruby",
            "fish",
        ] {
            assert!(grammar(language).is_some(), "{language}");
        }
        assert_eq!(canonical("JSX"), "js");
        for (language, name) in [
            ("TS", "TypeScript"),
            ("mts", "TypeScript"),
            ("cts", "TypeScript"),
            ("typescript", "TypeScript"),
            ("TSX", "TypeScriptReact"),
            ("TypeScriptReact", "TypeScriptReact"),
            ("powershell", "PowerShell"),
            ("pwsh", "PowerShell"),
        ] {
            assert_eq!(grammar(language).unwrap().syntax().name, name, "{language}");
        }
        let source = "interface User { id: number } // note";
        let kinds: Vec<_> = analyse("ts", source)
            .into_iter()
            .map(|span| (&source[span.range], span.kind))
            .collect();
        for expected in [("interface", 4), ("User", 5), ("//", 1)] {
            assert!(kinds.contains(&expected), "{expected:?} in {kinds:?}");
        }
        assert!(grammar("mden-unknown").is_none());
    }

    #[test]
    fn idle_grammars_expire_independently() {
        let start = Instant::now();
        let mut entries = vec![
            Entry {
                key: "js".into(),
                grammar: None,
                used: start,
            },
            Entry {
                key: "rust".into(),
                grammar: None,
                used: start + Duration::from_secs(8),
            },
        ];
        expire(&mut entries, start + IDLE_RELEASE);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].key, "rust");
        expire(&mut entries, start + IDLE_RELEASE + Duration::from_secs(8));
        assert!(entries.is_empty());
    }
}
