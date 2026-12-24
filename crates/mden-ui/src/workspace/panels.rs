use std::{
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use chrono::{DateTime, Local};
use gpui::{
    AnimationExt, AnyElement, App, Context, Decorations, Div, EntityId, ExternalPaths, Focusable,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Rems, Role,
    ScrollStrategy, SharedString, SpringAnimation, SpringConfig, Stateful, TextRun, UniformList,
    UniformListScrollHandle, Window, canvas, div, prelude::*, rems, rgb, uniform_list,
};
use mden_core::{Document, LineEnding};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    dimensions::{BAR_HEIGHT, RULE_WIDTH},
    files::{FolderEntry, fuzzy_score},
    i18n::{FluentArgs, I18n, Message},
    icons::{ControlLabel, Icon, attach_tooltip, stepper},
    reader::{READING_COLUMN_WIDTH, copy_selection, reader, reader_menu, select_all},
    scroll,
    scrollbar::{Axis, ScrollTarget, TRACK_WIDTH, scrollbar},
    theme::{INTERFACE_FONT, Palette},
};

use super::{
    CloseDocument, CommandPalette, Find, FindAndReplace, FindNext, FindPrevious, LivePreviewMode,
    Mode, NewTab, NextTab, OpenDocument, OpenFolder, Picker, PreviousTab, QuickOpen, ReaderMode,
    SaveDocument, SaveDocumentAs, SourceMode, SplitMode, TabPosition, ToggleSidebar, Workspace,
    ZoomIn, ZoomOut, ZoomReset, bar_separator,
    export::{COMMANDS, Command},
    frame::WindowFrame,
    split::{Divider, DividerPosition, NavigationPanel},
    tabs::{MAX_TAB_SIDEBAR_FRACTION, tab_title},
    zoom::Zoom,
};

const NAV_NAME_PADDING: Rems = rems(1.5);
const FOLDER_CHEVRON_WIDTH: Rems = rems(0.75);
const FOLDER_ROW_PADDING: Rems = rems(0.75 + 0.5 + 0.9375);
const OUTLINE_RIGHT_PADDING: Rems = rems(0.5);
/// Pause in editing after which the words are counted again.
const WORD_COUNT_DELAY: Duration = Duration::from_millis(300);

fn navigation_list(
    list: UniformList,
    scrollbar_id: &'static str,
    scroll: &UniformListScrollHandle,
    empty: Option<Div>,
    theme: Palette,
) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(list.track_scroll(scroll).size_full().pr(TRACK_WIDTH).pb_2())
        .children(empty.map(|row| row.absolute().top_0().left_0()))
        .child(
            scrollbar(
                scrollbar_id,
                Axis::Vertical,
                ScrollTarget::Handle(scroll.0.borrow().base_handle.clone()),
                theme,
            )
            .smooth_wheel(),
        )
}

fn navigation_header(
    locked: bool,
    title: SharedString,
    theme: Palette,
    panel: NavigationPanel,
    cx: &mut Context<Workspace>,
) -> Div {
    let owner = cx.weak_entity();
    let header = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .h(BAR_HEIGHT)
        .text_xs()
        .text_color(rgb(theme.muted));
    if locked {
        return header.child(div().flex_1().min_w_0().pl_2().truncate().child(title));
    }
    header.child(
        div()
            .id(if panel == NavigationPanel::Folder {
                "drag-folder"
            } else {
                "drag-outline"
            })
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .child(
                Icon::GripVertical
                    .bar_button(
                        if panel == NavigationPanel::Folder {
                            "move-folder"
                        } else {
                            "move-outline"
                        },
                        I18n::get(cx).text(Message::MovePanel),
                        false,
                        false,
                        theme,
                    )
                    .w(BAR_HEIGHT * 0.5)
                    .opacity(0.5)
                    .mr(BAR_HEIGHT * 0.25),
            )
            .child(div().truncate().child(title.clone()))
            .on_drag(
                super::docks::DockDrag::Panel(panel),
                move |drag, _, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.dock_drag = Some(*drag);
                        cx.notify();
                    });
                    cx.new(|_| super::docks::DockPreview(title.clone(), theme))
                },
            ),
    )
}

fn navigation_name() -> Div {
    div()
        .flex_shrink_0()
        .w_full()
        .px(NAV_NAME_PADDING * 0.5)
        .pt_2()
        .pb_3()
        .truncate()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
}

pub(super) fn navigation_path_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .replace(['\r', '\n'], " ")
}

fn outline_indent(level: u8) -> Rems {
    rems(0.75 + level.saturating_sub(1) as f32 * 0.625)
}

fn navigation_text_width(
    text: SharedString,
    size: Rems,
    weight: FontWeight,
    window: &Window,
) -> Pixels {
    let text = if text.contains('\n') {
        text.replace('\n', " ").into()
    } else {
        text
    };
    let run = TextRun {
        len: text.len(),
        font: gpui::Font {
            weight,
            ..gpui::font(INTERFACE_FONT)
        },
        color: Default::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, size.to_pixels(window.rem_size()), &[run], None)
        .width
}

fn folder_indent(depth: usize) -> Rems {
    rems(0.75 + depth.min(6) as f32 * 0.625)
}

fn folder_label_width(name: SharedString, depth: usize, window: &Window) -> Pixels {
    navigation_text_width(name, rems(0.875), FontWeight::NORMAL, window)
        + (folder_indent(depth) + FOLDER_CHEVRON_WIDTH + FOLDER_ROW_PADDING)
            .to_pixels(window.rem_size())
}

fn outline_label_width(title: SharedString, indent: Rems, window: &Window) -> Pixels {
    navigation_text_width(title, rems(0.875), FontWeight::NORMAL, window)
        + (indent + OUTLINE_RIGHT_PADDING).to_pixels(window.rem_size())
}

