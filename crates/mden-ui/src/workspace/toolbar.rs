use std::{cell::Cell, rc::Rc};

use gpui::{
    Anchor, App, Bounds, Context, DispatchPhase, Focusable, HitboxBehavior, KeyDownEvent, Pixels,
    Point, ScrollEvent, Size, Window, anchored, canvas, deferred, div, point, prelude::*, px, rems,
    rgb, size,
};
use serde::{Deserialize, Serialize};

use crate::{
    dimensions::{BAR_HEIGHT, RULE_WIDTH},
    i18n::{FluentArgs, I18n, Message},
    icons::Icon,
    menu::{self, MenuItem},
    scrollbar::Axis,
    source::markdown::{Inline, Markdown, TABLE_GRID_SIZE},
    theme::Palette,
};

use super::{Workspace, bar_separator};

const GRIP_WIDTH: gpui::Rems = rems(BAR_HEIGHT.0 / 2.);

/// Tools preceded by a separator, which the toolbar lays out as its own item.
const GROUP_STARTS: [&str; 3] = ["code-block", "bullets", "link"];

const TOOLS: &[(&str, Message, Icon, Markdown)] = &[
    (
        "bold",
        Message::Bold,
        Icon::Bold,
        Markdown::Inline(Inline::Bold),
    ),
    (
        "italic",
        Message::Italic,
        Icon::Italic,
        Markdown::Inline(Inline::Italic),
    ),
    (
        "strikethrough",
        Message::Strikethrough,
        Icon::Strikethrough,
        Markdown::Inline(Inline::Strikethrough),
    ),
    (
        "inline-code",
        Message::InlineCode,
        Icon::Code,
        Markdown::Inline(Inline::Code),
    ),
    (
        "code-block",
        Message::CodeBlock,
        Icon::SquareCode,
        Markdown::CodeBlock,
    ),
    ("quote", Message::Quote, Icon::Quote, Markdown::Quote),
    (
        "heading-1",
        Message::Heading1,
        Icon::Heading1,
        Markdown::Heading(1),
    ),
    (
        "heading-2",
        Message::Heading2,
        Icon::Heading2,
        Markdown::Heading(2),
    ),
    (
        "heading-3",
        Message::Heading3,
        Icon::Heading3,
        Markdown::Heading(3),
    ),
    (
        "heading-4",
        Message::Heading4,
        Icon::Heading4,
        Markdown::Heading(4),
    ),
    (
        "heading-5",
        Message::Heading5,
        Icon::Heading5,
        Markdown::Heading(5),
    ),
    (
        "heading-6",
        Message::Heading6,
        Icon::Heading6,
        Markdown::Heading(6),
    ),
    (
        "bullets",
        Message::BulletedList,
        Icon::List,
        Markdown::Bullets,
    ),
    (
        "ordered-list",
        Message::NumberedList,
        Icon::ListOrdered,
        Markdown::NumberedList,
    ),
    ("tasks", Message::TaskList, Icon::ListTodo, Markdown::Tasks),
    (
        "link",
        Message::Link,
        Icon::Link,
        Markdown::Inline(Inline::Link),
    ),
    (
        "image",
        Message::Image,
        Icon::Image,
        Markdown::Inline(Inline::Image),
    ),
    ("rule", Message::HorizontalRule, Icon::Minus, Markdown::Rule),
];

/// Where the Markdown toolbar sits in the Source pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ToolbarDock {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
    Floating,
}

impl ToolbarDock {
    const EDGES: [Self; 4] = [Self::Top, Self::Bottom, Self::Left, Self::Right];

    fn vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// The pointer's distance to this edge of the pane.
    fn distance(self, pane: Size<Pixels>, pointer: Point<Pixels>) -> Pixels {
        match self {
            Self::Top => pointer.y,
            Self::Bottom => pane.height - pointer.y,
            Self::Left => pointer.x,
            Self::Right => pane.width - pointer.x,
            Self::Floating => Pixels::MAX,
        }
    }

    /// The position actually used for layout, pinned to the docked edge.
    fn pin(self, [x, y]: [f32; 2]) -> [f32; 2] {
        match self {
            Self::Top => [x, 0.],
            Self::Bottom => [x, 1.],
            Self::Left => [0., y],
            Self::Right => [1., y],
            Self::Floating => [x, y],
        }
    }
}

/// A toolbar drag in progress.
#[derive(Clone, Copy, Debug)]
pub(super) struct ToolbarGrab {
    /// The pointer's offset from the toolbar's origin.
    offset: Point<Pixels>,
    /// The pointer's last position, in window coordinates.
    pointer: Point<Pixels>,
}

/// Measurements used to move the toolbar within its pane.
#[derive(Clone, Copy)]
struct ToolbarMetrics {
    pane: Bounds<Pixels>,
    thickness: Pixels,
    length: Pixels,
    tolerance: Pixels,
}

