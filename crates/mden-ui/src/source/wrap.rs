use std::ops::Range;

use gpui::{IndentAdjustment, LineFragment, Pixels, Window, font};
use mden_core::{Document, TextChange};

use super::{FONT_SIZE, MONOSPACE};

#[derive(Default)]
pub(super) struct WrapMap {
    revision: Option<u64>,
    width: Pixels,
    font_size: Pixels,
    ascii_width: Option<Pixels>,
    breaks: Vec<Vec<usize>>,
    // The last entry is the total number of visual rows.
    starts: Vec<usize>,
}

impl WrapMap {
    pub fn matches(&self, document: &Document) -> bool {
        self.revision == Some(document.revision())
    }

    pub fn prepare(&mut self, document: &Document, width: Pixels, window: &Window) {
        let font_size = FONT_SIZE.to_pixels(window.rem_size());
        if self.width == width && self.font_size == font_size && self.matches(document) {
            return;
        }
        if self.font_size != font_size {
            self.font_size = font_size;
            self.ascii_width = None;
        }
        self.width = width;
        self.breaks = self.wrap(document, 0..document.rope().len_lines(), window);
        self.index(document, 0);
    }

    /// Wraps again only the lines of the last change of `document`.
    pub fn update(&mut self, document: &Document, window: &Window) {
        let Some(change) = document.last_change() else {
            return;
        };
        if self.revision != Some(change.before)
            || self.font_size != FONT_SIZE.to_pixels(window.rem_size())
        {
            return;
        }
        let (old_lines, new_lines) = changed_lines(document, change, self.breaks.len());
        let start = new_lines.start;
        let breaks = self.wrap(document, new_lines, window);
        self.breaks.splice(old_lines, breaks);
        self.index(document, start);
    }

    fn wrap(
        &mut self,
        document: &Document,
        lines: Range<usize>,
        window: &Window,
    ) -> Vec<Vec<usize>> {
        let text_system = window.text_system();
        let font = font(MONOSPACE);
        let font_size = self.font_size;
        let ascii_width = *self.ascii_width.get_or_insert_with(|| {
            let font_id = text_system.resolve_font(&font);
            (b' '..=b'~')
                .map(|byte| text_system.layout_width(font_id, font_size, byte.into()))
                .fold(Pixels::ZERO, |max, width| max.max(width))
        });
        let mut wrapper = text_system.line_wrapper(font, font_size);
        document
            .rope()
            .lines_at(lines.start)
            .take(lines.len())
            .map(|line| {
                let text = std::borrow::Cow::from(line);
                let text = text.trim_end_matches(['\r', '\n']);
                // Most source lines fit even during a resize. Skip break calculation when
                // the widest printable ASCII glyph still leaves enough room.
                if ascii_width * text.len() <= self.width
                    && text.bytes().all(|byte| (b' '..=b'~').contains(&byte))
                {
                    return Vec::new();
                }
                wrapper
                    .wrap_line(
                        &[LineFragment::Text { text }],
                        self.width,
                        IndentAdjustment::NoIndent,
                    )
                    .map(|boundary| boundary.ix)
                    .collect()
            })
            .collect()
    }

    fn index(&mut self, document: &Document, from: usize) {
        self.starts.truncate(from + 1);
        let mut visual = self.starts.last().copied().unwrap_or_default();
        if self.starts.is_empty() {
            self.starts.push(0);
        }
        self.starts.extend(self.breaks[from..].iter().map(|breaks| {
            visual += breaks.len() + 1;
            visual
        }));
        self.revision = Some(document.revision());
    }

    pub fn columns(&self) -> usize {
        self.ascii_width
            .map_or(0, |width| (self.width / width).ceil() as usize)
    }

    pub fn visual_rows(&self) -> usize {
        self.starts.last().copied().unwrap_or_default()
    }

