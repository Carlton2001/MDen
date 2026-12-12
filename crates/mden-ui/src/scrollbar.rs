use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, ElementId, Entity, HitboxBehavior, KeyDownEvent,
    ListState, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Rems, ScrollEvent, ScrollHandle, ScrollSource, Window, canvas, fill, point, prelude::*,
    px, rems, rgb, size,
};

use crate::{
    scroll::ScrollAnimation,
    source::{LINE_HEIGHT, SourceEditor},
    theme::Palette,
};

pub(crate) const TRACK_WIDTH: Rems = rems(0.75);
pub(crate) const LIST_ROW_HINT: Rems = rems(2.625);
pub(crate) const LIST_WHEEL_LINE: Pixels = px(20.);
const WHEEL_DURATION: Duration = Duration::from_millis(150);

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
    fn wheel_line_height(&self, window: &Window) -> Pixels {
        match self {
            Self::Handle(_) => window.line_height(),
            Self::List(..) => LIST_WHEEL_LINE,
            Self::Source(_) => LINE_HEIGHT.to_pixels(window.rem_size()),
        }
    }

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
    fn new(track: Pixels, max: Pixels, minimum: Pixels) -> Self {
        let length = (track * (track / (track + max)))
            .clamp(Pixels::ZERO, track)
            .max(minimum.min(track * 0.75));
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
    scale: f32,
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
    wheel: Cell<Option<WheelMotion>>,
    wheel_frame_pending: Cell<bool>,
}

#[derive(Clone, Copy)]
struct WheelMotion {
    animation: ScrollAnimation,
    applied: Pixels,
}

impl State {
    fn animate_wheel(
        self: &Rc<Self>,
        target: &ScrollTarget,
        distance: Pixels,
        window: &Window,
        cx: &App,
    ) {
        let (max, current) = target.position(Axis::Vertical, cx);
        let remaining = self.wheel.get().map_or(Pixels::ZERO, |motion| {
            let pending = motion.animation.target - motion.applied;
            if (pending > Pixels::ZERO) == (distance > Pixels::ZERO) {
                pending
            } else {
                Pixels::ZERO
            }
        });
        let destination = (current + remaining + distance).clamp(Pixels::ZERO, max);
        self.wheel
            .set((current != destination).then(|| WheelMotion {
                animation: ScrollAnimation::new(current, destination),
                applied: current,
            }));
        if self.wheel.get().is_some() {
            self.wheel_frame(target, window);
        }
    }

    fn wheel_frame(self: &Rc<Self>, target: &ScrollTarget, window: &Window) {
        if self.wheel_frame_pending.replace(true) {
            return;
        }
        let state = Rc::downgrade(self);
        let target = target.clone();
        window.on_next_frame(move |window, cx| {
            let Some(state) = state.upgrade() else { return };
            state.wheel_frame_pending.set(false);
            let Some(mut motion) = state.wheel.take() else {
                return;
            };
            let (next, running) = if cx.reduce_motion() {
                (motion.animation.target, false)
            } else {
                motion.animation.sample(WHEEL_DURATION)
            };
            let (_, current) = target.position(Axis::Vertical, cx);
            // A virtual list may measure new rows between frames. Apply the animated
            // delta to its current position so those measurements cannot cause a jump.
            target.set_position(
                Axis::Vertical,
                current + (next - motion.applied),
                &state,
                window,
                cx,
            );
            if running {
                motion.applied = next;
                state.wheel.set(Some(motion));
                state.wheel_frame(&target, window);
            }
        });
    }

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
    smooth_wheel: bool,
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
        smooth_wheel: false,
    }
}

