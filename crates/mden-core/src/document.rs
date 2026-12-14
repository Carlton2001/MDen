use std::{
    borrow::Cow,
    fmt,
    io::{self, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use ropey::Rope;

use crate::ast::{DocumentAst, EditSpan};

static NEXT_DOCUMENT_ID: AtomicU64 = AtomicU64::new(1);
const TYPING_WINDOW: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DocumentId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineEnding {
    Lf,
    CrLf,
}

impl LineEnding {
    fn detect(source: &str) -> Self {
        let line_feeds = source.bytes().filter(|&byte| byte == b'\n').count();
        let crlf = source.matches("\r\n").count();
        if crlf > line_feeds - crlf {
            Self::CrLf
        } else {
            Self::Lf
        }
    }

    /// Convert replacement text to this document's line endings.
    pub fn normalize(self, replacement: &str) -> Cow<'_, str> {
        if !replacement.contains(['\n', '\r']) {
            return Cow::Borrowed(replacement);
        }

        let lf = replacement.replace("\r\n", "\n").replace('\r', "\n");
        match self {
            Self::Lf => Cow::Owned(lf),
            Self::CrLf => Cow::Owned(lf.replace('\n', "\r\n")),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditError {
    pub byte_range: Range<usize>,
}

impl fmt::Display for EditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "invalid UTF-8 byte range {:?}", self.byte_range)
    }
}

impl std::error::Error for EditError {}

struct Edit {
    start: usize,
    removed: String,
    inserted: String,
    before: u64,
    after: u64,
}

#[derive(Default)]
struct UndoStack {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    last_typing: Option<Instant>,
}

impl UndoStack {
    fn record(&mut self, edit: Edit, now: Instant) {
        let is_typing = edit.removed.is_empty()
            && !edit.inserted.contains(['\r', '\n'])
            && edit.inserted.chars().count() == 1;

        if is_typing
            && self
                .last_typing
                .is_some_and(|then| now.duration_since(then) <= TYPING_WINDOW)
            && let Some(previous) = self.undo.last_mut()
            && previous.start + previous.inserted.len() == edit.start
        {
            previous.inserted.push_str(&edit.inserted);
            previous.after = edit.after;
        } else {
            self.undo.push(edit);
        }

        self.last_typing = is_typing.then_some(now);
        self.redo.clear();
    }
}

/// The latest change of the text: `old` became the text ending at `new_end`, taking the
/// document from revision `before` to `after`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextChange {
    pub before: u64,
    pub after: u64,
    pub old: Range<usize>,
    pub new_end: usize,
}

pub struct Document {
    id: DocumentId,
    path: Option<PathBuf>,
    rope: Rope,
    saved_rope: Rope,
    line_ending: LineEnding,
    history: UndoStack,
    ast: DocumentAst,
    revision: u64,
    next_revision: u64,
    saved_revision: u64,
    last_change: Option<TextChange>,
}

impl Document {
    pub fn new(source: &str, path: Option<PathBuf>) -> Self {
        let rope = Rope::from_str(source);
        Self {
            id: DocumentId(NEXT_DOCUMENT_ID.fetch_add(1, Ordering::Relaxed)),
            path,
            saved_rope: rope.clone(),
            rope,
            line_ending: LineEnding::detect(source),
            history: UndoStack::default(),
            ast: DocumentAst::parse(source),
            revision: 0,
            next_revision: 1,
            saved_revision: 0,
            last_change: None,
        }
    }

    /// Restore unsaved text alongside its original on-disk baseline for conflict detection.
    pub fn from_draft(source: &str, saved: &str, path: Option<PathBuf>) -> Self {
        let mut document = Self::new(source, path);
        document.saved_rope = Rope::from_str(saved);
        document.line_ending = LineEnding::detect(saved);
        document.revision = document.next_revision;
        document.next_revision += 1;
        document
    }

