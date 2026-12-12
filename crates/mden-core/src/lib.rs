//! Headless Markdown editing, parsing, and search.

mod ast;
mod autolinks;
mod disclosure;
mod document;
pub mod html;
mod search;

pub use ast::{
    BlockId, BlockKind, BlockNode, DocumentAst, Footnote, Frontmatter, FrontmatterKind,
    OutlineItem, SpannedEvent,
};
pub use disclosure::{Disclosure, Disclosures};
pub use document::{Document, DocumentId, EditError, LineEnding};
pub use search::{SearchMatch, SearchQuery};
