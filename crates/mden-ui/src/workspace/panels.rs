use std::{path::Path, rc::Rc};

use gpui::{
    AnyElement, Context, CursorStyle, Decorations, EntityId, Focusable, FontWeight, KeyDownEvent,
    MouseButton, Pixels, Point, Rems, ScrollEvent, Window, canvas, div, point, prelude::*, rems,
    rgb,
};
use mden_core::{Document, LineEnding};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    dimensions::RULE_WIDTH,
    files::fuzzy_score,
    icons::Icon,
    reader::{SPLIT_COLUMN_WIDTH, reader, reading_column_width},
    scroll,
    scrollbar::{Axis, ScrollTarget, TRACK_WIDTH, scrollbar},
};

use super::{
    Close, CloseDocument, CommandPalette, CreateDocument, LivePreviewMode, Mode, NextTab,
    OpenDocument, OpenFolder, Picker, PreviousTab, QuickOpen, ReaderMode, SaveDocument,
    SaveDocumentAs, Sidebar, SourceMode, SplitMode, ToggleSidebar, Workspace, button,
    export::COMMANDS, split::SplitDivider,
};

const TAB_WIDTH: Rems = rems(9.75);
const TAB_HEIGHT: Rems = rems(2.25);
const SIDEBAR_ROW_HEIGHT: Rems = rems(1.625);