impl Scrollbar {
    pub(crate) fn smooth_wheel(mut self) -> Self {
        self.smooth_wheel = true;
        self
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
            smooth_wheel,
            ..
        } = self;
        let measure = target.clone();
        let prepaint = state.clone();
        canvas(
            move |bounds, window, cx| {
                let viewport =
                    smooth_wheel.then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal));
                let (max, offset) = measure.position(axis, cx);
                let length = axis.along(point(bounds.size.width, bounds.size.height));
                let rem_size = window.rem_size();
                let map_width = match &measure {
                    ScrollTarget::Source(editor) => {
                        editor.read(cx).minimap_width(bounds.size.width, rem_size)
                    }
                    _ => Pixels::ZERO,
                };
                let rail = axis.bounds(
                    bounds,
                    Pixels::ZERO,
                    length,
                    Pixels::ZERO,
                    TRACK_WIDTH.to_pixels(rem_size) + map_width,
                );
                if max <= rems(0.03125).to_pixels(rem_size) || length <= Pixels::ZERO {
                    prepaint.drag.borrow_mut().take();
                    prepaint.hover.set(false);
                    prepaint.transition.set(None);
                    if map_width > Pixels::ZERO {
                        window.insert_hitbox(rail, HitboxBehavior::BlockMouse);
                    }
                    return (viewport, map_width, None);
                }
                let minimum = if map_width > Pixels::ZERO {
                    rems(0.5)
                } else {
                    rems(2.5)
                };
                let thumb = Thumb::new(length, max, minimum.to_pixels(rem_size));
                let start = thumb.start(offset);
                let rail_hit = window.insert_hitbox(rail, HitboxBehavior::BlockMouse);
                (viewport, map_width, Some((rail_hit, thumb, start)))
            },
            move |bounds, (viewport, map_width, layout), window, cx| {
                let mut map_scale = 1.;
                let track_left = bounds.right() - TRACK_WIDTH.to_pixels(window.rem_size());
                if map_width > Pixels::ZERO
                    && let ScrollTarget::Source(editor) = &target
                    && bounds.size.height > Pixels::ZERO
                {
                    let editor = editor.read(cx);
                    let height = editor.minimap_height(bounds.size.height);
                    let map = Bounds::new(
                        point(track_left - map_width, bounds.top()),
                        size(map_width, height),
                    );
                    map_scale = height / bounds.size.height;
                    editor.paint_minimap(map, window);
                    if let Some((_, thumb, start)) = &layout {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(map.left(), map.top() + *start * map_scale),
                                size(map_width, thumb.length * map_scale),
                            ),
                            rgb(theme.accent).opacity(0.10),
                        ));
                    }
                }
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
                let wheel_rail = layout.as_ref().map(|(rail, _, _)| rail.clone());
                if viewport.is_some() {
                    let mouse = state.clone();
                    window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| {
                        if phase == DispatchPhase::Capture {
                            mouse.wheel.set(None);
                        }
                    });
                    let keyboard = state.clone();
                    window.on_key_event(move |_: &KeyDownEvent, phase, _, _| {
                        if phase == DispatchPhase::Capture {
                            keyboard.wheel.set(None);
                        }
                    });
                }
                if viewport.is_some() || wheel_rail.is_some() {
                    let wheel = target.clone();
                    let wheel_state = state.clone();
                    let step = window.line_height();
                    let smooth_step = smooth_wheel.then(|| wheel.wheel_line_height(window));
                    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                        let over_viewport = viewport
                            .as_ref()
                            .is_some_and(|hit| hit.should_handle_scroll(window));
                        let over_rail = wheel_rail
                            .as_ref()
                            .is_some_and(|hit| hit.should_handle_scroll(window));
                        let distance = smooth_step
                            .filter(|_| {
                                (over_viewport || over_rail)
                                    && !event.delta.precise()
                                    && event.source == ScrollSource::Pointer
                                    && !cx.reduce_motion()
                            })
                            .map(|line_height| -event.delta.pixel_delta(line_height).y)
                            .filter(|distance| *distance != Pixels::ZERO);
                        if phase == DispatchPhase::Capture {
                            if distance.is_none() {
                                wheel_state.wheel.set(None);
                            }
                            return;
                        }
                        if let Some(distance) = distance {
                            wheel_state.animate_wheel(&wheel, distance, window, cx);
                        } else if over_rail {
                            let delta = event.delta.pixel_delta(step);
                            let delta = if axis == Axis::Horizontal && delta.x != Pixels::ZERO {
                                delta.x
                            } else {
                                delta.y
                            };
                            let (_, offset) = wheel.position(axis, cx);
                            wheel.set_position(axis, offset - delta, &wheel_state, window, cx);
                        } else {
                            return;
                        }
                        cx.stop_propagation();
                    });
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
                    axis.bounds(
                        rail.bounds,
                        Pixels::ZERO,
                        thumb.travel + thumb.length,
                        Pixels::ZERO,
                        TRACK_WIDTH.to_pixels(rem_size),
                    ),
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
                        .opacity(0.35 + progress * 0.27)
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
                    let grab = mouse
                        .drag
                        .borrow()
                        .as_ref()
                        .map(|drag| (drag.grab, drag.scale));
                    if let Some((grab, scale)) = grab {
                        if event.dragging() {
                            target_move.set_position(
                                axis,
                                thumb.offset((axis.along(event.position) - origin) / scale - grab),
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

                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                        return;
                    }
                    if rail.is_hovered(window) && thumb.travel > Pixels::ZERO {
                        let scale = if map_width > Pixels::ZERO && event.position.x < track_left {
                            map_scale
                        } else {
                            1.
                        };
                        if scale <= 0. {
                            return;
                        }
                        let along = (axis.along(event.position) - origin) / scale;
                        if along > thumb.travel + thumb.length {
                            return;
                        }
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
                        state.drag.replace(Some(Drag { scale, grab, list }));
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
