use std::ops::Range;

use regex::{Regex, RegexBuilder};

use crate::{BlockId, Document};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SearchQuery {
    pub pattern: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub is_regex: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchMatch {
    pub byte_range: Range<usize>,
    /// Matches in blank lines and reference definitions may have no rendered block.
    pub block_id: Option<BlockId>,
}

/// A compiled query, which finds matches in a source text and expands replacements.
#[derive(Clone, Debug)]
pub struct Search {
    regex: Regex,
    whole_word: bool,
    is_regex: bool,
}

impl SearchQuery {
    /// Compiles the query, or returns `None` for an empty pattern.
    pub fn compile(&self) -> Result<Option<Search>, regex::Error> {
        if self.pattern.is_empty() {
            return Ok(None);
        }
        let pattern = if self.is_regex {
            self.pattern.clone()
        } else {
            regex::escape(&self.pattern)
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .crlf(true)
            .build()?;
        Ok(Some(Search {
            regex,
            whole_word: self.whole_word,
            is_regex: self.is_regex,
        }))
    }

    pub fn find_all(&self, document: &Document) -> Result<Vec<SearchMatch>, regex::Error> {
        let Some(search) = self.compile()? else {
            return Ok(Vec::new());
        };
        let source = document.rope().to_string();
        Ok(search
            .find_all(&source)
            .into_iter()
            .map(|byte_range| SearchMatch {
                block_id: document
                    .ast()
                    .block_at_byte(byte_range.start)
                    .map(|block| block.id),
                byte_range,
            })
            .collect())
    }
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

impl Search {
    /// The non-empty matches in `text`, in order and without overlap.
    pub fn find_all(&self, text: &str) -> Vec<Range<usize>> {
        let mut matches = Vec::new();
        let mut position = 0;
        while position <= text.len() {
            let Some(found) = self.regex.find_at(text, position) else {
                break;
            };
            let range = found.range();
            if range.is_empty() || !self.is_whole_word(text, &range) {
                // Try again one character later, which may find a shorter or later match.
                position =
                    range.start + text[range.start..].chars().next().map_or(1, char::len_utf8);
                continue;
            }
            position = range.end;
            matches.push(range);
        }
        matches
    }

    /// Whether a match starting or ending with a word character stands apart from the words
    /// around it. A match edge that is not a word character needs no boundary.
    fn is_whole_word(&self, text: &str, range: &Range<usize>) -> bool {
        if !self.whole_word {
            return true;
        }
        let found = &text[range.clone()];
        let starts_word = found.chars().next().is_some_and(is_word);
        let ends_word = found.chars().next_back().is_some_and(is_word);
        !(starts_word && text[..range.start].chars().next_back().is_some_and(is_word)
            || ends_word && text[range.end..].chars().next().is_some_and(is_word))
    }

    /// The text replacing the match at `range`. Regular expressions expand `$1`, `${name}` and
    /// `$$`, as well as `\n`, `\t` and `\\`; a literal search inserts the replacement as typed.
    pub fn replacement(&self, text: &str, range: Range<usize>, replacement: &str) -> String {
        if !self.is_regex {
            return replacement.to_owned();
        }
        let template = unescape(replacement);
        let mut expanded = String::new();
        match self
            .regex
            .captures_at(text, range.start)
            .filter(|captures| captures.get(0).is_some_and(|all| all.range() == range))
        {
            Some(captures) => captures.expand(&template, &mut expanded),
            None => expanded.push_str(&template),
        }
        expanded
    }

    /// Replaces every match in `text` as one edit: the range from the first match to the end of
    /// the last, and its new text. Returns `None` without a match.
    pub fn replace_all(&self, text: &str, replacement: &str) -> Option<(Range<usize>, String)> {
        let matches = self.find_all(text);
        let span = matches.first()?.start..matches.last()?.end;
        let mut replaced = String::with_capacity(span.len());
        let mut copied = span.start;
        for range in matches {
            replaced.push_str(&text[copied..range.start]);
            replaced.push_str(&self.replacement(text, range.clone(), replacement));
            copied = range.end;
        }
        Some((span, replaced))
    }
}

/// Turns `\n`, `\t` and `\\` into the characters they name, keeping other escapes as typed.
fn unescape(replacement: &str) -> String {
    let mut unescaped = String::with_capacity(replacement.len());
    let mut characters = replacement.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            unescaped.push(character);
            continue;
        }
        match characters.next() {
            Some('n') => unescaped.push('\n'),
            Some('t') => unescaped.push('\t'),
            Some('\\') => unescaped.push('\\'),
            Some(other) => {
                unescaped.push('\\');
                unescaped.push(other);
            }
            None => unescaped.push('\\'),
        }
    }
    unescaped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(pattern: &str, configure: impl FnOnce(&mut SearchQuery)) -> Search {
        let mut query = SearchQuery {
            pattern: pattern.into(),
            ..SearchQuery::default()
        };
        configure(&mut query);
        query.compile().expect("valid pattern").expect("pattern")
    }

    fn found<'a>(text: &'a str, search: &Search) -> Vec<&'a str> {
        search
            .find_all(text)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }

    #[test]
    fn literal_searches_ignore_case_unless_asked() {
        let text = "Rust, rust and RUST.";
        assert_eq!(found(text, &search("rust", |_| {})).len(), 3);
        assert_eq!(
            found(text, &search("rust", |query| query.case_sensitive = true)),
            ["rust"]
        );
        assert_eq!(found(text, &search("a.d", |_| {})), Vec::<&str>::new());
        assert!(SearchQuery::default().compile().expect("empty").is_none());
    }

    #[test]
    fn whole_words_need_boundaries_only_at_word_edges() {
        let text = "été étés -x a-x été_x x!";
        let whole = |pattern| search(pattern, |query| query.whole_word = true);
        assert_eq!(found(text, &whole("été")), ["été"]);
        // The hyphen needs no boundary before it, unlike the `x` after it.
        assert_eq!(found(text, &whole("-x")), ["-x", "-x"]);
        assert_eq!(found(text, &whole("x!")), ["x!"]);
        // A rejected match leaves room for a later one that overlaps it.
        assert_eq!(found("aab ab", &whole("ab")), ["ab"]);
    }

    #[test]
    fn regular_expressions_match_lines_and_skip_empty_matches() {
        let text = "# One\r\n\r\n# Two\n";
        let headings = search(r"^# (\w+)$", |query| query.is_regex = true);
        assert_eq!(found(text, &headings), ["# One", "# Two"]);
        assert_eq!(
            found("abc", &search("x*", |query| query.is_regex = true)),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn replacements_expand_groups_and_escapes_in_regular_expressions_only() {
        let text = "key: value";
        let regex = search(r"(?<k>\w+): (\w+)", |query| query.is_regex = true);
        let range = regex.find_all(text)[0].clone();
        assert_eq!(
            regex.replacement(text, range.clone(), r"$2\t${k}\n$$1\\"),
            "value\tkey\n$1\\"
        );
        let literal = search("key", |_| {});
        assert_eq!(literal.replacement(text, 0..3, r"$1\n"), r"$1\n");
    }

    #[test]
    fn replace_all_rewrites_the_span_of_the_matches() {
        let text = "a1 b2 c3";
        let digits = search(r"(\w)(\d)", |query| query.is_regex = true);
        assert_eq!(
            digits.replace_all(text, "$2$1"),
            Some((0..8, "1a 2b 3c".to_owned()))
        );
        assert_eq!(search("z", |_| {}).replace_all(text, "y"), None);
    }
}
