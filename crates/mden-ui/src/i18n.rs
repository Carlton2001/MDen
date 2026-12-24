use std::{cell::RefCell, collections::HashMap, rc::Rc};

use fluent_bundle::{FluentBundle, FluentResource};
use gpui::{App, Global, SharedString};
use serde::{Deserialize, Serialize};

pub(crate) use fluent_bundle::FluentArgs;

const FRENCH: &str = include_str!("../../../locales/fr.ftl");
const ENGLISH: &str = include_str!("../../../locales/en.ftl");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub(crate) enum Language {
    #[serde(rename = "fr")]
    French,
    #[default]
    #[serde(rename = "en", other)]
    English,
}

impl Language {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::French => "Français",
            Self::English => "English",
        }
    }

    /// French for a French system locale, English otherwise.
    pub(crate) fn system() -> Self {
        Self::from_locale(sys_locale::get_locale().as_deref())
    }

    fn from_locale(locale: Option<&str>) -> Self {
        match locale.and_then(|locale| locale.split(['-', '_', '.', '@']).next()) {
            Some(code) if code.eq_ignore_ascii_case("fr") => Self::French,
            _ => Self::English,
        }
    }
}

macro_rules! messages {
    ($($(#[$attr:meta])* $variant:ident => $key:literal,)*) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Message {
            $($(#[$attr])* $variant,)*
        }

        impl Message {
            fn key(self) -> &'static str {
                match self {
                    $($(#[$attr])* Self::$variant => $key,)*
                }
            }

            #[cfg(test)]
            const ALL: &[Self] = &[$($(#[$attr])* Self::$variant,)*];
        }
    };
}

messages! {
    Settings => "settings",
    DocumentCommands => "document-commands",
    MdenSettings => "mden-settings",
    MarkdownCompletion => "markdown-completion",
    SpellCheck => "spell-check",
    CodeMinimap => "code-minimap",
    AutoSave => "auto-save",
    InterfaceScale => "interface-scale",
    InterfaceScaleValue => "interface-scale-value",
    ResetPreferences => "reset-preferences",
    ResetPreferencesTitle => "reset-preferences-title",
    ResetPreferencesDetail => "reset-preferences-detail",
    Reset => "reset",
    ZoomIn => "zoom-in",
    ZoomOut => "zoom-out",
    ZoomReset => "zoom-reset",
    Language => "language",
    Folder => "folder",
    OpenFolderTitle => "open-folder-title",
    ChangeFolder => "change-folder",
    RevealActiveFile => "reveal-active-file",
    ChooseFileInFolder => "choose-file-in-folder",
    HideFolderPanel => "hide-folder-panel",
    Outline => "outline",
    HideOutline => "hide-outline",
    OpenFolder => "open-folder",
    OpenMarkdown => "open-markdown",
    Scanning => "scanning",
    NoMdFiles => "no-md-files",
    NoHeadings => "no-headings",
    NoMatchingCommands => "no-matching-commands",
    ScanningFiles => "scanning-files",
    NoMatchingFiles => "no-matching-files",
    CommandPalette => "command-palette",
    QuickOpen => "quick-open",
    NoDocument => "no-document",
    OpenOrCreate => "open-or-create",
    NewDocument => "new-document",
    DropFilesOrFolder => "drop-files-or-folder",
    RecentFiles => "recent-files",
    RecentFolders => "recent-folders",
    RecentMissing => "recent-missing",
    RecentInaccessible => "recent-inaccessible",
    RemoveRecent => "remove-recent",
    ClearRecent => "clear-recent",
    Reader => "reader",
    Source => "source",
    Split => "split",
    LivePreview => "live-preview",
    LivePreviewDescription => "live-preview-description",
    ToggleSidebar => "toggle-sidebar",
    SwapSplitPanes => "swap-split-panes",
    ToggleMarkdownToolbar => "toggle-markdown-toolbar",
    FullWidth => "full-width",
    Theme => "theme",
    SystemTheme => "system-theme",
    LightTheme => "light-theme",
    DarkTheme => "dark-theme",
    Reload => "reload",
    Ignore => "ignore",
    Untitled => "untitled",
    CloseTab => "close-tab",
    MoveTabBar => "move-tab-bar",
    NewTab => "new-tab",
    ScrollTabsLeft => "scroll-tabs-left",
    ScrollTabsRight => "scroll-tabs-right",
    ScrollTabsUp => "scroll-tabs-up",
    ScrollTabsDown => "scroll-tabs-down",
    Save => "save",
    SaveAs => "save-as",
    Heading1 => "heading-1",
    Heading2 => "heading-2",
    Heading3 => "heading-3",
    Heading4 => "heading-4",
    Heading5 => "heading-5",
    Heading6 => "heading-6",
    Bold => "bold",
    Italic => "italic",
    Strikethrough => "strikethrough",
    InlineCode => "inline-code",
    CodeBlock => "code-block",
    Quote => "quote",
    BulletedList => "bulleted-list",
    NumberedList => "numbered-list",
    TaskList => "task-list",
    Link => "link",
    Image => "image",
    HorizontalRule => "horizontal-rule",
    HtmlTags => "html-tags",
    Underline => "underline",
    Highlight => "highlight",
    Subscript => "subscript",
    Superscript => "superscript",
    KeyboardKey => "keyboard-key",
    LineBreak => "line-break",
    CollapsibleSection => "collapsible-section",
    Anchor => "anchor",
    LockLayout => "lock-layout",
    UnlockLayout => "unlock-layout",
    MovePanel => "move-panel",
    MoveToolbar => "move-toolbar",
    ScrollToolbarLeft => "scroll-toolbar-left",
    ScrollToolbarRight => "scroll-toolbar-right",
    ScrollToolbarUp => "scroll-toolbar-up",
    ScrollToolbarDown => "scroll-toolbar-down",
    InsertTable => "insert-table",
    TableDimensions => "table-dimensions",
    RowsIncludeHeader => "rows-include-header",
    ExportHtml => "export-html",
    #[cfg(any(test, feature = "pdf-export"))]
    ExportPdf => "export-pdf",
    SwitchToReader => "switch-to-reader",
    SwitchToSource => "switch-to-source",
    SwitchToSplit => "switch-to-split",
    SwitchToLivePreview => "switch-to-live-preview",
    ToggleTheme => "toggle-theme",
    OpenSettings => "open-settings",
    InsertTableTemplate => "insert-table-template",
    InsertCodeTemplate => "insert-code-template",
    #[cfg(any(test, feature = "pdf-export"))]
    InsertPageBreak => "insert-page-break",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfJoin => "pdf-join",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfUndoBreak => "pdf-undo-break",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfChanged => "pdf-changed",
    PageBreak => "page-break",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfPreview => "pdf-preview",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfText => "pdf-text",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfCode => "pdf-code",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfTextFont => "pdf-text-font",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfCodeFont => "pdf-code-font",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfSmaller => "pdf-smaller",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfLarger => "pdf-larger",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfLoading => "pdf-loading",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfPrevious => "pdf-previous",
    #[cfg(any(test, feature = "pdf-export"))]
    PdfNext => "pdf-next",
    InsertNoteTemplate => "insert-note-template",
    ToggleWordCount => "toggle-word-count",
    Metadata => "metadata",
    PlainText => "plain-text",
    Details => "details",
    CopyCode => "copy-code",
    AddBlock => "add-block",
    Undo => "undo",
    Redo => "redo",
    Cut => "cut",
    Copy => "copy",
    CopyAsMarkdown => "copy-as-markdown",
    CopyLinkAddress => "copy-link-address",
    Paste => "paste",
    Delete => "delete",
    DeleteKey => "delete-key",
    SelectAll => "select-all",
    ChangeCase => "change-case",
    Uppercase => "uppercase",
    Lowercase => "lowercase",
    SentenceCase => "sentence-case",
    TitleCase => "title-case",
    ToggleCase => "toggle-case",
    ProgrammingCase => "programming-case",
    CamelCase => "camel-case",
    PascalCase => "pascal-case",
    SnakeCase => "snake-case",
    KebabCase => "kebab-case",
    ConstantCase => "constant-case",
    AddToDictionary => "add-to-dictionary",
    IgnoreWord => "ignore-word",
    ParagraphLanguage => "paragraph-language",
    AutomaticLanguage => "automatic-language",
    Note => "note",
    Tip => "tip",
    Important => "important",
    Warning => "warning",
    Caution => "caution",
    MarkdownSuggestions => "markdown-suggestions",
    Minimize => "minimize",
    Restore => "restore",
    Maximize => "maximize",
    CloseWindow => "close-window",
    DiscardDocumentEdits => "discard-document-edits",
    Cancel => "cancel",
    Ok => "ok",
    Discard => "discard",
    UnsavedChanges => "unsaved-changes",
    SaveSessionFailed => "save-session-failed",
    SessionDirectoryUnavailable => "session-directory-unavailable",
    LoadSessionFailed => "load-session-failed",
    LoadConfigurationFailed => "load-configuration-failed",
    LoadFontsFailed => "load-fonts-failed",
    OpenDialogFailed => "open-dialog-failed",
    OpenFailed => "open-failed",
    ReadFolderFailed => "read-folder-failed",
    SaveDialogFailed => "save-dialog-failed",
    SaveFailed => "save-failed",
    AlreadyOpen => "already-open",
    FileWatcherUnavailable => "file-watcher-unavailable",
    FileChanged => "file-changed",
    FileRemoved => "file-removed",
    FileUnreadable => "file-unreadable",
    ReloadFailed => "reload-failed",
    KeepMyVersion => "keep-my-version",
    TryAgain => "try-again",
    ReloadedFromDisk => "reloaded-from-disk",
    ReloadedAt => "reloaded-at",
    ChangeCount => "change-count",
    AddedPosition => "added-position",
    ModifiedPosition => "modified-position",
    RemovedPosition => "removed-position",
    PreviousChange => "previous-change",
    NextChange => "next-change",
    AcknowledgeChanges => "acknowledge-changes",
    AcknowledgeChangesHint => "acknowledge-changes-hint",
    ExportDialogFailed => "export-dialog-failed",
    ExportFailed => "export-failed",
    ExportReplaces => "export-replaces",
    InsertImageFailed => "insert-image-failed",
    SaveBeforeInsertingImage => "save-before-inserting-image",
    SessionRestored => "session-restored",
    SessionPartlyRestored => "session-partly-restored",
    SessionEntriesReset => "session-entries-reset",
    SessionSetAside => "session-set-aside",
    LineColumn => "line-column",
    WordCount => "word-count",
    MissingTabs => "missing-tabs",
    Find => "find",
    FindAndReplace => "find-and-replace",
    FindPlaceholder => "find-placeholder",
    ReplacePlaceholder => "replace-placeholder",
    MatchCase => "match-case",
    WholeWord => "whole-word",
    UseRegex => "use-regex",
    PreviousMatch => "previous-match",
    NextMatch => "next-match",
    CloseFind => "close-find",
    ToggleReplace => "toggle-replace",
    ReplaceOne => "replace-one",
    ReplaceAll => "replace-all",
    MatchPosition => "match-position",
    MatchCount => "match-count",
    NoMatches => "no-matches",
    InvalidRegex => "invalid-regex",
}

#[derive(Clone)]
pub(crate) struct I18n {
    language: Language,
    catalogs: Rc<Catalogs>,
}

struct Catalogs {
    french: FluentBundle<FluentResource>,
    english: FluentBundle<FluentResource>,
    texts: RefCell<HashMap<(Language, &'static str), SharedString>>,
}

impl Global for I18n {}

impl Default for I18n {
    fn default() -> Self {
        Self {
            language: Language::system(),
            catalogs: Rc::new(Catalogs {
                french: bundle("fr", FRENCH),
                english: bundle("en", ENGLISH),
                texts: RefCell::default(),
            }),
        }
    }
}

impl I18n {
    pub(crate) fn get(cx: &App) -> Self {
        cx.global::<Self>().clone()
    }

    pub(crate) fn language(&self) -> Language {
        self.language
    }

    pub(crate) fn set_language(language: Language, cx: &mut App) {
        cx.global_mut::<Self>().language = language;
    }

    pub(crate) fn text(&self, message: Message) -> SharedString {
        let key = (self.language, message.key());
        if let Some(text) = self.catalogs.texts.borrow().get(&key) {
            return text.clone();
        }
        let text = self.format(message, None);
        self.catalogs.texts.borrow_mut().insert(key, text.clone());
        text
    }

    pub(crate) fn format(&self, message: Message, args: Option<&FluentArgs<'_>>) -> SharedString {
        let Catalogs {
            french, english, ..
        } = &*self.catalogs;
        if self.language == Language::English
            && let Some(text) = resolve(english, message, args)
        {
            return text;
        }
        resolve(french, message, args).unwrap_or_else(|| format!("[{}]", message.key()).into())
    }
}

fn bundle(locale: &str, catalog: &str) -> FluentBundle<FluentResource> {
    let mut bundle = FluentBundle::new(vec![locale.parse().expect("valid locale identifier")]);
    let resource = FluentResource::try_new(catalog.to_owned()).expect("valid embedded catalog");
    bundle
        .add_resource(resource)
        .expect("unique catalog identifiers");
    bundle
}

fn resolve(
    bundle: &FluentBundle<FluentResource>,
    message: Message,
    args: Option<&FluentArgs<'_>>,
) -> Option<SharedString> {
    let mut errors = Vec::new();
    let pattern = bundle.get_message(message.key())?.value()?;
    let text = bundle.format_pattern(pattern, args, &mut errors);
    errors.is_empty().then(|| text.into_owned().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_catalogs_format_every_ui_message() {
        let catalogs = I18n::default().catalogs;
        let mut args = FluentArgs::from_iter([
            ("count", 2),
            ("line", 1),
            ("column", 3),
            ("columns", 4),
            ("rows", 5),
            ("index", 1),
            ("current", 1),
            ("total", 3),
            ("percentage", 100),
        ]);
        args.set("ending", "LF");
        args.set("time", "14:32");
        args.set("entries", "rem_size, tabs[1]");
        args.set("file", "session.toml.invalid");
        args.set("error", "invalid TOML");
        for message in Message::ALL {
            for (locale, bundle) in [("fr", &catalogs.french), ("en", &catalogs.english)] {
                assert!(
                    resolve(bundle, *message, Some(&args)).is_some(),
                    "{locale}: {}",
                    message.key(),
                );
            }
        }
    }

    #[test]
    fn system_locale_and_word_count_follow_the_selected_language() {
        assert_eq!(Language::from_locale(Some("fr-CA")), Language::French);
        assert_eq!(Language::from_locale(Some("FR_FR.UTF-8")), Language::French);
        assert_eq!(Language::from_locale(Some("en-US")), Language::English);
        assert_eq!(Language::from_locale(Some("de-DE")), Language::English);
        assert_eq!(Language::from_locale(None), Language::English);

        let mut i18n = I18n::default();
        for (language, count, expected) in [
            (Language::English, 1, "1 word"),
            (Language::English, 2, "2 words"),
            (Language::French, 1, "1 mot"),
            (Language::French, 2, "2 mots"),
        ] {
            i18n.language = language;
            let args = FluentArgs::from_iter([("count", count)]);
            let actual = i18n.format(Message::WordCount, Some(&args));
            assert_eq!(actual.replace(['\u{2068}', '\u{2069}'], ""), expected);
        }
    }
}
