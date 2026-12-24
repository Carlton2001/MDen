use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{
    App, ClickEvent, Context, Entity, EntityId, FocusHandle, Focusable, KeyBinding, ListAlignment,
    ListOffset, ListState, MouseButton, PathPromptOptions, Pixels, PromptButton, PromptLevel,
    ScrollHandle, SharedString, Stateful, Subscription, Task, UniformListScrollHandle, Window,
    WindowControlArea, actions, div, prelude::*, rems, rgb,
};
use mden_core::Document;

use crate::{
    assets,
    dimensions::{BAR_HEIGHT, LIST_OVERDRAW, RULE_WIDTH},
    files::{FileIndex, FolderRow},
    i18n::{FluentArgs, I18n, Message},
    icons::Icon,
    paths,
    scroll::{self, BlockAnchor, ScrollStrip},
    scrollbar::LIST_ROW_HINT,
    source::{
        FilesDropped, ImageError, NavigateToLine, OpenMarkdownLink, SourceEditor, SourceScrolled,
    },
    theme::{Palette, ThemeMode, Themes},
    write,
};

mod disk;
mod docks;
mod export;
mod find;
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
mod zoom;

pub use session::{Restored, Session, session_path};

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
        Find,
        FindAndReplace,
        FindNext,
        FindPrevious,
        ZoomIn,
        ZoomOut,
        ZoomReset,
    ]
);

pub type WatchPaths = Box<dyn FnMut(WatchRequest) -> Result<(), String>>;

