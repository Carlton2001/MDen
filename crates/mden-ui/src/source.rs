use std::{fs, ops::Range, path::PathBuf, rc::Rc};

use gpui::{
    AnyElement, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, ElementInputHandler,
    EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, Pixels, Point, ShapedLine, TextAlign, TextRun, UTF16Selection, Window, canvas,
    div, fill, point, prelude::*, px, rgb, size,
};
use mden_core::{BlockKind, Document};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    assets,
    live::LivePreview,
    reader,
    syntax::Syntax,
    table,
    theme::{MONOSPACE, Palette},
};

pub(crate) const LINE_HEIGHT: f32 = 23.;
const GUTTER: f32 = 61.;
const TOP: f32 = 9.;

pub(crate) struct SourceScrolled(pub f32);
pub(crate) struct ImageError(pub String);

pub(crate) struct SourceEditor {
    document: Document,
    theme: Palette,
    focus: FocusHandle,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    scroll_y: Pixels,
    scroll_x: Pixels,
    selecting: bool,
    layout: Option<EditorLayout>,
    query: bool,
    split_scroll: bool,
    live: Option<LivePreview>,
    assets_dir: PathBuf,
}

struct EditorLayout {
    bounds: Bounds<Pixels>,
    lines: Vec<PaintedLine>,
    scroll: Pixels,
}

struct PaintedLine {
    number: usize,
    offset: usize,
    origin: Point<Pixels>,
    content: ShapedLine,
    line_number: Option<ShapedLine>,
}

impl SourceEditor {
    pub fn new(document: Document, theme: Palette, cx: &mut Context<Self>) -> Self {
        Self {
            document,
            theme,
            focus: cx.focus_handle(),
            anchor: 0,
            caret: 0,
            marked: None,
            scroll_y: px(0.),
            scroll_x: px(0.),
            selecting: false,
            layout: None,
            query: false,
            split_scroll: false,
            live: None,
            assets_dir: assets::default_directory(),
        }
    }

