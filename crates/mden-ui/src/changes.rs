//! Margin marks for the blocks that changed when a document was reloaded from disk.

use std::ops::Range;

use gpui::{Div, div, prelude::*, rems, rgb};
use mden_core::{Document, DocumentAst, DocumentChanges};

use crate::{i18n::Message, theme::Palette};

pub(crate) const MARK_WIDTH: f32 = 0.1875;
pub(crate) const REMOVAL_WIDTH: f32 = 0.625;
const MARK_LEFT: f32 = 0.5;
/// Distance between a removal mark and the content of the following or preceding block.
const REMOVAL_GAP: f32 = 0.375;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ChangeKind {
    Added,
    Modified,
    Removed,
}

impl ChangeKind {
    pub fn color(self, theme: Palette) -> u32 {
        match self {
            Self::Added => theme.string,
            Self::Modified => theme.modified,
            Self::Removed => theme.danger,
        }
    }

    /// The status bar label giving the position of a change of this kind.
    pub fn position_message(self) -> Message {
        match self {
            Self::Added => Message::AddedPosition,
            Self::Modified => Message::ModifiedPosition,
            Self::Removed => Message::RemovedPosition,
        }
    }
}

/// A change reached with the previous and next commands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ChangeTarget {
    /// First source line of the change, or of the block that follows a removal.
    pub line: usize,
    pub kind: ChangeKind,
}

/// Changes between the text that was on screen and the reloaded document.
#[derive(Debug)]
pub(crate) struct ChangeMarks {
    revision: u64,
    frontmatter: bool,
    blocks: Vec<Option<ChangeKind>>,
    /// Whether blocks were removed before each block, plus one entry for the end.
    removed: Vec<bool>,
    /// Source lines of the marked blocks and frontmatter, in document order.
    lines: Vec<(Range<usize>, ChangeKind)>,
    /// Source lines above which text was removed, in document order. A line past the last
    /// block marks a removal at the end.
    removed_lines: Vec<usize>,
    /// Each change, in document order.
    pub targets: Vec<ChangeTarget>,
}

impl ChangeMarks {
    /// Compares `baseline` with `current`, or returns `None` when they render the same blocks.
    pub fn compare(baseline: &str, current: &Document) -> Option<Self> {
        let ast = current.ast();
        let rope = current.rope();
        let changes = DocumentChanges::compare(&DocumentAst::parse(baseline), ast);
        if changes.is_empty() {
            return None;
        }
        let mut blocks = vec![None; ast.blocks.len()];
        let mut removed = vec![false; ast.blocks.len() + 1];
        let mut lines = Vec::new();
        let mut removed_lines = Vec::new();
        let mut targets = Vec::new();
        if changes.frontmatter {
            let range = ast.frontmatter.as_ref().map_or(0..0, |frontmatter| {
                let bytes = &frontmatter.byte_range;
                rope.byte_to_line(bytes.start)
                    ..rope.byte_to_line(bytes.end.saturating_sub(1).max(bytes.start)) + 1
            });
            if !range.is_empty() {
                lines.push((range, ChangeKind::Modified));
            }
            targets.push(ChangeTarget {
                line: 0,
                kind: ChangeKind::Modified,
            });
        }
        // The line above which a removal before block `index` is marked.
        let boundary = |index: usize| match ast.blocks.get(index) {
            Some(block) => block.line_range.start,
            None => ast.blocks.last().map_or(0, |block| block.line_range.end),
        };
        for change in &changes.blocks {
            let kind = if change.old.is_empty() {
                ChangeKind::Added
            } else if change.new.is_empty() {
                ChangeKind::Removed
            } else {
                ChangeKind::Modified
            };
            if !change.new.is_empty() {
                let first = &ast.blocks[change.new.start];
                let last = &ast.blocks[change.new.end - 1];
                lines.push((first.line_range.start..last.line_range.end, kind));
                blocks[change.new.clone()].fill(Some(kind));
            }
            // Show where blocks disappeared, also when they were replaced by fewer blocks.
            if change.old.len() > change.new.len() {
                removed[change.new.end] = true;
                removed_lines.push(boundary(change.new.end));
            }
            let target = change.new.start.min(ast.blocks.len().saturating_sub(1));
            targets.push(ChangeTarget {
                line: ast
                    .blocks
                    .get(target)
                    .map_or(0, |block| block.line_range.start),
                kind,
            });
        }
        Some(Self {
            revision: current.revision(),
            frontmatter: changes.frontmatter,
            blocks,
            removed,
            lines,
            removed_lines,
            targets,
        })
    }

