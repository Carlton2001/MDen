//! Headless Markdown editing, parsing, and search.

mod ast;
mod autolinks;
mod document;
mod search;

pub use ast::{
    BlockId, BlockKind, BlockNode, DocumentAst, Frontmatter, FrontmatterKind, OutlineItem,
    SpannedEvent,
};
pub use document::{Document, DocumentId, EditError, LineEnding};
pub use search::{SearchMatch, SearchQuery};