    pub fn line_for_row(&self, row: usize) -> usize {
        self.starts
            .partition_point(|start| *start <= row)
            .saturating_sub(1)
            .min(self.breaks.len().saturating_sub(1))
    }

    pub fn row_at_line(&self, line: f32) -> f32 {
        let line = line.max(0.);
        let index = line as usize;
        let (Some(&start), Some(&end)) = (self.starts.get(index), self.starts.get(index + 1))
        else {
            return self.visual_rows() as f32;
        };
        start as f32 + line.fract() * (end - start) as f32
    }

    pub fn line_at_row(&self, row: f32) -> f32 {
        if self.breaks.is_empty() {
            return 0.;
        }
        let line = self.line_for_row(row as usize);
        let start = self.starts[line];
        let count = self.breaks[line].len() + 1;
        line as f32 + ((row - start as f32) / count as f32).clamp(0., 0.999_9)
    }

    pub fn caret_row(&self, line: usize, byte: usize, at_wrap_end: bool) -> usize {
        self.starts[line]
            + self.breaks[line]
                .partition_point(|&boundary| boundary < byte || (boundary == byte && !at_wrap_end))
    }

    /// The top line that shows the row of a caret `above` rows further down.
    pub fn line_above_caret(&self, line: usize, byte: usize, at_wrap_end: bool, above: f32) -> f32 {
        let row = self.caret_row(line, byte, at_wrap_end) as f32;
        self.line_at_row((row - above).floor().max(0.))
    }

    pub fn segment(&self, line: usize, row: usize, text_len: usize) -> Range<usize> {
        let breaks = &self.breaks[line];
        let segment = row - self.starts[line];
        let start = segment.checked_sub(1).map_or(0, |index| breaks[index]);
        start..breaks.get(segment).copied().unwrap_or(text_len)
    }

    pub fn first_row(&self, line: usize) -> usize {
        self.starts[line]
    }
}

/// The lines that `change`, the last one of `document`, touched before it, when there were
/// `count`, and after it.
fn changed_lines(
    document: &Document,
    change: &TextChange,
    count: usize,
) -> (Range<usize>, Range<usize>) {
    let rope = document.rope();
    let new = rope.byte_to_line(change.old.start)..rope.byte_to_line(change.new_end) + 1;
    // As many lines follow the change as before it.
    (new.start..count + new.end - rope.len_lines(), new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_above_a_caret_counts_wrapped_rows() {
        let document = Document::new("a\n\nb\n\nc", None);
        let mut wraps = WrapMap {
            breaks: vec![vec![1, 2, 3], vec![], vec![1, 2, 3], vec![], vec![1, 2, 3]],
            ..WrapMap::default()
        };
        wraps.index(&document, 0);
        // Third row of the last line, 12 rows down.
        assert_eq!(wraps.caret_row(4, 2, false), 12);
        assert_eq!(wraps.line_above_caret(4, 2, false, 2.5), 3.);
        assert_eq!(wraps.line_above_caret(4, 2, false, 12.), 0.);
        assert_eq!(wraps.line_above_caret(4, 2, false, 40.), 0.);
        // Two rows into the third line.
        assert_eq!(wraps.line_above_caret(4, 2, false, 5.), 2.5);
    }

    #[test]
    fn a_change_and_its_undo_locate_their_lines() {
        let mut document = Document::new("a\nb\nc\nd", None);
        let lines = |document: &Document, count| {
            changed_lines(document, document.last_change().expect("a change"), count)
        };
        document.apply_edit(3..6, "").unwrap();
        assert_eq!(lines(&document, 4), (1..4, 1..2));
        assert!(document.undo());
        assert_eq!(lines(&document, 2), (1..2, 1..4));
        assert!(document.redo());
        assert_eq!(lines(&document, 4), (1..4, 1..2));
        document.apply_edit(0..0, "x\n\n").unwrap();
        assert_eq!(lines(&document, 2), (0..1, 0..3));
    }
}
