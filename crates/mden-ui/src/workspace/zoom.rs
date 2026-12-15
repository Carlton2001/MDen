use gpui::{
    Context, DispatchPhase, Pixels, ScrollDelta, ScrollEvent, Window, canvas, prelude::*, px,
};

use super::Workspace;
use crate::dimensions::{DEFAULT_REM_SIZE, MAX_REM_SIZE, MIN_REM_SIZE};

/// Wheel pixels that count as one notch when a touchpad scrolls precisely.
const WHEEL_PIXELS_PER_STEP: f32 = 50.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Zoom {
    In,
    Out,
    Reset,
}

/// The rem size after `zoom`, kept on whole pixels within the scale's bounds.
pub(super) fn zoomed_rem_size(current: Pixels, zoom: Zoom) -> Pixels {
    let current = normalized_rem_size(current);
    match zoom {
        Zoom::In => (current + px(1.)).min(MAX_REM_SIZE),
        Zoom::Out => (current - px(1.)).max(MIN_REM_SIZE),
        Zoom::Reset => DEFAULT_REM_SIZE,
    }
}

/// A saved or current rem size rounded to whole pixels within the scale's bounds.
pub(super) fn normalized_rem_size(rem_size: Pixels) -> Pixels {
    let value = f32::from(rem_size);
    if value.is_finite() {
        px(value.round()).clamp(MIN_REM_SIZE, MAX_REM_SIZE)
    } else {
        DEFAULT_REM_SIZE
    }
}

/// The interface scale as a percentage of the default rem size.
pub(super) fn scale_percentage(rem_size: Pixels) -> u32 {
    (f32::from(rem_size) * 100. / f32::from(DEFAULT_REM_SIZE)).round() as u32
}

impl Workspace {
    pub(super) fn zoom(&mut self, zoom: Zoom, window: &mut Window, cx: &mut Context<Self>) {
        let rem_size = zoomed_rem_size(window.rem_size(), zoom);
        if rem_size != window.rem_size() {
            window.set_rem_size(rem_size);
            // Every view lays out again with the new rem size.
            window.refresh();
            cx.notify();
        }
    }

    /// Ctrl and the wheel zoom like the keyboard, a notch or its precise equivalent per step.
    fn zoom_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = match event.delta {
            ScrollDelta::Lines(delta) => delta.y,
            ScrollDelta::Pixels(delta) => f32::from(delta.y) / WHEEL_PIXELS_PER_STEP,
        };
        if delta == 0. {
            return;
        }
        if delta.signum() != self.zoom_wheel.signum() {
            self.zoom_wheel = 0.;
        }
        self.zoom_wheel += delta;
        if self.zoom_wheel.abs() >= 1. {
            let zoom = if self.zoom_wheel > 0. {
                Zoom::In
            } else {
                Zoom::Out
            };
            self.zoom_wheel = 0.;
            self.zoom(zoom, window, cx);
        }
    }

    /// Catches Ctrl and the wheel before any scrollable view.
    pub(super) fn zoom_wheel_listener(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let workspace = workspace.clone();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    let modifiers = event.modifiers;
                    if phase != DispatchPhase::Capture
                        || !modifiers.control
                        || modifiers.alt
                        || modifiers.shift
                        || modifiers.platform
                    {
                        return;
                    }
                    cx.stop_propagation();
                    workspace
                        .update(cx, |this, cx| this.zoom_wheel(event, window, cx))
                        .ok();
                });
            },
        )
        .absolute()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_one_pixel_within_bounds() {
        assert_eq!(zoomed_rem_size(px(16.), Zoom::In), px(17.));
        assert_eq!(zoomed_rem_size(px(16.), Zoom::Out), px(15.));
        assert_eq!(zoomed_rem_size(px(23.), Zoom::Reset), px(16.));
        assert_eq!(zoomed_rem_size(MAX_REM_SIZE, Zoom::In), MAX_REM_SIZE);
        assert_eq!(zoomed_rem_size(MIN_REM_SIZE, Zoom::Out), MIN_REM_SIZE);
        assert_eq!(zoomed_rem_size(px(16.4), Zoom::In), px(17.));
    }

    #[test]
    fn saved_rem_sizes_are_normalized() {
        assert_eq!(normalized_rem_size(px(f32::NAN)), DEFAULT_REM_SIZE);
        assert_eq!(normalized_rem_size(px(100.)), MAX_REM_SIZE);
        assert_eq!(normalized_rem_size(px(0.)), MIN_REM_SIZE);
        assert_eq!(normalized_rem_size(px(19.6)), px(20.));
    }

    #[test]
    fn scale_reads_as_a_percentage_of_the_default() {
        assert_eq!(scale_percentage(px(16.)), 100);
        assert_eq!(scale_percentage(px(10.)), 63);
        assert_eq!(scale_percentage(px(32.)), 200);
    }
}
