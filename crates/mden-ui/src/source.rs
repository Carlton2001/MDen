use std::{collections::HashMap, ops::Range, path::PathBuf};

use gpui::{
    AnyElement, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, Pixels, Point, Rems, ShapedLine, TextAlign, TextRun, UTF16Selection, Window,
    canvas, div, fill, point, prelude::*, rems, rgb, size,
};
use mden_core::{BlockId, BlockKind, Disclosure, Document};
use pulldown_cmark::Event;
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    assets,
    changes::{ChangeKind, ChangeMarks, MARK_WIDTH, REMOVAL_WIDTH},
    dimensions::{DEFAULT_REM_SIZE, RULE_WIDTH},
    live::{LivePreview, PreviewPosition},
    menu::ContextMenu,
    reader, scroll,
    scrollbar::{Axis, ScrollTarget, TRACK_WIDTH, scrollbar},
    syntax::Syntax,
    table,
    theme::{INTERFACE_FONT, MONOSPACE, Palette},
};

mod blocks;
mod completion;
mod context;
mod find;
mod import;
pub(crate) mod markdown;
mod navigation;
mod spelling;
mod wrap;
pub(crate) use find::SearchMarks;
use markdown::{Inline, Markdown};
use wrap::WrapMap;

pub(crate) const LINE_HEIGHT: Rems = rems(1.4375);
const FONT_SIZE: Rems = rems(0.875);
const GUTTER: Rems = rems(3.8125);
const TOP: Rems = rems(0.5625);
/// Distance from the change marks to the text, between the line numbers and the text.
const CHANGE_MARK_RIGHT: Rems = rems(0.9375);
/// Formulas typeset ahead of their display, half of those that `mden_math` keeps.
const PREPARED_FORMULAS: usize = 512;

pub(crate) struct SourceScrolled {
    pub line: f32,
    pub at_end: bool,
}
pub(crate) enum ImageError {
    Unsaved,
    Write(String),
}
pub(crate) struct FilesDropped(pub Vec<PathBuf>);
pub(crate) struct NavigateToLine(pub usize);
pub(crate) struct OpenMarkdownLink {
    pub path: PathBuf,
    pub fragment: Option<String>,
}

pub(crate) struct SourceEditor {
    document: Document,
    pub(crate) syntax: Syntax,
    syntax_revision: Option<u64>,
    /// Whether the analysis of `syntax_revision` covers the whole source, not only code blocks.
    syntax_source: bool,
    syntax_task: Option<gpui::Task<()>>,
    theme: Palette,
    focus: FocusHandle,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    completion: completion::Completion,
    pub(crate) minimap: bool,
    top_line: f32,
    source_height: Pixels,
    source_rem_size: Pixels,
    wraps: WrapMap,
    reveal_source_caret: bool,
    caret_at_wrap_end: bool,
    /// Where vertical moves aim, from the first of them until any other move or edit.
    goal_x: Option<Pixels>,
    /// The anchor and caret in each revision before it was edited, which undo restores.
    selections: HashMap<u64, (usize, usize)>,
    selecting: Option<navigation::Drag>,
    layout: Option<EditorLayout>,
    query: bool,
    /// The space above the text of a query field.
    query_top: Rems,
    live: Option<LivePreview>,
    restored_preview: Option<PreviewPosition>,
    pub(crate) metadata_open: bool,
    disclosure_states: HashMap<BlockId, bool>,
    disclosure_revision: u64,
    assets_dir: PathBuf,
    imports: Vec<import::Import>,
    next_import: u64,
    changes: Option<ChangeMarks>,
    context_menu: Option<ContextMenu>,
    pub(crate) reader_selection: reader::Selection,
    new_block: Option<blocks::NewBlock>,
    insert_gap: Option<crate::live::Gap>,
    spelling: spelling::Spelling,
    find: find::Find,
    pub(crate) images: Entity<reader::Images>,
    /// Whether the formulas of the document were typeset ahead of their display.
    formulas_ready: bool,
    formulas_task: Option<gpui::Task<()>>,
}

struct EditorLayout {
    bounds: Bounds<Pixels>,
    lines: Vec<PaintedLine>,
    scroll: Pixels,
    caret_row: usize,
    line_height: Pixels,
}

struct PaintedLine {
    number: usize,
    visual_row: usize,
    offset: usize,
    origin: Point<Pixels>,
    content: ShapedLine,
    line_number: Option<ShapedLine>,
    ends_at_wrap: bool,
}

impl PaintedLine {
    fn x(&self, byte: usize) -> Pixels {
        self.origin.x
            + self.content.x_for_index(
                byte.saturating_sub(self.offset)
                    .min(self.content.text.len()),
            )
    }
}

impl SourceEditor {
    pub fn new(document: Document, theme: Palette, cx: &mut Context<Self>) -> Self {
        Self {
            document,
            syntax: Syntax::default(),
            syntax_revision: None,
            syntax_source: false,
            syntax_task: None,
            theme,
            focus: cx.focus_handle(),
            anchor: 0,
            caret: 0,
            marked: None,
            completion: completion::Completion::default(),
            minimap: false,
            top_line: 0.,
            source_height: Pixels::ZERO,
            source_rem_size: DEFAULT_REM_SIZE,
            wraps: WrapMap::default(),
            reveal_source_caret: false,
            caret_at_wrap_end: false,
            goal_x: None,
            selections: HashMap::new(),
            selecting: None,
            layout: None,
            query: false,
            query_top: TOP,
            live: None,
            restored_preview: None,
            metadata_open: false,
            disclosure_states: HashMap::new(),
            disclosure_revision: 0,
            assets_dir: assets::default_directory(),
            imports: Vec::new(),
            next_import: 0,
            changes: None,
            context_menu: None,
            reader_selection: reader::Selection::default(),
            new_block: None,
            insert_gap: None,
            spelling: spelling::Spelling::default(),
            find: find::Find::default(),
            images: reader::Images::new(cx),
            formulas_ready: false,
            formulas_task: None,
        }
    }

    pub fn query(theme: Palette, cx: &mut Context<Self>) -> Self {
        Self {
            query: true,
            ..Self::new(Document::new("", None), theme, cx)
        }
    }

    /// A query field whose text sits `top` below its top edge.
    pub(crate) fn with_top(mut self, top: Rems) -> Self {
        self.query_top = top;
        self
    }

    /// Replaces the text of a query field and selects it.
    pub(crate) fn set_text_selected(&mut self, text: &str, cx: &mut Context<Self>) {
        self.set_document(Document::new(text, None), cx);
        self.select_text(cx);
    }

    /// Selects the whole text.
    pub(crate) fn select_text(&mut self, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.caret = self.document.rope().len_bytes();
        cx.notify();
    }

