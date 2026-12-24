//! Images pasted or dropped into the document. They are read and converted in the background,
//! which takes a second for a large photograph, then written and linked where they were asked for.

use std::{error::Error, fs, ops::Range};

use gpui::{AppContext as _, Context, Window};
use mden_core::Document;

use super::{ImageError, SourceEditor};
use crate::assets;

/// Images being converted, and the text that their links will replace.
pub(super) struct Import {
    id: u64,
    range: Range<usize>,
    /// The revision of the document that `range` refers to.
    revision: u64,
}

impl Import {
    /// Moves the insertion point with the last change of the document. Text typed there meanwhile
    /// follows the images, and an edit of the text to replace leaves nothing to replace.
    pub(super) fn follow(&mut self, document: &Document) {
        let Some(change) = document.last_change() else {
            return;
        };
        if change.before != self.revision {
            return;
        }
        self.revision = change.after;
        let Range { start, end } = self.range;
        self.range = if end <= change.old.start {
            start..end
        } else if start >= change.old.end {
            let moved = |byte: usize| byte - change.old.end + change.new_end;
            moved(start)..moved(end)
        } else {
            change.old.start..change.old.start
        };
    }
}

impl SourceEditor {
    /// Replaces the selection with links to the images that `convert` gives as PNG files.
    pub(super) fn insert_images(
        &mut self,
        convert: impl FnOnce() -> Result<Vec<Vec<u8>>, Box<dyn Error>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.path().is_none() {
            cx.emit(ImageError::Unsaved);
            return;
        }
        let id = self.next_import;
        self.next_import += 1;
        self.imports.push(Import {
            id,
            range: self.selection(),
            revision: self.document.revision(),
        });
        let images =
            cx.background_spawn(async move { convert().map_err(|error| error.to_string()) });
        cx.spawn_in(window, async move |editor, cx| {
            let images = images.await;
            // Nothing is written if the tab was closed.
            let _ = editor.update_in(cx, |editor, window, cx| {
                editor.finish_import(id, images, window, cx);
            });
        })
        .detach();
    }

    fn finish_import(
        &mut self,
        id: u64,
        images: Result<Vec<Vec<u8>>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The tab may show another document since.
        let Some(index) = self.imports.iter().position(|import| import.id == id) else {
            return;
        };
        let import = self.imports.remove(index);
        if import.revision != self.document.revision() {
            return;
        }
        let markdown = match images.and_then(|images| self.store_images(&images)) {
            Ok(markdown) => markdown,
            Err(error) => {
                cx.emit(ImageError::Write(error));
                return;
            }
        };
        let (anchor, caret) = (self.anchor, self.caret);
        let kept = self.selection() != import.range;
        let inserted = self.replace(import.range.clone(), &markdown, window, cx);
        // Images asked for later at the same place come after these ones.
        for later in &mut self.imports[index..] {
            if later.range == (inserted.start..inserted.start) {
                later.range = inserted.end..inserted.end;
            }
        }
        // The caret stays where it was moved meanwhile.
        if kept {
            let follow = |byte: usize| {
                if byte < import.range.end {
                    byte.min(import.range.start)
                } else {
                    byte - import.range.end + inserted.end
                }
            };
            self.choose(follow(anchor), false, window, cx);
            if anchor != caret {
                self.choose(follow(caret), true, window, cx);
            }
        }
    }

    /// Writes `images` beside the document and returns their links, or keeps none of them.
    fn store_images(&self, images: &[Vec<u8>]) -> Result<String, String> {
        let document = self
            .document
            .path()
            .ok_or("The document has no parent directory")?;
        let mut files = Vec::new();
        let mut markdown = Vec::new();
        for png in images {
            match assets::store(document, &self.assets_dir, png) {
                Ok((path, link)) => {
                    files.push(path);
                    markdown.push(link);
                }
                Err(error) => {
                    for path in files {
                        let _ = fs::remove_file(path);
                    }
                    return Err(error.to_string());
                }
            }
        }
        Ok(markdown.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn followed(range: Range<usize>, edit: Range<usize>, text: &str) -> Range<usize> {
        let mut document = Document::new("one two three", None);
        let mut import = Import {
            id: 0,
            range,
            revision: document.revision(),
        };
        document.apply_edit(edit, text).unwrap();
        import.follow(&document);
        assert_eq!(import.revision, document.revision());
        import.range
    }

    #[test]
    fn images_are_inserted_where_they_were_asked_for() {
        assert_eq!(followed(4..4, 0..0, "zero "), 9..9);
        assert_eq!(followed(4..4, 8..13, ""), 4..4);
        // Text typed at the insertion point.
        assert_eq!(followed(4..4, 4..4, "typed"), 4..4);
        // The line that contained it was deleted.
        assert_eq!(followed(4..4, 0..13, ""), 0..0);
        // The text to replace moved, or was replaced by other text.
        assert_eq!(followed(4..7, 0..4, ""), 0..3);
        assert_eq!(followed(4..7, 4..7, "typed"), 4..4);
    }
}
