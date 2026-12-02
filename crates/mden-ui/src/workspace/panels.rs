use std::rc::Rc;

use gpui::{
    AnyElement, Context, Decorations, EntityId, ExternalPaths, Focusable, FontWeight, KeyDownEvent,
    MouseButton, Pixels, Point, Rems, SharedString, Window, canvas, div, point, prelude::*, rems,
    rgb,
};
use mden_core::{Document, LineEnding};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    dimensions::{BAR_HEIGHT, RULE_WIDTH},
    files::fuzzy_score,
    i18n::{FluentArgs, I18n, Message},
    icons::{ControlLabel, Icon},
    reader::{SPLIT_COLUMN_WIDTH, reader, reading_column_width},
    scroll,
    scrollbar::{Axis, ScrollTarget, TRACK_WIDTH, scrollbar},
    theme::INTERFACE_FONT,
};

use super::{
    Close, CloseDocument, CommandPalette, CreateDocument, LivePreviewMode, Mode, NextTab,
    OpenDocument, OpenFolder, Picker, PreviousTab, QuickOpen, ReaderMode, SaveDocument,
    SaveDocumentAs, Sidebar, SourceMode, SplitMode, TabPosition, ToggleSidebar, Workspace, button,
    export::{COMMANDS, Command},
    split::{Divider, DividerPosition},
};

const SIDEBAR_ROW_HEIGHT: Rems = rems(1.625);

