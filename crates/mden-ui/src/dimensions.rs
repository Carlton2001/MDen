use gpui::{Pixels, Rems, Size, px, rems, size};

// Native window bounds need pixels before the window and its rem scale exist.
pub(crate) const DEFAULT_REM_SIZE: Pixels = px(16.);
/// Bounds of the interface scale, which steps one pixel per rem at a time.
pub(crate) const MIN_REM_SIZE: Pixels = px(10.);
pub(crate) const MAX_REM_SIZE: Pixels = px(32.);
pub(crate) const RULE_WIDTH: Rems = rems(0.0625);
pub(crate) const BAR_HEIGHT: Rems = rems(2.25);
pub(crate) const LIST_OVERDRAW: Rems = rems(17.5);

pub fn default_window_size() -> Size<Pixels> {
    size(
        rems(62.5).to_pixels(DEFAULT_REM_SIZE),
        rems(46.875).to_pixels(DEFAULT_REM_SIZE),
    )
}

pub fn minimum_window_size() -> Size<Pixels> {
    size(
        rems(26.25).to_pixels(DEFAULT_REM_SIZE),
        rems(20.).to_pixels(DEFAULT_REM_SIZE),
    )
}