fn folder_row(
    index: usize,
    relative: &Path,
    depth: usize,
    expanded: Option<bool>,
    selected: bool,
    theme: Palette,
) -> Stateful<Div> {
    let name = SharedString::from(navigation_path_name(relative));
    let relative = SharedString::from(relative.to_string_lossy().replace(['\r', '\n'], " "));
    let icon = match expanded {
        Some(true) => Icon::FolderOpen,
        Some(false) => Icon::Folder,
        None => Icon::FileText,
    };
    let row = div()
        .id(("workspace-entry", index))
        .role(Role::Button)
        .aria_label(name.clone())
        .when_some(expanded, |row, open| row.aria_expanded(open))
        .flex()
        .items_center()
        .gap_1()
        .w_full()
        .h(rems(1.625))
        .pl(folder_indent(depth))
        .pr_3()
        .text_sm()
        .when(selected, |row| {
            row.bg(rgb(theme.raised)).text_color(rgb(theme.accent))
        })
        .hover(move |row| row.bg(rgb(theme.raised)))
        .child(
            div()
                .w(FOLDER_CHEVRON_WIDTH)
                .flex_shrink_0()
                .children(expanded.map(|open| {
                    let chevron = if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    };
                    chevron.sized(theme.muted, FOLDER_CHEVRON_WIDTH)
                })),
        )
        .child(icon.render(if selected { theme.accent } else { theme.muted }))
        .child(div().flex_1().min_w_0().truncate().child(name.clone()));
    let label = if name == relative {
        ControlLabel::from(name.clone())
    } else {
        ControlLabel::from(name.clone()).with_description(relative)
    };
    attach_tooltip(
        row,
        label.with_tooltip_visibility(move |bounds, window| {
            folder_label_width(name.clone(), depth, window) > bounds.size.width
        }),
        theme,
    )
}

impl Workspace {
    pub(super) fn navigation_content_width(
        &self,
        panel: NavigationPanel,
        maximum: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> Pixels {
        let i18n = I18n::get(cx);
        let rem = window.rem_size();
        let small = |text| navigation_text_width(text, rems(0.75), FontWeight::NORMAL, window);
        let name = |text| {
            navigation_text_width(text, rems(0.875), FontWeight::SEMIBOLD, window)
                + NAV_NAME_PADDING.to_pixels(rem)
        };
        let header = |message| small(i18n.text(message)) + (BAR_HEIGHT * 1.75).to_pixels(rem);
        let empty_row =
            |message| small(i18n.text(message)) + (rems(1.5) + TRACK_WIDTH).to_pixels(rem);
        match panel {
            NavigationPanel::Folder => {
                let Some(folder) = &self.folder else {
                    return header(Message::Folder)
                        .max(small(i18n.text(Message::OpenFolder)) + BAR_HEIGHT.to_pixels(rem));
                };
                let mut width = (header(Message::OpenFolderTitle)
                    + (BAR_HEIGHT * 2.).to_pixels(rem))
                .max(name(navigation_path_name(folder).into()));
                if self.folder_rows.is_empty() {
                    let message = if self.scanning {
                        Message::Scanning
                    } else {
                        Message::NoMdFiles
                    };
                    return width.max(empty_row(message));
                }
                for row in self.folder_rows.iter() {
                    if width >= maximum {
                        break;
                    }
                    let row = folder_label_width(
                        navigation_path_name(row.entry.path(&self.index.paths)).into(),
                        row.depth,
                        window,
                    );
                    width = width.max(row + TRACK_WIDTH.to_pixels(rem));
                }
                width
            }
            NavigationPanel::Outline => {
                let document = self.active().editor.read(cx).document();
                let mut width =
                    header(Message::Outline).max(name(tab_title(document, false, &i18n)));
                if document.ast().outline.is_empty() {
                    return width.max(empty_row(Message::NoHeadings));
                }
                for heading in &document.ast().outline {
                    if width >= maximum {
                        break;
                    }
                    let row = outline_label_width(
                        heading.title.clone().into(),
                        outline_indent(heading.level),
                        window,
                    );
                    width = width.max(row + TRACK_WIDTH.to_pixels(rem));
                }
                width
            }
        }
    }

    pub(super) fn folder_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let hide = self
            .docks
            .folder
            .chevron()
            .bar_button(
                "hide-folder-panel",
                (i18n.text(Message::HideFolderPanel), "Ctrl+Shift+B"),
                false,
                false,
                theme,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_folder_panel(cx)));
        let panel = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .h_full()
            .bg(rgb(theme.surface));

