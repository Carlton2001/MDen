use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, ElementId, Entity, HitboxBehavior, ListState,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Rems,
    ScrollEvent, ScrollHandle, Window, canvas, fill, point, prelude::*, rems, rgb, size,
};

use crate::{source::SourceEditor, theme::Palette};

pub(crate) const TRACK_WIDTH: Rems = rems(0.75);
pub(crate) const LIST_ROW_HINT: Rems = rems(2.625);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    pub(crate) fn along(self, point: Point<Pixels>) -> Pixels {
        match self {
            Self::Horizontal => point.x,
            Self::Vertical => point.y,
        }
    }

    fn bounds(
        self,
        rail: Bounds<Pixels>,
        along: Pixels,
        length: Pixels,
        inset: Pixels,
        thickness: Pixels,
    ) -> Bounds<Pixels> {
        match self {
            Self::Horizontal => Bounds::new(
                point(rail.left() + along, rail.bottom() - inset - thickness),
                size(length, thickness),
            ),
            Self::Vertical => Bounds::new(
                point(rail.right() - inset - thickness, rail.top() + along),
                size(thickness, length),
            ),
        }
    }
}

type ScrollChanged = Rc<dyn Fn(&mut App)>;

#[derive(Clone)]
pub(crate) enum ScrollTarget {
    Handle(ScrollHandle),
    List(ListState, Option<ScrollChanged>),
    Source(Entity<SourceEditor>),
}

impl ScrollTarget {
    fn position(&self, axis: Axis, cx: &App) -> (Pixels, Pixels) {
        match self {
            Self::Handle(handle) => (
                axis.along(handle.max_offset()).abs(),
                -axis.along(handle.offset()),
            ),
            Self::List(list, _) => (
                list.max_offset_for_scrollbar().y,
                -list.scroll_px_offset_for_scrollbar().y,
            ),
            Self::Source(editor) => editor.read(cx).scrollbar_position(),
        }
    }

    fn set_position(
        &self,
        axis: Axis,
        offset: Pixels,
        state: &State,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (max, current) = self.position(axis, cx);
        let offset = offset.clamp(Pixels::ZERO, max);
        if offset == current {
            return;
        }
        match self {
            Self::Handle(handle) => {
                let mut point = handle.offset();
                match axis {
                    Axis::Horizontal => point.x = -offset,
                    Axis::Vertical => point.y = -offset,
                }
                handle.set_offset(point);
            }
            Self::List(list, changed) => {
                if offset == max && max > Pixels::ZERO {
                    list.scroll_to_end();
                } else {
                    list.set_offset_from_scrollbar(point(Pixels::ZERO, -offset));
                }
                state.list_changed.set(changed.is_some());
            }
            Self::Source(editor) => {
                editor.update(cx, |editor, cx| editor.scroll_source(offset, cx))
            }
        }
        window.refresh();
    }
}

#[derive(Clone, Copy)]
struct Thumb {
    length: Pixels,
    travel: Pixels,
    max: Pixels,
}

impl Thumb {
    fn new(track: Pixels, max: Pixels, rem_size: Pixels) -> Self {
        let length = (track * (track / (track + max)))
            .clamp(Pixels::ZERO, track)
            .max(rems(2.5).to_pixels(rem_size).min(track * 0.75));
        Self {
            length,
            travel: track - length,
            max,
        }
    }

    fn start(self, offset: Pixels) -> Pixels {
        self.travel * (offset / self.max).clamp(0., 1.)
    }

    fn offset(self, start: Pixels) -> Pixels {
        self.max * (start / self.travel).clamp(0., 1.)
    }
}

struct Drag {
    grab: Pixels,
    list: Option<ListState>,
}

impl Drop for Drag {
    fn drop(&mut self) {
        if let Some(list) = &self.list {
            list.scrollbar_drag_ended();
        }
    }
}

#[derive(Default)]
struct State {
    drag: RefCell<Option<Drag>>,
    hover: Cell<bool>,
    transition: Cell<Option<(Instant, f32)>>,
    list_changed: Cell<bool>,
    list_dimensions: Cell<Option<(Pixels, Pixels)>>,
}

impl State {
    fn progress(&self) -> f32 {
        let target = if self.hover.get() { 1. } else { 0. };
        self.transition.get().map_or(target, |(start, from)| {
            let t = (start.elapsed().as_secs_f32() / 0.14).min(1.);
            from + (target - from) * (1. - (1. - t).powi(3))
        })
    }

    fn hover(&self, hovered: bool, window: &mut Window) {
        if self.hover.get() != hovered {
            self.transition.set(Some((Instant::now(), self.progress())));
            self.hover.set(hovered);
            window.refresh();
        }
    }
}

#[derive(IntoElement)]
pub(crate) struct Scrollbar {
    id: ElementId,
    axis: Axis,
    target: ScrollTarget,
    theme: Palette,
}

pub(crate) fn scrollbar(
    id: impl Into<ElementId>,
    axis: Axis,
    target: ScrollTarget,
    theme: Palette,
) -> Scrollbar {
    Scrollbar {
        id: id.into(),
        axis,
        target,
        theme,
    }
}

