//! Syntect analyses the Markdown source and each embedded language separately.
//! The document AST maps fenced tokens back to source offsets, even in nested lists.
mod markdown;

use crate::theme::Palette;
use gpui::{HighlightStyle, TextRun, rgb};
use markdown::Markdown;
use mden_core::{BlockId, BlockKind, BlockNode, Document, Events};
use mden_syntax::{Kind, Span};
use pulldown_cmark::{CodeBlockKind, Event, Tag};
use ropey::Rope;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

// An outer Markdown block can contain several fenced code blocks.
type CodeId = (BlockId, usize);

fn fences(blocks: &[BlockNode]) -> impl Iterator<Item = (CodeId, Events<'_>)> {
    blocks
        .iter()
        .filter(|block| {
            matches!(
                block.kind,
                BlockKind::CodeBlock
                    | BlockKind::List
                    | BlockKind::BlockQuote
                    | BlockKind::Callout(_)
                    | BlockKind::Footnote
            )
        })
        .flat_map(|block| {
            block
                .events()
                .iter()
                .enumerate()
                .filter_map(move |(index, span)| {
                    if !matches!(
                        span.event,
                        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))
                    ) {
                        return None;
                    }
                    let events = block.events().slice(index..);
                    let end = events.iter().position(|event| {
                        matches!(event.event, Event::End(pulldown_cmark::TagEnd::CodeBlock))
                    })?;
                    Some(((block.id, index), events.slice(..=end)))
                })
        })
}