        let Some(folder) = &self.folder else {
            return panel
                .child(
                    navigation_header(
                        self.docks.locked,
                        i18n.text(Message::Folder),
                        theme,
                        NavigationPanel::Folder,
                        cx,
                    )
                    .child(hide),
                )
                .child(
                    div().h(BAR_HEIGHT).text_xs().child(
                        Icon::FolderOpen
                            .bar_button(
                                "open-folder-in-panel",
                                (i18n.text(Message::OpenFolder), "Ctrl+Shift+O"),
                                true,
                                false,
                                theme,
                            )
                            .w_full()
                            .justify_start()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_paths(true, false, window, cx);
                            })),
                    ),
                );
        };
        let name = SharedString::from(navigation_path_name(folder));
        let path = folder.to_string_lossy().replace(['\r', '\n'], " ");
        let active_file = self.active_folder_file(cx);
        panel
            .child(
                navigation_header(
                    self.docks.locked,
                    i18n.text(Message::OpenFolderTitle),
                    theme,
                    NavigationPanel::Folder,
                    cx,
                )
                .child(
                    Icon::LocateFixed
                        .bar_button_with_enabled(
                            "reveal-active-file",
                            i18n.text(Message::RevealActiveFile),
                            false,
                            false,
                            theme,
                            active_file.is_some(),
                        )
                        .when(active_file.is_some(), |button| {
                            button.on_click(cx.listener(|this, _, _, cx| {
                                this.reveal_active_folder_file(cx);
                            }))
                        }),
                )
                .child(
                    Icon::FolderOpen
                        .bar_button(
                            "change-folder",
                            (i18n.text(Message::ChangeFolder), "Ctrl+Shift+O"),
                            false,
                            false,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.choose_paths(true, false, window, cx);
                        })),
                )
                .child(hide),
            )
            .child(attach_tooltip(
                navigation_name().id("folder-name").child(name.clone()),
                ControlLabel::from(name).with_description(path.into()),
                theme,
            ))
            .child(self.folder_files(folder, active_file, cx))
    }

    fn folder_files(
        &self,
        folder: &Path,
        active_file: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let rows = self.folder_rows.clone();
        let index = self.index.clone();
        let count = rows.len();
        let folder = folder.to_owned();
        let owner = cx.weak_entity();
        let list = uniform_list("folder-files", count, move |range, _, _| {
            range
                .map(|row_index| {
                    let row = &rows[row_index];
                    let owner = owner.clone();
                    let relative = row.entry.path(&index.paths);
                    match &row.entry {
                        FolderEntry::Directory(path) => {
                            let path = path.clone();
                            folder_row(
                                row_index,
                                relative,
                                row.depth,
                                Some(row.expanded),
                                false,
                                theme,
                            )
                            .on_click(move |_, _, cx| {
                                let _ = owner.update(cx, |workspace, cx| {
                                    workspace.toggle_folder_branch(&path, cx);
                                });
                            })
                        }
                        FolderEntry::File(file) => {
                            let path = folder.join(relative);
                            let selected = active_file == Some(*file);
                            folder_row(row_index, relative, row.depth, None, selected, theme)
                                .on_click(move |_, window, cx| {
                                    let _ = owner.update(cx, |workspace, cx| {
                                        workspace.open_path(path.clone(), window, cx);
                                    });
                                })
                        }
                    }
                })
                .collect()
        });
        let empty = (count == 0).then(|| {
            div()
                .px_3()
                .py_1()
                .text_xs()
                .text_color(rgb(theme.muted))
                .child(if self.scanning {
                    i18n.text(Message::Scanning)
                } else {
                    i18n.text(Message::NoMdFiles)
                })
        });
        navigation_list(list, "files-scrollbar", &self.files_scroll, empty, theme)
    }

    fn active_folder_file(&self, cx: &Context<Self>) -> Option<usize> {
        if self.showing_welcome() {
            return None;
        }
        let folder = self.folder.as_ref()?;
        let path = self.active().editor.read(cx).document().path()?;
        self.index.folder_file(path.strip_prefix(folder).ok()?)
    }

    fn toggle_folder_branch(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.expanded_folders.remove(path) {
            self.expanded_folders.insert(path.to_owned());
        }
        self.update_folder_rows();
        cx.notify();
    }

    fn reveal_active_folder_file(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.active_folder_file(cx) else {
            return;
        };
        self.expanded_folders.extend(
            self.index.paths[file]
                .ancestors()
                .skip(1)
                .take_while(|path| !path.as_os_str().is_empty())
                .map(Path::to_owned),
        );
        self.update_folder_rows();
        if let Some(row) = self
            .folder_rows
            .iter()
            .position(|row| matches!(row.entry, FolderEntry::File(index) if index == file))
        {
            self.files_scroll
                .scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn toggle_folder_panel(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    pub(super) fn toggle_outline(&mut self, cx: &mut Context<Self>) {
        self.outline_open = !self.outline_open;
        self.reset_outline_scroll(cx);
        cx.notify();
    }

    pub(super) fn reset_outline_scroll(&mut self, cx: &Context<Self>) {
        self.outline_scroll = UniformListScrollHandle::new();
        self.reveal_outline(self.outline_line(cx), cx);
    }

    /// Reveals the active heading in the outline when it changes, leaving the outline where the
    /// user scrolled it otherwise.
    pub(super) fn follow_outline(&mut self, cx: &Context<Self>) {
        let index = self.active_outline_heading(cx);
        if index != self.outline_revealed {
            self.reveal_outline_heading(index);
        }
    }

    pub(super) fn reveal_outline(&mut self, line: f32, cx: &Context<Self>) {
        let index = self.outline_heading(line, cx);
        self.reveal_outline_heading(index);
    }

    fn reveal_outline_heading(&mut self, index: Option<usize>) {
        self.outline_revealed = index;
        if self.outline_open
            && let Some(index) = index
        {
            self.outline_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    /// The line whose section the outline highlights: the caret's while it is on screen,
    /// otherwise the top of the document view.
    fn outline_line(&self, cx: &App) -> f32 {
        let tab = self.active();
        let editor = tab.editor.read(cx);
        if self.mode != Mode::Reader
            && let Some(line) = editor.visible_caret_line()
        {
            return line as f32;
        }
        match self.mode {
            Mode::Source => editor.top_line(),
            Mode::LivePreview => editor.live().map_or(0., |live| live.top_line() as f32),
            _ => scroll::for_block(editor.document(), tab.reader_anchor()).unwrap_or_default(),
        }
    }

    pub(super) fn active_outline_heading(&self, cx: &App) -> Option<usize> {
        self.outline_heading(self.outline_line(cx), cx)
    }

    fn outline_heading(&self, line: f32, cx: &App) -> Option<usize> {
        self.active()
            .editor
            .read(cx)
            .document()
            .ast()
            .outline
            .partition_point(|heading| heading.line as f32 <= line)
            .checked_sub(1)
    }

    pub(super) fn outline_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let document = self.active().editor.read(cx).document();
        let name = tab_title(document, false, &i18n);
        let label = ControlLabel::from(name.clone()).with_tooltip_visibility({
            let name = name.clone();
            move |bounds, window| {
                navigation_text_width(name.clone(), rems(0.875), FontWeight::SEMIBOLD, window)
                    + NAV_NAME_PADDING.to_pixels(window.rem_size())
                    > bounds.size.width
            }
        });
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .h_full()
            .w_full()
            .bg(rgb(theme.surface))
            .child(
                navigation_header(
                    self.docks.locked,
                    i18n.text(Message::Outline),
                    theme,
                    NavigationPanel::Outline,
                    cx,
                )
                .child(
                    self.docks
                        .outline
                        .chevron()
                        .bar_button(
                            "hide-outline",
                            i18n.text(Message::HideOutline),
                            false,
                            false,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_outline(cx))),
                ),
            )
            .child(attach_tooltip(
                navigation_name().id("outline-document").child(name),
                label,
                theme,
            ))
            .child(self.outline_headings(cx))
    }

    fn outline_headings(&self, cx: &mut Context<Self>) -> Div {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let tab = self.active();
        let editor = tab.editor.clone();
        let count = editor.read(cx).document().ast().outline.len();
        let active = self.active_outline_heading(cx);
        let owner = cx.weak_entity();
        let list = uniform_list(
            ("outline-headings", tab.id()),
            count,
            move |range, _, cx| {
                let headings = &editor.read(cx).document().ast().outline;
                range
                    .map(|index| {
                        let heading = &headings[index];
                        let line = heading.line;
                        let title = SharedString::from(heading.title.clone());
                        let indent = outline_indent(heading.level);
                        let owner = owner.clone();
                        let row = div()
                            .id(("outline-heading", index))
                            .flex()
                            .items_center()
                            .w_full()
                            .h(rems(1.625))
                            .pl(indent)
                            .pr(OUTLINE_RIGHT_PADDING)
                            .when(active == Some(index), |row| {
                                row.bg(rgb(theme.raised)).text_color(rgb(theme.accent))
                            })
                            .hover(move |row| row.bg(rgb(theme.raised)))
                            .on_click(move |_, window, cx| {
                                let _ = owner.update(cx, |workspace, cx| {
                                    workspace.go_to_document_line(line, window, cx);
                                });
                            })
                            .child(div().min_w_0().truncate().child(title.clone()));
                        let label = ControlLabel::from(title.clone()).with_tooltip_visibility(
                            move |bounds, window| {
                                outline_label_width(title.clone(), indent, window)
                                    > bounds.size.width
                            },
                        );
                        attach_tooltip(row, label, theme)
                    })
                    .collect()
            },
        );
        let empty = (count == 0).then(|| {
            div()
                .px_3()
                .py_2()
                .text_xs()
                .text_color(rgb(theme.muted))
                .child(i18n.text(Message::NoHeadings))
        });
        navigation_list(
            list,
            "outline-scrollbar",
            &self.outline_scroll,
            empty,
            theme,
        )
        .text_sm()
    }

    pub(super) fn go_to_document_line(
        &mut self,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.active().editor.clone();
        editor.update(cx, |editor, cx| {
            editor.reveal_disclosures_at(line);
            editor.go_to_line(line, window, cx);
            cx.notify();
        });
        self.follow_source(line as f32, cx);
        self.focus_panel(window, cx);
    }

    pub(super) fn show_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open {
            return;
        }
        if self.folder.is_none() {
            self.choose_paths(true, true, window, cx);
            return;
        }
        self.show_picker(Picker::Files, window, cx);
    }

    fn show_picker(&mut self, picker: Picker, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_menu = None;
        if self.dialog_open {
            return;
        }
        self.settings_open = false;
        self.settings_selection = None;
        self.table_grid = None;
        self.html_menu = false;
        if self.picker != Some(picker) {
            self.query.update(cx, |query, cx| {
                query.set_document(Document::new("", None), cx)
            });
            self.picker = Some(picker);
            self.update_matches(cx);
        }
        let focus = self.query.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn update_matches(&mut self, cx: &mut Context<Self>) {
        let query_text = self.query.read(cx).document().rope().to_string();
        self.matches = match self.picker {
            Some(Picker::Files) => self.index.search(&query_text),
            Some(Picker::Commands) => {
                let query = query_text.trim().to_lowercase();
                let i18n = I18n::get(cx);
                let mut matches: Vec<_> = COMMANDS
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, command))| match command {
                        Command::Template(_) => self.markdown_completion,
                        Command::Export(_) | Command::Find(_) => !self.showing_welcome(),
                        _ => true,
                    })
                    .filter_map(|(index, (name, _))| {
                        if query.is_empty() {
                            Some((0, index))
                        } else {
                            fuzzy_score(&i18n.text(*name).to_lowercase(), &query)
                                .map(|score| (score, index))
                        }
                    })
                    .collect();
                matches.sort_by_key(|&(score, index)| (std::cmp::Reverse(score), index));
                matches.into_iter().map(|(_, index)| index).collect()
            }
            None => Vec::new(),
        };
        self.matched_query = query_text;
        self.match_index = 0;
        self.quick_scroll.set_offset(Point::default());
        cx.notify();
    }

    /// The path highlighted in Quick Open.
    pub(super) fn highlighted_file(&self) -> Option<PathBuf> {
        let file = *self.matches.get(self.match_index)?;
        (self.picker == Some(Picker::Files))
            .then(|| self.index.paths.get(file).cloned())
            .flatten()
    }

    /// Highlights `path` again after the matches changed, if it is still among them.
    pub(super) fn highlight_file(&mut self, path: Option<PathBuf>) {
        if let Some(path) = path
            && let Some(index) = self
                .matches
                .iter()
                .position(|&file| self.index.paths[file] == path)
        {
            self.match_index = index;
            self.quick_scroll.scroll_to_item(index);
        }
    }

    fn hide_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        self.focus_panel(window, cx);
        cx.notify();
    }

    fn select_result(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker == Some(Picker::Commands) {
            if let Some((_, command)) = self
                .matches
                .get(index)
                .and_then(|index| COMMANDS.get(*index))
            {
                self.hide_quick_open(window, cx);
                self.run_command(*command, window, cx);
            }
            return;
        }
        let Some(path) = self
            .matches
            .get(index)
            .and_then(|&file| self.index.paths.get(file))
            .and_then(|relative| self.folder.as_ref().map(|folder| folder.join(relative)))
        else {
            return;
        };
        self.hide_quick_open(window, cx);
        self.open_path(path, window, cx);
    }

    fn quick_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.hide_quick_open(window, cx),
            "enter" => self.select_result(self.match_index, window, cx),
            "up" | "down" => {
                self.match_index = if event.keystroke.key == "up" {
                    self.match_index.saturating_sub(1)
                } else {
                    (self.match_index + 1).min(self.matches.len().saturating_sub(1))
                };
                self.quick_scroll.scroll_to_item(self.match_index);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    fn quick_open(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let commands = self.picker == Some(Picker::Commands);
        let mut results = div()
            .id("quick-results")
            .max_h(rems(20.))
            .overflow_y_scroll()
            .pr(TRACK_WIDTH)
            .track_scroll(&self.quick_scroll);
        for (index, result) in self.matches.iter().enumerate() {
            let (name, parent) = if commands {
                (i18n.text(COMMANDS[*result].0), None)
            } else {
                let path = &self.index.paths[*result];
                (
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned()
                        .into(),
                    path.parent()
                        .map(|parent| parent.to_string_lossy().into_owned()),
                )
            };
            results =
                results.child(
                    div()
                        .id(("quick-result", index))
                        .flex()
                        .items_center()
                        .gap_3()
                        .w_full()
                        .h(rems(1.875))
                        .px_3()
                        .text_sm()
                        .when(index == self.match_index, |row| {
                            row.bg(rgb(theme.raised)).text_color(rgb(theme.accent))
                        })
                        .hover(move |row| row.bg(rgb(theme.raised)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_result(index, window, cx)
                        }))
                        .child(div().min_w_0().truncate().child(name))
                        .when_some(parent, |row, parent| {
                            row.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(theme.muted))
                                    .child(parent),
                            )
                        }),
                );
        }
        if self.matches.is_empty() {
            results = results.child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(rgb(theme.muted))
                    .child(if commands {
                        i18n.text(Message::NoMatchingCommands)
                    } else if self.scanning {
                        i18n.text(Message::ScanningFiles)
                    } else {
                        i18n.text(Message::NoMatchingFiles)
                    }),
            );
        }
        div()
            .id("quick-overlay")
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt_12()
            .px_4()
            .bg(gpui::rgba(0x00000066))
            .occlude()
            .on_key_down(cx.listener(Self::quick_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.hide_quick_open(window, cx)),
            )
            .child(
                div()
                    .id("quick-open")
                    .w_full()
                    .max_w(rems(35.))
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(rgb(theme.surface))
                    .border(RULE_WIDTH)
                    .border_color(rgb(theme.border))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px_3()
                            .pt_3()
                            .text_xs()
                            .text_color(rgb(theme.muted))
                            .child(if commands {
                                i18n.text(Message::CommandPalette)
                            } else {
                                i18n.text(Message::QuickOpen)
                            }),
                    )
                    .child(
                        div()
                            .h(rems(2.625))
                            .border_b(RULE_WIDTH)
                            .border_color(rgb(theme.border))
                            .child(self.query.clone()),
                    )
                    .child(div().relative().child(results).child(scrollbar(
                        "picker-scrollbar",
                        Axis::Vertical,
                        ScrollTarget::Handle(self.quick_scroll.clone()),
                        theme,
                    ))),
            )
    }

    fn reader_panel(&self, id: EntityId, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active();
        let weak = cx.weak_entity();
        let scroll_owner = weak.clone();
        let on_scroll = Rc::new(move |cx: &mut gpui::App| {
            let _ = scroll_owner.update(cx, |workspace, cx| workspace.reader_scrolled(id, cx));
        });
        let width_limit = (!self.full_width).then_some(READING_COLUMN_WIDTH);
        let focus =
            |this: &mut Self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>| {
                window.focus(&this.focus, cx);
            };
        div()
            .relative()
            .size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(focus))
            .on_mouse_down(MouseButton::Right, cx.listener(focus))
            .children(reader_menu(&tab.editor, cx))
            .child(reader(
                tab.editor.clone(),
                tab.reader.clone(),
                self.palette(),
                width_limit,
                on_scroll.clone(),
            ))
            .child(
                scrollbar(
                    ("reader-scrollbar", id),
                    Axis::Vertical,
                    ScrollTarget::List(tab.reader.clone(), Some(on_scroll)),
                    self.palette(),
                )
                .smooth_wheel(),
            )
            .when(tab.pending_reader.is_some(), |pane| {
                pane.child(
                    canvas(
                        |_, _, _| (),
                        move |_, (), _, cx| {
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |workspace, cx| {
                                    if workspace.active().id() == id
                                        && workspace.tabs[workspace.selected].finish_reader_scroll()
                                    {
                                        cx.notify();
                                    }
                                });
                            });
                        },
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size(RULE_WIDTH),
                )
            })
            // Last, so that the bar paints above the document and its scrollbar.
            .when(self.mode == Mode::Reader, |pane| {
                pane.children(self.find_bar(cx))
            })
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.showing_welcome() {
            return self.welcome_page(cx).into_any_element();
        }
        let theme = self.palette();
        match self.mode {
            Mode::Source => self.source_panel(cx).into_any_element(),
            Mode::LivePreview => self.source_panel(cx).into_any_element(),
            Mode::Split => {
                let source = self.source_panel(cx).into_any_element();
                let reader = self.reader_panel(self.active().id(), cx).into_any_element();
                let (left, right) = if self.split_reversed {
                    (reader, source)
                } else {
                    (source, reader)
                };
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(gpui::relative(self.split_ratio))
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(left),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(right),
                    )
                    .child(Divider {
                        owner: cx.weak_entity(),
                        position: DividerPosition::Split(self.split_ratio),
                        theme,
                    })
                    .into_any_element()
            }
            Mode::Reader => self.reader_panel(self.active().id(), cx).into_any_element(),
        }
    }

    fn status_bar(
        &self,
        status: Option<SharedString>,
        show_label: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let current_mode = (!self.showing_welcome()).then_some(self.mode);
        let item = |icon: Icon, id, label: ControlLabel, mode, cx: &mut Context<Self>| {
            icon.bar_button(id, label, show_label, current_mode == Some(mode), theme)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.change_mode(mode, window, cx)),
                )
        };
        let reader = item(
            Icon::BookOpen,
            "reader",
            (i18n.text(Message::Reader), "Ctrl+2").into(),
            Mode::Reader,
            cx,
        );
        let source = item(
            Icon::CodeXml,
            "source",
            (i18n.text(Message::Source), "Ctrl+1").into(),
            Mode::Source,
            cx,
        );
        let modes = if self.split_reversed {
            [reader, source]
        } else {
            [source, reader]
        };
        let separator = || bar_separator(theme);
        div()
            .flex()
            .flex_shrink_0()
            .h(BAR_HEIGHT)
            .items_center()
            .text_xs()
            .overflow_hidden()
            .bg(rgb(theme.surface))
            .border_t(RULE_WIDTH)
            .border_color(rgb(theme.border))
            .child(
                Icon::Folder
                    .bar_button(
                        "sidebar",
                        (i18n.text(Message::ToggleSidebar), "Ctrl+Shift+B"),
                        false,
                        self.sidebar_open,
                        theme,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_folder_panel(cx))),
            )
            .when(current_mode.is_some(), |bar| {
                bar.child(
                    Icon::ListTree
                        .bar_button(
                            "toggle-outline",
                            i18n.text(Message::Outline),
                            false,
                            self.outline_open,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_outline(cx))),
                )
                .child(
                    Icon::Search
                        .bar_button(
                            "toggle-find",
                            (i18n.text(Message::Find), "Ctrl+F"),
                            false,
                            self.find.open,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.find.open {
                                this.close_find(window, cx);
                            } else {
                                this.open_find(false, window, cx);
                            }
                        })),
                )
            })
            .child(separator())
            .children(modes)
            .child(item(
                Icon::Columns,
                "split",
                (i18n.text(Message::Split), "Ctrl+3").into(),
                Mode::Split,
                cx,
            ))
            .child(item(
                Icon::Eye,
                "live",
                ControlLabel::from((i18n.text(Message::LivePreview), "Ctrl+4"))
                    .with_description(i18n.text(Message::LivePreviewDescription)),
                Mode::LivePreview,
                cx,
            ))
            .when(current_mode.is_some(), |bar| bar.child(separator()))
            .when(current_mode == Some(Mode::Split), |bar| {
                bar.child(
                    Icon::ArrowLeftRight
                        .bar_button(
                            "swap-split-panes",
                            i18n.text(Message::SwapSplitPanes),
                            false,
                            self.split_reversed,
                            theme,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.swap_split_panes(window, cx)),
                        ),
                )
            })
            .when(
                matches!(
                    current_mode,
                    Some(Mode::Source | Mode::Split | Mode::LivePreview)
                ),
                |bar| {
                    bar.child(
                        Icon::Pilcrow
                            .bar_button(
                                "toggle-markdown-toolbar",
                                i18n.text(Message::ToggleMarkdownToolbar),
                                false,
                                self.markdown_toolbar,
                                theme,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_markdown_toolbar(window, cx)
                            })),
                    )
                },
            )
            .when(
                matches!(
                    current_mode,
                    Some(Mode::Reader | Mode::LivePreview | Mode::Split)
                ),
                |bar| {
                    bar.child(
                        Icon::MoveHorizontal
                            .bar_button(
                                "full-width",
                                i18n.text(Message::FullWidth),
                                false,
                                self.full_width,
                                theme,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_full_width(cx))),
                    )
                },
            )
            .child(div().flex_1().min_w_0().when_some(status, |bar, status| {
                bar.child(
                    div()
                        .px_2()
                        .text_right()
                        .truncate()
                        .text_color(rgb(theme.muted))
                        .child(status),
                )
            }))
            .child(separator())
            .child({
                let (icon, action) = if self.docks.locked {
                    (Icon::Lock, Message::UnlockLayout)
                } else {
                    (Icon::LockOpen, Message::LockLayout)
                };
                icon.bar_button("toggle-layout-lock", i18n.text(action), false, false, theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.docks.locked = !this.docks.locked;
                        cx.notify();
                    }))
            })
    }
}

