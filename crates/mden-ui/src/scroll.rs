use std::ops::Range;

use mden_core::Document;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BlockAnchor {
    pub item: usize,
    pub fraction: f32,
}

pub(crate) fn for_line(document: &Document, line: f32) -> Option<BlockAnchor> {
    let ast = document.ast();
    let metadata = usize::from(ast.frontmatter.is_some());
    let first = ast
        .blocks
        .partition_point(|block| block.line_range.start as f32 <= line);
    let item = if first == 0 { 0 } else { first - 1 + metadata };
    let lines = item_lines(document, item)?;
    let fraction = ((line - lines.start as f32) / lines.len().max(1) as f32).clamp(0., 0.999_9);
    Some(BlockAnchor { item, fraction })
}

pub(crate) fn for_block(document: &Document, anchor: BlockAnchor) -> Option<f32> {
    let lines = item_lines(document, anchor.item)?;
    Some(lines.start as f32 + lines.len().max(1) as f32 * anchor.fraction.clamp(0., 0.999_9))
}

pub(crate) fn item_lines(document: &Document, item: usize) -> Option<Range<usize>> {
    if let Some(metadata) = &document.ast().frontmatter {
        if item == 0 {
            let rope = document.rope();
            return Some(
                rope.byte_to_line(metadata.byte_range.start)
                    ..rope.byte_to_line(metadata.byte_range.end.saturating_sub(1)) + 1,
            );
        }
        return document
            .ast()
            .blocks
            .get(item - 1)
            .map(|block| block.line_range.clone());
    }
    document
        .ast()
        .blocks
        .get(item)
        .map(|block| block.line_range.clone())
}

/// Keep the same unchanged block in view when an external edit inserts lines before it.
pub(crate) fn after_reload(previous: &Document, next: &Document, line: f32) -> f32 {
    let Some(anchor) = for_line(previous, line) else {
        return line;
    };
    let old_offset = usize::from(previous.ast().frontmatter.is_some());
    let Some(index) = anchor.item.checked_sub(old_offset) else {
        return line;
    };
    let Some(block) = previous.ast().blocks.get(index) else {
        return line;
    };
    let matched = next
        .ast()
        .blocks
        .iter()
        .filter(|other| other.content_hash == block.content_hash && other.kind == block.kind)
        .min_by_key(|other| other.line_range.start.abs_diff(block.line_range.start));
    matched.map_or(line, |other| {
        other.line_range.start as f32 + (line - block.line_range.start as f32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_both_directions_inside_a_code_block() {
        let doc = Document::new(
            "---\ntitle: test\n---\n\n# Intro\n\n```\na\nb\nc\n```\n\n# End\n",
            None,
        );
        let anchor = for_line(&doc, 8.5);
        assert_eq!(anchor.map(|anchor| anchor.item), Some(2));
        assert_eq!(anchor.and_then(|anchor| for_block(&doc, anchor)), Some(8.5));
        assert_eq!(for_line(&doc, 1.).map(|anchor| anchor.item), Some(0));
        assert_eq!(for_line(&doc, 12.).map(|anchor| anchor.item), Some(3));
    }

    #[test]
    fn reload_keeps_an_unchanged_heading_in_view() {
        let old = Document::new("# A\n\n# B\n", None);
        let new = Document::new("# Added\n\n# A\n\n# B\n", None);
        assert_eq!(after_reload(&old, &new, 2.), 4.);
    }

    #[test]
    fn a_tall_image_does_not_displace_the_next_heading() {
        let doc = Document::new("# A\n\n![Tall image](tall.png)\n\n# B\n", None);
        assert_eq!(
            for_block(
                &doc,
                BlockAnchor {
                    item: 1,
                    fraction: 0.75
                }
            ),
            Some(2.75)
        );
        assert_eq!(for_line(&doc, 4.).map(|anchor| anchor.item), Some(2));
    }
}