    pub fn query(theme: Palette, cx: &mut Context<Self>) -> Self {
        Self {
            query: true,
            ..Self::new(Document::new("", None), theme, cx)
        }
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    pub fn with_assets(mut self, directory: PathBuf) -> Self {
        self.assets_dir = directory;
        self
    }

    pub fn set_live(&mut self, syntax: Option<Rc<Syntax>>, line: usize, cx: &mut Context<Self>) {
        match (self.live.is_some(), syntax) {
            (false, Some(syntax)) => {
                let rope = self.document.rope();
                let line = line.min(rope.len_lines() - 1);
                if self.position().0 != line {
                    self.caret = rope.line_to_byte(line);
                    self.anchor = self.caret;
                }
                let live = LivePreview::new(&self.document, syntax, line);
                let entity = cx.weak_entity();
                live.list.set_scroll_handler(move |_, _, cx| {
                    let entity = entity.clone();
                    cx.defer(move |cx| {
                        let _ = entity.update(cx, |_, cx| cx.notify());
                    });
                });
                self.live = Some(live);
            }
            (true, None) => self.live = None,
            _ => return,
        }
        self.layout = None;
        self.marked = None;
        cx.notify();
    }

    pub fn live(&self) -> Option<&LivePreview> {
        self.live.as_ref()
    }

    pub fn set_document(&mut self, document: Document, cx: &mut Context<Self>) {
        self.document = document;
        self.anchor = 0;
        self.caret = 0;
        self.marked = None;
        self.layout = None;
        self.scroll_y = px(0.);
        self.scroll_x = px(0.);
        if let Some(live) = &mut self.live {
            live.refresh(&self.document);
            live.height = None;
            live.show_line(0);
            live.editing = self.document.rope().len_bytes() == 0;
        }
        cx.notify();
    }

    pub fn top_line(&self) -> f32 {
        f32::from(self.scroll_y) / LINE_HEIGHT
    }

    pub fn scroll_to_line(&mut self, line: f32, cx: &mut Context<Self>) {
        self.scroll_y = px(line * LINE_HEIGHT).clamp(px(0.), self.scroll_limit());
        cx.notify();
    }

    pub fn set_split_scroll(&mut self, split: bool, cx: &mut Context<Self>) {
        if self.split_scroll != split {
            self.split_scroll = split;
            self.scroll_y = self.scroll_y.min(self.scroll_limit());
            cx.notify();
        }
    }

    fn scroll_limit(&self) -> Pixels {
        let count = self.document.rope().len_lines() as f32;
        let height = self
            .layout
            .as_ref()
            .map_or(px(0.), |layout| layout.bounds.size.height);
        if self.split_scroll {
            px((count - 1.) * LINE_HEIGHT)
        } else {
            (px(count * LINE_HEIGHT + TOP * 2.) - height).max(px(0.))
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
        self.caret = caret;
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
            self.refresh_live();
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
        if self.document.rope().get_byte_slice(range.clone()).is_none() {
            return self.selection();
        }
        let start = range.start;
        let unedited = self.document.rope().len_bytes() - range.len();
        let single_line;
        let text = if self.query && text.contains(['\n', '\r']) {
            single_line = text.replace("\r\n", " ").replace(['\n', '\r'], " ");
            &single_line
        } else {
            text
        };
        match self.document.apply_edit(range, text) {
            Ok(true) => self.refresh_live(),
            Ok(false) => {}
            Err(_) => return self.selection(),
        }
        let end = self.document.rope().len_bytes() - unedited + start;
        self.marked = None;
        self.choose(caret.unwrap_or(end).min(end), false, window, cx);
        self.layout = None;
        window.notify_text_input_changed(&self.focus);
        start..end
    }

    fn refresh_live(&mut self) {
        if let Some(live) = &mut self.live {
            live.refresh(&self.document);
        }
    }

    fn reveal_caret(&mut self) {
        let row = self.position().0;
        if let Some(live) = &mut self.live {
            live.show_line(row);
            return;
        }
        let y = px(row as f32 * LINE_HEIGHT + TOP);
        let height = self
            .layout
            .as_ref()
            .map_or(px(420.), |layout| layout.bounds.size.height);
        if y < self.scroll_y {
            self.scroll_y = y;
        } else if y + px(LINE_HEIGHT) > self.scroll_y + height {
            self.scroll_y = (y + px(LINE_HEIGHT) - height).max(px(0.));
        }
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
        let changed = if redo {
            self.document.redo()
        } else {
            self.document.undo()
        };
        if changed {
            let rope = self.document.rope();
            let caret = rope.char_to_byte(rope.byte_to_char(self.caret.min(rope.len_bytes())));
            self.marked = None;
            self.layout = None;
            self.refresh_live();
            if self.live.as_ref().is_some_and(|live| !live.editing) {
                self.anchor = caret;
                self.caret = caret;
                window.notify_text_selection_changed(&self.focus);
                cx.notify();
            } else {
                self.choose(caret, false, window, cx);
            }
            window.notify_text_input_changed(&self.focus);
        }
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if !self.query
            && let Some(image) = item.entries().iter().find_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some(image),
                _ => None,
            })
        {
            self.insert_images(std::iter::once(assets::clipboard(image)), window, cx);
        } else if let Some(text) = item.text() {
            self.replace(self.selection(), &text, window, cx);
        }
    }

    pub fn drop_images(
        &mut self,
        files: &ExternalPaths,
        byte: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut images = files
            .paths()
            .iter()
            .filter(|path| image::ImageFormat::from_path(path).is_ok())
            .peekable();
        if images.peek().is_some() {
            self.activate_at(byte, window, cx);
            self.insert_images(images.map(|path| assets::dropped(path)), window, cx);
            cx.stop_propagation();
        }
    }

