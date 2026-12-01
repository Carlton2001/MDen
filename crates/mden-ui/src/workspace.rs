use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui::{
    App, ClickEvent, Context, CursorStyle, Entity, EntityId, FocusHandle, Focusable, FontWeight,
    KeyBinding, ListAlignment, ListOffset, ListState, MouseButton, PathPromptOptions, PromptLevel,
    ScrollHandle, Stateful, Subscription, Window, WindowControlArea, actions, div, prelude::*, px,
    rgb,
};
use mden_core::Document;

use crate::{
    assets,
    files::{FileIndex, FileRow},
    scroll::{self, BlockAnchor},
    source::{ImageError, SourceEditor, SourceScrolled},
    syntax::Syntax,
    theme::{Palette, Themes},
};

mod disk;
mod export;
mod panels;
#[cfg(test)]
mod tests;

actions!(
    mden,
    [
        CreateDocument,
        OpenDocument,
        OpenFolder,
        SaveDocument,
        SaveDocumentAs,
        CloseDocument,
        ReaderMode,
        SourceMode,
        SplitMode,
        LivePreviewMode,
        ToggleSidebar,
        QuickOpen,
        CommandPalette,
        NextTab,
        PreviousTab,
    ]
);

pub type WatchPaths = Box<dyn FnMut(Vec<PathBuf>) -> Result<(), String>>;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-n", CreateDocument, None),
        KeyBinding::new("ctrl-o", OpenDocument, None),
        KeyBinding::new("ctrl-shift-o", OpenFolder, None),
        KeyBinding::new("ctrl-s", SaveDocument, None),
        KeyBinding::new("ctrl-shift-s", SaveDocumentAs, None),
        KeyBinding::new("ctrl-w", CloseDocument, None),
        KeyBinding::new("ctrl-1", ReaderMode, None),
        KeyBinding::new("ctrl-2", SourceMode, None),
        KeyBinding::new("ctrl-3", SplitMode, None),
        KeyBinding::new("ctrl-4", LivePreviewMode, None),
        KeyBinding::new("ctrl-shift-b", ToggleSidebar, None),
        KeyBinding::new("ctrl-p", QuickOpen, None),
        KeyBinding::new("ctrl-shift-p", CommandPalette, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
    ]);
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Reader,
    Source,
    Split,
    LivePreview,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Picker {
    Files,
    Commands,
}

