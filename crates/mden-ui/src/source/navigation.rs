//! Selecting with the pointer and moving by words in the source editor.

use std::{borrow::Cow, ops::Range};

use gpui::{Context, Pixels, Point, Window};

use super::SourceEditor;
use crate::words;

/// What a drag extends the selection by, after one, two or three clicks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Character,
    Word,
    Line,
}

/// A selection following the pointer while the button is held.
#[derive(Clone, Debug)]
pub(super) struct Drag {
    unit: Unit,
    /// The word or line selected by the initial clicks, kept as the selection grows.
    origin: Range<usize>,
}

impl SourceEditor {
    /// The line containing `byte`: its start, the end of its text and the start of the next line.
    fn line_bounds(&self, byte: usize) -> (usize, Cow<'_, str>, usize) {
        let rope = self.document.rope();
        let line = rope.byte_to_line(byte.min(rope.len_bytes()));
        let start = rope.line_to_byte(line);
        let next = rope.line_to_byte((line + 1).min(rope.len_lines()));
        let text = match Cow::from(rope.line(line)) {
            Cow::Borrowed(text) => Cow::Borrowed(text.trim_end_matches(['\r', '\n'])),
            Cow::Owned(text) => Cow::Owned(text.trim_end_matches(['\r', '\n']).to_owned()),
        };
        (start, text, next)
    }

    /// The word at `byte`, or the run of spaces or the punctuation mark there.
    pub(super) fn word_range(&self, byte: usize) -> Range<usize> {
        self.unit_range(byte, Unit::Word)
    }

    fn unit_range(&self, byte: usize, unit: Unit) -> Range<usize> {
        let (start, text, next) = self.line_bounds(byte);
        match unit {
            Unit::Character => byte..byte,
            Unit::Word => {
                let word = words::word_at(&text, byte - start);
                start + word.start..start + word.end
            }
            Unit::Line => start..next,
        }
    }

    /// Places the caret, or selects a word on a double click and a line on a triple click.
    pub(super) fn press(
        &mut self,
        position: Point<Pixels>,
        clicks: usize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.close_context_menu(cx);
        let Some((byte, wrap_end)) = self.byte_at(position) else {
            return;
        };
        let unit = match clicks {
            0 | 1 => Unit::Character,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        if unit == Unit::Character {
            self.choose_position(byte, wrap_end, extend, window, cx);
            self.selecting = Some(Drag {
                unit,
                origin: self.anchor..self.anchor,
            });
            return;
        }
        let origin = self.unit_range(byte, unit);
        self.anchor = origin.start;
        self.choose(origin.end, true, window, cx);
        self.selecting = Some(Drag { unit, origin });
    }

    /// Extends the selection to the pointer by the unit of the initial clicks.
    pub(super) fn drag_to(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.selecting.clone() else {
            return;
        };
        let Some((byte, wrap_end)) = self.byte_at(position) else {
            return;
        };
        if drag.unit == Unit::Character {
            if (byte, wrap_end) != (self.caret, self.caret_at_wrap_end) {
                self.choose_position(byte, wrap_end, true, window, cx);
            }
            return;
        }
        let range = self.unit_range(byte, drag.unit);
        let (anchor, caret) = if range.start < drag.origin.start {
            (drag.origin.end, range.start)
        } else {
            (drag.origin.start, range.end.max(drag.origin.end))
        };
        if (anchor, caret) != (self.anchor, self.caret) {
            self.anchor = anchor;
            self.choose(caret, true, window, cx);
        }
    }

    /// The start of the previous word or the end of the next one, crossing line breaks.
    pub(super) fn word_boundary(&self, caret: usize, right: bool) -> usize {
        let (start, text, _) = self.line_bounds(caret);
        let offset = caret - start;
        if right {
            if offset >= text.len() {
                return self.adjacent(caret, true);
            }
            start + words::next_word_end(&text, offset)
        } else {
            if offset == 0 {
                return self.adjacent(caret, false);
            }
            start + words::previous_word_start(&text, offset)
        }
    }
}
