use std::{cell::RefCell, fs, rc::Rc};

use gpui::{
    AppContext, Bounds, Keystroke, MouseDownEvent, MouseUpEvent, PlatformInput, Point,
    TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions, size,
};
use mden_core::BlockKind;

use super::*;

#[test]
#[ignore = "requires a native display server"]
fn split_scroll_and_dirty_tabs_in_a_native_window() -> Result<(), Box<dyn std::error::Error>> {
    let files = tempfile::tempdir()?;
    let original = dunce::canonicalize(files.path())?.join("original.md");
    let other = original.with_file_name("another.md");
    let before = "A paragraph before the code.\n\n".repeat(32);
    let after = "A paragraph after the code.\n\n".repeat(48);
    let text = format!(
        "{before}```rust\n{}```\n\n{after}",
        "let tall = 1;\n".repeat(60)
    );
    fs::write(&original, &text)?;
    fs::write(&other, "# Another document\n")?;
    let document = Document::new(&text, Some(original.clone()));
    let Some((code_item, block)) = document
        .ast()
        .blocks
        .iter()
        .enumerate()
        .find(|(_, block)| block.kind == BlockKind::CodeBlock)
    else {
        return Err("test fixture has no code block".into());
    };
    let line = block.line_range.start as f32 + 17.5;
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    gpui_platform::application().run(move |cx| {
        let bounds = Bounds::centered(None, size(px(940.), px(620.)), cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| Workspace::new(Some(document), None, themes, None, window, cx))
            },
        );
        let Ok(handle) = window else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            crate::reader::paint_probe::take();
            workspace.change_mode(Mode::Split, window, cx);
            workspace
                .active()
                .editor
                .update(cx, |editor, cx| editor.scroll_to_line(line, cx));
            workspace.follow_source(line, cx);
            let weak = cx.weak_entity();

            // The first pass finds an unmeasured block and the next applies its fractional offset.
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |window, cx| {
                        let checked = weak.update(cx, |workspace, cx| -> Result<(), String> {
                            let split = window.viewport_size().width / 2.;
                            if !crate::reader::paint_probe::take().iter().any(|(index, bounds)| {
                                *index == code_item && bounds.left() >= split
                            }) {
                                return Err("the Reader did not paint the visible Markdown block in the right pane".to_owned());
                            }
                            let tab = workspace.active();
                            let document = tab.editor.read(cx).document();
                            let mapped = scroll::for_block(document, tab.reader_anchor())
                                .ok_or("the Reader did not scroll to a block")?;
                            if (mapped - line).abs() > 0.1 {
                                return Err(format!("Source line {line} mapped back to {mapped}"));
                            }
                            let id = tab.id();
                            let anchor =
                                scroll::for_line(document, line + 19.).ok_or("no Reader anchor")?;
                            workspace.tabs[workspace.selected].scroll_reader(anchor);
                            workspace.reader_scrolled(id, cx);
                            let source = workspace.active().editor.read(cx).top_line();
                            if (source - line - 19.).abs() > 0.1 {
                                return Err(format!("Reader mapped back to Source line {source}"));
                            }

                            workspace
                                .active()
                                .editor
                                .update(cx, |editor, cx| {
                                    let result =
                                        editor.document_mut().apply_edit(0..0, "Unsaved edit\n\n");
                                    cx.notify();
                                    result
                                })
                                .map_err(|error| error.to_string())?;
                            workspace.open_file(other, window, cx);
                            if workspace.tabs.len() != 2 || workspace.active().id() == id {
                                return Err(
                                    "opening a file did not select a separate tab".to_owned()
                                );
                            }
                            fs::write(&original, "External edit")
                                .map_err(|error| error.to_string())?;
                            workspace.files_changed(vec![original], cx);
                            workspace.select_tab(0, window, cx);
                            if !workspace
                                .active()
                                .disk
                                .as_ref()
                                .is_some_and(|change| change.visible)
                                || !workspace
                                    .active()
                                    .editor
                                    .read(cx)
                                    .document()
                                    .rope()
                                    .to_string()
                                    .starts_with("Unsaved edit")
                            {
                                return Err("external edit replaced or failed to flag a dirty tab"
                                    .to_owned());
                            }
                            Ok(())
                        });
                        *finished.borrow_mut() = checked
                            .map_err(|error| error.to_string())
                            .and_then(|result| result);
                        cx.quit();
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn live_preview_uses_the_rendered_targets_and_document_history()
-> Result<(), Box<dyn std::error::Error>> {
    const MARKDOWN: &str =
        "# Heading\n\nSome **bold** and [a link](example).\n\n- [X] Done\n- [ ] Next\n";

    fn key(value: &'static str, window: &mut Window, cx: &mut App) -> Result<(), String> {
        let key = Keystroke::parse(value).map_err(|error| error.to_string())?;
        window.dispatch_keystroke(key, cx);
        Ok(())
    }

    fn click(position: Point<gpui::Pixels>, window: &mut Window, cx: &mut App) {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    }

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    gpui_platform::application().run(move |cx| {
        bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(940.), px(620.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_decorations: Some(WindowDecorations::Client),
                titlebar: Some(TitlebarOptions {
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| {
                    Workspace::new(
                        Some(Document::new(MARKDOWN, None)),
                        None,
                        themes,
                        None,
                        window,
                        cx,
                    )
                })
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            window.on_next_frame(move |window, cx| {
                let result = (|| {
                    key("ctrl-shift-b", window, cx)?;
                    if !root.read(cx).sidebar_open {
                        return Err("Ctrl+Shift+B did not open the sidebar".to_owned());
                    }
                    key("ctrl-shift-b", window, cx)?;
                    key("ctrl-4", window, cx)?;
                    if root.read(cx).mode != Mode::LivePreview {
                        return Err("Ctrl+4 did not select Live Preview".to_owned());
                    }
                    Ok(())
                })();
                if result.is_err() {
                    *finished.borrow_mut() = result;
                    cx.quit();
                    return;
                }
                window.on_next_frame(move |window, cx| {
                    let result = (|| {
                        let task = MARKDOWN.find("[X]").ok_or("missing task marker")?;
                        let position = crate::reader::paint_probe::hit(task)
                            .ok_or("task marker did not paint")?;
                        let editor = root.read(cx).active().editor.clone();
                        let focus = window.focused(cx);
                        click(position, window, cx);
                        let expected = MARKDOWN.replacen("[X]", "[ ]", 1);
                        if editor.read(cx).document().rope() != expected.as_str()
                            || window.focused(cx) != focus
                        {
                            return Err("the checkbox did not toggle in place".to_owned());
                        }
                        key("ctrl-z", window, cx)?;
                        if editor.read(cx).document().rope() != MARKDOWN {
                            return Err("undo did not restore the checked marker".to_owned());
                        }
                        key("ctrl-y", window, cx)?;
                        if editor.read(cx).document().rope() != expected.as_str() {
                            return Err("redo did not restore the toggled marker".to_owned());
                        }
                        crate::reader::paint_probe::clear_hits();
                        Ok((editor, expected))
                    })();
                    let (editor, expected) = match result {
                        Ok(value) => value,
                        Err(error) => {
                            *finished.borrow_mut() = Err(error);
                            cx.quit();
                            return;
                        }
                    };
                    window.on_next_frame(move |window, cx| {
                        let before = editor.read(cx).live().and_then(|live| live.list.bounds_for_item(0));
                        let heading = crate::reader::paint_probe::hit(2);
                        let (Some(before), Some(heading)) = (before, heading) else {
                            *finished.borrow_mut() = Err("heading did not paint after redo".to_owned());
                            cx.quit();
                            return;
                        };
                        click(heading, window, cx);
                        window.on_next_frame(move |window, cx| {
                            *finished.borrow_mut() = (|| {
                            let live = editor.read(cx).live().ok_or("preview went away")?;
                            if !live.editing || live.active != 0 {
                                return Err(
                                    "clicking the heading did not activate its source".to_owned()
                                );
                            }
                            let after = live.list.bounds_for_item(0).ok_or("heading did not remeasure")?;
                            if after != before {
                                return Err(format!("activating the heading moved the block from {before:?} to {after:?}"));
                            }
                            key("end", window, cx)?;
                            key("x", window, cx)?;
                            let edited = expected.replacen("# Heading", "# Headingx", 1);
                            if editor.read(cx).document().rope() != edited.as_str() {
                                return Err(
                                    "text input did not edit the active Markdown block".to_owned()
                                );
                            }
                            key("ctrl-z", window, cx)?;
                            if editor.read(cx).document().rope() != expected.as_str() {
                                return Err("undo did not restore the heading".to_owned());
                            }
                            key("ctrl-y", window, cx)?;
                            if editor.read(cx).document().rope() != edited.as_str() {
                                return Err("redo did not restore the heading edit".to_owned());
                            }
                            let mut markdown = edited;
                            for span in ["bold", "example"] {
                                let caret = markdown.find(span).ok_or("missing inline span")? + span.len();
                                editor.update(cx, |source, cx| source.activate_at(caret, window, cx));
                                key("x", window, cx)?;
                                let mut changed = markdown.clone();
                                changed.insert(caret, 'x');
                                if editor.read(cx).document().rope() != changed.as_str() {
                                    return Err(format!("the edit did not stay inside {span}"));
                                }
                                key("ctrl-z", window, cx)?;
                                if editor.read(cx).document().rope() != markdown.as_str() {
                                    return Err(format!("undo did not restore {span}"));
                                }
                                key("ctrl-y", window, cx)?;
                                if editor.read(cx).document().rope() != changed.as_str() {
                                    return Err(format!("redo did not restore the edit to {span}"));
                                }
                                markdown = changed;
                            }
                            Ok(())
                            })();
                            cx.quit();
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}
