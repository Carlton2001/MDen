//! Bounded syntax analysis, performed in the background, never during render.
use std::{
    ops::Range,
    sync::Arc,
};
use syntect::{
    easy::HighlightLines,
    highlighting::{Color, StyleModifier, Theme, ThemeItem},
    parsing::{SyntaxDefinition, SyntaxReference, SyntaxSet},
};

pub(super) const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 16 * 1024;
const MAX_SPANS: usize = 1_000_000;
/// PowerShell compiled by Oxyde’s scripts/syntax-dump
/// so that no YAML parser ships; two-face leaves it out with the Rust regex backend.
const EXTRA_SYNTAXES: &[u8] = include_bytes!("../../../../assets/syntaxes/extra-syntaxes.packdump");
/// Name, BLAKE3 of the source grammar and its compiled definition.
type ExtraSyntaxes = Vec<(String, String, SyntaxDefinition)>;
/// Suffixes and Markdown fence names read with another grammar. bat's TypeScript
/// compiles to about 70 MiB of automata with the Rust regex backend; JavaScript
/// covers its comments, strings, numbers and shared keywords.
const ALIASES: &[(&str, &str)] = &[
    ("xaml", "xml"),
    ("csproj", "xml"),
    ("vcxproj", "xml"),
    ("ts", "js"),
    ("mts", "js"),
    ("cts", "js"),
    ("tsx", "js"),
    ("jsx", "js"),
    ("typescript", "js"),
    ("typescriptreact", "js"),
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
/// Never chosen, even through a first line or a fence name.
const EXCLUDED: &[&str] = &["TypeScript", "TypeScriptReact"];
fn canonical(language: &str) -> String {
    let key = language.trim_start_matches('.').to_ascii_lowercase();
    ALIASES
        .iter()
        .find(|(from, _)| *from == key)
        .map_or(key, |(_, to)| to.to_string())
}

fn extra() -> SyntaxSet {
    let mut builder = SyntaxSet::new().into_builder();
    if let Ok(definitions) = syntect::dumps::from_reader::<ExtraSyntaxes, _>(EXTRA_SYNTAXES) {
        for (_, _, syntax) in definitions {
            builder.add(syntax);
        }
    }
    builder.build()
}

// A linked set owns its lazily compiled regexes. Isolate each language so
// activity in one grammar cannot keep another grammar alive.
struct Grammar {
    set: SyntaxSet,
    index: usize,
}

impl Grammar {
    fn load(key: &str) -> Option<Self> {
        let loaders: [fn() -> SyntaxSet; 3] = if BAT_FIRST.contains(&key) {
            [
                two_face::syntax::extra_newlines,
                SyntaxSet::load_defaults_newlines,
                extra,
            ]
        } else if key == "ps1" {
            [
                extra,
                SyntaxSet::load_defaults_newlines,
                two_face::syntax::extra_newlines,
            ]
        } else {
            [
                SyntaxSet::load_defaults_newlines,
                extra,
                two_face::syntax::extra_newlines,
            ]
        };
        for load in loaders {
            let set = load();
            if let Some(syntax) = set.find_syntax_by_token(key)
                && !EXCLUDED.contains(&syntax.name.as_str())
            {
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

fn grammar(language: &str) -> Option<Arc<Grammar>> {
    Grammar::load(&canonical(language)).map(Arc::new)
}

#[derive(Clone)]
pub(crate) struct Span {
    pub(super) range: Range<usize>,
    pub(super) kind: u8,
}

pub(super) fn analyse(language: &str, text: &str) -> Vec<Span> {
    if text.len() > MAX_BYTES {
        return Vec::new();
    }
    let Some(grammar) = grammar(language) else {
        return Vec::new();
    };
    // RGB values encode categories only; render resolves the current MDen
    // theme on every frame, so switching themes never requires another parse.
    let mut theme = Theme::default();
    for (scope, kind) in [
        ("comment", 1),
        ("string", 2),
        ("constant", 3),
        ("keyword, storage", 4),
        ("entity.name, support", 5),
        ("variable", 7),
        ("invalid", 6),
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
    let mut highlighter = HighlightLines::new(grammar.syntax(), &theme);

    let mut spans = Vec::new();
    let mut offset = 0;
    for line in syntect::util::LinesWithEndings::from(text) {
        // Stop at a whole logical line: a partial parse cannot preserve context.
        if line.len() > MAX_LINE_BYTES {
            break;
        }
        let Ok(parts) = highlighter.highlight_line(line, &grammar.set) else {
            break;
        };
        for (style, part) in parts {
            let end = offset + part.len();
            if style.foreground.g == 0
                && style.foreground.b == 0
                && (1..=7).contains(&style.foreground.r)
            {
                if spans.len() == MAX_SPANS {
                    return spans;
                }

                spans.push(Span {
                    range: offset..end,
                    kind: style.foreground.r,
                });
            }
            offset = end;
        }
    }
    spans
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
        for language in [
            "TS",
            "mts",
            "cts",
            "typescript",
            "TSX",
            "JSX",
            "TypeScriptReact",
        ] {
            assert_eq!(canonical(language), "js");
        }
        assert_eq!(grammar("ts").unwrap().syntax().name, "JavaScript");
        assert_eq!(grammar("powershell").unwrap().syntax().name, "PowerShell");
        assert!(grammar("mden-unknown").is_none());
    }
}
