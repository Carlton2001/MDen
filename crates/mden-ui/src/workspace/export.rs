use std::path::{Path, PathBuf};

use gpui::{Context, Window};
use mden_core::Document;
use mden_export::Format;

use super::{Mode, Workspace};
use crate::{
    i18n::{I18n, Message},
    source::markdown::Markdown,
};

#[cfg(feature = "pdf-export")]
mod preview;

#[derive(Clone, Copy)]
pub(super) enum Command {
    Mode(Mode),
    Theme,
    ToggleMarkdownToolbar,
    Settings,
    Template(Markdown),
    PageBreak,
    SwapSplitPanes,
    WordCount,
    Export(Format),
}

pub(super) const COMMANDS: &[(Message, Command)] = &[
    (Message::ExportHtml, Command::Export(Format::Html)),
    #[cfg(feature = "pdf-export")]
    (Message::ExportPdf, Command::Export(Format::Pdf)),
    (Message::InsertPageBreak, Command::PageBreak),
    (Message::SwitchToReader, Command::Mode(Mode::Reader)),
    (Message::SwitchToSource, Command::Mode(Mode::Source)),
    (Message::SwitchToSplit, Command::Mode(Mode::Split)),
    (
        Message::SwitchToLivePreview,
        Command::Mode(Mode::LivePreview),
    ),
    (Message::ToggleTheme, Command::Theme),
    (
        Message::ToggleMarkdownToolbar,
        Command::ToggleMarkdownToolbar,
    ),
    (Message::OpenSettings, Command::Settings),
    (
        Message::InsertTableTemplate,
        Command::Template(Markdown::TableTemplate),
    ),
    (
        Message::InsertCodeTemplate,
        Command::Template(Markdown::CodeTemplate),
    ),
    (
        Message::InsertNoteTemplate,
        Command::Template(Markdown::NoteTemplate),
    ),
    (Message::SwapSplitPanes, Command::SwapSplitPanes),
    (Message::ToggleWordCount, Command::WordCount),
];

impl Workspace {
    pub(super) fn run_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            Command::Mode(mode) => self.change_mode(mode, window, cx),
            Command::Theme => self.toggle_theme(cx),
            Command::ToggleMarkdownToolbar => self.toggle_markdown_toolbar(window, cx),
            Command::Settings => self.open_settings(window, cx),
            Command::PageBreak => {
                if self.mode == Mode::Reader {
                    self.change_mode(self.new_document_mode(), window, cx);
                }
                self.active().editor.update(cx, |editor, cx| {
                    editor.apply_markdown(Markdown::PageBreak, window, cx)
                });
            }
            Command::Template(template) => {
                if self.markdown_completion {
                    if self.home_open {
                        self.create_document(window, cx);
                    } else if self.active().welcome || self.mode == Mode::Reader {
                        self.change_mode(self.new_document_mode(), window, cx);
                    }
                    self.active()
                        .editor
                        .update(cx, |editor, cx| editor.apply_markdown(template, window, cx));
                }
            }
            Command::SwapSplitPanes => self.swap_split_panes(window, cx),
            Command::WordCount => {
                self.show_word_count = !self.show_word_count;
                cx.notify();
            }
            Command::Export(format) => self.export(format, window, cx),
        }
    }

    fn export(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let document = self.active().editor.read(cx).document();
        let source = document.path().map(Path::to_owned);
        let text = document.rope().clone();
        #[cfg(feature = "pdf-export")]
        if matches!(format, Format::Pdf) {
            let path = source.clone();
            let task = cx.background_executor().spawn(async move {
                mden_export::PdfSource::new(&Document::new(&text.to_string(), path))
            });
            self.preview_pdf(source, task, window, cx);
            return;
        }
        self.save_export(
            format,
            source.clone(),
            move |path| format.write(&Document::new(&text.to_string(), source), path),
            window,
            cx,
        );
    }

    fn save_export(
        &mut self,
        format: Format,
        source: Option<PathBuf>,
        write: impl FnOnce(&Path) -> std::io::Result<()> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let directory = source
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_owned)
            .or_else(|| self.folder.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let untitled = I18n::get(cx).text(Message::Untitled);
        let mut name = PathBuf::from(
            source
                .as_deref()
                .and_then(Path::file_name)
                .unwrap_or(untitled.as_str().as_ref()),
        );
        name.set_extension(format.extension());
        self.dialog_open = true;
        let result = cx.prompt_for_new_path(&directory, name.to_str());
        let weak = cx.weak_entity();
        let executor = cx.background_executor().clone();
        window
            .spawn(cx, async move |cx| {
                let result = result.await;
                let _ = cx.update(|_, cx| {
                    weak.update(cx, |workspace, cx| {
                        workspace.finish_dialog(cx);
                        if let Ok(Err(error)) = &result {
                            workspace.show_error(Message::ExportDialogFailed, error, cx);
                        }
                    })
                });
                let Ok(Ok(Some(path))) = result else { return };
                let result = executor.spawn(async move { write(&path) }).await;
                let _ = cx.update(|_, cx| {
                    weak.update(cx, |workspace, cx| match result {
                        Ok(()) => {}
                        Err(error) => workspace.show_error(Message::ExportFailed, error, cx),
                    })
                });
            })
            .detach();
    }
}