/// The groups last shown by the reload notice.
#[derive(Default)]
pub(super) struct NoticeState {
    disk: Option<Message>,
    reload: Option<DateTime<Local>>,
    /// Counts the groups that appeared or changed, to replay the entrance.
    generation: usize,
}

impl Workspace {
    /// Counts the words of the displayed document in the background when it changed. Returns the
    /// last count of this document until the new one is ready.
    fn count_words(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        let document = self.active().editor.read(cx).document();
        let (id, revision) = (document.id(), document.revision());
        let known = self.word_count.filter(|&(counted, ..)| counted == id);
        let current = known.is_some_and(|(_, counted, _)| counted == revision);
        let pending = self
            .word_count_task
            .as_ref()
            .is_some_and(|&(counting, at, _)| (counting, at) == (id, revision));
        if !current && !pending {
            let text = document.rope().clone();
            let task = cx.spawn(async move |weak, cx| {
                if known.is_some() {
                    cx.background_executor().timer(WORD_COUNT_DELAY).await;
                }
                let count = cx
                    .background_spawn(async move { text.to_string().unicode_words().count() })
                    .await;
                let _ = weak.update(cx, |workspace, cx| {
                    workspace.word_count = Some((id, revision, count));
                    workspace.word_count_task = None;
                    cx.notify();
                });
            });
            self.word_count_task = Some((id, revision, task));
        }
        known.map(|(.., count)| count)
    }