impl Workspace {
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let body = match self.sidebar {
            Sidebar::Files => self.files_panel(cx).into_any_element(),
            Sidebar::Outline => self.outline_panel(cx).into_any_element(),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(gpui::relative(0.35))
            .max_w(rems(14.875))
            .h_full()
            .border_r(RULE_WIDTH)
            .border_color(rgb(theme.border))
            .bg(rgb(theme.surface))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_1()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .child(
                        Icon::Folder
                            .button(
                                "files",
                                i18n.text(Message::Files),
                                true,
                                self.sidebar == Sidebar::Files,
                                theme,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.change_sidebar(Sidebar::Files, cx)
                            })),
                    )
                    .child(
                        Icon::ListTree
                            .button(
                                "outline",
                                i18n.text(Message::Outline),
                                true,
                                self.sidebar == Sidebar::Outline,
                                theme,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.change_sidebar(Sidebar::Outline, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("sidebar-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.sidebar_scroll)
                            .pr(TRACK_WIDTH)
                            .child(body),
                    )
                    .child(scrollbar(
                        "sidebar-scrollbar",
                        Axis::Vertical,
                        ScrollTarget::Handle(self.sidebar_scroll.clone()),
                        theme,
                    )),
            )
    }

    fn change_sidebar(&mut self, panel: Sidebar, cx: &mut Context<Self>) {
        self.sidebar = panel;
        self.sidebar_scroll.set_offset(Point::default());
        cx.notify();
    }

    pub(super) fn reveal_outline(&self, line: f32, cx: &mut Context<Self>) {
        if !self.sidebar_open || self.sidebar != Sidebar::Outline {
            return;
        }
        let document = self.active().editor.read(cx).document();
        let Some(index) = document
            .ast()
            .outline
            .partition_point(|heading| heading.line as f32 <= line)
            .checked_sub(1)
        else {
            return;
        };
        let row_height = SIDEBAR_ROW_HEIGHT.to_pixels(self.rem_size);
        let first = row_height * index;
        let height = self.sidebar_scroll.bounds().size.height;
        let offset = -self.sidebar_scroll.offset().y;
        if height > Pixels::ZERO {
            let target = if first < offset {
                first
            } else {
                (first + row_height - height).max(offset)
            };
            if target != offset {
                self.sidebar_scroll
                    .set_offset(point(Pixels::ZERO, -target.max(Pixels::ZERO)));
            }
        }
    }

    fn files_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let active = self.active().editor.read(cx).document().path();
        let mut panel = div().flex().flex_col().pb_2().text_sm().child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .px_2()
                .pb_2()
                .text_xs()
                .child(
                    Icon::FolderOpen
                        .button(
                            "open-folder",
                            i18n.text(Message::OpenFolder),
                            true,
                            false,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.choose_paths(true, false, window, cx);
                        })),
                )
                .when(self.folder.is_some(), |row| {
                    row.child(
                        Icon::Refresh
                            .button(
                                "refresh-folder",
                                i18n.text(Message::RefreshFolder),
                                false,
                                false,
                                theme,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(folder) = this.folder.clone() {
                                    this.set_folder(folder, cx);
                                }
                            })),
                    )
                }),
        );
        if let Some(folder) = &self.folder {
            let name = folder
                .file_name()
                .unwrap_or(folder.as_os_str())
                .to_string_lossy()
                .into_owned();
            panel = panel.child(
                div()
                    .px_3()
                    .pb_2()
                    .truncate()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.muted))
                    .child(name),
            );
            for (index, file) in self.rows.iter().enumerate() {
                let relative = file.relative.clone();
                let path = folder.join(&relative);
                let name = relative
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let is_folder = file.folder;
                let selected = active == Some(path.as_path());
                let collapsed = self.collapsed.contains(&relative);
                let caret = if collapsed {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                let icon = match (is_folder, collapsed) {
                    (true, true) => Icon::Folder,
                    (true, false) => Icon::FolderOpen,
                    (false, _) => Icon::FileText,
                };
                panel = panel.child(
                    div()
                        .id(("workspace-file", index))
                        .flex()
                        .items_center()
                        .gap_1()
                        .w_full()
                        .h(SIDEBAR_ROW_HEIGHT)
                        .pl(rems(0.5 + 0.8125 * file.depth.min(16) as f32))
                        .pr_2()
                        .when(selected, |row| {
                            row.bg(rgb(theme.raised)).text_color(rgb(theme.accent))
                        })
                        .hover(move |row| row.bg(rgb(theme.raised)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if is_folder {
                                if !this.collapsed.remove(&relative) {
                                    this.collapsed.insert(relative.clone());
                                }
                                this.rows = this.index.rows(&this.collapsed);
                                cx.notify();
                            } else {
                                this.open_path(path.clone(), window, cx);
                            }
                        }))
                        .child(
                            div()
                                .w(rems(0.9375))
                                .flex_shrink_0()
                                .when(is_folder, |row| row.child(caret.render(theme.muted))),
                        )
                        .child(icon.render(if selected { theme.accent } else { theme.muted }))
                        .child(div().min_w_0().truncate().child(name)),
                );
            }
            if self.rows.is_empty() {
                panel = panel.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(rgb(theme.muted))
                        .child(if self.scanning {
                            i18n.text(Message::Scanning)
                        } else {
                            i18n.text(Message::NoMarkdownFiles)
                        }),
                );
            }
        }
        panel
    }

    fn outline_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let tab = self.active();
        let editor = tab.editor.read(cx);
        let document = editor.document();
        let line = match self.mode {
            Mode::Source => editor.top_line(),
            Mode::LivePreview => editor.live().map_or(0., |live| live.top_line() as f32),
            _ => scroll::for_block(document, tab.reader_anchor()).unwrap_or_default(),
        };
        let active = document
            .ast()
            .outline
            .partition_point(|heading| heading.line as f32 <= line)
            .checked_sub(1);
        let mut panel = div().flex().flex_col().pb_2().text_sm();
        for (index, heading) in document.ast().outline.iter().enumerate() {
            let line = heading.line;
            panel =
                panel.child(
                    div()
                        .id(("outline-heading", index))
                        .flex()
                        .items_center()
                        .h(SIDEBAR_ROW_HEIGHT)
                        .pl(rems(0.75 + heading.level.saturating_sub(1) as f32 * 0.625))
                        .pr_2()
                        .when(active == Some(index), |row| {
                            row.bg(rgb(theme.raised)).text_color(rgb(theme.accent))
                        })
                        .hover(move |row| row.bg(rgb(theme.raised)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.go_to_heading(line, window, cx)
                        }))
                        .child(div().min_w_0().truncate().child(heading.title.clone())),
                );
        }
        if document.ast().outline.is_empty() {
            panel = panel.child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(rgb(theme.muted))
                    .child(i18n.text(Message::NoHeadings)),
            );
        }
        panel
    }

    fn go_to_heading(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.active().editor.clone();
        editor.update(cx, |editor, cx| editor.go_to_line(line, window, cx));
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
        let query = self.query.read(cx).document().rope().to_string();
        self.matches = match self.picker {
            Some(Picker::Files) => self.index.search(&query),
            Some(Picker::Commands) => {
                let query = query.trim().to_lowercase();
                let i18n = I18n::get(cx);
                let mut matches: Vec<_> = COMMANDS
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, command))| {
                        self.markdown_completion || !matches!(command, Command::Template(_))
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
        self.match_index = 0;
        self.quick_scroll.set_offset(Point::default());
        cx.notify();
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

    fn reader_panel(
        &self,
        id: EntityId,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = self.active();
        let weak = cx.weak_entity();
        let scroll_owner = weak.clone();
        let on_scroll = Rc::new(move |cx: &mut gpui::App| {
            let _ = scroll_owner.update(cx, |workspace, cx| workspace.reader_scrolled(id, cx));
        });
        let width_limit = (!self.full_width).then(|| {
            if self.mode == Mode::Split {
                SPLIT_COLUMN_WIDTH
            } else {
                reading_column_width(window)
            }
        });
        div()
            .relative()
            .size_full()
            .child(reader(
                tab.editor.clone(),
                tab.reader.clone(),
                self.syntax.clone(),
                self.palette(),
                width_limit,
            ))
            .child(scrollbar(
                ("reader-scrollbar", id),
                Axis::Vertical,
                ScrollTarget::List(tab.reader.clone(), Some(on_scroll)),
                self.palette(),
            ))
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
    }

    fn body(&self, empty: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        match (self.mode, empty) {
            (Mode::Source, _) => self.source_panel(cx).into_any_element(),
            (Mode::LivePreview, _) => self.active().editor.clone().into_any_element(),
            (Mode::Split, _) => {
                let source = self.source_panel(cx).into_any_element();
                let reader = self
                    .reader_panel(self.active().id(), window, cx)
                    .into_any_element();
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
            (Mode::Reader, false) => self
                .reader_panel(self.active().id(), window, cx)
                .into_any_element(),
            (Mode::Reader, true) => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .p_3()
                .text_center()
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::MEDIUM)
                        .child(i18n.text(Message::NoDocument)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme.muted))
                        .child(i18n.text(Message::DropFilesOrFolder)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap_1()
                        .mt_2()
                        .text_sm()
                        .child(
                            button("open-file", i18n.text(Message::OpenMarkdown), true, theme)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.choose_paths(false, false, window, cx);
                                })),
                        )
                        .child(
                            button(
                                "open-workspace",
                                i18n.text(Message::OpenFolder),
                                false,
                                theme,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.choose_paths(true, false, window, cx);
                                },
                            )),
                        )
                        .child(
                            button("create-file", i18n.text(Message::NewDocument), false, theme)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.create_document(window, cx);
                                })),
                        ),
                )
                .into_any_element(),
        }
    }

    fn status_bar(
        &self,
        status: Option<SharedString>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let show_label = window.viewport_size().width >= rems(45.).to_pixels(window.rem_size());
        let item = |icon: Icon, id, label: ControlLabel, mode, cx: &mut Context<Self>| {
            icon.bar_button(id, label, show_label, self.mode == mode, theme)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.change_mode(mode, window, cx)),
                )
        };
        let reader = item(
            Icon::BookOpen,
            "reader",
            (i18n.text(Message::Reader), "Ctrl+1").into(),
            Mode::Reader,
            cx,
        );
        let source = item(
            Icon::CodeXml,
            "source",
            (i18n.text(Message::Source), "Ctrl+2").into(),
            Mode::Source,
            cx,
        );
        let modes = if self.split_reversed {
            [reader, source]
        } else {
            [source, reader]
        };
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
                Icon::PanelLeft
                    .bar_button(
                        "sidebar",
                        (i18n.text(Message::ToggleSidebar), "Ctrl+Shift+B"),
                        false,
                        self.sidebar_open,
                        theme,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar_open = !this.sidebar_open;
                        cx.notify();
                    })),
            )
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
            .when(self.mode == Mode::Split, |bar| {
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
            .when(matches!(self.mode, Mode::Source | Mode::Split), |bar| {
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
            })
            .when(self.mode != Mode::Source, |bar| {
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
            })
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
            .child(
                if self.dark { Icon::Sun } else { Icon::Moon }
                    .bar_button(
                        "theme",
                        if self.dark {
                            i18n.text(Message::LightTheme)
                        } else {
                            i18n.text(Message::DarkTheme)
                        },
                        false,
                        false,
                        theme,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx))),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.rem_size != window.rem_size() {
            self.rem_size = window.rem_size();
            for tab in &self.tabs {
                tab.reader.remeasure();
            }
        }
        if !cx.has_active_drag() {
            self.tab_drag = None;
        }
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let editor = self.active().editor.read(cx);
        let document = editor.document();
        let empty =
            document.rope().len_bytes() == 0 && document.path().is_none() && !document.is_dirty();
        let mut status = (self.mode != Mode::Reader).then(|| {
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
        if self.show_word_count {
            let key = (document.id(), document.revision());
            let count = self
                .word_count
                .filter(|&(id, revision, _)| (id, revision) == key)
                .map(|(_, _, count)| count)
                .unwrap_or_else(|| {
                    let count = document.rope().to_string().unicode_words().count();
                    self.word_count = Some((key.0, key.1, count));
                    count
                });
            let args = FluentArgs::from_iter([("count", count)]);
            let words = i18n.format(Message::WordCount, Some(&args));
            status = Some(match status {
                Some(position) => format!("{position} · {words}").into(),
                None => words,
            });
        }
        div()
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
                if this.mode == Mode::Reader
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
            .on_action(
                cx.listener(|this, _: &CreateDocument, window, cx| {
                    this.create_document(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &OpenDocument, window, cx| {
                this.choose_paths(false, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| {
                this.choose_paths(true, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseDocument, window, cx| {
                this.request_close(Close::Tab(this.active().id()), window, cx)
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
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .child(self.title_bar(
                cfg!(target_os = "windows")
                    || matches!(window.window_decorations(), Decorations::Client { .. }),
                window,
                cx,
            ))
            .when(self.tab_position == TabPosition::Top, |root| {
                root.child(self.tab_bar(cx))
            })
            .when_some(
                self.error.as_ref().map(|error| error.text(&i18n)),
                |root, message| {
                    root.child(
                        div()
                            .bg(rgb(theme.surface))
                            .px_4()
                            .py_2()
                            .text_sm()
                            .text_color(rgb(theme.danger))
                            .child(message),
                    )
                },
            )
            .when_some(
                self.active()
                    .disk
                    .as_ref()
                    .filter(|change| change.visible)
                    .map(|change| i18n.text(change.message())),
                |root, message| {
                    root.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_1()
                            .text_sm()
                            .bg(rgb(theme.surface))
                            .child(div().flex_1().min_w_0().truncate().child(message))
                            .child(
                                button("reload", i18n.text(Message::Reload), true, theme).on_click(
                                    cx.listener(|this, _, _, cx| this.discard_and_reload(cx)),
                                ),
                            )
                            .child(
                                button("ignore", i18n.text(Message::Ignore), false, theme)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ignore_external_change(cx)
                                    })),
                            ),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .when(self.sidebar_open, |pane| pane.child(self.sidebar(cx)))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .when(self.tab_position == TabPosition::Left, |pane| {
                                pane.child(self.tab_bar(cx))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .overflow_hidden()
                                    .child(self.body(empty, window, cx)),
                            )
                            .when(self.tab_position == TabPosition::Right, |pane| {
                                pane.child(self.tab_bar(cx))
                            })
                            .when(self.tab_position.is_vertical(), |pane| {
                                pane.child(Divider {
                                    owner: cx.weak_entity(),
                                    position: DividerPosition::Tabs {
                                        width: self.tab_sidebar_width,
                                        right: self.tab_position == TabPosition::Right,
                                    },
                                    theme,
                                })
                            }),
                    ),
            )
            .child(self.status_bar(status, window, cx))
            .when(self.tab_position == TabPosition::Bottom, |root| {
                root.child(self.tab_bar(cx))
            })
            .children(self.tab_context_menu(cx))
            .when(self.picker.is_some(), |root| {
                root.child(self.quick_open(cx))
            })
    }
}
