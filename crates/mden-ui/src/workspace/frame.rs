use gpui::{
    Bounds, BoxShadow, Corners, CursorStyle, Decorations, Div, Edges, MouseButton, Pixels,
    ResizeEdge, Window, div, point, prelude::*, px, rgb, rgba,
};

use crate::theme::Palette;

const SHADOW_MARGIN: Pixels = px(16.);
const CORNER_RADIUS: Pixels = px(6.);
const BORDER_WIDTH: Pixels = px(1.);
const CONTENT_PADDING: Pixels = px(1.);

pub(super) struct WindowFrame {
    margins: Edges<Pixels>,
    corners: Corners<Pixels>,
}

impl WindowFrame {
    pub(super) fn new(window: &Window) -> Self {
        let margins = match window.window_decorations() {
            Decorations::Client { tiling } => {
                let margin = |tiled| if tiled { Pixels::ZERO } else { SHADOW_MARGIN };
                Edges {
                    top: margin(tiling.top),
                    right: margin(tiling.right),
                    bottom: margin(tiling.bottom),
                    left: margin(tiling.left),
                }
            }
            Decorations::Server => Edges::default(),
        };
        let radius = |a, b| {
            if a > Pixels::ZERO && b > Pixels::ZERO {
                CORNER_RADIUS
            } else {
                Pixels::ZERO
            }
        };
        let corners = Corners {
            top_left: radius(margins.top, margins.left),
            top_right: radius(margins.top, margins.right),
            bottom_left: radius(margins.bottom, margins.left),
            bottom_right: radius(margins.bottom, margins.right),
        };
        Self { margins, corners }
    }

    pub(super) fn configure(&self, window: &mut Window) {
        // GPUI excludes tiled edges from the inset when it reports the window geometry.
        window.set_client_inset(match window.window_decorations() {
            Decorations::Client { .. } => SHADOW_MARGIN,
            Decorations::Server => Pixels::ZERO,
        });
        window.set_client_corner_radii(self.corners);
    }

    fn content_insets(&self) -> Edges<Pixels> {
        self.margins.map(|&margin| {
            if margin > Pixels::ZERO {
                margin + BORDER_WIDTH + CONTENT_PADDING
            } else {
                Pixels::ZERO
            }
        })
    }

    pub(super) fn content_bounds(&self, window: &Window) -> Bounds<Pixels> {
        let insets = self.content_insets();
        let size = window.viewport_size();
        Bounds::from_corners(
            point(insets.left, insets.top),
            point(size.width - insets.right, size.height - insets.bottom),
        )
    }

    pub(super) fn constrain_overlay(&self, overlay: Div) -> Div {
        let insets = self.content_insets();
        div()
            .size_full()
            .pt(insets.top)
            .pr(insets.right)
            .pb(insets.bottom)
            .pl(insets.left)
            .child(overlay)
    }

