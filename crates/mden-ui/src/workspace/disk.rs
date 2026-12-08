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
        let mut paths: Vec<_> = paths
            .into_iter()
            .map(|path| dunce::simplified(&path).to_owned())
            .collect();
        paths.sort_unstable();
        paths.dedup();
        let mut changed_ancestors = Vec::new();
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
            let ancestors = paths
                .iter()
                .filter(|changed| *changed != &path && path.starts_with(changed));
            let before = changed_ancestors.len();
            changed_ancestors.extend(ancestors.cloned());
            if changed_ancestors.len() != before || paths.binary_search(&path).is_ok() {
                self.inspect_disk(index, &path, cx);
            }
        }
        if let Some(folder) = &self.folder {
            changed_ancestors.extend(
                paths
                    .iter()
                    .filter(|path| folder.starts_with(path))
                    .cloned(),
            );
            if paths
                .iter()
                .any(|path| self.index.may_change(folder, path, self.scanning))
            {
                self.refresh_folder(cx);
            }
        }
        if !changed_ancestors.is_empty() {
            changed_ancestors.sort_unstable();
            changed_ancestors.dedup();
            self.request_watch(changed_ancestors, cx);
        }
    }

    pub fn recheck_disk(&mut self, cx: &mut Context<Self>) {
        for index in 0..self.tabs.len() {
            if let Some(path) = self.tabs[index]
                .editor
                .read(cx)
                .document()
                .path()
                .map(Path::to_owned)
            {
                self.inspect_disk(index, &path, cx);
            }
        }
        self.refresh_folder(cx);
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
        overwrite_acknowledged: bool,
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
        if let Some(change) = tab.disk.as_ref().filter(|change| change.version == version) {
            return overwrite_acknowledged && !change.visible;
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
        tab.auto_save_task = None;
        tab.reset_reader(&next, self.rem_size);
        if let Some(anchor) = reader_anchor {
            tab.scroll_reader(anchor, cx);
        }
        tab.editor.update(cx, |editor, cx| {
            editor.set_document(next, cx);
            editor.scroll_to_line(source_line, cx);
        });
        cx.notify();
    }
}
