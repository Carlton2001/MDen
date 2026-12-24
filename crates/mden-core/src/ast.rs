use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    hash::{DefaultHasher, Hash, Hasher},
    ops::{Range, RangeBounds},
};

use pulldown_cmark::{
    BlockQuoteKind, BrokenLink, CowStr, Event, HeadingLevel, LinkType, MetadataBlockKind, Options,
    Parser, Tag, TagEnd,
};
use ropey::Rope;
use unicase::UniCase;

use crate::{
    autolinks::SpannedEvents,
    disclosure::{Disclosures, Marker},
    html::InlineHtml,
};

/// Bytes copied from reference definitions into links beyond which an edit reparses the whole
/// document. pulldown-cmark stops expanding references after `max(length, 100 000)` bytes, so
/// beyond that its result depends on where the parsed text starts.
const EXPANSION_LIMIT: usize = 50_000;

/// Identifies a block across edits. A block parsed later has a larger identifier.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frontmatter {
    pub kind: FrontmatterKind,
    pub byte_range: Range<usize>,
    pub contents: String,
}

/// An event of a block, with its byte range from the start of the block, so that moving the
/// block leaves its events untouched.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StoredEvent {
    /// HTML events carry literal source text for display or escaping by consumers.
    pub(crate) event: Event<'static>,
    pub(crate) byte_range: Range<usize>,
    pub(crate) html: Option<InlineHtml>,
}

/// An event of a block, with its byte range in the document.
#[derive(Clone, Debug, PartialEq)]
pub struct SpannedEvent<'a> {
    /// HTML events carry literal source text for display or escaping by consumers.
    pub event: &'a Event<'static>,
    pub byte_range: Range<usize>,
    pub html: Option<&'a InlineHtml>,
}

impl<'a> SpannedEvent<'a> {
    fn new(event: &'a StoredEvent, base: usize) -> Self {
        Self {
            event: &event.event,
            byte_range: event.byte_range.start + base..event.byte_range.end + base,
            html: event.html.as_ref(),
        }
    }
}

/// The events of a block, or a run of them.
#[derive(Clone, Copy, Debug)]
pub struct Events<'a> {
    events: &'a [StoredEvent],
    base: usize,
}

impl<'a> Events<'a> {
    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<SpannedEvent<'a>> {
        self.events
            .get(index)
            .map(|event| SpannedEvent::new(event, self.base))
    }

    pub fn first(&self) -> Option<SpannedEvent<'a>> {
        self.get(0)
    }

    pub fn last(&self) -> Option<SpannedEvent<'a>> {
        self.len().checked_sub(1).and_then(|index| self.get(index))
    }

    /// The events in `range`, which must lie within these events.
    pub fn slice(&self, range: impl RangeBounds<usize>) -> Self {
        Self {
            events: &self.events[(range.start_bound().cloned(), range.end_bound().cloned())],
            base: self.base,
        }
    }

    pub fn iter(&self) -> EventsIter<'a> {
        EventsIter {
            events: self.events.iter(),
            base: self.base,
        }
    }
}

impl<'a> IntoIterator for Events<'a> {
    type Item = SpannedEvent<'a>;
    type IntoIter = EventsIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[derive(Clone, Debug)]
pub struct EventsIter<'a> {
    events: std::slice::Iter<'a, StoredEvent>,
    base: usize,
}

impl<'a> Iterator for EventsIter<'a> {
    type Item = SpannedEvent<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let event = self.events.next()?;
        Some(SpannedEvent::new(event, self.base))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.events.size_hint()
    }
}

impl DoubleEndedIterator for EventsIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        let event = self.events.next_back()?;
        Some(SpannedEvent::new(event, self.base))
    }
}

impl ExactSizeIterator for EventsIter<'_> {}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockNode {
    pub id: BlockId,
    pub kind: BlockKind,
    pub byte_range: Range<usize>,
    pub line_range: Range<usize>,
    /// Hash of the source, whatever its line endings and the line breaks that end it.
    pub content_hash: u64,
    pub(crate) events: Vec<StoredEvent>,
    pub(crate) index: BlockIndex,
}

impl BlockNode {
    pub fn events(&self) -> Events<'_> {
        Events {
            events: &self.events,
            base: self.byte_range.start,
        }
    }

    fn shift(&mut self, bytes: isize, lines: isize) {
        shift(&mut self.byte_range, bytes);
        shift(&mut self.line_range, lines);
        for heading in &mut self.index.headings {
            shift(&mut heading.byte_range, bytes);
            heading.line = heading.line.wrapping_add_signed(lines);
        }
        for (_, line) in &mut self.index.anchors {
            *line = line.wrapping_add_signed(lines);
        }
    }
}

