//! Positions in aligned text. GPUI maps them as if every row started at the left edge.

use gpui::{Pixels, Point, TextAlign, TextLayout};

/// How far an alignment moves a row of text that leaves `spare` unused.
pub(super) fn offset(align: TextAlign, spare: Pixels) -> Pixels {
    match align {
        TextAlign::Left => Pixels::ZERO,
        TextAlign::Center => spare / 2.,
        TextAlign::Right => spare,
    }
}

/// Where the byte at `index` is painted.
pub(super) fn position_for_index(
    layout: &TextLayout,
    index: usize,
    align: TextAlign,
) -> Option<Point<Pixels>> {
    let mut position = layout.position_for_index(index)?;
    position.x += row_offset(layout, position.y, align);
    Some(position)
}

/// The byte painted at `position`, or else the nearest one in its row.
pub(super) fn index_for_position(
    layout: &TextLayout,
    mut position: Point<Pixels>,
    align: TextAlign,
) -> Result<usize, usize> {
    position.x -= row_offset(layout, position.y, align);
    layout.index_for_position(position)
}

fn row_offset(layout: &TextLayout, y: Pixels, align: TextAlign) -> Pixels {
    if align == TextAlign::Left {
        return Pixels::ZERO;
    }
    let bounds = layout.bounds();
    // The top of a row, computed from its number, may be rounded just above it.
    let mut row = ((y - bounds.top()) / layout.line_height() + 0.001).max(0.) as usize;
    for line in layout.line_layouts() {
        let boundaries = line.wrap_boundaries();
        if row > boundaries.len() {
            row -= boundaries.len() + 1;
            continue;
        }
        let x = |boundary: usize| {
            let boundary = &boundaries[boundary];
            line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix]
                .position
                .x
        };
        let start = if row > 0 { x(row - 1) } else { Pixels::ZERO };
        let end = if row < boundaries.len() {
            x(row)
        } else {
            line.unwrapped_layout.width
        };
        return offset(align, bounds.size.width - (end - start));
    }
    Pixels::ZERO
}