    pub fn id(&self) -> DocumentId {
        self.id
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn ast(&self) -> &DocumentAst {
        &self.ast
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The latest edit, undo, redo or retraction.
    pub fn last_change(&self) -> Option<&TextChange> {
        self.last_change.as_ref()
    }

    pub fn matches_saved_text(&self, source: &str) -> bool {
        self.saved_rope == source
    }

    pub fn saved_text(&self) -> String {
        self.saved_rope.to_string()
    }

    pub fn write_to(&self, writer: impl Write) -> io::Result<()> {
        self.rope.write_to(writer)
    }

    /// Call after the current revision has been saved successfully.
    pub fn mark_saved(&mut self, path: PathBuf) {
        self.path = Some(path);
        self.saved_rope = self.rope.clone();
        self.saved_revision = self.revision;
        self.history.last_typing = None;
    }

    /// Change a UTF-8 byte range, returning whether the text changed.
    pub fn apply_edit(
        &mut self,
        byte_range: Range<usize>,
        replacement: &str,
    ) -> Result<bool, EditError> {
        self.apply_edit_at(byte_range, replacement, Instant::now())
    }

    fn apply_edit_at(
        &mut self,
        byte_range: Range<usize>,
        replacement: &str,
        now: Instant,
    ) -> Result<bool, EditError> {
        let removed = self
            .rope
            .get_byte_slice(byte_range.clone())
            .ok_or_else(|| EditError {
                byte_range: byte_range.clone(),
            })?;
        let replacement = self.line_ending.normalize(replacement);
        if removed == replacement.as_ref() {
            return Ok(false);
        }

        let edit = Edit {
            start: byte_range.start,
            removed: removed.to_string(),
            inserted: replacement.into_owned(),
            before: self.revision,
            after: self.next_revision,
        };
        self.replace(byte_range, &edit.inserted, edit.after);
        self.next_revision += 1;
        self.history.record(edit, now);
        Ok(true)
    }

    pub fn can_undo(&self) -> bool {
        !self.history.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.history.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(edit) = self.history.undo.pop() else {
            return false;
        };
        self.replace(
            edit.start..edit.start + edit.inserted.len(),
            &edit.removed,
            edit.before,
        );
        self.history.last_typing = None;
        self.history.redo.push(edit);
        true
    }

    /// Revert the last edit and forget it if the document is still at `revision`, the revision
    /// that edit produced. Redo stays unavailable.
    pub fn retract(&mut self, revision: u64) -> bool {
        if self.revision != revision
            || self
                .history
                .undo
                .last()
                .is_none_or(|edit| edit.after != revision)
        {
            return false;
        }
        let Some(edit) = self.history.undo.pop() else {
            return false;
        };
        self.replace(
            edit.start..edit.start + edit.inserted.len(),
            &edit.removed,
            edit.before,
        );
        self.history.last_typing = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.history.redo.pop() else {
            return false;
        };
        self.replace(
            edit.start..edit.start + edit.removed.len(),
            &edit.inserted,
            edit.after,
        );
        self.history.last_typing = None;
        self.history.undo.push(edit);
        true
    }

    /// Replaces the text of `byte_range` and moves the document to `revision`.
    fn replace(&mut self, byte_range: Range<usize>, replacement: &str, revision: u64) {
        let start = self.rope.byte_to_char(byte_range.start);
        let end = self.rope.byte_to_char(byte_range.end);
        if start != end {
            self.rope.remove(start..end);
        }
        if !replacement.is_empty() {
            self.rope.insert(start, replacement);
        }
        let new_end = byte_range.start + replacement.len();
        self.last_change = Some(TextChange {
            before: self.revision,
            after: revision,
            old: byte_range.clone(),
            new_end,
        });
        self.revision = revision;
        let edit = EditSpan {
            new_end,
            old: byte_range,
        };
        self.ast.reparse(&self.rope.to_string(), &edit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_byte_ranges_without_changing_the_document() {
        let mut document = Document::new("aé🤍", None);
        for range in [2..2, 1..4, 0..8, Range { start: 5, end: 3 }] {
            assert!(document.apply_edit(range, "x").is_err());
        }
        assert_eq!(document.rope(), "aé🤍");
        assert!(!document.is_dirty());
        assert!(!document.undo());
    }

    #[test]
    fn the_last_change_follows_edits_undo_and_redo() -> Result<(), EditError> {
        let mut document = Document::new("un mot", None);
        assert!(document.last_change().is_none());
        document.apply_edit(3..6, "texte")?;
        let edited = document.revision();
        let change = |before, after, old, new_end| TextChange {
            before,
            after,
            old,
            new_end,
        };
        assert_eq!(document.last_change(), Some(&change(0, edited, 3..6, 8)));
        assert!(document.undo());
        assert_eq!(document.last_change(), Some(&change(edited, 0, 3..8, 6)));
        assert!(document.redo());
        assert_eq!(document.last_change(), Some(&change(0, edited, 3..6, 8)));
        assert!(document.retract(edited));
        assert_eq!(document.last_change(), Some(&change(edited, 0, 3..8, 6)));
        Ok(())
    }

    #[test]
    fn typing_coalesces_until_the_window_expires() -> Result<(), EditError> {
        let now = Instant::now();
        let mut document = Document::new("", None);
        document.apply_edit_at(0..0, "é", now)?;
        document.apply_edit_at(2..2, "!", now + Duration::from_millis(100))?;
        document.apply_edit_at(3..3, "?", now + Duration::from_millis(600))?;

        assert!(document.undo());
        assert_eq!(document.rope(), "é!");
        assert!(document.undo());
        assert_eq!(document.rope(), "");
        assert!(!document.is_dirty());
        assert!(document.redo());
        assert_eq!(document.rope(), "é!");
        assert!(document.is_dirty());
        document.apply_edit(0..2, "a")?;
        assert!(!document.redo());
        Ok(())
    }

    #[test]
    fn retracting_the_last_edit_leaves_no_history() -> Result<(), EditError> {
        let mut document = Document::new("a\n", None);
        document.apply_edit(2..2, "b")?;
        let kept = document.revision();
        document.apply_edit(3..3, "\n\n")?;
        let inserted = document.revision();
        assert!(!document.retract(kept));
        assert!(document.retract(inserted));
        assert_eq!(document.rope(), "a\nb");
        assert_eq!(document.revision(), kept);
        assert!(!document.redo());
        assert!(!document.retract(inserted));
        assert!(document.undo());
        assert_eq!(document.rope(), "a\n");
        Ok(())
    }

    #[test]
    fn preserves_crlf_and_undo_returns_to_saved_revision() -> Result<(), EditError> {
        let mut document = Document::new("title\r\n", None);
        assert_eq!(document.line_ending(), LineEnding::CrLf);
        document.apply_edit(7..7, "next\n")?;
        assert_eq!(document.rope(), "title\r\nnext\r\n");
        document.mark_saved(PathBuf::from("note.md"));
        document.apply_edit(7..11, "last")?;
        assert!(document.undo());
        assert!(!document.is_dirty());
        assert_eq!(document.path(), Some(Path::new("note.md")));
        Ok(())
    }
}