impl RenderOnce for Scrollbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window
            .use_keyed_state(self.id, cx, |_, _| Rc::new(State::default()))
            .read(cx)
            .clone();
        let Scrollbar {
            axis,
            target,
            theme,
            ..
        } = self;
        let measure = target.clone();
        let prepaint = state.clone();
        canvas(
            move |bounds, window, cx| {
                let (max, offset) = measure.position(axis, cx);
                let length = axis.along(point(bounds.size.width, bounds.size.height));
                let rem_size = window.rem_size();
                if max <= rems(0.03125).to_pixels(rem_size) || length <= Pixels::ZERO {
                    prepaint.drag.borrow_mut().take();
                    prepaint.hover.set(false);
                    prepaint.transition.set(None);
                    return None;
                }
                let rail = axis.bounds(
                    bounds,
                    Pixels::ZERO,
                    length,
                    Pixels::ZERO,
                    TRACK_WIDTH.to_pixels(rem_size),
                );
                let thumb = Thumb::new(length, max, rem_size);
                let start = thumb.start(offset);
                let rail_hit = window.insert_hitbox(rail, HitboxBehavior::BlockMouse);
                Some((rail_hit, thumb, start))
            },
            move |_, layout, window, cx| {
                let rem_size = window.rem_size();
                if let ScrollTarget::List(list, _) = &target {
                    let dimensions = (list.viewport_bounds().size.width, rem_size);
                    if state.list_dimensions.replace(Some(dimensions)) != Some(dimensions) {
                        // GPUI invalidates all height hints when the list is first laid out
                        // or changes width. Restore estimates for the unmeasured items.
                        let list = list.clone();
                        let owner = window.current_view();
                        window.on_next_frame(move |_, cx| {
                            list.with_uniform_item_height(LIST_ROW_HINT.to_pixels(rem_size));
                            cx.notify(owner);
                        });
                    }
                }
                if state.list_changed.replace(false)
                    && let ScrollTarget::List(_, Some(changed)) = &target
                {
                    // The list has now measured the item we jumped to. The Reader can
                    // use that height when mapping its anchor back to the source.
                    let changed = changed.clone();
                    cx.defer(move |cx| changed(cx));
                }
                let Some((rail, thumb, start)) = layout else {
                    return;
                };
                let dragging = state.drag.borrow().is_some();
                let progress = if dragging || (cx.reduce_motion() && state.hover.get()) {
                    1.
                } else if cx.reduce_motion() {
                    0.
                } else {
                    state.progress()
                };
                if !cx.reduce_motion()
                    && state
                        .transition
                        .get()
                        .is_some_and(|(start, _)| start.elapsed().as_millis() < 140)
                {
                    window.request_animation_frame();
                }
                window.set_cursor_style(CursorStyle::Arrow, &rail);
                if dragging {
                    window.set_window_cursor_style(CursorStyle::Arrow);
                }
                window.paint_quad(fill(
                    rail.bounds,
                    rgb(theme.surface).opacity(0.85 * progress),
                ));
                let inset = rems(0.125).to_pixels(rem_size).min(thumb.length / 4.);
                let grip = axis.bounds(
                    rail.bounds,
                    start + inset,
                    thumb.length - inset * 2.,
                    rems(0.1875 - progress * 0.125).to_pixels(rem_size),
                    rems(0.3125 + progress * 0.25).to_pixels(rem_size),
                );
                let color = if dragging {
                    rgb(theme.accent)
                } else {
                    rgb(theme.muted)
                        .opacity(0.62)
                        .blend(rgb(theme.foreground).opacity(progress * 0.75))
                };
                window.paint_quad(fill(grip, color).corner_radii(rems(0.3125).to_pixels(rem_size)));
                let origin = axis.along(rail.bounds.origin);
                let mouse = state.clone();
                let target_move = target.clone();
                let rail_move = rail.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    mouse.hover(rail_move.is_hovered(window), window);
                    let grab = mouse.drag.borrow().as_ref().map(|drag| drag.grab);
                    if let Some(grab) = grab {
                        if event.dragging() {
                            target_move.set_position(
                                axis,
                                thumb.offset(axis.along(event.position) - origin - grab),
                                &mouse,
                                window,
                                cx,
                            );
                            cx.stop_propagation();
                        } else {
                            mouse.drag.borrow_mut().take();
                            window.refresh();
                        }
                    }
                });

                let exit = state.clone();
                window.on_mouse_event(move |_: &MouseExitEvent, phase, window, _| {
                    if phase == DispatchPhase::Capture {
                        exit.hover(false, window);
                    }
                });

                let release = state.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && event.button == MouseButton::Left
                        && release.drag.borrow_mut().take().is_some()
                    {
                        window.refresh();
                        cx.stop_propagation();
                    }
                });

                let wheel = target.clone();
                let wheel_state = state.clone();
                let wheel_rail = rail.clone();
                let step = window.line_height();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && wheel_rail.should_handle_scroll(window) {
                        let delta = event.delta.pixel_delta(step);
                        let delta = if axis == Axis::Horizontal && delta.x != Pixels::ZERO {
                            delta.x
                        } else {
                            delta.y
                        };
                        let (_, offset) = wheel.position(axis, cx);
                        wheel.set_position(axis, offset - delta, &wheel_state, window, cx);
                        cx.stop_propagation();
                    }
                });

                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                        return;
                    }
                    if rail.is_hovered(window) && thumb.travel > Pixels::ZERO {
                        let along = axis.along(event.position) - origin;
                        let on_thumb = along >= start && along <= start + thumb.length;
                        let grab = if on_thumb {
                            along - start
                        } else {
                            thumb.length / 2.
                        };
                        let list = if let ScrollTarget::List(list, _) = &target {
                            list.scrollbar_drag_started();
                            Some(list.clone())
                        } else {
                            None
                        };
                        state.drag.replace(Some(Drag { grab, list }));
                        if !on_thumb {
                            target.set_position(
                                axis,
                                thumb.offset(along - grab),
                                &state,
                                window,
                                cx,
                            );
                        }
                        window.refresh();
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}