#[derive(Clone, Copy)]
enum Close {
    Tab(EntityId),
    Window,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Sidebar {
    Files,
    Outline,
}

struct Tab {
    editor: Entity<SourceEditor>,
    reader: ListState,
    reader_tail: bool,
    revision: u64,
    pending_reader: Option<BlockAnchor>,
    disk: Option<disk::ExternalChange>,
    _subscriptions: [Subscription; 3],
}

impl Tab {
    fn new(
        document: Document,
        theme: Palette,
        assets_dir: PathBuf,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let reader = ListState::new(block_count(&document), ListAlignment::Top, px(280.));
        let revision = document.revision();
        let editor = cx.new(|cx| SourceEditor::new(document, theme, cx).with_assets(assets_dir));
        let id = editor.entity_id();
        let observer = cx.observe(&editor, move |workspace, editor, cx| {
            let document = editor.read(cx).document();
            if let Some(tab) = workspace.tabs.iter_mut().find(|tab| tab.id() == id)
                && tab.revision != document.revision()
            {
                tab.reset_reader(document);
            }
            if workspace.active().id() == id {
                cx.notify();
            }
        });
        let source_scroll =
            cx.subscribe(&editor, move |workspace, _, event: &SourceScrolled, cx| {
                if workspace.active().id() == id {
                    if workspace.mode == Mode::Split {
                        workspace.follow_source(event.0, cx);
                    }
                    workspace.reveal_outline(event.0, cx);
                }
            });
        let weak = cx.weak_entity();
        reader.set_scroll_handler(move |_, _, cx| {
            let weak = weak.clone();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |workspace, cx| workspace.reader_scrolled(id, cx));
            });
        });
        let images = cx.subscribe(&editor, |workspace, editor, error: &ImageError, cx| {
            if workspace.active().id() == editor.entity_id() {
                workspace.show_error("Could not insert image", &error.0, cx);
            }
        });
        Self {
            editor,
            reader,
            reader_tail: false,
            revision,
            pending_reader: None,
            disk: None,
            _subscriptions: [observer, source_scroll, images],
        }
    }

    fn id(&self) -> EntityId {
        self.editor.entity_id()
    }

    fn reset_reader(&mut self, document: &Document) {
        let top = self.reader.logical_scroll_top();
        self.reader
            .reset(block_count(document) + usize::from(self.reader_tail));
        self.reader.scroll_to(top);
        self.revision = document.revision();
        self.pending_reader = None;
    }

    fn set_reader_tail(&mut self, enabled: bool) {
        if self.reader_tail != enabled {
            let count = self.reader.item_count();
            let end_of_document = count - usize::from(self.reader_tail);
            self.reader
                .splice(end_of_document..count, usize::from(enabled));
            self.reader_tail = enabled;
        }
    }

    fn reader_anchor(&self) -> BlockAnchor {
        let top = self.reader.logical_scroll_top();
        if self.reader_tail {
            let end_of_document = self.reader.item_count() - 1;
            if end_of_document > 0 && top.item_ix >= end_of_document {
                return BlockAnchor {
                    item: end_of_document - 1,
                    fraction: 0.999_9,
                };
            }
        }
        let height = self
            .reader
            .bounds_for_item(top.item_ix)
            .map_or(0., |bounds| f32::from(bounds.size.height));
        BlockAnchor {
            item: top.item_ix,
            fraction: if height > 0. {
                f32::from(top.offset_in_item) / height
            } else {
                0.
            },
        }
    }

    fn scroll_reader(&mut self, anchor: BlockAnchor) {
        let height = self
            .reader
            .bounds_for_item(anchor.item)
            .map_or(0., |bounds| f32::from(bounds.size.height));
        self.pending_reader = (height <= 0. && anchor.fraction > 0.).then_some(anchor);
        self.reader.scroll_to(ListOffset {
            item_ix: anchor.item,
            offset_in_item: px(height * anchor.fraction),
        });
    }

    fn finish_reader_scroll(&mut self) -> bool {
        let Some(anchor) = self.pending_reader else {
            return false;
        };
        let Some(height) = self
            .reader
            .bounds_for_item(anchor.item)
            .map(|bounds| bounds.size.height)
            .filter(|height| *height > px(0.))
        else {
            return false;
        };
        self.pending_reader = None;
        self.reader.scroll_to(ListOffset {
            item_ix: anchor.item,
            offset_in_item: height * anchor.fraction,
        });
        true
    }
}

pub struct Workspace {
    tabs: Vec<Tab>,
    selected: usize,
    tab_scroll: ScrollHandle,
    focus: FocusHandle,
    mode: Mode,
    syntax: Rc<Syntax>,
    assets_dir: PathBuf,
    themes: Themes,
    dark: bool,
    dialog_open: bool,
    drag_pending: bool,
    shown_title: String,
    error: Option<String>,
    watch: Option<WatchPaths>,
    sidebar: Sidebar,
    sidebar_open: bool,
    sidebar_scroll: ScrollHandle,
    folder: Option<PathBuf>,
    scan_ticket: u64,
    scanning: bool,
    index: FileIndex,
    collapsed: HashSet<PathBuf>,
    rows: Vec<FileRow>,
    picker: Option<Picker>,
    query: Entity<SourceEditor>,
    matches: Vec<usize>,
    match_index: usize,
    quick_scroll: ScrollHandle,
    show_word_count: bool,
    word_count: Option<(mden_core::DocumentId, u64, usize)>,
    _query_observer: Subscription,
}

