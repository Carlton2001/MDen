use std::ops::Range;

use gpui::{Bounds, ListAlignment, ListOffset, ListState, Pixels, Point, Rems, px, rems};
use mden_core::{BlockId, Document};

use crate::{
    dimensions::LIST_OVERDRAW, reader::COLUMN_PADDING, scrollbar::LIST_ROW_HINT,
    source::LINE_HEIGHT,
};

pub(crate) const ROW_PADDING: Rems = rems(0.5);
pub(crate) const FIRST_ROW_TOP_PADDING: Rems = rems(2.);

#[derive(Clone, Copy)]
pub enum Content {
    Block(usize),
    Frontmatter,
    Source,
}

/// Where a new block can be inserted between two rendered blocks, in window coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// The line before which the new block is inserted.
    pub line: usize,
    /// The vertical center of the space between the blocks.
    pub y: Pixels,
    /// The horizontal extent of the reading column.
    pub left: Pixels,
    pub right: Pixels,
}

/// How many inserted rows go without an estimated height, which would also replace the measures of
/// the others. The caret follows a longer insertion out of view anyway.
const MAX_UNSIZED_ROWS: usize = 64;

/// How far from the center of a gap the pointer reveals its insertion control.
const GAP_REACH: Rems = rems(0.75);

pub struct Row {
    pub lines: Range<usize>,
    pub content: Content,
    /// The block shown, whose identity edits elsewhere preserve.
    block: Option<BlockId>,
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
pub(crate) struct PreviewPosition {
    line: usize,
    offset: f32,
    editing: bool,
}

pub struct LivePreview {
    pub list: ListState,
    pub rows: Vec<Row>,
    pub active: usize,
    pub editing: bool,
    pub full_width: bool,
    pub height: Option<Pixels>,
    /// The active row's height and line count when editing began.
    entry: Option<(Pixels, usize)>,
    pub scroll: Pixels,
    rem_size: Pixels,
}

impl LivePreview {
    pub fn new(document: &Document, line: usize, rem_size: Pixels) -> Self {
        let mut rows = Vec::new();
        rebuild_rows(document, &mut rows);
        let active = row_at(&rows, line);
        let list = ListState::new(
            rows.len(),
            ListAlignment::Top,
            LIST_OVERDRAW.to_pixels(rem_size),
        )
        .with_uniform_item_height(LIST_ROW_HINT.to_pixels(rem_size));
        list.scroll_to(ListOffset {
            item_ix: active,
            offset_in_item: Pixels::ZERO,
        });
        Self {
            list,
            rows,
            active,
            editing: document.rope().len_bytes() == 0,
            full_width: false,
            height: None,
            entry: None,
            scroll: Pixels::ZERO,
            rem_size,
        }
    }

    pub fn refresh(&mut self, document: &Document) {
        let top = self.list.logical_scroll_top();
        let top_line = self.top_line();
        let mut previous = Vec::new();
        std::mem::swap(&mut previous, &mut self.rows);
        rebuild_rows(document, &mut self.rows);
        self.active = self.active.min(self.rows.len() - 1);
        if self.rows.len() == previous.len() {
            return;
        }
        // The other rows keep their measures, so that the view stays in place.
        let (old, new) = changed_rows(&previous, &self.rows);
        let inserted = new.len();
        let top_changed = old.contains(&top.item_ix);
        self.list.splice(old, inserted);
        if inserted > MAX_UNSIZED_ROWS {
            self.list
                .clone()
                .with_uniform_item_height(LIST_ROW_HINT.to_pixels(self.rem_size));
        }
        if top_changed {
            self.list.scroll_to(ListOffset {
                item_ix: row_at(&self.rows, top_line),
                offset_in_item: top.offset_in_item,
            });
        }
    }

    pub fn top_line(&self) -> usize {
        let index = self.list.logical_scroll_top().item_ix;
        self.rows[index.min(self.rows.len() - 1)].lines.start
    }

    pub fn position(&self) -> PreviewPosition {
        PreviewPosition {
            line: self.top_line(),
            offset: f32::from(self.list.logical_scroll_top().offset_in_item),
            editing: self.editing,
        }
    }

    pub fn restore_position(&mut self, position: PreviewPosition) {
        self.list.scroll_to(ListOffset {
            item_ix: row_at(&self.rows, position.line),
            offset_in_item: px(if position.offset.is_finite() {
                position.offset.max(0.)
            } else {
                0.
            }),
        });
        self.editing = position.editing;
    }