    /// The selected text, when it is on one line.
    pub(crate) fn selected_line(&self) -> Option<String> {
        let text = self
            .document
            .rope()
            .get_byte_slice(self.selection())?
            .to_string();
        (!text.is_empty() && !text.contains(['\n', '\r'])).then_some(text)
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    pub(crate) fn theme(&self) -> Palette {
        self.theme
    }

    /// The state of the rendered document that a reader selection refers to.
    pub(crate) fn reader_revision(&self) -> reader::Revision {
        (self.document.revision(), self.disclosure_revision)
    }

    pub(crate) fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    pub fn with_assets(mut self, directory: PathBuf) -> Self {
        self.assets_dir = directory;
        self
    }

    pub fn set_live(
        &mut self,
        enabled: bool,
        line: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        match (self.live.is_some(), enabled) {
            (false, true) => {
                let rope = self.document.rope();
                let restored = self.restored_preview.take();
                let line = if restored.is_some() {
                    self.position().0
                } else {
                    line.min(rope.len_lines() - 1)
                };
                if self.position().0 != line {
                    self.caret = rope.line_to_byte(line);
                    self.anchor = self.caret;
                }
                let mut live = LivePreview::new(&self.document, line, window.rem_size());
                if let Some(position) = restored {
                    live.restore_position(position);
                }
                let entity = cx.weak_entity();
                live.list.set_scroll_handler(move |_, _, cx| {
                    let entity = entity.clone();
                    cx.defer(move |cx| {
                        let _ = entity.update(cx, |this, cx| {
                            // The gap moves with the blocks until the pointer moves again.
                            this.insert_gap = None;
                            cx.notify();
                        });
                    });
                });
                self.live = Some(live);
                self.reveal_disclosures_at(line);
            }
            (true, false) => {
                self.discard_new_block();
                self.live = None;
            }
            _ => return,
        }
        self.layout = None;
        self.marked = None;
        self.completion.dismiss();
        cx.notify();
    }

    pub fn live(&self) -> Option<&LivePreview> {
        self.live.as_ref()
    }

    /// Marks from the last reload, until the document is edited.
    pub(crate) fn changes(&self) -> Option<&ChangeMarks> {
        self.changes
            .as_ref()
            .filter(|changes| changes.describes(&self.document))
    }

    pub(crate) fn set_changes(&mut self, changes: Option<ChangeMarks>, cx: &mut Context<Self>) {
        self.changes = changes;
        cx.notify();
    }

    pub fn toggle_metadata(&mut self, cx: &mut Context<Self>) {
        self.metadata_open = !self.metadata_open;
        self.disclosures_changed();
        cx.notify();
    }

    pub fn disclosure_revision(&self) -> u64 {
        self.disclosure_revision
    }

    pub fn disclosure_open(&self, section: &Disclosure) -> bool {
        let id = self.document.ast().blocks[section.start].id;
        self.disclosure_states
            .get(&id)
            .copied()
            .unwrap_or(section.open)
    }

    pub fn toggle_disclosure(&mut self, start: usize, cx: &mut Context<Self>) {
        let ast = self.document.ast();
        let Some(section) = ast
            .disclosures
            .at(start)
            .find(|section| section.start == start)
        else {
            return;
        };
        let open = !self.disclosure_open(section);
        if let Some(live) = &mut self.live
            && !open
            && (ast.blocks[start].line_range.start..ast.blocks[section.end].line_range.end)
                .contains(&live.rows[live.active].lines.start)
        {
            live.editing = false;
            self.layout = None;
        }
        self.disclosure_states.insert(ast.blocks[start].id, open);
        self.disclosures_changed();
        cx.notify();
    }

    pub fn reveal_disclosures_at(&mut self, line: usize) {
        let ast = self.document.ast();
        let next = ast
            .blocks
            .partition_point(|block| block.line_range.start <= line);
        let Some(index) = next.checked_sub(1) else {
            return;
        };
        let mut changed = false;
        for section in ast.disclosures.at(index) {
            if section.start != index
                && line < ast.blocks[section.end].line_range.end
                && !self.disclosure_open(section)
            {
                self.disclosure_states
                    .insert(ast.blocks[section.start].id, true);
                changed = true;
            }
        }
        if changed {
            self.disclosures_changed();
        }
    }

    fn disclosures_changed(&mut self) {
        self.disclosure_revision += 1;
        if let Some(live) = &mut self.live {
            live.list.remeasure();
        }
    }

    pub fn session_position(&self) -> (usize, f32, Option<PreviewPosition>) {
        (
            self.caret,
            self.top_line,
            self.live
                .as_ref()
                .map(LivePreview::position)
                .or(self.restored_preview),
        )
    }

    pub fn restore_position(
        &mut self,
        caret: usize,
        line: f32,
        preview: Option<PreviewPosition>,
        cx: &mut Context<Self>,
    ) {
        let rope = self.document.rope();
        self.caret = rope.char_to_byte(rope.byte_to_char(caret.min(rope.len_bytes())));
        self.anchor = self.caret;
        self.restored_preview = preview;
        self.scroll_to_line(line, cx);
    }

    pub fn set_preview_full_width(&mut self, full_width: bool, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live
            && live.full_width != full_width
        {
            live.full_width = full_width;
            live.reset_height();
            live.list.remeasure();
            cx.notify();
        }
    }

    pub fn set_document(&mut self, document: Document, cx: &mut Context<Self>) {
        self.document = document;
        self.changes = None;
        self.syntax_revision = None;
        self.syntax = Syntax::default();
        self.syntax_task = None;
        self.formulas_ready = false;
        self.formulas_task = None;
        self.imports.clear();
        self.metadata_open = false;
        self.disclosure_states.clear();
        self.disclosures_changed();
        self.anchor = 0;
        self.caret = 0;
        self.marked = None;
        self.completion.reset();
        self.layout = None;
        self.top_line = 0.;
        self.wraps = WrapMap::default();
        self.reveal_source_caret = false;
        self.caret_at_wrap_end = false;
        self.goal_x = None;
        self.selections.clear();
        self.restored_preview = None;
        self.spelling.reset();
        self.refresh_search_document();
        self.forget_new_block();
        if let Some(live) = &mut self.live {
            live.refresh(&self.document);
            live.reset_height();
            live.show_line(0);
            live.editing = self.document.rope().len_bytes() == 0;
        }
        cx.notify();
    }

    /// Takes `text`, the content of the file on disk, which `next` holds parsed. The caret and
    /// the view stay on the same text, and the reload can be undone.
    pub(crate) fn reload(&mut self, text: &str, next: &Document, cx: &mut Context<Self>) {
        let moved = |line: f32| scroll::after_reload(&self.document, next, line);
        let top_line = moved(self.top_line);
        let preview_line = self
            .live
            .as_ref()
            .map(|live| moved(live.top_line() as f32) as usize);
        let (row, column) = self.position();
        let caret_line = moved(row as f32) as usize;

        let revision = self.document.revision();
        self.document.reload(text);
        if let Some(change) = self
            .document
            .last_change()
            .filter(|change| change.before == revision && change.after != revision)
        {
            // Outside the changed text, a position moves with the text around it.
            let follow = |byte: usize| {
                if byte <= change.old.start {
                    Some(byte)
                } else if byte >= change.old.end {
                    Some(byte - change.old.end + change.new_end)
                } else {
                    None
                }
            };
            let rope = self.document.rope();
            let caret = follow(self.caret).unwrap_or_else(|| {
                let line = caret_line.min(rope.len_lines() - 1);
                let text = rope.line(line).to_string();
                let length = text.trim_end_matches(['\r', '\n']).chars().count();
                rope.char_to_byte(rope.line_to_char(line) + column.min(length))
            });
            let selected = follow(self.caret).and(follow(self.anchor));
            (self.caret, self.anchor) = (caret, selected.unwrap_or(caret));
        }
        self.changes = None;
        self.marked = None;
        self.completion.reset();
        self.layout = None;
        self.caret_at_wrap_end = false;
        self.goal_x = None;
        self.forget_new_block();
        self.follow_change();
        self.refresh_search_document();
        let caret_line = self.position().0;
        if let (Some(live), Some(top)) = (&mut self.live, preview_line) {
            live.reload(&self.document, top, caret_line);
        }
        self.scroll_to_line(top_line, cx);
    }

    pub fn top_line(&self) -> f32 {
        self.top_line
    }

    /// The caret's line when it is shown on screen: in the source view, or in the block being
    /// edited in Visual Editing.
    pub(crate) fn visible_caret_line(&self) -> Option<usize> {
        let line = self.document.rope().byte_to_line(self.caret);
        if let Some(live) = &self.live {
            let viewport = live.list.viewport_bounds();
            return (live.editing
                && live.list.bounds_for_item(live.active).is_some_and(|row| {
                    row.top() < viewport.bottom() && row.bottom() > viewport.top()
                }))
            .then_some(line);
        }
        let line_height = LINE_HEIGHT.to_pixels(self.source_rem_size);
        let row = if self.wraps.matches(&self.document) {
            self.wraps.caret_row(
                line,
                self.caret - self.document.rope().line_to_byte(line),
                self.caret_at_wrap_end,
            ) as f32
                - self.wraps.row_at_line(self.top_line)
        } else {
            line as f32 - self.top_line
        };
        let top = TOP.to_pixels(self.source_rem_size) + line_height * row;
        (top + line_height > Pixels::ZERO && top < self.source_height).then_some(line)
    }

    pub fn scroll_to_line(&mut self, line: f32, cx: &mut Context<Self>) {
        self.top_line = if self.wraps.matches(&self.document) {
            let last_row = self.scroll_limit() / LINE_HEIGHT.to_pixels(self.source_rem_size);
            self.wraps
                .line_at_row(self.wraps.row_at_line(line).min(last_row))
        } else {
            line.clamp(
                0.,
                self.document.rope().len_lines().saturating_sub(1) as f32 + 0.999_9,
            )
        };
        self.reveal_source_caret = false;
        cx.notify();
    }

    fn scroll_limit(&self) -> Pixels {
        let content = LINE_HEIGHT.to_pixels(self.source_rem_size) * self.wraps.visual_rows();
        let padding = TOP.to_pixels(self.source_rem_size) * 2.;
        (content + padding - self.source_height).max(Pixels::ZERO)
    }

    pub(crate) fn scrollbar_position(&self) -> (Pixels, Pixels) {
        let offset =
            LINE_HEIGHT.to_pixels(self.source_rem_size) * self.wraps.row_at_line(self.top_line);
        (self.scroll_limit(), offset)
    }

    #[cfg(test)]
    pub(crate) fn viewport_bounds(&self) -> Option<Bounds<Pixels>> {
        self.layout.as_ref().map(|layout| layout.bounds)
    }

    pub(crate) fn scroll_source(&mut self, offset: Pixels, cx: &mut Context<Self>) {
        let limit = self.scroll_limit();
        let offset = offset.clamp(Pixels::ZERO, limit);
        let line = self
            .wraps
            .line_at_row(offset / LINE_HEIGHT.to_pixels(self.source_rem_size));
        if line != self.top_line {
            self.top_line = line;
            self.reveal_source_caret = false;
            cx.emit(SourceScrolled {
                line,
                at_end: offset == limit,
            });
            cx.notify();
        }
    }

    pub fn go_to_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let rope = self.document.rope();
        let line = line.min(rope.len_lines().saturating_sub(1));
        self.scroll_to_line(line as f32, cx);
        self.choose(self.document.rope().line_to_byte(line), false, window, cx);
    }

