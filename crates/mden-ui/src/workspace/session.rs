use std::{
    error::Error,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use gpui::{App, Bounds, Context, Task, Window, WindowBounds, point, px, rems, size};
use mden_core::Document;
use serde::{Deserialize, Serialize};

use crate::{
    assets,
    dimensions::{DEFAULT_REM_SIZE, default_window_size},
    i18n::{I18n, Language, Message},
    live::PreviewPosition,
    scroll,
};

use super::{
    Mode, Notice, NoticeDetail, Tab, TabPosition, ThemeMode, Workspace,
    split::{DEFAULT_NAVIGATION_WIDTH, MIN_NAVIGATION_WIDTH},
    tabs::{DEFAULT_TAB_SIDEBAR_WIDTH, MIN_TAB_SIDEBAR_WIDTH},
    toolbar::ToolbarDock,
    welcome::{RECENT_PATH_LIMIT, remember_path},
};

/// The delay between a change and the session write it triggers. Further changes during
/// the delay join the same write.
const SAVE_DELAY: Duration = Duration::from_secs(1);

pub fn session_path() -> Option<PathBuf> {
    assets::config_directory().map(|directory| directory.join("session.toml"))
}

/// The session read at launch.
#[derive(Default)]
pub struct Restored {
    session: Option<Session>,
    recovery: Option<Recovery>,
}

impl Restored {
    pub fn window_bounds(&self, cx: &App) -> Option<WindowBounds> {
        self.session.as_ref()?.window_bounds(cx)
    }
}

/// A session file that could not be read whole. A copy of it is kept beside, since the
/// next write replaces it.
struct Recovery {
    copy: PathBuf,
    cause: RecoveryCause,
}

enum RecoveryCause {
    /// Entries that took their default value. An element of a list is named with its index.
    Entries(Vec<String>),
    /// The file is not TOML, and the session starts afresh.
    Syntax(String),
}

/// Writes the session as it changes, so that a crash loses at most the last second.
#[derive(Default)]
pub(super) struct SessionSaver {
    /// The text last handed to a write.
    queued: String,
    generation: u64,
    /// The generation of the text on disk. An older text is never written over it.
    written: Arc<Mutex<u64>>,
    pending: Option<Task<()>>,
    observers: Vec<gpui::Subscription>,
}

impl SessionSaver {
    fn write(&mut self, path: PathBuf, text: String) -> impl FnOnce() -> io::Result<()> + use<> {
        self.generation += 1;
        self.queued.clone_from(&text);
        let (generation, written) = (self.generation, self.written.clone());
        move || {
            let mut written = written.lock().unwrap_or_else(PoisonError::into_inner);
            if *written >= generation {
                return Ok(());
            }
            write_file(&path, &text)?;
            *written = generation;
            Ok(())
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Session {
    window: Option<SavedWindow>,
    mode: Mode,
    theme: Option<ThemeMode>,
    #[serde(skip_serializing)]
    dark: Option<bool>,
    full_width: bool,
    tab_position: Option<TabPosition>,
    #[serde(skip_serializing)]
    vertical_tabs: bool,
    tab_sidebar_width: f32,
    markdown_toolbar: bool,
    toolbar_position: [f32; 2],
    toolbar_dock: Option<ToolbarDock>,
    markdown_completion: bool,
    spell_check: bool,
    code_minimap: bool,
    auto_save: bool,
    rem_size: f32,
    language: Option<Language>,
    split_ratio: f32,
    split_reversed: bool,
    show_word_count: bool,
    find: super::find::FindOptions,
    folder: Option<SavedPath>,
    #[serde(rename = "sidebar", skip_serializing)]
    legacy_sidebar: Option<LegacySidebar>,
    sidebar_open: bool,
    docks: super::docks::Docks,
    folder_width: f32,
    outline_open: bool,
    outline_width: f32,
    recent_files: Option<Vec<SavedPath>>,
    recent_folders: Vec<SavedPath>,
    selected: usize,
    tabs: Vec<SavedTab>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            window: None,
            mode: Mode::Reader,
            theme: None,
            dark: None,
            full_width: false,
            tab_position: None,
            vertical_tabs: false,
            tab_sidebar_width: DEFAULT_TAB_SIDEBAR_WIDTH,
            markdown_toolbar: true,
            toolbar_position: [0.5, 0.],
            toolbar_dock: None,
            markdown_completion: true,
            spell_check: true,
            code_minimap: false,
            auto_save: true,
            rem_size: f32::from(DEFAULT_REM_SIZE),
            language: None,
            split_ratio: 0.5,
            split_reversed: false,
            show_word_count: false,
            find: Default::default(),
            folder: None,
            legacy_sidebar: None,
            sidebar_open: false,
            docks: Default::default(),
            folder_width: DEFAULT_NAVIGATION_WIDTH,
            outline_open: false,
            outline_width: DEFAULT_NAVIGATION_WIDTH,
            recent_files: None,
            recent_folders: Vec::new(),
            selected: 0,
            tabs: Vec::new(),
        }
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum LegacySidebar {
    Files,
    Outline,
}

impl Session {
    pub(super) fn mode(&self) -> Mode {
        self.mode
    }

    fn theme_mode(&self) -> ThemeMode {
        self.theme.unwrap_or(match self.dark {
            Some(true) => ThemeMode::Dark,
            Some(false) => ThemeMode::Light,
            None => ThemeMode::System,
        })
    }

    fn panel_visibility(&self) -> (bool, bool) {
        let legacy_outline = self.legacy_sidebar == Some(LegacySidebar::Outline);
        (
            self.sidebar_open && !legacy_outline,
            self.outline_open || (self.sidebar_open && legacy_outline),
        )
    }

    fn tab_position(&self) -> TabPosition {
        self.tab_position.unwrap_or(if self.vertical_tabs {
            TabPosition::Left
        } else {
            TabPosition::Top
        })
    }

    /// Older sessions docked the toolbar only at the top, recorded as a zero vertical position.
    fn toolbar_dock(&self) -> ToolbarDock {
        self.toolbar_dock
            .unwrap_or(if self.toolbar_position[1] == 0. {
                ToolbarDock::Top
            } else {
                ToolbarDock::Floating
            })
    }

    pub fn load(path: &Path) -> Result<Option<Self>, Box<dyn Error>> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(Some(toml::from_str(without_bom(&text))?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Reads the session at launch. Entries that cannot be read take their default value
    /// instead of costing the whole session, and the file as found is copied to
    /// `session.toml.invalid`. Fails, leaving the file untouched, when it cannot be read
    /// from the disk or copied.
    pub fn restore(path: &Path) -> Result<Restored, Box<dyn Error>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Restored::default()),
            Err(error) => return Err(error.into()),
        };
        let parsed = String::from_utf8(bytes).map_err(|error| error.to_string());
        let (session, cause) = match parsed.as_deref().map(without_bom) {
            Ok(text) => match toml::from_str::<toml::Table>(text) {
                Ok(table) => match Self::recover(table) {
                    (session, reset) if reset.is_empty() => {
                        return Ok(Restored {
                            session: Some(session),
                            recovery: None,
                        });
                    }
                    (session, reset) => (Some(session), RecoveryCause::Entries(reset)),
                },
                Err(error) => (None, RecoveryCause::Syntax(error.to_string())),
            },
            Err(error) => (None, RecoveryCause::Syntax(error.clone())),
        };
        let mut copy = path.as_os_str().to_owned();
        copy.push(".invalid");
        let copy = PathBuf::from(copy);
        fs::copy(path, &copy)?;
        Ok(Restored {
            session,
            recovery: Some(Recovery { copy, cause }),
        })
    }

    /// The session made of the entries of `table` that can be read, with the names of
    /// those that cannot. A list keeps its readable elements.
    fn recover(table: toml::Table) -> (Self, Vec<String>) {
        // Every entry has a default, so each one can be tried alone.
        let accepts = |key: &str, value: toml::Value| {
            toml::Value::Table(toml::Table::from_iter([(key.to_owned(), value)]))
                .try_into::<Self>()
                .is_ok()
        };
        let mut kept = toml::Table::new();
        let mut reset = Vec::new();
        for (key, value) in table {
            if accepts(&key, value.clone()) {
                kept.insert(key, value);
                continue;
            }
            let toml::Value::Array(items) = value else {
                reset.push(key);
                continue;
            };
            let (valid, invalid): (Vec<_>, Vec<_>) = items
                .into_iter()
                .enumerate()
                .partition(|(_, item)| accepts(&key, toml::Value::Array(vec![item.clone()])));
            let valid: Vec<_> = valid.into_iter().map(|(_, item)| item).collect();
            if !valid.is_empty() && accepts(&key, toml::Value::Array(valid.clone())) {
                reset.extend(
                    invalid
                        .into_iter()
                        .map(|(index, _)| format!("{key}[{index}]")),
                );
                kept.insert(key, toml::Value::Array(valid));
            } else {
                reset.push(key);
            }
        }
        let session = toml::Value::Table(kept).try_into().unwrap_or_default();
        (session, reset)
    }

    pub fn window_bounds(&self, cx: &App) -> Option<WindowBounds> {
        let window = self.window.as_ref()?;
        let [x, y, width, height] = window.bounds;
        if !window.bounds.iter().all(|value| value.is_finite()) || width <= 0. || height <= 0. {
            return None;
        }
        let bounds = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
        let visible_length = rems(4.).to_pixels(DEFAULT_REM_SIZE);
        let visible = cx.displays().iter().any(|display| {
            let overlap = display.bounds().intersect(&bounds);
            overlap.size.width >= visible_length && overlap.size.height >= visible_length
        });
        let bounds = if visible {
            bounds
        } else {
            Bounds::centered(None, bounds.size.min(&default_window_size()), cx)
        };
        Some(match window.mode {
            WindowMode::Windowed => WindowBounds::Windowed(bounds),
            WindowMode::Maximized => WindowBounds::Maximized(bounds),
            WindowMode::Fullscreen => WindowBounds::Fullscreen(bounds),
        })
    }

    #[cfg(test)]
    fn write(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        Ok(write_file(path, &toml::to_string(self)?)?)
    }
}

/// Editors may save a byte order mark, which TOML does not allow.
fn without_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Writes `text` to `path` unless the file already holds it. The text goes to a temporary
/// file first, so an interrupted write leaves the previous session whole.
fn write_file(path: &Path, text: &str) -> io::Result<()> {
    if fs::read(path).is_ok_and(|current| current == text.as_bytes()) {
        return Ok(());
    }
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing session directory"))?;
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    // An antivirus or a backup tool briefly holding the file refuses its replacement.
    let mut attempt = 0;
    loop {
        match file.persist(path) {
            Ok(_) => return Ok(()),
            Err(error) if attempt < 4 && error.error.kind() == io::ErrorKind::PermissionDenied => {
                file = error.file;
                std::thread::sleep(Duration::from_millis(50 << attempt));
                attempt += 1;
            }
            Err(error) => return Err(error.error),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct SavedWindow {
    bounds: [f32; 4],
    mode: WindowMode,
}

impl From<WindowBounds> for SavedWindow {
    fn from(value: WindowBounds) -> Self {
        let bounds = value.get_bounds();
        Self {
            bounds: [
                bounds.origin.x.into(),
                bounds.origin.y.into(),
                bounds.size.width.into(),
                bounds.size.height.into(),
            ],
            mode: match value {
                WindowBounds::Windowed(_) => WindowMode::Windowed,
                WindowBounds::Maximized(_) => WindowMode::Maximized,
                WindowBounds::Fullscreen(_) => WindowMode::Fullscreen,
            },
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum WindowMode {
    Windowed,
    Maximized,
    Fullscreen,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct SavedTab {
    path: Option<SavedPath>,
    welcome: Option<bool>,
    caret: usize,
    source_line: f32,
    reader_line: f32,
    preview: Option<PreviewPosition>,
    draft: Option<Draft>,
}

impl SavedTab {
    fn document(&self) -> io::Result<Document> {
        let path = self.path.as_ref().map(SavedPath::to_path_buf);
        if let Some(draft) = &self.draft {
            return Ok(Document::from_draft(&draft.text, &draft.saved, path));
        }
        let text = path
            .as_deref()
            .map(fs::read_to_string)
            .transpose()?
            .unwrap_or_default();
        Ok(Document::new(&text, path))
    }
}

#[derive(Deserialize, Serialize)]
struct Draft {
    text: String,
    saved: String,
}

#[cfg(windows)]
type NativeUnit = u16;
#[cfg(unix)]
type NativeUnit = u8;

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum SavedPath {
    Text(String),
    Native(Vec<NativeUnit>),
}

impl From<&Path> for SavedPath {
    fn from(path: &Path) -> Self {
        if let Some(text) = path.to_str() {
            return Self::Text(text.to_owned());
        }
        #[cfg(windows)]
        let units = {
            use std::os::windows::ffi::OsStrExt;
            path.as_os_str().encode_wide().collect()
        };
        #[cfg(unix)]
        let units = {
            use std::os::unix::ffi::OsStrExt;
            path.as_os_str().as_bytes().to_vec()
        };
        Self::Native(units)
    }
}

impl SavedPath {
    fn to_path_buf(&self) -> PathBuf {
        match self {
            Self::Text(path) => path.into(),
            Self::Native(units) => {
                #[cfg(windows)]
                {
                    use std::os::windows::ffi::OsStringExt;
                    std::ffi::OsString::from_wide(units).into()
                }
                #[cfg(unix)]
                {
                    use std::os::unix::ffi::OsStringExt;
                    std::ffi::OsString::from_vec(units.clone()).into()
                }
            }
        }
    }
}

impl Workspace {
    pub fn session_load_failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.show_error(Message::LoadSessionFailed, error, cx);
    }

    /// Restores the session read at launch and saves it at `path` from then on. A session
    /// that could not be read leaves the file untouched and is not saved.
    pub fn restore_session(
        &mut self,
        path: PathBuf,
        restored: Result<Restored, Box<dyn Error>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restored = match restored {
            Ok(restored) => restored,
            Err(error) => return self.session_load_failed(error.to_string(), cx),
        };
        self.enable_session(path, restored.session, window, cx);
        let Some(Recovery { copy, cause }) = restored.recovery else {
            return;
        };
        let file = copy.display().to_string();
        let (title, detail) = match cause {
            RecoveryCause::Entries(reset) => (
                Message::SessionPartlyRestored,
                NoticeDetail::Format(
                    Message::SessionEntriesReset,
                    vec![("entries", reset.join(", ")), ("file", file)],
                ),
            ),
            RecoveryCause::Syntax(error) => (
                Message::LoadSessionFailed,
                NoticeDetail::Format(
                    Message::SessionSetAside,
                    vec![("error", error.trim_end().to_owned()), ("file", file)],
                ),
            ),
        };
        self.show_notice(Notice { title, detail }, cx);
    }

    pub fn enable_session(
        &mut self,
        path: PathBuf,
        session: Option<Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.session_path = Some(path);
        let workspace = cx.entity();
        self.session_saver.observers = vec![
            cx.observe_in(&workspace, window, |workspace, _, window, cx| {
                workspace.schedule_session_save(window, cx);
            }),
            cx.observe_window_bounds(window, |workspace, window, cx| {
                workspace.schedule_session_save(window, cx);
            }),
        ];
        let Some(session) = session else { return };
        self.home_open = false;
        self.apply_preferences(&session, window, cx);
        let recover_recent_files = session.recent_files.is_none();
        self.recent_files = load_recent_paths(session.recent_files.unwrap_or_default());
        self.recent_folders = load_recent_paths(session.recent_folders);
        self.recent_check = None;
        self.recent_errors.clear();
        if let Some(folder) = session
            .folder
            .as_ref()
            .map(SavedPath::to_path_buf)
            .filter(|path| path.is_dir())
        {
            self.set_project_folder(folder);
        }

        let mut tabs = Vec::new();
        let mut selected = 0;
        let mut missing = 0;
        let mut drafts_on_disk = Vec::new();
        for (index, saved) in session.tabs.into_iter().enumerate() {
            let Ok(document) = saved.document() else {
                missing += 1;
                continue;
            };
            if recover_recent_files && let Some(path) = document.path() {
                remember_path(&mut self.recent_files, path.to_owned());
            }
            if document.is_dirty()
                && let Some(path) = document.path()
            {
                drafts_on_disk.push(path.to_owned());
            }
            if index <= session.selected {
                selected = tabs.len();
            }
            let reader_anchor = saved
                .reader_line
                .is_finite()
                .then(|| scroll::for_line(&document, saved.reader_line))
                .flatten();
            let source_line = if saved.source_line.is_finite() {
                saved.source_line
            } else {
                0.
            };
            let welcome = saved.welcome.unwrap_or(session.mode == Mode::Reader)
                && document.path().is_none()
                && !document.is_dirty()
                && document.rope().len_bytes() == 0;
            let mut tab = Tab::new(
                Some(document),
                self.palette(),
                self.assets_dir.clone(),
                window,
                cx,
            );
            tab.welcome = welcome;
            tab.editor.update(cx, |editor, cx| {
                editor.restore_position(saved.caret, source_line, saved.preview, cx);
            });
            if let Some(anchor) = reader_anchor {
                tab.scroll_reader(anchor, cx);
            }
            tabs.push(tab);
        }
        if !tabs.is_empty() {
            self.tabs = tabs;
            self.selected = selected;
        }
        if recover_recent_files && let Some(path) = self.active().editor.read(cx).document().path()
        {
            remember_path(&mut self.recent_files, path.to_owned());
        }
        self.reveal_selected_tab();
        let caret_line = self.active().editor.read(cx).position().0;
        self.focus_panel_at(caret_line, window, cx);
        self.reset_outline_scroll(cx);
        self.update_watch(cx);
        if !drafts_on_disk.is_empty() {
            self.files_changed(drafts_on_disk, cx);
        }
        if missing > 0 {
            self.show_notice(
                Notice {
                    title: Message::SessionRestored,
                    detail: NoticeDetail::MissingTabs(missing),
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Applies the settings and the layout of `session`, leaving documents and paths alone.
    pub(super) fn apply_preferences(
        &mut self,
        session: &Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(language) = session.language {
            I18n::set_language(language, cx);
        }
        self.set_theme_mode(session.theme_mode(), cx);
        self.mode = session.mode;
        self.full_width = session.full_width;
        self.tab_position = session.tab_position();
        self.tab_sidebar_width = if session.tab_sidebar_width.is_finite() {
            session.tab_sidebar_width.max(MIN_TAB_SIDEBAR_WIDTH)
        } else {
            DEFAULT_TAB_SIDEBAR_WIDTH
        };
        self.markdown_toolbar = session.markdown_toolbar;
        self.toolbar_position = session
            .toolbar_position
            .map(|v| if v.is_finite() { v.clamp(0., 1.) } else { 0. });
        self.toolbar_dock = session.toolbar_dock();
        self.markdown_completion = session.markdown_completion;
        self.spell_check = session.spell_check;
        self.code_minimap = session.code_minimap;
        self.auto_save = session.auto_save;
        window.set_rem_size(super::zoom::normalized_rem_size(px(session.rem_size)));
        self.rem_size = window.rem_size();
        self.reset_tab_scroll();
        self.split_ratio = if session.split_ratio.is_finite() {
            session.split_ratio.clamp(0.01, 0.99)
        } else {
            0.5
        };
        self.split_reversed = session.split_reversed;
        (self.sidebar_open, self.outline_open) = session.panel_visibility();
        self.docks = session.docks.validated();
        self.folder_width = navigation_width(session.folder_width);
        self.outline_width = navigation_width(session.outline_width);
        self.show_word_count = session.show_word_count;
        self.find.options = session.find;
    }

    /// Saves the session in the background after [`SAVE_DELAY`], unless a save is pending.
    fn schedule_session_save(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.session_path.is_none() || self.session_saver.pending.is_some() {
            return;
        }
        self.session_saver.pending = Some(cx.spawn_in(window, async move |workspace, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.session_saver.pending = None;
                workspace.save_session_in_background(window, cx);
            });
        }));
    }

    /// A failed write is retried with the next change, and reported when the window closes.
    fn save_session_in_background(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(path) = self.session_path.clone() else {
            return;
        };
        let Ok(text) = self.session_text(window, cx) else {
            return;
        };
        if text == self.session_saver.queued {
            return;
        }
        let write = self.session_saver.write(path, text);
        let write = cx.background_executor().spawn(async move { write() });
        cx.spawn(async move |workspace, cx| {
            if write.await.is_err() {
                let _ = workspace.update(cx, |workspace, _| workspace.session_saver.queued.clear());
            }
        })
        .detach();
    }

    /// Writes the session now, waiting for a background write in progress.
    pub(super) fn persist_session(
        &mut self,
        window: &Window,
        cx: &App,
    ) -> Result<(), Box<dyn Error>> {
        let Some(path) = self.session_path.clone() else {
            return Ok(());
        };
        let text = self.session_text(window, cx)?;
        self.session_saver.pending = None;
        Ok(self.session_saver.write(path, text)()?)
    }

    fn session_text(&self, window: &Window, cx: &App) -> Result<String, toml::ser::Error> {
        let mut tabs = Vec::with_capacity(self.tabs.len());
        for tab in &self.tabs {
            let editor = tab.editor.read(cx);
            let document = editor.document();
            let (caret, source_line, preview) = editor.session_position();
            let reader_line = scroll::for_block(
                document,
                tab.pending_reader.unwrap_or_else(|| tab.reader_anchor()),
            )
            .unwrap_or(source_line);
            tabs.push(SavedTab {
                path: document.path().map(SavedPath::from),
                welcome: Some(tab.welcome),
                caret,
                source_line,
                reader_line,
                preview,
                draft: document.is_dirty().then(|| Draft {
                    text: document.rope().to_string(),
                    saved: document.saved_text(),
                }),
            });
        }
        let session = Session {
            window: Some(window.window_bounds().into()),
            mode: self.mode,
            theme: Some(self.theme_mode),
            dark: None,
            full_width: self.full_width,
            tab_position: Some(self.tab_position),
            vertical_tabs: false,
            tab_sidebar_width: self.tab_sidebar_width,
            markdown_toolbar: self.markdown_toolbar,
            toolbar_position: self.toolbar_position,
            toolbar_dock: Some(self.toolbar_dock),
            markdown_completion: self.markdown_completion,
            spell_check: self.spell_check,
            code_minimap: self.code_minimap,
            auto_save: self.auto_save,
            rem_size: f32::from(window.rem_size()),
            language: Some(I18n::get(cx).language()),
            split_ratio: self.split_ratio,
            split_reversed: self.split_reversed,
            show_word_count: self.show_word_count,
            find: self.find.options,
            folder: self.project_folder.as_deref().map(SavedPath::from),
            legacy_sidebar: None,
            sidebar_open: self.sidebar_open,
            docks: self.docks,
            folder_width: self.folder_width,
            outline_open: self.outline_open,
            outline_width: self.outline_width,
            recent_files: Some(
                self.recent_files
                    .iter()
                    .map(|path| SavedPath::from(path.as_path()))
                    .collect(),
            ),
            recent_folders: self
                .recent_folders
                .iter()
                .map(|path| SavedPath::from(path.as_path()))
                .collect(),
            selected: self.selected,
            tabs,
        };
        toml::to_string(&session)
    }
}

fn navigation_width(width: f32) -> f32 {
    if width.is_finite() {
        width.max(MIN_NAVIGATION_WIDTH)
    } else {
        DEFAULT_NAVIGATION_WIDTH
    }
}

fn load_recent_paths(paths: Vec<SavedPath>) -> Vec<PathBuf> {
    paths
        .iter()
        .take(RECENT_PATH_LIMIT)
        .map(SavedPath::to_path_buf)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::docks::Side;
    use super::*;

    #[test]
    fn session_round_trips_native_paths_and_dirty_conflict_baselines() -> Result<(), Box<dyn Error>>
    {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("session.toml");
        #[cfg(windows)]
        let native = SavedPath::Native(vec![0xd800]);
        #[cfg(unix)]
        let native = SavedPath::Native(vec![0xff]);
        let expected_path = native.to_path_buf();
        let session = Session {
            full_width: true,
            tab_position: Some(TabPosition::Bottom),
            tab_sidebar_width: 17.5,
            docks: super::super::docks::Docks {
                folder: Side::Right,
                outline: Side::Right,
                locked: true,
                outline_first: true,
                ratio: 0.35,
            },
            markdown_toolbar: false,
            toolbar_position: [0.25, 0.75],
            toolbar_dock: Some(ToolbarDock::Right),
            markdown_completion: false,
            code_minimap: true,
            rem_size: 20.,
            language: Some(Language::French),
            split_reversed: true,
            sidebar_open: true,
            outline_open: true,
            recent_files: Some(vec![SavedPath::from(expected_path.as_path())]),
            recent_folders: vec![SavedPath::from(directory.path())],
            tabs: vec![
                SavedTab {
                    path: Some(SavedPath::from(expected_path.as_path())),
                    draft: Some(Draft {
                        text: "draft\r\n".to_owned(),
                        saved: "original\r\n".to_owned(),
                    }),
                    ..SavedTab::default()
                },
                SavedTab::default(),
            ],
            ..Session::default()
        };
        session.write(&path)?;
        let restored = Session::load(&path)?.ok_or("session was not saved")?;
        assert!(restored.full_width);
        assert_eq!(restored.docks.folder, Side::Right);
        assert_eq!(restored.docks.outline, Side::Right);
        assert!(restored.docks.locked);
        assert!(restored.docks.outline_first);
        assert_eq!(restored.docks.ratio, 0.35);

        assert_eq!(restored.tab_position(), TabPosition::Bottom);
        assert_eq!(restored.tab_sidebar_width, 17.5);
        assert!(!restored.markdown_toolbar);
        assert_eq!(restored.toolbar_position, [0.25, 0.75]);
        assert_eq!(restored.toolbar_dock(), ToolbarDock::Right);
        assert!(!restored.markdown_completion);
        assert!(restored.code_minimap);
        assert_eq!(restored.rem_size, 20.);
        assert_eq!(restored.language, Some(Language::French));
        assert!(restored.split_reversed);
        assert_eq!(restored.panel_visibility(), (true, true));
        assert_eq!(
            load_recent_paths(restored.recent_files.unwrap()),
            [expected_path.clone()]
        );
        assert_eq!(
            load_recent_paths(restored.recent_folders),
            [directory.path()]
        );
        assert_eq!(restored.tabs.len(), 2);
        let draft = restored.tabs[0].document()?;
        assert!(draft.is_dirty());
        assert_eq!(draft.path(), Some(expected_path.as_path()));
        assert_eq!(draft.rope(), "draft\r\n");
        assert!(draft.matches_saved_text("original\r\n"));
        assert!(!draft.matches_saved_text("external change\r\n"));
        let blank = restored.tabs[1].document()?;
        assert!(blank.path().is_none() && !blank.is_dirty());

        Session::default().write(&path)?;
        assert!(
            Session::load(&path)?
                .ok_or("session was not replaced")?
                .tabs
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn unreadable_entries_take_their_default_and_keep_a_copy() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("session.toml");
        let copy = directory.path().join("session.toml.invalid");
        assert!(Session::restore(&path)?.session.is_none());
        let text = "\u{feff}full_width = true\nrem_size = 'large'\n\
            [[tabs]]\ncaret = 3\n[[tabs]]\ncaret = 'end'\n[[tabs]]\ncaret = 5\n";
        fs::write(&path, text)?;
        let restored = Session::restore(&path)?;
        let session = restored.session.ok_or("the readable entries were lost")?;
        assert!(session.full_width);
        assert_eq!(session.rem_size, 16.);
        assert_eq!(
            session.tabs.iter().map(|tab| tab.caret).collect::<Vec<_>>(),
            [3, 5]
        );
        let Some(Recovery {
            copy: kept,
            cause: RecoveryCause::Entries(reset),
        }) = restored.recovery
        else {
            return Err("the unreadable entries were not reported".into());
        };
        assert_eq!(reset, ["rem_size", "tabs[1]"]);
        assert_eq!(kept, copy);
        assert_eq!(fs::read_to_string(&copy)?, text);

        fs::write(&path, "[window\nbounds = ")?;
        let restored = Session::restore(&path)?;
        assert!(restored.session.is_none());
        assert!(matches!(
            restored.recovery,
            Some(Recovery {
                cause: RecoveryCause::Syntax(_),
                ..
            })
        ));
        assert_eq!(fs::read_to_string(&copy)?, "[window\nbounds = ");

        fs::remove_file(&copy)?;
        fs::write(&path, "\u{feff}full_width = true\n")?;
        let restored = Session::restore(&path)?;
        assert!(restored.recovery.is_none() && restored.session.is_some_and(|s| s.full_width));
        assert!(!copy.exists());
        Ok(())
    }

    #[test]
    fn an_older_session_text_never_replaces_a_newer_one() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("session.toml");
        let mut saver = SessionSaver::default();
        let older = saver.write(path.clone(), "mode = 'reader'\n".into());
        let newer = saver.write(path.clone(), "mode = 'source'\n".into());
        newer()?;
        older()?;
        assert_eq!(fs::read_to_string(&path)?, "mode = 'source'\n");
        Ok(())
    }

    #[test]
    fn session_theme_accepts_legacy_preferences_and_restores_system() -> Result<(), Box<dyn Error>>
    {
        for (value, expected) in [
            ("", ThemeMode::System),
            ("dark = true", ThemeMode::Dark),
            ("dark = false", ThemeMode::Light),
            ("theme = 'system'\ndark = true", ThemeMode::System),
        ] {
            let session: Session = toml::from_str(value)?;
            assert_eq!(session.theme_mode(), expected);
        }
        for mode in [ThemeMode::System, ThemeMode::Dark, ThemeMode::Light] {
            let session = Session {
                theme: Some(mode),
                ..Default::default()
            };
            let encoded = toml::to_string(&session)?;
            assert!(!encoded.contains("dark ="));
            assert_eq!(toml::from_str::<Session>(&encoded)?.theme_mode(), mode);
        }
        Ok(())
    }

    #[test]
    fn legacy_panel_positions_restore_to_sides() -> Result<(), toml::de::Error> {
        let session: Session =
            toml::from_str("[docks]\nfolder='bottom'\noutline='top'\nfolder_height=12.0")?;
        assert_eq!(session.docks.folder, Side::Left);
        assert_eq!(session.docks.outline, Side::Right);
        Ok(())
    }
    #[test]
    fn older_floating_toolbars_stay_floating() -> Result<(), toml::de::Error> {
        let session: Session = toml::from_str("toolbar_position = [0.25, 0.75]")?;
        assert_eq!(session.toolbar_dock(), ToolbarDock::Floating);
        let session: Session =
            toml::from_str("toolbar_position = [0.25, 0.75]\ntoolbar_dock = 'left'")?;
        assert_eq!(session.toolbar_dock(), ToolbarDock::Left);
        Ok(())
    }

    #[test]
    fn older_sessions_use_default_layout() -> Result<(), toml::de::Error> {
        let session: Session = toml::from_str("full_width = true\ncollapsed = ['manual']")?;
        assert_eq!(session.docks.folder, Side::Left);
        assert_eq!(session.docks.outline, Side::Right);
        assert_eq!(session.tab_position(), TabPosition::Top);
        assert_eq!(session.tab_sidebar_width, DEFAULT_TAB_SIDEBAR_WIDTH);
        assert!(session.markdown_toolbar);
        assert_eq!(session.toolbar_position, [0.5, 0.]);
        assert_eq!(session.toolbar_dock(), ToolbarDock::Top);
        assert!(session.markdown_completion);
        assert!(!session.code_minimap);
        assert_eq!(session.rem_size, 16.);
        assert!(session.auto_save);
        assert_eq!(session.language, None);
        assert!(!session.split_reversed);
        assert_eq!(session.panel_visibility(), (false, false));
        let session: Session = toml::from_str("vertical_tabs = true")?;
        assert_eq!(session.tab_position(), TabPosition::Left);
        Ok(())
    }

    #[test]
    fn legacy_sidebar_restores_the_panel_that_was_visible() -> Result<(), toml::de::Error> {
        let files: Session = toml::from_str("sidebar = 'files'\nsidebar_open = true")?;
        let outline: Session = toml::from_str("sidebar = 'outline'\nsidebar_open = true")?;
        let hidden: Session = toml::from_str("sidebar = 'outline'\nsidebar_open = false")?;
        assert_eq!(files.panel_visibility(), (true, false));
        assert_eq!(outline.panel_visibility(), (false, true));
        assert_eq!(hidden.panel_visibility(), (false, false));
        Ok(())
    }
}
