use std::path::Path;

use gpui::{
    AnimationExt, Context, DragMoveEvent, EntityId, Pixels, Point, Rems, Render, ScrollEvent,
    SharedString, SpringAnimation, SpringConfig, TextRun, Window, anchored, canvas, deferred, div,
    point, prelude::*, px, rems, rgb,
};
use mden_core::Document;

use crate::{
    dimensions::{BAR_HEIGHT, RULE_WIDTH},
    i18n::{I18n, Message},
    icons::{Icon, attach_tooltip},
    scrollbar::{Axis, ScrollTarget, scrollbar},
    theme::{INTERFACE_FONT, Palette},
};

use super::{Close, TabPosition, Workspace};

const TAB_WIDTH: Rems = rems(9.75);
const LABEL_SIZE: Rems = rems(0.875);
const LABEL_LEFT: Rems = rems(0.75);
const LABEL_RIGHT: Rems = rems(0.25);
const DIRTY_SIZE: Rems = rems(0.375);
const DIRTY_GAP: Rems = rems(0.5);
const OUTLINE_BUTTON_WIDTH: Rems = rems(10.);
pub(super) const DEFAULT_TAB_SIDEBAR_WIDTH: f32 = 12.5;
pub(super) const MIN_TAB_SIDEBAR_WIDTH: f32 = 5.;
pub(super) const MAX_TAB_SIDEBAR_FRACTION: f32 = 0.65;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TabArrows {
    overflow: bool,
    left: bool,
    right: bool,
}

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

struct TabPreview {
    title: SharedString,
    dirty: bool,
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
            .child(tab_label(self.title.clone(), self.dirty, self.theme))
    }
}

