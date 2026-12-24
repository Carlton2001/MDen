use std::ops::Range;

use regex::{Regex, RegexBuilder};

use crate::LineEnding;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SearchQuery {
    pub pattern: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub is_regex: bool,
}

/// A compiled query, which finds matches in a source text and expands replacements.
#[derive(Clone, Debug)]
pub struct Search {
    regex: Regex,
    is_regex: bool,
}

impl SearchQuery {
    /// The regular expression matching exactly `text`.
    pub fn escape(text: &str) -> String {
        regex::escape(text)
    }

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
        // Each end of a match needs a boundary only when it is a word character. The regular
        // expression tests them, to try its other alternatives when one ends inside a word.
        let pattern = if self.whole_word {
            format!(r"(?:\b|\b{{start-half}})(?:{pattern})(?:\b|\b{{end-half}})")
        } else {
            pattern
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .crlf(true)
            .build()?;
        Ok(Some(Search {
            regex,
            is_regex: self.is_regex,
        }))
    }
}

impl Search {
    /// The non-empty matches in `text`, in order and without overlap.
    pub fn find_all(&self, text: &str) -> Vec<Range<usize>> {
        self.regex
            .find_iter(text)
            .map(|found| found.range())
            .filter(|range| !range.is_empty())
            .collect()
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
    /// the last, and its new text. Only the replacements take `line_ending`; the text between
    /// them keeps its own. Returns `None` without a match.
    pub fn replace_all(
        &self,
        text: &str,
        replacement: &str,
        line_ending: LineEnding,
    ) -> Option<(Range<usize>, String)> {
        let matches = self.find_all(text);
        let span = matches.first()?.start..matches.last()?.end;
        let mut replaced = String::with_capacity(span.len());
        let mut copied = span.start;
        for range in matches {
            replaced.push_str(&text[copied..range.start]);
            let replacement = self.replacement(text, range.clone(), replacement);
            replaced.push_str(&line_ending.normalize(&replacement));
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
        let invalid = SearchQuery {
            pattern: "[".into(),
            is_regex: true,
            ..SearchQuery::default()
        };
        assert!(invalid.compile().is_err());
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
        // An alternative that ends inside a word leaves room for the next one.
        let regex = |pattern| {
            search(pattern, |query| {
                query.whole_word = true;
                query.is_regex = true;
            })
        };
        assert_eq!(found("foobar foo", &regex("foo|foobar")), ["foobar", "foo"]);
        assert_eq!(found("a-x -x-y", &regex("-x|z")), ["-x", "-x"]);
        assert_eq!(regex("(f)oo").replacement("foo", 0..3, "$1"), "f");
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
            digits.replace_all(text, "$2$1", LineEnding::Lf),
            Some((0..8, "1a 2b 3c".to_owned()))
        );
        assert_eq!(
            search("z", |_| {}).replace_all(text, "y", LineEnding::Lf),
            None
        );
    }

    #[test]
    fn replace_all_keeps_the_line_endings_between_the_matches() {
        assert_eq!(
            search("a", |_| {}).replace_all("a\r\nb\na\r\nc\r\na", "z\n", LineEnding::CrLf),
            Some((0..12, "z\r\n\r\nb\nz\r\n\r\nc\r\nz\r\n".to_owned()))
        );
    }
}