pub struct WatchRequest {
    pub folder: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub changed_ancestors: Vec<PathBuf>,
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-n", NewTab, None),
        KeyBinding::new("ctrl-o", OpenDocument, None),
        KeyBinding::new("ctrl-shift-o", OpenFolder, None),
        KeyBinding::new("ctrl-s", SaveDocument, None),
        KeyBinding::new("ctrl-shift-s", SaveDocumentAs, None),
        KeyBinding::new("ctrl-w", CloseDocument, None),
        KeyBinding::new("ctrl-1", SourceMode, None),
        KeyBinding::new("ctrl-2", ReaderMode, None),
        KeyBinding::new("ctrl-3", SplitMode, None),
        KeyBinding::new("ctrl-4", LivePreviewMode, None),
        KeyBinding::new("ctrl-shift-b", ToggleSidebar, None),
        KeyBinding::new("ctrl-p", QuickOpen, None),
        KeyBinding::new("ctrl-shift-p", CommandPalette, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new("ctrl-f", Find, None),
        KeyBinding::new("ctrl-h", FindAndReplace, None),
        KeyBinding::new("f3", FindNext, None),
        KeyBinding::new("shift-f3", FindPrevious, None),
        // Windows reports Shift+= as `+`; the numeric keypad's plus is `+` too.
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl-shift-=", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-0", ZoomReset, None),
        // The keys of the digits on AZERTY keyboards, which type them with Shift.
        KeyBinding::new("ctrl-&", SourceMode, None),
        KeyBinding::new("ctrl-é", ReaderMode, None),
        KeyBinding::new("ctrl-\"", SplitMode, None),
        KeyBinding::new("ctrl-'", LivePreviewMode, None),
        KeyBinding::new("ctrl-à", ZoomReset, None),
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

const AUTO_SAVE_DELAY: Duration = Duration::from_secs(1);
/// The delay between the attempts of an auto-save that keeps failing.
const AUTO_SAVE_RETRY: Duration = Duration::from_secs(10);
/// The rest after a folder scan, as a multiple of its duration, so that a large folder that
/// keeps changing takes a quarter of a core at most.
const SCAN_REST: u32 = 3;

struct Tab {
    editor: Entity<SourceEditor>,
    welcome: bool,
    reader: ListState,
    revision: u64,
    disclosure_revision: u64,
    pending_reader: Option<BlockAnchor>,
    disk: Option<disk::ExternalChange>,
    reload: Option<disk::Reload>,
    auto_save_task: Option<Task<()>>,
    /// The auto-saves that failed since the last save.
    save_failures: u32,
    /// Counts the saves and reloads, which outdate a background reading of the file.
    disk_syncs: u64,
    disk_check: Option<Task<()>>,
    disk_check_again: bool,
    _subscriptions: [Subscription; 6],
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
            let source = editor.read(cx);
            if let Some(index) = workspace.tabs.iter().position(|tab| tab.id() == id) {
                let tab = &mut workspace.tabs[index];
                let document = source.document();
                if tab.disclosure_revision != source.disclosure_revision() {
                    tab.disclosure_revision = source.disclosure_revision();
                    tab.reader.remeasure();
                }
                if tab.revision != document.revision() {
                    tab.reset_reader(document, workspace.rem_size);
                    workspace.queue_auto_save(index, cx);
                }
            }
            if workspace.active().id() == id {
                workspace.follow_outline(cx);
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
                    workspace.follow_outline(cx);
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
        let navigation = cx.subscribe_in(
            &editor,
            window,
            |workspace, editor, event: &NavigateToLine, window, cx| {
                if workspace.active().id() == editor.entity_id() {
                    workspace.go_to_document_line(event.0, window, cx);
                }
            },
        );
        let markdown_links = cx.subscribe_in(
            &editor,
            window,
            |workspace, editor, event: &OpenMarkdownLink, window, cx| {
                if workspace.active().id() == editor.entity_id() {
                    workspace.open_markdown_link(event, window, cx);
                }
            },
        );
        Self {
            editor,
            welcome,
            reader,
            revision,
            disclosure_revision: 0,
            pending_reader: None,
            disk: None,
            reload: None,
            auto_save_task: None,
            save_failures: 0,
            disk_syncs: 0,
            disk_check: None,
            disk_check_again: false,
            _subscriptions: [
                observer,
                source_scroll,
                images,
                files,
                navigation,
                markdown_links,
            ],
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

    fn scroll_reader(&mut self, mut anchor: BlockAnchor, cx: &App) {
        let source = self.editor.read(cx);
        let ast = source.document().ast();
        let offset = usize::from(ast.frontmatter.is_some());
        if let Some(index) = anchor.item.checked_sub(offset)
            && let Some(section) = ast
                .disclosures
                .at(index)
                .filter(|section| {
                    section.start != index
                        && (!source.disclosure_open(section) || section.is_marker(index))
                })
                .last()
        {
            anchor = BlockAnchor {
                item: section.start + offset,
                fraction: 0.,
            };
        }
        // `bounds_for_item` ignores the blocks above the scroll top, even when they are
        // measured: start from the block so that scrolling up does not land on its top for a frame.
        self.reader.scroll_to(ListOffset {
            item_ix: anchor.item,
            offset_in_item: Pixels::ZERO,
        });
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

#[derive(PartialEq, Eq)]
struct Notice {
    title: Message,
    detail: NoticeDetail,
}

#[derive(PartialEq, Eq)]
enum NoticeDetail {
    Error(String),
    Message(Message),
    MissingTabs(usize),
    /// A message whose arguments are text.
    Format(Message, Vec<(&'static str, String)>),
}

impl Notice {
    fn error(title: Message, error: impl std::fmt::Display) -> Self {
        Self {
            title,
            detail: NoticeDetail::Error(error.to_string()),
        }
    }

    fn detail(&self, i18n: &I18n) -> SharedString {
        match &self.detail {
            NoticeDetail::Error(error) => error.clone().into(),
            NoticeDetail::Message(message) => i18n.text(*message),
            NoticeDetail::MissingTabs(count) => {
                let args = FluentArgs::from_iter([("count", *count)]);
                i18n.format(Message::MissingTabs, Some(&args))
            }
            NoticeDetail::Format(message, args) => {
                let args = FluentArgs::from_iter(args.iter().map(|(name, value)| (*name, value)));
                i18n.format(*message, Some(&args))
            }
        }
    }
}

struct ProjectTree {
    index: Rc<FileIndex>,
    expanded: HashSet<PathBuf>,
    scroll: UniformListScrollHandle,
}

pub struct Workspace {
    tabs: Vec<Tab>,
    selected: usize,
    home_open: bool,
    tab_scroll: ScrollHandle,
    tab_position: TabPosition,
    tab_sidebar_width: f32,
    tab_strip: Rc<ScrollStrip>,
    tab_drag: Option<tabs::TabDrag>,
    notice: panels::NoticeState,
    focus: FocusHandle,
    mode: Mode,
    rem_size: Pixels,
    split_ratio: f32,
    split_reversed: bool,
    full_width: bool,
    markdown_toolbar: bool,
    toolbar_position: [f32; 2],
    toolbar_dock: toolbar::ToolbarDock,
    toolbar_grab: Option<toolbar::ToolbarGrab>,
    markdown_completion: bool,
    spell_check: bool,
    code_minimap: bool,
    auto_save: bool,
    settings_open: bool,
    settings_focus: FocusHandle,
    document_commands: Vec<(Message, export::Command, FocusHandle)>,
    auto_save_focus: FocusHandle,
    reset_preferences_focus: FocusHandle,
    minimap_focus: FocusHandle,
    spell_check_focus: FocusHandle,
    language_focus: FocusHandle,
    scale_focus: FocusHandle,
    settings_selection: Option<settings::SettingsChoice>,
    markdown_toolbar_strip: Rc<ScrollStrip>,
    markdown_toolbar_scroll: ScrollHandle,
    table_grid: Option<(usize, usize)>,
    table_grid_focus: FocusHandle,
    /// Whether the HTML tag menu of the Markdown toolbar is open.
    html_menu: bool,
    session_path: Option<PathBuf>,
    session_saver: session::SessionSaver,
    recent_files: Vec<PathBuf>,
    recent_folders: Vec<PathBuf>,
    recent_errors: HashMap<(bool, PathBuf), io::ErrorKind>,
    recent_check: Option<Task<()>>,
    assets_dir: PathBuf,
    themes: Themes,
    theme_mode: ThemeMode,
    appearance: gpui::WindowAppearance,
    system_accent: Option<u32>,
    theme_focus: FocusHandle,
    _appearance_observer: Subscription,
    _accent_task: Task<()>,
    #[cfg(feature = "pdf-export")]
    pdf_style: mden_export::PdfStyle,
    dialog_open: bool,
    drag_pending: bool,
    zoom_wheel: f32,
    tab_menu: Option<tabs::TabMenu>,
    notices: VecDeque<Notice>,
    watch: Option<WatchPaths>,
    sidebar_open: bool,
    docks: docks::Docks,
    dock_drag: Option<docks::DockDrag>,
    folder_width: f32,
    files_scroll: UniformListScrollHandle,
    expanded_folders: HashSet<PathBuf>,
    folder_rows: Rc<[FolderRow]>,
    outline_open: bool,
    outline_width: f32,
    outline_scroll: UniformListScrollHandle,
    /// The heading last revealed in the outline.
    outline_revealed: Option<usize>,
    folder: Option<PathBuf>,
    project_folder: Option<PathBuf>,
    project_tree: Option<ProjectTree>,
    /// Set to abandon the current scan.
    scan_stop: Arc<AtomicBool>,
    scanning: bool,
    scan_resting: bool,
    scan_again: bool,
    index: Rc<FileIndex>,
    picker: Option<Picker>,
    query: Entity<SourceEditor>,
    /// The text of the query that `matches` answer.
    matched_query: String,
    find: find::FindBar,
    matches: Vec<usize>,
    match_index: usize,
    quick_scroll: ScrollHandle,
    show_word_count: bool,
    word_count: Option<(mden_core::DocumentId, u64, usize)>,
    word_count_task: Option<(mden_core::DocumentId, u64, Task<()>)>,
    _query_observer: Subscription,
    _activation_observer: Subscription,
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
                .and_then(|path| paths::canonicalize(path).ok())
        {
            document.mark_saved(path);
        }
        let show_folder = folder.is_some();
        let mut notices = VecDeque::new();
        let assets_dir = match assets::directory() {
            Ok(directory) => directory,
            Err(error) => {
                notices.push_back(Notice::error(Message::LoadConfigurationFailed, error));
                assets::default_directory()
            }
        };
        if let Err(error) = crate::theme::load_fonts(cx) {
            notices.push_back(Notice::error(Message::LoadFontsFailed, error));
        }
        let appearance = window.appearance();
        let palette = themes.resolve(ThemeMode::System, appearance, None);
        let tab = Tab::new(document, palette, assets_dir.clone(), window, cx);
        let query = cx.new(|cx| SourceEditor::query(palette, cx));
        let find = find::FindBar::new(palette, window, cx);
        let appearance_observer = cx.observe_window_appearance(window, |workspace, window, cx| {
            workspace.appearance = window.appearance();
            if workspace.theme_mode == ThemeMode::System {
                workspace.refresh_theme(cx);
            }
        });
        let accent_task = cx.spawn(async move |workspace, cx| {
            crate::theme::watch_accent(|color| {
                let _ = workspace.update(cx, |workspace, cx| {
                    if workspace.system_accent != color {
                        workspace.system_accent = color;
                        workspace.refresh_theme(cx);
                    }
                });
            })
            .await;
        });
        let query_observer = cx.observe(&query, |workspace, query, cx| {
            // Moving the caret also notifies, but must keep the highlighted result.
            if workspace.picker.is_some()
                && *query.read(cx).document().rope() != workspace.matched_query.as_str()
            {
                workspace.update_matches(cx);
            }
        });
        let activation_observer = cx.observe_window_activation(window, |workspace, window, cx| {
            if window.is_window_active() {
                workspace.update_watch(cx);
                workspace.recheck_disk(cx);
                if workspace.showing_welcome() {
                    workspace.refresh_recent_paths(cx);
                }
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.can_close_window(window, cx))
                .unwrap_or(true)
        });
        let mut workspace = Self {
            tabs: vec![tab],
            selected: 0,
            home_open: false,
            tab_scroll: ScrollHandle::new(),
            tab_position: TabPosition::default(),
            tab_sidebar_width: tabs::DEFAULT_TAB_SIDEBAR_WIDTH,
            tab_strip: Default::default(),
            tab_drag: None,
            notice: Default::default(),
            focus,
            mode: Mode::Reader,
            rem_size: window.rem_size(),
            split_ratio: 0.5,
            split_reversed: false,
            full_width: false,
            markdown_toolbar: true,
            toolbar_position: [0.5, 0.],
            toolbar_dock: toolbar::ToolbarDock::Top,
            toolbar_grab: None,
            markdown_completion: true,
            spell_check: true,
            code_minimap: false,
            auto_save: true,
            settings_open: false,
            settings_focus: cx.focus_handle(),
            document_commands: export::COMMANDS
                .iter()
                .copied()
                .filter(|(_, command)| matches!(command, export::Command::Export(_)))
                .map(|(label, command)| (label, command, cx.focus_handle()))
                .collect(),
            auto_save_focus: cx.focus_handle(),
            reset_preferences_focus: cx.focus_handle(),
            minimap_focus: cx.focus_handle(),
            spell_check_focus: cx.focus_handle(),
            language_focus: cx.focus_handle(),
            scale_focus: cx.focus_handle(),
            settings_selection: None,
            markdown_toolbar_strip: Rc::default(),
            markdown_toolbar_scroll: ScrollHandle::new(),
            table_grid: None,
            table_grid_focus: cx.focus_handle(),
            html_menu: false,
            session_path: None,
            session_saver: Default::default(),
            recent_files: Vec::new(),
            recent_folders: Vec::new(),
            recent_errors: HashMap::new(),
            recent_check: None,
            assets_dir,
            themes,
            theme_mode: ThemeMode::System,
            appearance,
            system_accent: None,
            theme_focus: cx.focus_handle(),
            _appearance_observer: appearance_observer,
            _accent_task: accent_task,
            #[cfg(feature = "pdf-export")]
            pdf_style: mden_export::PdfStyle::default(),
            dialog_open: false,
            drag_pending: false,
            zoom_wheel: 0.,
            tab_menu: None,
            notices,
            watch,
            sidebar_open: show_folder,
            docks: Default::default(),
            dock_drag: None,
            folder_width: split::DEFAULT_NAVIGATION_WIDTH,
            files_scroll: UniformListScrollHandle::new(),
            expanded_folders: HashSet::new(),
            folder_rows: Rc::default(),
            outline_open: false,
            outline_width: split::DEFAULT_NAVIGATION_WIDTH,
            outline_scroll: UniformListScrollHandle::new(),
            outline_revealed: None,
            folder: None,
            project_folder: None,
            project_tree: None,
            scan_stop: Arc::default(),
            scanning: false,
            scan_resting: false,
            scan_again: false,
            index: Rc::default(),
            picker: None,
            query,
            matched_query: String::new(),
            find,
            matches: Vec::new(),
            match_index: 0,
            quick_scroll: ScrollHandle::new(),
            show_word_count: false,
            word_count: None,
            word_count_task: None,
            _query_observer: query_observer,
            _activation_observer: activation_observer,
        };
        if let Some(folder) = folder {
            workspace.set_project_folder(folder);
        }
        workspace.sync_folder(cx);
        if workspace.folder.is_none() {
            workspace.update_watch(cx);
        }
        workspace
    }

    fn step_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_menu.take().is_some() {
            cx.notify();
        }
        let editor = self.active().editor.clone();
        editor.update(cx, |editor, cx| editor.step_history(redo, window, cx));
        window.focus(&editor.read(cx).focus_handle(cx), cx);
    }

    fn active(&self) -> &Tab {
        &self.tabs[self.selected]
    }

    fn showing_welcome(&self) -> bool {
        self.home_open || self.active().welcome
    }

    /// Whether keys go to the rendered document in Reader or in Split's Reader pane.
    fn reader_has_focus(&self, window: &Window) -> bool {
        matches!(self.mode, Mode::Reader | Mode::Split)
            && !self.showing_welcome()
            && !self.settings_open
            && self.picker.is_none()
            && self.focus.is_focused(window)
    }

    fn document_folder<'a>(&'a self, cx: &'a App) -> Option<&'a Path> {
        let project = self.project_folder.as_deref();
        if !self.showing_welcome()
            && let Some(file) = self.active().editor.read(cx).document().path()
            && project.is_none_or(|root| !file.starts_with(root))
        {
            return file.parent();
        }
        project
    }

    fn toggle_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.home_open = !self.home_open && !self.active().welcome;
        self.table_grid = None;
        self.html_menu = false;
        self.tab_menu = None;
        self.picker = None;
        self.focus_panel(window, cx);
        cx.notify();
    }

    fn palette(&self) -> Palette {
        self.themes
            .resolve(self.theme_mode, self.appearance, self.system_accent)
    }

    fn focus_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.active();
        let line = scroll::for_block(tab.editor.read(cx).document(), tab.reader_anchor())
            .unwrap_or_default() as usize;
        self.focus_panel_at(line, window, cx);
    }

    fn focus_panel_at(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        self.sync_folder(cx);
        self.settings_open = false;
        self.settings_selection = None;
        if self.showing_welcome() {
            window.focus(&self.focus, cx);
            self.refresh_recent_paths(cx);
            return;
        }
        let live = self.mode == Mode::LivePreview;
        self.active().editor.update(cx, |editor, cx| {
            editor.close_context_menu(cx);
            editor.minimap = self.code_minimap;
            editor.set_live(live, line, window, cx);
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
        let spell_check = self.spell_check;
        self.active().editor.update(cx, |editor, cx| {
            editor.configure_spelling(spell_check, cx);
            editor.configure_completion(
                self.markdown_completion,
                self.folder
                    .as_ref()
                    .map(|root| (root.clone(), self.index.clone())),
                cx,
            );
        });
    }

    fn toggle_spell_check(&mut self, cx: &mut Context<Self>) {
        self.spell_check = !self.spell_check;
        self.configure_editor_completion(cx);
        cx.notify();
    }

    fn toggle_markdown_completion(&mut self, cx: &mut Context<Self>) {
        self.markdown_completion = !self.markdown_completion;
        self.configure_editor_completion(cx);
        cx.notify();
    }

    fn change_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.home_open = false;
        self.table_grid = None;
        self.html_menu = false;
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
            && matches!(
                (previous, mode),
                (_, Mode::Split | Mode::Reader) | (Mode::Reader, Mode::Source)
            )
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
                tab.scroll_reader(anchor, cx);
            }
            if mode != Mode::Reader
                && let Some(line) = line
            {
                editor.update(cx, |editor, cx| editor.scroll_to_line(line, cx));
            }
        }
        cx.notify();
    }

    fn follow_source(&mut self, line: f32, cx: &mut Context<Self>) {
        if let Some(anchor) = scroll::for_line(self.active().editor.read(cx).document(), line) {
            self.tabs[self.selected].scroll_reader(anchor, cx);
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
        self.follow_outline(cx);
        cx.notify();
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.home_open = false;
        self.table_grid = None;
        self.html_menu = false;
        self.tab_menu = None;
        self.selected = index;
        if let Some(reload) = &mut self.tabs[index].reload {
            reload.unseen = false;
        }
        self.find.origin = self.active().editor.read(cx).selected_range().start;
        self.reveal_selected_tab();
        self.focus_panel(window, cx);
        self.reset_outline_scroll(cx);
        cx.notify();
    }

    fn set_tab_position(&mut self, position: TabPosition, cx: &mut Context<Self>) {
        if self.tab_position == position {
            return;
        }
        let orientation_changed = self.tab_position.is_vertical() != position.is_vertical();
        self.tab_position = position;
        self.tab_drag = None;
        self.tab_menu = None;
        if orientation_changed {
            self.reset_tab_scroll();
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

    fn create_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.new_document_mode();
        if self.active().welcome {
            self.change_mode(mode, window, cx);
        } else {
            self.add_tab(Document::new("", None), mode, window, cx);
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

    fn request_close_tab(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open {
            return;
        }
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id() == id) else {
            return;
        };
        if !tab.editor.read(cx).document().is_dirty() {
            self.close_tab(id, window, cx);
            return;
        }
        let resume_auto_save = tab.auto_save_task.take().is_some();
        self.dialog_open = true;
        let i18n = I18n::get(cx);
        let answer = prompt::show(
            self.palette(),
            PromptLevel::Warning,
            &i18n.text(Message::UnsavedChanges),
            Some(&i18n.text(Message::DiscardDocumentEdits)),
            &[
                PromptButton::cancel(i18n.text(Message::Cancel)),
                PromptButton::new(i18n.text(Message::Discard)),
            ],
            window,
            cx,
        );
        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let answer = answer.await;
                let _ = cx.update(|window, cx| {
                    weak.update(cx, |this, cx| {
                        this.finish_dialog(cx);
                        if answer == Some(1) {
                            this.close_tab(id, window, cx);
                        } else if resume_auto_save
                            && let Some(index) = this.tabs.iter().position(|tab| tab.id() == id)
                        {
                            this.queue_auto_save(index, cx);
                        }
                    })
                });
            })
            .detach();
    }

    fn close_tab(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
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

    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_close_window(window, cx) {
            window.remove_window();
        }
    }

    fn can_close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.dialog_open {
            return false;
        }
        if self.session_path.is_none()
            && self
                .tabs
                .iter()
                .any(|tab| tab.editor.read(cx).document().is_dirty())
        {
            self.show_notice(
                Notice {
                    title: Message::SaveSessionFailed,
                    detail: NoticeDetail::Message(Message::SessionDirectoryUnavailable),
                },
                cx,
            );
            return false;
        }
        let Err(error) = self.persist_session(window, cx) else {
            return true;
        };
        self.show_error(Message::SaveSessionFailed, &error, cx);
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
                        this.finish_dialog(cx);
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
        let mut failed = Vec::new();
        for path in paths {
            if path.is_dir() {
                self.open_folder_path(path.clone(), window, cx);
            } else if let Err(error) = self.open_file(path.clone(), window, cx) {
                failed.push(format!("{} · {error}", path.display()));
            }
        }
        if !failed.is_empty() {
            self.show_error(Message::OpenFailed, failed.join("\n"), cx);
        }
    }

    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_paths(std::slice::from_ref(&path), window, cx);
    }

