use std::{
    cell::Cell,
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui::{
    App, ClickEvent, Context, Entity, EntityId, FocusHandle, Focusable, KeyBinding, ListAlignment,
    ListOffset, ListState, MouseButton, PathPromptOptions, Pixels, PromptButton, ScrollHandle,
    SharedString, Stateful, Subscription, Window, WindowControlArea, actions, div, prelude::*,
    rems, rgb,
};
use mden_core::Document;

use crate::{
    assets,
    dimensions::{BAR_HEIGHT, LIST_OVERDRAW, RULE_WIDTH},
    files::{FileIndex, FileRow},
    i18n::{FluentArgs, I18n, Message},
    icons::Icon,
    scroll::{self, BlockAnchor},
    scrollbar::LIST_ROW_HINT,
    source::{FilesDropped, ImageError, SourceEditor, SourceScrolled},
    syntax::Syntax,
    theme::{Palette, Themes},
};

mod disk;
mod export;
mod frame;
mod panels;
mod prompt;
mod session;
mod settings;
mod split;
mod tabs;
#[cfg(test)]
mod tests;
mod toolbar;
mod welcome;

pub use session::{Session, session_path};

actions!(
    mden,
    [
        NewTab,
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
        KeyBinding::new("ctrl-n", NewTab, None),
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

#[derive(Clone, Copy, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Reader,
    Source,
    Split,
    LivePreview,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum TabPosition {
    #[default]
    Top,
    Left,
    Right,
    Bottom,
}

impl TabPosition {
    fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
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

#[derive(Clone, Copy, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Sidebar {
    Files,
    Outline,
}

struct Tab {
    editor: Entity<SourceEditor>,
    welcome: bool,
    reader: ListState,
    revision: u64,
    pending_reader: Option<BlockAnchor>,
    disk: Option<disk::ExternalChange>,
    _subscriptions: [Subscription; 4],
}

impl Tab {
    fn new(
        document: Option<Document>,
        theme: Palette,
        assets_dir: PathBuf,
        window: &Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let welcome = document.is_none();
        let document = document.unwrap_or_else(|| Document::new("", None));
        let reader = ListState::new(
            block_count(&document),
            ListAlignment::Top,
            LIST_OVERDRAW.to_pixels(window.rem_size()),
        )
        .with_uniform_item_height(LIST_ROW_HINT.to_pixels(window.rem_size()));
        let revision = document.revision();
        let editor = cx.new(|cx| SourceEditor::new(document, theme, cx).with_assets(assets_dir));
        let id = editor.entity_id();
        let observer = cx.observe(&editor, move |workspace, editor, cx| {
            let document = editor.read(cx).document();
            if let Some(tab) = workspace.tabs.iter_mut().find(|tab| tab.id() == id)
                && tab.revision != document.revision()
            {
                tab.reset_reader(document, workspace.rem_size);
            }
            if workspace.active().id() == id {
                cx.notify();
            }
        });
        let source_scroll =
            cx.subscribe(&editor, move |workspace, _, event: &SourceScrolled, cx| {
                if workspace.active().id() == id {
                    if workspace.mode == Mode::Split {
                        if event.at_end {
                            let tab = &mut workspace.tabs[workspace.selected];
                            tab.pending_reader = None;
                            tab.reader.scroll_to_end();
                            cx.notify();
                        } else {
                            workspace.follow_source(event.line, cx);
                        }
                    }
                    workspace.reveal_outline(event.line, cx);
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
                workspace.show_notice(
                    Notice {
                        title: Message::InsertImageFailed,
                        detail: match error {
                            ImageError::Unsaved => {
                                NoticeDetail::Message(Message::SaveBeforeInsertingImage)
                            }
                            ImageError::Write(error) => NoticeDetail::Error(error.clone()),
                        },
                    },
                    cx,
                );
            }
        });
        let files = cx.subscribe_in(
            &editor,
            window,
            |workspace, _, event: &FilesDropped, window, cx| {
                workspace.drop_paths(&event.0, window, cx);
            },
        );
        Self {
            editor,
            welcome,
            reader,
            revision,
            pending_reader: None,
            disk: None,
            _subscriptions: [observer, source_scroll, images, files],
        }
    }

    fn id(&self) -> EntityId {
        self.editor.entity_id()
    }

    fn reset_reader(&mut self, document: &Document, rem_size: Pixels) {
        let top = self.reader.logical_scroll_top();
        self.reader
            .reset_with_uniform_height(block_count(document), LIST_ROW_HINT.to_pixels(rem_size));
        self.reader.scroll_to(top);
        self.revision = document.revision();
        self.pending_reader = None;
    }

    fn reader_anchor(&self) -> BlockAnchor {
        let top = self.reader.logical_scroll_top();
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
            .map_or(Pixels::ZERO, |bounds| bounds.size.height);
        self.pending_reader = (height <= Pixels::ZERO && anchor.fraction > 0.).then_some(anchor);
        self.reader.scroll_to(ListOffset {
            item_ix: anchor.item,
            offset_in_item: height * anchor.fraction,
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
            .filter(|height| *height > Pixels::ZERO)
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

struct Notice {
    title: Message,
    detail: NoticeDetail,
}

enum NoticeDetail {
    Error(String),
    Message(Message),
    MissingTabs(usize),
}

impl Notice {
    fn error(title: Message, error: impl std::fmt::Display) -> Self {
        Self {
            title,
            detail: NoticeDetail::Error(error.to_string()),
        }
    }

    fn text(&self, i18n: &I18n) -> SharedString {
        let title = i18n.text(self.title);
        let detail = match &self.detail {
            NoticeDetail::Error(error) => return format!("{title}. {error}").into(),
            NoticeDetail::Message(message) => i18n.text(*message),
            NoticeDetail::MissingTabs(count) => {
                let args = FluentArgs::from_iter([("count", *count)]);
                i18n.format(Message::MissingTabs, Some(&args))
            }
        };
        format!("{title}. {detail}").into()
    }
}

pub struct Workspace {
    tabs: Vec<Tab>,
    selected: usize,
    tab_scroll: ScrollHandle,
    tab_position: TabPosition,
    tab_sidebar_width: f32,
    tab_arrows: Rc<Cell<tabs::TabArrows>>,
    tab_drag: Option<tabs::TabDrag>,
    focus: FocusHandle,
    mode: Mode,
    rem_size: Pixels,
    split_ratio: f32,
    split_reversed: bool,
    full_width: bool,
    markdown_toolbar: bool,
    markdown_completion: bool,
    settings_open: bool,
    settings_focus: FocusHandle,
    language_focus: FocusHandle,
    tab_position_focus: FocusHandle,
    settings_selection: Option<settings::SettingsChoice>,
    markdown_toolbar_overflow: Rc<Cell<bool>>,
    markdown_toolbar_scroll: ScrollHandle,
    table_grid: Option<(usize, usize)>,
    table_grid_focus: FocusHandle,
    session_path: Option<PathBuf>,
    recent_files: Vec<PathBuf>,
    recent_folders: Vec<PathBuf>,
    syntax: Rc<Syntax>,
    assets_dir: PathBuf,
    themes: Themes,
    dark: bool,
    dialog_open: bool,
    drag_pending: bool,
    tab_menu: Option<tabs::TabMenu>,
    error: Option<Notice>,
    watch: Option<WatchPaths>,
    sidebar: Sidebar,
    sidebar_open: bool,
    sidebar_scroll: ScrollHandle,
    folder: Option<PathBuf>,
    scan_ticket: u64,
    scanning: bool,
    index: Rc<FileIndex>,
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
        cx.default_global::<I18n>();
        frame::WindowFrame::new(window).configure(window);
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
                Some(Notice::error(Message::LoadConfigurationFailed, error)),
            ),
        };
        let error = error.or(crate::theme::load_fonts(cx)
            .err()
            .map(|error| Notice::error(Message::LoadFontsFailed, error)));
        let tab = Tab::new(document, themes.dark, assets_dir.clone(), window, cx);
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
                    this.can_close_window(false, window, cx)
                }
            })
            .unwrap_or(true)
        });
        let mut workspace = Self {
            tabs: vec![tab],
            selected: 0,
            tab_scroll: ScrollHandle::new(),
            tab_position: TabPosition::default(),
            tab_sidebar_width: tabs::DEFAULT_TAB_SIDEBAR_WIDTH,
            tab_arrows: Default::default(),
            tab_drag: None,
            focus,
            mode: Mode::Reader,
            rem_size: window.rem_size(),
            split_ratio: 0.5,
            split_reversed: false,
            full_width: false,
            markdown_toolbar: true,
            markdown_completion: true,
            settings_open: false,
            settings_focus: cx.focus_handle(),
            language_focus: cx.focus_handle(),
            tab_position_focus: cx.focus_handle(),
            settings_selection: None,
            markdown_toolbar_overflow: Rc::default(),
            markdown_toolbar_scroll: ScrollHandle::new(),
            table_grid: None,
            table_grid_focus: cx.focus_handle(),
            session_path: None,
            recent_files: Vec::new(),
            recent_folders: Vec::new(),
            syntax: Rc::new(Syntax::default()),
            assets_dir,
            themes,
            dark: true,
            dialog_open: false,
            drag_pending: false,
            tab_menu: None,
            error,
            watch,
            sidebar: Sidebar::Files,
            sidebar_open: show_folder,
            sidebar_scroll: ScrollHandle::new(),
            folder: None,
            scan_ticket: 0,
            scanning: false,
            index: Rc::default(),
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
        self.settings_open = false;
        self.settings_selection = None;
        if self.active().welcome {
            window.focus(&self.focus, cx);
            return;
        }
        let syntax = (self.mode == Mode::LivePreview).then(|| self.syntax.clone());
        self.active().editor.update(cx, |editor, cx| {
            editor.set_live(syntax, line, window, cx);
            editor.set_preview_full_width(self.full_width, cx);
        });
        self.configure_editor_completion(cx);
        let focus = if self.mode == Mode::Reader {
            self.focus.clone()
        } else {
            self.active().editor.read(cx).focus_handle(cx)
        };
        window.focus(&focus, cx);
    }

    fn configure_editor_completion(&self, cx: &mut Context<Self>) {
        self.active().editor.update(cx, |editor, cx| {
            editor.configure_completion(
                self.markdown_completion,
                self.folder
                    .as_ref()
                    .map(|root| (root.clone(), self.index.clone())),
                cx,
            );
        });
    }

    fn toggle_markdown_completion(&mut self, cx: &mut Context<Self>) {
        self.markdown_completion = !self.markdown_completion;
        self.configure_editor_completion(cx);
        cx.notify();
    }

    fn change_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.table_grid = None;
        if mode != Mode::Reader {
            self.tabs[self.selected].welcome = false;
        }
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
            tab.reset_reader(document, self.rem_size);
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
        let document = tab.editor.read(cx).document();
        let line = scroll::for_block(document, tab.reader_anchor());
        if self.mode == Mode::Split {
            let source_line = if tab.reader.is_scrolled_to_end() == Some(true) {
                Some(document.rope().len_lines() as f32)
            } else {
                line
            };
            if let Some(source_line) = source_line {
                tab.editor
                    .update(cx, |editor, cx| editor.scroll_to_line(source_line, cx));
            }
        }
        if let Some(line) = line {
            self.reveal_outline(line, cx);
        }
        cx.notify();
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.table_grid = None;
        self.tab_menu = None;
        self.selected = index;
        self.reveal_selected_tab();
        self.error = None;
        self.focus_panel(window, cx);
        cx.notify();
    }

    fn set_tab_position(&mut self, position: TabPosition, cx: &mut Context<Self>) {
        if self.tab_position == position {
            return;
        }
        let orientation_changed = self.tab_position.is_vertical() != position.is_vertical();
        self.tab_position = position;
        self.tab_arrows.set(tabs::TabArrows::default());
        self.tab_drag = None;
        self.tab_menu = None;
        if orientation_changed {
            self.tab_scroll = ScrollHandle::new();
            self.reveal_selected_tab();
        }
        cx.notify();
    }

    fn new_document_mode(&self) -> Mode {
        if self.mode == Mode::LivePreview {
            Mode::LivePreview
        } else {
            Mode::Source
        }
    }

    fn open_new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.push(Tab::new(
            None,
            self.palette(),
            self.assets_dir.clone(),
            window,
            cx,
        ));
        self.select_tab(self.tabs.len() - 1, window, cx);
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
        let tab = Tab::new(
            Some(document),
            self.palette(),
            self.assets_dir.clone(),
            window,
            cx,
        );
        let index = if self.active().welcome {
            self.tabs[self.selected] = tab;
            self.selected
        } else {
            self.tabs.push(tab);
            self.tabs.len() - 1
        };
        self.mode = mode;
        self.select_tab(index, window, cx);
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
        let keep_session = matches!(close, Close::Window) && self.session_path.is_some();
        let i18n = I18n::get(cx);
        let detail = i18n.text(match close {
            Close::Tab(_) => Message::DiscardDocumentEdits,
            Close::Window if keep_session => Message::KeepDrafts,
            Close::Window => Message::DiscardAllEdits,
        });
        let mut options = vec![PromptButton::cancel(i18n.text(Message::Cancel))];
        if keep_session {
            options.push(PromptButton::ok(i18n.text(Message::KeepForNextSession)));
        }
        options.push(PromptButton::new(i18n.text(Message::Discard)));
        let answer = prompt::show(
            self.palette(),
            &i18n.text(Message::UnsavedChanges),
            Some(&detail),
            &options,
            window,
            cx,
        );
        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let answer = answer.await;
                let _ = cx.update(|window, cx| {
                    weak.update(cx, |this, cx| {
                        this.dialog_open = false;
                        match (keep_session, answer) {
                            (true, Some(1)) => {
                                if this.can_close_window(true, window, cx) {
                                    window.remove_window();
                                }
                            }
                            (true, Some(2)) | (false, Some(1)) => this.close(close, window, cx),
                            _ => {}
                        }
                    })
                });
            })
            .detach();
    }

    fn close(&mut self, close: Close, window: &mut Window, cx: &mut Context<Self>) {
        let Close::Tab(id) = close else {
            if self.can_close_window(false, window, cx) {
                window.remove_window();
            }
            return;
        };
        let Some(index) = self.tabs.iter().position(|tab| tab.id() == id) else {
            return;
        };
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.tabs.push(Tab::new(
                None,
                self.palette(),
                self.assets_dir.clone(),
                window,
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

    fn can_close_window(
        &mut self,
        keep_drafts: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.dialog_open {
            return false;
        }
        let Err(error) = self.persist_session(keep_drafts, window, cx) else {
            return true;
        };
        self.show_error(Message::SaveSessionFailed, &error, cx);
        if !keep_drafts {
            self.dialog_open = true;
            let i18n = I18n::get(cx);
            let answer = prompt::show(
                self.palette(),
                &i18n.text(Message::SaveSessionFailed),
                Some(&error.to_string()),
                &[
                    PromptButton::cancel(i18n.text(Message::Cancel)),
                    PromptButton::new(i18n.text(Message::CloseWithoutSavingSession)),
                ],
                window,
                cx,
            );
            let weak = cx.weak_entity();
            window
                .spawn(cx, async move |cx| {
                    let close = answer.await == Some(1);
                    let _ = cx.update(|window, cx| {
                        let _ = weak.update(cx, |workspace, _| {
                            workspace.dialog_open = false;
                            if close {
                                window.remove_window();
                            }
                        });
                    });
                })
                .detach();
        }
        false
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
            prompt: Some(I18n::get(cx).text(if folder {
                Message::OpenFolder
            } else {
                Message::OpenMarkdown
            })),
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
                                    this.open_path(path, window, cx);
                                    if show_quick_open {
                                        this.show_quick_open(window, cx);
                                    }
                                }
                            }
                            Ok(Ok(Some(paths))) => {
                                this.open_paths(&paths, window, cx);
                            }
                            Ok(Err(error)) => this.show_error(Message::OpenDialogFailed, error, cx),
                            _ => {}
                        }
                    })
                });
            })
            .detach();
    }

    fn drop_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open {
            return;
        }
        self.open_paths(paths, window, cx);
    }

    fn open_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let mut failed = None;
        for path in paths {
            if path.is_dir() {
                self.set_folder(path.clone(), cx);
                if let Some(folder) = &self.folder {
                    welcome::remember_path(&mut self.recent_folders, folder.clone());
                }
                self.sidebar = Sidebar::Files;
                self.sidebar_open = true;
                cx.notify();
            } else if let Err(error) = self.open_file(path.clone(), window, cx) {
                failed = Some((path, error));
            }
        }
        if let Some((path, error)) = failed {
            self.show_error(
                Message::OpenFailed,
                format!("{} · {error}", path.display()),
                cx,
            );
        }
    }

    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_paths(std::slice::from_ref(&path), window, cx);
    }

    fn open_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> std::io::Result<()> {
        let path = dunce::canonicalize(&path).unwrap_or(path);
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.editor.read(cx).document().path() == Some(path.as_path()))
        {
            welcome::remember_path(&mut self.recent_files, path);
            self.select_tab(index, window, cx);
            return Ok(());
        }
        let text = std::fs::read_to_string(&path)?;
        welcome::remember_path(&mut self.recent_files, path.clone());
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
        Ok(())
    }

    fn set_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let path = dunce::canonicalize(&path).unwrap_or(path);
        if self.folder.as_ref() != Some(&path) {
            self.index = Rc::default();
            self.collapsed.clear();
            self.rows.clear();
            self.folder = Some(path.clone());
            self.configure_editor_completion(cx);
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
                        workspace.index = Rc::new(index);
                        workspace.rows = workspace.index.rows(&workspace.collapsed);
                        workspace.configure_editor_completion(cx);
                        if workspace.picker == Some(Picker::Files) {
                            workspace.update_matches(cx);
                        }
                    }
                    Err(error) => workspace.show_error(Message::ReadFolderFailed, error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        let menu = self.tab_menu.take();
        if menu.is_some() {
            cx.notify();
        }
        if self.dialog_open {
            return;
        }
        let tab = if let Some(menu) = menu {
            let Some(tab) = self.tabs.iter().find(|tab| tab.id() == menu.id) else {
                return;
            };
            tab
        } else {
            self.active()
        };
        let document = tab.editor.read(cx).document();
        if menu.is_some() && !save_as && !document.is_dirty() {
            return;
        }
        let id = tab.id();
        let path = document.path().map(Path::to_owned);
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
        let untitled = format!("{}.md", I18n::get(cx).text(Message::Untitled));
        let name = path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or(&untitled);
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
                            Ok(Err(error)) => {
                                workspace.show_error(Message::SaveDialogFailed, error, cx)
                            }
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
            self.show_notice(
                Notice {
                    title: Message::SaveFailed,
                    detail: NoticeDetail::Message(Message::AlreadyOpen),
                },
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
            self.show_error(Message::SaveFailed, error, cx);
            return;
        }
        let path = dunce::canonicalize(&path).unwrap_or(path);
        self.error = None;
        self.tabs[index].welcome = false;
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
            self.show_error(Message::FileWatcherUnavailable, error, cx);
        }
    }

    fn show_error(
        &mut self,
        context: Message,
        error: impl std::fmt::Display,
        cx: &mut Context<Self>,
    ) {
        self.show_notice(Notice::error(context, error), cx);
    }

    fn show_notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.error = Some(notice);
        cx.notify();
    }

    fn toggle_full_width(&mut self, cx: &mut Context<Self>) {
        self.full_width = !self.full_width;
        for tab in &self.tabs {
            tab.reader.remeasure();
        }
        self.active().editor.update(cx, |editor, cx| {
            editor.set_preview_full_width(self.full_width, cx);
        });
        cx.notify();
    }

    fn swap_split_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.split_reversed = !self.split_reversed;
        self.dismiss_table_grid(window, cx);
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
        custom_chrome: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let controls = window.window_controls();
        let maximize = controls.maximize && window.is_resizable();
        let drag = div()
            .id("title-drag")
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(custom_chrome, |row| {
                row.window_control_area(WindowControlArea::Drag)
            })
            .when(custom_chrome && cfg!(target_os = "linux"), |row| {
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
            .h(BAR_HEIGHT)
            .w_full()
            .items_center()
            .bg(rgb(theme.surface))
            .border_b(RULE_WIDTH)
            .border_color(rgb(theme.border))
            .child(self.settings_button(cx))
            .child(
                Icon::FileText
                    .bar_button(
                        "title-open-file",
                        (i18n.text(Message::OpenMarkdown), "Ctrl+O"),
                        false,
                        false,
                        theme,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.choose_paths(false, false, window, cx)
                    })),
            )
            .child(
                Icon::FolderOpen
                    .bar_button(
                        "title-open-folder",
                        (i18n.text(Message::OpenFolder), "Ctrl+Shift+O"),
                        false,
                        false,
                        theme,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.choose_paths(true, false, window, cx)
                    })),
            )
            .child(drag);
        chrome
            .when(
                custom_chrome && controls.minimize && window.is_minimizable(),
                |row| {
                    row.child(
                        window_button(
                            "minimize",
                            Icon::Minus,
                            i18n.text(Message::Minimize),
                            WindowControlArea::Min,
                            theme,
                        )
                        .when(cfg!(target_os = "linux"), |button| {
                            button.on_click(|_, window, _| window.minimize_window())
                        }),
                    )
                },
            )
            .when(custom_chrome && maximize, |row| {
                row.child(
                    window_button(
                        "maximize",
                        if window.is_maximized() {
                            Icon::PanelsTopLeft
                        } else {
                            Icon::Square
                        },
                        if window.is_maximized() {
                            i18n.text(Message::Restore)
                        } else {
                            i18n.text(Message::Maximize)
                        },
                        WindowControlArea::Max,
                        theme,
                    )
                    .when(cfg!(target_os = "linux"), |button| {
                        button.on_click(|_, window, _| window.zoom_window())
                    }),
                )
            })
            .when(custom_chrome, |row| {
                row.child(
                    window_button(
                        "close",
                        Icon::X,
                        i18n.text(Message::CloseWindow),
                        WindowControlArea::Close,
                        theme,
                    )
                    .when(cfg!(target_os = "linux"), |button| {
                        button.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.request_close(Close::Window, window, cx)
                        }))
                    }),
                )
            })
    }
}

fn block_count(document: &Document) -> usize {
    document.ast().blocks.len() + usize::from(document.ast().frontmatter.is_some())
}

fn button(
    id: &'static str,
    text: SharedString,
    selected: bool,
    theme: Palette,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .rounded_md()
        .px_3()
        .py_1()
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
    icon: Icon,
    label: SharedString,
    area: WindowControlArea,
    theme: Palette,
) -> Stateful<gpui::Div> {
    icon.bar_button(id, label, false, false, theme)
        .w(rems(2.875))
        .window_control_area(area)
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
