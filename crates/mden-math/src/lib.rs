//! LaTeX formulas, converted by MiTeX and typeset by Typst when the `typeset` feature is enabled.

use std::sync::Arc;

#[cfg(feature = "typeset")]
mod typeset;
#[cfg(feature = "typeset")]
pub use typeset::{FONT, FONT_FAMILY, IMPORT, expression, library_source, quoted, render};

/// Whether formulas are typeset. Otherwise they are shown as written.
pub const ENABLED: bool = cfg!(feature = "typeset");

/// Size of formulas relative to the surrounding text, whose letters look larger at the same size.
pub const SCALE: f32 = 1.15;

/// A typeset formula. Measures are in ems of the surrounding text.
#[derive(Debug)]
pub struct Formula {
    /// Black glyphs and rules on a transparent background.
    pub svg: Arc<[u8]>,
    pub width: f32,
    pub height: f32,
    /// Distance from the top of the formula to its baseline.
    pub ascent: f32,
    /// Identifies the drawing, for caches.
    pub key: u64,
}

pub type Rendered = Result<Arc<Formula>, Arc<str>>;

/// Without Typst, every formula is shown as written.
#[cfg(not(feature = "typeset"))]
pub fn render(_latex: &str, _display: bool) -> Rendered {
    Err("formulas are not enabled".into())
}