    /// The revision of the active document, which `mden --perf-typing` checks.
    pub fn active_revision(&self, cx: &App) -> u64 {
        self.active().editor.read(cx).document().revision()
    }

    /// Moves the caret to the start of a line, where `mden --perf-typing` types.
    pub fn edit_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active().editor.update(cx, |editor, cx| {
            let rope = editor.document().rope();
            let byte = rope.line_to_byte(line.min(rope.len_lines() - 1));
            editor.activate_at(byte, window, cx);
        });
    }

    /// The first block shown by the active Reader, which `mden --perf-scroll` checks.
    pub fn reader_top_block(&self) -> usize {
        self.active().reader.logical_scroll_top().item_ix
    }

    fn open_markdown_link(
        &mut self,
        link: &OpenMarkdownLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.open_file(link.path.clone(), window, cx) {
            self.show_error(
                Message::OpenFailed,
                format!("{} · {error}", link.path.display()),
                cx,
            );
            return;
        }
        if let Some(fragment) = &link.fragment
            && let Some(line) = self
                .active()
                .editor
                .read(cx)
                .document()
                .ast()
                .anchor_line(fragment)
        {
            self.go_to_document_line(line, window, cx);
        }
    }

    fn open_folder_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.set_project_folder(path);
        let already_showing = self.folder == self.project_folder;
        if let Some(folder) = &self.project_folder {
            self.recent_errors.remove(&(true, folder.clone()));
            welcome::remember_path(&mut self.recent_folders, folder.clone());
        }
        self.sidebar_open = true;
        if self.showing_welcome() {
            self.focus_panel(window, cx);
        } else if self
            .active()
            .editor
            .read(cx)
            .document()
            .path()
            .is_some_and(|file| {
                self.project_folder
                    .as_ref()
                    .is_some_and(|folder| file.starts_with(folder))
            })
        {
            self.sync_folder(cx);
        } else {
            self.toggle_home(window, cx);
        }
        if already_showing {
            self.refresh_folder(cx);
        }
        cx.notify();
    }

    fn open_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> std::io::Result<()> {
        let path = paths::canonicalize(&path).unwrap_or(path);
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
        self.add_tab(Document::new(&text, Some(path)), self.mode, window, cx);
        Ok(())
    }

    fn set_project_folder(&mut self, path: PathBuf) {
        let path = paths::canonicalize(&path).unwrap_or(path);
        if self.project_folder.as_ref() != Some(&path) {
            self.project_tree = None;
            self.project_folder = Some(path);
        }
    }

    fn sync_folder(&mut self, cx: &mut Context<Self>) {
        let folder = self.document_folder(cx).map(Path::to_owned);
        if self.folder == folder {
            return;
        }
        let index = std::mem::take(&mut self.index);
        let expanded = std::mem::take(&mut self.expanded_folders);
        let scroll = std::mem::replace(&mut self.files_scroll, UniformListScrollHandle::new());
        if self.project_folder.is_some() && self.folder == self.project_folder {
            self.project_tree = Some(ProjectTree {
                index,
                expanded,
                scroll,
            });
        }
        if folder.is_some()
            && folder == self.project_folder
            && let Some(tree) = self.project_tree.take()
        {
            self.index = tree.index;
            self.expanded_folders = tree.expanded;
            self.files_scroll = tree.scroll;
        }
        self.folder = folder;
        self.update_folder_rows();
        self.scan_stop.store(true, Ordering::Relaxed);
        self.scan_stop = Arc::default();
        self.scanning = false;
        self.scan_resting = false;
        self.scan_again = false;
        self.configure_editor_completion(cx);
        if self.picker == Some(Picker::Files) {
            self.update_matches(cx);
        }
        self.update_watch(cx);
        self.refresh_folder(cx);
    }

    fn refresh_folder(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.folder.clone() else {
            return;
        };
        if self.scanning || self.scan_resting {
            self.scan_again = true;
            return;
        }
        let stop = self.scan_stop.clone();
        self.scanning = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let started = Instant::now();
            let stopped = stop.clone();
            let scanned = cx
                .background_spawn(async move {
                    match FileIndex::scan(&path, &stopped) {
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            Ok(FileIndex::default())
                        }
                        result => result,
                    }
                })
                .await;
            let _ = weak.update(cx, |workspace, cx| {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                workspace.scanning = false;
                workspace.scan_resting = true;
                match scanned {
                    Ok(index) if workspace.index.paths != index.paths => {
                        let highlighted = workspace.highlighted_file();
                        workspace.replace_file_index(Rc::new(index));
                        workspace.configure_editor_completion(cx);
                        if workspace.picker == Some(Picker::Files) {
                            workspace.update_matches(cx);
                            workspace.highlight_file(highlighted);
                        }
                    }
                    Ok(_) => {}
                    Err(error) => workspace.show_error(Message::ReadFolderFailed, error, cx),
                }
                cx.notify();
            });
            cx.background_executor()
                .timer(started.elapsed() * SCAN_REST)
                .await;
            let _ = weak.update(cx, |workspace, cx| {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                workspace.scan_resting = false;
                if std::mem::take(&mut workspace.scan_again) {
                    workspace.refresh_folder(cx);
                }
            });
        })
        .detach();
    }

    fn replace_file_index(&mut self, index: Rc<FileIndex>) {
        self.expanded_folders.retain(|path| index.has_folder(path));
        self.index = index;
        self.update_folder_rows();
    }

    fn update_folder_rows(&mut self) {
        self.folder_rows = self.index.folder_rows(&self.expanded_folders).into();
    }

    fn save(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        let menu = self.tab_menu.take();
        if menu.is_some() {
            cx.notify();
        }
        if self.dialog_open || (menu.is_none() && self.home_open) {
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
        if tab.welcome {
            return;
        }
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
                        workspace.finish_dialog(cx);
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
        let path = paths::canonicalize(&path).unwrap_or(path);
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
        if !self.check_before_save(index, &path, true, cx) {
            return;
        }
        self.write_tab(index, path, false, cx);
    }

    fn queue_auto_save(&mut self, index: usize, cx: &mut Context<Self>) {
        self.queue_auto_save_after(index, AUTO_SAVE_DELAY, cx);
    }

    fn queue_auto_save_after(&mut self, index: usize, delay: Duration, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[index];
        let document = tab.editor.read(cx).document();
        tab.auto_save_task = (self.auto_save && document.is_dirty() && document.path().is_some())
            .then(|| {
                let id = tab.id();
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = weak.update(cx, |workspace, cx| workspace.auto_save_tab(id, cx));
                })
            });
    }

    fn auto_save_tab(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id() == id) else {
            return;
        };
        let tab = &mut self.tabs[index];
        tab.auto_save_task = None;
        let editor = tab.editor.read(cx);
        let document = editor.document();
        let Some(path) = document
            .path()
            .filter(|_| self.auto_save && document.is_dirty())
        else {
            return;
        };
        let path = path.to_owned();
        if editor.is_composing() {
            self.queue_auto_save(index, cx);
        } else if self.check_before_save(index, &path, false, cx) {
            self.write_tab(index, path, true, cx);
        }
    }

    fn write_tab(&mut self, index: usize, path: PathBuf, auto: bool, cx: &mut Context<Self>) {
        let editor = self.tabs[index].editor.clone();
        let previous_path = editor.read(cx).document().path().map(Path::to_owned);
        // An auto-save tries again later instead of holding the interface.
        let attempts = if auto { 1 } else { write::ATTEMPTS };
        if let Err(error) = write_document(editor.read(cx).document(), &path, attempts) {
            if auto {
                let tab = &mut self.tabs[index];
                tab.save_failures += 1;
                let failures = tab.save_failures;
                let delay = if failures == 1 {
                    AUTO_SAVE_DELAY
                } else {
                    AUTO_SAVE_RETRY
                };
                self.queue_auto_save_after(index, delay, cx);
                // Another program may hold the file for a moment: report the second failure, once.
                if failures != 2 {
                    return;
                }
            }
            self.show_error(
                Message::SaveFailed,
                format!("{}: {error}", path.display()),
                cx,
            );
            return;
        }
        let path = paths::canonicalize(&path).unwrap_or(path);
        let tab = &mut self.tabs[index];
        tab.welcome = false;
        tab.disk = None;
        tab.disk_syncs += 1;
        tab.auto_save_task = None;
        tab.save_failures = 0;
        editor.update(cx, |editor, cx| {
            editor.document_mut().mark_saved(path.clone());
            cx.notify();
        });
        if previous_path.as_ref() != Some(&path) {
            if index == self.selected {
                self.sync_folder(cx);
            }
            self.update_watch(cx);
            if self
                .folder
                .as_ref()
                .is_some_and(|folder| path.starts_with(folder))
            {
                self.refresh_folder(cx);
            }
        }
        cx.notify();
    }

    fn update_watch(&mut self, cx: &mut Context<Self>) {
        self.request_watch(Vec::new(), cx);
    }

    fn request_watch(&mut self, changed_ancestors: Vec<PathBuf>, cx: &mut Context<Self>) {
        let files = self
            .tabs
            .iter()
            .filter_map(|tab| tab.editor.read(cx).document().path().map(Path::to_owned))
            .collect();
        if let Some(watch) = &mut self.watch
            && let Err(error) = watch(WatchRequest {
                folder: self.folder.clone(),
                files,
                changed_ancestors,
            })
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
        if !self.notices.contains(&notice) {
            self.notices.push_back(notice);
            cx.notify();
        }
    }

    fn show_pending_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open {
            return;
        }
        let Some(notice) = self.notices.front() else {
            return;
        };
        let i18n = I18n::get(cx);
        self.dialog_open = true;
        let answer = prompt::show(
            self.palette(),
            PromptLevel::Critical,
            &i18n.text(notice.title),
            Some(&notice.detail(&i18n)),
            &[PromptButton::ok(i18n.text(Message::Ok))],
            window,
            cx,
        );
        cx.spawn(async move |weak, cx| {
            answer.await;
            let _ = weak.update(cx, |workspace, cx| {
                workspace.notices.pop_front();
                workspace.finish_dialog(cx);
            });
        })
        .detach();
    }

    fn finish_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog_open = false;
        if !self.notices.is_empty() {
            cx.notify();
        }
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
        let mode = if self.palette().is_dark() {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        self.set_theme_mode(mode, cx);
    }

    fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            self.refresh_theme(cx);
        }
    }

    fn refresh_theme(&mut self, cx: &mut Context<Self>) {
        let palette = self.palette();
        for tab in &self.tabs {
            tab.editor
                .update(cx, |editor, cx| editor.set_theme(palette, cx));
        }
        self.query
            .update(cx, |editor, cx| editor.set_theme(palette, cx));
        self.find.set_theme(palette, cx);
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
            .child(self.settings_button(window, cx))
            .children({
                let editable = !self.showing_welcome() && self.mode != Mode::Reader;
                let document = self.active().editor.read(cx).document();
                let history = [
                    (Icon::Undo, "title-undo", Message::Undo, "Ctrl+Z", false),
                    (Icon::Redo, "title-redo", Message::Redo, "Ctrl+Y", true),
                ];
                history.map(|(icon, id, message, shortcut, redo)| {
                    let enabled = editable
                        && if redo {
                            document.can_redo()
                        } else {
                            document.can_undo()
                        };
                    icon.bar_button_with_enabled(
                        id,
                        (i18n.text(message), shortcut),
                        false,
                        false,
                        theme,
                        enabled,
                    )
                    .when(enabled, |button| {
                        button.on_click(cx.listener(move |this, _, window, cx| {
                            this.step_history(redo, window, cx)
                        }))
                    })
                })
            })
            .child(
                Icon::Plus
                    .bar_button(
                        "open-or-create",
                        i18n.text(Message::OpenOrCreate),
                        false,
                        self.showing_welcome(),
                        theme,
                    )
                    .aria_toggled(if self.showing_welcome() {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_home(window, cx))),
            )
            .when(!self.auto_save, |row| {
                let tab = self.active();
                let document = tab.editor.read(cx).document();
                let can_save =
                    !self.showing_welcome() && (document.path().is_none() || document.is_dirty());
                let button_theme = Palette {
                    raised: if can_save {
                        theme.raised
                    } else {
                        theme.surface
                    },
                    ..theme
                };
                row.child(
                    Icon::Save
                        .bar_button(
                            "title-save-file",
                            (i18n.text(Message::Save), "Ctrl+S"),
                            false,
                            false,
                            button_theme,
                        )
                        .when(!can_save, |button| button.opacity(0.55))
                        .when(can_save, |button| {
                            button.on_click(cx.listener(|this, _, window, cx| {
                                if this.tab_menu.take().is_some() {
                                    cx.notify();
                                }
                                this.save(false, window, cx);
                            }))
                        }),
                )
            })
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
                            this.close_window(window, cx);
                        }))
                    }),
                )
            })
    }
}

fn block_count(document: &Document) -> usize {
    document.ast().blocks.len() + usize::from(document.ast().frontmatter.is_some())
}

/// Vertical rule between groups of commands in the status bar and the Markdown toolbar.
fn bar_separator(theme: Palette) -> gpui::Div {
    div()
        .w(RULE_WIDTH)
        .h(rems(1.125))
        .mx(rems(0.1875))
        .flex_shrink_0()
        .bg(rgb(theme.border))
}

fn button(
    id: &'static str,
    text: impl IntoElement,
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

fn write_document(document: &Document, path: &Path, attempts: u32) -> std::io::Result<()> {
    // Follow links, and use a form of the path that Windows accepts whatever its length.
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| {
        match (path.parent().map(std::fs::canonicalize), path.file_name()) {
            (Some(Ok(directory)), Some(name)) => directory.join(name),
            _ => path.to_owned(),
        }
    });
    let mut file = write::create(&target)?;
    document.write_to(file.as_file_mut())?;
    file.as_file().sync_all()?;
    write::persist(file, &target, attempts)
}
