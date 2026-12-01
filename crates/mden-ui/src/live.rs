use std::{ops::Range, rc::Rc};

use gpui::{ListAlignment, ListOffset, ListState, Pixels, px};
use mden_core::Document;

use crate::syntax::Syntax;

#[derive(Clone, Copy)]
pub enum Content {
    Block(usize),
    Frontmatter,
    Source,
}

pub struct Row {
    pub lines: Range<usize>,
    pub content: Content,
}

pub struct LivePreview {
    pub list: ListState,
    pub syntax: Rc<Syntax>,
    pub rows: Vec<Row>,
    pub active: usize,
    pub editing: bool,
    pub height: Option<Pixels>,
    pub scroll: Pixels,
}

impl LivePreview {
    pub fn new(document: &Document, syntax: Rc<Syntax>, line: usize) -> Self {
        let mut rows = Vec::new();
        rebuild_rows(document, &mut rows);
        let active = row_at(&rows, line);
        let list = ListState::new(rows.len(), ListAlignment::Top, px(280.));
        list.scroll_to(ListOffset {
            item_ix: active,
            offset_in_item: px(0.),
        });
        Self {
            list,
            syntax,
            rows,
            active,
            editing: document.rope().len_bytes() == 0,
            height: None,
            scroll: px(0.),
        }
    }

    pub fn refresh(&mut self, document: &Document) {
        let top = self.list.logical_scroll_top();
        let top_line = self.top_line();
        rebuild_rows(document, &mut self.rows);
        if self.rows.len() != self.list.item_count() {
            self.list.reset(self.rows.len());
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

    pub fn show_line(&mut self, line: usize) {
        let row = row_at(&self.rows, line);
        let bounds = self.list.bounds_for_item(row);
        if row != self.active || !self.editing {
            self.active = row;
            // The first row has extra top padding. The editor occupies only the content area.
            self.height =
                bounds.map(|bounds| bounds.size.height - px(if row == 0 { 40. } else { 16. }));
            self.scroll = px(0.);
        }
        self.editing = true;
        if bounds.is_none_or(|bounds| {
            let viewport = self.list.viewport_bounds();
            bounds.bottom() <= viewport.top() || bounds.top() >= viewport.bottom()
        }) {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        }
    }
}

fn row_at(rows: &[Row], line: usize) -> usize {
    rows.partition_point(|row| row.lines.start <= line)
        .saturating_sub(1)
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
            });
        }
        next = lines.end;
        rows.push(Row { lines, content });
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
        });
    }
}
