//! Formulas typeset by Typst and painted as tinted vector masks.
//!
//! An inline formula reserves its width in the text with no-break spaces, so that the text wraps
//! around it, and is painted over them on the baseline of its line.

use std::{ops::Range, rc::Rc, sync::Arc};

use gpui::{
    AnyElement, App, Bounds, Hsla, Pixels, SharedString, TextLayout, TransformationMatrix, Window,
    canvas, div, point, prelude::*, rems, rgb, size,
};
use mden_math::Formula;

use super::{Interaction, Joiner, position::position_for_index, selection::Fragments};
use crate::theme::{MONOSPACE, Palette};

/// Widths of U+00A0 and U+202F in Inter, in ems. Other weights are slightly narrower.
const NO_BREAK_SPACE: f32 = 0.28125;
const NARROW_NO_BREAK_SPACE: f32 = 0.181_640_6;

pub(super) struct InlineMath {
    pub range: Range<usize>,
    pub formula: Arc<Formula>,
    /// The color of a link around the formula, instead of the text color.
    pub color: Option<Hsla>,
}

/// No-break spaces whose width is closest to `width` ems, so that lines do not break inside.
pub(super) fn placeholder(width: f32) -> String {
    let mut best = (f32::INFINITY, 0, 1);
    for narrow in 0..=3 {
        let rest = (width - narrow as f32 * NARROW_NO_BREAK_SPACE).max(0.);
        let wide = (rest / NO_BREAK_SPACE).round() as usize;
        let error =
            (wide as f32 * NO_BREAK_SPACE + narrow as f32 * NARROW_NO_BREAK_SPACE - width).abs();
        if wide + narrow > 0 && error < best.0 {
            best = (error, wide, narrow);
        }
    }
    let (_, wide, narrow) = best;
    "\u{a0}".repeat(wide) + &"\u{202f}".repeat(narrow)
}

/// The source of a formula, as written in Markdown.
pub(super) fn source(latex: &str, display: bool) -> SharedString {
    let delimiter = if display { "$$" } else { "$" };
    format!("{delimiter}{latex}{delimiter}").into()
}

/// Paints the formulas of a text over the spaces reserved for them.
pub(super) fn overlay(layout: TextLayout, formulas: Vec<InlineMath>) -> AnyElement {
    canvas(
        |_, window: &mut Window, _| window.text_style(),
        move |_, style, window, cx| {
            let font_size = style.font_size.to_pixels(window.rem_size());
            let line_height = layout.line_height();
            let font = window.text_system().resolve_font(&style.font());
            let baseline = window
                .text_system()
                .baseline_offset(font, font_size, line_height);
            let scale = font_size * mden_math::SCALE;
            for inline in &formulas {
                let formula = &inline.formula;
                let align = style.text_align;
                let Some(start) = position_for_index(&layout, inline.range.start, align) else {
                    continue;
                };
                let width = scale * formula.width;
                // The reserved spaces are centred on the formula unless a line wraps inside them.
                let left = match position_for_index(&layout, inline.range.end, align) {
                    Some(end) if end.y == start.y => start.x + (end.x - start.x - width) / 2.,
                    _ => start.x,
                };
                let top = start.y + baseline - scale * formula.ascent;
                let bounds = Bounds::new(point(left, top), size(width, scale * formula.height));
                let color = inline.color.unwrap_or(style.color);
                paint(bounds, formula, color, window, cx);
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

fn paint(bounds: Bounds<Pixels>, formula: &Formula, color: Hsla, window: &mut Window, cx: &App) {
    let _ = window.paint_svg(
        bounds,
        format!("mden-math-{:x}", formula.key).into(),
        Some(&formula.svg),
        TransformationMatrix::default(),
        color,
        cx,
    );
}

/// A formula centred on its own line, scrolled horizontally when wider than the column.
pub(super) fn display(
    id: usize,
    latex: &str,
    source_byte: usize,
    theme: Palette,
    interaction: &Interaction,
) -> AnyElement {
    let source = source(latex, true);
    let slot = interaction
        .fragments
        .as_ref()
        .map(|fragments: &Rc<Fragments>| fragments.slot(&source, Joiner::Line));
    let selected = slot.as_ref().is_some_and(|slot| slot.is_selected());
    let content = match mden_math::render(latex, true) {
        Ok(formula) => {
            let width = formula.width * mden_math::SCALE;
            let height = formula.height * mden_math::SCALE;
            div()
                .flex_shrink_0()
                .mx_auto()
                .w(rems(width))
                .h(rems(height))
                .child(
                    canvas(
                        |_, window: &mut Window, _| window.text_style().color,
                        move |bounds, color, window, cx| paint(bounds, &formula, color, window, cx),
                    )
                    .size_full(),
                )
                .into_any_element()
        }
        Err(_) => div()
            .mx_auto()
            .font_family(MONOSPACE)
            .when(mden_math::ENABLED, |error| {
                error.text_color(rgb(theme.danger))
            })
            .child(source)
            .into_any_element(),
    };
    let editor = interaction.editor.clone();
    let revision = interaction.revision;
    div()
        .id(("display-math", id))
        .w_full()
        .my_2()
        .py_1()
        .flex()
        .overflow_x_scroll()
        // Otherwise vertical trackpad gestures would also move it sideways.
        .restrict_scroll_to_axis()
        .rounded_md()
        .when(selected, |math| math.bg(rgb(theme.selection)))
        .child(content)
        .when(interaction.live, |math| {
            math.on_click(move |_, window, cx| {
                editor.update(cx, |source, cx| {
                    if source.document().revision() == revision {
                        source.activate_at(source_byte, window, cx);
                        cx.stop_propagation();
                    }
                });
            })
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn width(placeholder: &str) -> f32 {
        placeholder
            .chars()
            .map(|space| match space {
                '\u{a0}' => NO_BREAK_SPACE,
                '\u{202f}' => NARROW_NO_BREAK_SPACE,
                other => panic!("unexpected {other:?}"),
            })
            .sum()
    }

    #[test]
    fn reserves_the_width_of_a_formula_with_unbreakable_spaces() {
        for target in [0.15, 0.3, 0.57, 1., 2.4, 3.91, 12.7] {
            let spaces = placeholder(target);
            assert!(!spaces.is_empty());
            assert!(
                (width(&spaces) - target).abs() <= 0.1,
                "{target}: {}",
                width(&spaces)
            );
        }
    }
}