    /// Whether the marks still describe `document`, which edits invalidate.
    pub fn describes(&self, document: &Document) -> bool {
        self.revision == document.revision()
    }

    pub fn frontmatter(&self) -> Option<ChangeKind> {
        self.frontmatter.then_some(ChangeKind::Modified)
    }

    pub fn block(&self, index: usize) -> Option<ChangeKind> {
        self.blocks.get(index).copied().flatten()
    }

    pub fn removed_before(&self, index: usize) -> bool {
        self.removed.get(index).copied().unwrap_or(false)
    }

    /// Whether blocks were removed after `index`, the last block.
    pub fn removed_after(&self, index: usize) -> bool {
        index + 1 == self.blocks.len() && self.removed_before(index + 1)
    }

    /// The kind of change covering source `line`.
    pub fn line(&self, line: usize) -> Option<ChangeKind> {
        let index = self.lines.partition_point(|(range, _)| range.end <= line);
        self.lines
            .get(index)
            .filter(|(range, _)| range.contains(&line))
            .map(|(_, kind)| *kind)
    }

    /// Whether text was removed between source lines `line - 1` and `line`.
    pub fn removed_above(&self, line: usize) -> bool {
        self.removed_lines.binary_search(&line).is_ok()
    }

    /// The kind shared by every change, if any.
    pub fn common_kind(&self) -> Option<ChangeKind> {
        let first = self.targets.first()?.kind;
        self.targets
            .iter()
            .all(|target| target.kind == first)
            .then_some(first)
    }
}

/// Draws the change marks in the left padding of a reading row whose content is inset by
/// `top` and `bottom` rem.
pub(crate) fn mark_row(
    row: Div,
    mark: Option<ChangeKind>,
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
                    .bg(rgb(mark.color(theme))),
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
        .bg(rgb(ChangeKind::Removed.color(theme)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(old: &str, new: &str) -> ChangeMarks {
        ChangeMarks::compare(old, &Document::new(new, None)).expect("the documents differ")
    }

    #[test]
    fn targets_carry_the_kind_of_each_change() {
        let changes = marks(
            "# Title\n\nFirst\n\nSecond\n\nThird\n",
            "# Title\n\nAdded\n\nFirst\n\nThird\n\nRewritten\n",
        );
        let kinds: Vec<_> = changes.targets.iter().map(|target| target.kind).collect();
        assert_eq!(
            kinds,
            [ChangeKind::Added, ChangeKind::Removed, ChangeKind::Added]
        );
        assert_eq!(changes.common_kind(), None);
    }

    #[test]
    fn source_lines_follow_the_marked_blocks() {
        let changes = marks(
            "# Title\n\nFirst\n\nSecond\n\nThird\n",
            "# Title\n\nFirst\nwrapped\n\nThird\n",
        );
        assert_eq!(changes.line(0), None);
        assert_eq!(changes.line(2), Some(ChangeKind::Modified));
        assert_eq!(changes.line(3), Some(ChangeKind::Modified));
        assert_eq!(changes.line(4), None);
        // "Second" disappeared above "Third".
        assert!(changes.removed_above(5));
        assert!(!changes.removed_above(2));
    }

    #[test]
    fn removals_at_the_end_are_marked_below_the_last_block() {
        let changes = marks("# Title\n\nFirst\n\nLast\n", "# Title\n\nFirst\n");
        assert_eq!(changes.common_kind(), Some(ChangeKind::Removed));
        assert!(changes.removed_above(3));
    }
}
