//! Adding blocks in Visual Editing between the rendered blocks.

use std::ops::Range;

use gpui::{
    Anchor, AnyElement, Context, Pixels, Point, Window, anchored, deferred, div, point, prelude::*,
    px, rems, rgb,
};

use mden_core::Document;

use super::SourceEditor;
use crate::{
    i18n::{I18n, Message},
    icons::Icon,
    live::Gap,
    reader::{COLUMN_PADDING, READING_COLUMN_WIDTH},
};

/// The add-block button fits inside the column's left padding.
const BUTTON_SIZE: gpui::Rems = rems(1.25);
const BUTTON_LEFT: gpui::Rems = rems(0.125);

/// An empty paragraph opened by the add-block button, removed if it is left empty.
pub(super) struct NewBlock {
    line: usize,
    revision: u64,
    inserted: Range<usize>,
    /// The insertion ended the document's last line, which had no line break.
    terminated: bool,
}

/// Lines removed with an empty new block.
struct Removed {
    start_line: usize,
    lines: usize,
}

fn blank(document: &Document, line: usize) -> bool {
    document
        .rope()
        .get_line(line)
        .is_some_and(|text| text.chars().all(char::is_whitespace))
}

impl SourceEditor {
    /// Open an empty paragraph for editing before `line`, separated from the surrounding blocks
    /// by blank lines.
    pub fn insert_block(
        &mut self,
        revision: u64,
        mut line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.revision() != revision {
            return;
        }
        if let Some(removed) = self.release_new_block(None)
            && removed.start_line < line
        {
            line = line.saturating_sub(removed.lines);
        }
        let rope = self.document.rope();
        let len = rope.len_bytes();
        let line = line.min(rope.len_lines());
        let position = rope.line_to_byte(line);
        let mut text = String::new();
        let terminated = position == len && len > 0 && !matches!(rope.byte(len - 1), b'\n' | b'\r');
        if terminated {
            text.push('\n');
        }
        if line > 0 && !blank(&self.document, line - 1) {
            text.push('\n');
        }
        let caret = text.len();
        if position < len {
            text.push('\n');
            if !blank(&self.document, line) {
                text.push('\n');
            }
        }
        window.focus(&self.focus, cx);
        let inserted = self.replace(position..position, &text, window, cx);
        let caret = inserted.start + self.document.line_ending().normalize(&text[..caret]).len();
        self.choose(caret, false, window, cx);
        if let Some(live) = &mut self.live {
            live.size_new_row();
        }
        self.new_block = Some(NewBlock {
            line: self.position().0,
            revision: self.document.revision(),
            inserted,
            terminated,
        });
    }

    /// Remove the new block if it is still empty, unless the caret stays on line `keep`.
    fn release_new_block(&mut self, keep: Option<usize>) -> Option<Removed> {
        let block = self.new_block.take()?;
        if keep == Some(block.line) {
            self.new_block = Some(block);
            return None;
        }
        if !blank(&self.document, block.line) {
            return None;
        }
        let lines_before = self.document.rope().len_lines();
        let range = if self.document.retract(block.revision) {
            block.inserted
        } else {
            // The block was edited and emptied again: remove its line and one blank neighbour.
            let line = block.line;
            let rope = self.document.rope();
            let last = rope.len_lines();
            let byte = |line: usize| rope.line_to_byte(line.min(last));
            let range = if line + 1 < last && blank(&self.document, line + 1) {
                byte(line)..byte(line + 2)
            } else if line > 0 && blank(&self.document, line - 1) {
                let mut start = byte(line - 1);
                if block.terminated && line + 1 == last && line >= 2 {
                    // Restore the missing final line break.
                    let previous = rope.line(line - 2);
                    let content = previous.to_string();
                    start -= content.len() - content.trim_end_matches(['\r', '\n']).len();
                }
                start..byte(line + 1)
            } else {
                byte(line)..byte(line + 1)
            };
            if self.document.apply_edit(range.clone(), "").is_err() {
                return None;
            }
            range
        };
        let start_line = self.document.rope().byte_to_line(range.start);
        let shift = |byte: usize| {
            if byte >= range.end {
                byte - range.len()
            } else {
                byte.min(range.start)
            }
        };
        self.caret = shift(self.caret);
        self.anchor = shift(self.anchor);
        self.marked = None;
        self.completion.reset();
        self.layout = None;
        self.refresh_live();
        Some(Removed {
            start_line,
            lines: lines_before - self.document.rope().len_lines(),
        })
    }

