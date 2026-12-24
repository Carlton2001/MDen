//! The matches of the find bar in the document of an editor.

use std::{cell::Cell, ops::Range, rc::Rc};

use gpui::{Bounds, Context, Pixels, Window};
use mden_core::Search;

use super::SourceEditor;

/// The search of the find bar and its matches in the current revision of the document.
#[derive(Default)]
pub(super) struct Find {
    search: Option<Rc<Search>>,
    revision: Option<u64>,
    matches: Rc<[Range<usize>]>,
    hit: Hit,
}

/// Where the reader last painted the selected match.
pub(crate) type Hit = Rc<Cell<Option<Bounds<Pixels>>>>;

/// What the views draw for a search: every match, and the one that is selected.
#[derive(Clone)]
pub(crate) struct SearchMarks {
    pub matches: Rc<[Range<usize>]>,
    pub current: Option<Range<usize>>,
    pub hit: Hit,
}

impl SearchMarks {
    /// The matches that overlap `range`, in order.
    pub fn within(&self, range: Range<usize>) -> &[Range<usize>] {
        let first = self
            .matches
            .partition_point(|found| found.end <= range.start);
        let last = self
            .matches
            .partition_point(|found| found.start < range.end);
        &self.matches[first..last.max(first)]
    }

    pub fn is_current(&self, found: &Range<usize>) -> bool {
        self.current.as_ref() == Some(found)
    }
}

impl SourceEditor {
    /// Searches the document for `search`, or stops searching.
    pub(crate) fn set_search(&mut self, search: Option<Rc<Search>>, cx: &mut Context<Self>) {
        self.find = Find {
            search,
            hit: self.find.hit.clone(),
            ..Find::default()
        };
        self.refresh_search();
        cx.notify();
    }

    pub(crate) fn needs_search(&self) -> bool {
        self.find.search.is_some() && self.find.revision != Some(self.document.revision())
    }

    /// Finds the matches again after the document changed.
    pub(crate) fn refresh_search(&mut self) {
        let Some(search) = &self.find.search else {
            self.find.matches = Rc::new([]);
            return;
        };
        if self.find.revision == Some(self.document.revision()) {
            return;
        }
        self.find.revision = Some(self.document.revision());
        self.find.matches = search.find_all(&self.document.rope().to_string()).into();
    }

    /// Forgets the matches of a document that another one replaced.
    pub(super) fn refresh_search_document(&mut self) {
        self.find.revision = None;
        self.refresh_search();
    }

    /// Where the reader painted the selected match, once it has.
    pub(crate) fn search_hit(&self) -> &Hit {
        &self.find.hit
    }

    pub(crate) fn search_matches(&self) -> &Rc<[Range<usize>]> {
        &self.find.matches
    }

    /// The match the selection covers exactly.
    pub(crate) fn current_match(&self) -> Option<usize> {
        self.find.search.as_ref()?;
        let selected = self.selection();
        self.find
            .matches
            .binary_search_by(|found| {
                found
                    .start
                    .cmp(&selected.start)
                    .then(found.end.cmp(&selected.end))
            })
            .ok()
    }

    pub(crate) fn search_marks(&self) -> Option<SearchMarks> {
        self.find.search.as_ref()?;
        Some(SearchMarks {
            matches: self.find.matches.clone(),
            current: self
                .current_match()
                .map(|index| self.find.matches[index].clone()),
            hit: self.find.hit.clone(),
        })
    }

    pub(crate) fn selected_range(&self) -> Range<usize> {
        self.selection()
    }

    /// The first match starting at or after `byte`, wrapping around the document.
    pub(crate) fn match_from(&self, byte: usize) -> Option<usize> {
        let count = self.find.matches.len();
        (count > 0).then(|| {
            self.find
                .matches
                .partition_point(|found| found.start < byte)
                % count
        })
    }

    /// The match after or before the selection, wrapping around the document. A selection
    /// that is not a match counts from its start, so the match under it comes next.
    pub(crate) fn adjacent_match(&self, forward: bool) -> Option<usize> {
        let count = self.find.matches.len();
        if count == 0 {
            return None;
        }
        if let Some(index) = self.current_match() {
            return Some(if forward {
                (index + 1) % count
            } else {
                (index + count - 1) % count
            });
        }
        let start = self.selection().start;
        let after = self
            .find
            .matches
            .partition_point(|found| found.start < start);
        Some(if forward {
            after % count
        } else {
            after.checked_sub(1).unwrap_or(count - 1)
        })
    }

    /// Selects a match, opening what hides it: a closed disclosure or the metadata, or the
    /// block in Visual Editing.
    pub(crate) fn select_match(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.find.matches.get(index).cloned() else {
            return;
        };
        let line = self.document.rope().byte_to_line(found.start);
        self.reveal_disclosures_at(line);
        if !self.metadata_open
            && self
                .document
                .ast()
                .frontmatter
                .as_ref()
                .is_some_and(|frontmatter| frontmatter.byte_range.contains(&found.start))
        {
            self.metadata_open = true;
            self.disclosures_changed();
        }
        self.anchor = found.start;
        self.choose(found.end, true, window, cx);
    }

    /// Scrolls the source view to put an off-screen caret a third of the way down. Returns the
    /// new top line when it scrolled.
    pub(crate) fn center_caret(&mut self, cx: &mut Context<Self>) -> Option<f32> {
        if self.live.is_some() || self.query || self.visible_caret_line().is_some() {
            return None;
        }
        let rows = self.source_height / super::LINE_HEIGHT.to_pixels(self.source_rem_size);
        let rope = self.document.rope();
        let line = rope.byte_to_line(self.caret);
        let top = if self.wraps.matches(&self.document) {
            let byte = self.caret - rope.line_to_byte(line);
            self.wraps
                .line_above_caret(line, byte, self.caret_at_wrap_end, rows / 3.)
        } else {
            (line as f32 - rows / 3.).floor().max(0.)
        };
        self.scroll_to_line(top, cx);
        Some(self.top_line)
    }

    /// Replaces every match of `search` as one undoable edit, leaving the caret after the last.
    pub(crate) fn replace_all(
        &mut self,
        search: &Search,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.document.rope().to_string();
        let ending = self.document.line_ending();
        if let Some((range, replaced)) = search.replace_all(&text, replacement, ending) {
            self.replace_verbatim(range, &replaced, None, window, cx);
            self.refresh_search();
            cx.notify();
        }
    }

    /// Replaces a range as one undoable edit, leaving the caret after the new text.
    pub(crate) fn replace_text(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Range<usize> {
        let inserted = self.replace(range, text, window, cx);
        cx.notify();
        inserted
    }
}