/// The toolbar's natural length, including the grip, table and HTML buttons, the rule before the
/// HTML button and room for fractional display scaling.
fn toolbar_length() -> gpui::Rems {
    rems(
        GRIP_WIDTH.0
            + BAR_HEIGHT.0 * (TOOLS.len() + 2) as f32
            + (GROUP_STARTS.len() + 1) as f32 * (RULE_WIDTH.0 + 0.375)
            + 0.25,
    )
}

/// Move the toolbar to follow the pointer, docking it when the pointer comes within half a bar of
/// an edge and undocking it once the pointer leaves that zone by more than the tolerance.
fn drag_toolbar(
    dock: ToolbarDock,
    mut position: [f32; 2],
    mut grab: ToolbarGrab,
    pointer: Point<Pixels>,
    metrics: ToolbarMetrics,
) -> (ToolbarDock, [f32; 2], ToolbarGrab) {
    let ToolbarMetrics {
        pane,
        thickness,
        length,
        tolerance,
    } = metrics;
    let local = pointer - pane.origin;
    let previous = grab.pointer - pane.origin;
    let reach = thickness / 2.;
    let next = if dock == ToolbarDock::Floating {
        // Dock only when the pointer enters a zone, so a toolbar resting against an edge can
        // still be dragged along it while floating.
        ToolbarDock::EDGES
            .into_iter()
            .filter(|edge| {
                edge.distance(pane.size, local) <= reach
                    && edge.distance(pane.size, previous) > reach
            })
            .map(|edge| (edge, edge.distance(pane.size, local)))
            .reduce(|nearest, edge| if edge.1 < nearest.1 { edge } else { nearest })
            .map_or(ToolbarDock::Floating, |(edge, _)| edge)
    } else if dock.distance(pane.size, local) > reach + tolerance {
        ToolbarDock::Floating
    } else {
        dock
    };
    if next.vertical() != dock.vertical() {
        // The grip leads the toolbar in both orientations.
        grab.offset = point(grab.offset.y, grab.offset.x);
    }
    grab.pointer = pointer;
    let bar = if next.vertical() {
        size(thickness, length.min(pane.size.height))
    } else {
        size(length.min(pane.size.width), thickness)
    };
    let travel = pane.size - bar;
    let offset = local - grab.offset;
    for (value, (distance, available)) in position
        .iter_mut()
        .zip([(offset.x, travel.width), (offset.y, travel.height)])
    {
        if available > px(0.) {
            *value = (distance / available).clamp(0., 1.);
        }
    }
    (next, next.pin(position), grab)
}

/// Opens a toolbar popup away from the docked edge.
fn popup_placement(dock: ToolbarDock) -> (fn(gpui::Div) -> gpui::Div, Anchor) {
    match dock {
        ToolbarDock::Bottom => (
            |div| div.bottom(gpui::relative(1.)).mb(rems(0.125)).left_0(),
            Anchor::BottomLeft,
        ),
        ToolbarDock::Left => (
            |div| div.left(gpui::relative(1.)).ml(rems(0.125)).top_0(),
            Anchor::TopLeft,
        ),
        ToolbarDock::Right => (
            |div| div.right(gpui::relative(1.)).mr(rems(0.125)).top_0(),
            Anchor::TopRight,
        ),
        ToolbarDock::Top | ToolbarDock::Floating => (
            |div| div.top(gpui::relative(1.)).mt(rems(0.125)).left_0(),
            Anchor::TopLeft,
        ),
    }
}

fn toolbar_rule(theme: Palette, vertical: bool) -> gpui::Div {
    if vertical {
        div()
            .h(RULE_WIDTH)
            .w(rems(1.125))
            .my(rems(0.1875))
            .flex_shrink_0()
            .bg(rgb(theme.border))
    } else {
        bar_separator(theme)
    }
}

