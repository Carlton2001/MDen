use std::{
    cell::Cell,
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{App, Pixels, Point, ScrollHandle, Window, point, px};
use mden_core::Document;

use crate::scrollbar::Axis;

#[derive(Clone, Copy)]
pub(crate) struct ScrollAnimation {
    start: Pixels,
    pub target: Pixels,
    started: Instant,
}

impl ScrollAnimation {
    pub fn new(start: Pixels, target: Pixels) -> Self {
        Self {
            start,
            target,
            started: Instant::now(),
        }
    }

    pub fn sample(self, duration: Duration) -> (Pixels, bool) {
        let progress = (self.started.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.);
        let eased = 1. - (1. - progress).powi(3);
        (
            self.start + (self.target - self.start) * eased,
            progress < 1.,
        )
    }
}

const STRIP_SCROLL_DURATION: Duration = Duration::from_millis(180);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StripArrows {
    pub overflow: bool,
    pub back: bool,
    pub forward: bool,
}

#[derive(Default)]
pub(crate) struct ScrollStrip {
    arrows: Cell<StripArrows>,
    animation: Cell<Option<ScrollAnimation>>,
    frame_pending: Cell<bool>,
}

impl ScrollStrip {
    pub fn arrows(&self) -> StripArrows {
        self.arrows.get()
    }

    pub fn measure(
        &self,
        scroll: &ScrollHandle,
        axis: Axis,
        available: Pixels,
        window: &Window,
    ) -> bool {
        let viewport = axis.along(Point::from(scroll.bounds().size));
        let maximum = axis.along(scroll.max_offset());
        let offset = -axis.along(scroll.offset());
        let arrows = StripArrows {
            // Measure as if the arrow buttons took up no space.
            overflow: maximum > available - viewport + px(0.5),
            back: offset > px(0.5),
            forward: maximum - offset > px(0.5),
        };
        let previous = self.arrows.replace(arrows);
        if previous != arrows {
            window.request_animation_frame();
        }
        previous.overflow != arrows.overflow
    }

    pub fn cancel(&self) {
        self.animation.set(None);
    }

    pub fn scroll_directly(
        &self,
        scroll: &ScrollHandle,
        axis: Axis,
        delta: Pixels,
        window: &mut Window,
    ) {
        self.cancel();
        set_strip_offset(scroll, axis, axis.along(scroll.offset()) + delta);
        window.refresh();
    }

    pub fn scroll_by(
        self: &Rc<Self>,
        scroll: &ScrollHandle,
        axis: Axis,
        delta: Pixels,
        window: &mut Window,
        cx: &App,
    ) {
        let start = axis.along(scroll.offset());
        let target = self.animation.get().map_or(start, |motion| motion.target) + delta;
        let target = target.clamp(-axis.along(scroll.max_offset()), Pixels::ZERO);
        if cx.reduce_motion() {
            self.scroll_directly(scroll, axis, target - start, window);
        } else {
            self.animation
                .set(Some(ScrollAnimation::new(start, target)));
            self.queue_frame(scroll, axis, window);
        }
    }

    fn queue_frame(self: &Rc<Self>, scroll: &ScrollHandle, axis: Axis, window: &Window) {
        if self.frame_pending.replace(true) {
            return;
        }
        let state = self.clone();
        let scroll = scroll.clone();
        window.on_next_frame(move |window, cx| {
            state.frame_pending.set(false);
            if let Some(motion) = state.animation.get() {
                let (offset, running) = if cx.reduce_motion() {
                    (motion.target, false)
                } else {
                    motion.sample(STRIP_SCROLL_DURATION)
                };
                set_strip_offset(&scroll, axis, offset);
                window.refresh();
                if running {
                    state.queue_frame(&scroll, axis, window);
                } else {
                    state.cancel();
                }
            }
        });
    }
}

fn set_strip_offset(scroll: &ScrollHandle, axis: Axis, offset: Pixels) {
    let offset = offset.clamp(-axis.along(scroll.max_offset()), Pixels::ZERO);
    scroll.set_offset(match axis {
        Axis::Horizontal => point(offset, Pixels::ZERO),
        Axis::Vertical => point(Pixels::ZERO, offset),
    });
}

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

/// Source lines that scroll along a Reader item: its own lines and the blank lines before the
/// next item, so that Split's Reader keeps moving while Source crosses them.
fn item_lines(document: &Document, item: usize) -> Option<Range<usize>> {
    let lines = own_lines(document, item)?;
    let end = own_lines(document, item + 1).map_or(lines.end, |next| next.start.max(lines.end));
    Some(lines.start..end)
}

fn own_lines(document: &Document, item: usize) -> Option<Range<usize>> {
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
    fn blank_lines_between_blocks_keep_the_reader_moving() {
        let doc = Document::new("First\nparagraph\n\n\nSecond\n", None);
        let anchors: Vec<_> = [1.5, 2., 3., 3.5]
            .into_iter()
            .filter_map(|line| for_line(&doc, line))
            .collect();
        assert!(anchors.iter().all(|anchor| anchor.item == 0));
        assert!(
            anchors
                .windows(2)
                .all(|pair| pair[0].fraction < pair[1].fraction)
        );
        for line in [1.5, 2., 3., 3.5] {
            assert_eq!(
                for_line(&doc, line).and_then(|anchor| for_block(&doc, anchor)),
                Some(line)
            );
        }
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
            Some(3.5)
        );
        assert_eq!(for_line(&doc, 4.).map(|anchor| anchor.item), Some(2));
    }
}