    pub fn set_theme(&mut self, theme: Palette, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    pub fn position(&self) -> (usize, usize) {
        let rope = self.document.rope();
        let row = rope.byte_to_line(self.caret);
        let col = rope.byte_to_char(self.caret) - rope.line_to_char(row);
        (row, col)
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn choose(&mut self, caret: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_position(caret, false, extend, window, cx);
    }

    fn choose_position(
        &mut self,
        caret: usize,
        wrap_end: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.completion.dismiss();
        self.spelling.typing = false;
        self.caret = caret;
        self.caret_at_wrap_end = wrap_end;
        self.goal_x = None;
        if !extend {
            self.anchor = caret;
        }
        self.reveal_caret();
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    pub fn activate_at(&mut self, byte: usize, window: &mut Window, cx: &mut Context<Self>) {
        let rope = self.document.rope();
        let byte = rope.char_to_byte(rope.byte_to_char(byte.min(rope.len_bytes())));
        window.focus(&self.focus, cx);
        self.choose(byte, false, window, cx);
    }

    pub fn toggle_task(
        &mut self,
        revision: u64,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.revision() != revision {
            return;
        }
        let rope = self.document.rope();
        let Some(marker) = rope.get_byte_slice(range.clone()) else {
            return;
        };
        let replacement = if marker == "[ ]" {
            "x"
        } else if marker == "[x]" || marker == "[X]" {
            " "
        } else {
            return;
        };
        if matches!(
            self.document
                .apply_edit(range.start + 1..range.start + 2, replacement),
            Ok(true)
        ) {
            self.follow_change();
            window.notify_text_input_changed(&self.focus);
            cx.notify();
        }
    }

    fn replace(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Range<usize> {
        self.replace_at(range, text, None, window, cx)
    }

    fn replace_at(
        &mut self,
        range: Range<usize>,
        text: &str,
        caret: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Range<usize> {
        let single_line;
        let text = if self.query && text.contains(['\n', '\r']) {
            single_line = text.replace("\r\n", " ").replace(['\n', '\r'], " ");
            &single_line
        } else {
            text
        };
        let text = self.document.line_ending().normalize(text);
        self.replace_verbatim(range, &text, caret, window, cx)
    }

    /// Like [`Self::replace_at`], keeping the line endings of `text`.
    fn replace_verbatim(
        &mut self,
        range: Range<usize>,
        text: &str,
        caret: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Range<usize> {
        if self.document.rope().get_byte_slice(range.clone()).is_none() {
            return self.selection();
        }
        let start = range.start;
        let old_end = range.end;
        // An edit elsewhere keeps the new block, which no longer needs removing.
        self.forget_new_block_outside(self.document.rope().byte_to_line(start));
        let unedited = self.document.rope().len_bytes() - range.len();
        let before = (self.document.revision(), (self.anchor, self.caret));
        // The steps of a composition are undone at once.
        let composing = self
            .marked
            .as_ref()
            .is_some_and(|marked| marked.start <= start && old_end <= marked.end);
        let edited = if composing {
            self.document.amend_edit(range, text)
        } else {
            self.document.apply_verbatim(range, text)
        };
        let changed = match edited {
            Ok(changed) => changed,
            Err(_) => return self.selection(),
        };
        let end = self.document.rope().len_bytes() - unedited + start;
        if changed {
            self.selections.insert(before.0, before.1);
            self.completion.edit(start, old_end, end);
            self.follow_change();
            self.wraps.update(&self.document, window);
        }
        self.marked = None;
        self.choose(caret.unwrap_or(end).min(end), false, window, cx);
        self.spelling.typing = changed;
        self.layout = None;
        window.notify_text_input_changed(&self.focus);
        start..end
    }

    /// Moves the underlines, the images to insert and the rendered blocks with the last change of
    /// the document.
    fn follow_change(&mut self) {
        self.spelling.follow(&self.document);
        for import in &mut self.imports {
            import.follow(&self.document);
        }
        if let Some(live) = &mut self.live {
            live.refresh(&self.document);
        }
    }

    fn reveal_caret(&mut self) {
        self.keep_new_block_at_caret();
        let row = self.position().0;
        if self.live.is_some() {
            self.reveal_disclosures_at(row);
        }
        if let Some(live) = &mut self.live {
            live.show_line(row);
            return;
        }
        self.reveal_source_caret = !self.query;
    }

    fn incoming_range(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .map(|range| self.byte_range_for_utf16(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection())
    }

    fn byte_range_for_utf16(&self, range: Range<usize>) -> Range<usize> {
        let rope = self.document.rope();
        let len = rope.len_utf16_cu();
        let to_byte = |offset: usize| rope.char_to_byte(rope.utf16_cu_to_char(offset.min(len)));
        to_byte(range.start)..to_byte(range.end.max(range.start))
    }

    fn to_utf16(&self, range: Range<usize>) -> Range<usize> {
        let rope = self.document.rope();
        let offset = |byte| rope.char_to_utf16_cu(rope.byte_to_char(byte));
        offset(range.start)..offset(range.end)
    }

    fn adjacent(&self, caret: usize, right: bool) -> usize {
        let rope = self.document.rope();
        let row = rope.byte_to_line(caret);
        let start = rope.line_to_byte(row);
        if !right && caret == start && row > 0 {
            let previous = rope.line(row - 1).to_string();
            return rope.line_to_byte(row - 1) + previous.trim_end_matches(['\r', '\n']).len();
        }
        let line = rope.line(row).to_string();
        let mut positions = line.grapheme_indices(true).map(|(byte, _)| byte);
        let offset = caret - start;
        if right {
            start + positions.find(|&byte| byte > offset).unwrap_or(line.len())
        } else {
            start
                + positions
                    .take_while(|&byte| byte < offset)
                    .last()
                    .unwrap_or(0)
        }
    }

    pub fn step_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_new_block();
        let changed = if redo {
            self.document.redo()
        } else {
            self.document.undo()
        };
        if changed {
            let changed = self
                .document
                .last_change()
                .map_or(self.caret, |change| change.new_end);
            let (anchor, caret) = self
                .selections
                .get(&self.document.revision())
                .filter(|_| !redo)
                .copied()
                .unwrap_or((changed, changed));
            self.marked = None;
            self.completion.reset();
            self.layout = None;
            self.follow_change();
            self.wraps.update(&self.document, window);
            if self.live.as_ref().is_some_and(|live| !live.editing) {
                self.anchor = caret;
                self.caret = caret;
                self.goal_x = None;
                window.notify_text_selection_changed(&self.focus);
                cx.notify();
            } else {
                self.anchor = anchor;
                self.choose(caret, true, window, cx);
            }
            window.notify_text_input_changed(&self.focus);
        }
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if !self.query
            && let Some(image) = copied_image(&item)
        {
            let image = image.clone();
            self.insert_images(move || Ok(vec![assets::clipboard(&image)?]), window, cx);
        } else if let Some(text) = item.text() {
            self.replace(self.selection(), &text, window, cx);
        }
    }

    pub fn drop_files(
        &mut self,
        files: &ExternalPaths,
        byte: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (images, paths): (Vec<_>, Vec<_>) = files
            .paths()
            .iter()
            .partition(|path| image::ImageFormat::from_path(path).is_ok() && !path.is_dir());
        if !images.is_empty() {
            self.activate_at(byte.unwrap_or(self.caret), window, cx);
            let images: Vec<_> = images.into_iter().cloned().collect();
            self.insert_images(
                move || images.iter().map(|path| assets::dropped(path)).collect(),
                window,
                cx,
            );
        }
        if !paths.is_empty() {
            cx.emit(FilesDropped(paths.into_iter().cloned().collect()));
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if self.close_context_menu(cx) && key.key == "escape" {
            cx.stop_propagation();
            return;
        }
        if self.query && matches!(key.key.as_str(), "up" | "down" | "enter" | "escape" | "tab") {
            return;
        }
        if self.completion_key(key, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        let extend = key.modifiers.shift;
        let selected = self.selection();
        if key.modifiers.control && !key.modifiers.alt {
            match key.key.as_str() {
                "space" if !self.query && self.completion.enabled() => self.refresh_completion(cx),
                "a" => self.select_all(window, cx),
                "left" | "right" => {
                    let target = self.word_boundary(self.caret, key.key == "right");
                    self.choose(target, extend, window, cx);
                }
                "home" => self.choose(0, extend, window, cx),
                "end" => self.choose(self.document.rope().len_bytes(), extend, window, cx),
                "backspace" | "delete" => {
                    let range = if !selected.is_empty() {
                        selected
                    } else if key.key == "delete" {
                        self.caret..self.word_boundary(self.caret, true)
                    } else {
                        self.word_boundary(self.caret, false)..self.caret
                    };
                    self.replace(range, "", window, cx);
                    self.refresh_completion(cx);
                }
                "b" | "i" | "e" | "k" if !self.query && !selected.is_empty() => {
                    let action = match key.key.as_str() {
                        "b" => Markdown::Inline(Inline::Bold),
                        "i" => Markdown::Inline(Inline::Italic),
                        "e" => Markdown::Inline(Inline::Code),
                        _ => Markdown::Inline(Inline::Link),
                    };
                    self.apply_markdown(action, window, cx);
                }
                "c" | "x" if !selected.is_empty() => {
                    self.copy_selection(key.key == "x", window, cx)
                }
                "v" => self.paste(window, cx),
                "z" | "y" => self.step_history(key.key == "y" || extend, window, cx),
                _ => return,
            }
        } else if !key.modifiers.alt && !key.modifiers.platform && !key.modifiers.control {
            match key.key.as_str() {
                "left" | "right" => {
                    let right = key.key == "right";
                    let next = if !extend && !selected.is_empty() {
                        if right { selected.end } else { selected.start }
                    } else {
                        self.adjacent(self.caret, right)
                    };
                    self.choose(next, extend, window, cx);
                }
                "up" | "down" | "pageup" | "pagedown" => {
                    let rows = match key.key.as_str() {
                        "up" => -1,
                        "down" => 1,
                        "pageup" => -self.page_rows(),
                        _ => self.page_rows(),
                    };
                    let (byte, wrap_end, x) = self.move_vertically(rows, window);
                    self.choose_position(byte, wrap_end, extend, window, cx);
                    self.goal_x = Some(x);
                }
                "home" | "end" => {
                    let rope = self.document.rope();
                    let row = self.position().0;
                    let start = rope.line_to_byte(row);
                    let line = rope.line(row).to_string();
                    let byte = if key.key == "home" {
                        start
                    } else {
                        start + line.trim_end_matches(['\n', '\r']).len()
                    };
                    self.choose(byte, extend, window, cx);
                }
                "backspace" | "delete" => {
                    let range = if selected.is_empty() {
                        if key.key == "delete" {
                            self.caret..self.adjacent(self.caret, true)
                        } else if let Some(pair) = self.empty_pair() {
                            pair
                        } else {
                            self.adjacent(self.caret, false)..self.caret
                        }
                    } else {
                        selected
                    };
                    self.replace(range, "", window, cx);
                    self.refresh_completion(cx);
                }
                "enter" if !extend && self.on_empty_new_block() => self.close_block(window, cx),
                "enter" => {
                    if !extend
                        && selected.is_empty()
                        && let Some((range, text)) =
                            markdown::continue_list(&self.document, self.caret)
                    {
                        self.replace(range, &text, window, cx);
                    } else if extend || !selected.is_empty() || !self.complete_block(window, cx) {
                        self.replace(selected, "\n", window, cx);
                    }
                }
                "escape" if self.live.as_ref().is_some_and(|live| live.editing) => {
                    self.close_block(window, cx);
                }
                "tab" if self.selects_lines() => self.indent_selection(extend, window, cx),
                "tab" => {
                    if let Some(edit) = table::tab(&self.document, self.caret, extend) {
                        self.replace_at(edit.range, &edit.markdown, Some(edit.caret), window, cx);
                    } else if !extend {
                        self.replace(selected, "    ", window, cx);
                    } else {
                        return;
                    }
                }
                _ => return,
            }
        } else {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    /// The rows a page key moves by.
    fn page_rows(&self) -> isize {
        let height = self.live.as_ref().map_or(self.source_height, |live| {
            live.list.viewport_bounds().size.height
        });
        ((height / LINE_HEIGHT.to_pixels(self.source_rem_size)) as isize - 1).max(1)
    }

    /// The position `rows` below the caret, or above when negative, whether it ends a wrapped
    /// row, and the horizontal position that the move and the next ones aim at.
    fn move_vertically(&self, rows: isize, window: &Window) -> (usize, bool, Pixels) {
        let rope = self.document.rope();
        let wrapped = !self.query && self.live.is_none() && self.wraps.matches(&self.document);
        let line = rope.byte_to_line(self.caret);
        let offset = self.caret - rope.line_to_byte(line);
        let (row, count) = if wrapped {
            (
                self.wraps.caret_row(line, offset, self.caret_at_wrap_end),
                self.wraps.visual_rows(),
            )
        } else {
            (line, rope.len_lines())
        };
        // The part of a line shown on `row`: its start, its shape and whether the line goes on.
        let shaped = |line: usize, row: usize| {
            let text = std::borrow::Cow::from(rope.line(line));
            let text = text.trim_end_matches(['\r', '\n']);
            let segment = if wrapped {
                self.wraps.segment(line, row, text.len())
            } else {
                0..text.len()
            };
            let content = self.shape(&text[segment.clone()], self.theme.foreground, window);
            (segment.start, content, segment.end < text.len())
        };
        let x = self.goal_x.unwrap_or_else(|| {
            let (start, content, _) = shaped(line, row);
            content.x_for_index(offset.saturating_sub(start).min(content.text.len()))
        });
        let target = row.saturating_add_signed(rows).min(count - 1);
        if target == row {
            return (self.caret, self.caret_at_wrap_end, x);
        }
        let line = if wrapped {
            self.wraps.line_for_row(target)
        } else {
            target
        };
        let (start, content, wraps) = shaped(line, target);
        let offset = content.closest_index_for_x(x);
        (
            rope.line_to_byte(line) + start + offset,
            wraps && offset == content.text.len(),
            x,
        )
    }

    /// Whether the selection covers a line break, which Tab then indents instead of replacing.
    fn selects_lines(&self) -> bool {
        let rope = self.document.rope();
        rope.byte_to_line(self.anchor) != rope.byte_to_line(self.caret)
    }

    fn indent_selection(&mut self, outdent: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (range, text, selection) =
            markdown::indent_lines(&self.document, self.selection(), outdent);
        let (anchor, caret) = if self.caret < self.anchor {
            (selection.end, selection.start)
        } else {
            (selection.start, selection.end)
        };
        self.replace_verbatim(range, &text, None, window, cx);
        self.anchor = anchor;
        self.choose(caret, true, window, cx);
    }

    fn byte_at(&self, position: Point<Pixels>) -> Option<(usize, bool)> {
        let layout = self.layout.as_ref()?;
        let line = layout
            .lines
            .iter()
            .find(|line| position.y < line.origin.y + layout.line_height)
            .or_else(|| layout.lines.last())?;
        let offset = line.content.closest_index_for_x(position.x - line.origin.x);
        Some((
            line.offset + offset,
            line.ends_at_wrap && offset == line.content.text.len(),
        ))
    }

    /// The start of the character under `position`, unlike the caret position of [`Self::byte_at`].
    fn character_at(&self, position: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let line = layout.lines.iter().find(|line| {
            (line.origin.y..line.origin.y + layout.line_height).contains(&position.y)
        })?;
        let x = position.x - line.origin.x;
        (x >= Pixels::ZERO)
            .then(|| line.content.index_for_x(x))
            .flatten()
            .map(|index| line.offset + index)
    }

    /// Whether the code blocks, and with `source` the whole source, need a new analysis.
    pub fn needs_syntax(&self, source: bool) -> bool {
        self.syntax_revision != Some(self.document.revision()) || source && !self.syntax_source
    }
    /// Typesets the formulas of a document that a rendered view starts to show, so that scrolling
    /// to them does not wait for Typst. Those already on screen, or edited later, are typeset as
    /// they are drawn, since showing their source meanwhile would move the text around them.
    pub fn prepare_formulas(&mut self, cx: &mut Context<Self>) {
        if !mden_math::ENABLED || std::mem::replace(&mut self.formulas_ready, true) {
            return;
        }
        let formulas = self.document.ast().blocks.iter().flat_map(|block| {
            block.events().iter().filter_map(|span| match span.event {
                Event::InlineMath(latex) => Some((latex.to_string(), false)),
                Event::DisplayMath(latex) => Some((latex.to_string(), true)),
                _ => None,
            })
        });
        let formulas: Vec<_> = formulas.take(PREPARED_FORMULAS).collect();
        if !formulas.is_empty() {
            self.formulas_task = Some(cx.background_spawn(async move {
                for (latex, display) in formulas {
                    let _ = mden_math::render(&latex, display);
                    // Closing the document stops here.
                    futures_lite::future::yield_now().await;
                }
            }));
        }
    }

    pub fn prepare_syntax(&mut self, source: bool, cx: &mut Context<Self>) {
        let revision = self.document.revision();
        self.syntax_revision = Some(revision);
        self.syntax_source = source;
        self.syntax_task = None;
        let analysis = self.syntax.prepare(&self.document, source);
        if analysis.is_empty() {
            return;
        }
        self.syntax_task = Some(cx.spawn(async move |editor, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(75))
                .await;
            let syntax = cx.background_spawn(async move { analysis.analyse() }).await;
            let _ = editor.update(cx, |editor, cx| {
                if editor.document.revision() == revision {
                    editor.syntax.finish(&editor.document, syntax);
                    cx.notify();
                }
            });
        }));
    }

    fn shape(&self, value: &str, color: u32, window: &Window) -> ShapedLine {
        self.shape_at(value, color, None, window)
    }
    fn shape_at(
        &self,
        value: &str,
        color: u32,
        offset: Option<usize>,
        window: &Window,
    ) -> ShapedLine {
        let family = if self.query {
            INTERFACE_FONT
        } else {
            MONOSPACE
        };
        let run = TextRun {
            len: value.len(),
            font: gpui::font(family),
            color: rgb(color).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(offset) = offset.filter(|_| !self.needs_syntax(true)) {
            self.syntax.runs(offset, value, run, self.theme)
        } else {
            vec![run]
        };
        let runs = match offset {
            Some(offset) if !self.query => self.underline_misspellings(runs, offset, value.len()),
            _ => runs,
        };
        let runs = match offset {
            Some(offset) => self.underline_composition(runs, offset, value.len()),
            None => runs,
        };
        window.text_system().shape_line(
            value.to_owned().into(),
            FONT_SIZE.to_pixels(window.rem_size()),
            &runs,
            None,
        )
    }

    fn line_color(&self, offset: usize) -> u32 {
        match self
            .document
            .ast()
            .block_at_byte(offset)
            .map(|block| block.kind)
        {
            Some(BlockKind::Heading) => self.theme.accent,
            Some(BlockKind::CodeBlock) => self.theme.foreground,
            Some(BlockKind::BlockQuote | BlockKind::Callout(_)) => self.theme.muted,
            _ => self.theme.foreground,
        }
    }

    pub(crate) fn minimap_width(&self, width: Pixels, rem_size: Pixels) -> Pixels {
        if self.minimap {
            (width * 0.15).min(rems(6.5).to_pixels(rem_size))
        } else {
            Pixels::ZERO
        }
    }

    pub(crate) fn minimap_height(&self, available: Pixels) -> Pixels {
        available.min(rems(0.15625).to_pixels(self.source_rem_size) * self.wraps.visual_rows())
    }

    pub(crate) fn paint_minimap(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let rows = self.wraps.visual_rows();
        let height = bounds.size.height;
        if rows == 0 || height <= Pixels::ZERO || !self.wraps.matches(&self.document) {
            return;
        }
        // Sample at most one wrapped row per pixel, even on very large documents.
        let samples = rows.min((height / gpui::px(1.)).ceil() as usize);
        let step = height / samples as f32;
        let ink = (step * 0.62).max(gpui::px(1.));
        let rope = self.document.rope();
        let columns = self.wraps.columns().clamp(1, 256);
        let column =
            (bounds.size.width / (columns + 6) as f32).min(rems(0.07).to_pixels(window.rem_size()));
        let highlighted = !self.needs_syntax(true);
        for index in 0..samples {
            let row = index * rows / samples;
            let line = self.wraps.line_for_row(row);
            let text = rope.line(line);
            let segment = self.wraps.segment(line, row, text.len_bytes());
            let line_start = rope.line_to_byte(line);
            let offset = line_start + segment.start;
            let base = self.line_color(line_start);
            let mut colors = self.syntax.minimap_colors(offset, base, self.theme);
            let y = bounds.top() + step * index as f32;
            let mut run = None;
            let mut byte = offset;
            for (x, ch) in text
                .byte_slice(segment)
                .chars()
                .take(columns)
                .chain([' '])
                .enumerate()
            {
                let color =
                    (!ch.is_whitespace()).then(|| if highlighted { colors(byte) } else { base });
                byte += ch.len_utf8();
                if let Some((left, previous)) = run {
                    if color == Some(previous) {
                        continue;
                    }
                    let origin = point(bounds.left() + column * (left + 3), y);
                    let opacity = if previous == self.theme.foreground {
                        0.45
                    } else {
                        0.85
                    };
                    window.paint_quad(fill(
                        Bounds::new(origin, size(column * (x - left), ink)),
                        rgb(previous).opacity(opacity),
                    ));
                }
                run = color.map(|value| (x, value));
            }
        }
    }

    fn source_layout(&mut self, bounds: Bounds<Pixels>, window: &Window) -> EditorLayout {
        let rem_size = window.rem_size();
        let gutter = GUTTER.to_pixels(rem_size);
        let padding = TOP.to_pixels(rem_size);
        let line_height = LINE_HEIGHT.to_pixels(rem_size);
        let right_inset = (TRACK_WIDTH + rems(0.3125)).to_pixels(rem_size)
            + self.minimap_width(bounds.size.width, rem_size);
        let width = (bounds.size.width - gutter - right_inset).max(RULE_WIDTH.to_pixels(rem_size));
        self.source_height = bounds.size.height;
        self.source_rem_size = rem_size;
        self.wraps.prepare(&self.document, width, window);
        let rope = self.document.rope();
        let caret_line = rope.byte_to_line(self.caret);
        let caret_row = self.wraps.caret_row(
            caret_line,
            self.caret - rope.line_to_byte(caret_line),
            self.caret_at_wrap_end,
        );
        let mut scroll = line_height * self.wraps.row_at_line(self.top_line);
        if std::mem::take(&mut self.reveal_source_caret) {
            let top = line_height * caret_row + padding;
            scroll = scroll.clamp(top + line_height - self.source_height.max(line_height), top);
        }
        scroll = scroll.clamp(Pixels::ZERO, self.scroll_limit());
        self.top_line = self.wraps.line_at_row(scroll / line_height);
        let origin = bounds.top() + padding - scroll;
        let first = ((scroll - padding) / line_height).floor().max(0.) as usize;
        let visible = (bounds.size.height / line_height).ceil() as usize + 2;
        let end = (first + visible).min(self.wraps.visual_rows());
        let first_line = self.wraps.line_for_row(first);
        let mut lines = Vec::with_capacity(end.saturating_sub(first));
        for (number, line) in rope
            .lines_at(first_line)
            .enumerate()
            .map(|(index, line)| (first_line + index, line))
        {
            let start = self.wraps.first_row(number);
            if start >= end {
                break;
            }
            let next = self.wraps.first_row(number + 1).min(end);
            let offset = rope.line_to_byte(number);
            let text = std::borrow::Cow::from(line);
            let text = text.trim_end_matches(['\r', '\n']);
            let color = self.line_color(offset);
            for row in first.max(start)..next {
                let segment = self.wraps.segment(number, row, text.len());
                lines.push(PaintedLine {
                    number,
                    visual_row: row,
                    offset: offset + segment.start,
                    origin: point(bounds.left() + gutter, origin + line_height * row),
                    ends_at_wrap: segment.end < text.len(),
                    content: self.shape_at(
                        &text[segment.clone()],
                        color,
                        Some(offset + segment.start),
                        window,
                    ),
                    line_number: (row == start).then(|| {
                        self.shape(&(number + 1).to_string(), self.theme.line_number, window)
                    }),
                });
            }
        }
        EditorLayout {
            bounds,
            lines,
            scroll,
            caret_row,
            line_height,
        }
    }

    fn layout(&mut self, bounds: Bounds<Pixels>, window: &Window) -> EditorLayout {
        if !self.query && self.live.is_none() {
            return self.source_layout(bounds, window);
        }
        let rope = self.document.rope();
        let rem_size = window.rem_size();
        let line_height = LINE_HEIGHT.to_pixels(rem_size);
        let (rows, scroll, padding) = if let Some(live) = &self.live {
            let rows = live.rows[live.active].lines.clone();
            let caret = line_height * self.position().0.saturating_sub(rows.start);
            let height = bounds.size.height;
            let limit = (line_height * rows.len() - height).max(Pixels::ZERO);
            let scroll = live
                .scroll
                .clamp(caret + line_height - height.max(line_height), caret);
            (rows, scroll.clamp(Pixels::ZERO, limit), Pixels::ZERO)
        } else {
            (
                0..rope.len_lines(),
                Pixels::ZERO,
                self.query_top.to_pixels(rem_size),
            )
        };
        let clip = if self.live.is_some() {
            bounds.intersect(&window.content_mask().bounds)
        } else {
            bounds
        };
        let origin = bounds.top() + padding - scroll;
        let first = rows.start + ((clip.top() - origin) / line_height).floor().max(0.) as usize;
        let visible = (clip.size.height / line_height).ceil().max(0.) as usize + 2;
        let mut lines = Vec::with_capacity(visible);
        let mut inline_scroll_x = Pixels::ZERO;
        for row in first..first.saturating_add(visible).min(rows.end) {
            let offset = rope.line_to_byte(row);
            let text = rope.line(row).to_string();
            let text = text.trim_end_matches(['\r', '\n']);
            let content = self.shape_at(text, self.line_color(offset), Some(offset), window);
            if (offset..=offset + text.len()).contains(&self.caret) {
                let caret_x = content.x_for_index(self.caret - offset);
                inline_scroll_x =
                    (caret_x - (bounds.size.width - rem_size).max(Pixels::ZERO)).max(Pixels::ZERO);
            }
            lines.push(PaintedLine {
                number: row,
                visual_row: row,
                offset,
                origin: point(
                    bounds.left() + rems(0.375).to_pixels(rem_size),
                    origin + line_height * (row - rows.start),
                ),
                content,
                line_number: None,
                ends_at_wrap: false,
            });
        }
        for line in &mut lines {
            line.origin.x -= inline_scroll_x;
        }
        EditorLayout {
            bounds,
            lines,
            scroll,
            caret_row: self.position().0,
            line_height,
        }
    }

    fn paint(&self, layout: &EditorLayout, window: &mut Window, cx: &mut gpui::App) {
        let selected = self.selection();
        let marks = self.search_marks();
        // The selected match stands out from the others instead of looking like a selection.
        let selection_color = if marks.as_ref().is_some_and(|marks| marks.current.is_some()) {
            self.theme.search_current
        } else {
            self.theme.selection
        };
        let focused = self.focus.is_focused(window);
        let current_line = self.position().0;
        let line_height = layout.line_height;
        let rem_size = window.rem_size();
        let caret_inset = rems(0.1875).to_pixels(rem_size);
        let caret_width = rems(0.09375).to_pixels(rem_size);
        for line in &layout.lines {
            if line.number == current_line && !self.query {
                window.paint_quad(fill(
                    Bounds::new(
                        point(layout.bounds.left(), line.origin.y),
                        size(layout.bounds.size.width, line_height),
                    ),
                    self.theme.active_line(),
                ));
            }
            let start = line.offset;
            let end = line.offset + line.content.text.len();
            for found in marks.iter().flat_map(|marks| marks.within(start..end + 1)) {
                if marks.as_ref().is_some_and(|marks| marks.is_current(found)) {
                    continue;
                }
                let left = line.x(found.start);
                // A match running over the line break shows a sliver past the end of the line.
                let right = if found.end > end && !line.ends_at_wrap {
                    line.x(end) + rems(0.25).to_pixels(rem_size)
                } else {
                    line.x(found.end)
                };
                window.paint_quad(fill(
                    Bounds::new(
                        point(left, line.origin.y),
                        size((right - left).max(Pixels::ZERO), line_height),
                    ),
                    rgb(self.theme.search),
                ));
            }
            if selected.start < end && selected.end > start {
                let left = line.x(selected.start);
                let right = line.x(selected.end);
                window.paint_quad(fill(
                    Bounds::new(
                        point(left.min(right), line.origin.y),
                        size((right - left).abs(), line_height),
                    ),
                    rgb(selection_color),
                ));
            }
            let _ = line
                .content
                .paint(line.origin, line_height, TextAlign::Left, None, window, cx);
            if focused && selected.is_empty() && line.visual_row == layout.caret_row {
                window.paint_quad(fill(
                    Bounds::new(
                        point(line.x(self.caret), line.origin.y + caret_inset),
                        size(caret_width, line_height - caret_inset * 2.),
                    ),
                    rgb(self.theme.accent),
                ));
            }
        }
        if self.query || self.live.is_some() {
            return;
        }
        window.paint_quad(fill(
            Bounds::new(
                layout.bounds.origin,
                size(
                    (GUTTER - rems(0.5)).to_pixels(rem_size),
                    layout.bounds.size.height,
                ),
            ),
            rgb(self.theme.background),
        ));
        for line in &layout.lines {
            let Some(number) = &line.line_number else {
                continue;
            };
            let origin = point(
                layout.bounds.left() + (GUTTER - rems(1.3125)).to_pixels(rem_size) - number.width,
                line.origin.y,
            );
            let _ = number.paint(origin, line_height, TextAlign::Left, None, window, cx);
        }
        if let Some(changes) = self.changes() {
            self.paint_changes(changes, layout, window);
        }
    }

    /// Marks the lines changed by the last reload between the line numbers and the text.
    fn paint_changes(&self, changes: &ChangeMarks, layout: &EditorLayout, window: &mut Window) {
        let rem_size = window.rem_size();
        let line_height = layout.line_height;
        let width = rems(MARK_WIDTH).to_pixels(rem_size);
        let left = layout.bounds.left() + (GUTTER - CHANGE_MARK_RIGHT).to_pixels(rem_size);
        let inset = rems(0.125).to_pixels(rem_size);
        let bar = |kind: ChangeKind, top: Pixels, bottom: Pixels, window: &mut Window| {
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(left, top + inset),
                        size(width, (bottom - top - inset * 2.).max(width)),
                    ),
                    rgb(kind.color(self.theme)),
                )
                .corner_radii(width / 2.),
            );
        };
        let rule = |y: Pixels, window: &mut Window| {
            let overhang = rems((REMOVAL_WIDTH - MARK_WIDTH) / 2.).to_pixels(rem_size);
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(left - overhang, y - width / 2.),
                        size(rems(REMOVAL_WIDTH).to_pixels(rem_size), width),
                    ),
                    rgb(ChangeKind::Removed.color(self.theme)),
                )
                .corner_radii(width / 2.),
            );
        };
        // Join the rows of consecutive lines changed the same way into one bar.
        let mut run: Option<(ChangeKind, Pixels, Pixels)> = None;
        let last_line = self.document.rope().len_lines().saturating_sub(1);
        for line in &layout.lines {
            let top = line.origin.y;
            let kind = changes.line(line.number);
            match (&mut run, kind) {
                (Some((current, _, bottom)), Some(kind)) if *current == kind && *bottom == top => {
                    *bottom = top + line_height;
                }
                (_, kind) => {
                    if let Some((kind, top, bottom)) = run.take() {
                        bar(kind, top, bottom, window);
                    }
                    run = kind.map(|kind| (kind, top, top + line_height));
                }
            }
            if line.line_number.is_some() && changes.removed_above(line.number) {
                rule(top, window);
            }
            // A removal at the end of a file without a final line break.
            if line.number == last_line
                && !line.ends_at_wrap
                && changes.removed_above(last_line + 1)
            {
                rule(top + line_height, window);
            }
        }
        if let Some((kind, top, bottom)) = run {
            bar(kind, top, bottom, window);
        }
    }
}

impl EventEmitter<SourceScrolled> for SourceEditor {}
impl EventEmitter<ImageError> for SourceEditor {}
impl EventEmitter<FilesDropped> for SourceEditor {}
impl EventEmitter<NavigateToLine> for SourceEditor {}
impl EventEmitter<OpenMarkdownLink> for SourceEditor {}

impl Focusable for SourceEditor {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SourceEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(live) = &mut self.live {
            live.set_rem_size(window.rem_size());
        }
        let entity = cx.entity();
        let target = self
            .live
            .as_ref()
            .map(|live| ScrollTarget::List(live.list.clone(), None))
            .or_else(|| (!self.query).then(|| ScrollTarget::Source(entity.clone())));
        let body: AnyElement = if let Some(live) = &self.live {
            reader::preview(
                entity.clone(),
                live.list.clone(),
                self.theme,
                self.focus.is_focused(window),
                (!live.full_width).then_some(reader::READING_COLUMN_WIDTH),
            )
            .into_any_element()
        } else {
            Self::surface(entity.clone(), !self.query).into_any_element()
        };
        let live = self.live.is_some();
        let insertion = self.insertion_control(window, cx);
        div()
            .id("editor-pane")
            .relative()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::key_down))
            .when(live, |pane| {
                pane.on_mouse_move(
                    cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                        if event.pressed_button.is_none() {
                            this.hover_gaps(event.position, window, cx);
                        }
                    }),
                )
                .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                    if !hovered {
                        this.leave_gaps(window, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                        if this.outside_flow(event.position, window) {
                            this.close_block(window, cx);
                        }
                    }),
                )
            })
            .child(body)
            .children(insertion)
            .when_some(self.completion_popup(window, cx), |pane, popup| {
                pane.child(popup)
            })
            .children(self.editor_menu(cx))
            .when_some(target, |pane, target| {
                let id = if self.live.is_some() {
                    "preview-scrollbar"
                } else {
                    "source-scrollbar"
                };
                pane.child(
                    scrollbar((id, entity.entity_id()), Axis::Vertical, target, self.theme)
                        .smooth_wheel(),
                )
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        let editor = entity.read(cx);
                        let input_bounds = editor
                            .layout
                            .as_ref()
                            .map_or(bounds, |layout| layout.bounds);
                        window.handle_input(
                            &editor.focus,
                            ElementInputHandler::new(input_bounds, entity.clone()),
                            cx,
                        );
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size(RULE_WIDTH),
            )
    }
}