impl Workspace {
    /// The editor with the Markdown toolbar, in Source, Split's Code pane and Visual Editing.
    pub(super) fn source_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let dock = self.markdown_toolbar.then_some(self.toolbar_dock);
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .size_full()
                    .when(dock == Some(ToolbarDock::Top), |pane| pane.pt(BAR_HEIGHT))
                    .when(dock == Some(ToolbarDock::Bottom), |pane| {
                        pane.pb(BAR_HEIGHT)
                    })
                    .when(dock == Some(ToolbarDock::Left), |pane| pane.pl(BAR_HEIGHT))
                    .when(dock == Some(ToolbarDock::Right), |pane| pane.pr(BAR_HEIGHT))
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .child(self.active().editor.clone())
                            .children(self.find_bar(cx)),
                    ),
            )
            .when(self.markdown_toolbar, |panel| {
                panel.child(self.floating_toolbar(cx))
            })
    }

    fn floating_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let dock = self.toolbar_dock;
        let [x, y] = dock.pin(self.toolbar_position);
        let theme = self.palette();
        // Split the space left over after layout on each axis.
        let spacer = |fraction| {
            let mut element = div().size_0();
            element.style().flex_grow = Some(fraction);
            element
        };
        let bar = Rc::new(Cell::new(Bounds::default()));
        let owner = cx.weak_entity();
        let toolbar = self.markdown_toolbar(bar, dock, cx);
        let layout = if dock.vertical() {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .when(dock == ToolbarDock::Left, |column| {
                    column.left_0().border_r(RULE_WIDTH)
                })
                .when(dock == ToolbarDock::Right, |column| {
                    column.right_0().border_l(RULE_WIDTH)
                })
                .w(BAR_HEIGHT)
                .flex()
                .flex_col()
                .bg(rgb(theme.surface))
                .border_color(rgb(theme.border))
                .child(spacer(y))
                .child(toolbar)
                .child(spacer(1. - y))
        } else {
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .child(spacer(y))
                .child(
                    div()
                        .flex()
                        .w_full()
                        .h(BAR_HEIGHT)
                        .flex_shrink_0()
                        .when(dock != ToolbarDock::Floating, |row| {
                            row.bg(rgb(theme.surface)).border_color(rgb(theme.border))
                        })
                        .when(dock == ToolbarDock::Top, |row| row.border_b(RULE_WIDTH))
                        .when(dock == ToolbarDock::Bottom, |row| row.border_t(RULE_WIDTH))
                        .child(spacer(x))
                        .child(toolbar)
                        .child(spacer(1. - x)),
                )
                .child(spacer(1. - y))
        };

        div().absolute().inset_0().child(layout).child(
            canvas(
                |_, _, _| (),
                move |pane, (), window, _| {
                    let rem_size = window.rem_size();
                    let metrics = ToolbarMetrics {
                        pane,
                        thickness: BAR_HEIGHT.to_pixels(rem_size),
                        length: toolbar_length().to_pixels(rem_size),
                        tolerance: rems(0.25).to_pixels(rem_size),
                    };
                    let mover = owner.clone();
                    window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let Some(mover) = mover.upgrade() else {
                            return;
                        };
                        let Some(grab) = mover.read(cx).toolbar_grab else {
                            return;
                        };
                        mover.update(cx, |this, cx| {
                            if !event.dragging() {
                                this.toolbar_grab = None;
                                return;
                            }
                            let (dock, position, grab) = drag_toolbar(
                                this.toolbar_dock,
                                this.toolbar_position,
                                grab,
                                event.position,
                                metrics,
                            );
                            if dock.vertical() != this.toolbar_dock.vertical() {
                                this.markdown_toolbar_strip.cancel();
                                this.markdown_toolbar_scroll.set_offset(Point::default());
                            }
                            this.toolbar_dock = dock;
                            this.toolbar_position = position;
                            this.toolbar_grab = Some(grab);
                            cx.notify();
                        });
                        cx.stop_propagation();
                    });
                    window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture
                            && event.button == gpui::MouseButton::Left
                            && let Some(owner) = owner.upgrade()
                            && owner.read(cx).toolbar_grab.is_some()
                        {
                            owner.update(cx, |this, _| {
                                this.toolbar_grab = None;
                            });
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    pub(super) fn toggle_markdown_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toolbar_grab = None;
        self.markdown_toolbar = !self.markdown_toolbar;
        self.markdown_toolbar_strip.cancel();
        self.dismiss_table_grid(window, cx);
        cx.notify();
    }

    fn markdown_toolbar(
        &self,
        bounds: Rc<Cell<Bounds<Pixels>>>,
        dock: ToolbarDock,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.palette();
        let vertical = dock.vertical();
        let axis = if vertical {
            Axis::Vertical
        } else {
            Axis::Horizontal
        };
        // Bar buttons fill the bar's height; stack them at their usual size in a column.
        let orient = move |button: gpui::Stateful<gpui::Div>| {
            if vertical {
                button.w_full().h(BAR_HEIGHT)
            } else {
                button
            }
        };
        let strip = self.markdown_toolbar_strip.clone();
        let arrows = strip.arrows();
        let scroll = self.markdown_toolbar_scroll.clone();
        let i18n = I18n::get(cx);
        let enabled = self.markdown_tools_enabled(cx);
        let scroll_button = |icon: Icon, id, label, direction, enabled| {
            let strip = strip.clone();
            let scroll = scroll.clone();
            orient(icon.bar_button_with_enabled(id, label, false, false, theme, enabled))
                .when(vertical, |button| button.max_h(gpui::relative(0.2)))
                .when(!vertical, |button| button.max_w(gpui::relative(0.2)))
                .when(enabled, |button| {
                    button.on_click(move |_, window, cx| {
                        let step = BAR_HEIGHT
                            .to_pixels(window.rem_size())
                            .min(axis.along(Point::from(scroll.bounds().size)));
                        strip.scroll_by(&scroll, axis, step * direction, window, cx);
                    })
                })
        };
        let (back, forward) = if vertical {
            (
                (Icon::ChevronUp, Message::ScrollToolbarUp),
                (Icon::ChevronDown, Message::ScrollToolbarDown),
            )
        } else {
            (
                (Icon::ChevronLeft, Message::ScrollToolbarLeft),
                (Icon::ChevronRight, Message::ScrollToolbarRight),
            )
        };
        let handle_bounds = bounds.clone();
        let wheel_strip = strip.clone();
        let wheel_scroll = scroll.clone();
        let grip = if vertical {
            Icon::GripHorizontal
        } else {
            Icon::GripVertical
        }
        .bar_button(
            "move-toolbar",
            i18n.text(Message::MoveToolbar),
            false,
            false,
            theme,
        );
        div()
            .id("markdown-toolbar")
            .relative()
            .flex()
            .flex_shrink_0()
            .when(vertical, |bar| {
                bar.flex_col()
                    .h(toolbar_length())
                    .max_h_full()
                    .min_h_0()
                    .w_full()
            })
            .when(!vertical, |bar| {
                bar.w(toolbar_length()).max_w_full().min_w_0().h_full()
            })
            .occlude()
            .when(dock == ToolbarDock::Floating, |bar| {
                bar.rounded_md()
                    .shadow_md()
                    .border_b(RULE_WIDTH)
                    .border_color(rgb(theme.border))
            })
            .bg(rgb(theme.surface))
            .child(
                if vertical {
                    grip.w_full().h(GRIP_WIDTH)
                } else {
                    grip.w(GRIP_WIDTH)
                }
                .opacity(0.5)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        this.dismiss_table_grid(window, cx);
                        this.toolbar_grab = Some(ToolbarGrab {
                            offset: event.position - handle_bounds.get().origin,
                            pointer: event.position,
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
            )
            .when(arrows.overflow, |bar| {
                bar.child(scroll_button(
                    back.0,
                    "markdown-tools-left",
                    i18n.text(back.1),
                    1.,
                    arrows.back,
                ))
            })
            .child(
                div()
                    .id("markdown-tools")
                    .flex()
                    .flex_1()
                    .items_center()
                    .track_scroll(&self.markdown_toolbar_scroll)
                    .when(vertical, |tools| {
                        tools.flex_col().min_h_0().w_full().overflow_y_scroll()
                    })
                    .when(!vertical, |tools| {
                        tools.min_w_0().h_full().overflow_x_scroll()
                    })
                    // Auto margins center the tools and collapse to zero when they overflow.
                    .children(TOOLS.iter().flat_map(|&(id, label, icon, action)| {
                        let shortcut = match action {
                            Markdown::Inline(Inline::Bold) => Some("Ctrl+B"),
                            Markdown::Inline(Inline::Italic) => Some("Ctrl+I"),
                            Markdown::Inline(Inline::Code) => Some("Ctrl+E"),
                            Markdown::Inline(Inline::Link) => Some("Ctrl+K"),
                            _ => None,
                        };
                        let first = id == TOOLS[0].0;
                        let button = orient(icon.bar_button_with_enabled(
                            id,
                            (i18n.text(label), shortcut),
                            false,
                            false,
                            theme,
                            enabled,
                        ))
                        .when(first && vertical, |button| button.mt_auto())
                        .when(first && !vertical, |button| button.ml_auto())
                        .when(enabled, |button| {
                            button.on_click(cx.listener(move |this, _, window, cx| {
                                this.apply_markdown(action, window, cx);
                            }))
                        });
                        [
                            GROUP_STARTS
                                .contains(&id)
                                .then(|| toolbar_rule(theme, vertical).into_any_element()),
                            Some(button.into_any_element()),
                        ]
                        .into_iter()
                        .flatten()
                    }))
                    .child(self.table_grid_button(dock, cx))
                    .child(toolbar_rule(theme, vertical))
                    .child(self.html_menu_button(dock, cx)),
            )
            .when(arrows.overflow, |bar| {
                bar.child(scroll_button(
                    forward.0,
                    "markdown-tools-right",
                    i18n.text(forward.1),
                    -1.,
                    arrows.forward,
                ))
            })
            .child(
                canvas(
                    move |area, window, _| {
                        bounds.set(area);
                        if strip.measure(
                            &scroll,
                            axis,
                            axis.along(Point::from(area.size))
                                - GRIP_WIDTH.to_pixels(window.rem_size()),
                            window,
                        ) {
                            strip.cancel();
                        }
                        window.insert_hitbox(area, HitboxBehavior::Normal)
                    },
                    move |_, hitbox, window, _| {
                        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                            if phase != DispatchPhase::Bubble
                                || !hitbox.should_handle_scroll(window)
                                || axis.along(wheel_scroll.max_offset()) <= px(0.5)
                            {
                                return;
                            }
                            let delta = event.delta.pixel_delta(window.line_height());
                            let amount = if delta.x.abs() > delta.y.abs() {
                                delta.x
                            } else {
                                delta.y
                            };
                            if amount != Pixels::ZERO {
                                if event.delta.precise() {
                                    wheel_strip.scroll_directly(
                                        &wheel_scroll,
                                        axis,
                                        amount,
                                        window,
                                    );
                                } else {
                                    wheel_strip.scroll_by(&wheel_scroll, axis, amount, window, cx);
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

    fn table_grid_button(&self, dock: ToolbarDock, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.table_grid.is_some();
        let vertical = dock.vertical();
        let enabled = self.markdown_tools_enabled(cx);
        div()
            .relative()
            .flex_shrink_0()
            .when(vertical, |trigger| trigger.w_full().h(BAR_HEIGHT))
            .when(!vertical, |trigger| trigger.h_full())
            .child(
                Icon::Grid
                    .bar_button_with_enabled(
                        "table-grid",
                        I18n::get(cx).text(Message::InsertTable),
                        false,
                        open,
                        self.palette(),
                        enabled,
                    )
                    .when(vertical, |button| button.w_full())
                    .when(enabled, |button| {
                        button.on_click(cx.listener(|this, _, window, cx| {
                            if this.table_grid.is_some() {
                                this.dismiss_table_grid(window, cx);
                            } else {
                                this.table_grid = Some((1, 1));
                                window.focus(&this.table_grid_focus, cx);
                                cx.notify();
                            }
                        }))
                    }),
            )
            .when_some(self.table_grid, |trigger, (columns, rows)| {
                let trigger_bounds = Rc::new(Cell::new(Bounds::default()));
                let measure = trigger_bounds.clone();
                trigger
                    .child(
                        canvas(move |bounds, _, _| measure.set(bounds), |_, (), _, _| {})
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    )
                    .child({
                        let (place, anchor) = popup_placement(dock);
                        place(div().absolute()).child(deferred(
                            anchored()
                                .anchor(anchor)
                                .snap_to_window()
                                .child(self.table_grid_popup(columns, rows, trigger_bounds, cx)),
                        ))
                    })
            })
    }

    fn html_menu_button(&self, dock: ToolbarDock, cx: &mut Context<Self>) -> impl IntoElement {
        let vertical = dock.vertical();
        let enabled = self.markdown_tools_enabled(cx);
        let theme = self.palette();
        let trigger_bounds = Rc::new(Cell::new(Bounds::default()));
        let measure = trigger_bounds.clone();
        div()
            .relative()
            .flex_shrink_0()
            .when(vertical, |trigger| trigger.mb_auto().w_full().h(BAR_HEIGHT))
            .when(!vertical, |trigger| trigger.mr_auto().h_full())
            .child(
                canvas(move |bounds, _, _| measure.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .child(
                Icon::CodeXml
                    .bar_button_with_enabled(
                        "html-tags",
                        I18n::get(cx).text(Message::HtmlTags),
                        false,
                        self.html_menu,
                        theme,
                        enabled,
                    )
                    .when(vertical, |button| button.w_full())
                    .when(enabled, |button| {
                        button.on_click(cx.listener(|this, _, window, cx| {
                            let open = this.html_menu;
                            this.dismiss_table_grid(window, cx);
                            this.html_menu = !open;
                            cx.notify();
                        }))
                    }),
            )
            .when(self.html_menu, |trigger| {
                let (place, anchor) = popup_placement(dock);
                trigger.child(place(div().absolute()).children(self.html_menu(
                    anchor,
                    trigger_bounds,
                    cx,
                )))
            })
    }

    fn html_menu(
        &self,
        anchor: Anchor,
        trigger: Rc<Cell<Bounds<Pixels>>>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let i18n = I18n::get(cx);
        let item = |id: &'static str, icon, label, tag: &'static str, action| {
            let owner = cx.weak_entity();
            MenuItem::new(id, icon, i18n.text(label), move |window, cx| {
                let _ = owner.update(cx, |this, cx| this.apply_markdown(action, window, cx));
            })
            .shortcut(tag)
        };
        let owner = cx.weak_entity();
        menu::dropdown_menu(
            "html-tag-menu",
            anchor,
            vec![
                item(
                    "html-underline",
                    Icon::Underline,
                    Message::Underline,
                    "<ins>",
                    Markdown::Inline(Inline::Underline),
                ),
                item(
                    "html-highlight",
                    Icon::Highlighter,
                    Message::Highlight,
                    "<mark>",
                    Markdown::Inline(Inline::Highlight),
                ),
                item(
                    "html-subscript",
                    Icon::Subscript,
                    Message::Subscript,
                    "<sub>",
                    Markdown::Inline(Inline::Subscript),
                ),
                item(
                    "html-superscript",
                    Icon::Superscript,
                    Message::Superscript,
                    "<sup>",
                    Markdown::Inline(Inline::Superscript),
                ),
                item(
                    "html-keyboard",
                    Icon::Keyboard,
                    Message::KeyboardKey,
                    "<kbd>",
                    Markdown::Inline(Inline::Keyboard),
                ),
                item(
                    "html-line-break",
                    Icon::CornerDownLeft,
                    Message::LineBreak,
                    "<br>",
                    Markdown::LineBreak,
                )
                .separated(),
                item(
                    "html-anchor",
                    Icon::Anchor,
                    Message::Anchor,
                    "<a name>",
                    Markdown::Anchor,
                ),
                item(
                    "html-details",
                    Icon::ListCollapse,
                    Message::CollapsibleSection,
                    "<details>",
                    Markdown::Details,
                ),
            ],
            self.palette(),
            move |window, cx| {
                // A click on the trigger closes the menu through the trigger itself.
                if trigger.get().contains(&window.mouse_position()) {
                    return;
                }
                let _ = owner.update(cx, |this, cx| {
                    if std::mem::take(&mut this.html_menu) {
                        cx.notify();
                    }
                });
            },
        )
    }

    fn table_grid_popup(
        &self,
        columns: usize,
        rows: usize,
        trigger: Rc<Cell<Bounds<Pixels>>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let dimensions = FluentArgs::from_iter([("columns", columns), ("rows", rows)]);
        div()
            .id("table-grid-popup")
            .occlude()
            .track_focus(&self.table_grid_focus)
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(rgb(theme.surface))
            .border(RULE_WIDTH)
            .border_color(rgb(theme.border))
            .rounded_md()
            .shadow_md()
            .text_xs()
            .line_height(rems(1.))
            .on_mouse_down_out(cx.listener(
                move |this, event: &gpui::MouseDownEvent, window, cx| {
                    if !trigger.get().contains(&event.position) {
                        this.dismiss_table_grid(window, cx);
                    }
                },
            ))
            .on_key_down(cx.listener(Self::table_grid_key))
            .child(i18n.format(Message::TableDimensions, Some(&dimensions)))
            .child(
                div()
                    .text_color(rgb(theme.muted))
                    .child(i18n.text(Message::RowsIncludeHeader)),
            )
            .children((1..=TABLE_GRID_SIZE).map(|row| {
                div()
                    .flex()
                    .gap_1()
                    .children((1..=TABLE_GRID_SIZE).map(|column| {
                        let highlighted = column <= columns && row <= rows;
                        div()
                            .id(("table-grid-cell", (row - 1) * TABLE_GRID_SIZE + column))
                            .size(rems(0.9375))
                            .flex_shrink_0()
                            .rounded_sm()
                            .border(RULE_WIDTH)
                            .border_color(rgb(if highlighted {
                                theme.accent
                            } else {
                                theme.border
                            }))
                            .when(highlighted, |cell| cell.bg(rgb(theme.accent).opacity(0.25)))
                            .on_hover(cx.listener(move |this, hovered, _, cx| {
                                if *hovered && this.table_grid.is_some() {
                                    this.table_grid = Some((column, row));
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.apply_markdown(
                                    Markdown::Table {
                                        columns: column,
                                        rows: row,
                                    },
                                    window,
                                    cx,
                                );
                            }))
                    }))
            }))
    }

    fn table_grid_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((columns, rows)) = self.table_grid else {
            return;
        };
        match event.keystroke.key.as_str() {
            "escape" => self.dismiss_table_grid(window, cx),
            "enter" => self.apply_markdown(Markdown::Table { columns, rows }, window, cx),
            "left" => self.table_grid = Some((columns.saturating_sub(1).max(1), rows)),
            "right" => self.table_grid = Some(((columns + 1).min(TABLE_GRID_SIZE), rows)),
            "up" => self.table_grid = Some((columns, rows.saturating_sub(1).max(1))),
            "down" => self.table_grid = Some((columns, (rows + 1).min(TABLE_GRID_SIZE))),
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
        cx.notify();
    }

    /// Closes the table picker and the HTML tag menu.
    pub(super) fn dismiss_table_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let menu = std::mem::take(&mut self.html_menu);
        if self.table_grid.take().is_some() || menu {
            let focus = self.active().editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    /// Visual Editing applies the tools only to the block being edited.
    pub(super) fn markdown_tools_enabled(&self, cx: &App) -> bool {
        self.active()
            .editor
            .read(cx)
            .live()
            .is_none_or(|live| live.editing)
    }

    pub(super) fn apply_markdown(
        &mut self,
        action: Markdown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.table_grid = None;
        self.html_menu = false;
        self.active().editor.update(cx, |editor, cx| {
            editor.apply_markdown(action, window, cx);
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{
        AppContext, Keystroke, MouseButton, MouseMoveEvent, PlatformInput, WindowBounds,
        WindowOptions, point, px, size,
    };
    use mden_core::BlockKind;

    use super::*;
    use crate::{
        IconAssets, Themes,
        workspace::{Mode, tests::click_at},
    };

    const METRICS: ToolbarMetrics = ToolbarMetrics {
        pane: Bounds {
            origin: Point {
                x: px(100.),
                y: px(50.),
            },
            size: Size {
                width: px(800.),
                height: px(600.),
            },
        },
        thickness: px(36.),
        length: px(400.),
        tolerance: px(4.),
    };

    fn grab_at(x: f32, y: f32) -> ToolbarGrab {
        ToolbarGrab {
            offset: point(px(9.), px(18.)),
            pointer: point(px(100. + x), px(50. + y)),
        }
    }

    fn move_to(dock: ToolbarDock, grab: ToolbarGrab, x: f32, y: f32) -> (ToolbarDock, [f32; 2]) {
        let (dock, position, _) = drag_toolbar(
            dock,
            [0.5, 0.5],
            grab,
            point(px(100. + x), px(50. + y)),
            METRICS,
        );
        (dock, position)
    }

    #[test]
    fn the_toolbar_docks_at_the_edge_the_pointer_enters() {
        let grab = grab_at(400., 300.);
        assert_eq!(
            move_to(ToolbarDock::Floating, grab, 400., 10.).0,
            ToolbarDock::Top
        );
        assert_eq!(
            move_to(ToolbarDock::Floating, grab, 400., 590.),
            (ToolbarDock::Bottom, [391. / 400., 1.])
        );
        assert_eq!(
            move_to(ToolbarDock::Floating, grab, 5., 300.).0,
            ToolbarDock::Left
        );
        assert_eq!(
            move_to(ToolbarDock::Floating, grab, 795., 300.).0,
            ToolbarDock::Right
        );
        assert_eq!(
            move_to(ToolbarDock::Floating, grab, 400., 300.).0,
            ToolbarDock::Floating
        );
        // The nearest edge wins in a corner.
        assert_eq!(
            move_to(ToolbarDock::Floating, grab, 4., 12.).0,
            ToolbarDock::Left
        );
    }

    #[test]
    fn a_floating_toolbar_against_an_edge_stays_floating_until_the_pointer_enters_it() {
        let grab = grab_at(5., 300.);
        assert_eq!(
            move_to(ToolbarDock::Floating, grab, 6., 200.).0,
            ToolbarDock::Floating
        );
    }

    #[test]
    fn a_docked_toolbar_slides_along_its_edge_and_undocks_past_the_tolerance() {
        let grab = grab_at(400., 10.);
        assert_eq!(move_to(ToolbarDock::Top, grab, 0., 21.).0, ToolbarDock::Top);
        assert_eq!(
            move_to(ToolbarDock::Top, grab, 0., 23.).0,
            ToolbarDock::Floating
        );
        // Sliding into a corner keeps the current edge.
        assert_eq!(
            move_to(ToolbarDock::Top, grab, 2., 2.),
            (ToolbarDock::Top, [0., 0.])
        );
        let grab = grab_at(795., 300.);
        assert_eq!(
            move_to(ToolbarDock::Right, grab, 780., 300.).0,
            ToolbarDock::Right
        );
        assert_eq!(
            move_to(ToolbarDock::Right, grab, 770., 300.).0,
            ToolbarDock::Floating
        );
    }

    #[test]
    fn side_docks_turn_the_toolbar_and_its_grab_offset() {
        let (dock, position, grab) = drag_toolbar(
            ToolbarDock::Floating,
            [0.5, 0.5],
            grab_at(400., 300.),
            point(px(105.), px(200.)),
            METRICS,
        );
        assert_eq!(dock, ToolbarDock::Left);
        assert_eq!(grab.offset, point(px(18.), px(9.)));
        // The pointer sits 9 px into the 400 px column, which travels 200 px.
        assert_eq!(position, [0., (150. - 9.) / 200.]);
    }

    #[test]
    #[ignore = "requires a native display server"]
    fn table_grid_opens_from_the_toolbar_and_accepts_keyboard_and_mouse_input()
    -> Result<(), Box<dyn std::error::Error>> {
        let themes = Themes::load()?;
        let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
        let finished = outcome.clone();
        let app = gpui_platform::application().with_assets(IconAssets);
        app.run(move |cx| {
            // Wide enough for the picker to open beside the centered grid button without snapping.
            let bounds = WindowBounds::centered(None, size(px(1400.), px(600.)), cx);
            let Ok(handle) = cx.open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    ..WindowOptions::default()
                },
                move |window, cx| {
                    cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
                },
            ) else {
                *finished.borrow_mut() = Err("GPUI could not open the test window");
                cx.quit();
                return;
            };
            let _ = handle.update(cx, move |workspace, window, cx| {
                workspace.change_mode(Mode::Source, window, cx);
                let root = cx.entity();
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |window, cx| {
                        let scroll = &root.read(cx).markdown_toolbar_scroll;
                        let Some(trigger) = scroll.bounds_for_item(TOOLS.len() + GROUP_STARTS.len()) else {
                            *finished.borrow_mut() = Err("the grid button was not laid out");
                            cx.quit();
                            return;
                        };
                        let rem_size = window.rem_size();
                        click_at(
                            point(trigger.center().x, trigger.top() + px(2.)),
                            MouseButton::Left,
                            window,
                            cx,
                        );
                        if root.read(cx).table_grid != Some((1, 1)) {
                            *finished.borrow_mut() = Err("the grid button did not open the picker");
                            cx.quit();
                            return;
                        }
                        window.on_next_frame(move |window, _| {
                            window.on_next_frame(move |window, cx| {
                                *finished.borrow_mut() = (|| {
                                    for key in ["right", "down"] {
                                        window.dispatch_keystroke(
                                            Keystroke::parse(key).map_err(|_| "invalid test keystroke")?,
                                            cx,
                                        );
                                    }
                                    if root.read(cx).table_grid != Some((2, 2)) {
                                        return Err("the arrow keys did not change the table size");
                                    }
                                    let target = point(
                                        trigger.left() + rems(3.40625).to_pixels(rem_size),
                                        trigger.bottom() + rems(4.84375).to_pixels(rem_size),
                                    );
                                    window.dispatch_event(
                                        PlatformInput::MouseMove(MouseMoveEvent {
                                            position: target,
                                            ..Default::default()
                                        }),
                                        cx,
                                    );
                                    if root.read(cx).table_grid != Some((3, 2)) {
                                        return Err("hovering a grid cell did not change the table size");
                                    }
                                    click_at(target, MouseButton::Left, window, cx);
                                    let workspace = root.read(cx);
                                    let editor = workspace.active().editor.read(cx);
                                    let document = editor.document();
                                    if workspace.table_grid.is_some()
                                        || !editor.focus_handle(cx).is_focused(window)
                                        || document.rope() != "|   |   |   |\n| --- | --- | --- |\n|   |   |   |"
                                        || document.ast().blocks.first().map(|block| block.kind) != Some(BlockKind::Table)
                                        || editor.position() != (0, 2)
                                    {
                                        return Err("the picker did not insert the requested table and restore focus");
                                    }
                                    Ok(())
                                })();
                                cx.quit();
                            });
                        });
                    });
                });
            });
        });
        outcome.replace(Ok(())).map_err(Into::into)
    }

    #[test]
    #[ignore = "requires a native display server"]
    fn the_html_button_toggles_a_menu_of_tags() -> Result<(), Box<dyn std::error::Error>> {
        let themes = Themes::load()?;
        let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
        let finished = outcome.clone();
        let app = gpui_platform::application().with_assets(IconAssets);
        app.run(move |cx| {
            let bounds = WindowBounds::centered(None, size(px(1400.), px(600.)), cx);
            let Ok(handle) = cx.open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    ..WindowOptions::default()
                },
                move |window, cx| {
                    cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
                },
            ) else {
                *finished.borrow_mut() = Err("GPUI could not open the test window");
                cx.quit();
                return;
            };
            let _ = handle.update(cx, move |workspace, window, cx| {
                workspace.change_mode(Mode::Source, window, cx);
                let root = cx.entity();
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |window, cx| {
                        // The table button, then the rule before the HTML button.
                        let index = TOOLS.len() + GROUP_STARTS.len() + 2;
                        let Some(trigger) =
                            root.read(cx).markdown_toolbar_scroll.bounds_for_item(index)
                        else {
                            *finished.borrow_mut() = Err("the HTML button was not laid out");
                            cx.quit();
                            return;
                        };
                        click_at(trigger.center(), MouseButton::Left, window, cx);
                        if !root.read(cx).html_menu {
                            *finished.borrow_mut() = Err("the HTML button did not open its menu");
                            cx.quit();
                            return;
                        }
                        window.on_next_frame(move |window, _| {
                            window.on_next_frame(move |window, cx| {
                                *finished.borrow_mut() = (|| {
                                    if menu::probe::shown()
                                        != [
                                            "html-underline",
                                            "html-highlight",
                                            "html-subscript",
                                            "html-superscript",
                                            "html-keyboard",
                                            "html-line-break",
                                            "html-anchor",
                                            "html-details",
                                        ]
                                    {
                                        return Err("the menu did not list the HTML tags");
                                    }
                                    click_at(trigger.center(), MouseButton::Left, window, cx);
                                    if root.read(cx).html_menu {
                                        return Err("a second click did not close the menu");
                                    }
                                    Ok(())
                                })();
                                cx.quit();
                            });
                        });
                    });
                });
            });
        });
        outcome.replace(Ok(())).map_err(Into::into)
    }
}
