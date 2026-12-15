//! Window and editor UI for Mden.

mod assets;
mod case;
mod changes;
mod dimensions;
mod files;
mod i18n;
mod icons;
mod live;
mod menu;
mod reader;
mod scroll;
mod scrollbar;
mod source;
mod spell;
mod syntax;
mod table;
mod theme;
mod words;
mod workspace;

pub use dimensions::{default_window_size, minimum_window_size};
pub use icons::IconAssets;
pub use theme::Themes;
pub use workspace::{
    Restored, Session, WatchPaths, WatchRequest, Workspace, bind_keys, session_path,
};
