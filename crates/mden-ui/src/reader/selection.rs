//! Text selection in the rendered document.
//!
//! Each rendered row numbers its selectable texts in render order. A selection point names a
//! row, a text in that row and a byte offset in that text, so points compare in reading order
//! even for rows that are not on screen.

use std::{
    cell::{Cell, RefCell},
    cmp::Ordering,
    ops::Range,
    rc::Rc,
};

use gpui::{
    AnyElement, Bounds, HighlightStyle, Hsla, Pixels, Point, SharedString, TextAlign, TextLayout,
    Window, canvas, prelude::*,
};

use super::position;
use crate::words;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TextPoint {
    pub row: usize,
    pub fragment: usize,
    pub offset: usize,
}

impl TextPoint {
    const START: Self = Self {
        row: 0,
        fragment: 0,
        offset: 0,
    };
    const END: Self = Self {
        row: usize::MAX,
        fragment: usize::MAX,
        offset: usize::MAX,
    };

    fn key(self) -> (usize, usize) {
        (self.row, self.fragment)
    }
}

/// How a selected text joins the previous one in the same row when copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Joiner {
    Line,
    Cell,
}

/// The document revision and the disclosure revision the selection refers to.
pub(crate) type Revision = (u64, u64);

pub(crate) type Links = Rc<[(Range<usize>, SharedString)]>;

/// Displayed ranges copied as other text, such as formulas copied as their source.
pub(crate) type Replacements<'a> = &'a [(Range<usize>, SharedString)];

/// A selectable text painted in the last frame.
pub(super) struct Hit {
    key: (usize, usize),
    bounds: Bounds<Pixels>,
    layout: TextLayout,
    align: TextAlign,
    text: SharedString,
    links: Links,
}

impl Hit {
    fn index_for_position(&self, position: Point<Pixels>) -> Result<usize, usize> {
        position::index_for_position(&self.layout, position, self.align)
    }
}

/// What a drag extends the selection by, after one, two or three clicks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Unit {
    #[default]
    Character,
    Word,
    Line,
}

#[derive(Default)]
pub(crate) struct Selection {
    anchor: TextPoint,
    head: TextPoint,
    revision: Revision,
    /// Set while the button that started the selection is held.
    selecting: Option<Unit>,
    /// The word or line selected by the initial clicks, kept as the selection grows.
    origin: (TextPoint, TextPoint),
    hits: Rc<RefCell<Vec<Hit>>>,
}

impl Selection {
    /// The ordered, non-empty selection, while it still describes the displayed document.
    pub fn range(&self, revision: Revision) -> Option<(TextPoint, TextPoint)> {
        (self.revision == revision && self.anchor != self.head)
            .then(|| order(self.anchor, self.head))
    }

    pub fn selects_all(&self, revision: Revision) -> bool {
        self.revision == revision
            && order(self.anchor, self.head) == (TextPoint::START, TextPoint::END)
    }

    pub fn select_all(&mut self, revision: Revision) {
        self.anchor = TextPoint::START;
        self.head = TextPoint::END;
        self.revision = revision;
        self.selecting = None;
    }

    pub fn is_selecting(&self) -> bool {
        self.selecting.is_some()
    }

    pub fn stop_selecting(&mut self) {
        self.selecting = None;
    }

