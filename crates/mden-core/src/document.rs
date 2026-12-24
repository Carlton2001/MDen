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
const BYTE_ORDER_MARK: char = '\u{feff}';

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

/// The range of `old` that becoming `new` changes, and its new text, leaving out what both share
/// at their start and end without splitting a line break.
fn changed<'a>(old: &str, new: &'a str) -> (Range<usize>, &'a str) {
    let shared = |(a, b): &(char, char)| a == b;
    let length = |(character, _): (char, char)| character.len_utf8();
    let splits = |text: &str, at: usize| text[..at].ends_with('\r') && text[at..].starts_with('\n');
    let mut prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(shared)
        .map(length)
        .sum();
    if splits(old, prefix) || splits(new, prefix) {
        prefix -= 1;
    }
    let mut suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(shared)
        .map(length)
        .sum();
    if splits(old, old.len() - suffix) || splits(new, new.len() - suffix) {
        suffix -= 1;
    }
    (prefix..old.len() - suffix, &new[prefix..new.len() - suffix])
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

/// The text of a file, and whether a byte order mark precedes it.
fn split_mark(source: &str) -> (&str, bool) {
    match source.strip_prefix(BYTE_ORDER_MARK) {
        Some(text) => (text, true),
        None => (source, false),
    }
}

pub struct Document {
    id: DocumentId,
    path: Option<PathBuf>,
    /// Whether the file starts with a byte order mark, which the text leaves out.
    marked: bool,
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
        let (source, marked) = split_mark(source);
        let rope = Rope::from_str(source);
        Self {
            id: DocumentId(NEXT_DOCUMENT_ID.fetch_add(1, Ordering::Relaxed)),
            path,
            marked,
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
        let (saved, marked) = split_mark(saved);
        document.marked = marked;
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
        let (text, marked) = split_mark(source);
        self.marked == marked && self.saved_rope == text
    }

    pub fn saved_text(&self) -> String {
        let mut text = String::new();
        if self.marked {
            text.push(BYTE_ORDER_MARK);
        }
        text.extend(self.saved_rope.chunks());
        text
    }

    pub fn write_to(&self, mut writer: impl Write) -> io::Result<()> {
        if self.marked {
            write!(writer, "{BYTE_ORDER_MARK}")?;
        }
        self.rope.write_to(writer)
    }

    /// Call after the current revision has been saved successfully.
    pub fn mark_saved(&mut self, path: PathBuf) {
        self.path = Some(path);
        self.saved_rope = self.rope.clone();
        self.saved_revision = self.revision;
        self.history.last_typing = None;
    }

    /// Takes `source`, the text now on disk, as one edit that can be undone and counts as saved.
    pub fn reload(&mut self, source: &str) {
        let (source, marked) = split_mark(source);
        self.marked = marked;
        let current = self.rope.to_string();
        let (range, text) = changed(&current, source);
        self.line_ending = LineEnding::detect(source);
        self.history.last_typing = None;
        // The range lies between characters of the text.
        let _ = self.apply_verbatim(range, text);
        self.saved_rope = self.rope.clone();
        self.saved_revision = self.revision;
        self.history.last_typing = None;
    }

    /// Change a UTF-8 byte range, returning whether the text changed. The replacement takes the
    /// line endings of the document.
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
        let replacement = self.line_ending.normalize(replacement);
        self.apply_verbatim_at(byte_range, &replacement, now)
    }

    /// Like [`Self::apply_edit`], keeping the line endings of `replacement`, for text that copies
    /// parts of the document.
    pub fn apply_verbatim(
        &mut self,
        byte_range: Range<usize>,
        replacement: &str,
    ) -> Result<bool, EditError> {
        self.apply_verbatim_at(byte_range, replacement, Instant::now())
    }

    fn apply_verbatim_at(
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
        if removed == replacement {
            return Ok(false);
        }

        let edit = Edit {
            start: byte_range.start,
            removed: removed.to_string(),
            inserted: replacement.to_owned(),
            before: self.revision,
            after: self.next_revision,
        };
        self.replace(byte_range, &edit.inserted, edit.after);
        self.next_revision += 1;
        self.history.record(edit, now);
        Ok(true)
    }

    /// Like [`Self::apply_edit`], as part of the last edit when `byte_range` is in the text it
    /// just inserted, so that the steps of a composition are undone at once.
    pub fn amend_edit(
        &mut self,
        byte_range: Range<usize>,
        replacement: &str,
    ) -> Result<bool, EditError> {
        self.amend_edit_at(byte_range, replacement, Instant::now())
    }

    fn amend_edit_at(
        &mut self,
        byte_range: Range<usize>,
        replacement: &str,
        now: Instant,
    ) -> Result<bool, EditError> {
        let replacement = self.line_ending.normalize(replacement);
        let revision = self.revision;
        let previous = self.history.undo.last_mut().filter(|edit| {
            edit.after == revision
                && edit.start <= byte_range.start
                && byte_range.end <= edit.start + edit.inserted.len()
        });
        let (Some(previous), Some(removed)) =
            (previous, self.rope.get_byte_slice(byte_range.clone()))
        else {
            return self.apply_verbatim_at(byte_range, &replacement, now);
        };
        if removed == replacement.as_ref() {
            return Ok(false);
        }
        let start = previous.start;
        previous.inserted.replace_range(
            byte_range.start - start..byte_range.end - start,
            &replacement,
        );
        previous.after = self.next_revision;
        // Typing goes on after a composed character.
        let is_typing = previous.removed.is_empty() && !previous.inserted.contains(['\r', '\n']);
        // A cancelled composition leaves no edit to undo.
        let cancelled = (previous.removed == previous.inserted).then_some(previous.before);
        if cancelled.is_some() {
            self.history.undo.pop();
        }
        self.history.last_typing = (is_typing && cancelled.is_none()).then_some(now);
        self.history.redo.clear();
        self.replace(
            byte_range,
            &replacement,
            cancelled.unwrap_or(self.next_revision),
        );
        self.next_revision += 1;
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
        self.step(edit.start, &edit.inserted, &edit.removed, edit.before);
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
        self.step(edit.start, &edit.inserted, &edit.removed, edit.before);
        self.history.last_typing = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.history.redo.pop() else {
            return false;
        };
        self.step(edit.start, &edit.removed, &edit.inserted, edit.after);
        self.history.last_typing = None;
        self.history.undo.push(edit);
        true
    }

    /// Turns the text `from` at `start` back into `to`, changing only what differs.
    fn step(&mut self, start: usize, from: &str, to: &str, revision: u64) {
        let (range, text) = changed(from, to);
        self.replace(start + range.start..start + range.end, text, revision);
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
        self.ast.reparse(&self.rope, &edit);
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
    fn a_byte_order_mark_stays_in_the_file_and_out_of_the_text() -> Result<(), EditError> {
        let source = "\u{feff}---\ntitle: a\n---\n\n# Title\n";
        let mut document = Document::new(source, None);
        assert!(document.ast().frontmatter.is_some());
        assert_eq!(document.ast().outline[0].title, "Title");
        assert!(document.matches_saved_text(source));
        assert!(!document.matches_saved_text(&source[3..]));
        document.apply_edit(0..0, "\n")?;
        let written = |document: &Document| {
            let mut bytes = Vec::new();
            document
                .write_to(&mut bytes)
                .map(|()| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_default()
        };
        assert_eq!(written(&document), format!("\u{feff}\n{}", &source[3..]));

        let text = document.rope().to_string();
        let draft = Document::from_draft(&text, &document.saved_text(), None);
        assert!(draft.is_dirty() && draft.matches_saved_text(source));
        assert_eq!(written(&draft), written(&document));

        document.reload("# Title\n");
        assert_eq!(written(&document), "# Title\n");
        assert!(document.matches_saved_text("# Title\n"));
        Ok(())
    }

    #[test]
    fn reloading_is_one_saved_edit_that_can_be_undone() -> Result<(), EditError> {
        let mut document = Document::new("one\ntwo\nthree\n", None);
        document.apply_edit(0..3, "ONE")?;
        let edited = document.revision();
        document.reload("ONE\r\n2\r\nthree\r\n");
        assert_eq!(document.rope(), "ONE\r\n2\r\nthree\r\n");
        assert!(!document.is_dirty());
        assert_eq!(document.line_ending(), LineEnding::CrLf);
        assert!(document.matches_saved_text("ONE\r\n2\r\nthree\r\n"));
        assert!(document.undo());
        assert_eq!(document.rope(), "ONE\ntwo\nthree\n");
        assert_eq!(document.revision(), edited);
        assert!(document.is_dirty());
        assert!(document.undo());
        assert_eq!(document.rope(), "one\ntwo\nthree\n");

        // A reload that only confirms the text saves it.
        document.reload("one\ntwo\nthree\n");
        assert!(!document.is_dirty());
        assert_eq!(document.revision(), 0);
        Ok(())
    }

    #[test]
    fn undo_and_redo_change_only_what_differs() -> Result<(), EditError> {
        let mut document = Document::new("| a |\r\n| bé |\r\n", None);
        let source = document.rope().to_string();
        document.apply_edit(0..source.len(), "| a  |\n| bée |\n")?;
        assert!(document.undo());
        assert_eq!(document.rope(), source.as_str());
        let change = document.last_change().expect("a change");
        assert_eq!((change.old.clone(), change.new_end), (4..14, 12));
        assert!(document.redo());
        assert_eq!(document.rope(), "| a  |\r\n| bée |\r\n");

        // Neither side of the change splits a line break.
        assert_eq!(changed("x\n", "x\r\n"), (1..2, "\r\n"));
        assert_eq!(changed("\r\n", "\r"), (0..2, "\r"));
        assert_eq!(changed("aa", "a"), (1..2, ""));
        assert_eq!(changed("é", "è"), (0..2, "è"));
        Ok(())
    }

    #[test]
    fn a_composition_is_undone_with_the_word_it_belongs_to() -> Result<(), EditError> {
        let now = Instant::now();
        let mut document = Document::new("", None);
        document.apply_edit_at(0..0, "f", now)?;
        document.apply_edit_at(1..1, "^", now)?;
        assert!(document.amend_edit_at(1..2, "ê", now)?);
        document.apply_edit_at(3..3, "t", now)?;
        assert_eq!(document.rope(), "fêt");
        assert!(document.undo());
        assert_eq!(document.rope(), "");
        assert!(!document.undo());
        assert!(document.redo());
        assert_eq!(document.rope(), "fêt");

        // Composing over a selection, then cancelling with the same text.
        let mut document = Document::new("un mot", None);
        document.apply_edit(3..6, "に")?;
        document.amend_edit(3..6, "日本")?;
        assert!(document.undo());
        assert_eq!(document.rope(), "un mot");
        assert!(!document.is_dirty());

        // A cancelled composition leaves the document as it was.
        document.apply_edit(0..0, "^")?;
        document.amend_edit(0..1, "")?;
        assert_eq!(document.rope(), "un mot");
        assert!(!document.is_dirty() && !document.can_undo());

        // An edit elsewhere stays separate.
        document.apply_edit(0..0, "x")?;
        document.amend_edit(4..5, "M")?;
        assert_eq!(document.rope(), "xun Mot");
        assert!(document.undo());
        assert_eq!(document.rope(), "xun mot");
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
        document.apply_verbatim(13..13, "\n")?;
        assert_eq!(document.rope(), "title\r\nnext\r\n\n");
        assert!(document.undo());
        document.mark_saved(PathBuf::from("note.md"));
        document.apply_edit(7..11, "last")?;
        assert!(document.undo());
        assert!(!document.is_dirty());
        assert_eq!(document.path(), Some(Path::new("note.md")));
        Ok(())
    }
}