impl Workspace {
    pub fn new(
        mut document: Option<Document>,
        folder: Option<PathBuf>,
        themes: Themes,
        watch: Option<WatchPaths>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(document) = &mut document
            && let Some(path) = document
                .path()
                .and_then(|path| dunce::canonicalize(path).ok())
        {
            document.mark_saved(path);
        }
        let show_folder = folder.is_some();
        let folder = folder.or_else(|| document.as_ref()?.path()?.parent().map(Path::to_owned));
        let (assets_dir, error) = match assets::directory() {
            Ok(directory) => (directory, None),
            Err(error) => (
                assets::default_directory(),
                Some(format!("Could not load configuration: {error}")),
            ),
        };
        let tab = Tab::new(
            document.unwrap_or_else(|| Document::new("", None)),
            themes.dark,
            assets_dir.clone(),
            cx,
        );
        let query = cx.new(|cx| SourceEditor::query(themes.dark, cx));
        let query_observer = cx.observe(&query, |workspace, _, cx| {
            if workspace.picker.is_some() {
                workspace.update_matches(cx);
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| {
                if this
                    .tabs
                    .iter()
                    .any(|tab| tab.editor.read(cx).document().is_dirty())
                {
                    this.request_close(Close::Window, window, cx);
                    false
                } else {
                    true
                }
            })
            .unwrap_or(true)
        });
        let mut workspace = Self {
            tabs: vec![tab],
            selected: 0,
            tab_scroll: ScrollHandle::new(),
            focus,
            mode: Mode::Reader,
            syntax: Rc::new(Syntax::default()),
            assets_dir,
            themes,
            dark: true,
            dialog_open: false,
            drag_pending: false,
            shown_title: String::new(),
            error,
            watch,
            sidebar: Sidebar::Files,
            sidebar_open: show_folder,
            sidebar_scroll: ScrollHandle::new(),
            folder: None,
            scan_ticket: 0,
            scanning: false,
            index: FileIndex::default(),
            collapsed: HashSet::new(),
            rows: Vec::new(),
            picker: None,
            query,
            matches: Vec::new(),
            match_index: 0,
            quick_scroll: ScrollHandle::new(),
            show_word_count: false,
            word_count: None,
            _query_observer: query_observer,
        };
        if let Some(folder) = folder {
            workspace.set_folder(folder, cx);
        }
        workspace.update_watch(cx);
        workspace
    }

    fn active(&self) -> &Tab {
        &self.tabs[self.selected]
    }

    fn palette(&self) -> Palette {
        if self.dark {
            self.themes.dark
        } else {
            self.themes.light
        }
    }