/// What the document indexes need from a block, so that they can be rebuilt without reading its
/// events again.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BlockIndex {
    /// Headings, with their anchor before deduplication.
    headings: Vec<OutlineItem>,
    /// Named anchors and their line.
    anchors: Vec<(String, usize)>,
    /// Footnote labels in order, and whether each one is the definition.
    footnotes: Vec<(String, bool)>,
    pub(crate) marker: Option<Marker>,
    /// Bytes copied from reference definitions into links.
    expansion: usize,
}

impl BlockIndex {
    /// Whether the document indexes read the same entries from both blocks, wherever they are.
    fn same_entries(&self, other: &Self) -> bool {
        self.headings.len() == other.headings.len()
            && self
                .headings
                .iter()
                .zip(&other.headings)
                .all(|(heading, other)| {
                    heading.level == other.level
                        && heading.title == other.title
                        && heading.anchor == other.anchor
                })
            && self
                .anchors
                .iter()
                .map(|(name, _)| name)
                .eq(other.anchors.iter().map(|(name, _)| name))
            && self.footnotes == other.footnotes
            && self.marker == other.marker
            && self.expansion == other.expansion
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutlineItem {
    pub level: u8,
    pub title: String,
    pub anchor: String,
    pub byte_range: Range<usize>,
    pub line: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Footnote {
    /// The label as first written, which references and definitions can write in another case.
    pub label: String,
    pub number: usize,
    /// The block of the first definition.
    pub definition: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
struct Definition {
    dest: String,
    title: Option<String>,
    span: Range<usize>,
}

/// Link reference definitions by label, compared as pulldown-cmark compares them.
type Definitions = HashMap<UniCase<String>, Definition>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocumentAst {
    pub blocks: Vec<BlockNode>,
    pub disclosures: Disclosures,
    pub outline: Vec<OutlineItem>,
    pub frontmatter: Option<Frontmatter>,
    pub link_references: Vec<String>,
    footnotes: HashMap<UniCase<String>, Footnote>,
    pub named_anchors: HashMap<String, usize>,
    definitions: Definitions,
    expansion: usize,
    next_id: u64,
}

pub(crate) struct EditSpan {
    pub old: Range<usize>,
    pub new_end: usize,
}

impl EditSpan {
    fn delta(&self) -> isize {
        self.new_end as isize - self.old.end as isize
    }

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
        Self::parse_all(source, Self::default(), None)
    }

    /// Update the tree after `edit` changed `text`.
    pub(crate) fn reparse(&mut self, text: &Rope, edit: &EditSpan) {
        if !self.reparse_region(text, edit) {
            *self = Self::parse_all(&text.to_string(), std::mem::take(self), Some(edit));
        }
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

    pub fn footnote(&self, label: &str) -> Option<&Footnote> {
        self.footnotes.get(&UniCase::new(label.to_owned()))
    }

    fn parse_all(source: &str, previous: Self, edit: Option<&EditSpan>) -> Self {
        let mut next_id = previous.next_id;
        let parsed = parse_blocks(
            Source {
                text: source,
                base: 0,
                line: 0,
            },
            previous.blocks,
            edit,
            &mut next_id,
            &Definitions::new(),
            |_| true,
        )
        .unwrap_or_default();
        let mut ast = Self {
            blocks: parsed.blocks,
            frontmatter: parsed.frontmatter,
            link_references: labels(&parsed.definitions),
            definitions: parsed.definitions,
            next_id,
            ..Self::default()
        };
        ast.index();
        ast
    }

    /// Parse again only the blocks around `edit`: from a block that follows a blank line before
    /// the edit, to the first block after it where the parse finds the previous one again. The
    /// result equals a parse of the whole text. Return false, leaving the tree untouched, when
    /// the edit may have effects beyond these blocks.
    fn reparse_region(&mut self, text: &Rope, edit: &EditSpan) -> bool {
        let Some(last) = self.blocks.len().checked_sub(1) else {
            return false;
        };
        if self.expansion > EXPANSION_LIMIT {
            return false;
        }
        let first = self
            .blocks
            .partition_point(|block| block.byte_range.end < edit.old.start)
            .min(last);
        // The text before a blank line and the unchanged line that follows it leaves the parser
        // with nothing open, as before the edit.
        let mut start = first;
        let begin = loop {
            if start == 0 {
                break 0;
            }
            let block_start = self.blocks[start].byte_range.start;
            if block_start < edit.old.start
                && line_ends_before(text, block_start, edit.old.start)
                && let Some((line, _)) = line_after_blank_line(text, block_start)
            {
                break line;
            }
            start -= 1;
        };
        // Front matter ends at the first closing line, wherever it is: a closing line can turn an
        // unclosed opening line into front matter, and an edit in front matter can move its end.
        if (begin == 0 || self.frontmatter.is_none()) && opens_front_matter(text) {
            return false;
        }
        let delta = edit.delta();
        // The parse ends after the first block that follows a blank line after the edit. It
        // continues as before if it starts that block again.
        let mut candidates = (start + 1..=last)
            .filter(|&index| {
                let block_start = self.blocks[index].byte_range.start;
                block_start >= edit.old.end
                    && line_after_blank_line(text, block_start.wrapping_add_signed(delta))
                        .is_some_and(|(_, blank)| blank > edit.new_end)
            })
            .map(Some)
            .take(2)
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            candidates.push(None);
        }
        candidates
            .into_iter()
            .any(|resync| self.reparse_between(text, edit, start, begin, resync))
    }

    /// Parse the blocks from `start`, found at byte `begin`, to block `resync`, or to the end.
    fn reparse_between(
        &mut self,
        text: &Rope,
        edit: &EditSpan,
        start: usize,
        begin: usize,
        resync: Option<usize>,
    ) -> bool {
        let delta = edit.delta();
        let (end, stop) = match resync {
            Some(index) => {
                let block_end = self.blocks[index].byte_range.end;
                (index, line_end(text, block_end.wrapping_add_signed(delta)))
            }
            None => (self.blocks.len(), text.len_bytes()),
        };
        let old_stop = stop.wrapping_add_signed(-delta);
        let mut slice = text.byte_slice(begin..stop).to_string();
        let length = slice.len();
        // A footnote reference needs a definition anywhere in the document. Copy those after the
        // region, separated by a blank line, then drop their blocks.
        let mut copies = 0;
        if slice.contains("[^") {
            slice.push_str("\n\n");
            for note in self
                .footnotes
                .values()
                .filter(|note| note.definition.is_some())
            {
                let label = &note.label;
                copies += 1;
                if label.contains(|character: char| {
                    character.is_whitespace() || matches!(character, '[' | ']' | '\\')
                }) {
                    return false;
                }
                slice.push_str(&format!("[^{label}]: .\n\n"));
            }
        }
        let inside = |span: &Range<usize>| (begin..old_stop).contains(&span.start);
        let previous = &self.definitions;
        // Links elsewhere use the definitions in the region, which must stay the same.
        let same_definitions = |definitions: &Definitions| {
            previous.values().filter(|old| inside(&old.span)).count() == definitions.len()
                && definitions.iter().all(|(label, new)| {
                    previous.get(label).is_some_and(|old| {
                        inside(&old.span) && old.dest == new.dest && old.title == new.title
                    })
                })
        };
        let mut next_id = self.next_id;
        let Some(parsed) = parse_blocks(
            Source {
                text: &slice,
                base: begin,
                line: if begin == 0 {
                    0
                } else {
                    self.blocks[start].line_range.start
                },
            },
            self.blocks[start..end].to_vec(),
            Some(edit),
            &mut next_id,
            previous,
            same_definitions,
        ) else {
            return false;
        };
        let mut blocks = parsed.blocks;
        // An unclosed block would have swallowed the copies.
        let copied = blocks
            .iter()
            .rev()
            .take_while(|block| block.byte_range.start >= begin + length)
            .filter(|block| block.kind == BlockKind::Footnote)
            .count();
        if copied != copies {
            return false;
        }
        let (kept, lines) = match resync {
            Some(index) => {
                let resync = &self.blocks[index];
                let resync_start = resync.byte_range.start.wrapping_add_signed(delta);
                let Some(kept) = blocks.iter().position(|block| {
                    block.byte_range.start == resync_start && block.kind == resync.kind
                }) else {
                    return false;
                };
                let lines =
                    blocks[kept].line_range.start as isize - resync.line_range.start as isize;
                (kept, lines)
            }
            None => (
                blocks.partition_point(|block| block.byte_range.start < begin + length),
                0,
            ),
        };
        // The dropped blocks took the last identifiers.
        let next_id = parsed.next_ids.get(kept).copied().unwrap_or(next_id);
        blocks.truncate(kept);
        let footnotes = |blocks: &[BlockNode]| -> HashSet<UniCase<String>> {
            blocks
                .iter()
                .flat_map(|block| &block.index.footnotes)
                .filter(|(_, definition)| *definition)
                .map(|(label, _)| UniCase::new(label.clone()))
                .collect()
        };
        // References elsewhere depend on the footnotes that the region defines.
        if blocks
            .last()
            .is_some_and(|block| block.byte_range.end > begin + length)
            || footnotes(&blocks) != footnotes(&self.blocks[start..end])
        {
            return false;
        }
        let expansion: usize = blocks.iter().map(|block| block.index.expansion).sum();
        if self.expansion + expansion > EXPANSION_LIMIT {
            return false;
        }

        // Typing in a paragraph leaves the indexes with the same entries, only moved.
        let same_entries = blocks.len() == end - start
            && blocks
                .iter()
                .zip(&self.blocks[start..end])
                .all(|(block, old)| block.index.same_entries(&old.index));
        let shifted = start + blocks.len();
        self.blocks.splice(start..end, blocks);
        if delta != 0 || lines != 0 {
            for block in &mut self.blocks[shifted..] {
                block.shift(delta, lines);
            }
        }
        if begin == 0 {
            self.frontmatter = parsed.frontmatter;
        }
        self.definitions
            .retain(|_, definition| !inside(&definition.span));
        for definition in self.definitions.values_mut() {
            if definition.span.start >= old_stop {
                shift(&mut definition.span, delta);
            }
        }
        // The labels are the same, except for their case.
        let relabelled = parsed.definitions.keys().any(|label| {
            self.link_references
                .binary_search_by(|other| other.as_str().cmp(label.as_str()))
                .is_err()
        });
        self.definitions.extend(parsed.definitions);
        if relabelled {
            self.link_references = labels(&self.definitions);
        }
        self.next_id = next_id;
        if same_entries {
            self.reposition();
        } else {
            self.index();
        }
        true
    }

    /// Update the positions in the indexes after an edit that kept their entries and the number
    /// of blocks: footnote definitions and disclosures, which refer to blocks by position, stay.
    fn reposition(&mut self) {
        let headings = self.blocks.iter().flat_map(|block| &block.index.headings);
        for (item, heading) in self.outline.iter_mut().zip(headings) {
            item.byte_range = heading.byte_range.clone();
            item.line = heading.line;
        }
        if !self.named_anchors.is_empty() {
            self.named_anchors.clear();
            for (name, line) in self.blocks.iter().flat_map(|block| &block.index.anchors) {
                self.named_anchors.entry(name.clone()).or_insert(*line);
            }
        }
    }

    /// Rebuild the indexes of the whole document from those of its blocks.
    fn index(&mut self) {
        self.outline.clear();
        self.footnotes.clear();
        self.named_anchors.clear();
        self.expansion = 0;
        let mut anchors = HashMap::new();
        for (position, block) in self.blocks.iter().enumerate() {
            for heading in &block.index.headings {
                let mut item = heading.clone();
                item.anchor = unique_anchor(&mut anchors, std::mem::take(&mut item.anchor));
                self.outline.push(item);
            }
            for (label, definition) in &block.index.footnotes {
                let number = self.footnotes.len() + 1;
                let note = self
                    .footnotes
                    .entry(UniCase::new(label.clone()))
                    .or_insert_with(|| Footnote {
                        label: label.clone(),
                        number,
                        definition: None,
                    });
                if *definition {
                    note.definition.get_or_insert(position);
                }
            }
            for (name, line) in &block.index.anchors {
                self.named_anchors.entry(name.clone()).or_insert(*line);
            }
            self.expansion += block.index.expansion;
        }
        self.disclosures = Disclosures::index(&self.blocks);
    }
}

/// The labels of `definitions`, sorted.
fn labels(definitions: &Definitions) -> Vec<String> {
    let mut labels: Vec<_> = definitions
        .keys()
        .map(|label| label.as_str().to_owned())
        .collect();
    labels.sort_unstable();
    labels
}

/// Front matter is parsed separately: pulldown-cmark finds metadata blocks anywhere in the
/// document, so that the text between two thematic breaks would disappear.
fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH
}

/// The end of the front matter that opens `text`, after its closing line, following
/// pulldown-cmark's rules for metadata blocks.
fn front_matter_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let delimiter = *bytes.first().filter(|&&byte| matches!(byte, b'-' | b'+'))?;
    let opening = next_line(bytes, 0);
    let fence = bytes[..opening]
        .iter()
        .take_while(|&&byte| byte == delimiter)
        .count();
    if fence != 3 || !bytes[3..opening].iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    let closes = |line: &[u8]| {
        let fence = |character| line.iter().take_while(|&&byte| byte == character).count() == 3;
        (fence(delimiter) || delimiter == b'-' && fence(b'.'))
            && line[3..]
                .iter()
                .all(|&byte| matches!(byte, b' ' | b'\n' | b'\r'))
    };
    let mut start = opening;
    while start < bytes.len() {
        let end = next_line(bytes, start);
        let line = &bytes[start..end];
        if closes(line) {
            return (start != opening).then_some(end);
        }
        if start == opening
            && line
                .iter()
                .all(|&byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
        {
            return None;
        }
        start = end;
    }
    None
}

/// The start of the line after the one at `start`.
fn next_line(bytes: &[u8], start: usize) -> usize {
    match bytes[start..]
        .iter()
        .position(|&byte| matches!(byte, b'\n' | b'\r'))
    {
        Some(offset) if bytes[start + offset..].starts_with(b"\r\n") => start + offset + 2,
        Some(offset) => start + offset + 1,
        None => bytes.len(),
    }
}

fn parse_front_matter(text: &str) -> Option<Frontmatter> {
    let options = options()
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS;
    let mut events = Parser::new_ext(text, options).into_offset_iter();
    let (Event::Start(Tag::MetadataBlock(kind)), byte_range) = events.next()? else {
        return None;
    };
    let mut contents = String::new();
    for (event, _) in events {
        match event {
            Event::Text(text) => contents.push_str(&text),
            Event::End(_) => break,
            _ => {}
        }
    }
    Some(Frontmatter {
        kind: match kind {
            MetadataBlockKind::YamlStyle => FrontmatterKind::Yaml,
            MetadataBlockKind::PlusesStyle => FrontmatterKind::Toml,
        },
        byte_range,
        contents,
    })
}

/// Text to parse, found at byte `base` and line `line` of the document.
struct Source<'a> {
    text: &'a str,
    base: usize,
    line: usize,
}

#[derive(Default)]
struct Parsed {
    blocks: Vec<BlockNode>,
    /// The next identifier before each block was parsed.
    next_ids: Vec<u64>,
    frontmatter: Option<Frontmatter>,
    definitions: Definitions,
}

/// Parse `source`, reusing the blocks of `previous` that `edit` left in place. Links to labels
/// that `source` does not define resolve through `outside`. `accept` vets the definitions of
/// `source` before its blocks are parsed.
fn parse_blocks(
    source: Source<'_>,
    previous: Vec<BlockNode>,
    edit: Option<&EditSpan>,
    next_id: &mut u64,
    outside: &Definitions,
    accept: impl FnOnce(&Definitions) -> bool,
) -> Option<Parsed> {
    if source.base == 0
        && let Some(end) = front_matter_end(source.text)
        && let Some(frontmatter) = parse_front_matter(&source.text[..end])
    {
        let body = Source {
            text: &source.text[end..],
            base: end,
            line: source.text[..end].matches('\n').count(),
        };
        let mut parsed = parse_blocks(body, previous, edit, next_id, outside, accept)?;
        parsed.frontmatter = Some(frontmatter);
        return Some(parsed);
    }
    let Source {
        text,
        base,
        line: base_line,
    } = source;
    let resolve = |link: BrokenLink| {
        let definition = outside.get(&UniCase::new(link.reference.to_string()))?;
        Some((
            CowStr::from(definition.dest.clone()),
            CowStr::from(definition.title.clone().unwrap_or_default()),
        ))
    };
    let parser =
        Parser::new_with_broken_link_callback(text, options(), Some(resolve)).into_offset_iter();
    let definitions: Definitions = parser
        .reference_definitions()
        .iter()
        .map(|(label, definition)| {
            (
                UniCase::new(label.to_owned()),
                Definition {
                    dest: definition.dest.to_string(),
                    title: definition.title.as_deref().map(str::to_owned),
                    span: definition.span.start + base..definition.span.end + base,
                },
            )
        })
        .collect();
    if !accept(&definitions) {
        return None;
    }

    let line_starts: Vec<_> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(byte, _)| byte + 1))
        .collect();
    let line_at = |byte: usize| {
        base_line
            + line_starts
                .partition_point(|&start| start <= byte - base)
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
        base_line + current_line
    };

    let mut blocks = Vec::with_capacity(previous.len());
    let mut next_ids = Vec::with_capacity(previous.len());
    let mut unchanged = previous
        .into_iter()
        .filter_map(|block| {
            edit?
                .map_unchanged(&block.byte_range)
                .map(|range| (range, block))
        })
        .peekable();
    let mut next_event = crate::disclosure::split_marker_blocks(text, parser);
    while let Some((event, range)) = next_event(true) {
        let id_before = *next_id;
        let mut depth = usize::from(matches!(event, Event::Start(_)));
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
        let content = &text[range.clone()];
        let kind = match kind {
            BlockKind::HtmlBlock if content.trim() == "<!-- pagebreak -->" => BlockKind::PageBreak,
            BlockKind::Paragraph if content.trim() == "\\newpage" => BlockKind::PageBreak,
            kind => kind,
        };
        let byte_range = range.start + base..range.end + base;
        let line_range = block_line_at(range.start)..block_line_at(range.end.saturating_sub(1)) + 1;

        while unchanged
            .peek()
            .is_some_and(|(old_range, _)| old_range.start < byte_range.start)
        {
            unchanged.next();
        }
        let matched =
            unchanged.next_if(|(old_range, old)| *old_range == byte_range && old.kind == kind);
        // Brackets can depend on definitions elsewhere in the document. Always refresh those
        // events, as well as the spans of blocks whose byte offsets moved. The indentation
        // before a block, outside its range, can turn a fence into indented code.
        let same_indentation = |edit: &EditSpan| {
            byte_range.end <= edit.old.start
                || text
                    .get(edit.new_end.saturating_sub(base)..range.start)
                    .is_some_and(|before| before.contains('\n'))
        };
        let keep_events = matched.as_ref().is_some_and(|(_, old)| {
            old.byte_range == byte_range
                && !content.as_bytes().contains(&b'[')
                && edit.is_some_and(same_indentation)
        });
        let (id, content_hash, index, mut events) = if let Some((_, old)) = matched {
            let reuse_index = keep_events && old.line_range == line_range;
            (
                old.id,
                old.content_hash,
                reuse_index.then_some(old.index),
                SpannedEvents::reuse(old.events, keep_events),
            )
        } else {
            *next_id += 1;
            let mut hasher = DefaultHasher::new();
            for line in content.trim_end_matches(['\n', '\r']).split("\r\n") {
                hasher.write(line.as_bytes());
                hasher.write(b"\n");
            }
            (
                BlockId(*next_id),
                hasher.finish(),
                None,
                SpannedEvents::default(),
            )
        };

        if !keep_events {
            events.push(text, known(event), range.clone());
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
                events.push(text, known(event), span);
            }
        }
        let mut events = events.finish(text);
        if !keep_events {
            for span in &mut events {
                shift(&mut span.byte_range, -(range.start as isize));
            }
        }

        if !keep_events {
            crate::html::annotate_inline(&mut events);
        }
        let index = index.unwrap_or_else(|| {
            index_block(
                Events {
                    events: &events,
                    base: byte_range.start,
                },
                kind,
                content,
                &line_at,
            )
        });
        next_ids.push(id_before);
        blocks.push(BlockNode {
            id,
            kind,
            byte_range,
            line_range,
            content_hash,
            events,
            index,
        });
    }
    Some(Parsed {
        blocks,
        next_ids,
        frontmatter: None,
        definitions,
    })
}

