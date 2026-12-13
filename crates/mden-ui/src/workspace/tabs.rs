use std::path::Path;

use gpui::{
    AnimationExt, App, Context, DispatchPhase, DragMoveEvent, EntityId, HitboxBehavior, Pixels,
    Point, Rems, Render, ScrollEvent, ScrollHandle, SharedString, SpringAnimation, SpringConfig,
    TextRun, Window, anchored, canvas, deferred, div, point, prelude::*, px, rems, rgb,
};
use mden_core::Document;

use crate::{
    dimensions::{BAR_HEIGHT, RULE_WIDTH},
    i18n::{I18n, Message},
    icons::{Icon, attach_tooltip},
    scrollbar::Axis,
    theme::{INTERFACE_FONT, Palette},
};

use super::{
    TabPosition, Workspace,
    docks::{DockDrag, DockPreview},
};

const MIN_TAB_WIDTH: Rems = rems(9.75);
const MAX_TAB_WIDTH: Rems = rems(16.);
const LABEL_SIZE: Rems = rems(0.875);
const LABEL_LEFT: Rems = rems(0.75);
const LABEL_RIGHT: Rems = rems(0.25);
const DIRTY_SIZE: Rems = rems(0.375);
const DIRTY_GAP: Rems = rems(0.5);
const ALERT_SIZE: Rems = rems(0.875);
const RELOADED_BORDER: Rems = rems(0.09375);
pub(super) const DEFAULT_TAB_SIDEBAR_WIDTH: f32 = 12.5;
pub(super) const MIN_TAB_SIDEBAR_WIDTH: f32 = 5.;
pub(super) const MAX_TAB_SIDEBAR_FRACTION: f32 = 0.65;

#[derive(Clone, Copy)]
struct DraggedTab(EntityId);

#[derive(Clone, Copy)]
pub(super) struct TabDrag {
    id: EntityId,
    target: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct TabMenu {
    pub(super) id: EntityId,
    position: Point<Pixels>,
}

/// The indicator after a tab title, by decreasing priority.
#[derive(Clone, Copy, PartialEq)]
enum TabMarker {
    /// The file changed on disk with unsaved edits.
    Alert,
    /// The file was removed from disk.
    Missing,
    /// The file could not be read from disk.
    Unreadable,
    Dirty,
    /// The file was reloaded from disk while another tab was displayed.
    Reloaded,
    None,
}

impl TabMarker {
    fn width(self) -> Rems {
        match self {
            Self::Alert => ALERT_SIZE + DIRTY_GAP,
            Self::Dirty | Self::Reloaded => DIRTY_SIZE + DIRTY_GAP,
            Self::Missing | Self::Unreadable | Self::None => rems(0.),
        }
    }

    /// Whether the open text no longer matches a readable file, which tints the whole tab.
    fn unavailable(self) -> bool {
        matches!(self, Self::Missing | Self::Unreadable)
    }

    fn message(self) -> Option<Message> {
        match self {
            Self::Reloaded => Some(Message::ReloadedFromDisk),
            _ => None,
        }
    }
}

struct TabPreview {
    title: SharedString,
    marker: TabMarker,
    width: Pixels,
    theme: Palette,
}

impl Render for TabPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .w(self.width)
            .h(BAR_HEIGHT)
            .pr(LABEL_RIGHT)
            .rounded_md()
            .border(RULE_WIDTH)
            .border_color(rgb(self.theme.accent))
            .bg(rgb(self.theme.surface))
            .font_family(INTERFACE_FONT)
            .text_color(rgb(self.theme.foreground))
            .text_size(LABEL_SIZE)
            .shadow_md()
            .when(self.marker.unavailable(), |tab| {
                tab.border_color(rgb(self.theme.danger))
                    .bg(unavailable_tint(self.theme))
            })
            .child(tab_label(self.title.clone(), self.marker, self.theme))
    }
}

