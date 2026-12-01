use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

use gpui::{HighlightStyle, rgb};
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

use crate::theme::Palette;

const CAPTURES: &[&str] = &[
    "comment", "constant", "function", "keyword", "number", "operator", "string", "type",
];

type Tokens = Vec<(Range<usize>, usize)>;

struct HighlightedCode {
    source: String,
    tokens: Tokens,
}

#[derive(Default)]
pub(crate) struct Syntax {
    configurations: RefCell<HashMap<&'static str, Option<HighlightConfiguration>>>,
    cache: RefCell<HashMap<(&'static str, u64), HighlightedCode>>,
}

impl Syntax {
    pub fn highlight(
        &self,
        language: Option<&str>,
        source: &str,
        theme: Palette,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let Some(language) = language.and_then(canonical) else {
            return Vec::new();
        };
        if source.len() > 32_768 {
            return Vec::new();
        }
        let mut hash = DefaultHasher::new();
        source.hash(&mut hash);
        let key = (language, hash.finish());
        let mut cache = self.cache.borrow_mut();
        if let Some(code) = cache.get(&key)
            && code.source == source
        {
            return styles(&code.tokens, theme);
        }
        let mut configurations = self.configurations.borrow_mut();
        let Some(config) = configurations
            .entry(language)
            .or_insert_with(|| configuration(language))
            .as_ref()
        else {
            return Vec::new();
        };
        let mut highlighter = Highlighter::new();
        let Ok(events) = highlighter.highlight(config, source.as_bytes(), None, |_| None) else {
            return Vec::new();
        };
        let mut tokens = Vec::new();
        let mut active = Vec::new();
        for event in events {
            match event {
                Ok(HighlightEvent::HighlightStart(highlight)) => active.push(highlight.0),
                Ok(HighlightEvent::HighlightEnd) => {
                    active.pop();
                }
                Ok(HighlightEvent::Source { start, end }) if start < end => {
                    if let Some(&highlight) = active.last()
                        && source.is_char_boundary(start)
                        && source.is_char_boundary(end)
                    {
                        tokens.push((start..end, highlight));
                    }
                }
                _ => {}
            }
        }
        let result = styles(&tokens, theme);
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(
            key,
            HighlightedCode {
                source: source.to_owned(),
                tokens,
            },
        );
        result
    }
}

fn styles(tokens: &Tokens, theme: Palette) -> Vec<(Range<usize>, HighlightStyle)> {
    tokens
        .iter()
        .map(|(range, token)| {
            let color = match CAPTURES.get(*token).copied() {
                Some("comment") => theme.comment,
                Some("constant" | "number") => theme.number,
                Some("function" | "type") => theme.function,
                Some("keyword" | "operator") => theme.keyword,
                Some("string") => theme.string,
                _ => theme.foreground,
            };
            (
                range.clone(),
                HighlightStyle {
                    color: Some(rgb(color).into()),
                    ..Default::default()
                },
            )
        })
        .collect()
}

fn canonical(language: &str) -> Option<&'static str> {
    Some(match language.to_ascii_lowercase().as_str() {
        "rust" | "rs" => "rust",
        "python" | "py" => "python",
        "javascript" | "js" | "jsx" => "javascript",
        "typescript" | "ts" => "typescript",
        "tsx" => "tsx",
        "bash" | "sh" | "shell" => "bash",
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "c" => "c",
        "cpp" | "c++" | "cxx" => "cpp",
        "sql" | "sqlite" | "sqlite3" => "sql",
        "html" => "html",
        "css" => "css",
        _ => return None,
    })
}

fn configuration(name: &'static str) -> Option<HighlightConfiguration> {
    let queries;
    let (language, highlights) = match name {
        "rust" => (
            tree_sitter_rust::LANGUAGE,
            tree_sitter_rust::HIGHLIGHTS_QUERY,
        ),
        "python" => (
            tree_sitter_python::LANGUAGE,
            tree_sitter_python::HIGHLIGHTS_QUERY,
        ),
        "javascript" => (
            tree_sitter_javascript::LANGUAGE,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ),
        "typescript" | "tsx" => {
            let language = if name == "tsx" {
                tree_sitter_typescript::LANGUAGE_TSX
            } else {
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT
            };
            queries = format!(
                "{}\n{}",
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_typescript::HIGHLIGHTS_QUERY
            );
            (language, queries.as_str())
        }
        "bash" => (
            tree_sitter_bash::LANGUAGE,
            tree_sitter_bash::HIGHLIGHT_QUERY,
        ),
        "json" => (
            tree_sitter_json::LANGUAGE,
            tree_sitter_json::HIGHLIGHTS_QUERY,
        ),
        "toml" => (
            tree_sitter_toml_ng::LANGUAGE,
            tree_sitter_toml_ng::HIGHLIGHTS_QUERY,
        ),
        "yaml" => (
            tree_sitter_yaml::LANGUAGE,
            tree_sitter_yaml::HIGHLIGHTS_QUERY,
        ),
        "c" => (tree_sitter_c::LANGUAGE, tree_sitter_c::HIGHLIGHT_QUERY),
        "cpp" => {
            queries = format!(
                "{}\n{}",
                tree_sitter_c::HIGHLIGHT_QUERY,
                tree_sitter_cpp::HIGHLIGHT_QUERY
            );
            (tree_sitter_cpp::LANGUAGE, queries.as_str())
        }
        "sql" => (
            tree_sitter_sqlite3::LANGUAGE,
            tree_sitter_sqlite3::HIGHLIGHTS_QUERY,
        ),
        "html" => (
            tree_sitter_html::LANGUAGE,
            tree_sitter_html::HIGHLIGHTS_QUERY,
        ),
        "css" => (tree_sitter_css::LANGUAGE, tree_sitter_css::HIGHLIGHTS_QUERY),
        _ => return None,
    };
    let mut configuration =
        HighlightConfiguration::new(language.into(), name, highlights, "", "").ok()?;
    configuration.configure(CAPTURES);
    Some(configuration)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_supported_grammars_compile_their_queries() {
        for name in [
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
        ] {
            assert!(configuration(name).is_some(), "invalid queries for {name}");
        }
    }

    #[test]
    fn sql_highlights_an_ordinary_select() -> Result<(), toml::de::Error> {
        let source = "SELECT id FROM notes WHERE title = 'test';";
        let theme = crate::Themes::load()?.dark;
        let spans = Syntax::default().highlight(Some("sql"), source, theme);
        assert!(
            spans
                .iter()
                .any(|(range, _)| &source[range.clone()] == "SELECT")
        );
        assert!(
            spans
                .iter()
                .any(|(range, _)| &source[range.clone()] == "'test'")
        );
        Ok(())
    }
}
