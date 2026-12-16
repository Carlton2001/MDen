//! Syntect analyses the Markdown source and each embedded language separately.
//! The document AST maps fenced tokens back to source offsets, even in nested lists.
mod engine;

use crate::theme::Palette;
use engine::Span;
use gpui::{HighlightStyle, TextRun, rgb};
use mden_core::{BlockId, Document, DocumentAst, SpannedEvent};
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

/// Source ranges of inline and display formulas, in order.
fn formulas(ast: &DocumentAst) -> Vec<Range<usize>> {
    ast.blocks
        .iter()
        .flat_map(|block| &block.events)
        .filter(|span| matches!(span.event, Event::InlineMath(_) | Event::DisplayMath(_)))
        .map(|span| span.byte_range.clone())
        .collect()
}

/// The parts of `spans` outside the sorted, disjoint `ranges`.
fn outside(spans: Vec<Span>, ranges: &[Range<usize>]) -> Vec<Span> {
    let mut parts = Vec::with_capacity(spans.len());
    for span in spans {
        let mut start = span.range.start;
        let first = ranges.partition_point(|range| range.end <= start);
        for range in ranges[first..]
            .iter()
            .take_while(|range| range.start < span.range.end)
        {
            if start < range.start {
                parts.push(Span {
                    range: start..range.start,
                    kind: span.kind,
                });
            }
            start = start.max(range.end);
        }
        if start < span.range.end {
            parts.push(Span {
                range: start..span.range.end,
                kind: span.kind,
            });
        }
    }
    parts
}

#[derive(Default)]
pub(crate) struct Syntax {
    source: Vec<Span>,
    markdown: Option<Tokens>,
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
        3 | 9 => theme.number,
        4 | 10 => theme.keyword,
        5 => theme.function,
        6 => theme.danger,
        7 | 8 => theme.accent,
        _ => theme.foreground,
    }
}

pub(crate) struct Analysis {
    /// Whether the source colours are refreshed, which only the source views display.
    source: bool,
    markdown: Option<String>,
    jobs: Vec<Job>,
}

pub(crate) struct Highlights {
    source: bool,
    markdown: Option<Tokens>,
    blocks: Vec<(CodeId, Tokens)>,
}

impl Analysis {
    pub fn is_empty(&self) -> bool {
        self.markdown.is_none() && self.jobs.is_empty()
    }

    pub fn analyse(self) -> Highlights {
        let markdown = self.markdown.map(|content| Tokens {
            start: 0,
            spans: engine::analyse("md", &content),
            content,
            fresh: true,
        });
        Highlights {
            source: self.source,
            markdown,
            blocks: self.jobs.into_iter().map(Job::analyse).collect(),
        }
    }
}

struct Job {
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
    /// Prepares the analysis of the code blocks and, with `source`, of the whole Markdown source.
    /// The Reader only shows code blocks: the source analysis waits for a source view.
    pub fn prepare(&mut self, document: &Document, source: bool) -> Analysis {
        let ast = document.ast();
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
        if !source {
            return Analysis {
                source,
                markdown: None,
                jobs,
            };
        }
        let markdown = (document.rope().len_bytes() <= engine::MAX_BYTES)
            .then(|| document.rope().to_string())
            .filter(|text| {
                !text.is_empty()
                    && !syntect::util::LinesWithEndings::from(text)
                        .any(|line| line.len() > engine::MAX_LINE_BYTES)
            });
        self.source.clear();
        if let (Some(previous), Some(text)) = (&self.markdown, &markdown) {
            self.source = previous.shifted(text);
        } else {
            // Provide immediate colours on open and cover documents beyond syntect's limits.
            self.fallback(ast);
        }
        self.project(ast);
        Analysis {
            source,
            markdown,
            jobs,
        }
    }