    fn focus_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.active();
        let line = scroll::for_block(tab.editor.read(cx).document(), tab.reader_anchor())
            .unwrap_or_default() as usize;
        self.focus_panel_at(line, window, cx);
    }

    fn focus_panel_at(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs[self.selected].set_reader_tail(self.mode == Mode::Split);
        let syntax = (self.mode == Mode::LivePreview).then(|| self.syntax.clone());
        self.active().editor.update(cx, |editor, cx| {
            editor.set_split_scroll(self.mode == Mode::Split, cx);
            editor.set_live(syntax, line, cx);
        });
        let focus = if self.mode == Mode::Reader {
            self.focus.clone()
        } else {
            self.active().editor.read(cx).focus_handle(cx)
        };
        window.focus(&focus, cx);
    }

    fn change_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.mode;
        let source = self.active().editor.read(cx);
        let live_line = source.live().map(|live| live.top_line() as f32);
        let caret_line = source.position().0;
        self.mode = mode;
        if mode == Mode::LivePreview && matches!(previous, Mode::Source | Mode::Split) {
            self.focus_panel_at(caret_line, window, cx);
        } else {
            self.focus_panel(window, cx);
        }
        if let Some(line) = live_line
            && previous == Mode::LivePreview
            && mode != Mode::LivePreview
        {
            self.follow_source(line, cx);
            self.active()
                .editor
                .update(cx, |editor, cx| editor.scroll_to_line(line, cx));
        } else if previous != mode
            && (mode == Mode::Split || (mode == Mode::Reader && previous == Mode::Split))
        {
            let tab = &mut self.tabs[self.selected];
            let editor = tab.editor.clone();
            let source = editor.read(cx);
            let document = source.document();
            let anchor = if previous == Mode::Source {
                scroll::for_line(document, source.top_line())
            } else {
                Some(tab.reader_anchor())
            };
            let line = anchor.and_then(|anchor| scroll::for_block(document, anchor));
            tab.reset_reader(document);
            if let Some(anchor) = anchor {
                tab.scroll_reader(anchor);
            }
            if mode == Mode::Split
                && let Some(line) = line
            {
                editor.update(cx, |editor, cx| editor.scroll_to_line(line, cx));
            }
        }
        cx.notify();
    }

    fn follow_source(&mut self, line: f32, cx: &mut Context<Self>) {
        if let Some(anchor) = scroll::for_line(self.active().editor.read(cx).document(), line) {
            self.tabs[self.selected].scroll_reader(anchor);
            cx.notify();
        }
    }

    fn reader_scrolled(&mut self, id: EntityId, cx: &mut Context<Self>) {
        if self.active().id() != id || self.mode == Mode::Source {
            return;
        }
        let tab = &mut self.tabs[self.selected];
        tab.pending_reader = None;
        let anchor = tab.reader_anchor();
        if let Some(line) = scroll::for_block(tab.editor.read(cx).document(), anchor) {
            if self.mode == Mode::Split {
                tab.editor
                    .update(cx, |editor, cx| editor.scroll_to_line(line, cx));
            }
            self.reveal_outline(line, cx);
        }
        cx.notify();
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = index;
        self.reveal_tab(index, window, cx);
        self.error = None;
        self.focus_panel(window, cx);
        cx.notify();
    }

    fn new_document_mode(&self) -> Mode {
        if self.mode == Mode::LivePreview {
            Mode::LivePreview
        } else {
            Mode::Source
        }
    }

    fn select_relative(&mut self, direction: isize, window: &mut Window, cx: &mut Context<Self>) {
        let index =
            (self.selected as isize + direction).rem_euclid(self.tabs.len() as isize) as usize;
        self.select_tab(index, window, cx);
    }

    fn add_tab(
        &mut self,
        document: Document,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = self.tabs.len() == 1 && {
            let document = self.active().editor.read(cx).document();
            document.path().is_none() && !document.is_dirty() && document.rope().len_bytes() == 0
        };
        let tab = Tab::new(document, self.palette(), self.assets_dir.clone(), cx);
        if placeholder {
            self.tabs.clear();
        }
        self.tabs.push(tab);
        self.mode = mode;
        self.select_tab(self.tabs.len() - 1, window, cx);
        self.update_watch(cx);
    }

    fn request_close(&mut self, close: Close, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open {
            return;
        }
        let dirty = self.tabs.iter().any(|tab| {
            (matches!(close, Close::Window) || matches!(close, Close::Tab(id) if id == tab.id()))
                && tab.editor.read(cx).document().is_dirty()
        });
        if !dirty {
            self.close(close, window, cx);
            return;
        }
        self.dialog_open = true;
        let detail = match close {
            Close::Tab(_) => "Discard edits to this document?",
            Close::Window => "Discard edits to all open documents?",
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            "Unsaved changes",
            Some(detail),
            &["Cancel", "Discard"],
            cx,
        );
        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let discard = matches!(answer.await, Ok(1));
                let _ = cx.update(|window, cx| {
                    weak.update(cx, |this, cx| {
                        this.dialog_open = false;
                        if discard {
                            this.close(close, window, cx);
                        }
                    })
                });
            })
            .detach();
    }

    fn close(&mut self, close: Close, window: &mut Window, cx: &mut Context<Self>) {
        let Close::Tab(id) = close else {
            window.remove_window();
            return;
        };
        let Some(index) = self.tabs.iter().position(|tab| tab.id() == id) else {
            return;
        };
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.tabs.push(Tab::new(
                Document::new("", None),
                self.palette(),
                self.assets_dir.clone(),
                cx,
            ));
            self.mode = Mode::Reader;
        }
        let selected = if index < self.selected {
            self.selected - 1
        } else {
            self.selected.min(self.tabs.len() - 1)
        };
        self.select_tab(selected, window, cx);
        self.update_watch(cx);
    }

    fn choose_paths(
        &mut self,
        folder: bool,
        show_quick_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog_open {
            return;
        }
        self.dialog_open = true;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: !folder,
            prompt: Some(
                if folder {
                    "Open Folder"
                } else {
                    "Open Markdown"
                }
                .into(),
            ),
        });
        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let result = paths.await;
                let _ = cx.update(|window, cx| {
                    weak.update(cx, |this, cx| {
                        this.dialog_open = false;
                        match result {
                            Ok(Ok(Some(paths))) if folder => {
                                if let Some(path) = paths.into_iter().next() {
                                    this.set_folder(path, cx);
                                    this.sidebar_open = true;
                                    this.sidebar = Sidebar::Files;
                                    if show_quick_open {
                                        this.show_quick_open(window, cx);
                                    }
                                }
                            }
                            Ok(Ok(Some(paths))) => {
                                for path in paths {
                                    this.open_file(path, window, cx);
                                }
                            }
                            Ok(Err(error)) => this.show_error("Open dialog failed", error, cx),
                            _ => {}
                        }
                    })
                });
            })
            .detach();
    }

    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if path.is_dir() {
            self.set_folder(path, cx);
            self.sidebar = Sidebar::Files;
            self.sidebar_open = true;
            cx.notify();
        } else {
            self.open_file(path, window, cx);
        }
    }

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let path = dunce::canonicalize(&path).unwrap_or(path);
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.editor.read(cx).document().path() == Some(path.as_path()))
        {
            self.select_tab(index, window, cx);
            return;
        }
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                if self.folder.is_none()
                    && let Some(parent) = path.parent()
                {
                    self.set_folder(parent.to_path_buf(), cx);
                }
                let mode = match self.mode {
                    Mode::Split | Mode::LivePreview => self.mode,
                    _ => Mode::Reader,
                };
                self.add_tab(Document::new(&text, Some(path)), mode, window, cx);
            }
            Err(error) => self.show_error("Open failed", error, cx),
        }
    }

    fn set_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let path = dunce::canonicalize(&path).unwrap_or(path);
        if self.folder.as_ref() != Some(&path) {
            self.index = FileIndex::default();
            self.collapsed.clear();
            self.rows.clear();
            self.folder = Some(path.clone());
        }
        self.scan_ticket += 1;
        let ticket = self.scan_ticket;
        self.scanning = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let scanned = cx
                .background_spawn(async move { FileIndex::scan(&path) })
                .await;
            let _ = weak.update(cx, |workspace, cx| {
                if workspace.scan_ticket != ticket {
                    return;
                }
                workspace.scanning = false;
                match scanned {
                    Ok(index) => {
                        workspace.index = index;
                        workspace.rows = workspace.index.rows(&workspace.collapsed);
                        if workspace.picker == Some(Picker::Files) {
                            workspace.update_matches(cx);
                        }
                    }
                    Err(error) => {
                        workspace.show_error("Could not read the workspace folder", error, cx)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open {
            return;
        }
        let id = self.active().id();
        let path = self
            .active()
            .editor
            .read(cx)
            .document()
            .path()
            .map(Path::to_owned);
        if !save_as && let Some(path) = path.clone() {
            self.save_to(id, path, cx);
            return;
        }
        let directory = path
            .as_deref()
            .and_then(Path::parent)
            .or(self.folder.as_deref())
            .map(Path::to_owned)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let name = path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or("Untitled.md");
        self.dialog_open = true;
        let result = cx.prompt_for_new_path(&directory, Some(name));
        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let result = result.await;
                let _ = cx.update(|_, cx| {
                    weak.update(cx, |workspace, cx| {
                        workspace.dialog_open = false;
                        match result {
                            Ok(Ok(Some(path))) => workspace.save_to(id, path, cx),
                            Ok(Err(error)) => workspace.show_error("Save dialog failed", error, cx),
                            _ => {}
                        }
                    })
                });
            })
            .detach();
    }

    fn save_to(&mut self, id: EntityId, path: PathBuf, cx: &mut Context<Self>) {
        let path = dunce::canonicalize(&path).unwrap_or(path);
        let Some(index) = self.tabs.iter().position(|tab| tab.id() == id) else {
            return;
        };
        if self.tabs.iter().any(|tab| {
            tab.id() != id && tab.editor.read(cx).document().path() == Some(path.as_path())
        }) {
            self.show_error(
                "Save failed",
                "That file is already open in another tab.",
                cx,
            );
            return;
        }
        if !self.check_before_save(index, &path, cx) {
            return;
        }
        let editor = self.tabs[index].editor.clone();
        let previous_path = editor.read(cx).document().path().map(Path::to_owned);
        if let Err(error) = write_document(editor.read(cx).document(), &path) {
            self.show_error("Save failed", error, cx);
            return;
        }
        let path = dunce::canonicalize(&path).unwrap_or(path);
        self.error = None;
        self.tabs[index].disk = None;
        editor.update(cx, |editor, cx| {
            editor.document_mut().mark_saved(path.clone());
            cx.notify();
        });
        self.update_watch(cx);
        if let Some(folder) = self.folder.clone()
            && previous_path.as_ref() != Some(&path)
            && path.starts_with(&folder)
        {
            self.set_folder(folder, cx);
        }
        cx.notify();
    }

    fn update_watch(&mut self, cx: &mut Context<Self>) {
        let paths = self
            .tabs
            .iter()
            .filter_map(|tab| tab.editor.read(cx).document().path().map(Path::to_owned))
            .collect();
        if let Some(watch) = &mut self.watch
            && let Err(error) = watch(paths)
        {
            self.show_error("File watcher unavailable", error, cx);
        }
    }

    fn show_error(&mut self, context: &str, error: impl std::fmt::Display, cx: &mut Context<Self>) {
        self.error = Some(format!("{context}. {error}"));
        cx.notify();
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.dark = !self.dark;
        let palette = self.palette();
        for tab in &self.tabs {
            tab.editor
                .update(cx, |editor, cx| editor.set_theme(palette, cx));
        }
        self.query
            .update(cx, |editor, cx| editor.set_theme(palette, cx));
        cx.notify();
    }

    fn title_bar(
        &self,
        title: &str,
        dirty: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.palette();
        let controls = window.window_controls();
        let maximize = controls.maximize && window.is_resizable();
        let drag = div()
            .id("title-drag")
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap_2()
            .px_4()
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.to_owned()),
            )
            .when(dirty, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .size(px(6.))
                        .rounded_full()
                        .bg(rgb(theme.accent)),
                )
            })
            .when(cfg!(target_os = "linux"), |row| {
                row.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.drag_pending = true),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.drag_pending = false),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.drag_pending = false),
                )
                .on_mouse_move(cx.listener(|this, _, window, _| {
                    if std::mem::take(&mut this.drag_pending) {
                        window.start_window_move();
                    }
                }))
                .on_mouse_down(MouseButton::Right, |event, window, _| {
                    window.show_window_menu(event.position)
                })
                .on_click(move |event, window, _| {
                    if maximize && event.click_count() == 2 {
                        window.zoom_window();
                    }
                })
            });
        let chrome = div()
            .flex()
            .flex_shrink_0()
            .h(px(40.))
            .w_full()
            .items_center()
            .bg(rgb(theme.surface))
            .border_b_1()
            .border_color(rgb(theme.border))
            .child(drag);
        chrome
            .when(controls.minimize && window.is_minimizable(), |row| {
                row.child(
                    window_button("minimize", "−", WindowControlArea::Min, theme)
                        .when(cfg!(target_os = "linux"), |button| {
                            button.on_click(|_, window, _| window.minimize_window())
                        }),
                )
            })
            .when(maximize, |row| {
                row.child(
                    window_button(
                        "maximize",
                        if window.is_maximized() { "❐" } else { "□" },
                        WindowControlArea::Max,
                        theme,
                    )
                    .when(cfg!(target_os = "linux"), |button| {
                        button.on_click(|_, window, _| window.zoom_window())
                    }),
                )
            })
            .child(
                window_button("close", "×", WindowControlArea::Close, theme).when(
                    cfg!(target_os = "linux"),
                    |button| {
                        button.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.request_close(Close::Window, window, cx)
                        }))
                    },
                ),
            )
    }
}

fn block_count(document: &Document) -> usize {
    document.ast().blocks.len() + usize::from(document.ast().frontmatter.is_some())
}

fn button(
    id: &'static str,
    text: &'static str,
    selected: bool,
    theme: Palette,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .rounded_md()
        .px_3()
        .py_1()
        .cursor(CursorStyle::PointingHand)
        .text_color(rgb(if selected {
            theme.accent
        } else {
            theme.foreground
        }))
        .when(selected, |button| button.bg(rgb(theme.raised)))
        .hover(move |style| style.bg(rgb(theme.raised)))
        .child(text)
}

fn window_button(
    id: &'static str,
    label: &'static str,
    area: WindowControlArea,
    theme: Palette,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .h_full()
        .w(px(46.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .window_control_area(area)
        .hover(move |style| style.bg(rgb(theme.raised)))
        .child(label)
}

fn write_document(document: &Document, path: &Path) -> std::io::Result<()> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let directory = target
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    document.write_to(temporary.as_file_mut())?;
    temporary.as_file().sync_all()?;
    if let Ok(metadata) = std::fs::metadata(&target) {
        temporary
            .as_file()
            .set_permissions(metadata.permissions())?;
    }
    temporary.persist(target)?;
    Ok(())
}
