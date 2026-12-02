use crate::i18n::Message;

use std::{
    io,
    path::{Path, PathBuf},
};

use gpui::Context;
use mden_core::Document;

use crate::scroll;

use super::Workspace;

#[derive(Debug, PartialEq)]
enum Version {
    Text(String),
    Unavailable(io::ErrorKind),
}

impl Version {
    fn read(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::Text(text),
            Err(error) => Self::Unavailable(error.kind()),
        }
    }

    fn is_saved(&self, document: &Document) -> bool {
        matches!(self, Self::Text(text) if document.matches_saved_text(text))
    }
}

pub(super) struct ExternalChange {
    version: Version,
    pub visible: bool,
}

impl ExternalChange {
    pub fn message(&self) -> Message {
        match self.version {
            Version::Text(_) => Message::FileChanged,
            Version::Unavailable(io::ErrorKind::NotFound) => Message::FileRemoved,
            Version::Unavailable(_) => Message::FileUnreadable,
        }
    }
}

impl Workspace {
    pub fn files_changed(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let paths: Vec<_> = paths
            .into_iter()
            .map(|path| dunce::simplified(&path).to_owned())
            .collect();
        for index in 0..self.tabs.len() {
            let Some(path) = self.tabs[index]
                .editor
                .read(cx)
                .document()
                .path()
                .map(Path::to_owned)
            else {
                continue;
            };
            if paths
                .iter()
                .any(|changed| changed == &path || path.parent() == Some(changed.as_path()))
            {
                self.inspect_disk(index, &path, cx);
            }
        }
        if let Some(folder) = self.folder.clone()
            && paths.iter().any(|path| {
                let Ok(relative) = path.strip_prefix(&folder) else {
                    return false;
                };
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
                    })
                    && self
                        .index
                        .paths
                        .binary_search_by(|path| path.as_path().cmp(relative))
                        .is_ok()
                        != path.is_file()
            })
        {
            self.set_folder(folder, cx);
        }
    }

    pub fn watch_failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.show_error(Message::FileWatcherUnavailable, error, cx);
    }

    fn inspect_disk(&mut self, index: usize, path: &Path, cx: &mut Context<Self>) {
        let version = Version::read(path);
        let tab = &mut self.tabs[index];
        let document = tab.editor.read(cx).document();
        if version.is_saved(document) {
            if tab.disk.take().is_some() {
                cx.notify();
            }
            return;
        }
        if !document.is_dirty()
            && let Version::Text(text) = version
        {
            self.reload_tab(index, Document::new(&text, Some(path.to_owned())), cx);
            return;
        }
        if tab
            .disk
            .as_ref()
            .is_none_or(|change| change.version != version)
        {
            tab.disk = Some(ExternalChange {
                version,
                visible: true,
            });
            cx.notify();
        }
    }

    pub(super) fn check_before_save(
        &mut self,
        index: usize,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = &mut self.tabs[index];
        let document = tab.editor.read(cx).document();
        if document.path() != Some(path) {
            return true;
        }
        let version = Version::read(path);
        if version.is_saved(document) {
            return true;
        }
        if tab
            .disk
            .as_ref()
            .is_some_and(|change| !change.visible && change.version == version)
        {
            return true;
        }
        tab.disk = Some(ExternalChange {
            version,
            visible: true,
        });
        cx.notify();
        false
    }

    pub(super) fn discard_and_reload(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self
            .active()
            .editor
            .read(cx)
            .document()
            .path()
            .map(Path::to_owned)
        else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => self.reload_tab(self.selected, Document::new(&text, Some(path)), cx),
            Err(error) => self.show_error(Message::ReloadFailed, error, cx),
        }
    }

    pub(super) fn ignore_external_change(&mut self, cx: &mut Context<Self>) {
        if let Some(change) = &mut self.tabs[self.selected].disk {
            change.visible = false;
            cx.notify();
        }
    }

    fn reload_tab(&mut self, index: usize, next: Document, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[index];
        let editor = tab.editor.read(cx);
        let old = editor.document();
        let source_line = scroll::after_reload(old, &next, editor.top_line());
        let reader_line = scroll::for_block(old, tab.reader_anchor())
            .map_or(source_line, |line| scroll::after_reload(old, &next, line));
        let reader_anchor = scroll::for_line(&next, reader_line);
        tab.disk = None;
        tab.reset_reader(&next, self.rem_size);
        if let Some(anchor) = reader_anchor {
            tab.scroll_reader(anchor);
        }
        tab.editor.update(cx, |editor, cx| {
            editor.set_document(next, cx);
            editor.scroll_to_line(source_line, cx);
        });
        cx.notify();
    }
}
