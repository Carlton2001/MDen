use std::{cell::Cell, rc::Rc};

use gpui::{
    Bounds, Context, DispatchPhase, Focusable, HitboxBehavior, KeyDownEvent, Pixels, ScrollEvent,
    Window, anchored, canvas, deferred, div, prelude::*, px, rems, rgb,
};

use crate::{
    dimensions::{BAR_HEIGHT, RULE_WIDTH},
    i18n::{FluentArgs, I18n, Message},
    icons::Icon,
    scrollbar::Axis,
    source::markdown::{Inline, Markdown, TABLE_GRID_SIZE},
};

use super::{Workspace, bar_separator};

const GRIP_WIDTH: gpui::Rems = rems(BAR_HEIGHT.0 / 2.);

/// Tools preceded by a separator, which the toolbar lays out as its own item.
const GROUP_STARTS: [&str; 4] = ["bold", "inline-code", "bullets", "link"];

const TOOLS: &[(&str, Message, Icon, Markdown)] = &[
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

impl Workspace {
    pub(super) fn source_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .size_full()
                    .when(
                        self.markdown_toolbar && self.toolbar_position[1] == 0.,
                        |pane| pane.pt(BAR_HEIGHT),
                    )
                    .child(self.active().editor.clone()),
            )
            .when(self.markdown_toolbar, |panel| {
                panel.child(self.floating_toolbar(cx))
            })
    }

    fn floating_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let [x, y] = self.toolbar_position;
        let docked = y == 0.;
        let theme = self.palette();
        // Split the space left over after layout on each axis.
        let spacer = |fraction| {
            let mut element = div().size_0();
            element.style().flex_grow = Some(fraction);
            element
        };
        let bar = Rc::new(Cell::new(Bounds::default()));
        let owner = cx.weak_entity();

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
                    .when(docked, |row| {
                        row.bg(rgb(theme.surface))
                            .border_b(RULE_WIDTH)
                            .border_color(rgb(theme.border))
                    })
                    .child(spacer(x))
                    .child(self.markdown_toolbar(bar.clone(), docked, cx))
                    .child(spacer(1. - x)),
            )
            .child(spacer(1. - y))
            .child(
                canvas(
                    |_, _, _| (),
                    move |pane, (), window, _| {
                        let travel = pane.size - bar.get().size;
                        let dock_tolerance = rems(0.25).to_pixels(window.rem_size());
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
                            let mut offset = event.position - pane.origin - grab;
                            // Allow slight vertical movement while sliding along the dock.
                            if docked && offset.y <= dock_tolerance {
                                offset.y = px(0.);
                            }
                            mover.update(cx, |this, cx| {
                                if !event.dragging() {
                                    this.toolbar_grab = None;
                                    return;
                                }
                                for (value, (distance, available)) in this
                                    .toolbar_position
                                    .iter_mut()
                                    .zip([(offset.x, travel.width), (offset.y, travel.height)])
                                {
                                    if available > px(0.) {
                                        *value = (distance / available).clamp(0., 1.);
                                    }
                                }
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
        docked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.palette();
        let strip = self.markdown_toolbar_strip.clone();
        let arrows = strip.arrows();
        let scroll = self.markdown_toolbar_scroll.clone();
        let i18n = I18n::get(cx);
        let scroll_button = |icon: Icon, id, label, direction, enabled| {
            let strip = strip.clone();
            let scroll = scroll.clone();
            icon.bar_button_with_enabled(id, label, false, false, theme, enabled)
                .max_w(gpui::relative(0.2))
                .when(enabled, |button| {
                    button.on_click(move |_, window, cx| {
                        let step = BAR_HEIGHT
                            .to_pixels(window.rem_size())
                            .min(scroll.bounds().size.width);
                        strip.scroll_by(&scroll, Axis::Horizontal, step * direction, window, cx);
                    })
                })
        };
        let handle_bounds = bounds.clone();
        let wheel_strip = strip.clone();
        let wheel_scroll = scroll.clone();
        div()
            .id("markdown-toolbar")
            .relative()
            .flex()
            .flex_shrink_0()
            .w(rems(
                // Include the grip, table button and room for fractional display scaling.
                GRIP_WIDTH.0
                    + BAR_HEIGHT.0 * (TOOLS.len() + 1) as f32
                    + GROUP_STARTS.len() as f32 * (RULE_WIDTH.0 + 0.375)
                    + 0.25,
            ))
            .max_w_full()
            .min_w_0()
            .h_full()
            .occlude()
            .when(!docked, |bar| {
                bar.rounded_md()
                    .shadow_md()
                    .border_b(RULE_WIDTH)
                    .border_color(rgb(theme.border))
            })
            .bg(rgb(theme.surface))
            .child(
                Icon::GripVertical
                    .bar_button(
                        "move-toolbar",
                        i18n.text(Message::MoveToolbar),
                        false,
                        false,
                        theme,
                    )
                    .w(GRIP_WIDTH)
                    .opacity(0.5)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            this.dismiss_table_grid(window, cx);
                            this.toolbar_grab = Some(event.position - handle_bounds.get().origin);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .when(arrows.overflow, |bar| {
                bar.child(scroll_button(
                    Icon::ChevronLeft,
                    "markdown-tools-left",
                    i18n.text(Message::ScrollToolbarLeft),
                    1.,
                    arrows.back,
                ))
            })
            .child(
                div()
                    .id("markdown-tools")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_x_scroll()
                    .track_scroll(&self.markdown_toolbar_scroll)
                    .items_center()
                    // Auto margins center the tools and collapse to zero when they overflow.
                    .children(TOOLS.iter().flat_map(|&(id, label, icon, action)| {
                        let shortcut = match action {
                            Markdown::Inline(Inline::Bold) => Some("Ctrl+B"),
                            Markdown::Inline(Inline::Italic) => Some("Ctrl+I"),
                            Markdown::Inline(Inline::Code) => Some("Ctrl+E"),
                            Markdown::Inline(Inline::Link) => Some("Ctrl+K"),
                            _ => None,
                        };
                        let button = icon
                            .bar_button(id, (i18n.text(label), shortcut), false, false, theme)
                            .when(id == TOOLS[0].0, |button| button.ml_auto())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.apply_markdown(action, window, cx);
                            }));
                        [
                            GROUP_STARTS
                                .contains(&id)
                                .then(|| bar_separator(theme).into_any_element()),
                            Some(button.into_any_element()),
                        ]
                        .into_iter()
                        .flatten()
                    }))
                    .child(self.table_grid_button(cx)),
            )
            .when(arrows.overflow, |bar| {
                bar.child(scroll_button(
                    Icon::ChevronRight,
                    "markdown-tools-right",
                    i18n.text(Message::ScrollToolbarRight),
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
                            Axis::Horizontal,
                            area.size.width - GRIP_WIDTH.to_pixels(window.rem_size()),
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
                                || wheel_scroll.max_offset().x <= px(0.5)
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
                                        Axis::Horizontal,
                                        amount,
                                        window,
                                    );
                                } else {
                                    wheel_strip.scroll_by(
                                        &wheel_scroll,
                                        Axis::Horizontal,
                                        amount,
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

    fn table_grid_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.table_grid.is_some();
        div()
            .relative()
            .flex_shrink_0()
            .mr_auto()
            .h_full()
            .child(
                Icon::Grid
                    .bar_button(
                        "table-grid",
                        I18n::get(cx).text(Message::InsertTable),
                        false,
                        open,
                        self.palette(),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.table_grid.is_some() {
                            this.dismiss_table_grid(window, cx);
                        } else {
                            this.table_grid = Some((1, 1));
                            window.focus(&this.table_grid_focus, cx);
                            cx.notify();
                        }
                    })),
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
                    .child(
                        div()
                            .absolute()
                            .top(gpui::relative(1.))
                            .mt(rems(0.125))
                            .left_0()
                            .child(deferred(anchored().snap_to_window().child(
                                self.table_grid_popup(columns, rows, trigger_bounds, cx),
                            ))),
                    )
            })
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

    pub(super) fn dismiss_table_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table_grid.take().is_some() {
            let focus = self.active().editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    fn apply_markdown(&mut self, action: Markdown, window: &mut Window, cx: &mut Context<Self>) {
        self.table_grid = None;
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
}
