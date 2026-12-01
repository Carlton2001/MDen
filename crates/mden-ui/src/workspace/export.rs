use std::path::{Path, PathBuf};

use gpui::{Context, Window};
use mden_core::Document;
use mden_export::Format;

use super::{Mode, Workspace};
use crate::source::markdown::Markdown;

#[derive(Clone, Copy)]
pub(super) enum Command {
    Mode(Mode),
    Theme,
    ToggleVerticalTabs,
    ToggleMarkdownToolbar,
    Settings,
    Template(Markdown),
    SwapSplitPanes,
    WordCount,
    Export(Format),
}

pub(super) const COMMANDS: &[(&str, Command)] = &[
    ("Export HTML", Command::Export(Format::Html)),
    #[cfg(feature = "pdf-export")]
    ("Export PDF", Command::Export(Format::Pdf)),
    ("Switch to Reader", Command::Mode(Mode::Reader)),
    ("Switch to Source", Command::Mode(Mode::Source)),
    ("Switch to Split", Command::Mode(Mode::Split)),
    ("Switch to Live Preview", Command::Mode(Mode::LivePreview)),
    ("Toggle theme", Command::Theme),
    ("Toggle vertical tabs", Command::ToggleVerticalTabs),
    ("Toggle Markdown toolbar", Command::ToggleMarkdownToolbar),
    ("Open Settings", Command::Settings),
    (
        "Insert Markdown table",
        Command::Template(Markdown::TableTemplate),
    ),
    (
        "Insert Markdown code block with language",
        Command::Template(Markdown::CodeTemplate),
    ),
    (
        "Insert Markdown note callout",
        Command::Template(Markdown::NoteTemplate),
    ),
    ("Swap split panes", Command::SwapSplitPanes),
    ("Toggle word count", Command::WordCount),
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
            Command::ToggleVerticalTabs => self.toggle_vertical_tabs(cx),
            Command::ToggleMarkdownToolbar => self.toggle_markdown_toolbar(window, cx),
            Command::Settings => self.open_settings(window, cx),
            Command::Template(template) => {
                if self.markdown_completion {
                    if self.mode == Mode::Reader {
                        self.change_mode(Mode::Source, window, cx);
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
        let directory = source
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_owned)
            .or_else(|| self.folder.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let mut name = PathBuf::from(
            source
                .as_deref()
                .and_then(Path::file_name)
                .unwrap_or("Untitled.md".as_ref()),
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
                        workspace.dialog_open = false;
                        if let Ok(Err(error)) = &result {
                            workspace.show_error("Export dialog failed", error, cx);
                        }
                    })
                });
                let Ok(Ok(Some(path))) = result else { return };
                let result = executor
                    .spawn(async move {
                        let document = Document::new(&text.to_string(), source);
                        format.write(&document, &path)
                    })
                    .await;
                let _ = cx.update(|_, cx| {
                    weak.update(cx, |workspace, cx| match result {
                        Ok(()) => {}
                        Err(error) => workspace.show_error("Export failed", error, cx),
                    })
                });
            })
            .detach();
    }
}