    /// Notes the groups of the reload notice so that each new one replays its entrance.
    fn update_notice(&mut self, cx: &App) {
        let tab = self.active();
        let shown = !self.showing_welcome();
        let disk = tab
            .disk
            .as_ref()
            .filter(|change| shown && change.visible)
            .map(|change| change.message());
        let reload = tab
            .reload
            .as_ref()
            .filter(|_| shown && tab.editor.read(cx).changes().is_some())
            .map(|reload| reload.at);
        if (disk.is_some() && disk != self.notice.disk)
            || (reload.is_some() && reload != self.notice.reload)
        {
            self.notice.generation += 1;
        }
        self.notice.disk = disk;
        self.notice.reload = reload;
    }

    /// Floats the disk warning and the change navigation at the bottom of the document.
    fn reload_notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.showing_welcome() {
            return None;
        }
        let theme = self.palette();
        let disk = self.disk_notice(cx);
        let changes = self.change_notice(cx);
        if disk.is_none() && changes.is_none() {
            return None;
        }
        let both = disk.is_some() && changes.is_some();
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(NOTICE_MARGIN)
                .flex()
                .justify_center()
                .px_2()
                .child(
                    div()
                        .id("reload-notice")
                        .occlude()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .max_w_full()
                        .p_1()
                        .rounded_lg()
                        .border(RULE_WIDTH)
                        .border_color(rgb(theme.border))
                        .bg(rgb(theme.surface))
                        .shadow_md()
                        .text_xs()
                        .children(disk)
                        .when_some(changes, |notice, changes| {
                            notice.child(
                                div()
                                    .when(both, |row| {
                                        row.mt_1()
                                            .pt_1()
                                            .border_t(RULE_WIDTH)
                                            .border_color(rgb(theme.border))
                                    })
                                    .child(changes),
                            )
                        })
                        // Rises past its place and settles, so the eye catches it.
                        .with_spring(
                            ("reload-notice-entrance", self.notice.generation),
                            SpringAnimation::new(SpringConfig::new(320., 14., 1.))
                                .to(1.)
                                .from(0.)
                                .with_epsilon(0.005),
                            |card, progress: f32| {
                                card.relative()
                                    .top(NOTICE_RISE * (1. - progress))
                                    .opacity(progress.clamp(0., 1.))
                            },
                        ),
                ),
        )
    }

    /// Reports a file that changed, disappeared or became unreadable on disk.
    fn disk_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let change = self
            .active()
            .disk
            .as_ref()
            .filter(|change| change.visible)?;
        let message = change.message();
        let (primary, action): (_, fn(&mut Self, &mut Window, &mut Context<Self>)) = match message {
            Message::FileChanged => (Message::Reload, |this, _, cx| this.discard_and_reload(cx)),
            Message::FileRemoved => (Message::SaveAs, |this, window, cx| {
                this.save(true, window, cx)
            }),
            _ => (Message::TryAgain, |this, _, cx| this.retry_disk(cx)),
        };
        let secondary = if message == Message::FileChanged {
            Message::KeepMyVersion
        } else {
            Message::Ignore
        };
        Some(
            notice_row()
                .child(attach_tooltip(
                    div()
                        .id("disk-message")
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .items_center()
                        .gap_1p5()
                        .px_1p5()
                        .text_color(rgb(theme.danger))
                        .child(Icon::TriangleAlert.sized(theme.danger, rems(0.875)))
                        .child(div().min_w_0().truncate().child(i18n.text(message))),
                    i18n.text(message),
                    theme,
                ))
                .child(
                    notice_button("disk-primary", i18n.text(primary), theme)
                        .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx))),
                )
                .child(
                    notice_button("disk-secondary", i18n.text(secondary), theme)
                        .on_click(cx.listener(|this, _, _, cx| this.ignore_external_change(cx))),
                ),
        )
    }

    /// Counts and navigates the changes marked by the last reload.
    fn change_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let tab = self.active();
        let reload = tab.reload.as_ref()?;
        let changes = tab.editor.read(cx).changes()?;
        let count = changes.targets.len();
        // The dot takes the color of the change reached, or of every change when they agree.
        let (label, kind) = match reload
            .current
            .and_then(|index| Some((index, changes.targets.get(index)?)))
        {
            Some((index, target)) => {
                let args = FluentArgs::from_iter([("index", index + 1), ("count", count)]);
                let label = i18n.format(target.kind.position_message(), Some(&args));
                (label, Some(target.kind))
            }
            None => {
                let args = FluentArgs::from_iter([("count", count)]);
                (
                    i18n.format(Message::ChangeCount, Some(&args)),
                    changes.common_kind(),
                )
            }
        };
        let dot = kind.map_or(theme.muted, |kind| kind.color(theme));
        let mut time = FluentArgs::new();
        time.set("time", reload.at.format("%H:%M").to_string());
        let tooltip = i18n.format(Message::ReloadedAt, Some(&time));
        Some(
            notice_row()
                .child(attach_tooltip(
                    div()
                        .id("change-count")
                        .flex()
                        .flex_1()
                        // Room for the longest position keeps the commands in place while navigating.
                        .min_w(rems(10.5))
                        .font_features(crate::theme::tabular_figures())
                        .h_full()
                        .items_center()
                        .gap_1p5()
                        .px_1p5()
                        .child(div().size(rems(0.5)).rounded_full().bg(rgb(dot)))
                        .child(label),
                    tooltip,
                    theme,
                ))
                // One button split in two keeps both directions beside the counter.
                .child(stepper(
                    Icon::ChevronUp
                        .half_bar_button(
                            "previous-change",
                            i18n.text(Message::PreviousChange),
                            theme,
                            true,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.step_change(-1, window, cx)),
                        ),
                    Icon::ChevronDown
                        .half_bar_button("next-change", i18n.text(Message::NextChange), theme, true)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.step_change(1, window, cx)),
                        ),
                ))
                .child(attach_tooltip(
                    notice_button(
                        "acknowledge-changes",
                        i18n.text(Message::AcknowledgeChanges),
                        theme,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.hide_changes(cx))),
                    ControlLabel::from(i18n.text(Message::AcknowledgeChanges))
                        .with_description(i18n.text(Message::AcknowledgeChangesHint)),
                    theme,
                )),
        )
    }
}

