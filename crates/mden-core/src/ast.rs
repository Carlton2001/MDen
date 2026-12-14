use std::{
    collections::{HashMap, hash_map::Entry},
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

use pulldown_cmark::{
    BlockQuoteKind, Event, HeadingLevel, MetadataBlockKind, Options, Parser, Tag, TagEnd,
};

use crate::{autolinks::SpannedEvents, disclosure::Disclosures, html::InlineHtml};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct BlockId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockKind {
    Heading,
    Paragraph,
    CodeBlock,
    List,
    Table,
    BlockQuote,
    Callout(BlockQuoteKind),
    ThematicBreak,
    PageBreak,
    HtmlBlock,
    Footnote,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrontmatterKind {
    Yaml,
    Toml,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Frontmatter {
    pub kind: FrontmatterKind,
    pub byte_range: Range<usize>,
    pub contents: String,
}

#[derive(Debug, PartialEq)]
pub struct SpannedEvent {
    /// HTML events carry literal source text for display or escaping by consumers.
    pub event: Event<'static>,
    pub byte_range: Range<usize>,
    pub html: Option<InlineHtml>,
}

#[derive(Debug)]
pub struct BlockNode {
    pub id: BlockId,
    pub kind: BlockKind,
    pub byte_range: Range<usize>,
    pub line_range: Range<usize>,
    pub content_hash: u64,
    pub events: Vec<SpannedEvent>,
}

impl BlockNode {
    /// Compare parsed content independently of where it occurs in the document.
    pub fn same_rendered_content(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self
                .events
                .iter()
                .map(|event| &event.event)
                .eq(other.events.iter().map(|event| &event.event))
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct OutlineItem {
    pub level: u8,
    pub title: String,
    pub anchor: String,
    pub byte_range: Range<usize>,
    pub line: usize,
}

#[derive(Debug)]
pub struct Footnote {
    pub number: usize,
    pub definition: Option<usize>,
}

#[derive(Debug, Default)]
pub struct DocumentAst {
    pub blocks: Vec<BlockNode>,
    pub disclosures: Disclosures,
    pub outline: Vec<OutlineItem>,
    pub frontmatter: Option<Frontmatter>,
    pub link_references: Vec<String>,
    pub footnotes: HashMap<String, Footnote>,
    pub named_anchors: HashMap<String, usize>,
    next_id: u64,
}

pub(crate) struct EditSpan {
    pub old: Range<usize>,
    pub new_end: usize,
}

impl EditSpan {
    fn map_unchanged(&self, range: &Range<usize>) -> Option<Range<usize>> {
        if range.end <= self.old.start {
            return Some(range.clone());
        }
        if range.start >= self.old.end {
            return Some(
                self.new_end + (range.start - self.old.end)
                    ..self.new_end + (range.end - self.old.end),
            );
        }
        None
    }
}

impl DocumentAst {
    pub fn parse(source: &str) -> Self {
        parse(source, Self::default(), None)
    }

    pub(crate) fn reparse(&mut self, source: &str, edit: &EditSpan) {
        *self = parse(source, std::mem::take(self), Some(edit));
    }

    pub fn block_at_byte(&self, byte: usize) -> Option<&BlockNode> {
        let index = self
            .blocks
            .partition_point(|block| block.byte_range.end <= byte);
        self.blocks
            .get(index)
            .filter(|block| block.byte_range.contains(&byte))
    }

    pub fn anchor_line(&self, anchor: &str) -> Option<usize> {
        self.outline
            .iter()
            .find(|heading| heading.anchor == anchor)
            .map(|heading| heading.line)
            .or_else(|| self.named_anchors.get(anchor).copied())
    }
}

fn parse(source: &str, previous: DocumentAst, edit: Option<&EditSpan>) -> DocumentAst {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS;
    let line_starts: Vec<_> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(byte, _)| byte + 1))
        .collect();
    let line_at = |byte| {
        line_starts
            .partition_point(|&start| start <= byte)
            .saturating_sub(1)
    };
    let mut current_line = 0;
    let mut block_line_at = |byte| {
        while line_starts
            .get(current_line + 1)
            .is_some_and(|&offset| offset <= byte)
        {
            current_line += 1;
        }
        current_line
    };

    let mut ast = DocumentAst {
        blocks: Vec::with_capacity(previous.blocks.len()),
        disclosures: Disclosures::default(),
        outline: Vec::with_capacity(previous.outline.len()),
        next_id: previous.next_id,
        frontmatter: None,
        link_references: Vec::new(),
        named_anchors: HashMap::new(),
        footnotes: HashMap::new(),
    };
    let mut unchanged = previous
        .blocks
        .into_iter()
        .filter_map(|block| {
            edit?
                .map_unchanged(&block.byte_range)
                .map(|range| (range, block))
        })
        .peekable();
    let parser = Parser::new_ext(source, options).into_offset_iter();
    ast.link_references = parser
        .reference_definitions()
        .iter()
        .map(|(label, _)| label.to_owned())
        .collect();
    ast.link_references.sort_unstable();
    let mut next_event = crate::disclosure::split_marker_blocks(source, parser);
    let mut anchors = HashMap::new();
    while let Some((event, range)) = next_event(true) {
        let mut depth = usize::from(matches!(event, Event::Start(_)));
        let metadata_kind = match event {
            Event::Start(Tag::MetadataBlock(kind)) => Some(kind),
            _ => None,
        };
        let kind = match &event {
            Event::Start(Tag::Heading { .. }) => BlockKind::Heading,
            Event::Start(Tag::CodeBlock(_)) => BlockKind::CodeBlock,
            Event::Start(Tag::List(_)) => BlockKind::List,
            Event::Start(Tag::Table(_)) => BlockKind::Table,
            Event::Start(Tag::BlockQuote(Some(kind))) => BlockKind::Callout(*kind),
            Event::Start(Tag::BlockQuote(None)) => BlockKind::BlockQuote,
            Event::Start(Tag::HtmlBlock) | Event::Html(_) => BlockKind::HtmlBlock,
            Event::Start(Tag::FootnoteDefinition(_)) => BlockKind::Footnote,
            Event::Rule => BlockKind::ThematicBreak,
            _ => BlockKind::Paragraph,
        };
        let content = &source[range.clone()];
        let kind = match kind {
            BlockKind::HtmlBlock if content.trim() == "<!-- pagebreak -->" => BlockKind::PageBreak,
            BlockKind::Paragraph if content.trim() == "\\newpage" => BlockKind::PageBreak,
            kind => kind,
        };

        while unchanged
            .peek()
            .is_some_and(|(old_range, _)| old_range.start < range.start)
        {
            unchanged.next();
        }
        let matched = unchanged.next_if(|(old_range, old)| {
            metadata_kind.is_none() && *old_range == range && old.kind == kind
        });
        // Brackets can depend on definitions elsewhere in the document. Always refresh those
        // events, as well as the spans of blocks whose byte offsets moved.
        let keep_events = matched
            .as_ref()
            .is_some_and(|(_, old)| old.byte_range == range && !content.as_bytes().contains(&b'['));
        let (id, content_hash, mut events) = if let Some((_, old)) = matched {
            (
                old.id,
                old.content_hash,
                SpannedEvents::reuse(old.events, keep_events),
            )
        } else {
            ast.next_id += 1;
            let mut hasher = DefaultHasher::new();
            content.hash(&mut hasher);
            (
                BlockId(ast.next_id),
                hasher.finish(),
                SpannedEvents::default(),
            )
        };

        if !keep_events {
            events.push(source, event, range.clone());
        }
        while depth > 0 {
            let Some((event, span)) = next_event(false) else {
                break;
            };
            match event {
                Event::Start(_) => depth += 1,
                Event::End(_) => depth -= 1,
                _ => {}
            }
            if !keep_events {
                events.push(source, event, span);
            }
        }
        let mut events = events.finish(source);

        if let Some(metadata_kind) = metadata_kind {
            let kind = match metadata_kind {
                MetadataBlockKind::YamlStyle => FrontmatterKind::Yaml,
                MetadataBlockKind::PlusesStyle => FrontmatterKind::Toml,
            };
            let contents = events
                .iter()
                .filter_map(|span| match &span.event {
                    Event::Text(text) => Some(text.as_ref()),
                    _ => None,
                })
                .collect();
            ast.frontmatter = Some(Frontmatter {
                kind,
                byte_range: range,
                contents,
            });
            continue;
        }

        if !keep_events {
            crate::html::annotate_inline(&mut events);
        }
        for span in &events {
            if let Event::FootnoteReference(label) | Event::Start(Tag::FootnoteDefinition(label)) =
                &span.event
            {
                let number = ast.footnotes.len() + 1;
                let note = ast.footnotes.entry(label.to_string()).or_insert(Footnote {
                    number,
                    definition: None,
                });
                if matches!(span.event, Event::Start(_)) {
                    note.definition = Some(ast.blocks.len());
                }
            }
            if let Some(InlineHtml::Anchor(name)) = &span.html {
                ast.named_anchors
                    .entry(name.clone())
                    .or_insert_with(|| line_at(span.byte_range.start));
            }
        }
        append_outline(&events, &line_at, &mut ast.outline, &mut anchors);
        let line_range = block_line_at(range.start)..block_line_at(range.end.saturating_sub(1)) + 1;
        ast.blocks.push(BlockNode {
            id,
            kind,
            byte_range: range,
            line_range,
            content_hash,
            events,
        });
    }
    ast.disclosures = Disclosures::index(source, &ast.blocks);
    ast
}

fn append_outline(
    events: &[SpannedEvent],
    line_at: &impl Fn(usize) -> usize,
    outline: &mut Vec<OutlineItem>,
    anchors: &mut HashMap<String, usize>,
) {
    let mut heading: Option<OutlineItem> = None;
    for span in events {
        match &span.event {
            Event::Start(Tag::Heading { level, .. }) => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                heading = Some(OutlineItem {
                    level,
                    title: String::new(),
                    anchor: String::new(),
                    byte_range: span.byte_range.clone(),
                    line: line_at(span.byte_range.start),
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(mut item) = heading.take() {
                    let mut base: String = item
                        .title
                        .trim()
                        .chars()
                        .flat_map(char::to_lowercase)
                        .filter_map(|character| match character {
                            character if character.is_whitespace() => Some('-'),
                            '-' | '_' => Some(character),
                            character if character.is_alphanumeric() => Some(character),
                            _ => None,
                        })
                        .collect();
                    if base.is_empty() {
                        base = "heading".into();
                    }
                    item.anchor = unique_anchor(anchors, base);
                    outline.push(item);
                }
            }
            Event::Text(text) | Event::Code(text) if let Some(item) = &mut heading => {
                item.title.push_str(text)
            }
            Event::InlineMath(text) | Event::DisplayMath(text) if let Some(item) = &mut heading => {
                item.title.push_str(text)
            }
            Event::SoftBreak | Event::HardBreak if let Some(item) = &mut heading => {
                item.title.push(' ')
            }
            _ => {}
        }
    }
}

fn unique_anchor(anchors: &mut HashMap<String, usize>, base: String) -> String {
    let mut suffix = match anchors.entry(base.clone()) {
        Entry::Vacant(entry) => {
            entry.insert(1);
            return base;
        }
        Entry::Occupied(entry) => *entry.get(),
    };
    loop {
        let candidate = format!("{base}-{suffix}");
        if let Entry::Vacant(entry) = anchors.entry(candidate.clone()) {
            entry.insert(1);
            anchors.insert(base, suffix + 1);
            return candidate;
        }
        suffix += 1;
    }
}