impl SourceEditor {
    pub fn surface(entity: gpui::Entity<Self>, accept_file_drop: bool) -> impl IntoElement {
        let down = entity.clone();
        let secondary = entity.clone();
        let scroll = entity.clone();
        let drop = entity.clone();
        let painter = entity.clone();
        div()
            .id("source-editor")
            .size_full()
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                move |event: &gpui::MouseDownEvent, window, cx| {
                    down.update(cx, |this, cx| {
                        this.press(
                            event.position,
                            event.click_count,
                            event.modifiers.shift,
                            window,
                            cx,
                        )
                    });
                },
            )
            .on_mouse_down(
                MouseButton::Right,
                move |event: &gpui::MouseDownEvent, window, cx| {
                    secondary.update(cx, |this, cx| {
                        this.secondary_click(event.position, window, cx)
                    });
                    cx.stop_propagation();
                },
            )
            .on_scroll(move |event: &gpui::ScrollEvent, _, cx| {
                scroll.update(cx, |this, cx| {
                    if this.query || this.live.is_some() {
                        return;
                    }
                    let delta = event
                        .delta
                        .pixel_delta(LINE_HEIGHT.to_pixels(this.source_rem_size))
                        .y;
                    this.scroll_source(this.scrollbar_position().1 - delta, cx);
                });
            })
            .when(accept_file_drop, |surface| {
                surface.on_drop(move |files: &ExternalPaths, window, cx| {
                    drop.update(cx, |this, cx| {
                        let byte = this.byte_at(window.mouse_position()).map(|(byte, _)| byte);
                        this.drop_files(files, byte, window, cx);
                    });
                })
            })
            .child(
                canvas(
                    move |bounds, window, cx| {
                        entity.update(cx, |editor, _| editor.layout(bounds, window))
                    },
                    move |bounds, layout, window, cx| {
                        follow_drag(painter.clone(), bounds, window);
                        painter.update(cx, |editor, cx| {
                            editor.paint(&layout, window, cx);
                            editor.position_completion(&layout, cx);
                            if let Some(live) = &mut editor.live {
                                live.height = Some(bounds.size.height);
                                live.scroll = layout.scroll;
                            }
                            editor.layout = Some(layout);
                        });
                    },
                )
                .size_full(),
            )
    }
}