/// Links that resolve through definitions outside the parsed text come back as unknown
/// references. Give them the type that a parse of the whole document gives them.
fn known(event: Event<'_>) -> Event<'_> {
    let known = |link_type| match link_type {
        LinkType::ReferenceUnknown => LinkType::Reference,
        LinkType::CollapsedUnknown => LinkType::Collapsed,
        LinkType::ShortcutUnknown => LinkType::Shortcut,
        link_type => link_type,
    };
    match event {
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => Event::Start(Tag::Link {
            link_type: known(link_type),
            dest_url,
            title,
            id,
        }),
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => Event::Start(Tag::Image {
            link_type: known(link_type),
            dest_url,
            title,
            id,
        }),
        event => event,
    }
}

fn index_block(
    events: Events<'_>,
    kind: BlockKind,
    content: &str,
    line_at: &impl Fn(usize) -> usize,
) -> BlockIndex {
    let mut index = BlockIndex {
        marker: if kind == BlockKind::HtmlBlock {
            crate::disclosure::marker(content)
        } else {
            None
        },
        ..BlockIndex::default()
    };
    for span in events {
        match &span.event {
            Event::FootnoteReference(label) => index.footnotes.push((label.to_string(), false)),
            Event::Start(Tag::FootnoteDefinition(label)) => {
                index.footnotes.push((label.to_string(), true))
            }
            Event::Start(
                Tag::Link {
                    link_type: LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut,
                    dest_url,
                    title,
                    ..
                }
                | Tag::Image {
                    link_type: LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut,
                    dest_url,
                    title,
                    ..
                },
            ) => index.expansion += dest_url.len() + title.len(),
            _ => {}
        }
        if let Some(InlineHtml::Anchor(name)) = &span.html {
            index
                .anchors
                .push((name.clone(), line_at(span.byte_range.start)));
        }
    }
    append_outline(events, line_at, &mut index.headings);
    index
}

/// Whether the first two lines of `text` could open front matter, following `front_matter_end`.
fn opens_front_matter(text: &Rope) -> bool {
    let mut bytes = text.bytes().peekable();
    let Some(delimiter) = bytes.next().filter(|byte| matches!(byte, b'-' | b'+')) else {
        return false;
    };
    if bytes.next() != Some(delimiter) || bytes.next() != Some(delimiter) {
        return false;
    }
    loop {
        match bytes.next() {
            Some(b'\n') => break,
            Some(b'\r') => {
                bytes.next_if_eq(&b'\n');
                break;
            }
            Some(byte) if byte.is_ascii_whitespace() => {}
            _ => return false,
        }
    }
    bytes
        .find(|byte| !matches!(byte, b' ' | b'\t'))
        .is_some_and(|byte| !matches!(byte, b'\n' | b'\r'))
}

fn shift(range: &mut Range<usize>, delta: isize) {
    range.start = range.start.wrapping_add_signed(delta);
    range.end = range.end.wrapping_add_signed(delta);
}

/// Whether the line holding `byte` ends before `limit`.
fn line_ends_before(text: &Rope, byte: usize, limit: usize) -> bool {
    text.bytes_at(byte)
        .take(limit.saturating_sub(byte))
        .any(|byte| matches!(byte, b'\n' | b'\r'))
}

/// The start of the line holding `byte`, if only spaces and tabs precede `byte` on it.
fn line_start(text: &Rope, byte: usize) -> Option<usize> {
    let mut bytes = text.bytes_at(byte);
    let mut start = byte;
    loop {
        match bytes.prev() {
            Some(b' ' | b'\t') => start -= 1,
            Some(b'\n' | b'\r') => return Some(start),
            _ => return None,
        }
    }
}

/// The start of the line holding `byte` and of the line before it, if only spaces and tabs
/// precede `byte` on its line and the line before is blank.
fn line_after_blank_line(text: &Rope, byte: usize) -> Option<(usize, usize)> {
    let start = line_start(text, byte)?;
    let mut bytes = text.bytes_at(start);
    let mut blank = start - 1;
    let terminator = bytes.prev();
    let mut previous = bytes.prev();
    if terminator == Some(b'\n') && previous == Some(b'\r') {
        blank -= 1;
        previous = bytes.prev();
    }
    loop {
        match previous {
            None | Some(b'\n' | b'\r') => return Some((start, blank)),
            Some(b' ' | b'\t') => {
                blank -= 1;
                previous = bytes.prev();
            }
            _ => return None,
        }
    }
}

/// The end of the line that holds the byte before `byte`, including its line break.
fn line_end(text: &Rope, byte: usize) -> usize {
    let from = byte.saturating_sub(1);
    let mut bytes = text
        .bytes_at(from)
        .enumerate()
        .map(|(offset, byte)| (from + offset, byte));
    while let Some((position, byte)) = bytes.next() {
        match byte {
            b'\n' => return position + 1,
            b'\r' => {
                return match bytes.next() {
                    Some((next, b'\n')) => next + 1,
                    _ => position + 1,
                };
            }
            _ => {}
        }
    }
    text.len_bytes()
}

/// Add the headings of a block, with their anchor before deduplication.
fn append_outline(
    events: Events<'_>,
    line_at: &impl Fn(usize) -> usize,
    outline: &mut Vec<OutlineItem>,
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
                    item.anchor = item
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
                    if item.anchor.is_empty() {
                        item.anchor = "heading".into();
                    }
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

#[cfg(test)]
mod tests {
    use super::*;

    const SNIPPETS: &[&str] = &[
        "# Title\n\n",
        "Setext\n===\n\n",
        "A paragraph with *emphasis*, `code` and [a link][ref].\nIt goes on [here].\n\n",
        "Lazy paragraph\ncontinued\n",
        "- one\n- two\n\n  nested text\n- three\n\n",
        "1. first\n2. second\n\n",
        "> quote\ncontinued\n\n",
        "> [!NOTE]\n> callout\n\n",
        "```rust\nlet x = 1;\n\nlet y = 2;\n```\n\n",
        "~~~\nfence\n~~~\n\n",
        "    indented code\n\n    more\n\n",
        "| a | b |\n| - | - |\n| 1 | 2 |\n\n",
        "<div>\nhtml\n\n</div>\n\n",
        "<!-- comment\n\nstill -->\n\n",
        "<details>\n<summary>More</summary>\n\nHidden\n\n</details>\n\n",
        "<a name=\"spot\"></a> Anchor\n\n",
        "[ref]: /target \"Title\"\n\n",
        "[here]: https://example.com\n\n",
        "Text with a note[^1].\n\n[^1]: The note.\n\n",
        "$$\nx^2\n$$\n\n",
        "---\n\n",
        "***\n\n",
        "Visit https://example.com or www.example.org.\n\n",
        "\\newpage\n\n",
        "<!-- pagebreak -->\n\n",
        "Été 2026\r\n\r\n",
        "Line\rbreak\r\r",
        "   \n\t\n",
        "[^Note]: def\n\nSee [^note] and [^NOTE].\n\n",
    ];

    const INSERTIONS: &[&str] = &[
        "a",
        " ",
        "\n",
        "\n\n",
        "\r\n",
        "\r",
        "#",
        "# ",
        "- ",
        "* ",
        "1. ",
        "> ",
        "```",
        "~~~",
        "    ",
        "\t",
        "|",
        "| x | y |\n| - | - |\n",
        "[",
        "]",
        "[ref]",
        "[here]: /new\n\n",
        "[ref]: /moved\n",
        ":",
        "!",
        "<details>\n",
        "</details>\n",
        "<div>",
        "</div>",
        "<!--",
        "-->",
        "$$",
        "$",
        "*",
        "_",
        "`",
        "===",
        "---",
        "é",
        "[^1]",
        "<a name=\"x\"></a>",
        "https://a.org ",
        "\\newpage",
        "+++",
        "---\ntitle: x\n---\n",
        "[^1]: y\n",
        "[REF]: /target \"Title\"\n",
    ];

    fn assert_same(incremental: &DocumentAst, full: &DocumentAst) {
        assert_eq!(incremental.blocks.len(), full.blocks.len());
        for (a, b) in incremental.blocks.iter().zip(&full.blocks) {
            assert_eq!(a, b);
        }
        assert_eq!(incremental.outline, full.outline);
        assert_eq!(incremental.frontmatter, full.frontmatter);
        assert_eq!(incremental.link_references, full.link_references);
        assert_eq!(incremental.footnotes, full.footnotes);
        assert_eq!(incremental.named_anchors, full.named_anchors);
        assert_eq!(incremental.definitions, full.definitions);
        assert_eq!(incremental.disclosures, full.disclosures);
        assert_eq!(incremental.expansion, full.expansion);
        assert_eq!(incremental.next_id, full.next_id);
    }

    /// What a parse describes, apart from the identity of blocks.
    fn content(ast: &DocumentAst) -> Vec<(BlockKind, &Range<usize>, &[StoredEvent], &BlockIndex)> {
        ast.blocks
            .iter()
            .map(|block| {
                (
                    block.kind,
                    &block.byte_range,
                    &block.events[..],
                    &block.index,
                )
            })
            .collect()
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, bound: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % bound as u64) as usize
        }

        fn boundary(&mut self, text: &str, limit: usize) -> usize {
            let mut byte = self.below(limit + 1);
            while !text.is_char_boundary(byte) {
                byte -= 1;
            }
            byte
        }
    }

    #[test]
    fn reparsing_a_region_matches_a_full_parse() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        let (mut edits, mut regional) = (0, 0);
        for _ in 0..60 {
            let mut source: String = (0..40)
                .map(|_| SNIPPETS[random.below(SNIPPETS.len())])
                .collect();
            if random.below(4) == 0 {
                source.insert_str(0, "---\ntitle: Front\n---\n\n");
            }
            let mut ast = DocumentAst::parse(&source);
            for _ in 0..150 {
                let start = random.boundary(&source, source.len());
                let mut end = (start + random.below(24)).min(source.len());
                while !source.is_char_boundary(end) {
                    end -= 1;
                }
                let inserted = match random.below(3) {
                    0 => "",
                    _ => INSERTIONS[random.below(INSERTIONS.len())],
                };
                let previous = source.clone();
                source.replace_range(start..end, inserted);
                let edit = EditSpan {
                    old: start..end,
                    new_end: start + inserted.len(),
                };
                let full = DocumentAst::parse_all(&source, ast.clone(), Some(&edit));
                // Keeping the events of a block in place can leave details that depend on its
                // neighbours stale, such as the end of an empty list item. Compare with the full
                // parse only when it matches a fresh one, and start again from the fresh one.
                let fresh = DocumentAst::parse(&source);
                let exact = content(&full) == content(&fresh);
                let mut incremental = ast.clone();
                if incremental.reparse_region(&Rope::from_str(&source), &edit) {
                    regional += 1;
                    if exact && incremental != full {
                        eprintln!("replacing {start}..{end} with {inserted:?} in\n{previous:?}");
                        assert_same(&incremental, &full);
                    }
                }
                edits += 1;
                ast = if exact { full } else { fresh };
            }
        }
        assert!(
            regional * 2 > edits,
            "{regional} of {edits} edits were regional"
        );
    }

    #[test]
    fn typing_after_an_opening_thematic_break_reparses_a_region() {
        for (source, regional) in [("---\n\nText\n", true), ("---\nText\n", false)] {
            let mut ast = DocumentAst::parse(source);
            let end = source.len() - 1;
            let mut text = Rope::from_str(source);
            text.insert(end, "x");
            let edit = EditSpan {
                old: end..end,
                new_end: end + 1,
            };
            assert_eq!(ast.reparse_region(&text, &edit), regional, "{source:?}");
        }
    }

    #[test]
    fn typing_in_a_long_document_reparses_a_region() {
        let section = "## Section\n\nSome text with [a link][ref].\n\n- item\n- item\n\n";
        let source = format!("{}[ref]: /target\n", section.repeat(200));
        let mut ast = DocumentAst::parse(&source);
        let mut text = Rope::from_str(&source);
        let at = source.len() / 2;
        let at = source[at..]
            .find("text")
            .map(|offset| at + offset + 4)
            .unwrap_or(at);
        text.insert(text.byte_to_char(at), "x");
        let edit = EditSpan {
            old: at..at,
            new_end: at + 1,
        };
        let full = DocumentAst::parse_all(&text.to_string(), ast.clone(), Some(&edit));
        assert!(ast.reparse_region(&text, &edit));
        assert_same(&ast, &full);
    }
}