fn tab_label(title: SharedString, marker: TabMarker, theme: Palette) -> gpui::Div {
    let dot = || div().size(DIRTY_SIZE).flex_shrink_0().rounded_full();
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .items_center()
        .gap(DIRTY_GAP)
        .pl(LABEL_LEFT)
        .pr(LABEL_RIGHT)
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(marker == TabMarker::Missing, |title| title.line_through())
                .child(title),
        )
        .map(|label| match marker {
            TabMarker::Alert => label.child(Icon::TriangleAlert.sized(theme.danger, ALERT_SIZE)),
            TabMarker::Dirty => label.child(dot().bg(rgb(theme.accent))),
            TabMarker::Reloaded => label.child(
                dot()
                    .border(RELOADED_BORDER)
                    .border_color(rgb(theme.accent)),
            ),
            TabMarker::Missing | TabMarker::Unreadable | TabMarker::None => label,
        })
}

/// A danger-colored tint over the tab background.
fn unavailable_tint(theme: Palette) -> gpui::Rgba {
    gpui::Rgba {
        a: 0.14,
        ..rgb(theme.danger)
    }
}

/// A danger-colored tint and outline over a tab whose file is missing or unreadable.
fn unavailable_overlay(theme: Palette) -> gpui::Div {
    div()
        .absolute()
        .inset_0()
        .bg(unavailable_tint(theme))
        .child(
            // Inset by a rule so that dividers and window edges drawn over the tab's edges
            // leave the outline visible on every side.
            div()
                .absolute()
                .inset(RULE_WIDTH)
                .border(RULE_WIDTH)
                .border_color(rgb(theme.danger)),
        )
}

pub(super) fn tab_title(document: &Document, welcome: bool, i18n: &I18n) -> SharedString {
    if welcome {
        return i18n.text(Message::NewTab);
    }
    document
        .path()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().replace(['\r', '\n'], " ").into())
        .unwrap_or_else(|| i18n.text(Message::Untitled))
}

impl Workspace {
    fn tab_marker(&self, index: usize, cx: &App) -> TabMarker {
        let tab = &self.tabs[index];
        match &tab.disk {
            Some(change) if change.is_missing() => TabMarker::Missing,
            Some(change) if change.message() == Message::FileUnreadable => TabMarker::Unreadable,
            Some(_) => TabMarker::Alert,
            None if tab.editor.read(cx).document().is_dirty() => TabMarker::Dirty,
            None if tab.reload.as_ref().is_some_and(|reload| reload.unseen) => TabMarker::Reloaded,
            None => TabMarker::None,
        }
    }