    /// Starts a selection under the pointer. Two clicks select a word and three a line.
    pub fn press(
        &mut self,
        position: Point<Pixels>,
        clicks: usize,
        extend: bool,
        revision: Revision,
    ) {
        let hits = self.hits.borrow();
        let Some((hit, offset)) = locate(&hits, position) else {
            drop(hits);
            self.anchor = TextPoint::START;
            self.head = TextPoint::START;
            self.selecting = None;
            return;
        };
        let hit = &hits[hit];
        let point = |offset| TextPoint {
            row: hit.key.0,
            fragment: hit.key.1,
            offset,
        };
        let unit = match clicks {
            0 | 1 => Unit::Character,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        let range = unit_range(&hit.text, offset, unit);
        if unit == Unit::Character && (!extend || self.revision != revision) {
            self.anchor = point(offset);
        } else if unit != Unit::Character {
            self.anchor = point(range.start);
        }
        self.head = point(range.end);
        self.origin = (point(range.start), point(range.end));
        self.selecting = Some(unit);
        self.revision = revision;
    }

    /// Moves the end of a selection that follows the pointer. Returns whether it changed.
    pub fn drag(&mut self, position: Point<Pixels>) -> bool {
        let Some(unit) = self.selecting else {
            return false;
        };
        let hits = self.hits.borrow();
        let Some((hit, offset)) = locate(&hits, position) else {
            return false;
        };
        let hit = &hits[hit];
        let point = |offset| TextPoint {
            row: hit.key.0,
            fragment: hit.key.1,
            offset,
        };
        let range = unit_range(&hit.text, offset, unit);
        let (start, end) = (point(range.start), point(range.end));
        drop(hits);
        let (anchor, head) = if unit == Unit::Character {
            (self.anchor, end)
        } else if start < self.origin.0 {
            (self.origin.1, start)
        } else {
            (self.origin.0, end.max(self.origin.1))
        };
        let changed = (anchor, head) != (self.anchor, self.head);
        self.anchor = anchor;
        self.head = head;
        changed
    }

    /// The destination of the link under the pointer.
    pub fn link_at(&self, position: Point<Pixels>) -> Option<SharedString> {
        let hits = self.hits.borrow();
        let hit = hits.iter().find(|hit| hit.bounds.contains(&position))?;
        let index = hit.index_for_position(position).ok()?;
        hit.links
            .iter()
            .find(|(range, _)| range.contains(&index))
            .map(|(_, destination)| destination.clone())
    }

    /// A point on the painted text containing `needle`, `offset` bytes into it.
    #[cfg(test)]
    pub(crate) fn text_point(&self, needle: &str, offset: usize) -> Option<Point<Pixels>> {
        let hits = self.hits.borrow();
        let hit = hits.iter().find(|hit| hit.text.contains(needle))?;
        let index = hit.text.find(needle)? + offset;
        let position = position::position_for_index(&hit.layout, index, hit.align)?;
        Some(gpui::point(
            position.x + gpui::px(1.),
            position.y + hit.layout.line_height() / 2.,
        ))
    }

    /// Forgets the texts painted in the previous frame.
    pub(super) fn begin_frame(&self) {
        self.hits.borrow_mut().clear();
    }

    pub(super) fn hits(&self) -> Rc<RefCell<Vec<Hit>>> {
        self.hits.clone()
    }
}

fn order(a: TextPoint, b: TextPoint) -> (TextPoint, TextPoint) {
    if a <= b { (a, b) } else { (b, a) }
}

/// The text and offset under `position`, or the nearest one in reading order.
fn locate(hits: &[Hit], position: Point<Pixels>) -> Option<(usize, usize)> {
    let distance = |bounds: &Bounds<Pixels>| {
        if position.x < bounds.left() {
            bounds.left() - position.x
        } else if position.x > bounds.right() {
            position.x - bounds.right()
        } else {
            Pixels::ZERO
        }
    };
    let beside = hits
        .iter()
        .enumerate()
        .filter(|(_, hit)| hit.bounds.top() <= position.y && position.y < hit.bounds.bottom())
        .min_by(|(_, a), (_, b)| {
            distance(&a.bounds)
                .partial_cmp(&distance(&b.bounds))
                .unwrap_or(Ordering::Equal)
        });
    if let Some((index, hit)) = beside {
        let offset = match hit.index_for_position(position) {
            Ok(offset) | Err(offset) => offset,
        };
        return Some((index, hit.text.floor_char_boundary(offset)));
    }
    if let Some((index, _)) = hits
        .iter()
        .enumerate()
        .filter(|(_, hit)| hit.bounds.top() > position.y)
        .min_by_key(|(_, hit)| hit.key)
    {
        return Some((index, 0));
    }
    hits.iter()
        .enumerate()
        .max_by_key(|(_, hit)| hit.key)
        .map(|(index, hit)| (index, hit.text.len()))
}

fn unit_range(text: &str, offset: usize, unit: Unit) -> Range<usize> {
    match unit {
        Unit::Character => offset..offset,
        Unit::Word => words::word_at(text, offset),
        Unit::Line => line_range(text, offset),
    }
}

fn line_range(text: &str, offset: usize) -> Range<usize> {
    let offset = text.floor_char_boundary(offset.min(text.len()));
    let start = text[..offset].rfind('\n').map_or(0, |index| index + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |index| offset + index);
    start..end
}

/// The part of the text `key` inside the selection from `start` to `end`.
fn selected_range(
    key: (usize, usize),
    (start, end): (TextPoint, TextPoint),
    text: &str,
) -> Option<Range<usize>> {
    if key < start.key() || key > end.key() {
        return None;
    }
    let snap = |offset: usize| text.floor_char_boundary(offset.min(text.len()));
    let from = if key == start.key() {
        snap(start.offset)
    } else {
        0
    };
    let to = if key == end.key() {
        snap(end.offset)
    } else {
        text.len()
    };
    (from < to).then_some(from..to)
}

/// Adds the selection background to sorted, disjoint highlights.
fn with_selection(
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    selected: Option<Range<usize>>,
    background: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    match selected {
        Some(selected) => with_backgrounds(highlights, &[(selected, background)]),
        None => highlights,
    }
}

/// Adds sorted, disjoint backgrounds to sorted, disjoint highlights, keeping them so.
pub(super) fn with_backgrounds(
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    backgrounds: &[(Range<usize>, Hsla)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut bounds: Vec<usize> = highlights
        .iter()
        .map(|(range, _)| range)
        .chain(backgrounds.iter().map(|(range, _)| range))
        .flat_map(|range| [range.start, range.end])
        .collect();
    bounds.sort_unstable();
    bounds.dedup();
    let mut merged = Vec::new();
    let (mut next, mut background) = (0, 0);
    for pair in bounds.windows(2) {
        let range = pair[0]..pair[1];
        while highlights
            .get(next)
            .is_some_and(|(highlight, _)| highlight.end <= range.start)
        {
            next += 1;
        }
        while backgrounds
            .get(background)
            .is_some_and(|(covered, _)| covered.end <= range.start)
        {
            background += 1;
        }
        let style = highlights
            .get(next)
            .filter(|(highlight, _)| highlight.start <= range.start)
            .map(|(_, style)| *style);
        let color = backgrounds
            .get(background)
            .filter(|(covered, _)| covered.start <= range.start)
            .map(|(_, color)| *color);
        let style = match (style, color) {
            (style, Some(color)) => HighlightStyle {
                background_color: Some(color),
                ..style.unwrap_or_default()
            },
            (Some(style), None) => style,
            (None, None) => continue,
        };
        merged.push((range, style));
    }
    merged
}

enum Sink {
    Paint(Rc<RefCell<Vec<Hit>>>),
    Collect(RefCell<Vec<(String, Joiner)>>),
}

/// Numbers the selectable texts of one row as it renders.
pub(super) struct Fragments {
    row: usize,
    next: Cell<usize>,
    range: Option<(TextPoint, TextPoint)>,
    background: Hsla,
    sink: Sink,
}

pub(super) struct Slot {
    key: (usize, usize),
    selected: Option<Range<usize>>,
}

impl Slot {
    pub fn is_selected(&self) -> bool {
        self.selected.is_some()
    }
}

/// The selected part of `text`, with the replacements it touches.
fn copied(text: &str, selected: Range<usize>, replacements: Replacements) -> String {
    let mut copied = String::new();
    let mut offset = selected.start;
    for (range, replacement) in replacements {
        if range.end <= offset || range.start >= selected.end {
            continue;
        }
        copied.push_str(&text[offset..range.start.max(offset)]);
        copied.push_str(replacement);
        offset = range.end;
    }
    if offset < selected.end {
        copied.push_str(&text[offset..selected.end]);
    }
    copied
}

impl Fragments {
    /// Paints a row of the reader and records where its texts are.
    pub fn painting(
        row: usize,
        range: Option<(TextPoint, TextPoint)>,
        background: Hsla,
        hits: Rc<RefCell<Vec<Hit>>>,
    ) -> Rc<Self> {
        Rc::new(Self {
            row,
            next: Cell::new(0),
            range,
            background,
            sink: Sink::Paint(hits),
        })
    }

    /// Renders a row only to read its selected texts.
    pub fn collecting(row: usize, range: (TextPoint, TextPoint)) -> Rc<Self> {
        Rc::new(Self {
            row,
            next: Cell::new(0),
            range: Some(range),
            background: Hsla::default(),
            sink: Sink::Collect(RefCell::default()),
        })
    }

    pub fn slot(&self, text: &str, joiner: Joiner) -> Slot {
        self.replacing_slot(text, joiner, &[])
    }

    /// A slot whose `replacements` are copied whole as soon as the selection touches them.
    pub fn replacing_slot(&self, text: &str, joiner: Joiner, replacements: Replacements) -> Slot {
        let fragment = self.next.get();
        self.next.set(fragment + 1);
        let key = (self.row, fragment);
        let selected = self
            .range
            .and_then(|range| selected_range(key, range, text));
        if let (Sink::Collect(texts), Some(selected)) = (&self.sink, &selected) {
            texts
                .borrow_mut()
                .push((copied(text, selected.clone(), replacements), joiner));
        }
        Slot { key, selected }
    }

    pub fn highlights(
        &self,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        slot: &Slot,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        with_selection(highlights, slot.selected.clone(), self.background)
    }

    /// An overlay recording the painted text for pointer hits.
    pub fn hit_area(
        &self,
        slot: &Slot,
        layout: TextLayout,
        text: SharedString,
        links: Links,
    ) -> Option<AnyElement> {
        let Sink::Paint(hits) = &self.sink else {
            return None;
        };
        let hits = hits.clone();
        let key = slot.key;
        Some(
            canvas(
                |_, window: &mut Window, _| window.text_style().text_align,
                move |bounds, align, _, _| {
                    hits.borrow_mut().push(Hit {
                        key,
                        bounds,
                        layout: layout.clone(),
                        align,
                        text: text.clone(),
                        links: links.clone(),
                    });
                },
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }

    pub fn take(&self) -> Vec<(String, Joiner)> {
        match &self.sink {
            Sink::Collect(texts) => texts.take(),
            Sink::Paint(_) => Vec::new(),
        }
    }
}

/// Joins the selected texts of consecutive rows.
pub(super) fn join(rows: Vec<Vec<(String, Joiner)>>) -> String {
    let mut copied = String::new();
    for row in rows.into_iter().filter(|row| !row.is_empty()) {
        if !copied.is_empty() {
            copied.push_str("\n\n");
        }
        for (index, (text, joiner)) in row.into_iter().enumerate() {
            if index > 0 {
                copied.push(match joiner {
                    Joiner::Line => '\n',
                    Joiner::Cell => '\t',
                });
            }
            copied.push_str(&text);
        }
    }
    copied
}

#[cfg(test)]
mod tests {
    use gpui::{FontWeight, hsla};

    use super::*;

    fn point(row: usize, fragment: usize, offset: usize) -> TextPoint {
        TextPoint {
            row,
            fragment,
            offset,
        }
    }

    #[test]
    fn selects_the_parts_of_texts_between_the_ends_in_reading_order() {
        let range = order(point(2, 1, 3), point(1, 0, 2));
        assert_eq!(selected_range((0, 4), range, "before"), None);
        assert_eq!(selected_range((1, 0), range, "Hello"), Some(2..5));
        assert_eq!(selected_range((1, 7), range, "middle"), Some(0..6));
        assert_eq!(selected_range((2, 1), range, "end text"), Some(0..3));
        assert_eq!(selected_range((2, 2), range, "after"), None);
        let all = (TextPoint::START, TextPoint::END);
        assert_eq!(selected_range((9, 9), all, "é"), Some(0..2));
        // Offsets inside a character snap to its start.
        assert_eq!(
            selected_range((1, 0), (point(1, 0, 1), point(1, 0, 9)), "éa"),
            Some(0..3)
        );
    }

    #[test]
    fn layers_the_selection_over_existing_styles() {
        let bold = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let background = hsla(0.5, 0.5, 0.5, 1.);
        let merged = with_selection(vec![(2..6, bold), (8..10, bold)], Some(4..9), background);
        let ranges: Vec<_> = merged
            .iter()
            .map(|(range, style)| {
                (
                    range.clone(),
                    style.font_weight.is_some(),
                    style.background_color.is_some(),
                )
            })
            .collect();
        assert_eq!(
            ranges,
            [
                (2..4, true, false),
                (4..6, true, true),
                (6..8, false, true),
                (8..9, true, true),
                (9..10, true, false),
            ]
        );
        assert_eq!(
            with_selection(vec![(1..2, bold)], None, background).len(),
            1
        );
    }

    /// Adding them one after the other froze the reader on a long code block.
    #[test]
    fn many_backgrounds_are_added_at_once() {
        let background = hsla(0.5, 0.5, 0.5, 1.);
        let highlights: Vec<_> = (0..40_000)
            .map(|index| (index * 5..index * 5 + 4, HighlightStyle::default()))
            .collect();
        let backgrounds: Vec<_> = (0..20_000)
            .map(|index| (index * 10 + 1..index * 10 + 2, background))
            .collect();
        let started = std::time::Instant::now();
        let merged = with_backgrounds(highlights, &backgrounds);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(merged.len(), 80_000);
        let covered = merged
            .iter()
            .filter(|(_, style)| style.background_color.is_some());
        assert!(
            covered
                .map(|(range, _)| range)
                .eq(backgrounds.iter().map(|(range, _)| range))
        );
    }

    #[test]
    fn copies_rows_as_paragraphs_and_cells_with_tabs() {
        let copied = join(vec![
            vec![("Title".into(), Joiner::Line)],
            Vec::new(),
            vec![
                ("A".into(), Joiner::Line),
                ("B".into(), Joiner::Cell),
                ("1".into(), Joiner::Line),
                ("2".into(), Joiner::Cell),
            ],
        ]);
        assert_eq!(copied, "Title\n\nA\tB\n1\t2");
    }

    #[test]
    fn copies_a_touched_formula_as_its_whole_source() {
        let text = "a \u{202f}\u{202f} b";
        let formula = 2..2 + 2 * '\u{202f}'.len_utf8();
        let replacements = [(formula.clone(), SharedString::from("$x$"))];
        assert_eq!(copied(text, 0..text.len(), &replacements), "a $x$ b");
        assert_eq!(
            copied(text, formula.start + 3..text.len(), &replacements),
            "$x$ b"
        );
        assert_eq!(copied(text, 0..1, &replacements), "a");
        assert_eq!(copied(text, formula.end..text.len(), &replacements), " b");
    }

    #[test]
    fn double_and_triple_clicks_select_words_and_lines() {
        let text = "Bonjour le monde\nseconde ligne";
        assert_eq!(&text[unit_range(text, 9, Unit::Word)], "le");
        assert_eq!(&text[unit_range(text, text.len(), Unit::Word)], "ligne");
        assert_eq!(&text[line_range(text, 3)], "Bonjour le monde");
        assert_eq!(&text[line_range(text, 20)], "seconde ligne");
    }
}
