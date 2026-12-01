//! Window and editor UI for Mden.

mod files;
mod reader;
mod scroll;
mod source;
mod syntax;
mod theme;
mod workspace;

pub use theme::Themes;
pub use workspace::{WatchPaths, Workspace, bind_keys};