impl EntityInputHandler for SourceEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.byte_range_for_utf16(range);
        *actual = Some(self.to_utf16(bytes.clone()));
        self.document
            .rope()
            .get_byte_slice(bytes)
            .map(|slice| slice.to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.to_utf16(self.selection()),
            reversed: self.caret < self.anchor,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bytes = self.byte_range_for_utf16(range);
        self.anchor = bytes.start;
        self.choose(bytes.end, true, window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.document.rope().len_utf16_cu())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = !self.query
            && self.completion.enabled()
            && range.is_none()
            && self.marked.is_none()
            && text.chars().count() == 1;
        if !typed || !self.selection().is_empty() || !self.paired_input(text, window, cx) {
            self.replace(self.incoming_range(range), text, window, cx);
        }
        if typed {
            self.refresh_completion(cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inserted = self.replace(self.incoming_range(range), text, window, cx);
        if !inserted.is_empty() {
            self.marked = Some(inserted.clone());
            if let Some(selection) = selection {
                let inserted_utf16 = self.to_utf16(inserted);
                let relative = |index| {
                    inserted_utf16
                        .start
                        .saturating_add(index)
                        .min(inserted_utf16.end)
                };
                self.set_selected_text_range(
                    relative(selection.start)..relative(selection.end),
                    window,
                    cx,
                );
            }
            window.notify_text_input_changed(&self.focus);
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let bytes = self.byte_range_for_utf16(range);
        let rope = self.document.rope();
        let row_at = |byte| {
            let line = rope.byte_to_line(byte);
            if !self.query && self.live.is_none() && self.wraps.matches(&self.document) {
                self.wraps.caret_row(
                    line,
                    byte - rope.line_to_byte(line),
                    byte == self.caret && self.caret_at_wrap_end,
                )
            } else {
                line
            }
        };
        let layout = self.layout.as_ref()?;
        let line = layout
            .lines
            .iter()
            .find(|line| line.visual_row == row_at(bytes.start))?;
        let end = layout
            .lines
            .iter()
            .find(|line| line.visual_row == row_at(bytes.end))
            .unwrap_or(line);
        Some(Bounds::from_corners(
            point(line.x(bytes.start).min(end.x(bytes.end)), line.origin.y),
            point(
                line.x(bytes.start).max(end.x(bytes.end)),
                end.origin.y + layout.line_height,
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (byte, _) = self.byte_at(point)?;
        Some(self.to_utf16(byte..byte).start)
    }
}

/// The image of `item`, unless it comes with text, as when a spreadsheet copies cells.
fn copied_image(item: &ClipboardItem) -> Option<&gpui::Image> {
    let mut image = None;
    for entry in item.entries() {
        match entry {
            ClipboardEntry::String(text) if !text.text().is_empty() => return None,
            ClipboardEntry::Image(found) => image = image.or(Some(found)),
            _ => {}
        }
    }
    image
}

/// Follows a drag selection anywhere in the window, scrolling when the pointer leaves `bounds`.
fn follow_drag(entity: gpui::Entity<SourceEditor>, bounds: Bounds<Pixels>, window: &mut Window) {
    let dragged = entity.clone();
    window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
        if phase != gpui::DispatchPhase::Bubble {
            return;
        }
        dragged.update(cx, |this, cx| {
            if this.selecting.is_none() {
                return;
            }
            if !event.dragging() {
                this.selecting = None;
                return;
            }
            let viewport = this
                .live
                .as_ref()
                .map_or(bounds, |live| live.list.viewport_bounds());
            let y = event.position.y;
            let distance = if y < viewport.top() {
                y - viewport.top()
            } else if y > viewport.bottom() {
                y - viewport.bottom()
            } else {
                Pixels::ZERO
            };
            if distance != Pixels::ZERO {
                if let Some(live) = &this.live {
                    live.list.scroll_by(distance);
                } else if !this.query {
                    this.scroll_source(this.scrollbar_position().1 + distance, cx);
                }
            }
            this.drag_to(event.position, window, cx);
        });
    });
    window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
        if phase == gpui::DispatchPhase::Bubble && event.button == MouseButton::Left {
            entity.update(cx, |this, _| this.selecting = None);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_text_comes_before_the_image_copied_with_it() {
        let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1]);
        let mut item = ClipboardItem::new_image(&image);
        assert!(copied_image(&item).is_some());
        item.entries
            .extend(ClipboardItem::new_string("A1\tB1".into()).into_entries());
        assert!(copied_image(&item).is_none());
    }
}