impl Workspace {
    fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let vertical = self.vertical_tabs;
        let scroll = self.tab_scroll.clone();
        let mut tabs = div()
            .id("tabs")
            .flex()
            .size_full()
            .track_scroll(&self.tab_scroll)
            .when(vertical, |tabs| tabs.flex_col().overflow_y_scroll())
            .when(!vertical, |tabs| {
                tabs.overflow_x_scroll().on_scroll(cx.listener(
                    move |_, event: &ScrollEvent, window, cx| {
                        let delta = event
                            .delta
                            .pixel_delta(rems(2.625).to_pixels(window.rem_size()));
                        if delta.x == Pixels::ZERO && delta.y != Pixels::ZERO {
                            let offset = (scroll.offset().x + delta.y)
                                .clamp(-scroll.max_offset().x.abs(), Pixels::ZERO);
                            scroll.set_offset(point(offset, Pixels::ZERO));
                            cx.notify();
                        }
                    },
                ))
            });
        for (index, tab) in self.tabs.iter().enumerate() {
            let id = tab.id();
            let document = tab.editor.read(cx).document();
            let dirty = document.is_dirty();
            let active = index == self.selected;
            let title = title(document);
            tabs = tabs.child(
                div()
                    .id(("tab", id))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .when(vertical, |tab| {
                        tab.h(TAB_HEIGHT)
                            .w_full()
                            .pr(TRACK_WIDTH)
                            .border_b(RULE_WIDTH)
                    })
                    .when(!vertical, |tab| {
                        tab.h_full().w(TAB_WIDTH).border_r(RULE_WIDTH)
                    })
                    .border_color(rgb(theme.border))
                    .when(active, |tab| tab.bg(rgb(theme.background)))
                    .hover(move |tab| {
                        tab.bg(rgb(if active {
                            theme.background
                        } else {
                            theme.raised
                        }))
                    })
                    .on_aux_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            if event.is_middle_click() {
                                this.request_close(Close::Tab(id), window, cx);
                                cx.stop_propagation();
                            }
                        }),
                    )
                    .child(
                        div()
                            .id("select")
                            .flex()
                            .min_w_0()
                            .flex_1()
                            .h_full()
                            .items_center()
                            .gap_2()
                            .pl_3()
                            .pr_1()
                            .cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(index) = this.tabs.iter().position(|tab| tab.id() == id)
                                {
                                    this.select_tab(index, window, cx);
                                }
                            }))
                            .child(div().truncate().child(title))
                            .when(dirty, |tab| {
                                tab.child(
                                    div()
                                        .size(rems(0.375))
                                        .flex_shrink_0()
                                        .rounded(rems(0.1875))
                                        .bg(rgb(theme.accent)),
                                )
                            }),
                    )
                    .child(
                        Icon::X
                            .button("close-tab", "Close tab", false, false, theme)
                            .mr_1()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.request_close(Close::Tab(id), window, cx)
                            })),
                    ),
            );
        }
        let viewport = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(tabs)
            .child(scrollbar(
                if vertical {
                    "vertical-tab-scrollbar"
                } else {
                    "horizontal-tab-scrollbar"
                },
                if vertical {
                    Axis::Vertical
                } else {
                    Axis::Horizontal
                },
                ScrollTarget::Handle(self.tab_scroll.clone()),
                theme,
            ));
        let toggle = if vertical {
            Icon::PanelTop
        } else {
            Icon::PanelLeft
        }
        .button(
            "toggle-vertical-tabs",
            if vertical {
                "Top tabs"
            } else {
                "Vertical tabs"
            },
            false,
            false,
            theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_vertical_tabs(cx)));
        let new_tab = Icon::Plus
            .button("new-tab", "New tab", false, false, theme)
            .on_click(cx.listener(|this, _, window, cx| {
                this.add_tab(
                    Document::new("", None),
                    this.new_document_mode(),
                    window,
                    cx,
                )
            }));
        let bar = div()
            .flex()
            .flex_shrink_0()
            .text_sm()
            .border_color(rgb(theme.border))
            .bg(rgb(theme.surface));
        if vertical {
            return bar
                .flex_col()
                .w(gpui::relative(0.32))
                .max_w(rems(12.5))
                .h_full()
                .border_r(RULE_WIDTH)
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .h(TAB_HEIGHT)
                        .items_center()
                        .justify_between()
                        .border_b(RULE_WIDTH)
                        .border_color(rgb(theme.border))
                        .child(toggle)
                        .child(new_tab),
                )
                .child(viewport);
        }
        bar.h(TAB_HEIGHT)
            .items_center()
            .w_full()
            .border_b(RULE_WIDTH)
            .when(self.tabs.len() > 1, |row| {
                row.child(
                    Icon::ChevronLeft
                        .button("tabs-left", "Scroll tabs left", false, false, theme)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.scroll_tabs(1., window, cx)),
                        ),
                )
            })
            .child(viewport.h_full())
            .when(self.tabs.len() > 1, |row| {
                row.child(
                    Icon::ChevronRight
                        .button("tabs-right", "Scroll tabs right", false, false, theme)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.scroll_tabs(-1., window, cx)),
                        ),
                )
            })
            .child(toggle)
            .child(new_tab)
    }

    fn scroll_tabs(&self, direction: f32, window: &Window, cx: &mut Context<Self>) {
        let offset =
            self.tab_scroll.offset().x + TAB_WIDTH.to_pixels(window.rem_size()) * direction;
        self.tab_scroll.set_offset(point(
            offset.clamp(-self.tab_scroll.max_offset().x.abs(), Pixels::ZERO),
            Pixels::ZERO,
        ));
        cx.notify();
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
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
                                "Files",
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
                                "Outline",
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
                        .button("open-folder", "Open Folder", true, false, theme)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.choose_paths(true, false, window, cx);
                        })),
                )
                .when(self.folder.is_some(), |row| {
                    row.child(
                        Icon::Refresh
                            .button("refresh-folder", "Refresh folder", false, false, theme)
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
                        .cursor(CursorStyle::PointingHand)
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
                                this.open_file(path.clone(), window, cx);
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
                            "Scanning…"
                        } else {
                            "No Markdown files"
                        }),
                );
            }
        }
        panel
    }

    fn outline_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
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
                        .cursor(CursorStyle::PointingHand)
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
                    .child("No headings"),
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
        if self.dialog_open {
            return;
        }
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
                let mut matches: Vec<_> = COMMANDS
                    .iter()
                    .enumerate()
                    .filter_map(|(index, (name, _))| {
                        if query.is_empty() {
                            Some((0, index))
                        } else {
                            fuzzy_score(&name.to_lowercase(), &query).map(|score| (score, index))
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
        self.open_file(path, window, cx);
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
        let commands = self.picker == Some(Picker::Commands);
        let mut results = div()
            .id("quick-results")
            .max_h(rems(20.))
            .overflow_y_scroll()
            .pr(TRACK_WIDTH)
            .track_scroll(&self.quick_scroll);
        for (index, result) in self.matches.iter().enumerate() {
            let (name, parent) = if commands {
                (COMMANDS[*result].0.to_owned(), None)
            } else {
                let path = &self.index.paths[*result];
                (
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned(),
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
                        .cursor(CursorStyle::PointingHand)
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
                        "No matching commands"
                    } else if self.scanning {
                        "Scanning files…"
                    } else {
                        "No matching Markdown files"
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
                                "Command Palette"
                            } else {
                                "Quick Open · Type a file name or path"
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
                    .child(SplitDivider {
                        owner: cx.weak_entity(),
                        ratio: self.split_ratio,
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
                .gap_4()
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::MEDIUM)
                        .child("No document open"),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(button("open-file", "Open Markdown", true, theme).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.choose_paths(false, false, window, cx);
                            }),
                        ))
                        .child(
                            button("open-workspace", "Open Folder", false, theme).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.choose_paths(true, false, window, cx);
                                }),
                            ),
                        ),
                )
                .into_any_element(),
        }
    }

    fn status_bar(
        &self,
        status: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.palette();
        let show_label = window.viewport_size().width >= rems(45.).to_pixels(window.rem_size());
        let item = |icon: Icon, id, label, mode, cx: &mut Context<Self>| {
            icon.button(id, label, show_label, self.mode == mode, theme)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.change_mode(mode, window, cx)),
                )
        };
        let reader = item(Icon::BookOpen, "reader", "Reader", Mode::Reader, cx);
        let source = item(Icon::CodeXml, "source", "Source", Mode::Source, cx);
        let modes = if self.split_reversed {
            [reader, source]
        } else {
            [source, reader]
        };
        div()
            .flex()
            .flex_shrink_0()
            .h(rems(2.5))
            .items_center()
            .gap_1()
            .px_2()
            .text_xs()
            .overflow_hidden()
            .bg(rgb(theme.surface))
            .border_t(RULE_WIDTH)
            .border_color(rgb(theme.border))
            .child(
                Icon::PanelLeft
                    .button("sidebar", "Toggle sidebar", false, self.sidebar_open, theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar_open = !this.sidebar_open;
                        cx.notify();
                    })),
            )
            .children(modes)
            .child(item(Icon::Columns, "split", "Split", Mode::Split, cx))
            .child(item(
                Icon::Eye,
                "live",
                "Live Preview",
                Mode::LivePreview,
                cx,
            ))
            .when(self.mode == Mode::Split, |bar| {
                bar.child(
                    Icon::ArrowLeftRight
                        .button(
                            "swap-split-panes",
                            "Swap split panes",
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
                        .button(
                            "toggle-markdown-toolbar",
                            "Toggle Markdown toolbar",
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
                        .button("full-width", "Full width", false, self.full_width, theme)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_full_width(cx))),
                )
            })
            .child(div().flex_1().min_w_0().when_some(status, |bar, status| {
                bar.child(
                    div()
                        .text_right()
                        .truncate()
                        .text_color(rgb(theme.muted))
                        .child(status),
                )
            }))
            .child(
                if self.dark { Icon::Sun } else { Icon::Moon }
                    .button(
                        "theme",
                        if self.dark {
                            "Light theme"
                        } else {
                            "Dark theme"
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
        let theme = self.palette();
        let editor = self.active().editor.read(cx);
        let document = editor.document();
        let title = title(document);
        let dirty = document.is_dirty();
        let empty = document.rope().len_bytes() == 0 && document.path().is_none();
        let mut status = (self.mode != Mode::Reader).then(|| {
            let (line, col) = editor.position();
            let ending = match document.line_ending() {
                LineEnding::Lf => "LF",
                LineEnding::CrLf => "CRLF",
            };
            format!("Ln {}, Col {} · UTF-8 · {ending}", line + 1, col + 1)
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
            let words = format!("{count} words");
            status = Some(match status {
                Some(position) => format!("{position} · {words}"),
                None => words,
            });
        }
        if self.shown_title != title {
            self.shown_title.clone_from(&title);
            window.set_window_title(&title);
        }
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .bg(rgb(theme.background))
            .text_color(rgb(theme.foreground))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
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
            .on_action(cx.listener(|this, _: &CreateDocument, window, cx| {
                this.add_tab(
                    Document::new("", None),
                    this.new_document_mode(),
                    window,
                    cx,
                )
            }))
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
            .when(
                cfg!(target_os = "windows")
                    || matches!(window.window_decorations(), Decorations::Client { .. }),
                |root| root.child(self.title_bar(&title, dirty, window, cx)),
            )
            .when(!self.vertical_tabs, |root| root.child(self.tab_bar(cx)))
            .when_some(self.error.clone(), |root, message| {
                root.child(
                    div()
                        .bg(rgb(theme.surface))
                        .px_4()
                        .py_2()
                        .text_sm()
                        .text_color(rgb(theme.danger))
                        .child(message),
                )
            })
            .when_some(
                self.active()
                    .disk
                    .as_ref()
                    .filter(|change| change.visible)
                    .map(|change| change.message()),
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
                            .child(button("reload", "Reload", true, theme).on_click(
                                cx.listener(|this, _, _, cx| this.discard_and_reload(cx)),
                            ))
                            .child(button("ignore", "Ignore", false, theme).on_click(
                                cx.listener(|this, _, _, cx| this.ignore_external_change(cx)),
                            )),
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
                    .when(self.vertical_tabs, |pane| pane.child(self.tab_bar(cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(self.body(empty, window, cx)),
                    ),
            )
            .child(self.status_bar(status, window, cx))
            .when(self.picker.is_some(), |root| {
                root.child(self.quick_open(cx))
            })
    }
}

fn title(document: &Document) -> String {
    document
        .path()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".to_owned())
}