    /// Shows the reloaded `document` from the line `top`, still editing the block at
    /// `caret_line` when one was edited.
    pub fn reload(&mut self, document: &Document, top: usize, caret_line: usize) {
        let position = PreviewPosition {
            line: top,
            ..self.position()
        };
        self.refresh(document);
        self.reset_height();
        if position.editing {
            self.show_line(caret_line);
        }
        self.restore_position(position);
        self.editing |= document.rope().len_bytes() == 0;
    }

    pub fn show_line(&mut self, line: usize) {
        let row = row_at(&self.rows, line);
        let bounds = self.list.bounds_for_item(row);
        if row != self.active || !self.editing {
            self.active = row;
            // The first row has extra top padding. The editor occupies only the content area.
            let top = if row == 0 {
                FIRST_ROW_TOP_PADDING
            } else {
                ROW_PADDING
            };
            self.height = bounds
                .map(|bounds| bounds.size.height - (top + ROW_PADDING).to_pixels(self.rem_size));
            self.entry = self
                .height
                .map(|height| (height, self.rows[row].lines.len()));
            self.scroll = Pixels::ZERO;
        } else if let (Some(_), Some((height, lines))) = (self.height, self.entry) {
            // Opening a block keeps its rendered height. Lines added while editing extend it.
            let added = self.rows[row].lines.len().saturating_sub(lines);
            self.height = Some(height + LINE_HEIGHT.to_pixels(self.rem_size) * added as f32);
        }
        self.editing = true;
        let extent = bounds
            .map(|bounds| (bounds.top(), bounds.bottom()))
            .or_else(|| {
                // The list has not measured a row that was just inserted: it follows the one above.
                let top = self.list.logical_scroll_top().item_ix;
                let above = (top..row)
                    .rev()
                    .find_map(|above| self.list.bounds_for_item(above))?;
                Some((above.bottom(), above.bottom()))
            });
        if extent.is_none_or(|(top, bottom)| {
            let viewport = self.list.viewport_bounds();
            bottom <= viewport.top() || top >= viewport.bottom()
        }) {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: Pixels::ZERO,
            });
        }
    }

    /// Measure the active row again on the next frame.
    pub fn reset_height(&mut self) {
        self.height = None;
        self.entry = None;
    }

    /// Size a row that was just inserted, which the list has not measured yet, to its lines.
    pub fn size_new_row(&mut self) {
        let lines = self.rows[self.active].lines.len();
        let height = LINE_HEIGHT.to_pixels(self.rem_size) * lines as f32;
        self.height = Some(height);
        self.entry = Some((height, lines));
    }

    pub fn set_rem_size(&mut self, rem_size: Pixels) {
        if self.rem_size != rem_size {
            self.scroll *= rem_size / self.rem_size;
            self.rem_size = rem_size;
            self.height = None;
            self.entry = None;
            self.list.remeasure();
        }
    }
}

impl LivePreview {
    /// The space between blocks, or before the first and after the last, under the pointer.
    pub fn gap_at(&self, pointer: Point<Pixels>, column_width: Option<Pixels>) -> Option<Gap> {
        let viewport = self.list.viewport_bounds();
        if !viewport.contains(&pointer) {
            return None;
        }
        let rem_size = self.rem_size;
        let padding = ROW_PADDING.to_pixels(rem_size);
        let reach = GAP_REACH.to_pixels(rem_size);
        let is_block = |row: &Row| matches!(row.content, Content::Block(_) | Content::Frontmatter);
        let first = self.rows.iter().position(is_block)?;
        let last = self.rows.iter().rposition(is_block)?;
        let gap = |line, y, bounds: Bounds<Pixels>| {
            let width =
                column_width.map_or(bounds.size.width, |width| width.min(bounds.size.width));
            let left = bounds.left() + (bounds.size.width - width) / 2.;
            Gap {
                line,
                y,
                left,
                right: left + width,
            }
        };
        let start = self.list.logical_scroll_top().item_ix.saturating_sub(1);
        let mut previous: Option<(usize, Bounds<Pixels>)> = None;
        for index in start..self.rows.len() {
            if !is_block(&self.rows[index]) {
                continue;
            }
            // Collapsed sections leave rows without height.
            let Some(bounds) = self
                .list
                .bounds_for_item(index)
                .filter(|bounds| bounds.size.height > px(1.))
            else {
                continue;
            };
            let top_padding = if index == 0 {
                FIRST_ROW_TOP_PADDING.to_pixels(rem_size)
            } else {
                padding
            };
            let text_top = bounds.top() + top_padding;
            let candidate = if let Some((before, above)) = previous {
                let text_bottom = above.bottom() - padding;
                Some((
                    self.rows[before].lines.end,
                    (text_bottom + text_top) / 2.,
                    ((text_top - text_bottom) / 2.).max(reach),
                ))
            } else if index == first {
                Some((
                    self.rows[index].lines.start,
                    (bounds.top() + text_top) / 2.,
                    (top_padding / 2.).max(reach),
                ))
            } else {
                None
            };
            if let Some((line, y, half)) = candidate
                && (pointer.y - y).abs() <= half
            {
                return Some(gap(line, y, bounds));
            }
            if bounds.top() > viewport.bottom() {
                return None;
            }
            previous = Some((index, bounds));
        }
        let (index, bounds) = previous.filter(|(index, _)| *index == last)?;
        let text_bottom = bounds.bottom() - padding;
        (pointer.y >= text_bottom && pointer.y <= bounds.bottom() + reach * 2.)
            .then(|| gap(self.rows[index].lines.end, bounds.bottom(), bounds))
    }

