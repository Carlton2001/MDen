//! Markdown owns the source offsets. Syntect analyses each embedded language once
//! and both views use the same spans, even for indented fences.
mod engine;

use crate::theme::Palette;
use engine::Span;
use gpui::{HighlightStyle, TextRun, rgb};
use mden_core::{BlockId, DocumentAst, SpannedEvent};
use pulldown_cmark::{CodeBlockKind, Event, Tag};
use std::{collections::HashMap, ops::Range};

// An outer Markdown block can contain several fenced code blocks.
type CodeId = (BlockId, usize);

fn fences(ast: &DocumentAst) -> impl Iterator<Item = (CodeId, &[SpannedEvent])> {
    ast.blocks.iter().flat_map(|block| {
        block
            .events
            .iter()
            .enumerate()
            .filter_map(move |(index, span)| {
                if !matches!(
                    span.event,
                    Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))
                ) {
                    return None;
                }
                let events = &block.events[index..];
                let end = events.iter().position(|event| {
                    matches!(event.event, Event::End(pulldown_cmark::TagEnd::CodeBlock))
                })?;
                Some(((block.id, index), &events[..=end]))
            })
    })
}

#[derive(Default)]
pub(crate) struct Syntax {
    source: Vec<Span>,
    inline: Vec<Span>,
    blocks: HashMap<CodeId, Tokens>,
}

/// Spans of one code block, relative to its text. `fresh` is false while the
/// spans come from a previous version of the block, shifted around the edit.
pub(crate) struct Tokens {
    start: usize,
    content: String,
    spans: Vec<Span>,
    fresh: bool,
}

impl Tokens {
    /// Keeps the spans before and after the changed bytes so that typing in a
    /// block does not flash it uncoloured until the new analysis arrives.
    fn shifted(&self, content: &str) -> Vec<Span> {
        let (old, new) = (self.content.as_bytes(), content.as_bytes());
        let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
        self.spans
            .iter()
            .filter_map(|span| {
                let range = if span.range.end <= prefix {
                    span.range.clone()
                } else if span.range.start >= old_end {
                    span.range.start - old_end + new_end..span.range.end - old_end + new_end
                } else {
                    return None;
                };
                Some(Span {
                    range,
                    kind: span.kind,
                })
            })
            .collect()
    }
}

fn color(kind: u8, theme: Palette) -> u32 {
    match kind {
        1 => theme.comment,
        2 => theme.string,
        3 => theme.number,
        4 => theme.keyword,
        5 => theme.function,
        6 => theme.danger,
        7 | 8 => theme.accent,
        _ => theme.foreground,
    }
}

pub(crate) struct Job {
    id: CodeId,
    start: usize,
    language: String,
    content: String,
}

impl Job {
    pub fn analyse(self) -> (CodeId, Tokens) {
        let spans = engine::analyse(&self.language, &self.content);
        (
            self.id,
            Tokens {
                start: self.start,
                content: self.content,
                spans,
                fresh: true,
            },
        )
    }
}