/// Space between the floating reload notice and the bottom of the document.
const NOTICE_MARGIN: Rems = rems(0.5);
/// Distance the reload notice rises from when it appears.
const NOTICE_RISE: Rems = rems(2.);

/// A row of the floating reload notice.
fn notice_row() -> Div {
    div().flex().items_center().gap_0p5().h(rems(2.)).min_w_0()
}

/// A text command of the floating reload notice.
fn notice_button(id: &'static str, label: SharedString, theme: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .role(gpui::Role::Button)
        .flex()
        .flex_shrink_0()
        .h_full()
        .items_center()
        .px_2()
        .rounded_md()
        .cursor_default()
        .hover(move |button| button.bg(rgb(theme.raised)))
        .child(label)
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::menu::begin_frame();
        self.update_notice(cx);
        if !self.dialog_open && !self.notices.is_empty() {
            cx.defer_in(window, Self::show_pending_notice);
        }
        if self.rem_size != window.rem_size() {
            self.rem_size = window.rem_size();
            for tab in &self.tabs {
                tab.reader.remeasure();
            }
        }
        if !cx.has_active_drag() {
            self.dock_drag = None;
            self.tab_drag = None;
        }
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let welcome = self.showing_welcome();
        let source = self.mode != Mode::Reader;
        if !welcome && self.active().editor.read(cx).needs_syntax(source) {
            self.active()
                .editor
                .update(cx, |editor, cx| editor.prepare_syntax(source, cx));
        }
        if !welcome && self.mode != Mode::Source {
            self.active()
                .editor
                .update(cx, |editor, cx| editor.prepare_formulas(cx));
        }
        if !welcome && self.mode != Mode::Reader && self.active().editor.read(cx).needs_spelling() {
            self.active()
                .editor
                .update(cx, |editor, cx| editor.prepare_spelling(cx));
        }
        self.sync_find(cx);
        let words = (!welcome && self.show_word_count)
            .then(|| self.count_words(cx))
            .flatten();
        let editor = self.active().editor.read(cx);
        let document = editor.document();
        let mut status = (!welcome && self.mode != Mode::Reader).then(|| {
            let (line, col) = editor.position();
            let ending = match document.line_ending() {
                LineEnding::Lf => "LF",
                LineEnding::CrLf => "CRLF",
            };
            let mut args = FluentArgs::new();
            args.set("line", line + 1);
            args.set("column", col + 1);
            args.set("ending", ending);
            i18n.format(Message::LineColumn, Some(&args))
        });
        if let Some(count) = words {
            let args = FluentArgs::from_iter([("count", count)]);
            let words = i18n.format(Message::WordCount, Some(&args));
            status = Some(match status {
                Some(position) => format!("{position} · {words}").into(),
                None => words,
            });
        }
        let frame = WindowFrame::new(window);
        frame.configure(window);
        let content_width = frame.content_bounds(window).size.width;
        let show_status_labels = content_width >= rems(45.).to_pixels(self.rem_size);
        let mut available = content_width;
        if self.tab_position.is_vertical() {
            available -= rems(self.tab_sidebar_width)
                .to_pixels(self.rem_size)
                .min(available * MAX_TAB_SIDEBAR_FRACTION);
        }
        let folder = self.dock_layout(NavigationPanel::Folder, &mut available);
        let outline = self.dock_layout(NavigationPanel::Outline, &mut available);
        let body = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .child(self.body(cx))
            .children(self.reload_notice(cx));
        let area = self.dock(body, outline, cx);
        let area = self.dock(area, folder, cx);
        let document_column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .when(self.tab_position == TabPosition::Top, |c| {
                c.child(self.tab_bar(window, cx))
            })
            .child(area)
            .when(self.tab_position == TabPosition::Bottom, |c| {
                c.child(self.tab_bar(window, cx))
            });
        let content = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .bg(rgb(theme.background))
            .font_family(INTERFACE_FONT)
            .text_color(rgb(theme.foreground))
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                this.drop_paths(files.paths(), window, cx);
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                if this.dock_drag.take().is_some() {
                    cx.stop_active_drag(window);
                } else if !std::mem::take(&mut this.html_menu) {
                    return;
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape"
                    && (this.tab_menu.take().is_some()
                        || (this.tab_drag.take().is_some() && cx.stop_active_drag(window)))
                {
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if this.showing_welcome()
                    && !this.settings_open
                    && this.picker.is_none()
                    && key.key == "tab"
                    && !key.modifiers.control
                    && !key.modifiers.alt
                    && !key.modifiers.platform
                {
                    if key.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if this.reader_has_focus(window) {
                    let editor = this.active().editor.clone();
                    if key.key == "escape"
                        && editor.update(cx, |editor, cx| editor.close_context_menu(cx))
                    {
                        cx.stop_propagation();
                        return;
                    }
                    if key.modifiers.control
                        && !key.modifiers.alt
                        && matches!(key.key.as_str(), "a" | "c")
                    {
                        if key.key == "a" {
                            select_all(&editor, cx);
                        } else {
                            copy_selection(&editor, key.modifiers.shift, cx);
                        }
                        editor.update(cx, |editor, cx| editor.close_context_menu(cx));
                        cx.stop_propagation();
                        window.prevent_default();
                        return;
                    }
                }
                if key.key == "escape" && !key.modifiers.modified() && this.find.open {
                    this.close_find(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.mode == Mode::Reader
                    && !this.showing_welcome()
                    && !this.settings_open
                    && this.picker.is_none()
                    && key.modifiers.control
                    && !key.modifiers.alt
                    && matches!(key.key.as_str(), "z" | "y")
                {
                    this.active().editor.update(cx, |editor, cx| {
                        editor.step_history(key.key == "y" || key.modifiers.shift, window, cx);
                    });
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.open_new_tab(window, cx)))
            .on_action(cx.listener(|this, _: &OpenDocument, window, cx| {
                this.choose_paths(false, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| {
                this.choose_paths(true, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseDocument, window, cx| {
                if this.home_open {
                    this.toggle_home(window, cx);
                } else {
                    this.request_close_tab(this.active().id(), window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &SaveDocument, window, cx| this.save(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SaveDocumentAs, window, cx| this.save(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ReaderMode, window, cx| {
                this.change_mode(Mode::Reader, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SourceMode, window, cx| {
                this.change_mode(Mode::Source, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SplitMode, window, cx| {
                this.change_mode(Mode::Split, window, cx)
            }))
            .on_action(cx.listener(|this, _: &LivePreviewMode, window, cx| {
                this.change_mode(Mode::LivePreview, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NextTab, window, cx| this.select_relative(1, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PreviousTab, window, cx| {
                    this.select_relative(-1, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &QuickOpen, window, cx| this.show_quick_open(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CommandPalette, window, cx| {
                this.show_picker(Picker::Commands, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_folder_panel(cx)))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.open_find(false, window, cx)))
            .on_action(
                cx.listener(|this, _: &FindAndReplace, window, cx| {
                    this.open_find(true, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &FindNext, window, cx| this.find_next(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FindPrevious, window, cx| this.find_next(false, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| this.zoom(Zoom::In, window, cx)))
            .on_action(
                cx.listener(|this, _: &ZoomOut, window, cx| this.zoom(Zoom::Out, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ZoomReset, window, cx| this.zoom(Zoom::Reset, window, cx)),
            )
            .child(self.zoom_wheel_listener(cx))
            .child(self.title_bar(
                cfg!(target_os = "windows")
                    || matches!(window.window_decorations(), Decorations::Client { .. }),
                window,
                cx,
            ))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .when(self.tab_position == TabPosition::Left, |p| {
                        p.child(self.tab_bar(window, cx))
                    })
                    .child(document_column)
                    .when(self.tab_position == TabPosition::Right, |p| {
                        p.child(self.tab_bar(window, cx))
                    })
                    .when(self.tab_position.is_vertical(), |p| {
                        p.child(Divider {
                            owner: cx.weak_entity(),
                            position: DividerPosition::Tabs {
                                width: self.tab_sidebar_width,
                                right: self.tab_position == TabPosition::Right,
                            },
                            theme,
                        })
                    })
                    .when_some(self.dock_drag, |p, drag| p.child(self.drop_zones(drag, cx))),
            )
            .child(self.status_bar(status, show_status_labels, cx))
            .children(self.tab_context_menu(cx))
            .when(self.picker.is_some(), |root| {
                root.child(self.quick_open(cx))
            });
        frame.render(content, theme, window)
    }
}