    fn insert_images(
        &mut self,
        images: impl IntoIterator<Item = Result<Vec<u8>, Box<dyn std::error::Error>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document.path() else {
            cx.emit(ImageError(
                "Save the Markdown document before inserting images.".into(),
            ));
            return;
        };
        let mut files = Vec::new();
        let mut markdown = Vec::new();
        for image in images {
            let stored = image.and_then(|png| {
                assets::store(document, &self.assets_dir, &png).map_err(Into::into)
            });
            match stored {
                Ok((path, link)) => {
                    files.push(path);
                    markdown.push(link);
                }
                Err(error) => {
                    for path in files {
                        let _ = fs::remove_file(path);
                    }
                    cx.emit(ImageError(error.to_string()));
                    return;
                }
            }
        }
        self.replace(self.selection(), &markdown.join("\n"), window, cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if self.query && matches!(key.key.as_str(), "up" | "down" | "enter" | "escape" | "tab") {
            return;
        }
        let extend = key.modifiers.shift;
        let selected = self.selection();
        if key.modifiers.control && !key.modifiers.alt {
            match key.key.as_str() {
                "a" => {
                    self.anchor = 0;
                    self.choose(self.document.rope().len_bytes(), true, window, cx);
                }
                "b" | "i" | "e" | "k" if !self.query && !selected.is_empty() => {
                    let text = self
                        .document
                        .rope()
                        .byte_slice(selected.clone())
                        .to_string();
                    let marked_up = match key.key.as_str() {
                        "b" => format!("**{text}**"),
                        "i" => format!("*{text}*"),
                        "e" => format!("`{text}`"),
                        _ => format!("[{text}](url)"),
                    };
                    let inserted = self.replace(selected, &marked_up, window, cx);
                    if key.key == "k" && inserted.len() >= 4 {
                        self.anchor = inserted.end - 4;
                        self.choose(inserted.end - 1, true, window, cx);
                    }
                }
                "c" | "x" if !selected.is_empty() => {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.document
                            .rope()
                            .byte_slice(selected.clone())
                            .to_string(),
                    ));
                    if key.key == "x" {
                        self.replace(selected, "", window, cx);
                    }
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
                "up" | "down" | "home" | "end" => {
                    let rope = self.document.rope();
                    let (row, column) = self.position();
                    let target = match key.key.as_str() {
                        "up" => row.saturating_sub(1),
                        "down" => (row + 1).min(rope.len_lines() - 1),
                        _ => row,
                    };
                    let line = rope.line(target).to_string();
                    let text = line.trim_end_matches(['\n', '\r']);
                    let byte = match key.key.as_str() {
                        "home" => 0,
                        "end" => text.len(),
                        _ => text
                            .char_indices()
                            .nth(column)
                            .map_or(text.len(), |(byte, _)| byte),
                    };
                    self.choose(rope.line_to_byte(target) + byte, extend, window, cx);
                }
                "backspace" | "delete" => {
                    let range = if selected.is_empty() {
                        if key.key == "delete" {
                            self.caret..self.adjacent(self.caret, true)
                        } else {
                            self.adjacent(self.caret, false)..self.caret
                        }
                    } else {
                        selected
                    };
                    self.replace(range, "", window, cx);
                }
                "enter" => {
                    self.replace(selected, "\n", window, cx);
                }
                "escape" if self.live.as_ref().is_some_and(|live| live.editing) => {
                    if let Some(live) = &mut self.live {
                        live.editing = false;
                    }
                    self.layout = None;
                    self.marked = None;
                    self.selecting = false;
                    window.notify_text_input_changed(&self.focus);
                    cx.notify();
                }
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

    fn byte_at(&self, position: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let line = layout
            .lines
            .iter()
            .find(|line| position.y < line.origin.y + px(LINE_HEIGHT))
            .or_else(|| layout.lines.last())?;
        Some(line.offset + line.content.closest_index_for_x(position.x - line.origin.x))
    }

    fn layout(&self, bounds: Bounds<Pixels>, window: &Window) -> EditorLayout {
        let rope = self.document.rope();
        let font = gpui::font(MONOSPACE);
        let gutter = !self.query && self.live.is_none();
        let (rows, scroll, padding) = if let Some(live) = &self.live {
            let rows = live.rows[live.active].lines.clone();
            let caret = px(self.position().0.saturating_sub(rows.start) as f32 * LINE_HEIGHT);
            let height = bounds.size.height;
            let limit = (px(rows.len() as f32 * LINE_HEIGHT) - height).max(px(0.));
            let scroll = live
                .scroll
                .clamp(caret + px(LINE_HEIGHT) - height.max(px(LINE_HEIGHT)), caret);
            (rows, scroll.clamp(px(0.), limit), px(0.))
        } else {
            (0..rope.len_lines(), self.scroll_y, px(TOP))
        };
        let clip = if self.live.is_some() {
            bounds.intersect(&window.content_mask().bounds)
        } else {
            bounds
        };
        let origin = bounds.top() + padding - scroll;
        let first = rows.start
            + (f32::from(clip.top() - origin) / LINE_HEIGHT)
                .floor()
                .max(0.) as usize;
        let visible = (f32::from(clip.size.height) / LINE_HEIGHT).ceil().max(0.) as usize + 2;
        let mut lines = Vec::with_capacity(visible);
        let mut inline_scroll_x = px(0.);
        for row in first..first.saturating_add(visible).min(rows.end) {
            let offset = rope.line_to_byte(row);
            let text = rope.line(row).to_string();
            let text = text.trim_end_matches(['\r', '\n']);
            let color = match self
                .document
                .ast()
                .block_at_byte(offset)
                .map(|block| block.kind)
            {
                Some(BlockKind::Heading) => self.theme.accent,
                Some(BlockKind::CodeBlock) => self.theme.string,
                Some(BlockKind::BlockQuote | BlockKind::Callout(_)) => self.theme.muted,
                _ => self.theme.foreground,
            };
            let shape = |value: &str, color| {
                let run = TextRun {
                    len: value.len(),
                    font: font.clone(),
                    color: rgb(color).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window
                    .text_system()
                    .shape_line(value.to_owned().into(), px(14.), &[run], None)
            };
            let content = shape(text, color);
            if self.live.is_some() && (offset..=offset + text.len()).contains(&self.caret) {
                let caret_x = content.x_for_index(self.caret - offset);
                inline_scroll_x = (caret_x - (bounds.size.width - px(16.)).max(px(0.))).max(px(0.));
            }
            lines.push(PaintedLine {
                number: row,
                offset,
                origin: point(
                    bounds.left() + px(if gutter { GUTTER } else { 6. })
                        - if self.live.is_some() {
                            px(0.)
                        } else {
                            self.scroll_x
                        },
                    origin + px((row - rows.start) as f32 * LINE_HEIGHT),
                ),
                content,
                line_number: gutter.then(|| shape(&(row + 1).to_string(), self.theme.muted)),
            });
        }
        for line in &mut lines {
            line.origin.x -= inline_scroll_x;
        }
        EditorLayout {
            bounds,
            lines,
            scroll,
        }
    }

    fn paint(&self, layout: &EditorLayout, window: &mut Window, cx: &mut gpui::App) {
        let selected = self.selection();
        let focused = self.focus.is_focused(window);
        let current_line = self.position().0;
        for line in &layout.lines {
            if line.number == current_line && !self.query {
                window.paint_quad(fill(
                    Bounds::new(
                        point(layout.bounds.left(), line.origin.y),
                        size(layout.bounds.size.width, px(LINE_HEIGHT)),
                    ),
                    rgb(self.theme.active_line),
                ));
            }
            let start = line.offset;
            let end = line.offset + line.content.text.len();
            let x = |byte: usize| {
                line.origin.x + line.content.x_for_index(byte.clamp(start, end) - start)
            };
            if selected.start < end && selected.end > start {
                let left = x(selected.start);
                let right = x(selected.end);
                window.paint_quad(fill(
                    Bounds::new(
                        point(left.min(right), line.origin.y),
                        size((right - left).abs(), px(LINE_HEIGHT)),
                    ),
                    rgb(self.theme.selection),
                ));
            }
            let _ = line.content.paint(
                line.origin,
                px(LINE_HEIGHT),
                TextAlign::Left,
                None,
                window,
                cx,
            );
            if focused && selected.is_empty() && line.number == current_line {
                window.paint_quad(fill(
                    Bounds::new(
                        point(x(self.caret), line.origin.y + px(3.)),
                        size(px(1.5), px(LINE_HEIGHT - 6.)),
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
                size(px(GUTTER - 8.), layout.bounds.size.height),
            ),
            rgb(self.theme.background),
        ));
        for line in &layout.lines {
            let Some(number) = &line.line_number else {
                continue;
            };
            let origin = point(
                layout.bounds.left() + px(GUTTER - 21.) - number.width,
                line.origin.y,
            );
            let _ = number.paint(origin, px(LINE_HEIGHT), TextAlign::Left, None, window, cx);
        }
    }
}

impl EventEmitter<SourceScrolled> for SourceEditor {}
impl EventEmitter<ImageError> for SourceEditor {}

impl Focusable for SourceEditor {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SourceEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let body: AnyElement = if let Some(live) = &self.live {
            reader::preview(
                entity.clone(),
                live.list.clone(),
                live.syntax.clone(),
                self.theme,
                self.focus.is_focused(window),
            )
            .into_any_element()
        } else {
            Self::surface(entity.clone()).into_any_element()
        };
        div()
            .relative()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::key_down))
            .child(body)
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
                .size(px(1.)),
            )
    }
}

impl SourceEditor {
    pub fn surface(entity: gpui::Entity<Self>) -> impl IntoElement {
        let down = entity.clone();
        let move_mouse = entity.clone();
        let up = entity.clone();
        let up_out = entity.clone();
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
                        window.focus(&this.focus, cx);
                        this.selecting = true;
                        if let Some(byte) = this.byte_at(event.position) {
                            this.choose(byte, event.modifiers.shift, window, cx);
                        }
                    });
                },
            )
            .on_mouse_move(move |event: &gpui::MouseMoveEvent, window, cx| {
                move_mouse.update(cx, |this, cx| {
                    if this.selecting
                        && let Some(byte) = this.byte_at(event.position)
                    {
                        this.choose(byte, true, window, cx);
                    }
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up.update(cx, |this, _| this.selecting = false);
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out.update(cx, |this, _| this.selecting = false);
            })
            .on_scroll(move |event: &gpui::ScrollEvent, _, cx| {
                scroll.update(cx, |this, cx| {
                    if this.query || this.live.is_some() {
                        return;
                    }
                    let before = this.scroll_y;
                    let delta = event.delta.pixel_delta(px(LINE_HEIGHT));
                    this.scroll_y = (this.scroll_y - delta.y).clamp(px(0.), this.scroll_limit());
                    this.scroll_x = (this.scroll_x - delta.x).max(px(0.));
                    if this.scroll_y != before {
                        cx.emit(SourceScrolled(this.top_line()));
                    }
                    cx.notify();
                });
            })
            .on_drop(move |files: &ExternalPaths, window, cx| {
                drop.update(cx, |this, cx| {
                    if !this.query {
                        let byte = this.byte_at(window.mouse_position()).unwrap_or(this.caret);
                        this.drop_images(files, byte, window, cx);
                    }
                });
            })
            .child(
                canvas(
                    move |bounds, window, cx| entity.read(cx).layout(bounds, window),
                    move |bounds, layout, window, cx| {
                        painter.update(cx, |editor, cx| {
                            editor.paint(&layout, window, cx);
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
        self.replace(self.incoming_range(range), text, window, cx);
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
        let index = rope.byte_to_line(bytes.start);
        let line = self
            .layout
            .as_ref()?
            .lines
            .iter()
            .find(|line| line.number == index)?;
        let position = |byte: usize| {
            line.origin.x
                + line.content.x_for_index(
                    byte.saturating_sub(line.offset)
                        .min(line.content.text.len()),
                )
        };
        Some(Bounds::from_corners(
            point(position(bytes.start), line.origin.y),
            point(position(bytes.end), line.origin.y + px(LINE_HEIGHT)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let byte = self.byte_at(point)?;
        Some(self.to_utf16(byte..byte).start)
    }
}