    /// Keep the caret's block unless it is an empty new block the caret has left.
    pub(super) fn keep_new_block_at_caret(&mut self) {
        if self.new_block.is_some() {
            self.release_new_block(Some(self.position().0));
        }
    }

    pub(super) fn on_empty_new_block(&self) -> bool {
        self.caret == self.anchor
            && self.new_block.as_ref().is_some_and(|block| {
                block.line == self.position().0 && blank(&self.document, block.line)
            })
    }

    /// Leave the block being edited, removing an empty new block.
    pub(super) fn close_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_new_block(None);
        if let Some(live) = &mut self.live {
            live.editing = false;
        }
        self.layout = None;
        self.marked = None;
        self.selecting = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    pub(super) fn forget_new_block(&mut self) {
        self.new_block = None;
        self.insert_gap = None;
    }

    pub(super) fn forget_new_block_outside(&mut self, line: usize) {
        if self
            .new_block
            .as_ref()
            .is_some_and(|block| block.line != line)
        {
            self.new_block = None;
        }
    }

    pub(super) fn discard_new_block(&mut self) {
        self.release_new_block(None);
        self.insert_gap = None;
    }

    fn column_width(&self, window: &Window) -> Option<Pixels> {
        let live = self.live.as_ref()?;
        (!live.full_width).then(|| READING_COLUMN_WIDTH.to_pixels(window.rem_size()))
    }

    pub(super) fn gap_at(&self, pointer: Point<Pixels>, window: &Window) -> Option<Gap> {
        self.live
            .as_ref()?
            .gap_at(pointer, self.column_width(window))
    }

    /// Track the gap under the pointer, or close the block when clicking below the document.
    pub(super) fn hover_gaps(
        &mut self,
        pointer: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let gap = self.gap_at(pointer, window);
        if gap != self.insert_gap {
            self.insert_gap = gap;
            cx.notify();
        }
    }

    /// Hide the control once the pointer leaves the editor or the control, which covers the
    /// editor while hovered.
    pub(super) fn leave_gaps(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.hover_gaps(window.mouse_position(), window, cx);
    }

    #[cfg(test)]
    pub(crate) fn insertion_shown(&self) -> bool {
        self.insert_gap.is_some()
    }

    /// Whether `pointer` is below the last rendered row of the document.
    pub(super) fn below_document(&self, pointer: Point<Pixels>) -> bool {
        self.live.as_ref().is_some_and(|live| {
            live.list.viewport_bounds().contains(&pointer)
                && live
                    .list
                    .bounds_for_item(live.rows.len() - 1)
                    .is_some_and(|bounds| pointer.y > bounds.bottom())
        })
    }

    /// A plus button in the left margin and a rule across the column at the hovered gap.
    pub(super) fn insertion_control(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let gap = self.insert_gap?;
        let rem_size = window.rem_size();
        let theme = self.theme;
        let size = BUTTON_SIZE.to_pixels(rem_size);
        let padding = COLUMN_PADDING.to_pixels(rem_size);
        let revision = self.document.revision();
        let editor = cx.entity();
        let rule = (gap.right - gap.left - padding * 2.).max(px(0.));
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .position(point(gap.left, gap.y - size / 2.))
                    .child(
                        div()
                            .relative()
                            .w(gap.right - gap.left)
                            .h(size)
                            .child(
                                div()
                                    .absolute()
                                    .left(padding)
                                    .top(size / 2.)
                                    .w(rule)
                                    .h(px(1.))
                                    .bg(rgb(theme.border)),
                            )
                            .child(
                                Icon::Plus
                                    .button(
                                        "add-block",
                                        I18n::get(cx).text(Message::AddBlock),
                                        false,
                                        false,
                                        theme,
                                    )
                                    .absolute()
                                    .left(BUTTON_LEFT)
                                    .top_0()
                                    .size(BUTTON_SIZE)
                                    .min_w(BUTTON_SIZE)
                                    .bg(rgb(theme.background))
                                    .occlude()
                                    .on_hover({
                                        let editor = editor.clone();
                                        move |hovered, window, cx| {
                                            if !hovered {
                                                editor.update(cx, |source, cx| {
                                                    source.leave_gaps(window, cx)
                                                });
                                            }
                                        }
                                    })
                                    .on_click(move |_, window, cx| {
                                        editor.update(cx, |source, cx| {
                                            source.insert_gap = None;
                                            source.insert_block(revision, gap.line, window, cx);
                                        });
                                        cx.stop_propagation();
                                    }),
                            ),
                    ),
            )
            .into_any_element(),
        )
    }
}
