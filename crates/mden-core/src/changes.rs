//! Block-level comparison between two versions of a document.

use std::ops::Range;

use crate::{BlockKind, DocumentAst};

/// Above this many comparisons, the differing middle is reported as one change.
const MAX_COMPARISONS: usize = 4_000_000;

/// A run of blocks that differs between two versions of a document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockChange {
    /// Blocks of the previous version that were removed or rewritten.
    pub old: Range<usize>,
    /// Blocks of the current version that were added or rewritten. An empty range marks a
    /// removal before `new.start`.
    pub new: Range<usize>,
}

/// Differences between two versions of a document, in the order of the current version.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct DocumentChanges {
    pub frontmatter: bool,
    pub blocks: Vec<BlockChange>,
}

impl DocumentChanges {
    pub fn compare(old: &DocumentAst, new: &DocumentAst) -> Self {
        let key = |ast: &DocumentAst| -> Vec<(BlockKind, u64)> {
            ast.blocks
                .iter()
                .map(|block| (block.kind, block.content_hash))
                .collect()
        };
        let frontmatter = match (&old.frontmatter, &new.frontmatter) {
            (Some(old), Some(new)) => old.kind != new.kind || old.contents != new.contents,
            (old, new) => old.is_some() != new.is_some(),
        };
        Self {
            frontmatter,
            blocks: compare_sequences(&key(old), &key(new)),
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.frontmatter && self.blocks.is_empty()
    }
}

fn compare_sequences<T: Eq>(old: &[T], new: &[T]) -> Vec<BlockChange> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
    let (a, b) = (&old[prefix..old_end], &new[prefix..new_end]);
    if a.is_empty() && b.is_empty() {
        return Vec::new();
    }
    if a.is_empty() || b.is_empty() || a.len().saturating_mul(b.len()) > MAX_COMPARISONS {
        return vec![BlockChange {
            old: prefix..old_end,
            new: prefix..new_end,
        }];
    }

    // `lengths[i][j]` holds the longest common subsequence of `a[i..]` and `b[j..]`.
    let width = b.len() + 1;
    let mut lengths = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lengths[i * width + j] = if a[i] == b[j] {
                lengths[(i + 1) * width + j + 1] + 1
            } else {
                lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
            };
        }
    }

    let mut changes = Vec::new();
    let mut open: Option<(usize, usize)> = None;
    let (mut i, mut j) = (0, 0);
    let mut close = |open: &mut Option<(usize, usize)>, i: usize, j: usize| {
        if let Some((start_old, start_new)) = open.take() {
            changes.push(BlockChange {
                old: prefix + start_old..prefix + i,
                new: prefix + start_new..prefix + j,
            });
        }
    };
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            close(&mut open, i, j);
            i += 1;
            j += 1;
            continue;
        }
        open.get_or_insert((i, j));
        if j == b.len()
            || (i < a.len() && lengths[(i + 1) * width + j] >= lengths[i * width + j + 1])
        {
            i += 1;
        } else {
            j += 1;
        }
    }
    close(&mut open, i, j);
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(old: &str, new: &str) -> DocumentChanges {
        DocumentChanges::compare(&DocumentAst::parse(old), &DocumentAst::parse(new))
    }

    fn change(old: Range<usize>, new: Range<usize>) -> BlockChange {
        BlockChange { old, new }
    }

    #[test]
    fn identical_documents_have_no_changes() {
        assert!(changes("# Title\n\nText\n", "# Title\n\nText\n").is_empty());
    }

    #[test]
    fn reports_added_rewritten_and_removed_blocks() {
        let old = "# Title\n\nFirst\n\nSecond\n\nThird\n";
        assert_eq!(
            changes(old, "# Title\n\nFirst\n\nNew\n\nSecond\n\nThird\n").blocks,
            [change(2..2, 2..3)]
        );
        assert_eq!(
            changes(old, "# Title\n\nFirst\n\nChanged\n\nThird\n").blocks,
            [change(2..3, 2..3)]
        );
        assert_eq!(
            changes(old, "# Title\n\nSecond\n\nThird\n").blocks,
            [change(1..2, 1..1)]
        );
        assert_eq!(
            changes(old, "# Renamed\n\nFirst\n\nSecond\n\nLast\n").blocks,
            [change(0..1, 0..1), change(3..4, 3..4)]
        );
    }

    #[test]
    fn a_block_that_was_last_stays_unchanged_when_text_follows() {
        assert_eq!(
            changes("A\n\nB", "A\n\nB\n\nC\n").blocks,
            [change(2..2, 2..3)]
        );
        assert!(changes("A\r\n\r\nB\r\nb", "A\n\nB\nb\n").is_empty());
    }

    #[test]
    fn reports_frontmatter_changes() {
        let result = changes("---\na: 1\n---\n\nText\n", "---\na: 2\n---\n\nText\n");
        assert!(result.frontmatter);
        assert!(result.blocks.is_empty());
    }

    #[test]
    fn large_rewrites_collapse_into_one_change() {
        let old: Vec<_> = (0..3000).collect();
        let new: Vec<_> = (5000..8000).collect();
        assert_eq!(compare_sequences(&old, &new), [change(0..3000, 0..3000)]);
    }
}
