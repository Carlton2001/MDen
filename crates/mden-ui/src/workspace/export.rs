use std::path::{Path, PathBuf};

use gpui::{Context, PromptButton, PromptLevel, Window};
use mden_core::Document;
use mden_export::Format;

use super::{Mode, Workspace, prompt};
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
    SwapSplitPanes,
    WordCount,
    Export(Format),
    Find(bool),
    Zoom(super::zoom::Zoom),
}

pub(super) const COMMANDS: &[(Message, Command)] = &[
    (Message::Find, Command::Find(false)),
    (Message::FindAndReplace, Command::Find(true)),
    (Message::ExportHtml, Command::Export(Format::Html)),
    #[cfg(feature = "pdf-export")]
    (Message::ExportPdf, Command::Export(Format::Pdf)),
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
    (Message::ZoomIn, Command::Zoom(super::zoom::Zoom::In)),
    (Message::ZoomOut, Command::Zoom(super::zoom::Zoom::Out)),
    (Message::ZoomReset, Command::Zoom(super::zoom::Zoom::Reset)),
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
            Command::Find(replace) => self.open_find(replace, window, cx),
            Command::Zoom(zoom) => self.zoom(zoom, window, cx),
        }
    }

    fn export(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let document = self.active().editor.read(cx).document();
        let source = document.path().map(Path::to_owned);
        let text = document.rope().clone();
        #[cfg(feature = "pdf-export")]
        if matches!(format, Format::Pdf) {
            self.preview_pdf(source, window, cx);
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
        window
            .spawn(cx, async move |cx| {
                let result = result.await;
                let _ = cx.update(|window, cx| {
                    weak.update(cx, |workspace, cx| {
                        workspace.finish_dialog(cx);
                        match result {
                            Ok(Ok(Some(path))) => {
                                workspace.write_export(format, path, write, window, cx)
                            }
                            Ok(Err(error)) => {
                                workspace.show_error(Message::ExportDialogFailed, error, cx)
                            }
                            _ => {}
                        }
                    })
                });
            })
            .detach();
    }

    /// Writes an export to the path chosen in the dialog, completed with its extension.
    pub(super) fn write_export(
        &mut self,
        format: Format,
        mut path: PathBuf,
        write: impl FnOnce(&Path) -> std::io::Result<()> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let completed = path.extension().is_none();
        if completed {
            path.set_extension(format.extension());
        }
        // The dialog only asked about replacing a file with the name as typed.
        let answer = (completed && path.exists()).then(|| {
            self.dialog_open = true;
            let i18n = I18n::get(cx);
            prompt::show(
                self.palette(),
                PromptLevel::Warning,
                &i18n.text(Message::ExportReplaces),
                Some(&path.display().to_string()),
                &[
                    PromptButton::cancel(i18n.text(Message::Cancel)),
                    PromptButton::new(i18n.text(Message::ReplaceOne)),
                ],
                window,
                cx,
            )
        });
        cx.spawn(async move |weak, cx| {
            if let Some(answer) = answer {
                let answer = answer.await;
                let _ = weak.update(cx, |workspace, cx| workspace.finish_dialog(cx));
                if answer != Some(1) {
                    return;
                }
            }
            let result = cx
                .background_executor()
                .spawn(async move { write(&path) })
                .await;
            if let Err(error) = result {
                let _ = weak.update(cx, |workspace, cx| {
                    workspace.show_error(Message::ExportFailed, error, cx)
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc, time::Duration};

    use gpui::{AppContext, KeyUpEvent, Keystroke, PlatformInput, WindowOptions};

    use super::*;
    use crate::{IconAssets, Themes};

    #[test]
    #[ignore = "requires a native display server"]
    fn completing_the_extension_asks_before_replacing_a_file()
    -> Result<(), Box<dyn std::error::Error>> {
        let themes = Themes::load()?;
        let directory = tempfile::tempdir()?;
        let chosen = directory.path().join("report");
        let existing = directory.path().join("report.html");
        std::fs::write(&existing, "old")?;
        let keys = [
            Keystroke::parse("escape")?,
            Keystroke::parse("tab")?,
            Keystroke::parse("enter")?,
        ];
        let outcome = Rc::new(RefCell::new(Err("the test did not finish".to_string())));
        let finished = outcome.clone();
        gpui_platform::application()
            .with_assets(IconAssets)
            .run(move |cx| {
                let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
                    cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
                }) else {
                    cx.quit();
                    return;
                };
                let _ = handle.update(cx, move |_, window, cx| {
                    let root = cx.entity();
                    window
                        .spawn(cx, async move |cx| {
                            let result = async {
                                for (answers, expected) in
                                    [(&keys[..1], "old"), (&keys[1..], "new")]
                                {
                                    cx.update(|window, cx| {
                                        root.update(cx, |workspace, cx| {
                                            workspace.write_export(
                                                Format::Html,
                                                chosen.clone(),
                                                |path| std::fs::write(path, "new"),
                                                window,
                                                cx,
                                            )
                                        });
                                        if window.has_active_prompt() {
                                            Ok(())
                                        } else {
                                            Err("no question before replacing the file")
                                        }
                                    })
                                    .map_err(|error| error.to_string())??;
                                    for key in answers {
                                        cx.background_executor()
                                            .timer(Duration::from_millis(100))
                                            .await;
                                        cx.update(|window, cx| {
                                            window.dispatch_keystroke(key.clone(), cx);
                                            // Releasing Enter clicks the focused button.
                                            window.dispatch_event(
                                                PlatformInput::KeyUp(KeyUpEvent {
                                                    keystroke: key.clone(),
                                                }),
                                                cx,
                                            );
                                        })
                                        .map_err(|error| error.to_string())?;
                                    }
                                    cx.background_executor()
                                        .timer(Duration::from_millis(300))
                                        .await;
                                    let contents = std::fs::read_to_string(&existing)
                                        .map_err(|error| error.to_string())?;
                                    let open = cx
                                        .update(|window, cx| {
                                            window.has_active_prompt() || root.read(cx).dialog_open
                                        })
                                        .map_err(|error| error.to_string())?;
                                    if contents != expected || open || chosen.exists() {
                                        return Err(format!(
                                            "found {contents:?} instead of {expected:?}, open: {open}"
                                        ));
                                    }
                                }
                                Ok(())
                            }
                            .await;
                            let _ = cx.update(|_, cx| {
                                *finished.borrow_mut() = result;
                                cx.quit();
                            });
                        })
                        .detach();
                });
            });
        outcome.replace(Ok(())).map_err(Into::into)
    }
}
