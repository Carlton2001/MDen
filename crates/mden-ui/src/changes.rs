//! Margin marks for the blocks that changed when a document was reloaded from disk.

use gpui::{Div, div, prelude::*, rems, rgb};
use mden_core::{Document, DocumentAst, DocumentChanges};

use crate::theme::Palette;

const MARK_LEFT: f32 = 0.5;
const MARK_WIDTH: f32 = 0.1875;
const REMOVAL_WIDTH: f32 = 0.625;
/// Distance between a removal mark and the content of the following or preceding block.
const REMOVAL_GAP: f32 = 0.375;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ChangeMark {
    Added,
    Modified,
}

/// Changes between the text that was on screen and the reloaded document.
#[derive(Debug)]
pub(crate) struct ChangeMarks {
    revision: u64,
    frontmatter: bool,
    blocks: Vec<Option<ChangeMark>>,
    /// Whether blocks were removed before each block, plus one entry for the end.
    removed: Vec<bool>,
    /// First source line of each change, in document order.
    pub targets: Vec<usize>,
}

impl ChangeMarks {
    /// Compares `baseline` with `current`, or returns `None` when they render the same blocks.
    pub fn compare(baseline: &str, current: &Document) -> Option<Self> {
        let ast = current.ast();
        let changes = DocumentChanges::compare(&DocumentAst::parse(baseline), ast);
        if changes.is_empty() {
            return None;
        }
        let mut blocks = vec![None; ast.blocks.len()];
        let mut removed = vec![false; ast.blocks.len() + 1];
        let mut targets = Vec::new();
        if changes.frontmatter {
            targets.push(0);
        }
        for change in &changes.blocks {
            let mark = if change.old.is_empty() {
                ChangeMark::Added
            } else {
                ChangeMark::Modified
            };
            // Show where blocks disappeared, also when they were replaced by fewer blocks.
            if change.old.len() > change.new.len() {
                removed[change.new.end] = true;
            }
            blocks[change.new.clone()].fill(Some(mark));
            let target = change.new.start.min(ast.blocks.len().saturating_sub(1));
            targets.push(
                ast.blocks
                    .get(target)
                    .map_or(0, |block| block.line_range.start),
            );
        }
        Some(Self {
            revision: current.revision(),
            frontmatter: changes.frontmatter,
            blocks,
            removed,
            targets,
        })
    }

    /// Whether the marks still describe `document`, which edits invalidate.
    pub fn describes(&self, document: &Document) -> bool {
        self.revision == document.revision()
    }

    pub fn frontmatter(&self) -> Option<ChangeMark> {
        self.frontmatter.then_some(ChangeMark::Modified)
    }

    pub fn block(&self, index: usize) -> Option<ChangeMark> {
        self.blocks.get(index).copied().flatten()
    }

    pub fn removed_before(&self, index: usize) -> bool {
        self.removed.get(index).copied().unwrap_or(false)
    }

    /// Whether blocks were removed after `index`, the last block.
    pub fn removed_after(&self, index: usize) -> bool {
        index + 1 == self.blocks.len() && self.removed_before(index + 1)
    }
}

/// Draws the change marks in the left padding of a reading row whose content is inset by
/// `top` and `bottom` rem.
pub(crate) fn mark_row(
    row: Div,
    mark: Option<ChangeMark>,
    removed_before: bool,
    removed_after: bool,
    (top, bottom): (f32, f32),
    theme: Palette,
) -> Div {
    row.relative()
        .when_some(mark, |row, mark| {
            row.child(
                div()
                    .absolute()
                    .left(rems(MARK_LEFT))
                    .top(rems(top))
                    .bottom(rems(bottom))
                    .w(rems(MARK_WIDTH))
                    .rounded_full()
                    .bg(rgb(match mark {
                        ChangeMark::Added => theme.string,
                        ChangeMark::Modified => theme.accent,
                    })),
            )
        })
        .when(removed_before, |row| {
            row.child(removal_mark(theme).top(rems((top - REMOVAL_GAP).max(0.))))
        })
        .when(removed_after, |row| {
            row.child(removal_mark(theme).bottom(rems((bottom - REMOVAL_GAP).max(0.))))
        })
}

/// A short horizontal rule between blocks where text was removed.
fn removal_mark(theme: Palette) -> Div {
    div()
        .absolute()
        .left(rems(MARK_LEFT - (REMOVAL_WIDTH - MARK_WIDTH) / 2.))
        .w(rems(REMOVAL_WIDTH))
        .h(rems(MARK_WIDTH))
        .rounded_full()
        .bg(rgb(theme.danger))
}