impl Syntax {
    // The parser preserves block IDs across unrelated edits, including moves
    // caused by inserting text before a fence.
    pub fn prepare(&mut self, ast: &DocumentAst) -> Vec<Job> {
        let mut jobs = Vec::new();
        let mut previous = std::mem::take(&mut self.blocks);
        for (id, events) in fences(ast) {
            if let Some(mut tokens) = previous.remove(&id) {
                tokens.start = events[0].byte_range.start;
                if tokens.fresh {
                    self.blocks.insert(id, tokens);
                } else {
                    previous.insert(id, tokens);
                }
            }
        }
        // Edits inside a block give it a new ID but keep its start.
        let mut stale: HashMap<usize, Tokens> = previous
            .into_values()
            .map(|tokens| (tokens.start, tokens))
            .collect();
        self.inline.clear();
        for (id, events) in fences(ast) {
            if !self.blocks.contains_key(&id)
                && events[0].byte_range.len() <= engine::MAX_BYTES
                && let Some(Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info)))) =
                    events.first().map(|s| &s.event)
                && let Some(language) = info.split_whitespace().next()
            {
                let mut content = String::new();
                for span in events {
                    if let Event::Text(value) = &span.event {
                        content.push_str(value);
                    }
                }
                if let Some(old) = stale.remove(&events[0].byte_range.start) {
                    self.blocks.insert(
                        id,
                        Tokens {
                            start: events[0].byte_range.start,
                            spans: old.shifted(&content),
                            content: content.clone(),
                            fresh: false,
                        },
                    );
                }
                if !content.is_empty() {
                    jobs.push(Job {
                        id,
                        start: events[0].byte_range.start,
                        language: language.to_owned(),
                        content,
                    });
                }
            }
        }
        for block in &ast.blocks {
            let mut style = Vec::new();
            for span in &block.events {
                let range = span.byte_range.clone();
                let kind = match &span.event {
                    Event::Start(tag) => {
                        let parent = style.last().copied().unwrap_or(0);
                        let (kind, delimiter) = match tag {
                            Tag::Link { .. } | Tag::Image { .. } | Tag::Heading { .. } => (8, 0),
                            Tag::Strong => (9, 2),
                            Tag::Emphasis => (10, 1),
                            Tag::Strikethrough => (parent, 2),
                            _ => (parent, 0),
                        };
                        if delimiter > 0 && range.len() >= 2 * delimiter {
                            self.inline.push(Span {
                                range: range.start..range.start + delimiter,
                                kind: 1,
                            });
                            self.inline.push(Span {
                                range: range.end - delimiter..range.end,
                                kind: 1,
                            });
                        }
                        style.push(kind);
                        continue;
                    }
                    Event::End(_) => {
                        style.pop();
                        continue;
                    }
                    Event::Code(_) => 2,
                    Event::Html(_) | Event::InlineHtml(_) => 4,
                    Event::Text(_) => style.last().copied().unwrap_or(0),
                    _ => 0,
                };
                if kind != 0 && !range.is_empty() {
                    self.inline.push(Span { range, kind });
                }
            }
        }
        self.project(ast);
        jobs
    }

    pub fn finish(&mut self, ast: &DocumentAst, results: Vec<(CodeId, Tokens)>) {
        self.blocks.extend(results);
        self.project(ast);
    }

    fn project(&mut self, ast: &DocumentAst) {
        // Keep inline spans when asynchronous code colours arrive.
        self.source.clone_from(&self.inline);
        for (id, events) in fences(ast) {
            let Some(tokens) = self.blocks.get(&id).map(|tokens| &tokens.spans) else {
                continue;
            };
            let mut offset = 0;
            for span in events {
                let Event::Text(value) = &span.event else {
                    continue;
                };
                let local = offset..offset + value.len();
                offset = local.end;
                let source = &span.byte_range;
                let first = tokens.partition_point(|token| token.range.end <= local.start);
                for token in tokens[first..]
                    .iter()
                    .take_while(|token| token.range.start < local.end)
                {
                    let start = source.start + token.range.start.max(local.start) - local.start;
                    let end = (source.start + token.range.end.min(local.end) - local.start)
                        .min(source.end);
                    if start < end {
                        self.source.push(Span {
                            range: start..end,
                            kind: token.kind,
                        });
                    }
                }
            }
        }
        self.source.sort_by_key(|s| s.range.start);
    }

    pub fn highlight(
        &self,
        id: CodeId,
        source: &str,
        theme: Palette,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.blocks
            .get(&id)
            .into_iter()
            .flat_map(|tokens| &tokens.spans)
            .filter_map(|token| {
                let range = token.range.start..token.range.end.min(source.len());
                (range.start < range.end && source.get(range.clone()).is_some()).then(|| {
                    (
                        range,
                        HighlightStyle {
                            color: Some(rgb(color(token.kind, theme)).into()),
                            ..Default::default()
                        },
                    )
                })
            })
            .collect()
    }

    pub fn runs(&self, offset: usize, text: &str, base: TextRun, theme: Palette) -> Vec<TextRun> {
        let mut runs = Vec::new();
        let mut cursor = offset;
        let limit = offset + text.len();
        let first = self.source.partition_point(|span| span.range.end <= offset);
        for span in self.source[first..]
            .iter()
            .take_while(|span| span.range.start < limit)
        {
            let start = cursor.max(span.range.start);
            let end = limit.min(span.range.end);
            if start >= end || text.get(start - offset..end - offset).is_none() {
                continue;
            }
            if start > cursor {
                runs.push(TextRun {
                    len: start - cursor,
                    ..base.clone()
                });
            }
            let mut run = base.clone();
            run.len = end - start;
            run.color = rgb(color(span.kind, theme)).into();
            match span.kind {
                9 => run.font.weight = gpui::FontWeight::BOLD,
                10 => run.font.style = gpui::FontStyle::Italic,
                _ => {}
            }
            runs.push(run);
            cursor = end;
        }
        if cursor < limit || runs.is_empty() {
            runs.push(TextRun {
                len: limit - cursor,
                ..base
            });
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_fences_keep_independent_tokens() {
        let text = "> [!TIP]\n> ```sql\n> SELECT 1;\n> ```\n>\n> ```rust\n> fn run() {}\n> ```";
        let doc = mden_core::Document::new(text, None);
        let mut syntax = Syntax::default();
        let jobs = syntax.prepare(doc.ast());
        assert_eq!(jobs.len(), 2);
        syntax.finish(doc.ast(), jobs.into_iter().map(Job::analyse).collect());
        for word in ["SELECT", "fn"] {
            assert!(
                syntax
                    .source
                    .iter()
                    .any(|span| &text[span.range.clone()] == word)
            );
        }
        assert_eq!(syntax.blocks.len(), 2);
        assert!(syntax.prepare(doc.ast()).is_empty());
    }

    #[test]
    fn source_and_reader_share_tokens_after_unicode_edits() {
        let text = "Résumé **fort** et *italique* [ici](url) `valeur`\r\n\r\n  ```sql extra\r\n  SELECT 'é';\r\n  ```\r\n";
        let mut doc = mden_core::Document::new(text, None);
        let mut syntax = Syntax::default();
        let jobs = syntax.prepare(doc.ast());
        assert_eq!(jobs.len(), 1);
        syntax.finish(doc.ast(), jobs.into_iter().map(Job::analyse).collect());
        for (word, kind) in [("fort", 9), ("italique", 10), ("ici", 8), ("`valeur`", 2)] {
            assert!(
                syntax
                    .source
                    .iter()
                    .any(|t| t.kind == kind && &text[t.range.clone()] == word),
                "{word}"
            );
        }
        let block = &doc.ast().blocks[1];
        let spans = syntax.highlight(
            (block.id, 0),
            "SELECT 'é';",
            crate::Themes::load().unwrap().dark,
        );
        assert!(spans.iter().any(|(r, _)| r == &(0..6)));
        assert!(
            syntax
                .source
                .iter()
                .any(|t| &text[t.range.clone()] == "SELECT")
        );
        doc.apply_edit(0..0, "新 ").unwrap();
        assert!(syntax.prepare(doc.ast()).is_empty());
        let edited = doc.rope().to_string();
        assert!(
            syntax
                .source
                .iter()
                .any(|t| &edited[t.range.clone()] == "SELECT")
        );
        let end = edited.find("'é';").unwrap() + "'é';".len();
        doc.apply_edit(end..end, " 1").unwrap();
        let jobs = syntax.prepare(doc.ast());
        assert_eq!(jobs.len(), 1);
        let edited = doc.rope().to_string();
        let shown = |syntax: &Syntax, word: &str| {
            syntax
                .source
                .iter()
                .any(|t| edited.get(t.range.clone()) == Some(word))
        };
        assert!(shown(&syntax, "SELECT") && shown(&syntax, "é"));
        syntax.finish(doc.ast(), jobs.into_iter().map(Job::analyse).collect());
        assert!(shown(&syntax, "SELECT") && shown(&syntax, "1"));
    }
}
