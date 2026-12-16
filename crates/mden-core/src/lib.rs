//! Headless Markdown editing, parsing, and search.

mod ast;
mod autolinks;
mod changes;
mod disclosure;
mod document;
pub mod html;
mod search;

pub use ast::{
    BlockId, BlockKind, BlockNode, DocumentAst, Events, EventsIter, Footnote, Frontmatter,
    FrontmatterKind, OutlineItem, SpannedEvent,
};
pub use changes::{BlockChange, DocumentChanges};
pub use disclosure::{Disclosure, Disclosures};
pub use document::{Document, DocumentId, EditError, LineEnding, TextChange};
pub use search::{Search, SearchMatch, SearchQuery};
