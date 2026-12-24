//! The matches of the find bar in the rendered document.
//!
//! The find bar searches the Markdown source. A rendered text records which source bytes each
//! of its pieces shows, so the reader highlights exactly the displayed part of a match.

use std::{cell::Cell, ops::Range, rc::Rc};

use gpui::{
    AnyElement, Bounds, HighlightStyle, Hsla, Pixels, TextLayout, canvas, prelude::*, size,
};

use super::selection::{Replacements, with_backgrounds};
use crate::{source::SearchMarks, theme::Palette};

/// A rendered text range and the source range it shows.
pub(super) type Span = (Range<usize>, Range<usize>);

/// The rendered ranges of the matches in a text, each marked when it shows the selected match.
pub(super) struct Found {
    pub ranges: Vec<(Range<usize>, bool)>,
}

/// Maps the matches to `text`. A match that no piece of text shows, such as one in a link
/// destination, highlights the text of the element around it, such as the link label. The pieces
/// starting at one of the `replacements` do not show their source, whatever its length.
pub(super) fn find(
    text: &str,
    spans: &[Span],
    containers: &[Span],
    replacements: Replacements,
    marks: &SearchMarks,
) -> Found {
    let mut ranges: Vec<(Range<usize>, bool)> = Vec::new();
    let mut shown: Vec<Range<usize>> = Vec::new();
    for (rendered, source) in spans {
        let verbatim = rendered.len() == source.len()
            && replacements
                .binary_search_by_key(&rendered.start, |(range, _)| range.start)
                .is_err();
        for found in marks.within(source.clone()) {
            let start = found.start.max(source.start);
            let end = found.end.min(source.end);
            let range = if verbatim {
                rendered.start + (start - source.start)..rendered.start + (end - source.start)
            } else {
                rendered.clone()
            };
            if range.is_empty()
                || range.end > text.len()
                || !text.is_char_boundary(range.start)
                || !text.is_char_boundary(range.end)
            {
                continue;
            }
            ranges.push((range, marks.is_current(found)));
            shown.push(found.clone());
        }
    }
    for (rendered, source) in containers {
        for found in marks.within(source.clone()) {
            // Spans follow the source, and so do the matches found in them.
            if shown
                .binary_search_by_key(&found.start, |shown| shown.start)
                .is_err()
                && !rendered.is_empty()
                && rendered.end <= text.len()
            {
                ranges.push((rendered.clone(), marks.is_current(found)));
            }
        }
    }
    ranges.sort_by_key(|(range, _)| (range.start, range.end));
    // A link label may hold matches of its own: keep the first highlight over each character.
    let mut covered = 0;
    ranges.retain_mut(|(range, _)| {
        range.start = range.start.max(covered);
        covered = covered.max(range.end);
        range.start < range.end
    });
    Found { ranges }
}

impl Found {
    /// Adds the match backgrounds to sorted, disjoint highlights.
    pub fn highlight(
        &self,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        theme: Palette,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let backgrounds: Vec<_> = self
            .ranges
            .iter()
            .map(|(range, current)| {
                let color = if *current {
                    theme.search_current
                } else {
                    theme.search
                };
                (range.clone(), Hsla::from(gpui::rgb(color)))
            })
            .collect();
        with_backgrounds(highlights, &backgrounds)
    }

    pub fn current(&self) -> Option<Range<usize>> {
        self.ranges
            .iter()
            .find(|(_, current)| *current)
            .map(|(range, _)| range.clone())
    }
}

/// Records where the selected match is painted, so the view can scroll it into sight.
pub(super) fn record(
    layout: TextLayout,
    range: Range<usize>,
    hit: Rc<Cell<Option<Bounds<Pixels>>>>,
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |_, (), _, _| {
            if let Some(origin) = layout.position_for_index(range.start) {
                hit.set(Some(Bounds::new(
                    origin,
                    size(Pixels::ZERO, layout.line_height()),
                )));
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(matches: &[Range<usize>], current: Option<Range<usize>>) -> SearchMarks {
        SearchMarks {
            matches: matches.to_vec().into(),
            current,
            hit: Rc::default(),
        }
    }

    #[test]
    fn matches_map_to_the_text_that_shows_them() {
        // `**bold** [link](/dest)` renders as `bold link`.
        let text = "bold link";
        let spans = [(0..4, 2..6), (5..9, 10..14)];
        let containers = [(5..9, 9..22)];
        let found = find(
            text,
            &spans,
            &containers,
            &[],
            &marks(&[0..4, 16..20], Some(16..20)),
        );
        assert_eq!(
            found.ranges,
            [(0..2, false), (5..9, true)],
            "the marks are left out, and the destination highlights the label"
        );
        assert_eq!(found.current(), Some(5..9));
    }

    #[test]
    fn transformed_text_highlights_its_whole_piece() {
        // `&amp;` renders as `&`.
        let found = find(
            "a & b",
            &[(0..2, 0..2), (2..3, 2..7), (3..5, 7..9)],
            &[],
            &[],
            &marks(std::slice::from_ref(&(3..6)), None),
        );
        assert_eq!(found.ranges, [(2..3, false)]);
    }

    #[test]
    fn a_formula_as_long_as_its_spaces_is_highlighted_as_a_whole() {
        // The spaces reserved for `$\\infty$` take 8 bytes, as does its source.
        let text = "\u{a0}".repeat(4);
        let found = find(
            &text,
            &[(0..8, 0..8)],
            &[],
            &[(0..8, r"$\infty$".into())],
            &marks(std::slice::from_ref(&(2..5)), None),
        );
        assert_eq!(found.ranges, [(0..8, false)]);
    }
}