    pub(super) fn render(self, content: Div, theme: Palette, window: &Window) -> Div {
        let Edges {
            top,
            right,
            bottom,
            left,
        } = self.margins;
        if self.margins == Edges::default() {
            return content;
        }

        let surface = div()
            .size_full()
            .bg(rgb(theme.surface))
            .border_color(rgb(theme.border))
            .rounded_tl(self.corners.top_left)
            .rounded_tr(self.corners.top_right)
            .rounded_bl(self.corners.bottom_left)
            .rounded_br(self.corners.bottom_right)
            // GPUI clips descendants to rectangles. Keep the workspace inside the rounded rim.
            .when(top > Pixels::ZERO, |frame| {
                frame.border_t(BORDER_WIDTH).pt(CONTENT_PADDING)
            })
            .when(right > Pixels::ZERO, |frame| {
                frame.border_r(BORDER_WIDTH).pr(CONTENT_PADDING)
            })
            .when(bottom > Pixels::ZERO, |frame| {
                frame.border_b(BORDER_WIDTH).pb(CONTENT_PADDING)
            })
            .when(left > Pixels::ZERO, |frame| {
                frame.border_l(BORDER_WIDTH).pl(CONTENT_PADDING)
            })
            .when(self.margins == Edges::all(SHADOW_MARGIN), |frame| {
                frame.shadow(vec![
                    BoxShadow::new(px(0.), px(2.), rgba(0x00000070).into()).blur_radius(px(12.)),
                ])
            })
            .child(content);

        div()
            .relative()
            .size_full()
            .pt(top)
            .pr(right)
            .pb(bottom)
            .pl(left)
            .child(surface)
            .when(window.is_resizable(), |frame| {
                use CursorStyle::{
                    ResizeLeftRight, ResizeUpDown, ResizeUpLeftDownRight, ResizeUpRightDownLeft,
                };
                use ResizeEdge::{
                    Bottom, BottomLeft, BottomRight, Left, Right, Top, TopLeft, TopRight,
                };

                frame.children([
                    resize_handle(Top, ResizeUpDown)
                        .top_0()
                        .left(left)
                        .right(right)
                        .h(top),
                    resize_handle(Bottom, ResizeUpDown)
                        .bottom_0()
                        .left(left)
                        .right(right)
                        .h(bottom),
                    resize_handle(Left, ResizeLeftRight)
                        .left_0()
                        .top(top)
                        .bottom(bottom)
                        .w(left),
                    resize_handle(Right, ResizeLeftRight)
                        .right_0()
                        .top(top)
                        .bottom(bottom)
                        .w(right),
                    resize_handle(TopLeft, ResizeUpLeftDownRight)
                        .top_0()
                        .left_0()
                        .w(left)
                        .h(top),
                    resize_handle(TopRight, ResizeUpRightDownLeft)
                        .top_0()
                        .right_0()
                        .w(right)
                        .h(top),
                    resize_handle(BottomLeft, ResizeUpRightDownLeft)
                        .bottom_0()
                        .left_0()
                        .w(left)
                        .h(bottom),
                    resize_handle(BottomRight, ResizeUpLeftDownRight)
                        .bottom_0()
                        .right_0()
                        .w(right)
                        .h(bottom),
                ])
            })
    }
}

fn resize_handle(edge: ResizeEdge, cursor: CursorStyle) -> Div {
    div()
        .absolute()
        .cursor(cursor)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.start_window_resize(edge);
            cx.stop_propagation();
        })
}

/// Leaves full screen or the maximized state, one step at a time, then gives the window
/// its size at first launch. The platform applies each step asynchronously.
pub(super) fn restore_default_size(window: &mut Window, cx: &mut gpui::App) {
    let size = crate::dimensions::default_window_size();
    if !window.is_fullscreen() && !window.is_maximized() {
        window.resize(size);
        return;
    }
    window
        .spawn(cx, async move |cx| {
            for _ in 0..8 {
                let restored = cx.update(|window, _| {
                    if window.is_fullscreen() {
                        window.toggle_fullscreen();
                    } else if window.is_maximized() {
                        unmaximize(window);
                    } else {
                        window.resize(size);
                        return true;
                    }
                    false
                });
                if restored.unwrap_or(true) {
                    return;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
            }
        })
        .detach();
}

/// GPUI only maximizes a window on Windows; the system restores it. The reset runs from
/// the window, so it is the active window of the interface thread.
#[cfg(windows)]
fn unmaximize(_: &Window) {
    use windows::Win32::UI::{
        Input::KeyboardAndMouse::GetActiveWindow,
        WindowsAndMessaging::{SW_RESTORE, ShowWindowAsync},
    };
    // SAFETY: both calls only read and post to a window of this thread.
    unsafe {
        let window = GetActiveWindow();
        if !window.is_invalid() {
            let _ = ShowWindowAsync(window, SW_RESTORE);
        }
    }
}

/// On Linux, zooming a maximized window restores it.
#[cfg(not(windows))]
fn unmaximize(window: &Window) {
    window.zoom_window();
}