    /// Width that shows a tab's whole title, its dirty indicator and its close button.
    fn tab_content_width(&self, index: usize, window: &Window, cx: &App) -> Pixels {
        let rem = window.rem_size();
        let tab = &self.tabs[index];
        let document = tab.editor.read(cx).document();
        let title = tab_title(document, tab.welcome, &I18n::get(cx));
        let run = TextRun {
            len: title.len(),
            font: gpui::font(INTERFACE_FONT),
            color: Default::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = window
            .text_system()
            .shape_line(title, LABEL_SIZE.to_pixels(rem), &[run], None);
        let marker = self.tab_marker(index, cx).width();
        text.width + (LABEL_LEFT + LABEL_RIGHT + marker + BAR_HEIGHT).to_pixels(rem)
    }

    /// Fits horizontal tabs to their titles within the minimum and maximum tab widths.
    fn horizontal_tab_widths(&self, window: &Window, cx: &App) -> Vec<Pixels> {
        let rem = window.rem_size();
        let (minimum, maximum) = (MIN_TAB_WIDTH.to_pixels(rem), MAX_TAB_WIDTH.to_pixels(rem));
        (0..self.tabs.len())
            .map(|index| {
                self.tab_content_width(index, window, cx)
                    .ceil()
                    .clamp(minimum, maximum)
            })
            .collect()
    }

    pub(super) fn tab_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let vertical = self.tab_position.is_vertical();
        let widths = if vertical {
            Vec::new()
        } else {
            self.horizontal_tab_widths(window, cx)
        };
        let axis = if vertical {
            Axis::Vertical
        } else {
            Axis::Horizontal
        };
        let mut tabs = div()
            .id("tabs")
            .flex()
            .size_full()
            .track_scroll(&self.tab_scroll)
            .when(vertical, |tabs| tabs.flex_col().overflow_y_scroll())
            .when(!vertical, |tabs| tabs.overflow_x_scroll())
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                    let id = event.drag(cx).0;
                    let target = this.tab_destination(id, event.event.position, window, cx);
                    this.tab_drag = Some(TabDrag { id, target });
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|this, drag: &DraggedTab, window, cx| {
                this.tab_drag = None;
                if let Some(target) =
                    this.tab_destination(drag.0, window.mouse_position(), window, cx)
                {
                    this.move_tab(drag.0, target);
                }
                cx.notify();
            }));

        let drag = self.tab_drag;
        let gap = drag.and_then(|drag| {
            let from = self.tabs.iter().position(|tab| tab.id() == drag.id)?;
            Some((from, drag.target?))
        });
        // Shifted tabs make room for the dragged tab, so they move by its size.
        let stride = match gap {
            Some((from, _)) if !vertical => widths[from],
            _ => BAR_HEIGHT.to_pixels(window.rem_size()),
        };
        for index in 0..self.tabs.len() {
            let width = widths.get(index).copied();
            let id = self.tabs[index].id();
            let document = self.tabs[index].editor.read(cx).document();
            let marker = self.tab_marker(index, cx);
            let active = index == self.selected && !self.home_open;
            let title = tab_title(document, self.tabs[index].welcome, &i18n);
            let path = document.path().map_or_else(
                || title.clone(),
                |path| {
                    std::path::absolute(path)
                        .unwrap_or_else(|_| path.to_owned())
                        .to_string_lossy()
                        .into_owned()
                        .into()
                },
            );
            let status = self.tabs[index]
                .disk
                .as_ref()
                .map(|change| change.message())
                .or(marker.message());
            let tooltip: SharedString = match status {
                Some(message) => format!("{path} · {}", i18n.text(message)).into(),
                None => path,
            };
            let owner = cx.weak_entity();
            let label = attach_tooltip(
                tab_label(title.clone(), marker, theme)
                    .text_color(rgb(if active {
                        theme.foreground
                    } else {
                        theme.muted
                    }))
                    .id("select")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(index) = this.tabs.iter().position(|tab| tab.id() == id) {
                            this.select_tab(index, window, cx);
                        }
                    }))
                    .on_drag(DraggedTab(id), move |_, _, window, cx| {
                        let preview = owner
                            .update(cx, |this, cx| {
                                this.tab_strip.cancel();
                                this.tab_drag = Some(TabDrag {
                                    id,
                                    target: Some(index),
                                });
                                let width = this
                                    .tab_scroll
                                    .bounds_for_item(index)
                                    .map(|bounds| bounds.size.width);
                                cx.notify();
                                width
                            })
                            .ok()
                            .flatten();
                        cx.new(|_| TabPreview {
                            title: title.clone(),
                            marker,
                            width: preview
                                .or(width)
                                .unwrap_or_else(|| MIN_TAB_WIDTH.to_pixels(window.rem_size())),
                            theme,
                        })
                    }),
                tooltip,
                theme,
            );
            let tab = div()
                .id(("tab", id))
                .flex()
                .items_center()
                .flex_shrink_0()
                .size_full()
                .when(vertical, |tab| tab.border_b(RULE_WIDTH))
                .when(!vertical, |tab| tab.border_r(RULE_WIDTH))
                .border_color(rgb(theme.border))
                .bg(rgb(if active {
                    theme.background
                } else {
                    theme.surface
                }))
                .hover(move |tab| {
                    tab.bg(rgb(if active {
                        theme.background
                    } else {
                        theme.raised
                    }))
                })
                .when(drag.is_some_and(|drag| drag.id == id), |tab| {
                    tab.opacity(0.)
                })
                .on_aux_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        if event.is_middle_click() {
                            this.request_close_tab(id, window, cx);
                            cx.stop_propagation();
                        } else if event.is_right_click() {
                            this.tab_menu = Some(TabMenu {
                                id,
                                position: event.position(),
                            });
                            cx.notify();
                            cx.stop_propagation();
                        }
                    }),
                )
                .when(marker.unavailable(), |tab| {
                    tab.relative().child(unavailable_overlay(theme))
                })
                .child(label)
                .child(
                    Icon::X
                        .bar_button(
                            "close-tab",
                            (i18n.text(Message::CloseTab), active.then_some("Ctrl+W")),
                            false,
                            false,
                            theme,
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.request_close_tab(id, window, cx);
                        })),
                );
            let shift = match gap {
                Some((from, to)) if (from + 1..=to).contains(&index) => -1.,
                Some((from, to)) if (to..from).contains(&index) => 1.,
                _ => 0.,
            };
            // Keep the slots fixed so scrolling and drop targets use the unshifted layout.
            tabs = tabs.child(
                div()
                    .id(("tab-slot", index))
                    .flex_shrink_0()
                    // Horizontal slots fill the bar inside its rule, which would clip their edge.
                    .when(vertical, |slot| slot.h(BAR_HEIGHT).w_full())
                    .when(!vertical, |slot| slot.h_full())
                    .when_some(width, |slot, width| slot.w(width))
                    .child(tab.with_spring(
                        ("tab-shift", id),
                        SpringAnimation::new(SpringConfig::new(700., 53., 1.)).to(shift),
                        move |tab, slide| {
                            if vertical {
                                tab.relative().top(stride * slide)
                            } else {
                                tab.relative().left(stride * slide)
                            }
                        },
                    )),
            );
        }
        let state = self.tab_strip.clone();
        let controls = state.arrows();
        let viewport = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(tabs)
            .when_some(drag, |viewport, drag| {
                viewport.child(self.tab_drag_scroll(drag, cx))
            })
            .when(controls.overflow, |viewport| {
                viewport.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_color(rgb(theme.border))
                        .when(vertical, |edges| {
                            edges.border_t(RULE_WIDTH).border_b(RULE_WIDTH)
                        })
                        .when(!vertical, |edges| {
                            edges.border_l(RULE_WIDTH).border_r(RULE_WIDTH)
                        }),
                )
            });
        let scroll = self.tab_scroll.clone();
        let wheel_state = state.clone();
        let wheel_scroll = scroll.clone();
        let reveal = self.selected;
        let (back, forward) = if vertical {
            (
                ("tabs-up", Icon::ChevronUp, Message::ScrollTabsUp),
                ("tabs-down", Icon::ChevronDown, Message::ScrollTabsDown),
            )
        } else {
            (
                ("tabs-left", Icon::ChevronLeft, Message::ScrollTabsLeft),
                ("tabs-right", Icon::ChevronRight, Message::ScrollTabsRight),
            )
        };
        let scroll_button = |(id, icon, message): (_, Icon, _), enabled: bool, direction: f32| {
            let state = state.clone();
            let scroll = scroll.clone();
            icon.bar_button_with_enabled(id, i18n.text(message), false, false, theme, enabled)
                .when(vertical, |button| button.h(BAR_HEIGHT).w_full())
                .when(enabled, |button| {
                    button.on_click(move |_, window, cx| {
                        let step = (axis.along(Point::from(scroll.bounds().size)) * 0.75)
                            .max(rems(5.).to_pixels(window.rem_size()));
                        state.scroll_by(&scroll, axis, step * direction, window, cx);
                    })
                })
        };
        let grip_size = if self.docks.locked {
            rems(0.)
        } else {
            BAR_HEIGHT * 0.5
        };
        let grip_icon = if vertical {
            Icon::GripHorizontal
        } else {
            Icon::GripVertical
        };
        let owner = cx.weak_entity();
        let label = i18n.text(Message::MoveTabBar);
        let grip = grip_icon
            .bar_button("move-tab-bar", label.clone(), false, false, theme)
            .opacity(0.5)
            .when(vertical, |b| b.h(grip_size).w_full())
            .when(!vertical, |b| b.w(grip_size))
            .on_drag(DockDrag::Tabs, move |_, _, _, cx| {
                let _ = owner.update(cx, |this, cx| {
                    this.tab_strip.cancel();
                    this.dock_drag = Some(DockDrag::Tabs);
                    cx.notify();
                });
                cx.new(|_| DockPreview(label.clone(), theme))
            });
        div()
            .relative()
            .flex()
            .flex_shrink_0()
            .overflow_hidden()
            .text_size(LABEL_SIZE)
            .border_color(rgb(theme.border))
            .bg(rgb(theme.surface))
            .when(vertical, |bar| {
                bar.flex_col()
                    .w(rems(self.tab_sidebar_width))
                    .max_w(gpui::relative(MAX_TAB_SIDEBAR_FRACTION))
                    .h_full()
            })
            .when(!vertical, |bar| bar.h(BAR_HEIGHT).w_full())
            .when(self.tab_position == TabPosition::Top, |bar| {
                bar.border_b(RULE_WIDTH)
            })
            .when(self.tab_position == TabPosition::Bottom, |bar| {
                bar.border_t(RULE_WIDTH)
            })
            .when(!self.docks.locked, |bar| bar.child(grip))
            .when(controls.overflow, |bar| {
                bar.child(scroll_button(back, controls.back, 1.))
            })
            .child(viewport)
            .when(controls.overflow, |bar| {
                bar.child(scroll_button(forward, controls.forward, -1.))
            })
            .child(
                canvas(
                    move |bounds, window, _| {
                        let available = axis.along(Point::from(bounds.size))
                            - grip_size.to_pixels(window.rem_size());
                        if state.measure(&scroll, axis, available, window) {
                            state.cancel();
                            scroll.scroll_to_item(reveal);
                        }
                        window.insert_hitbox(bounds, HitboxBehavior::Normal)
                    },
                    move |_, hitbox, window, _| {
                        // This layer receives wheel input before the native scroll listener.
                        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                            if phase != DispatchPhase::Bubble
                                || !hitbox.should_handle_scroll(window)
                            {
                                return;
                            }
                            let delta = event.delta.pixel_delta(window.line_height());
                            let amount = if vertical || delta.y.abs() >= delta.x.abs() {
                                delta.y
                            } else {
                                delta.x
                            };
                            if axis.along(wheel_scroll.max_offset()) > px(0.5) {
                                if amount != Pixels::ZERO {
                                    wheel_state.scroll_by(
                                        &wheel_scroll,
                                        axis,
                                        amount * 1.5,
                                        window,
                                        cx,
                                    );
                                }
                                cx.stop_propagation();
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }

    pub(super) fn tab_context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let menu = self.tab_menu?;
        let tab = self.tabs.iter().find(|tab| tab.id() == menu.id)?;
        let can_save = tab.editor.read(cx).document().is_dirty();
        let theme = self.palette();
        let i18n = I18n::get(cx);
        Some(deferred(
            anchored()
                .position(menu.position)
                .snap_to_window_with_margin(px(4.))
                .child(
                    div()
                        .id("tab-context-menu")
                        .role(gpui::Role::Menu)
                        .occlude()
                        // Grows with longer labels instead of squeezing the shortcuts.
                        .min_w(rems(13.))
                        .p_1()
                        .rounded_lg()
                        .border(RULE_WIDTH)
                        .border_color(rgb(theme.border))
                        .bg(rgb(theme.surface))
                        .shadow_md()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.tab_menu = None;
                            cx.notify();
                        }))
                        .children(
                            [
                                (
                                    "save-document",
                                    i18n.text(Message::Save),
                                    "Ctrl+S",
                                    false,
                                    can_save,
                                ),
                                (
                                    "save-document-as",
                                    i18n.text(Message::SaveAs),
                                    "Ctrl+Shift+S",
                                    true,
                                    true,
                                ),
                            ]
                            .into_iter()
                            .map(
                                |(id, title, shortcut, save_as, enabled)| {
                                    div()
                                        .id(id)
                                        .role(gpui::Role::MenuItem)
                                        .flex()
                                        .items_baseline()
                                        .justify_between()
                                        .gap(rems(1.5))
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .text_sm()
                                        .text_color(rgb(if enabled {
                                            theme.foreground
                                        } else {
                                            theme.muted
                                        }))
                                        .child(div().whitespace_nowrap().child(title))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .whitespace_nowrap()
                                                .text_xs()
                                                .text_color(rgb(theme.muted))
                                                .child(shortcut),
                                        )
                                        .when(enabled, |row| {
                                            row.hover(move |row| row.bg(rgb(theme.raised)))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.save(save_as, window, cx);
                                                        cx.stop_propagation();
                                                    },
                                                ))
                                        })
                                },
                            ),
                        ),
                ),
        ))
    }

    fn tab_drag_scroll(&self, drag: TabDrag, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        let scroll = self.tab_scroll.clone();
        let position = self.tab_position;
        let vertical = position.is_vertical();
        canvas(
            move |_, window, _| {
                let bounds = scroll.bounds();
                let cursor = window.mouse_position();
                if !bounds.contains(&cursor) {
                    return;
                }
                let (leading, trailing, offset, maximum) = if vertical {
                    (
                        cursor.y - bounds.top(),
                        bounds.bottom() - cursor.y,
                        scroll.offset().y,
                        scroll.max_offset().y,
                    )
                } else {
                    (
                        cursor.x - bounds.left(),
                        bounds.right() - cursor.x,
                        scroll.offset().x,
                        scroll.max_offset().x,
                    )
                };
                let edge = BAR_HEIGHT.to_pixels(window.rem_size()) / 2.;
                let step = px(10.);
                let delta = if leading < edge && leading < trailing {
                    step
                } else if trailing < edge {
                    -step
                } else {
                    Pixels::ZERO
                };
                let next = (offset + delta).clamp(-maximum, Pixels::ZERO);
                if next == offset {
                    return;
                }
                let owner = owner.clone();
                window.on_next_frame(move |window, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if cx.has_active_drag()
                            && this.tab_position == position
                            && this.tab_drag.is_some_and(|state| state.id == drag.id)
                        {
                            this.tab_scroll.set_offset(if vertical {
                                point(Pixels::ZERO, next)
                            } else {
                                point(next, Pixels::ZERO)
                            });
                            let target =
                                this.tab_destination(drag.id, window.mouse_position(), window, cx);
                            this.tab_drag = Some(TabDrag { target, ..drag });
                            cx.notify();
                        }
                    });
                });
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }

    pub(super) fn reveal_selected_tab(&self) {
        self.tab_strip.cancel();
        self.tab_scroll.scroll_to_item(self.selected);
    }

    pub(super) fn reset_tab_scroll(&mut self) {
        self.tab_strip.cancel();
        self.tab_strip = Default::default();
        self.tab_scroll = ScrollHandle::new();
    }

    fn tab_destination(
        &self,
        id: EntityId,
        pointer: Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<usize> {
        let from = self.tabs.iter().position(|tab| tab.id() == id)?;
        let scroll = &self.tab_scroll;
        let bounds = scroll.bounds();
        if !bounds.contains(&pointer) {
            return None;
        }
        let point = pointer - bounds.origin - scroll.offset();
        // Insert at the slot boundary nearest to the pointer.
        let slot = if self.tab_position.is_vertical() {
            let step = BAR_HEIGHT.to_pixels(window.rem_size());
            (((point.y / step) + 0.5) as usize).min(self.tabs.len())
        } else {
            let mut start = px(0.);
            self.horizontal_tab_widths(window, cx)
                .into_iter()
                .take_while(|&width| {
                    let center = start + width / 2.;
                    start += width;
                    center < point.x
                })
                .count()
        };
        Some(slot - usize::from(slot > from))
    }

    fn move_tab(&mut self, id: EntityId, to: usize) {
        let Some(from) = self.tabs.iter().position(|tab| tab.id() == id) else {
            return;
        };
        let active = self.active().id();
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.selected = self.tabs.iter().position(|tab| tab.id() == active).unwrap();
    }

    pub(super) fn fit_tab_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) {
        let rem = window.rem_size();
        let width = (0..self.tabs.len())
            .map(|index| self.tab_content_width(index, window, cx))
            .max()
            .unwrap_or_default();
        self.tab_sidebar_width = (width.as_f32().ceil() / rem.as_f32()).max(MIN_TAB_SIDEBAR_WIDTH);
        cx.notify();
    }
}