/// Source ranges of inline and display formulas, in order.
fn formulas(blocks: &[BlockNode]) -> Vec<Range<usize>> {
    blocks
        .iter()
        .filter(|block| {
            !matches!(
                block.kind,
                BlockKind::CodeBlock
                    | BlockKind::ThematicBreak
                    | BlockKind::PageBreak
                    | BlockKind::HtmlBlock
            )
        })
        .flat_map(|block| block.events())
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

/// Colours from the document parser: they cover documents beyond syntect's limits and show
/// until its analysis arrives.
fn fallback(blocks: &[BlockNode]) -> Vec<Span> {
    let mut spans = Vec::new();
    for block in blocks {
        let mut style = Vec::new();
        for span in block.events() {
            let range = span.byte_range.clone();
            let kind = match span.event {
                Event::Start(tag) => {
                    let parent = style.last().copied().flatten();
                    let (kind, delimiter) = match tag {
                        Tag::Link { .. } | Tag::Image { .. } => (Some(Kind::Keyword), 0),
                        Tag::Heading { .. } => (Some(Kind::Heading), 0),
                        Tag::Strong => (Some(Kind::Bold), 2),
                        Tag::Emphasis => (Some(Kind::Italic), 1),
                        Tag::Strikethrough => (parent, 2),
                        _ => (parent, 0),
                    };
                    if delimiter > 0 && range.len() >= 2 * delimiter {
                        spans.push(Span {
                            range: range.start..range.start + delimiter,
                            kind: Kind::Comment,
                        });
                        spans.push(Span {
                            range: range.end - delimiter..range.end,
                            kind: Kind::Comment,
                        });
                    }
                    style.push(kind);
                    continue;
                }
                Event::End(_) => {
                    style.pop();
                    continue;
                }
                Event::Code(_) => Some(Kind::String),
                Event::Html(_) | Event::InlineHtml(_) => Some(Kind::Keyword),
                Event::Text(_) => style.last().copied().flatten(),
                _ => None,
            };
            if let Some(kind) = kind
                && !range.is_empty()
            {
                spans.push(Span { range, kind });
            }
        }
    }
    spans.sort_by_key(|s| s.range.start);
    spans
}

/// `range` extended to whole lines of `text`.
fn whole_lines(text: &Rope, range: Range<usize>) -> Range<usize> {
    let start = text.line_to_byte(text.byte_to_line(range.start));
    let last = text.byte_to_line(range.end);
    let end = if text.line_to_byte(last) < range.end {
        text.line_to_byte(last + 1)
    } else {
        range.end
    };
    start..end
}

fn union(a: Range<usize>, b: Range<usize>) -> Range<usize> {
    a.start.min(b.start)..a.end.max(b.end)
}

/// The blocks that overlap `range`.
fn overlapping(blocks: &[BlockNode], range: &Range<usize>) -> Range<usize> {
    let first = blocks.partition_point(|block| block.byte_range.end <= range.start);
    let last = blocks.partition_point(|block| block.byte_range.start < range.end);
    first..last.max(first)
}

/// `region` grown to whole lines and to the whole blocks that it touches.
fn settle(text: &Rope, blocks: &[BlockNode], mut region: Range<usize>) -> Range<usize> {
    loop {
        let touched = overlapping(blocks, &region);
        let mut grown = region.clone();
        if !touched.is_empty() {
            grown = union(
                grown,
                blocks[touched.start].byte_range.start..blocks[touched.end - 1].byte_range.end,
            );
        }
        let grown = whole_lines(text, grown);
        if grown == region {
            return region;
        }
        region = grown;
    }
}

#[derive(Default)]
pub(crate) struct Syntax {
    /// The document revision that the colours follow.
    revision: Option<u64>,
    /// The blocks at that revision, which an edit compares with the new ones.
    layout: Vec<(BlockId, Range<usize>)>,
    /// Whether `source` holds the colours of the whole source, which only source views show.
    source_ready: bool,
    /// Colours of the source: Markdown, with code blocks and formulas over it.
    source: Vec<Span>,
    /// Syntect's Markdown colours, or None for colours from the document parser.
    markdown: Option<Markdown>,
    /// Whether the Markdown colours need a full analysis.
    stale_markdown: bool,
    blocks: HashMap<CodeId, Tokens>,
}

/// Spans of one code block, relative to its text. `fresh` is false while the
/// spans come from a previous version of the block, shifted around the edit.
pub(crate) struct Tokens {
    start: usize,
    language: String,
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

    fn job(&self, id: CodeId) -> Job {
        Job {
            id,
            start: self.start,
            language: self.language.clone(),
            content: self.content.clone(),
        }
    }
}

fn color(kind: Kind, theme: Palette) -> u32 {
    match kind {
        Kind::Comment => theme.comment,
        Kind::String => theme.string,
        Kind::Constant | Kind::Bold => theme.number,
        Kind::Keyword | Kind::Italic => theme.keyword,
        Kind::Name => theme.function,
        Kind::Invalid => theme.danger,
        Kind::Variable | Kind::Heading => theme.accent,
    }
}

pub(crate) struct Analysis {
    /// Whether the source colours are refreshed, which only the source views display.
    source: bool,
    markdown: Option<Rope>,
    jobs: Vec<Job>,
}

pub(crate) struct Highlights {
    source: bool,
    /// The full Markdown analysis, if one was needed. None inside: beyond syntect's limits.
    markdown: Option<Option<Markdown>>,
    blocks: Vec<(CodeId, Tokens)>,
}

impl Analysis {
    pub fn is_empty(&self) -> bool {
        self.markdown.is_none() && self.jobs.is_empty()
    }

    pub fn analyse(self) -> Highlights {
        Highlights {
            source: self.source,
            markdown: self.markdown.map(|text| Markdown::analyse(&text)),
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
        let spans = mden_syntax::highlight(&format!("block.{}", self.language), &self.content);
        (
            self.id,
            Tokens {
                start: self.start,
                language: self.language,
                content: self.content,
                spans,
                fresh: true,
            },
        )
    }
}

impl Syntax {
    /// Prepares the analysis of the code blocks and, with `source`, of the whole Markdown source.
    /// The Reader only shows code blocks: the source analysis waits for a source view. After an
    /// edit, only the blocks and lines around it are coloured again.
    pub fn prepare(&mut self, document: &Document, source: bool) -> Analysis {
        if self.follow(document, source).is_none() {
            self.rebuild(document, source);
        }
        self.revision = Some(document.revision());
        self.layout.clear();
        self.layout.extend(
            document
                .ast()
                .blocks
                .iter()
                .map(|block| (block.id, block.byte_range.clone())),
        );
        Analysis {
            source,
            markdown: (source && self.stale_markdown).then(|| document.rope().clone()),
            jobs: self.pending(),
        }
    }

    /// The code blocks to analyse, including those that a cancelled analysis left waiting.
    fn pending(&self) -> Vec<Job> {
        self.blocks
            .iter()
            .filter(|(_, tokens)| !tokens.fresh)
            .map(|(id, tokens)| tokens.job(*id))
            .collect()
    }

    /// Follows the latest edit of the document: moves the colours after it and colours again
    /// the blocks and lines around it. Returns None when the colours must be rebuilt.
    fn follow(&mut self, document: &Document, source: bool) -> Option<()> {
        if source && !self.source_ready {
            return None;
        }
        if self.revision == Some(document.revision()) {
            return Some(());
        }
        let change = document.last_change().filter(|change| {
            Some(change.before) == self.revision && change.after == document.revision()
        })?;
        if !source {
            self.drop_source();
        }
        let (text, blocks) = (document.rope(), &document.ast().blocks);
        let delta = change.new_end as isize - change.old.end as isize;
        let mut region = change.old.start..change.new_end;
        if let Some(markdown) = self.markdown.as_mut().filter(|_| self.source_ready) {
            let (coloured, converged) = markdown.edit(text, change.old.clone(), change.new_end);
            region = union(region, coloured);
            self.stale_markdown |= !converged;
        }
        // Blocks that changed, as well as the text between the unchanged ones around them, which
        // removed blocks may have covered.
        let old = &self.layout;
        let same = |(id, _): &(BlockId, Range<usize>), block: &BlockNode| *id == block.id;
        let prefix = old
            .iter()
            .zip(blocks)
            .take_while(|(a, b)| same(a, b))
            .count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(blocks[prefix..].iter().rev())
            .take_while(|(a, b)| same(a, b))
            .count();
        if prefix + suffix < old.len().max(blocks.len()) {
            let start = prefix
                .checked_sub(1)
                .map_or(0, |index| blocks[index].byte_range.end);
            let end = blocks
                .len()
                .checked_sub(suffix)
                .filter(|_| suffix > 0)
                .map_or(text.len_bytes(), |index| blocks[index].byte_range.start);
            region = union(region, start..end.max(start));
        }
        let region = settle(text, blocks, region);
        let touched = &blocks[overlapping(blocks, &region)];

        // Code blocks move with their text. Those of the region whose block changed are stale.
        for tokens in self.blocks.values_mut() {
            if tokens.start >= change.old.end {
                tokens.start = tokens.start.wrapping_add_signed(delta);
            }
        }
        let current: HashSet<CodeId> = fences(touched).map(|(id, _)| id).collect();
        let mut stale: HashMap<usize, Tokens> = self
            .blocks
            .extract_if(|id, tokens| region.contains(&tokens.start) && !current.contains(id))
            .map(|(_, tokens)| (tokens.start, tokens))
            .collect();
        for (id, events) in fences(touched) {
            if !self.blocks.contains_key(&id) {
                self.track(id, events, &mut stale);
            }
        }

        if self.source_ready {
            let old_end = region.end.wrapping_add_signed(-delta);
            let first = self
                .source
                .partition_point(|span| span.range.end <= region.start);
            let last = self
                .source
                .partition_point(|span| span.range.start < old_end);
            let mut moved = self.source.split_off(last);
            for span in &mut moved {
                span.range.start = span.range.start.wrapping_add_signed(delta);
                span.range.end = span.range.end.wrapping_add_signed(delta);
            }
            self.source.truncate(first);
            let mut spans = self.region_spans(touched, region);
            self.source.append(&mut spans);
            self.source.append(&mut moved);
        }
        Some(())
    }

    /// Rebuilds all colours, keeping the analysed code blocks that did not change.
    fn rebuild(&mut self, document: &Document, source: bool) {
        let (text, blocks) = (document.rope(), &document.ast().blocks);
        let mut previous = std::mem::take(&mut self.blocks);
        for (id, events) in fences(blocks) {
            if let Some(mut tokens) = previous.remove(&id) {
                tokens.start = events
                    .first()
                    .map_or(tokens.start, |span| span.byte_range.start);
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
        for (id, events) in fences(blocks) {
            if !self.blocks.contains_key(&id) {
                self.track(id, events, &mut stale);
            }
        }
        if !source {
            self.drop_source();
            return;
        }
        self.source_ready = true;
        self.markdown = None;
        self.stale_markdown = text.len_bytes() > 0
            && text.len_bytes() <= mden_syntax::MAX_BYTES
            && text
                .lines()
                .all(|line| line.len_bytes() <= mden_syntax::MAX_LINE_BYTES);
        self.source = self.region_spans(blocks, 0..usize::MAX);
    }

    /// Follows a code block that has no current tokens: shows its stale tokens, if any, until
    /// its analysis arrives.
    fn track(&mut self, id: CodeId, events: Events<'_>, stale: &mut HashMap<usize, Tokens>) {
        let Some(first) = events.first() else {
            return;
        };
        let start = first.byte_range.start;
        let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) = first.event else {
            return;
        };
        let Some(language) = info.split_whitespace().next() else {
            return;
        };
        if first.byte_range.len() > mden_syntax::MAX_BYTES {
            return;
        }
        let mut content = String::new();
        for span in events {
            if let Event::Text(value) = &span.event {
                content.push_str(value);
            }
        }
        let spans = stale
            .remove(&start)
            .map(|old| old.shifted(&content))
            .unwrap_or_default();
        let tokens = Tokens {
            start,
            language: language.to_owned(),
            fresh: content.is_empty(),
            content,
            spans,
        };
        self.blocks.insert(id, tokens);
    }

    fn drop_source(&mut self) {
        self.source_ready = false;
        self.source = Vec::new();
        self.markdown = None;
        self.stale_markdown = false;
    }

    /// The colours of `region`, whole lines that hold `blocks` and nothing of other blocks.
    fn region_spans(&self, blocks: &[BlockNode], region: Range<usize>) -> Vec<Span> {
        let mut spans = match &self.markdown {
            Some(markdown) => {
                let first = markdown
                    .spans
                    .partition_point(|span| span.range.end <= region.start);
                markdown.spans[first..]
                    .iter()
                    .take_while(|span| span.range.start < region.end)
                    .cloned()
                    .collect()
            }
            None => fallback(blocks),
        };
        // Embedded languages own their content, including fences nested in lists and quotes.
        let mut content = fences(blocks)
            .flat_map(|(_, events)| events)
            .filter(|span| matches!(span.event, Event::Text(_)))
            .map(|span| span.byte_range)
            .peekable();
        spans.retain(|span| {
            while content
                .next_if(|range| range.end <= span.range.start)
                .is_some()
            {}
            content
                .peek()
                .is_none_or(|range| range.start >= span.range.end)
        });
        for (id, events) in fences(blocks) {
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
                        spans.push(Span {
                            range: start..end,
                            kind: token.kind,
                        });
                    }
                }
            }
        }
        let formulas = formulas(blocks);
        if !formulas.is_empty() {
            // Formulas own their content: Markdown marks such as `_` do not apply inside them.
            spans = outside(spans, &formulas);
            spans.extend(formulas.into_iter().map(|range| Span {
                range,
                kind: Kind::Constant,
            }));
        }
        spans.sort_by_key(|s| s.range.start);
        spans
    }

    /// Replaces the colours of `region` without moving the others.
    fn recolour(&mut self, blocks: &[BlockNode], region: Range<usize>) {
        let first = self
            .source
            .partition_point(|span| span.range.end <= region.start);
        let last = self
            .source
            .partition_point(|span| span.range.start < region.end);
        let spans = self.region_spans(&blocks[overlapping(blocks, &region)], region);
        self.source.splice(first..last, spans);
    }

    pub fn finish(&mut self, document: &Document, results: Highlights) {
        let finished: Vec<usize> = results
            .blocks
            .iter()
            .map(|(_, tokens)| tokens.start)
            .collect();
        self.blocks.extend(results.blocks);
        if !results.source || !self.source_ready {
            return;
        }
        let (text, blocks) = (document.rope(), &document.ast().blocks);
        if let Some(markdown) = results.markdown {
            self.markdown = markdown;
            self.stale_markdown = false;
        } else if finished.len() <= 16 {
            for start in finished {
                let block = &blocks[overlapping(blocks, &(start..start + 1))];
                if let Some(block) = block.first() {
                    self.recolour(blocks, settle(text, blocks, block.byte_range.clone()));
                }
            }
            return;
        }
        self.source = self.region_spans(blocks, 0..usize::MAX);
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
                Kind::Bold => run.font.weight = gpui::FontWeight::BOLD,
                Kind::Italic => run.font.style = gpui::FontStyle::Italic,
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
        syntax.finish(&doc, analysis.analyse());
        assert!(syntax.markdown.is_none() && syntax.source.is_empty());
        assert_eq!(syntax.blocks.len(), 1);

        let analysis = syntax.prepare(&doc, true);
        assert!(analysis.markdown.is_some());
        syntax.finish(&doc, analysis.analyse());
        assert!(syntax.markdown.is_some() && !syntax.source.is_empty());
    }
    #[test]
    fn markdown_and_minimap_share_syntect_colors() {
        let text = "# Titre\n\n- Été **fort** et *italique* [lien](url) `code` <br>\n\n```rust\nfn run() {}\n```";
        let doc = mden_core::Document::new(text, None);
        let mut syntax = Syntax::default();
        let jobs = syntax.prepare(&doc, true);
        syntax.finish(&doc, jobs.analyse());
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
        syntax.finish(&doc, initial.analyse());
        doc.apply_edit(0..0, "新 ").unwrap();
        let pending = syntax.prepare(&doc, true);
        let theme = crate::Themes::load().unwrap().dark;
        let url = "新 été [lien](".len();
        assert_eq!(
            syntax.minimap_colors(url, theme.foreground, theme)(url),
            theme.keyword
        );
        syntax.finish(&doc, pending.analyse());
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
        syntax.finish(&doc, jobs.analyse());
        let spans: Vec<_> = syntax
            .source
            .iter()
            .map(|span| (&text[span.range.clone()], span.kind))
            .collect();
        assert!(
            spans.contains(&("$a_1 * b_2$", Kind::Constant)),
            "{spans:?}"
        );
        assert!(spans.contains(&("$$x_{i}$$", Kind::Constant)), "{spans:?}");
        assert!(spans.contains(&("Aire", Kind::Italic)), "{spans:?}");
        assert!(syntax.source.is_sorted_by_key(|span| span.range.start));
        let formula = text.find('$').unwrap()..text.find(" et").unwrap();
        assert!(syntax.source.iter().all(|span| span.kind == Kind::Constant
            || span.range.end <= formula.start
            || span.range.start >= formula.end));
    }

    #[test]
    fn long_lines_fall_back_to_the_document_parser() {
        let text = format!(
            "**fort**\n\n{}",
            "x".repeat(mden_syntax::MAX_LINE_BYTES + 1)
        );
        let doc = Document::new(&text, None);
        let mut syntax = Syntax::default();
        assert!(syntax.prepare(&doc, true).is_empty());
        assert!(
            syntax
                .source
                .iter()
                .any(|span| span.kind == Kind::Bold && &text[span.range.clone()] == "fort")
        );
    }

    #[test]
    fn edits_colour_the_same_as_a_full_analysis() {
        const SNIPPETS: &[&str] = &[
            "# Title\n\n",
            "A paragraph with *emphasis*, **strong**, `code` and [a link](url).\n\n",
            "- item with $x_1$\n- ```rust\n  fn run() {}\n  ```\n\n",
            "```rust\nlet x = \"string\";\n// comment\n```\n\n",
            "~~~sql\nSELECT 1;\n~~~\n\n",
            "> quote\n> ```python\n> print(1)\n> ```\n\n",
            "$$\nx^2 + y_1\n$$\n\n",
            "<div>\nhtml\n</div>\n\n",
            "| a | b |\n| - | - |\n| *1* | 2 |\n\n",
            "Setext\n===\n\n",
            "Text\r\nwith CRLF\r\n\r\n",
        ];
        const INSERTIONS: &[&str] = &[
            "a",
            " ",
            "\n",
            "\n\n",
            "*",
            "**",
            "`",
            "```",
            "```rust\n",
            "~~~",
            "$",
            "$$",
            "#",
            "- ",
            "> ",
            "[",
            "](u)",
            "<b>",
            "é",
            "\"",
            "//",
        ];
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut below = |bound: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % bound as u64) as usize
        };
        let (mut edits, mut converged) = (0, 0);
        for _ in 0..12 {
            let text: String = (0..12).map(|_| SNIPPETS[below(SNIPPETS.len())]).collect();
            let mut doc = Document::new(&text, None);
            let mut syntax = Syntax::default();
            let analysis = syntax.prepare(&doc, true);
            syntax.finish(&doc, analysis.analyse());
            for _ in 0..40 {
                let len = doc.rope().len_bytes();
                let text = doc.rope().to_string();
                let boundary = |mut byte: usize| {
                    while !text.is_char_boundary(byte) {
                        byte -= 1;
                    }
                    byte
                };
                let start = boundary(below(len + 1));
                let end = boundary((start + below(12)).min(len)).max(start);
                let inserted = if below(3) == 0 {
                    ""
                } else {
                    INSERTIONS[below(INSERTIONS.len())]
                };
                if !doc.apply_edit(start..end, inserted).unwrap() {
                    continue;
                }
                edits += 1;
                let analysis = syntax.prepare(&doc, true);
                let mut fresh = Syntax::default();
                let full = fresh.prepare(&doc, true);
                fresh.finish(&doc, full.analyse());
                if analysis.markdown.is_none() {
                    converged += 1;
                    assert_eq!(
                        syntax.markdown.as_ref().map(|markdown| &markdown.spans),
                        fresh.markdown.as_ref().map(|markdown| &markdown.spans),
                        "replacing {start}..{end} with {inserted:?} in {text:?}"
                    );
                }
                syntax.finish(&doc, analysis.analyse());
                assert_eq!(
                    syntax.markdown.as_ref().map(|markdown| &markdown.spans),
                    fresh.markdown.as_ref().map(|markdown| &markdown.spans),
                    "after finish: replacing {start}..{end} with {inserted:?} in {text:?}"
                );
                assert_eq!(
                    syntax.source, fresh.source,
                    "replacing {start}..{end} with {inserted:?} in {text:?}"
                );
            }
        }
        assert!(
            converged * 2 > edits,
            "{converged} of {edits} edits converged"
        );
    }

    #[test]
    fn a_pending_block_follows_the_edits_before_it() {
        let text = "Intro\n\n```rust\nfn run() { let x = 1; }\n```\n\nEnd\n";
        let mut doc = Document::new(text, None);
        let mut syntax = Syntax::default();
        let analysis = syntax.prepare(&doc, true);
        syntax.finish(&doc, analysis.analyse());
        // The edit before the block cancels the analysis of the edit inside it.
        let body = text.find("let").unwrap();
        doc.apply_edit(body..body, "if a ").unwrap();
        syntax.prepare(&doc, true);
        doc.apply_edit(0..0, "Some words ").unwrap();
        let analysis = syntax.prepare(&doc, true);
        syntax.finish(&doc, analysis.analyse());
        let mut fresh = Syntax::default();
        let analysis = fresh.prepare(&doc, true);
        fresh.finish(&doc, analysis.analyse());
        assert_eq!(syntax.source, fresh.source);
        assert!(syntax.blocks.keys().eq(fresh.blocks.keys()));
    }

    #[test]
    fn nested_fences_keep_independent_tokens() {
        let text = "> [!TIP]\n> ```sql\n> SELECT 1;\n> ```\n>\n> ```rust\n> fn run() {}\n> ```";
        let doc = mden_core::Document::new(text, None);
        let mut syntax = Syntax::default();
        let jobs = syntax.prepare(&doc, true);
        assert_eq!(jobs.jobs.len(), 2);
        syntax.finish(&doc, jobs.analyse());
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
        syntax.finish(&doc, jobs.analyse());
        for (word, kind) in [
            ("fort", Kind::Bold),
            ("italique", Kind::Italic),
            ("ici", Kind::Keyword),
            ("valeur", Kind::String),
        ] {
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
        syntax.finish(&doc, jobs.analyse());
        assert!(shown(&syntax, "SELECT") && shown(&syntax, "1"));
    }
}