    fn fallback(&mut self, ast: &DocumentAst) {
        for block in &ast.blocks {
            let mut style = Vec::new();
            for span in &block.events {
                let range = span.byte_range.clone();
                let kind = match &span.event {
                    Event::Start(tag) => {
                        let parent = style.last().copied().unwrap_or(0);
                        let (kind, delimiter) = match tag {
                            Tag::Link { .. } | Tag::Image { .. } => (4, 0),
                            Tag::Heading { .. } => (8, 0),
                            Tag::Strong => (9, 2),
                            Tag::Emphasis => (10, 1),
                            Tag::Strikethrough => (parent, 2),
                            _ => (parent, 0),
                        };
                        if delimiter > 0 && range.len() >= 2 * delimiter {
                            self.source.push(Span {
                                range: range.start..range.start + delimiter,
                                kind: 1,
                            });
                            self.source.push(Span {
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
                    self.source.push(Span { range, kind });
                }
            }
        }
        self.source.sort_by_key(|s| s.range.start);
    }

    pub fn finish(&mut self, ast: &DocumentAst, results: Highlights) {
        self.blocks.extend(results.blocks);
        if !results.source {
            return;
        }
        self.markdown = results.markdown;
        self.source.clear();
        if let Some(markdown) = &self.markdown {
            self.source.clone_from(&markdown.spans);
        } else {
            self.fallback(ast);
        }
        self.project(ast);
    }

    fn project(&mut self, ast: &DocumentAst) {
        // Embedded languages own their content, including fences nested in lists and quotes.
        let mut content = fences(ast)
            .flat_map(|(_, events)| events)
            .filter(|span| matches!(span.event, Event::Text(_)))
            .map(|span| &span.byte_range)
            .peekable();
        self.source.retain(|span| {
            while content
                .next_if(|range| range.end <= span.range.start)
                .is_some()
            {}
            content
                .peek()
                .is_none_or(|range| range.start >= span.range.end)
        });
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
        let formulas = formulas(ast);
        if !formulas.is_empty() {
            // Formulas own their content: Markdown marks such as `_` do not apply inside them.
            let spans = std::mem::take(&mut self.source);
            self.source = outside(spans, &formulas);
            self.source
                .extend(formulas.into_iter().map(|range| Span { range, kind: 3 }));
            self.source.sort_by_key(|s| s.range.start);
        } else if !self.blocks.is_empty() {
            self.source.sort_by_key(|s| s.range.start);
        }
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

    /// Query successive source bytes without shaping tiny glyphs or scanning earlier spans.
    pub fn minimap_colors(
        &self,
        offset: usize,
        base: u32,
        theme: Palette,
    ) -> impl FnMut(usize) -> u32 + '_ {
        let mut index = self.source.partition_point(|span| span.range.end <= offset);
        move |byte| {
            while let Some(span) = self.source.get(index) {
                if byte < span.range.start {
                    break;
                }
                if byte < span.range.end {
                    return color(span.kind, theme);
                }
                index += 1;
            }
            base
        }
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
    fn code_blocks_are_analysed_without_the_source() {
        let doc = mden_core::Document::new("# Titre\n\n```rust\nfn run() {}\n```", None);
        let mut syntax = Syntax::default();
        let analysis = syntax.prepare(&doc, false);
        assert!(analysis.markdown.is_none());
        assert_eq!(analysis.jobs.len(), 1);
        syntax.finish(doc.ast(), analysis.analyse());
        assert!(syntax.markdown.is_none() && syntax.source.is_empty());
        assert_eq!(syntax.blocks.len(), 1);

        let analysis = syntax.prepare(&doc, true);
        assert!(analysis.markdown.is_some());
        syntax.finish(doc.ast(), analysis.analyse());
        assert!(syntax.markdown.is_some() && !syntax.source.is_empty());
    }
    #[test]
    fn markdown_and_minimap_share_syntect_colors() {
        let text = "# Titre\n\n- Été **fort** et *italique* [lien](url) `code` <br>\n\n```rust\nfn run() {}\n```";
        let doc = mden_core::Document::new(text, None);
        let mut syntax = Syntax::default();
        let jobs = syntax.prepare(&doc, true);
        syntax.finish(doc.ast(), jobs.analyse());
        let themes = crate::Themes::load().unwrap();
        for theme in [themes.dark, themes.light] {
            let mut paint = syntax.minimap_colors(0, theme.foreground, theme);
            for (word, expected) in [
                ("#", theme.accent),
                ("Titre", theme.accent),
                ("-", theme.accent),
                ("Été", theme.foreground),
                ("**", theme.comment),
                ("fort", theme.number),
                ("italique", theme.keyword),
                ("lien", theme.keyword),
                ("url", theme.keyword),
                ("`code", theme.string),
                ("br>", theme.keyword),
                ("fn", theme.keyword),
            ] {
                let offset = text.find(word).unwrap();
                assert_eq!(paint(offset), expected, "{word}");
                let base = TextRun {
                    len: word.len(),
                    font: gpui::font(crate::theme::MONOSPACE),
                    color: rgb(theme.foreground).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let runs = syntax.runs(offset, word, base, theme);
                assert_eq!(runs[0].color, gpui::Hsla::from(rgb(expected)), "{word}");
            }
        }
    }

    #[test]
    fn markdown_keeps_unedited_colors_until_reanalysis() {
        let mut doc = Document::new("été [lien](url)", None);
        let mut syntax = Syntax::default();
        let initial = syntax.prepare(&doc, true);
        syntax.finish(doc.ast(), initial.analyse());
        doc.apply_edit(0..0, "新 ").unwrap();
        let pending = syntax.prepare(&doc, true);
        let theme = crate::Themes::load().unwrap().dark;
        let url = "新 été [lien](".len();
        assert_eq!(
            syntax.minimap_colors(url, theme.foreground, theme)(url),
            theme.keyword
        );
        syntax.finish(doc.ast(), pending.analyse());
        assert_eq!(
            syntax.minimap_colors(url, theme.foreground, theme)(url),
            theme.keyword
        );
    }

    #[test]
    fn formulas_are_coloured_as_a_whole() {
        let text = "*Aire* $a_1 * b_2$ et\n\n$$x_{i}$$\n";
        let doc = Document::new(text, None);
        let mut syntax = Syntax::default();
        let jobs = syntax.prepare(&doc, true);
        syntax.finish(doc.ast(), jobs.analyse());
        let spans: Vec<_> = syntax
            .source
            .iter()
            .map(|span| (&text[span.range.clone()], span.kind))
            .collect();
        assert!(spans.contains(&("$a_1 * b_2$", 3)), "{spans:?}");
        assert!(spans.contains(&("$$x_{i}$$", 3)), "{spans:?}");
        assert!(spans.contains(&("Aire", 10)), "{spans:?}");
        assert!(syntax.source.is_sorted_by_key(|span| span.range.start));
        let formula = text.find('$').unwrap()..text.find(" et").unwrap();
        assert!(syntax.source.iter().all(|span| span.kind == 3
            || span.range.end <= formula.start
            || span.range.start >= formula.end));
    }

    #[test]
    fn long_lines_fall_back_to_the_document_parser() {
        let text = format!("**fort**\n\n{}", "x".repeat(engine::MAX_LINE_BYTES + 1));
        let doc = Document::new(&text, None);
        let mut syntax = Syntax::default();
        assert!(syntax.prepare(&doc, true).is_empty());
        assert!(
            syntax
                .source
                .iter()
                .any(|span| span.kind == 9 && &text[span.range.clone()] == "fort")
        );
    }

    #[test]
    fn nested_fences_keep_independent_tokens() {
        let text = "> [!TIP]\n> ```sql\n> SELECT 1;\n> ```\n>\n> ```rust\n> fn run() {}\n> ```";
        let doc = mden_core::Document::new(text, None);
        let mut syntax = Syntax::default();
        let jobs = syntax.prepare(&doc, true);
        assert_eq!(jobs.jobs.len(), 2);
        syntax.finish(doc.ast(), jobs.analyse());
        for word in ["SELECT", "fn"] {
            assert!(
                syntax
                    .source
                    .iter()
                    .any(|span| &text[span.range.clone()] == word)
            );
        }
        assert_eq!(syntax.blocks.len(), 2);
        assert!(syntax.prepare(&doc, true).jobs.is_empty());
    }

    #[test]
    fn source_and_reader_share_tokens_after_unicode_edits() {
        let text = "Résumé **fort** et *italique* [ici](url) `valeur`\r\n\r\n  ```sql extra\r\n  SELECT 'é';\r\n  ```\r\n";
        let mut doc = mden_core::Document::new(text, None);
        let mut syntax = Syntax::default();
        let jobs = syntax.prepare(&doc, true);
        assert_eq!(jobs.jobs.len(), 1);
        syntax.finish(doc.ast(), jobs.analyse());
        for (word, kind) in [("fort", 9), ("italique", 10), ("ici", 4), ("valeur", 2)] {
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
        assert!(syntax.prepare(&doc, true).jobs.is_empty());
        let edited = doc.rope().to_string();
        assert!(
            syntax
                .source
                .iter()
                .any(|t| &edited[t.range.clone()] == "SELECT")
        );
        let end = edited.find("'é';").unwrap() + "'é';".len();
        doc.apply_edit(end..end, " 1").unwrap();
        let jobs = syntax.prepare(&doc, true);
        assert_eq!(jobs.jobs.len(), 1);
        let edited = doc.rope().to_string();
        let shown = |syntax: &Syntax, word: &str| {
            syntax
                .source
                .iter()
                .any(|t| edited.get(t.range.clone()) == Some(word))
        };
        assert!(shown(&syntax, "SELECT") && shown(&syntax, "é"));
        syntax.finish(doc.ast(), jobs.analyse());
        assert!(shown(&syntax, "SELECT") && shown(&syntax, "1"));
    }
}