    /// Whether `pointer` is in the viewport but outside the content of every rendered row: in the
    /// margins beside the column, the padding between blocks, or below the document.
    pub fn outside_flow(&self, pointer: Point<Pixels>, column_width: Option<Pixels>) -> bool {
        let viewport = self.list.viewport_bounds();
        if !viewport.contains(&pointer) {
            return false;
        }
        let rem_size = self.rem_size;
        let padding = ROW_PADDING.to_pixels(rem_size);
        let side = COLUMN_PADDING.to_pixels(rem_size);
        let start = self.list.logical_scroll_top().item_ix.saturating_sub(1);
        for index in start..self.rows.len() {
            let Some(bounds) = self.list.bounds_for_item(index) else {
                continue;
            };
            if bounds.top() > viewport.bottom() {
                break;
            }
            let width =
                column_width.map_or(bounds.size.width, |width| width.min(bounds.size.width));
            let left = bounds.left() + (bounds.size.width - width) / 2. + side;
            let right = left + width - side * 2.;
            let top = bounds.top()
                + if index == 0 {
                    FIRST_ROW_TOP_PADDING.to_pixels(rem_size)
                } else {
                    padding
                };
            let bottom = bounds.bottom() - padding;
            if pointer.x >= left && pointer.x < right && pointer.y >= top && pointer.y < bottom {
                return false;
            }
        }
        true
    }
}

fn row_at(rows: &[Row], line: usize) -> usize {
    rows.partition_point(|row| row.lines.start <= line)
        .saturating_sub(1)
}

/// The rows that differ before and after an edit, between those it left alike.
fn changed_rows(old: &[Row], new: &[Row]) -> (Range<usize>, Range<usize>) {
    let alike = |a: &Row, b: &Row| a.lines.len() == b.lines.len() && a.block == b.block;
    let start = old.iter().zip(new).take_while(|(a, b)| alike(a, b)).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| alike(a, b))
        .count();
    (start..old.len() - end, start..new.len() - end)
}

fn rebuild_rows(document: &Document, rows: &mut Vec<Row>) {
    let ast = document.ast();
    let rope = document.rope();
    rows.clear();
    rows.reserve(ast.blocks.len());
    let mut next = 0;
    let mut push = |lines: Range<usize>, content| {
        for line in next..lines.start {
            rows.push(Row {
                lines: line..line + 1,
                content: Content::Source,
                block: None,
            });
        }
        next = lines.end;
        let block = match content {
            Content::Block(index) => Some(ast.blocks[index].id),
            Content::Frontmatter | Content::Source => None,
        };
        rows.push(Row {
            lines,
            content,
            block,
        });
    };
    if let Some(frontmatter) = &ast.frontmatter {
        let first = rope.byte_to_line(frontmatter.byte_range.start);
        let last = rope.byte_to_line(frontmatter.byte_range.end.saturating_sub(1));
        push(first..last + 1, Content::Frontmatter);
    }
    for (index, block) in ast.blocks.iter().enumerate() {
        push(block.line_range.clone(), Content::Block(index));
    }
    for line in next..rope.len_lines() {
        rows.push(Row {
            lines: line..line + 1,
            content: Content::Source,
            block: None,
        });
    }
}
