//! Window and editor UI for Mden.

mod assets;
mod files;
mod live;
mod reader;
mod scroll;
mod source;
mod syntax;
mod table;
mod theme;
mod workspace;

pub use theme::Themes;
pub use workspace::{WatchPaths, Workspace, bind_keys};