fn tab_label(title: SharedString, dirty: bool, theme: Palette) -> gpui::Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .items_center()
        .gap(DIRTY_GAP)
        .pl(LABEL_LEFT)
        .pr(LABEL_RIGHT)
        .child(div().min_w_0().truncate().child(title))
        .when(dirty, |label| {
            label.child(
                div()
                    .size(DIRTY_SIZE)
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(rgb(theme.accent)),
            )
        })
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
    pub(super) fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let vertical = self.tab_position.is_vertical();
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
                                .clamp(-scroll.max_offset().x, Pixels::ZERO);
                            scroll.set_offset(point(offset, Pixels::ZERO));
                            cx.notify();
                        }
                    },
                ))
            })
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                    let id = event.drag(cx).0;
                    let target = this.tab_destination(id, event.event.position, window);
                    this.tab_drag = Some(TabDrag { id, target });
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|this, drag: &DraggedTab, window, cx| {
                this.tab_drag = None;
                if let Some(target) = this.tab_destination(drag.0, window.mouse_position(), window)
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
        let stride = if vertical { BAR_HEIGHT } else { TAB_WIDTH };
        for index in 0..self.tabs.len() {
            let id = self.tabs[index].id();
            let document = self.tabs[index].editor.read(cx).document();
            let dirty = document.is_dirty();
            let active = index == self.selected;
            let title = tab_title(document, self.tabs[index].welcome, &i18n);
            let tooltip = document.path().map_or_else(
                || title.clone(),
                |path| {
                    std::path::absolute(path)
                        .unwrap_or_else(|_| path.to_owned())
                        .to_string_lossy()
                        .into_owned()
                        .into()
                },
            );
            let owner = cx.weak_entity();
            let label = attach_tooltip(
                tab_label(title.clone(), dirty, theme)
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
                            dirty,
                            width: preview
                                .unwrap_or_else(|| TAB_WIDTH.to_pixels(window.rem_size())),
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
                            this.request_close(Close::Tab(id), window, cx);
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
                            this.request_close(Close::Tab(id), window, cx);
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
                    .h(BAR_HEIGHT)
                    .when(vertical, |slot| slot.w_full())
                    .when(!vertical, |slot| slot.w(TAB_WIDTH))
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
        let new_tab = Icon::Plus
            .bar_button(
                "new-tab",
                (i18n.text(Message::NewTab), "Ctrl+N"),
                false,
                false,
                theme,
            )
            .on_click(|_, window, cx| window.dispatch_action(Box::new(super::NewTab), cx));
        let new_tab = if vertical {
            Some(new_tab)
        } else {
            tabs = tabs.child(new_tab);
            None
        };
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
            ))
            .when_some(drag, |viewport, drag| {
                viewport.child(self.tab_drag_scroll(drag, cx))
            });
        let bar = div()
            .flex()
            .flex_shrink_0()
            .text_size(LABEL_SIZE)
            .border_color(rgb(theme.border))
            .bg(rgb(theme.surface));
        let outline = (!self.active().welcome).then(|| {
            Icon::ListTree
                .bar_button(
                    "toggle-outline",
                    i18n.text(Message::Outline),
                    !vertical,
                    self.outline_open,
                    theme,
                )
                .when(!vertical, |button| button.w(OUTLINE_BUTTON_WIDTH))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_outline(cx)))
        });
        if vertical {
            return bar
                .flex_col()
                .w(rems(self.tab_sidebar_width))
                .max_w(gpui::relative(MAX_TAB_SIDEBAR_FRACTION))
                .h_full()
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .h(BAR_HEIGHT)
                        .items_center()
                        .justify_end()
                        .border_b(RULE_WIDTH)
                        .border_color(rgb(theme.border))
                        .children(outline)
                        .children(new_tab),
                )
                .child(viewport);
        }
        let arrows = self.tab_arrows.clone();
        let controls = arrows.get();
        let scroll = self.tab_scroll.clone();
        let count = self.tabs.len();
        let reveal = self.selected_tab_scroll_item();
        let outline_width = if outline.is_some() {
            OUTLINE_BUTTON_WIDTH
        } else {
            rems(0.)
        };
        bar.relative()
            .h(BAR_HEIGHT)
            .items_center()
            .w_full()
            .when(self.tab_position == TabPosition::Top, |bar| {
                bar.border_b(RULE_WIDTH)
            })
            .when(self.tab_position == TabPosition::Bottom, |bar| {
                bar.border_t(RULE_WIDTH)
            })
            .when(controls.overflow, |row| {
                row.child(div().w(BAR_HEIGHT).h_full().flex_shrink_0().when(
                    controls.left,
                    |slot| {
                        slot.child(
                            Icon::ChevronLeft
                                .bar_button(
                                    "tabs-left",
                                    i18n.text(Message::ScrollTabsLeft),
                                    false,
                                    false,
                                    theme,
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.scroll_tabs(1., window, cx)
                                })),
                        )
                    },
                ))
            })
            .child(viewport.h_full())
            .when(controls.overflow, |row| {
                row.child(div().w(BAR_HEIGHT).h_full().flex_shrink_0().when(
                    controls.right,
                    |slot| {
                        slot.child(
                            Icon::ChevronRight
                                .bar_button(
                                    "tabs-right",
                                    i18n.text(Message::ScrollTabsRight),
                                    false,
                                    false,
                                    theme,
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.scroll_tabs(-1., window, cx)
                                })),
                        )
                    },
                ))
            })
            .children(outline)
            .child(
                canvas(
                    move |bounds, window, _| {
                        let rem = window.rem_size();
                        // Compare against the bar without arrow slots, to keep the threshold stable.
                        let overflow = (TAB_WIDTH * count as f32 + BAR_HEIGHT + outline_width)
                            .to_pixels(rem)
                            > bounds.size.width;
                        let offset = -scroll.offset().x;
                        let controls = TabArrows {
                            overflow,
                            left: offset > px(0.5),
                            right: scroll.max_offset().x - offset > px(0.5),
                        };
                        let previous = arrows.replace(controls);
                        if previous.overflow != controls.overflow {
                            scroll.scroll_to_item(reveal);
                        }
                        if previous != controls {
                            window.request_animation_frame();
                        }
                    },
                    |_, (), _, _| {},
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
                        .w(rems(13.))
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
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .text_sm()
                                        .text_color(rgb(if enabled {
                                            theme.foreground
                                        } else {
                                            theme.muted
                                        }))
                                        .child(title)
                                        .child(
                                            div()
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
                                this.tab_destination(drag.id, window.mouse_position(), window);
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

    fn selected_tab_scroll_item(&self) -> usize {
        let is_last_horizontal =
            !self.tab_position.is_vertical() && self.selected + 1 == self.tabs.len();
        self.selected + usize::from(is_last_horizontal)
    }

    pub(super) fn reveal_selected_tab(&self) {
        self.tab_scroll
            .scroll_to_item(self.selected_tab_scroll_item());
    }

    fn scroll_tabs(&self, direction: f32, window: &Window, cx: &mut Context<Self>) {
        let scroll = &self.tab_scroll;
        let offset = scroll.offset().x + TAB_WIDTH.to_pixels(window.rem_size()) * direction;
        scroll.set_offset(point(
            offset.clamp(-scroll.max_offset().x, Pixels::ZERO),
            Pixels::ZERO,
        ));
        cx.notify();
    }

    fn tab_destination(
        &self,
        id: EntityId,
        pointer: Point<Pixels>,
        window: &Window,
    ) -> Option<usize> {
        let from = self.tabs.iter().position(|tab| tab.id() == id)?;
        let scroll = &self.tab_scroll;
        let bounds = scroll.bounds();
        if !bounds.contains(&pointer) {
            return None;
        }
        let point = pointer - bounds.origin - scroll.offset();
        let (position, step) = if self.tab_position.is_vertical() {
            (point.y, BAR_HEIGHT)
        } else {
            (point.x, TAB_WIDTH)
        };
        let slot =
            (((position / step.to_pixels(window.rem_size())) + 0.5) as usize).min(self.tabs.len());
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
        let i18n = I18n::get(cx);
        let font = gpui::font(INTERFACE_FONT);
        let width = self
            .tabs
            .iter()
            .map(|tab| {
                let document = tab.editor.read(cx).document();
                let title = tab_title(document, tab.welcome, &i18n);
                let run = TextRun {
                    len: title.len(),
                    font: font.clone(),
                    color: Default::default(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let text =
                    window
                        .text_system()
                        .shape_line(title, LABEL_SIZE.to_pixels(rem), &[run], None);
                let dirty = if document.is_dirty() {
                    DIRTY_SIZE + DIRTY_GAP
                } else {
                    rems(0.)
                };
                text.width + (LABEL_LEFT + LABEL_RIGHT + dirty + BAR_HEIGHT).to_pixels(rem)
            })
            .max()
            .unwrap_or_default();
        self.tab_sidebar_width = (width.as_f32().ceil() / rem.as_f32()).max(MIN_TAB_SIDEBAR_WIDTH);
        cx.notify();
    }
}
