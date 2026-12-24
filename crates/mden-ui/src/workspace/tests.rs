use std::{cell::RefCell, fs, rc::Rc};

use gpui::{
    AppContext, Bounds, EntityInputHandler as _, ExternalPaths, FileDropEvent, KeyUpEvent,
    Keystroke, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Point, ScrollDelta,
    ScrollEvent, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions, point, px, size,
};
use mden_core::BlockKind;

use super::frame::WindowFrame;
use super::*;
use crate::{
    dimensions::BAR_HEIGHT,
    i18n::Language,
    menu::MenuKind,
    source::markdown::{Inline, Markdown},
};

fn application() -> gpui::Application {
    gpui_platform::application().with_assets(crate::IconAssets)
}

pub(super) fn click_at(
    position: Point<Pixels>,
    button: MouseButton,
    window: &mut Window,
    cx: &mut App,
) {
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
}

fn after_draw(window: &mut Window, check: impl FnOnce(&mut Window, &mut App) + 'static) {
    window.on_next_frame(move |window, _| window.on_next_frame(check));
}

/// Checks that the window draws frames, without which nothing is animated. It draws none while
/// the display is off, as in the standby of a laptop.
async fn require_frames(
    window: gpui::AnyWindowHandle,
    cx: &mut gpui::AsyncApp,
) -> Result<(), Box<dyn std::error::Error>> {
    let drawn = Rc::new(std::cell::Cell::new(false));
    let last = drawn.clone();
    cx.update_window(window, |_, window, _| {
        after_draw(window, move |_, _| last.set(true));
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    if !drawn.get() {
        return Err(
            "the window draws no frames: turn the display on and run the test again".into(),
        );
    }
    Ok(())
}

fn send_scroll(window: &mut Window, cx: &mut App, position: Point<Pixels>, delta: ScrollDelta) {
    window.dispatch_event(
        PlatformInput::Scroll(ScrollEvent {
            position,
            delta,
            ..Default::default()
        }),
        cx,
    );
}

fn outline_row(workspace: &Workspace, index: usize, cx: &App) -> Option<Bounds<Pixels>> {
    let count = workspace
        .active()
        .editor
        .read(cx)
        .document()
        .ast()
        .outline
        .len();
    if index >= count {
        return None;
    }
    let outline = workspace.outline_scroll.0.borrow();
    let sizing = outline.last_item_size?;
    let height = sizing.contents.height / count as f32;
    let viewport = outline.base_handle.bounds();
    let top = viewport.top() + outline.base_handle.offset().y + height * index;
    (top < viewport.bottom() && top + height > viewport.top())
        .then(|| Bounds::new(point(viewport.left(), top), size(sizing.item.width, height)))
}

fn drag(from: Point<Pixels>, to: Point<Pixels>, window: &mut Window, cx: &mut App) {
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            position: from,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position: to,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
}

fn activate_welcome_item(index: usize, window: &mut Window, cx: &mut App) {
    for _ in 0..index {
        window.dispatch_keystroke(Keystroke::parse("tab").unwrap(), cx);
    }
    let enter = Keystroke::parse("enter").unwrap();
    window.dispatch_keystroke(enter.clone(), cx);
    window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: enter }), cx);
}

#[test]
#[ignore = "requires a native display server"]
fn folder_changes_update_the_panel_and_open_quick_picker() -> Result<(), Box<dyn std::error::Error>>
{
    use std::{path::Path, time::Duration};

    let directory = tempfile::tempdir()?;
    let folder = dunce::canonicalize(directory.path())?;
    let initial = folder.join("initial");
    let moved = folder.join("moved");
    fs::create_dir(&initial)?;
    fs::write(initial.join("note.md"), "# Test")?;
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        bind_keys(cx);
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(None, Some(folder), themes, None, window, cx))
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            let result = async {
                for (step, expected) in ["initial/note.md", "moved/note.md", "moved/recovered.md"]
                    .into_iter()
                    .enumerate()
                {
                    if step == 1 {
                        fs::rename(&initial, &moved).map_err(|error| error.to_string())?;
                        handle
                            .update(cx, |workspace, _, cx| {
                                workspace.files_changed(vec![initial.clone(), moved.clone()], cx);
                            })
                            .map_err(|error| error.to_string())?;
                    } else if step == 2 {
                        fs::rename(moved.join("note.md"), moved.join("recovered.md"))
                            .map_err(|error| error.to_string())?;
                        handle
                            .update(cx, |workspace, _, cx| workspace.recheck_disk(cx))
                            .map_err(|error| error.to_string())?;
                    }

                    let mut updated = false;
                    for _ in 0..100 {
                        cx.background_executor()
                            .timer(Duration::from_millis(25))
                            .await;
                        updated = cx
                            .update_window(handle.into(), |root, window, cx| {
                                let root = root.downcast::<Workspace>().unwrap();
                                if step == 0 && root.read(cx).picker.is_none() {
                                    window.dispatch_keystroke(
                                        Keystroke::parse("ctrl-p").unwrap(),
                                        cx,
                                    );
                                }
                                let workspace = root.read(cx);
                                let expected = Path::new(expected);
                                workspace.sidebar_open
                                    && workspace.active().welcome
                                    && workspace.folder_rows.len() == 1
                                    && workspace.folder_rows[0].entry.is_directory()
                                    && Some(
                                        workspace.folder_rows[0].entry.path(&workspace.index.paths),
                                    ) == expected.parent()
                                    && workspace.picker == Some(Picker::Files)
                                    && workspace
                                        .matches
                                        .iter()
                                        .map(|&index| workspace.index.paths[index].as_path())
                                        .eq([expected])
                            })
                            .map_err(|error| error.to_string())?;
                        if updated {
                            break;
                        }
                    }
                    if !updated {
                        return Err(format!(
                            "the folder panel and Quick Open did not show {expected}"
                        ));
                    }
                }
                Ok(())
            }
            .await;
            *finished.borrow_mut() = result;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn new_tabs_restore_the_welcome_page_and_open_recent_paths()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let base = dunce::canonicalize(directory.path())?;
    let first = base.join("first.md");
    let second = base.join("second.md");
    let first_folder = base.join("first-folder");
    let second_folder = base.join("second-folder");
    fs::write(&first, "# First\n")?;
    fs::write(&second, "# Second\n")?;
    fs::create_dir(&first_folder)?;
    fs::create_dir(&second_folder)?;
    let session_path = base.join("session.toml");
    let new_tab = Keystroke::parse("ctrl-n")?;
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        bind_keys(cx);
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.enable_session(session_path.clone(), None, window, cx);
            workspace.open_path(first.clone(), window, cx);
            if workspace.folder.as_ref() != Some(&base) || workspace.project_folder.is_some() || workspace.sidebar_open {
                *finished.borrow_mut() = Err("opening a file did not select its parent without opening a project or showing the panel".to_owned());
                cx.quit();
                return;
            }
            workspace.open_paths(&[first_folder.clone(), second.clone(), second_folder.clone(), first.clone()], window, cx);
            workspace.close_tab(workspace.active().id(), window, cx);
            workspace.change_mode(Mode::Source, window, cx);
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                window.dispatch_keystroke(new_tab, cx);
                let restored = root.update(cx, |workspace, cx| -> Result<(), Box<dyn std::error::Error>> {
                    if !workspace.active().welcome || workspace.tabs.len() != 2 || workspace.mode != Mode::Source {
                        return Err("Ctrl+N did not open the welcome page alongside the source document".into());
                    }
                    workspace.persist_session(window, cx)?;
                    let saved = Session::load(&session_path)?.ok_or("the session was not saved")?;
                    workspace.enable_session(session_path, Some(saved), window, cx);
                    if !workspace.active().welcome
                        || workspace.recent_files != [first.clone(), second]
                        || workspace.recent_folders != [second_folder, first_folder.clone()]
                    {
                        return Err("the welcome tab or recent path order was lost during restoration".into());
                    }
                    Ok(())
                });
                if let Err(error) = restored {
                    *finished.borrow_mut() = Err(error.to_string());
                    cx.quit();
                    return;
                }
                after_draw(window, move |window, cx| {
                    activate_welcome_item(10, window, cx);
                    let workspace = root.read(cx);
                    if workspace.folder.as_ref() != Some(&first_folder)
                        || workspace.recent_folders.first() != Some(&first_folder)
                        || !workspace.sidebar_open
                        || !workspace.active().welcome
                    {
                        *finished.borrow_mut() = Err("the recent folder did not open in the sidebar".to_owned());
                        cx.quit();
                        return;
                    }
                    let focus = workspace.focus.clone();
                    window.focus(&focus, cx);
                    after_draw(window, move |window, cx| {
                        activate_welcome_item(4, window, cx);
                        let workspace = root.read(cx);
                        *finished.borrow_mut() = if workspace.tabs.len() == 2
                            && !workspace.active().welcome
                            && workspace.active().editor.read(cx).document().path() == Some(first.as_path())
                        {
                            Ok(())
                        } else {
                            Err("the recent file did not open in the welcome tab".to_owned())
                        };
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
fn the_welcome_page_flags_unavailable_paths_and_clears_history()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let missing = directory.path().join("deleted.md");
    let present = directory.path().join("available.md");
    let replaced_folder = directory.path().join("former-folder");
    let session_path = directory.path().join("session.toml");
    fs::write(&present, "# Available")?;
    fs::write(&replaced_folder, "This path is now a file.")?;
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();

    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, |workspace, window, cx| {
            workspace.enable_session(session_path.clone(), None, window, cx);
            workspace.recent_files = vec![missing.clone(), present.clone()];
            workspace.recent_folders = vec![replaced_folder.clone()];
            workspace.refresh_recent_paths(cx);
            cx.notify();
        });
        cx.spawn(async move |cx| {
            for _ in 0..100 {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let ready = handle.update(cx, |workspace, _, _| {
                    workspace.recent_errors.get(&(false, missing.clone()))
                        == Some(&io::ErrorKind::NotFound)
                        && workspace
                            .recent_errors
                            .contains_key(&(true, replaced_folder.clone()))
                        && !workspace
                            .recent_errors
                            .contains_key(&(false, present.clone()))
                });
                if matches!(ready, Ok(true)) {
                    let _ = handle.update(cx, |_, window, cx| {
                        let root = cx.entity();
                        after_draw(window, move |window, cx| {
                            activate_welcome_item(4, window, cx);
                            let workspace = root.read(cx);
                            if !workspace.showing_welcome() || workspace.tabs.len() != 1 {
                                *finished.borrow_mut() =
                                    Err("a missing recent path opened a tab".into());
                                cx.quit();
                                return;
                            }
                            let focus = workspace.focus.clone();
                            window.focus(&focus, cx);
                            activate_welcome_item(7, window, cx);
                            if root.read(cx).recent_files != [missing] || !present.is_file() {
                                *finished.borrow_mut() =
                                    Err("the remove button did not forget just the selected entry"
                                        .into());
                                cx.quit();
                                return;
                            }
                            after_draw(window, move |window, cx| {
                                activate_welcome_item(8, window, cx);
                                let result = root.update(
                                    cx,
                                    |workspace, cx| -> Result<(), Box<dyn std::error::Error>> {
                                        workspace.persist_session(window, cx)?;
                                        let session = Session::load(&session_path)?;
                                        workspace.enable_session(session_path, session, window, cx);
                                        if !workspace.recent_files.is_empty()
                                            || !workspace.recent_folders.is_empty()
                                        {
                                            return Err(
                                                "the cleared history was restored from the session"
                                                    .into(),
                                            );
                                        }
                                        if !present.is_file() || !replaced_folder.is_file() {
                                            return Err(
                                                "clearing history removed a file from disk".into(),
                                            );
                                        }
                                        Ok(())
                                    },
                                );
                                *finished.borrow_mut() = result.map_err(|error| error.to_string());
                                cx.quit();
                            });
                        });
                    });
                    return;
                }
            }
            *finished.borrow_mut() = Err("unavailable paths were not identified".into());
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn dropping_paths_opens_tabs_and_a_folder_from_the_workspace_and_source()
-> Result<(), Box<dyn std::error::Error>> {
    fn drop_at(paths: impl IntoIterator<Item = PathBuf>, window: &mut Window, cx: &mut App) {
        let position = point(
            window.viewport_size().width * 0.6,
            window.viewport_size().height / 2.,
        );
        window.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Entered {
                position,
                paths: ExternalPaths(paths.into_iter().collect()),
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Submit { position }),
            cx,
        );
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Ended), cx);
    }

    let directory = tempfile::tempdir()?;
    let folder = dunce::canonicalize(directory.path())?;
    let first = folder.join("first.md");
    let second = folder.join("deuxième.markdown");
    fs::write(&first, "# First")?;
    fs::write(&second, "# Second\n\n## Details")?;
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        bind_keys(cx);
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                drop_at([folder.clone(), first.clone()], window, cx);
                after_draw(window, move |window, cx| {
                    let workspace = root.read(cx);
                    if workspace.folder.as_ref() != Some(&folder)
                        || !workspace.sidebar_open
                        || workspace.tabs.len() != 1
                        || workspace.active().editor.read(cx).document().path() != Some(first.as_path())
                    {
                        *finished.borrow_mut() = Err("the drop on the empty workspace did not open the folder and file");
                        cx.quit();
                        return;
                    }
                    let frame = WindowFrame::new(window).content_bounds(window);
                    let bar_height = BAR_HEIGHT.to_pixels(window.rem_size());
                    click_at(
                        point(frame.left() + bar_height * 1.5, frame.bottom() - bar_height / 2.),
                        MouseButton::Left,
                        window,
                        cx,
                    );
                    root.update(cx, |workspace, cx| workspace.change_mode(Mode::Source, window, cx));
                    after_draw(window, move |window, cx| {
                        drop_at([second, first.clone()], window, cx);
                        after_draw(window, move |window, cx| {
                            let workspace = root.read(cx);
                            if workspace.tabs.len() != 2
                                || workspace.active().editor.read(cx).document().path() != Some(first.as_path())
                            {
                                *finished.borrow_mut() = Err("the drop over Source did not open the new file and select the existing tab");
                                cx.quit();
                                return;
                            }
                            if !workspace.sidebar_open
                                || !workspace.outline_open
                                || outline_row(workspace, 0, cx).is_none()
                                || outline_row(workspace, 1, cx).is_some()
                            {
                                *finished.borrow_mut() = Err("the folder and first document's outline were not visible together");
                                cx.quit();
                                return;
                            }
                            let folder_width = rems(workspace.folder_width)
                                .to_pixels(window.rem_size());
                            window.dispatch_keystroke(Keystroke::parse("ctrl-tab").unwrap(), cx);
                            click_at(
                                point(
                                    frame.left() + folder_width - bar_height / 2.,
                                    frame.top() + bar_height * 2.5,
                                ),
                                MouseButton::Left,
                                window,
                                cx,
                            );
                            after_draw(window, move |window, cx| {
                                let workspace = root.read(cx);
                                let heading = outline_row(workspace, 1, cx);
                                *finished.borrow_mut() = if let Some(heading) = heading
                                    && workspace.outline_open
                                    && !workspace.sidebar_open
                                    && workspace.folder.as_ref() == Some(&folder)
                                {
                                    click_at(heading.center(), MouseButton::Left, window, cx);
                                    if root.read(cx).active().editor.read(cx).position().0 != 2 {
                                        Err("selecting a heading did not navigate in the new tab")
                                    } else {
                                        window.dispatch_keystroke(
                                            Keystroke::parse("ctrl-shift-b").unwrap(),
                                            cx,
                                        );
                                        root.read(cx)
                                            .sidebar_open
                                            .then_some(())
                                            .ok_or("the shortcut did not reopen the folder panel")
                                    }
                                } else {
                                    Err("the close button did not hide only the folder panel")
                                };
                                cx.quit();
                            });
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn closing_the_window_keeps_drafts_after_canceling_a_tab_close()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.toml");
    let file = directory.path().join("note.md");
    fs::write(&file, "File on disk\r\n")?;
    let themes = Themes::load()?;
    let escape = Keystroke::parse("escape")?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                let draft = Document::from_draft("Untitled draft", "", None);
                Workspace::new(Some(draft), None, themes, None, window, cx)
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.enable_session(path.clone(), None, window, cx);
            workspace.auto_save = false;
            workspace.request_close_tab(workspace.active().id(), window, cx);
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                if !window.has_active_prompt() {
                    *finished.borrow_mut() = Err("closing an edited tab did not show a modal".into());
                    cx.quit();
                    return;
                }
                window.dispatch_keystroke(escape, cx);
                after_draw(window, move |window, cx| {
                    let workspace = root.read(cx);
                    if workspace.dialog_open
                        || window.has_active_prompt()
                        || !workspace.focus.is_focused(window)
                        || !workspace.active().editor.read(cx).document().is_dirty()
                    {
                        *finished.borrow_mut() = Err("Escape did not dismiss the modal and restore focus to the unsaved document".into());
                        cx.quit();
                        return;
                    }
                    let restored = finished.clone();
                    let saved_file = file.clone();
                    cx.on_window_closed(move |cx, _| {
                        let mut verify = || -> Result<(), Box<dyn std::error::Error>> {
                            let session = Session::load(&path)?.ok_or("the session was not saved")?;
                            let path = path.clone();
                            let themes = Themes::load()?;
                            let window = cx.open_window(WindowOptions::default(), move |window, cx| {
                                cx.new(move |cx| {
                                    let mut workspace = Workspace::new(None, None, themes, None, window, cx);
                                    workspace.enable_session(path, Some(session), window, cx);
                                    workspace
                                })
                            })?;
                            window.update(cx, |workspace, _, cx| {
                                if workspace.auto_save || workspace.tabs.len() != 2 || workspace.selected != 1 {
                                    return Err("the saved preference or tabs were not restored".into());
                                }
                                let untitled = workspace.tabs[0].editor.read(cx).document();
                                let named = workspace.tabs[1].editor.read(cx).document();
                                if untitled.rope() != "Untitled draft" || untitled.path().is_some()
                                    || named.rope() != "Named draft\r\n" || !named.is_dirty()
                                    || !untitled.is_dirty() || fs::read(&saved_file)? != b"File on disk\r\n"
                                {
                                    return Err("the unsaved drafts or the file on disk were changed".into());
                                }
                                Ok(())
                            })?
                        };
                        *restored.borrow_mut() = verify().map_err(|error| error.to_string());
                        cx.quit();
                    }).detach();
                    root.update(cx, |workspace, cx| {
                        workspace.add_tab(Document::from_draft("Named draft\r\n", "File on disk\r\n", Some(file)), Mode::Source, window, cx);
                        workspace.close_window(window, cx);
                    });
                    if window.has_active_prompt() {
                        *finished.borrow_mut() = Err("closing the application opened a prompt".into());
                        cx.quit();
                    }
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn workspace_errors_wait_for_the_open_dialog() -> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let escape = Keystroke::parse("escape")?;
    let enter = Keystroke::parse("enter")?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                let draft = Document::from_draft("Untitled draft", "", None);
                Workspace::new(Some(draft), None, themes, None, window, cx)
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.request_close_tab(workspace.active().id(), window, cx);
            workspace.watch_failed("Permission denied".into(), cx);
            workspace.watch_failed("Permission denied".into(), cx);
            workspace.show_error(Message::LoadSessionFailed, "Invalid session", cx);
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                if !window.has_active_prompt() || root.read(cx).notices.len() != 2 {
                    *finished.borrow_mut() =
                        Err("errors did not queue behind the close prompt".into());
                    cx.quit();
                    return;
                }
                window.dispatch_keystroke(escape.clone(), cx);
                after_draw(window, move |window, cx| {
                    let workspace = root.read(cx);
                    if !window.has_active_prompt() || workspace.notices.len() != 2 {
                        *finished.borrow_mut() = Err("the watcher error modal did not open".into());
                        cx.quit();
                        return;
                    }
                    window.dispatch_keystroke(escape, cx);
                    after_draw(window, move |window, cx| {
                        if !window.has_active_prompt() || root.read(cx).notices.len() != 1 {
                            *finished.borrow_mut() =
                                Err("the second error modal did not open".into());
                            cx.quit();
                            return;
                        }
                        window.dispatch_keystroke(enter.clone(), cx);
                        window.dispatch_event(
                            PlatformInput::KeyUp(KeyUpEvent { keystroke: enter }),
                            cx,
                        );
                        after_draw(window, move |window, cx| {
                            let workspace = root.read(cx);
                            *finished.borrow_mut() = (!workspace.dialog_open
                                && !window.has_active_prompt()
                                && workspace.notices.is_empty()
                                && workspace.focus.is_focused(window)
                                && workspace.active().editor.read(cx).document().is_dirty())
                            .then_some(())
                            .ok_or_else(|| {
                                "OK did not dismiss the last error and restore focus".into()
                            });
                            cx.quit();
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn switching_tab_layout_keeps_an_overflowing_selection_visible()
-> Result<(), Box<dyn std::error::Error>> {
    fn tab_is_visible(workspace: &Workspace) -> bool {
        let scroll = &workspace.tab_scroll;
        let viewport = scroll.bounds();
        let offset = scroll.offset();
        scroll
            .bounds_for_item(workspace.selected)
            .is_some_and(|tab| {
                tab.left() + offset.x >= viewport.left() - px(1.)
                    && tab.right() + offset.x <= viewport.right() + px(1.)
                    && tab.top() + offset.y >= viewport.top() - px(1.)
                    && tab.bottom() + offset.y <= viewport.bottom() + px(1.)
            })
    }

    // Fractional display scales round layout to device pixels.
    fn roughly_equal(left: Bounds<Pixels>, right: Bounds<Pixels>) -> bool {
        (left.left() - right.left()).abs() <= px(1.)
            && (left.top() - right.top()).abs() <= px(1.)
            && (left.right() - right.right()).abs() <= px(1.)
            && (left.bottom() - right.bottom()).abs() <= px(1.)
    }

    let directory = tempfile::tempdir()?;
    let folder = directory.path().to_owned();
    let themes = Themes::load()?;
    fn drag_bar(
        from: Point<Pixels>,
        to: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
        check: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: from,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: to,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
            cx,
        );
        after_draw(window, move |window, cx| {
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position: to,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            after_draw(window, check);
        });
    }
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = WindowBounds::centered(None, size(px(480.), px(320.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| Workspace::new(None, Some(folder), themes, None, window, cx))
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            for index in 0..24 {
                workspace.add_tab(
                    Document::new(&format!("# Document {index}"), None),
                    Mode::Reader,
                    window,
                    cx,
                );
            }
            let selected = workspace.active().id();
            let root = cx.entity();

            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    let workspace = root.read(cx);
                    let folder_bounds = workspace.files_scroll.0.borrow().base_handle.bounds();
                    let tab_bounds = workspace.tab_scroll.bounds();
                    let frame = WindowFrame::new(window).content_bounds(window);
                    let bar_height = BAR_HEIGHT.to_pixels(window.rem_size());
                    let status_top = frame.bottom() - bar_height;
                    if tab_bounds.left() >= folder_bounds.right()
                        || folder_bounds.top() < tab_bounds.bottom()
                        || (tab_bounds.top() - frame.top() - bar_height).abs() > px(1.)
                        || (folder_bounds.bottom() - status_top).abs() > px(1.)
                    {
                        *finished.borrow_mut() = Err("the top tabs or folder panel were misplaced");
                        cx.quit();
                        return;
                    }
                    let grip = point(frame.left() + bar_height * 0.25, tab_bounds.center().y);
                    let right_edge = point(frame.right() - px(3.), frame.center().y);
                    drag_bar(grip, right_edge, window, cx, move |window, cx| {
                        let right = (|| {
                            let workspace = root.read(cx);
                            let scroll = &workspace.tab_scroll;
                            let offset = scroll.offset();
                            if workspace.tab_position != TabPosition::Right
                                || scroll.bounds().left() <= window.viewport_size().width / 2.
                            {
                                return Err("the grip did not move tabs to the right");
                            }
                            if workspace.active().id() != selected
                                || offset.x != px(0.)
                                || offset.y >= px(0.)
                                || !tab_is_visible(workspace)
                            {
                                return Err("the selected tab was not revealed vertically");
                            }
                            Ok(())
                        })();
                        if let Err(message) = right {
                            *finished.borrow_mut() = Err(message);
                            cx.quit();
                            return;
                        }
                        let grip = point(
                            root.read(cx).tab_scroll.bounds().center().x,
                            frame.top() + bar_height * 1.25,
                        );
                        let bottom = point(frame.center().x, status_top - px(3.));
                        drag_bar(grip, bottom, window, cx, move |_, cx| {
                            let workspace = root.read(cx);
                            let scroll = &workspace.tab_scroll;
                            let offset = scroll.offset();
                            *finished.borrow_mut() = if workspace.tab_position
                                != TabPosition::Bottom
                                || (scroll.bounds().bottom() - status_top).abs() > px(1.)
                                || scroll.bounds().left() >= folder_bounds.right()
                                || !roughly_equal(
                                    workspace.files_scroll.0.borrow().base_handle.bounds(),
                                    folder_bounds - point(px(0.), bar_height),
                                ) {
                                Err("the bottom tabs or folder panel were misplaced")
                            } else if workspace.active().id() == selected
                                && offset.x < px(0.)
                                && offset.y == px(0.)
                                && tab_is_visible(workspace)
                            {
                                Ok(())
                            } else {
                                Err("the selected tab was not revealed horizontally")
                            };
                            cx.quit();
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn overflowing_tabs_scroll_with_arrows_and_the_wheel_in_each_position()
-> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(
        Err("the window did not finish drawing".into()),
    ));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = WindowBounds::centered(None, size(px(640.), px(480.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| {
                    let mut workspace = Workspace::new(None, None, themes, None, window, cx);
                    for _ in 0..30 {
                        workspace.add_tab(Document::new("", None), Mode::Reader, window, cx);
                    }
                    workspace
                })
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            let result = async {
                let timer = cx.background_executor().clone();
                let settle = Duration::from_millis(300);
                for position in [
                    TabPosition::Top,
                    TabPosition::Left,
                    TabPosition::Right,
                    TabPosition::Bottom,
                ] {
                    handle.update(cx, |workspace, window, cx| {
                        workspace.set_tab_position(position, cx);
                        workspace.select_tab(0, window, cx);
                    })?;
                    timer.timer(settle).await;
                    let vertical = position.is_vertical();
                    let along = |offset: Point<Pixels>| if vertical { offset.y } else { offset.x };
                    let (back, forward, expected) = handle.update(cx, |workspace, window, _| {
                        let viewport = workspace.tab_scroll.bounds();
                        let half_button = BAR_HEIGHT.to_pixels(window.rem_size()) / 2.;
                        let (length, back, forward) = if vertical {
                            (
                                viewport.size.height,
                                point(viewport.center().x, viewport.top() - half_button),
                                point(viewport.center().x, viewport.bottom() + half_button),
                            )
                        } else {
                            (
                                viewport.size.width,
                                point(viewport.left() - half_button, viewport.center().y),
                                point(viewport.right() + half_button, viewport.center().y),
                            )
                        };
                        let step = (length * 0.75).max(rems(5.).to_pixels(window.rem_size()));
                        (
                            back,
                            forward,
                            -((step * 2.).min(along(workspace.tab_scroll.max_offset()))),
                        )
                    })?;
                    // Dispatch outside the workspace update so that listeners can update it.
                    cx.update_window(handle.into(), |_, window, cx| {
                        click_at(back, MouseButton::Left, window, cx);
                        click_at(forward, MouseButton::Left, window, cx);
                        click_at(forward, MouseButton::Left, window, cx);
                    })?;
                    timer.timer(settle).await;
                    let (offset, center) = handle.update(cx, |workspace, _, _| {
                        let scroll = &workspace.tab_scroll;
                        (scroll.offset(), scroll.bounds().center())
                    })?;
                    cx.update_window(handle.into(), |_, window, cx| {
                        window.dispatch_event(
                            PlatformInput::Scroll(ScrollEvent {
                                position: center,
                                delta: ScrollDelta::Pixels(point(px(0.), px(40.))),
                                ..Default::default()
                            }),
                            cx,
                        );
                    })?;
                    if expected >= px(0.) || (along(offset) - expected).abs() > px(1.) {
                        return Err(format!(
                            "the arrows did not scroll by two steps at {position:?}"
                        )
                        .into());
                    }
                    timer.timer(settle).await;
                    let offset =
                        handle.update(cx, |workspace, _, _| workspace.tab_scroll.offset())?;
                    if (along(offset) - expected - px(60.)).abs() > px(1.) {
                        return Err(format!(
                            "the wheel did not scroll by 60 pixels at {position:?}"
                        )
                        .into());
                    }
                }
                Ok(())
            }
            .await;
            *finished.borrow_mut() = result;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outcome.replace(Ok(()))
}

#[test]
#[ignore = "requires a native display server"]
fn restores_tabs_and_positions_with_the_full_width_column() -> Result<(), Box<dyn std::error::Error>>
{
    let files = tempfile::tempdir()?;
    let folder = dunce::canonicalize(files.path())?;
    let first = folder.join("first.md");
    let second = folder.join("second.md");
    let session_file = folder.join("session.toml");
    let paragraphs = "A paragraph in the restored document.\n\n".repeat(80);
    fs::write(&first, "# First\n")?;
    fs::write(&second, &paragraphs)?;
    let themes = Themes::load()?;
    let finished = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let outcome = finished.clone();
    application().run(move |cx| {
        crate::reader::paint_probe::take();
        let bounds = WindowBounds::centered(None, size(px(1200.), px(620.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| {
                    Workspace::new(
                        Some(Document::new("# First\n", Some(first))),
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
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    let column = painted_column();
                    let pane = root.read(cx).active().reader.viewport_bounds();
                    let rem_size = window.rem_size();
                    let default_width = rems(60.).to_pixels(rem_size);
                    let restored = root.update(
                        cx,
                        |workspace, cx| -> Result<(), Box<dyn std::error::Error>> {
                            if (column.size.width - pane.size.width.min(default_width)).abs()
                                > px(1.)
                                || (column.center().x - pane.center().x).abs() > px(1.)
                            {
                                return Err(
                                    "the default rendering column was not capped and centered"
                                        .into(),
                                );
                            }
                            workspace.open_path(second.clone(), window, cx);
                            workspace.toggle_full_width(cx);
                            workspace.set_theme_mode(ThemeMode::Light, cx);
                            workspace.set_tab_position(TabPosition::Right, cx);
                            workspace.split_ratio = 0.63;
                            workspace.show_word_count = true;
                            workspace.sidebar_open = true;
                            workspace.outline_open = true;
                            workspace.folder_width = 16.25;
                            workspace.outline_width = 18.5;
                            workspace.follow_source(27.5, cx);
                            workspace.active().editor.update(cx, |editor, cx| {
                                let rope = editor.document().rope();
                                let (end, caret) = (rope.len_bytes(), rope.line_to_byte(30));
                                editor
                                    .document_mut()
                                    .apply_edit(end..end, "Unsaved draft\n")?;
                                editor.restore_position(caret, 24.5, None, cx);
                                Ok::<_, mden_core::EditError>(())
                            })?;
                            workspace.enable_session(session_file.clone(), None, window, cx);
                            workspace.persist_session(window, cx)?;
                            fs::write(&second, "Changed on disk\n")?;
                            let restored =
                                Session::load(&session_file)?.ok_or("the session was not saved")?;
                            if restored.window_bounds(cx).is_none() {
                                return Err("window geometry was not saved".into());
                            }
                            workspace.enable_session(session_file, Some(restored), window, cx);
                            let editor = workspace.active().editor.read(cx);
                            if workspace.tabs.len() != 2
                                || workspace.selected != 1
                                || editor.document().path() != Some(second.as_path())
                            {
                                return Err(
                                    "the open tabs or their selection were not restored".into()
                                );
                            }
                            if workspace.theme_mode != ThemeMode::Light
                                || !workspace.full_width
                                || workspace.tab_position != TabPosition::Right
                                || workspace.split_ratio != 0.63
                                || !workspace.show_word_count
                                || !workspace.sidebar_open
                                || !workspace.outline_open
                                || workspace.folder_width != 16.25
                                || workspace.outline_width != 18.5
                            {
                                return Err(
                                    "the appearance and layout settings were not restored".into()
                                );
                            }
                            if editor.position() != (30, 0) || editor.top_line() != 24.5 {
                                return Err(
                                    "the cursor or source scroll position was not restored".into(),
                                );
                            }
                            let draft = format!("{paragraphs}Unsaved draft\n");
                            if editor.document().rope() != draft.as_str()
                                || !editor.document().is_dirty()
                                || workspace
                                    .active()
                                    .disk
                                    .as_ref()
                                    .is_none_or(|change| !change.visible)
                            {
                                return Err("the unsaved draft or external change was lost".into());
                            }
                            workspace.set_tab_position(TabPosition::Top, cx);
                            Ok(())
                        },
                    );
                    if let Err(error) = restored {
                        *finished.borrow_mut() = Err(error.to_string());
                        cx.quit();
                        return;
                    }
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, cx| {
                            let wide = painted_column().size.width;
                            let pane = root.read(cx).active().reader.viewport_bounds();
                            if (wide - pane.size.width).abs() > px(1.) {
                                *finished.borrow_mut() = Err(
                                    "Full width did not expand the rendering column".to_owned(),
                                );
                                cx.quit();
                                return;
                            }
                            window.set_rem_size(crate::dimensions::DEFAULT_REM_SIZE * 1.25);
                            root.update(cx, |workspace, cx| {
                                workspace.toggle_full_width(cx);
                                workspace.split_ratio = 0.15;
                                workspace.change_mode(Mode::Split, window, cx);
                            });
                            window.on_next_frame(move |window, _| {
                                window.on_next_frame(move |window, cx| {
                                    let column = painted_column();
                                    let pane = root.read(cx).active().reader.viewport_bounds();
                                    let width = pane.size.width.min(
                                        crate::reader::READING_COLUMN_WIDTH
                                            .to_pixels(window.rem_size()),
                                    );
                                    *finished.borrow_mut() = if (column.size.width - width).abs()
                                        <= px(1.)
                                        && (column.center().x - pane.center().x).abs() <= px(1.)
                                    {
                                        Ok(())
                                    } else {
                                        Err("Split did not use the wider centered column"
                                            .to_owned())
                                    };
                                    cx.quit();
                                });
                            });
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

fn painted_column() -> Bounds<gpui::Pixels> {
    crate::reader::paint_probe::take()
        .into_iter()
        .map(|(_, bounds)| bounds)
        .max_by_key(|bounds| bounds.size.width)
        .unwrap_or_default()
}

#[test]
#[ignore = "requires a native display server"]
fn the_document_wheel_animates_notches_and_leaves_precise_input_direct()
-> Result<(), Box<dyn std::error::Error>> {
    fn position(workspace: &Workspace, cx: &App) -> (Point<Pixels>, Pixels) {
        let tab = workspace.active();
        let editor = tab.editor.read(cx);
        let list = match workspace.mode {
            Mode::Source => {
                return (
                    editor.viewport_bounds().unwrap().center(),
                    editor.scrollbar_position().1,
                );
            }
            Mode::LivePreview => &editor.live().unwrap().list,
            Mode::Reader | Mode::Split => &tab.reader,
        };
        (
            list.viewport_bounds().center(),
            -list.scroll_px_offset_for_scrollbar().y,
        )
    }

    let themes = Themes::load()?;
    let fixture = (0..160)
        .map(|row| format!("Paragraph {row}.\n\n"))
        .collect::<String>();
    let outcome = Rc::new(RefCell::new(
        Err("the window did not finish drawing".into()),
    ));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                Workspace::new(Some(Document::new(&fixture, None)), None, themes, None, window, cx)
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            let result = async {
                let timer = cx.background_executor().clone();
                for mode in [Mode::Reader, Mode::Source, Mode::LivePreview, Mode::Split] {
                    handle.update(cx, |workspace, window, cx| workspace.change_mode(mode, window, cx))?;
                    timer.timer(Duration::from_millis(240)).await;
                    require_frames(handle.into(), cx).await?;
                    let (origin, start, distance, reduced) = cx.update_window(handle.into(), |root, window, cx| {
                        let root = root.downcast::<Workspace>().unwrap();
                        let (origin, start) = position(root.read(cx), cx);
                        let distance = if mode == Mode::Source {
                            crate::source::LINE_HEIGHT.to_pixels(window.rem_size())
                        } else {
                            crate::scrollbar::LIST_WHEEL_LINE
                        } * 6.;
                        for _ in 0..2 {
                            send_scroll(window, cx, origin, ScrollDelta::Lines(point(0., -3.)));
                        }
                        let reduced = cx.reduce_motion();
                        let offset = position(root.read(cx), cx).1;
                        let expected = if reduced { start + distance } else { start };
                        if (offset - expected).abs() > px(1.) {
                            return Err("the wheel did not respect reduced motion or moved before its first frame");
                        }
                        Ok((origin, start, distance, reduced))
                    })??;
                    if !reduced {
                        timer.timer(Duration::from_millis(40)).await;
                        let partial = handle.update(cx, |workspace, _, cx| position(workspace, cx).1 - start)?;
                        if partial <= px(0.) || partial >= distance {
                            return Err("the mouse wheel did not produce an intermediate scroll position".into());
                        }
                    }
                    timer.timer(Duration::from_millis(250)).await;
                    let expected = cx.update_window(handle.into(), |root, window, cx| {
                        let root = root.downcast::<Workspace>().unwrap();
                        let end = position(root.read(cx), cx).1;
                        if (end - (start + distance)).abs() > px(2.) {
                            return Err("repeated notches did not accumulate their full scroll distance");
                        }
                        if mode == Mode::Split && root.read(cx).active().editor.read(cx).top_line() <= 0. {
                            return Err("the Reader did not scroll the source in Split mode");
                        }
                        send_scroll(window, cx, origin, ScrollDelta::Lines(point(0., 3.)));
                        let before_precise = position(root.read(cx), cx).1;
                        send_scroll(window, cx, origin, ScrollDelta::Pixels(point(px(0.), px(-12.))));
                        let expected = before_precise + px(12.);
                        if !reduced && (position(root.read(cx), cx).1 - expected).abs() > px(1.) {
                            return Err("precise scroll did not move the document immediately");
                        }
                        Ok(expected)
                    })??;
                    if !reduced {
                        timer.timer(Duration::from_millis(230)).await;
                        let offset = handle.update(cx, |workspace, _, cx| position(workspace, cx).1)?;
                        if (offset - expected).abs() > px(2.) {
                            return Err("the pending wheel animation continued after precise input".into());
                        }
                    }
                }
                Ok::<_, Box<dyn std::error::Error>>(())
            }.await;
            *finished.borrow_mut() = result;
            let _ = cx.update(|cx| cx.quit());
        }).detach();
    });
    outcome.replace(Ok(()))
}

#[test]
#[ignore = "requires a native display server"]
fn split_divider_and_wrapped_source_are_interactive() -> Result<(), Box<dyn std::error::Error>> {
    exercise_split_source(false)
}

#[test]
#[ignore = "requires a native display server"]
fn compact_minimap_tracks_wrapped_source() -> Result<(), Box<dyn std::error::Error>> {
    exercise_split_source(true)
}

fn exercise_split_source(minimap: bool) -> Result<(), Box<dyn std::error::Error>> {
    let (words, paragraphs) = if minimap { (40, 50) } else { (180, 150) };
    let text = format!(
        "{}\n\n{}",
        "groupe 👩‍💻 mot ".repeat(words),
        "A short paragraph.\n\n".repeat(paragraphs),
    );
    let document = Document::new(&text, None);
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = Bounds::centered(None, size(px(940.), px(620.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                window.set_rem_size(crate::dimensions::DEFAULT_REM_SIZE * 1.25);
                cx.new(move |cx| Workspace::new(Some(document), None, themes, None, window, cx))
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.code_minimap = minimap;
            workspace.change_mode(Mode::Split, window, cx);
            let root = cx.entity();
            let editor = workspace.active().editor.clone();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    let width = window.viewport_size().width;
                    let y = window.viewport_size().height / 2.;
                    let initial = editor.read(cx).scrollbar_position().0;
                    let press = move |x, count| {
                        PlatformInput::MouseDown(MouseDownEvent {
                            position: gpui::point(x, y),
                            button: MouseButton::Left,
                            click_count: count,
                            ..Default::default()
                        })
                    };
                    let release = move |x| {
                        PlatformInput::MouseUp(MouseUpEvent {
                            position: gpui::point(x, y),
                            button: MouseButton::Left,
                            ..Default::default()
                        })
                    };
                    let result = (|| {
                        let scrollbar = width / 2. - px(8.);
                        window.dispatch_event(press(scrollbar, 1), cx);
                        window.dispatch_event(release(scrollbar), cx);
                        if editor.read(cx).top_line() <= 0. {
                            return Err("clicking the Source rail did not scroll".to_owned());
                        }
                        if minimap {
                        let map = scrollbar - px(36.);
                        let source = editor.read(cx);
                        let viewport = source.viewport_bounds().unwrap();
                        let height = source.minimap_height(viewport.size.height);
                        if height >= viewport.size.height {
                            return Err("the minimap stretched to fill the viewport".to_owned());
                        }
                        let before = source.top_line();
                        let map_center = viewport.top() + height / 2.;
                        window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                            position: gpui::point(map, map_center),
                            button: MouseButton::Left,
                            click_count: 1,
                            ..Default::default()
                        }), cx);
                        window.dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent {
                                position: gpui::point(map, map_center + height * 0.25),
                                pressed_button: Some(MouseButton::Left),
                                ..Default::default()
                            }),
                            cx,
                        );
                        window.dispatch_event(release(map), cx);
                        if editor.read(cx).top_line() <= before {
                            return Err("dragging the minimap did not scroll Source".to_owned());
                        }
                            return Ok(None);
                        }
                        for key in ["end", "up"] {
                            window.dispatch_keystroke(
                                Keystroke::parse(key).map_err(|error| error.to_string())?,
                                cx,
                            );
                        }
                        let (line, column) = editor.read(cx).position();
                        if line != 0
                            || column == 0
                            || column >= text.lines().next().unwrap_or_default().chars().count()
                            || editor.read(cx).document().rope() != text.as_str()
                        {
                            return Err("Up did not move within the wrapped source line".to_owned());
                        }
                        let target = width * 0.68;
                        window.dispatch_event(press(width / 2., 1), cx);
                        window.dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent {
                                position: gpui::point(target, y),
                                pressed_button: Some(MouseButton::Left),
                                ..Default::default()
                            }),
                            cx,
                        );
                        window.dispatch_event(release(target), cx);
                        if (root.read(cx).split_ratio - 0.68).abs() > 0.01 {
                            return Err("dragging did not resize both panes".to_owned());
                        }
                        Ok(Some(target))
                    })();
                    let target = match result {
                        Ok(Some(target)) => target,
                        Ok(None) => {
                            *finished.borrow_mut() = Ok(());
                            cx.quit();
                            return;
                        }
                        Err(error) => {
                            *finished.borrow_mut() = Err(error);
                            cx.quit();
                            return;
                        }
                    };
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, cx| {
                            let checked = (|| {
                                if editor.read(cx).scrollbar_position().0 >= initial {
                                    return Err(
                                        "widening Source did not reduce the number of wrapped rows"
                                            .to_owned(),
                                    );
                                }
                                window.dispatch_event(press(target, 2), cx);
                                window.dispatch_event(release(target), cx);
                                if root.read(cx).split_ratio != 0.5 {
                                    return Err(
                                        "double-click did not reset the split to 50%".to_owned()
                                    );
                                }
                                editor.update(cx, |editor, cx| editor.scroll_to_line(0., cx));
                                root.update(cx, |workspace, cx| workspace.follow_source(0., cx));
                                Ok(())
                            })();
                            if checked.is_err() {
                                *finished.borrow_mut() = checked;
                                cx.quit();
                                return;
                            }
                            window.on_next_frame(move |window, _| {
                                window.on_next_frame(move |window, cx| {
                                    let pane = root.read(cx).active().reader.viewport_bounds();
                                    let rail = pane.right() - px(8.);
                                    window.dispatch_event(press(rail, 1), cx);
                                    window.dispatch_event(release(rail), cx);
                                    window.on_next_frame(move |window, _| {
                                        window.on_next_frame(move |window, cx| {
                                            if editor.read(cx).top_line() <= 40. {
                                                *finished.borrow_mut() = Err("the Reader rail did not reach unmeasured paragraphs and sync Source".to_owned());
                                                cx.quit();
                                                return;
                                            }
                                            window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                                                position: gpui::point(width / 4., y),
                                                delta: ScrollDelta::Pixels(gpui::point(px(0.), px(-100_000.))),
                                                ..Default::default()
                                            }), cx);
                                            window.on_next_frame(move |window, _| {
                                                window.on_next_frame(move |_, cx| {
                                                    *finished.borrow_mut() = check_split_scroll_end(root.read(cx), cx);
                                                    cx.quit();
                                                });
                                            });
                                        });
                                    });
                                });
                            });
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

fn check_split_scroll_end(workspace: &Workspace, cx: &App) -> Result<(), String> {
    let tab = workspace.active();
    let editor = tab.editor.read(cx);
    let viewport = tab.reader.viewport_bounds();
    let source_viewport = editor.viewport_bounds().ok_or("Source was not laid out")?;
    let visible_lines =
        source_viewport.size.height / crate::source::LINE_HEIGHT.to_pixels(workspace.rem_size);
    // The test document ends with short lines that each fit on a single visual row.
    let remaining_lines = editor.document().rope().len_lines() as f32 - editor.top_line();
    if (remaining_lines - visible_lines).abs() > 1. {
        return Err(
            "Source did not stop with the last lines at the bottom of the viewport".to_owned(),
        );
    }
    let last = tab.reader.bounds_for_item(tab.reader.item_count() - 1);
    if last.is_none_or(|bounds| (bounds.bottom() - viewport.bottom()).abs() > px(1.)) {
        return Err("Reader did not keep its last block at the bottom of the viewport".to_owned());
    }
    Ok(())
}

#[test]
#[ignore = "requires a native display server"]
fn disclosure_summaries_toggle_markdown_blocks_in_the_reader()
-> Result<(), Box<dyn std::error::Error>> {
    let document = Document::new(
        "# Notices\n\n<details>\n<summary>Licence Rust</summary>\n\n```text\nTerms\n```\n</details>\n\nAfter the licence.\n",
        None,
    );
    let code = document
        .ast()
        .blocks
        .iter()
        .position(|block| block.kind == BlockKind::CodeBlock)
        .ok_or("test fixture has no code block")?;
    let header = document
        .ast()
        .disclosures
        .at(code)
        .next()
        .ok_or("test fixture has no disclosure")?
        .start;
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let window = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(Some(document), None, themes, None, window, cx))
        });
        let Ok(handle) = window else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            use crate::reader::paint_probe;

            workspace.change_mode(Mode::Reader, window, cx);
            paint_probe::take();
            after_draw(window, move |window, cx| {
                let painted = paint_probe::take();
                let summary = painted.iter().find(|(row, _)| *row == header);
                let Some((_, bounds)) =
                    summary.filter(|_| !painted.iter().any(|(row, _)| *row == code))
                else {
                    *finished.borrow_mut() =
                        Err("the initial view should show only the summary of the section");
                    cx.quit();
                    return;
                };
                let hit = bounds.center();
                click_at(hit, MouseButton::Left, window, cx);
                after_draw(window, move |window, cx| {
                    if !paint_probe::take().iter().any(|(row, _)| *row == code) {
                        *finished.borrow_mut() =
                            Err("clicking the summary did not show the code block");
                        cx.quit();
                        return;
                    }
                    click_at(hit, MouseButton::Left, window, cx);
                    after_draw(window, move |_, cx| {
                        *finished.borrow_mut() =
                            if paint_probe::take().iter().any(|(row, _)| *row == code) {
                                Err("clicking the summary again did not hide the code block")
                            } else {
                                Ok(())
                            };
                        cx.quit();
                    });
                });
            });
        });
    });
    (*outcome.borrow()).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn reader_renders_nested_quotes_links_and_small_images() -> Result<(), Box<dyn std::error::Error>> {
    let text = concat!(
        "> [Outer](#destination)\n>\n",
        "> > [Inner](#destination)\n>\n",
        "> [Outer again](#destination)\n\n",
        "![Logo](logo.png \"MDen\")\n\n",
        "<a name=\"destination\"></a>\n",
    );
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("reader.md");
    fs::write(&path, text)?;
    fs::write(
        directory.path().join("logo.png"),
        include_bytes!("../../../../assets/icons/mden/mden-48.png"),
    )?;
    let document = Document::new(text, Some(path));
    let image = document
        .ast()
        .blocks
        .iter()
        .position(|block| text[block.byte_range.clone()].starts_with("![Logo]"))
        .ok_or("the fixture has no image")?;
    let outer = text.find("Outer").unwrap();
    let inner = text.find("Inner").unwrap();
    let outer_again = text.find("Outer again").unwrap();
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let window = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(Some(document), None, themes, None, window, cx))
        });
        let Ok(handle) = window else {
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            use crate::reader::paint_probe;

            workspace.change_mode(Mode::Reader, window, cx);
            paint_probe::clear_hits();
            after_draw(window, move |window, cx| window
                .spawn(cx, async move |cx| {
                    *finished.borrow_mut() = async {
                        let (link, rem) = cx.update(|window, cx| {
                            window.draw(cx).clear(cx);
                            let outer = paint_probe::hit(outer).ok_or("missing outer quote")?;
                            let inner = paint_probe::hit(inner).ok_or("missing nested quote")?;
                            let last = paint_probe::hit(outer_again).ok_or("missing final quote")?;
                            if !(inner.x > outer.x && last.x == outer.x && outer.y < inner.y && inner.y < last.y) {
                                return Err("the nested quote must be indented between the outer paragraphs");
                            }
                            Ok((inner, window.rem_size()))
                        }).map_err(|error| error.to_string())??;
                        crate::icons::tests::wait_for_tooltip(link, cx).await?;
                        cx.update(|window, cx| {
                            paint_probe::take();
                            window.refresh();
                            window.draw(cx).clear(cx);
                            let (_, bounds) = paint_probe::take().into_iter()
                                .find(|(row, _)| *row == image).ok_or("the image was outside the viewport")?;
                            if !(bounds.size.height > rem * 3. && bounds.size.height < rem * 6.) {
                                return Err("the image row should fit the 48-pixel logo and its padding");
                            }
                            Ok(())
                        }).map_err(|error| error.to_string())??;
                        Ok(())
                    }.await;
                    let _ = cx.update(|_, cx| cx.quit());
                })
                .detach());
        });
    });
    outcome.borrow().clone().map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn relative_markdown_links_open_and_reuse_tabs_from_the_rendered_pane()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("demo.md");
    let target = directory.path().join("SPECS.md");
    let text = "[Spécifications de MDen](SPECS.md)\n\n[Aller à la section](SPECS.md#section)\n";
    fs::write(&path, text)?;
    fs::write(&target, "# Spécifications\n\n## Section\n")?;
    let target = dunce::canonicalize(target)?;
    let document = Document::new(text, Some(path));
    let first = text.find("Spécifications").unwrap();
    let second = text.find("Aller").unwrap();
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let window = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(Some(document), None, themes, None, window, cx))
        });
        let Ok(handle) = window else {
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            use crate::reader::paint_probe;

            let source = workspace.selected;
            let weak = cx.weak_entity();
            paint_probe::clear_hits();
            after_draw(window, move |window, cx| {
                let Some(hit) = paint_probe::hit(first) else {
                    *finished.borrow_mut() = Err("the relative link in Reader is not clickable");
                    cx.quit();
                    return;
                };
                click_at(hit, MouseButton::Left, window, cx);
                after_draw(window, move |window, cx| {
                    let opened = weak.update(cx, |workspace, cx| {
                        if workspace.active().editor.read(cx).document().path() != Some(target.as_path()) {
                            return None;
                        }
                        workspace.select_tab(source, window, cx);
                        workspace.change_mode(Mode::Split, window, cx);
                        Some(workspace.tabs.len())
                    }).ok().flatten();
                    let Some(tab_count) = opened else {
                        *finished.borrow_mut() = Err("the relative link did not open SPECS.md");
                        cx.quit();
                        return;
                    };
                    paint_probe::clear_hits();
                    after_draw(window, move |window, cx| {
                        let Some(hit) = paint_probe::hit(second) else {
                            *finished.borrow_mut() = Err("the relative link in Split is not clickable");
                            cx.quit();
                            return;
                        };
                        click_at(hit, MouseButton::Left, window, cx);
                        after_draw(window, move |_, cx| {
                            *finished.borrow_mut() = weak.update(cx, |workspace, cx| {
                                let editor = workspace.active().editor.read(cx);
                                if editor.document().path() == Some(target.as_path())
                                    && editor.position().0 == 2
                                    && workspace.tabs.len() == tab_count
                                    && workspace.mode == Mode::Split
                                {
                                    Ok(())
                                } else {
                                    Err("the link in Split did not reuse the tab and jump to its heading")
                                }
                            }).unwrap_or(Err("the workspace closed before navigation"));
                            cx.quit();
                        });
                    });
                });
            });
        });
    });
    (*outcome.borrow()).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn raw_html_styles_render_and_links_jump_to_custom_anchors()
-> Result<(), Box<dyn std::error::Error>> {
    let text = format!(
        "[Jump](#destination) from H<sub>2</sub>O and x<sup>2</sup>.<br><ins>Next line</ins>.\n\n{}<a name=\"destination\"></a>\n\nDestination.\n",
        "A paragraph before the destination.\n\n".repeat(45)
    );
    let document = Document::new(&text, None);
    let line = document
        .ast()
        .anchor_line("destination")
        .ok_or("missing named anchor")?;
    check_reader_navigation(document, 1, line)
}

#[test]
#[ignore = "requires a native display server"]
fn reader_navigates_from_a_callout_to_a_footnote() -> Result<(), Box<dyn std::error::Error>> {
    let text = format!(
        "> [!TIP]\n> See this[^ref].\n>\n> ### Heading\n>\n> | A | B |\n> | --- | --- |\n> | 1 | 2 |\n>\n> ```rust\n> fn run() {{}}\n> ```\n\n{}[^ref]: Definition.\n",
        "More text.\n\n".repeat(45)
    );
    let document = Document::new(&text, None);
    let line = document.ast().blocks.last().unwrap().line_range.start;
    check_reader_navigation(document, text.find("[^ref]").unwrap(), line)
}

fn check_reader_navigation(
    document: Document,
    offset: usize,
    line: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let window = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(Some(document), None, themes, None, window, cx))
        });
        let Ok(handle) = window else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            use crate::reader::paint_probe;

            workspace.change_mode(Mode::Reader, window, cx);
            paint_probe::clear_hits();
            let weak = cx.weak_entity();
            after_draw(window, move |window, cx| {
                let Some(hit) = paint_probe::hit(offset) else {
                    *finished.borrow_mut() = Err("the reader did not paint the link");
                    cx.quit();
                    return;
                };
                click_at(hit, MouseButton::Left, window, cx);
                after_draw(window, move |_, cx| {
                    *finished.borrow_mut() = weak
                        .update(cx, |workspace, cx| {
                            let tab = workspace.active();
                            let editor = tab.editor.read(cx);
                            let top = scroll::for_block(editor.document(), tab.reader_anchor());
                            if editor.position().0 == line && top.is_some_and(|top| top > 40.) {
                                Ok(())
                            } else {
                                Err("the reader did not navigate to the target line")
                            }
                        })
                        .unwrap_or(Err("the workspace closed before navigation"));
                    cx.quit();
                });
            });
        });
    });
    (*outcome.borrow()).map_err(Into::into)
}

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
    application().run(move |cx| {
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
                            let painted = crate::reader::paint_probe::take();
                            if !painted.iter().any(|(index, bounds)| {
                                *index == code_item && bounds.left() >= split - px(1.)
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
                            workspace.tabs[workspace.selected].scroll_reader(anchor, cx);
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
                            workspace.open_path(other, window, cx);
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
fn auto_save_handles_inactive_tabs_and_external_changes() -> Result<(), Box<dyn std::error::Error>>
{
    fn edit(tab: &Tab, text: &str, cx: &mut App) -> Result<(), mden_core::EditError> {
        tab.editor.update(cx, |editor, cx| {
            let document = editor.document_mut();
            document.apply_edit(0..document.rope().len_bytes(), text)?;
            cx.notify();
            Ok(())
        })
    }

    let directory = tempfile::tempdir()?;
    let path = dunce::canonicalize(directory.path())?.join("note.md");
    fs::write(&path, "Original\r\n")?;
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(
        Err("the window did not finish drawing".into()),
    ));
    let finished = outcome.clone();
    application().run(move |cx| {
        let opened = path.clone();
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                let document = Document::new("Original\r\n", Some(opened));
                let mut workspace = Workspace::new(Some(document), None, themes, None, window, cx);
                workspace.open_new_tab(window, cx);
                workspace
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            let result = async {
                handle.update(cx, |workspace, _, cx| {
                    edit(&workspace.tabs[0], "Edited\n", cx)
                })??;
                if fs::read(&path)? != b"Original\r\n" {
                    return Err("auto-save wrote before the edit delay".into());
                }
                let delay = AUTO_SAVE_DELAY + Duration::from_millis(250);
                cx.background_executor().timer(delay).await;
                handle.update(
                    cx,
                    |workspace, _, cx| -> Result<(), Box<dyn std::error::Error>> {
                        if workspace.selected != 1
                            || workspace.tabs[0].editor.read(cx).document().is_dirty()
                            || fs::read(&path)? != b"Edited\r\n"
                        {
                            return Err(
                                "auto-save did not preserve the inactive tab and its line endings"
                                    .into(),
                            );
                        }
                        edit(&workspace.tabs[0], "Local draft\n", cx)?;
                        fs::write(&path, "External change\r\n")?;
                        Ok(())
                    },
                )??;
                cx.background_executor().timer(delay).await;
                handle.update(cx, |workspace, _, cx| {
                    let tab = &workspace.tabs[0];
                    if !tab.editor.read(cx).document().is_dirty()
                        || tab.disk.as_ref().is_none_or(|change| !change.visible)
                        || fs::read(&path)? != b"External change\r\n"
                    {
                        return Err(
                            "auto-save did not preserve the local draft and external change".into(),
                        );
                    }
                    Ok(())
                })?
            }
            .await;
            let _ = cx.update(|cx| {
                *finished.borrow_mut() =
                    result.map_err(|error: Box<dyn std::error::Error>| error.to_string());
                cx.quit();
            });
        })
        .detach();
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_title_bar_opens_home_and_saves_with_auto_save_off() -> Result<(), Box<dyn std::error::Error>>
{
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("note.md");
    fs::write(&path, "Original\r\n")?;
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let opened = path.clone();
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                let mut workspace = Workspace::new(None, None, themes, None, window, cx);
                let document = Document::from_draft("Edited\r\n", "Original\r\n", Some(opened));
                workspace.add_tab(document, Mode::Source, window, cx);
                workspace
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                let origin = WindowFrame::new(window).content_bounds(window).origin;
                let title_button = |offset| {
                    point(
                        origin.x + rems(offset).to_pixels(window.rem_size()),
                        origin.y + BAR_HEIGHT.to_pixels(window.rem_size()) / 2.,
                    )
                };
                let home = title_button(11.);
                let save = title_button(13.25);
                let workspace = root.read(cx);
                let id = workspace.active().id();
                click_at(save, MouseButton::Left, window, cx);
                if fs::read(&path).is_ok_and(|text| text == b"Original\r\n") {
                    root.update(cx, |workspace, cx| {
                        workspace.auto_save = false;
                        cx.notify();
                    });
                    after_draw(window, move |window, cx| {
                        click_at(save, MouseButton::Left, window, cx);
                        let document = root.read(cx).active().editor.read(cx).document();
                        if document.is_dirty()
                            || !fs::read(&path).is_ok_and(|text| text == b"Edited\r\n")
                        {
                            *finished.borrow_mut() =
                                Err("the title bar button did not save the active document");
                            cx.quit();
                            return;
                        }
                        click_at(home, MouseButton::Left, window, cx);
                        let workspace = root.read(cx);
                        if !workspace.showing_welcome()
                            || workspace.tabs.len() != 1
                            || workspace.active().id() != id
                        {
                            *finished.borrow_mut() =
                                Err("Home did not show the welcome page without adding a tab");
                            cx.quit();
                            return;
                        }
                        after_draw(window, move |window, cx| {
                            let tab = root
                                .read(cx)
                                .tab_scroll
                                .bounds_for_item(0)
                                .unwrap()
                                .center();
                            click_at(tab, MouseButton::Left, window, cx);
                            if root.read(cx).showing_welcome() {
                                *finished.borrow_mut() =
                                    Err("selecting the original tab did not leave Home");
                                cx.quit();
                                return;
                            }
                            click_at(home, MouseButton::Left, window, cx);
                            after_draw(window, move |window, cx| {
                                activate_welcome_item(3, window, cx);
                                let workspace = root.read(cx);
                                *finished.borrow_mut() = if workspace.tabs.len() == 2
                                    && workspace.tabs[0].id() == id
                                    && !workspace.showing_welcome()
                                    && workspace
                                        .active()
                                        .editor
                                        .read(cx)
                                        .document()
                                        .path()
                                        .is_none()
                                {
                                    Ok(())
                                } else {
                                    Err("New document did not open an untitled document from Home")
                                };
                                cx.quit();
                            });
                        });
                    });
                } else {
                    *finished.borrow_mut() = Err("the title bar saved while auto-save was on");
                    cx.quit();
                }
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_title_bar_settings_switch_accepts_mouse_and_keyboard()
-> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let space = Keystroke::parse("space")?;
    let tab = Keystroke::parse("tab")?;
    let escape = Keystroke::parse("escape")?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_decorations: Some(WindowDecorations::Client),
                ..Default::default()
            },
            move |window, cx| cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx)),
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            window.on_next_frame(move |window, cx| {
                let inset = window.client_inset().unwrap_or_default();
                let bar_height = BAR_HEIGHT.to_pixels(window.rem_size());
                let trigger = gpui::point(inset + px(26.), inset + bar_height / 2.);
                click_at(trigger, MouseButton::Left, window, cx);
                if !root.read(cx).settings_open {
                    *finished.borrow_mut() = Err("clicking MDen did not open settings");
                    cx.quit();
                    return;
                }
                window.on_next_frame(move |window, cx| {
                    let row = gpui::point(trigger.x, inset + bar_height + rems(2.375).to_pixels(window.rem_size()));
                    click_at(row, MouseButton::Left, window, cx);
                    let result = if root.read(cx).markdown_completion || !root.read(cx).settings_open {
                        Err("the settings row did not disable completion")
                    } else {
                        window.dispatch_keystroke(space.clone(), cx);
                        window.dispatch_keystroke(tab.clone(), cx);
                        window.dispatch_keystroke(space.clone(), cx);
                        if root.read(cx).spell_check {
                            *finished.borrow_mut() = Err("keyboard activation did not disable spell checking");
                            cx.quit();
                            return;
                        }
                        window.dispatch_keystroke(tab.clone(), cx);
                        window.dispatch_keystroke(space.clone(), cx);
                        if root.read(cx).auto_save {
                            *finished.borrow_mut() = Err("keyboard activation did not disable auto-save");
                            cx.quit();
                            return;
                        }
                        let auto_save_row = gpui::point(trigger.x, row.y + rems(4.).to_pixels(window.rem_size()));
                        click_at(auto_save_row, MouseButton::Left, window, cx);
                        window.dispatch_keystroke(tab, cx);
                        window.dispatch_keystroke(space, cx);
                        if !root.read(cx).code_minimap {
                            *finished.borrow_mut() = Err("keyboard activation did not enable the minimap");
                            cx.quit();
                            return;
                        }
                        window.dispatch_keystroke(escape, cx);
                        let workspace = root.read(cx);
                        if !workspace.markdown_completion || workspace.spell_check || !workspace.auto_save || workspace.settings_open || !workspace.focus.is_focused(window) {
                            Err("keyboard activation or dismissal did not restore the expected state")
                        } else {
                            Ok(())
                        }
                    };
                    *finished.borrow_mut() = result;
                    cx.quit();
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires native client-side window decorations"]
fn the_client_frame_follows_maximize_and_restore() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(600.), px(480.)), cx)),
                window_decorations: Some(WindowDecorations::Client),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            window
                .spawn(cx, async move |cx| {
                    let result = async {
                        for (step, maximized) in [false, true, false].into_iter().enumerate() {
                            let mut drawn = false;
                            for _ in 0..60 {
                                cx.background_executor()
                                    .timer(Duration::from_millis(25))
                                    .await;
                                drawn = cx
                                    .update(|window, cx| {
                                        let inset = window.client_inset().unwrap_or_default();
                                        let tabs = root.read(cx).tab_scroll.bounds();
                                        let title_height = BAR_HEIGHT.to_pixels(window.rem_size());
                                        let positioned = if maximized {
                                            (tabs.left() - title_height * 0.5).abs() <= px(1.)
                                                && tabs.top() == title_height
                                        } else {
                                            inset > px(0.)
                                                && tabs.left() > inset
                                                && tabs.top() > title_height + inset
                                        };
                                        window.is_maximized() == maximized && positioned
                                    })
                                    .map_err(|error| error.to_string())?;
                                if drawn {
                                    break;
                                }
                            }
                            if !drawn {
                                return Err(format!(
                                    "the frame did not follow window state at step {step}"
                                ));
                            }
                            if step < 2 {
                                cx.update(|window, _| window.zoom_window())
                                    .map_err(|error| error.to_string())?;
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

#[test]
#[ignore = "requires a native display server"]
fn the_language_dropdown_switches_and_restores_the_interface_language()
-> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.toml");
    let enter = Keystroke::parse("enter")?;
    let down = Keystroke::parse("down")?;
    let escape = Keystroke::parse("escape")?;
    let outcome = Rc::new(RefCell::new(
        Err("the window did not finish drawing".into()),
    ));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                let mut workspace = Workspace::new(None, None, themes, None, window, cx);
                I18n::set_language(Language::English, cx);
                workspace.enable_session(path, None, window, cx);
                workspace.open_settings(window, cx);
                workspace
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            window.on_next_frame(move |window, cx| {
                let inset = window.client_inset().unwrap_or_default();
                let menu_top = inset + BAR_HEIGHT.to_pixels(window.rem_size());
                let row = |offset| {
                    gpui::point(
                        inset + px(26.),
                        menu_top + rems(offset).to_pixels(window.rem_size()),
                    )
                };
                let option = row(12.5);
                click_at(row(10.375), MouseButton::Left, window, cx);
                if root.read(cx).settings_selection
                    != Some(settings::SettingsChoice::Language(Language::English))
                {
                    *finished.borrow_mut() =
                        Err("clicking the language row did not open the dropdown".into());
                    cx.quit();
                    return;
                }
                window.on_next_frame(move |window, cx| {
                    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                        click_at(option, MouseButton::Left, window, cx);
                        if I18n::get(cx).text(Message::Settings).as_str() != "Réglages"
                            || root.read(cx).settings_selection.is_some()
                        {
                            return Err(
                                "selecting Français did not translate and close the dropdown"
                                    .into(),
                            );
                        }
                        window.dispatch_keystroke(enter.clone(), cx);
                        window.dispatch_keystroke(down, cx);
                        window.dispatch_keystroke(enter, cx);
                        if I18n::get(cx).text(Message::Settings).as_str() != "Settings" {
                            return Err("keyboard selection did not restore English".into());
                        }
                        window.dispatch_keystroke(escape, cx);
                        if root.read(cx).settings_open || !root.read(cx).focus.is_focused(window) {
                            return Err("Escape did not dismiss settings and restore focus".into());
                        }
                        root.update(cx, |workspace, cx| {
                            I18n::set_language(Language::French, cx);
                            workspace.picker = Some(Picker::Commands);
                            workspace.query.update(cx, |query, cx| {
                                query.set_document(Document::new("réglages", None), cx);
                            });
                            workspace.update_matches(cx);
                            if !workspace.matches.iter().any(|&index| {
                                matches!(
                                    super::export::COMMANDS[index].1,
                                    super::export::Command::Settings
                                )
                            }) {
                                return Err(
                                    "the command palette did not search the French command".into(),
                                );
                            }
                            workspace.picker = None;
                            workspace.persist_session(window, cx)?;
                            let path = workspace
                                .session_path
                                .clone()
                                .ok_or("missing session path")?;
                            let session = Session::load(&path)?;
                            I18n::set_language(Language::English, cx);
                            workspace.enable_session(path, session, window, cx);
                            if I18n::get(cx).language() != Language::French {
                                return Err("the saved language preference was not restored".into());
                            }
                            Ok(())
                        })
                    })();
                    *finished.borrow_mut() = result.map_err(|error| error.to_string());
                    cx.quit();
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn markdown_typing_shortcuts_work_in_code_and_live_preview()
-> Result<(), Box<dyn std::error::Error>> {
    const MARKDOWN: &str = "9. Été\r\n";

    let themes = Themes::load()?;
    let enter = Keystroke::parse("enter")?;
    let undo = Keystroke::parse("ctrl-z")?;
    let plain = Keystroke::parse("shift-enter")?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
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
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.change_mode(Mode::Split, window, cx);
            let root = cx.entity();
            let editor = workspace.active().editor.clone();
            let live_editor = editor.clone();
            let settings = root.clone();
            let verify = move |window: &mut Window, cx: &mut App| {
                let caret = MARKDOWN.len() - 2;
                editor.update(cx, |source, cx| source.activate_at(caret, window, cx));
                window.dispatch_keystroke(enter.clone(), cx);
                if editor.read(cx).document().rope() != "9. Été\r\n10. \r\n"
                    || editor.read(cx).position() != (1, 4)
                {
                    return Err("Enter did not place the caret after the next item");
                }
                window.dispatch_keystroke(undo.clone(), cx);
                if editor.read(cx).document().rope() != MARKDOWN {
                    return Err("undo did not restore the list in one step");
                }
                editor.update(cx, |source, cx| source.activate_at(caret, window, cx));
                window.dispatch_keystroke(plain.clone(), cx);
                if editor.read(cx).document().rope() != "9. Été\r\n\r\n" {
                    return Err("Shift+Enter did not insert a plain line break");
                }
                window.dispatch_keystroke(undo.clone(), cx);
                editor.update(cx, |source, cx| {
                    source.activate_at(MARKDOWN.len(), window, cx)
                });
                for (key, suffix, column) in [
                    ("*", "*", 1),
                    ("*", "****", 2),
                    ("backspace", "", 0),
                    ("*", "*", 1),
                    ("*", "****", 2),
                    ("*", "***", 3),
                    ("ctrl-z", "****", 2),
                    ("ctrl-z", "*", 1),
                    ("*", "****", 2),
                    ("e->é", "**é**", 3),
                    ("*", "**é**", 4),
                    ("*", "**é**", 5),
                ] {
                    window.dispatch_keystroke(
                        Keystroke::parse(key).map_err(|_| "invalid test key")?,
                        cx,
                    );
                    let source = editor.read(cx);
                    if source.document().rope() != format!("{MARKDOWN}{suffix}").as_str()
                        || source.position() != (1, column)
                    {
                        return Err("bold delimiter pairing produced unexpected text or caret");
                    }
                }
                const INTRO: &str = "Intro\r\n\r\n";
                for (keys, trigger, expected, position) in [
                    (
                        &["`", "`", "`", "r", "s", "enter"][..],
                        "```rs",
                        "```rs\r\n\r\n```",
                        (3, 0),
                    ),
                    (
                        &["|", "|", "enter"][..],
                        "||",
                        "| Column 1 | Column 2 | Column 3 |\r\n| -------- | -------- | -------- |\r\n| Text     | Text     | Text     |\r\n| Text     | Text     | Text     |",
                        (2, 10),
                    ),
                ] {
                    editor.update(cx, |source, cx| {
                        source.set_document(Document::new(INTRO, None), cx);
                        source.activate_at(INTRO.len(), window, cx);
                    });
                    for &key in keys {
                        window.dispatch_keystroke(
                            Keystroke::parse(key).map_err(|_| "invalid test key")?,
                            cx,
                        );
                    }
                    let source = editor.read(cx);
                    if source.document().rope() != format!("{INTRO}{expected}").as_str()
                        || source.position() != position
                    {
                        eprintln!(
                            "{trigger:?} produced {:?} at {:?}",
                            source.document().rope().to_string(),
                            source.position()
                        );
                        return Err(
                            "Enter did not expand the typed block template with the expected caret",
                        );
                    }
                    if trigger == "||" {
                        window.dispatch_keystroke(Keystroke::parse("x").map_err(|_| "invalid test key")?, cx);
                        let updated = expected.replacen("Column 1", "x", 1);
                        if editor.read(cx).document().rope() != format!("{INTRO}{updated}").as_str() {
                            return Err("typing did not replace the first table placeholder");
                        }
                        window.dispatch_keystroke(undo.clone(), cx);
                    }
                    window.dispatch_keystroke(undo.clone(), cx);
                    if editor.read(cx).document().rope() != format!("{INTRO}{trigger}").as_str() {
                        return Err("undo did not restore the typed block trigger in one step");
                    }
                }
                let headings = "# Guide\n\n[Jump](#gu)";
                editor.update(cx, |source, cx| {
                    source.set_document(Document::new(headings, None), cx);
                    source.activate_at(headings.len() - 1, window, cx);
                });
                for key in ["ctrl-space", "tab"] {
                    window.dispatch_keystroke(
                        Keystroke::parse(key).map_err(|_| "invalid test key")?,
                        cx,
                    );
                }
                if editor.read(cx).document().rope() != "# Guide\n\n[Jump](#guide)" {
                    return Err("Tab did not accept the heading suggestion");
                }
                settings.update(cx, |workspace, cx| workspace.toggle_markdown_completion(cx));
                let task = "- [x] Done";
                editor.update(cx, |source, cx| {
                    source.set_document(Document::new(task, None), cx);
                    source.activate_at(task.len(), window, cx);
                });
                for key in ["enter", "*", "*"] {
                    window.dispatch_keystroke(
                        Keystroke::parse(key).map_err(|_| "invalid test key")?,
                        cx,
                    );
                }
                if editor.read(cx).document().rope() != "- [x] Done\n- [ ] **" {
                    return Err(
                        "completion setting did not leave task continuation active and pairing off",
                    );
                }
                editor.update(cx, |source, cx| {
                    source.set_document(Document::new(MARKDOWN, None), cx);
                    source.activate_at(MARKDOWN.len() - 2, window, cx);
                });
                window.dispatch_keystroke(enter.clone(), cx);
                if editor.read(cx).document().rope() != "9. Été\r\n10. \r\n" {
                    return Err("turning completion off disabled ordered list continuation");
                }
                editor.update(cx, |source, cx| {
                    source.set_document(Document::new("```rs", None), cx);
                    source.activate_at("```rs".len(), window, cx);
                });
                window.dispatch_keystroke(enter.clone(), cx);
                if editor.read(cx).document().rope() != "```rs\n" {
                    return Err("turning completion off still expanded a code fence");
                }
                settings.update(cx, |workspace, cx| workspace.toggle_markdown_completion(cx));
                Ok(())
            };
            window.on_next_frame(move |window, cx| {
                if let Err(error) = verify(window, cx) {
                    *finished.borrow_mut() = Err(error);
                    cx.quit();
                    return;
                }
                root.update(cx, |workspace, cx| {
                    workspace.change_mode(Mode::LivePreview, window, cx)
                });
                live_editor.update(cx, |source, cx| {
                    source.set_document(Document::new(MARKDOWN, None), cx);
                    source.activate_at(MARKDOWN.len() - 2, window, cx);
                });
                window.on_next_frame(move |window, cx| {
                    *finished.borrow_mut() = verify(window, cx);
                    cx.quit();
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn local_file_completion_loads_and_accepts_a_popup_row() -> Result<(), Box<dyn std::error::Error>> {
    const MARKDOWN: &str = "[Guide](gu)";

    fn wait_for_menu(
        frames: usize,
        editor: Entity<SourceEditor>,
        finished: Rc<RefCell<Result<(), &'static str>>>,
        window: &Window,
    ) {
        window.on_next_frame(move |window, cx| {
            if let Some(anchor) = editor.read(cx).completion_anchor() {
                window.on_next_frame(move |window, cx| {
                    click_at(
                        gpui::point(anchor.left() + px(10.), anchor.bottom() + px(12.)),
                        MouseButton::Left,
                        window,
                        cx,
                    );
                    *finished.borrow_mut() = if editor.read(cx).document().rope()
                        == "[Guide](Guide%20local.md)"
                    {
                        Ok(())
                    } else {
                        Err("clicking the suggestion did not insert the escaped relative file path")
                    };
                    cx.quit();
                });
            } else if frames > 0 {
                wait_for_menu(frames - 1, editor, finished, window);
            } else {
                *finished.borrow_mut() = Err("the local file completion popup did not appear");
                cx.quit();
            }
        });
    }

    let files = tempfile::tempdir()?;
    let path = files.path().join("Current.md");
    fs::write(&path, MARKDOWN)?;
    fs::write(files.path().join("Guide local.md"), "# Guide")?;
    let themes = Themes::load()?;
    let complete = Keystroke::parse("ctrl-space")?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                Workspace::new(
                    Some(Document::new(MARKDOWN, Some(path))),
                    None,
                    themes,
                    None,
                    window,
                    cx,
                )
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.change_mode(Mode::Source, window, cx);
            let editor = workspace.active().editor.clone();
            window.on_next_frame(move |window, cx| {
                editor.update(cx, |source, cx| {
                    source.activate_at(MARKDOWN.len() - 1, window, cx)
                });
                window.dispatch_keystroke(complete, cx);
                wait_for_menu(60, editor, finished, window);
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
        "# Heading\n\nSome **bold**, `iiiiiiii` and [a link](example).\n\n- [X] Done\n- [ ] Next\n";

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
    application().run(move |cx| {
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
                        return Err("Ctrl+4 did not select Visual Editing".to_owned());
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
                        let code = "`iiiiiiii`";
                        let start = MARKDOWN.find(code).ok_or("missing code span")?;
                        let left = crate::reader::paint_probe::hit(start)
                            .ok_or("inline code did not paint")?;
                        let right = crate::reader::paint_probe::hit(start + code.len())
                            .ok_or("text after inline code did not paint")?;
                        let text_system = window.text_system();
                        let interface = gpui::font(crate::theme::INTERFACE_FONT);
                        let code = gpui::font(crate::theme::MONOSPACE);
                        for requested in [&interface, &code] {
                            let id = text_system.resolve_font(requested);
                            if text_system.get_font_for_id(id).as_ref() != Some(requested) {
                                return Err(format!("{} did not load", requested.family));
                            }
                        }
                        let font = text_system.resolve_font(&code);
                        let narrow = text_system.layout_width(font, window.rem_size(), 'i');
                        let wide = text_system.layout_width(font, window.rem_size(), 'W');
                        if narrow <= px(0.) || (narrow - wide).abs() > px(0.01)
                            || (right.x - left.x - narrow * 8.).abs() > px(1.)
                        {
                            return Err("inline code did not render in a monospace font".to_owned());
                        }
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

#[test]
#[ignore = "requires a native display server"]
fn middle_click_closes_inactive_tabs_in_both_layouts() -> Result<(), Box<dyn std::error::Error>> {
    fn check(
        root: &Entity<Workspace>,
        active: EntityId,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        let workspace = root.read(cx);
        let target = workspace
            .tab_scroll
            .bounds_for_item(0)
            .ok_or("first tab was not laid out")?
            .center()
            + workspace.tab_scroll.offset();
        let count = workspace.tabs.len();
        click_at(target, MouseButton::Right, window, cx);
        if root.read(cx).tabs.len() != count {
            return Err("right-click closed a tab");
        }
        click_at(target, MouseButton::Middle, window, cx);
        let workspace = root.read(cx);
        if workspace.tabs.len() != count - 1 || workspace.active().id() != active {
            return Err("middle-click did not close the inactive tab");
        }
        Ok(())
    }

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            for title in ["# First", "# Second", "# Third"] {
                workspace.add_tab(Document::new(title, None), Mode::Reader, window, cx);
            }
            let active = workspace.active().id();
            let root = cx.entity();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    if let Err(message) = check(&root, active, window, cx) {
                        *finished.borrow_mut() = Err(message);
                        cx.quit();
                        return;
                    }
                    root.update(cx, |workspace, cx| {
                        workspace.set_tab_position(TabPosition::Left, cx)
                    });
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, cx| {
                            *finished.borrow_mut() = check(&root, active, window, cx);
                            cx.quit();
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn swapping_split_panes_also_reorders_the_status_bar_modes()
-> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = WindowBounds::centered(None, size(px(620.), px(420.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| {
                    let document = Document::new("# Swappable panes", None);
                    Workspace::new(Some(document), None, themes, None, window, cx)
                })
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.change_mode(Mode::Split, window, cx);
            let root = cx.entity();
            // Give the toolbar a frame to measure its width and one to lay out the arrows.
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |window, cx| {
                        let workspace = root.read(cx);
                        let active = workspace.active();
                        let Some(source) = active.editor.read(cx).viewport_bounds() else {
                            *finished.borrow_mut() = Err("Source was not laid out");
                            cx.quit();
                            return;
                        };
                        let reader = active.reader.viewport_bounds();
                        if source.left() >= reader.left() {
                            *finished.borrow_mut() = Err("Source should be on the left by default");
                            cx.quit();
                            return;
                        }
                        let rem_size = window.rem_size();
                        let bar_height = BAR_HEIGHT.to_pixels(rem_size);
                        let toolbar = workspace.markdown_toolbar_scroll.bounds();
                        if !workspace.markdown_toolbar_strip.arrows().overflow
                            || (toolbar.size.height - bar_height).abs() > px(1.)
                        {
                            *finished.borrow_mut() =
                                Err("the narrow toolbar was not a scrollable row");
                            cx.quit();
                            return;
                        }
                        let separator = (RULE_WIDTH + rems(0.375)).to_pixels(rem_size);
                        let status_button = move |index: f32, separators: f32| {
                            gpui::point(
                                source.left() + bar_height * (index + 0.5) + separator * separators,
                                source.bottom() + px(3.),
                            )
                        };
                        click_at(status_button(7., 2.), MouseButton::Left, window, cx);
                        window.on_next_frame(move |window, _| {
                            window.on_next_frame(move |window, cx| {
                                let active = root.read(cx).active();
                                let swapped_reader = active.reader.viewport_bounds();
                                let swapped_source = active.editor.read(cx).viewport_bounds();
                                if swapped_reader.left() != source.left()
                                    || swapped_source
                                        .is_none_or(|bounds| bounds.left() != reader.left())
                                {
                                    *finished.borrow_mut() =
                                        Err("the panes did not swap around the divider");
                                    cx.quit();
                                    return;
                                }
                                click_at(status_button(3., 1.), MouseButton::Left, window, cx);
                                *finished.borrow_mut() = if root.read(cx).mode == Mode::Reader {
                                    Ok(())
                                } else {
                                    Err("Reader was not the first mode after the swap")
                                };
                                cx.quit();
                            });
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_markdown_toolbar_scrolls_smoothly_and_disables_arrows_at_the_ends()
-> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(
        Err("the window did not finish drawing".into()),
    ));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = WindowBounds::centered(None, size(px(500.), px(480.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            let result = async {
                handle.update(cx, |workspace, window, cx| {
                    workspace.change_mode(Mode::Source, window, cx)
                })?;
                let timer = cx.background_executor().clone();
                timer.timer(Duration::from_millis(240)).await;
                let (scroll, strip) = handle.update(cx, |workspace, _, _| {
                    (
                        workspace.markdown_toolbar_scroll.clone(),
                        workspace.markdown_toolbar_strip.clone(),
                    )
                })?;
                let start = strip.arrows();
                if !start.overflow || start.back || !start.forward {
                    return Err("only the forward arrow should be enabled at the start".into());
                }
                let viewport = scroll.bounds();
                let (step, reduced) = cx.update_window(handle.into(), |_, window, cx| {
                    let step = BAR_HEIGHT.to_pixels(window.rem_size());
                    let right = point(viewport.right() + step / 2., viewport.center().y);
                    click_at(right, MouseButton::Left, window, cx);
                    (step, cx.reduce_motion())
                })?;
                if !reduced && scroll.offset().x != px(0.) {
                    return Err("the forward arrow jumped before the first frame".into());
                }
                timer.timer(Duration::from_millis(260)).await;
                if (scroll.offset().x + step).abs() > px(1.) || !strip.arrows().back {
                    return Err("the forward arrow did not reveal one tool width".into());
                }
                cx.update_window(handle.into(), |_, window, cx| {
                    send_scroll(
                        window,
                        cx,
                        viewport.center(),
                        ScrollDelta::Lines(point(0., -1000.)),
                    );
                })?;
                if !reduced && (scroll.offset().x + step).abs() > px(1.) {
                    return Err("the mouse wheel jumped before the first frame".into());
                }
                timer.timer(Duration::from_millis(260)).await;
                let end = strip.arrows();
                if (scroll.offset().x + scroll.max_offset().x).abs() > px(1.)
                    || !end.back
                    || end.forward
                {
                    return Err("only the back arrow should be enabled at the end".into());
                }
                cx.update_window(handle.into(), |_, window, cx| {
                    send_scroll(
                        window,
                        cx,
                        viewport.center(),
                        ScrollDelta::Pixels(point(px(15.), px(0.))),
                    );
                })?;
                if (scroll.offset().x + scroll.max_offset().x - px(15.)).abs() > px(1.) {
                    return Err("precise scroll did not move the tools immediately".into());
                }
                cx.update_window(handle.into(), |_, window, cx| {
                    let grip = point(viewport.left() - step * 1.25, viewport.center().y);
                    drag(grip, grip + point(px(50.), px(120.)), window, cx);
                })?;
                timer.timer(Duration::from_millis(120)).await;
                let position = handle.update(cx, |workspace, _, _| workspace.toolbar_position)?;
                if position[0] != 0.5
                    || !(0. ..1.).contains(&position[1])
                    || (scroll.bounds().top() - viewport.top() - px(120.)).abs() > px(1.)
                {
                    return Err(
                        "dragging the toolbar in a narrow pane lost its relative position".into(),
                    );
                }
                Ok::<_, Box<dyn std::error::Error>>(())
            }
            .await;
            *finished.borrow_mut() = result;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outcome.replace(Ok(()))
}

#[test]
#[ignore = "requires a native display server"]
fn docked_toolbar_slides_left_without_detaching() -> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = WindowBounds::centered(None, size(px(1200.), px(480.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.change_mode(Mode::Source, window, cx);
            let root = cx.entity();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    let scroll = root.read(cx).markdown_toolbar_scroll.clone();
                    let before = scroll.bounds();
                    let grip = point(
                        before.left() - BAR_HEIGHT.to_pixels(window.rem_size()) / 4.,
                        before.center().y,
                    );
                    drag(grip, grip + point(px(-80.), px(2.)), window, cx);
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |_, cx| {
                            let after = scroll.bounds();
                            *finished.borrow_mut() =
                                if (after.left() - before.left() + px(80.)).abs() <= px(1.)
                                    && after.top() == before.top()
                                    && root.read(cx).toolbar_position[1] == 0.
                                {
                                    Ok(())
                                } else {
                                    Err("the docked toolbar did not slide left")
                                };
                            cx.quit();
                        });
                    });
                });
            });
        });
    });
    Ok(outcome.replace(Ok(()))?)
}

#[test]
#[ignore = "requires a native display server"]
fn the_toolbar_docks_vertically_at_a_side_and_floats_again()
-> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = WindowBounds::centered(None, size(px(1200.), px(1000.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.change_mode(Mode::Source, window, cx);
            workspace.toolbar_dock = super::toolbar::ToolbarDock::Floating;
            workspace.toolbar_position = [0.5, 0.5];
            let root = cx.entity();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    let scroll = root.read(cx).markdown_toolbar_scroll.clone();
                    let before = scroll.bounds();
                    let quarter = BAR_HEIGHT.to_pixels(window.rem_size()) / 4.;
                    let grip = point(before.left() - quarter, before.center().y);
                    let edge = window.viewport_size().width - px(2.);
                    drag(grip, point(edge, grip.y), window, cx);
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, cx| {
                            let docked = scroll.bounds();
                            if root.read(cx).toolbar_dock != super::toolbar::ToolbarDock::Right
                                || docked.size.height <= docked.size.width
                            {
                                *finished.borrow_mut() =
                                    Err("the toolbar did not dock vertically on the right");
                                cx.quit();
                                return;
                            }
                            let grip = point(docked.center().x, docked.top() - quarter);
                            drag(grip, grip - point(px(300.), px(0.)), window, cx);
                            window.on_next_frame(move |window, _| {
                                window.on_next_frame(move |_, cx| {
                                    let after = scroll.bounds();
                                    *finished.borrow_mut() = if root.read(cx).toolbar_dock
                                        == super::toolbar::ToolbarDock::Floating
                                        && after.size.width > after.size.height
                                    {
                                        Ok(())
                                    } else {
                                        Err("the toolbar did not float horizontally again")
                                    };
                                    cx.quit();
                                });
                            });
                        });
                    });
                });
            });
        });
    });
    Ok(outcome.replace(Ok(()))?)
}

#[test]
#[ignore = "requires a native display server"]
fn the_folder_and_outline_dividers_resize_independently() -> Result<(), Box<dyn std::error::Error>>
{
    fn fit_at(position: Point<Pixels>, window: &mut Window, cx: &mut App) {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 2,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count: 2,
                ..Default::default()
            }),
            cx,
        );
    }

    let directory = tempfile::tempdir()?;
    let folder_path = directory.path().to_owned();
    let subfolder = folder_path.join("a-directory-with-a-long-name-for-navigation");
    fs::create_dir(&subfolder)?;
    fs::write(subfolder.join("very descriptive note.md"), "# Note")?;
    let index = Rc::new(FileIndex::scan(&folder_path, &AtomicBool::new(false))?);
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = WindowBounds::centered(None, size(px(1000.), px(500.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| {
                    let mut workspace = Workspace::new(
                        Some(Document::new("###### A short heading", None)),
                        Some(folder_path),
                        themes,
                        None,
                        window,
                        cx,
                    );
                    workspace.sidebar_open = false;
                    workspace.replace_file_index(index);
                    workspace
                })
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                let frame = WindowFrame::new(window).content_bounds(window);
                let bar = BAR_HEIGHT.to_pixels(window.rem_size());
                let folder = point(frame.left() + bar / 2., frame.bottom() - bar / 2.);
                click_at(folder, MouseButton::Left, window, cx);
                click_at(
                    folder + point(bar, Pixels::ZERO),
                    MouseButton::Left,
                    window,
                    cx,
                );
                after_draw(window, move |window, cx| {
                    let workspace = root.read(cx);
                    let before = workspace.active().reader.viewport_bounds();
                    let outline = workspace.outline_scroll.0.borrow().base_handle.bounds();
                    if !workspace.sidebar_open
                        || !workspace.outline_open
                        || (outline.left() - before.right()).abs() > px(1.)
                    {
                        *finished.borrow_mut() =
                            Err("the status buttons did not open the two docked panels");
                        cx.quit();
                        return;
                    }
                    let folder_edge = point(before.left(), before.center().y);
                    let outline_edge = point(outline.left(), before.center().y);
                    let delta = point(px(32.), Pixels::ZERO);
                    drag(folder_edge, folder_edge + delta, window, cx);
                    drag(outline_edge, outline_edge - delta, window, cx);
                    after_draw(window, move |window, cx| {
                        let workspace = root.read(cx);
                        let resized = workspace.active().reader.viewport_bounds();
                        if (resized.left() - before.left() - delta.x).abs() > px(1.)
                            || (before.right() - resized.right() - delta.x).abs() > px(1.)
                        {
                            *finished.borrow_mut() =
                                Err("dragging a divider did not resize its panel");
                            cx.quit();
                            return;
                        }
                        let folder_width = workspace.folder_width;
                        let outline_width = workspace.outline_width;
                        fit_at(point(resized.left(), resized.center().y), window, cx);
                        let fitted_folder = root.read(cx).folder_width;
                        if fitted_folder <= folder_width {
                            *finished.borrow_mut() = Err("the folder divider did not fit the visible folder name");
                            cx.quit();
                            return;
                        }
                        fit_at(point(resized.right(), resized.center().y), window, cx);
                        let workspace = root.read(cx);
                        if workspace.outline_width >= outline_width
                            || workspace.outline_width <= split::MIN_NAVIGATION_WIDTH
                            || workspace.folder_width != fitted_folder
                        {
                            *finished.borrow_mut() = Err("the outline divider did not fit the indented heading independently");
                            cx.quit();
                            return;
                        }
                        root.update(cx, |workspace, cx| {
                            workspace.tab_sidebar_width = 22.;
                            workspace.set_tab_position(TabPosition::Right, cx);
                        });
                        after_draw(window, move |window, cx| {
                            let workspace = root.read(cx);
                            let document = workspace.active().reader.viewport_bounds();
                            let overlay = workspace.outline_scroll.0.borrow().base_handle.bounds();
                            let previous = workspace.outline_width;
                            if overlay.left() >= document.right() - px(16.) {
                                *finished.borrow_mut() =
                                    Err("the outline did not overlay the narrowed document");
                                cx.quit();
                                return;
                            }
                            let edge = point(overlay.left(), document.center().y);
                            drag(edge, edge + delta, window, cx);
                            *finished.borrow_mut() = if root.read(cx).outline_width < previous {
                                Ok(())
                            } else {
                                Err("the outline divider did not resize the overlay")
                            };
                            cx.quit();
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_navigation_wheel_animates_only_the_hovered_panel() -> Result<(), Box<dyn std::error::Error>>
{
    let directory = tempfile::tempdir()?;
    let folder = dunce::canonicalize(directory.path())?;
    for row in 0..100 {
        fs::write(folder.join(format!("note-{row:03}.md")), "# Note")?;
    }
    let index = Rc::new(FileIndex::scan(&folder, &AtomicBool::new(false))?);
    let text = (0..100)
        .map(|row| format!("## Heading {row}\n\n"))
        .collect::<String>();
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(
        Err("the window did not finish drawing".into()),
    ));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = WindowBounds::centered(None, size(px(1100.), px(680.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| {
                    let mut workspace = Workspace::new(
                        Some(Document::new(&text, None)),
                        Some(folder),
                        themes,
                        None,
                        window,
                        cx,
                    );
                    workspace.replace_file_index(index);
                    workspace.outline_open = true;
                    workspace
                })
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            let result = async {
                let timer = cx.background_executor().clone();
                timer.timer(Duration::from_millis(240)).await;
                require_frames(handle.into(), cx).await?;
                let (folder, outline, reader) = handle.update(cx, |workspace, _, _| {
                    (
                        workspace.files_scroll.0.borrow().base_handle.clone(),
                        workspace.outline_scroll.0.borrow().base_handle.clone(),
                        workspace.active().reader.clone(),
                    )
                })?;
                let reader_top = reader.logical_scroll_top();
                for (panel, other) in [(&folder, &outline), (&outline, &folder)] {
                    let origin = panel.bounds().center();
                    let start = panel.offset().y;
                    let other_start = other.offset().y;
                    let reduced = cx.update_window(handle.into(), |_, window, cx| {
                        send_scroll(window, cx, origin, ScrollDelta::Lines(point(0., -3.)));
                        cx.reduce_motion()
                    })?;
                    if !reduced && panel.offset().y != start {
                        return Err(
                            "the navigation panel scrolled before the first animation frame".into(),
                        );
                    }
                    timer.timer(Duration::from_millis(40)).await;
                    let partial = panel.offset().y;
                    timer.timer(Duration::from_millis(220)).await;
                    let end = panel.offset().y;
                    if partial >= start || (!reduced && end >= partial) {
                        return Err("the hovered panel did not animate the wheel notch".into());
                    }
                    cx.update_window(handle.into(), |_, window, cx| {
                        send_scroll(
                            window,
                            cx,
                            origin,
                            ScrollDelta::Pixels(point(px(0.), px(-12.))),
                        );
                    })?;
                    if (panel.offset().y - end + px(12.)).abs() > px(1.) {
                        return Err(
                            "precise scroll did not move the navigation panel directly".into()
                        );
                    }
                    if other.offset().y != other_start || reader.logical_scroll_top() != reader_top
                    {
                        return Err(
                            "the wheel scrolled a pane other than the one under the pointer".into(),
                        );
                    }
                }
                let (last_heading, last_line) = handle.update(cx, |workspace, _, cx| {
                    let headings = &workspace.active().editor.read(cx).document().ast().outline;
                    let index = headings.len() - 1;
                    let line = headings[index].line;
                    workspace.reveal_outline(line as f32, cx);
                    cx.notify();
                    (index, line)
                })?;
                timer.timer(Duration::from_millis(220)).await;
                let reached_end = cx.update_window(handle.into(), |root, window, cx| {
                    let root = root.downcast::<Workspace>().unwrap();
                    let Some(row) = outline_row(root.read(cx), last_heading, cx) else {
                        return false;
                    };
                    click_at(row.center(), MouseButton::Left, window, cx);
                    root.read(cx).active().editor.read(cx).position().0 == last_line
                })?;
                if !reached_end {
                    return Err(
                        "the virtual outline did not reveal and navigate to the last heading"
                            .into(),
                    );
                }
                Ok::<_, Box<dyn std::error::Error>>(())
            }
            .await;
            *finished.borrow_mut() = result;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outcome.replace(Ok(()))
}

#[test]
#[ignore = "requires a native display server"]
fn folder_context_follows_explicit_opening_and_tab_selection()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let root = dunce::canonicalize(directory.path())?;
    let project = root.join("project");
    let other = root.join("other");
    fs::create_dir_all(project.join("docs"))?;
    fs::create_dir(&other)?;
    let note = project.join("docs/note.md");
    let standalone = other.join("standalone.md");
    fs::write(&note, "# Project")?;
    fs::write(&standalone, "# Standalone")?;
    let index = Rc::new(FileIndex::scan(&project, &AtomicBool::new(false))?);
    let standalone_index = Rc::new(FileIndex::scan(&other, &AtomicBool::new(false))?);
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not open")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let initial_folder = project.clone();
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(None, Some(initial_folder), themes, None, window, cx))
        }) else {
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let workspace = cx.entity();
            after_draw(window, move |window, cx| {
                *finished.borrow_mut() = workspace.update(cx, |workspace, cx| {
                    workspace.replace_file_index(index);
                    workspace.expanded_folders.insert("docs".into());
                    workspace.update_folder_rows();
                    workspace.open_path(note.clone(), window, cx);
                    workspace.open_path(standalone.clone(), window, cx);
                    if workspace.folder.as_ref() != Some(&other)
                        || workspace.project_folder.as_ref() != Some(&project)
                        || workspace.showing_welcome()
                    {
                        return Err(
                            "a standalone file did not show its parent while keeping the project",
                        );
                    }
                    workspace.replace_file_index(standalone_index);
                    workspace.show_quick_open(window, cx);
                    if workspace.picker != Some(Picker::Files) || workspace.matches != [0] {
                        return Err("Quick Open did not search the standalone file's parent");
                    }
                    workspace.picker = None;
                    workspace.select_tab(0, window, cx);
                    if workspace.folder.as_ref() != Some(&project)
                        || workspace.folder_rows.len() != 2
                    {
                        return Err(
                            "returning to the project tab did not restore the expanded tree",
                        );
                    }
                    workspace.open_path(other.clone(), window, cx);
                    if !workspace.showing_welcome()
                        || workspace.folder.as_ref() != Some(&other)
                        || workspace.tabs.len() != 2
                        || !workspace.sidebar_open
                    {
                        return Err("opening an unrelated folder did not show its welcome page");
                    }
                    workspace.select_tab(1, window, cx);
                    workspace.open_path(other, window, cx);
                    if workspace.showing_welcome()
                        || workspace.folder != workspace.project_folder
                        || workspace.active().editor.read(cx).document().path()
                            != Some(standalone.as_path())
                    {
                        return Err("opening a file's own folder hid the document");
                    }
                    Ok(())
                });
                cx.quit();
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_folder_tree_reveals_a_file_below_the_viewport() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let folder = dunce::canonicalize(directory.path())?;
    let nested = folder.join("docs/guides");
    fs::create_dir_all(&nested)?;
    fs::write(folder.join("README.md"), "# Project")?;
    for row in 0..100 {
        fs::write(nested.join(format!("note-{row:03}.md")), "# Note")?;
    }
    let target = nested.join("target.md");
    fs::write(&target, "# Target")?;
    let index = Rc::new(FileIndex::scan(&folder, &AtomicBool::new(false))?);
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                let mut workspace = Workspace::new(None, Some(folder), themes, None, window, cx);
                workspace.replace_file_index(index);
                workspace
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.open_path(target.clone(), window, cx);
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                let workspace = root.read(cx);
                let scroll = workspace.files_scroll.0.borrow().base_handle.clone();
                let viewport = scroll.bounds();
                let bar = BAR_HEIGHT.to_pixels(window.rem_size());
                let frame = WindowFrame::new(window).content_bounds(window);
                let branch = point(viewport.center().x, viewport.top() + bar / 3.);
                if workspace.folder_rows.len() != 2 || scroll.offset().y != Pixels::ZERO {
                    *finished.borrow_mut() = Err("opening a file expanded or scrolled the tree");
                    cx.quit();
                    return;
                }
                click_at(branch, MouseButton::Left, window, cx);
                if root.read(cx).folder_rows.len() != 3 {
                    *finished.borrow_mut() = Err("clicking a folder did not open only that branch");
                    cx.quit();
                    return;
                }
                click_at(branch, MouseButton::Left, window, cx);
                if root.read(cx).folder_rows.len() != 2 {
                    *finished.borrow_mut() = Err("clicking the folder again did not collapse it");
                    cx.quit();
                    return;
                }
                click_at(
                    point(viewport.right() - bar * 2.5, frame.top() + bar * 2.5),
                    MouseButton::Left,
                    window,
                    cx,
                );
                after_draw(window, move |_, cx| {
                    *finished.borrow_mut() = (|| {
                        let workspace = root.read(cx);
                        let count = workspace.folder_rows.len();
                        let row = workspace
                            .folder_rows
                            .iter()
                            .position(|row| {
                                workspace
                                    .folder
                                    .as_ref()
                                    .unwrap()
                                    .join(row.entry.path(&workspace.index.paths))
                                    == target
                            })
                            .ok_or("the reveal button did not open the file's parent folders")?;
                        let sizing = workspace
                            .files_scroll
                            .0
                            .borrow()
                            .last_item_size
                            .ok_or("the folder tree was not drawn")?;
                        let row_height = sizing.contents.height / count as f32;
                        let top = scroll.offset().y + row_height * row;
                        if scroll.offset().y >= Pixels::ZERO
                            || top < Pixels::ZERO
                            || top + row_height > scroll.bounds().size.height + px(1.)
                        {
                            return Err("the reveal button did not scroll the file row into view");
                        }
                        Ok(())
                    })();
                    cx.quit();
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_folder_scrollbar_reaches_and_opens_the_last_file() -> Result<(), Box<dyn std::error::Error>>
{
    let directory = tempfile::tempdir()?;
    let folder = dunce::canonicalize(directory.path())?;
    let count = 320;
    for row in 0..count {
        fs::write(folder.join(format!("note-{row:03}.md")), "# Note")?;
    }
    fs::write(folder.join("zz-picker-only.markdown"), "# Picker only")?;
    let last = folder.join(format!("note-{:03}.md", count - 1));
    let index = Rc::new(FileIndex::scan(&folder, &AtomicBool::new(false))?);
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                let mut workspace = Workspace::new(None, Some(folder), themes, None, window, cx);
                workspace.replace_file_index(index);
                workspace
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                let scroll = root.read(cx).files_scroll.0.borrow().base_handle.clone();
                let viewport = scroll.bounds();
                let track_width = crate::scrollbar::TRACK_WIDTH.to_pixels(window.rem_size());
                click_at(
                    point(
                        viewport.right() - track_width / 2.,
                        viewport.bottom() - px(2.),
                    ),
                    MouseButton::Left,
                    window,
                    cx,
                );
                after_draw(window, move |window, cx| {
                    let folder = root.read(cx).files_scroll.0.borrow();
                    let Some(sizing) = folder.last_item_size else {
                        *finished.borrow_mut() = Err("the folder list was not drawn");
                        cx.quit();
                        return;
                    };
                    let offset = folder.base_handle.offset().y;
                    let max = folder.base_handle.max_offset().y;
                    if max < sizing.item.height || (offset + max).abs() > px(1.) {
                        *finished.borrow_mut() = Err("the scrollbar did not reach the last row");
                        cx.quit();
                        return;
                    }
                    let viewport = folder.base_handle.bounds();
                    let last_row =
                        sizing.contents.height - sizing.contents.height / (count as f32 * 2.);
                    drop(folder);
                    click_at(
                        point(viewport.center().x, viewport.top() + offset + last_row),
                        MouseButton::Left,
                        window,
                        cx,
                    );
                    let path = root.read(cx).active().editor.read(cx).document().path();
                    *finished.borrow_mut() = if path == Some(last.as_path()) {
                        Ok(())
                    } else {
                        Err("the last row did not open the expected file")
                    };
                    cx.quit();
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn clipped_folder_and_outline_labels_show_tooltips() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let folder = directory.path().to_owned();
    fs::write(
        folder.join("A long file name that cannot fit in a narrow folder panel.md"),
        "# Note",
    )?;
    let index = Rc::new(FileIndex::scan(&folder, &AtomicBool::new(false))?);
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                let document = Document::new(
                    "###### A long heading that cannot fit in a narrow outline",
                    None,
                );
                let mut workspace =
                    Workspace::new(Some(document), Some(folder), themes, None, window, cx);
                workspace.replace_file_index(index);
                workspace.outline_open = true;
                workspace.folder_width = split::MIN_NAVIGATION_WIDTH;
                workspace.outline_width = split::MIN_NAVIGATION_WIDTH;
                workspace
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                let workspace = root.read(cx);
                let folder = workspace.files_scroll.0.borrow();
                let (Some(sizing), Some(heading)) =
                    (folder.last_item_size, outline_row(workspace, 0, cx))
                else {
                    *finished.borrow_mut() = Err("the navigation rows were not drawn".into());
                    cx.quit();
                    return;
                };
                let file = Bounds::new(
                    folder.base_handle.bounds().origin,
                    size(sizing.item.width, sizing.contents.height),
                );
                window
                    .spawn(cx, async move |cx| {
                        let result = async {
                            for row in [file, heading] {
                                crate::icons::tests::wait_for_tooltip(row.center(), cx).await?;
                            }
                            Ok(())
                        }
                        .await;
                        *finished.borrow_mut() = result;
                        let _ = cx.update(|_, cx| cx.quit());
                    })
                    .detach();
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn tabs_can_be_reordered_and_the_vertical_sidebar_fits_its_labels()
-> Result<(), Box<dyn std::error::Error>> {
    fn tab_point(workspace: &Workspace, index: usize) -> Point<Pixels> {
        workspace
            .tab_scroll
            .bounds_for_item(index)
            .unwrap()
            .center()
            + workspace.tab_scroll.offset()
    }

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = WindowBounds::centered(None, size(px(720.), px(480.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
            },
        ) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.add_tab(Document::new("# First", None), Mode::Reader, window, cx);
            let first = workspace.active().id();
            workspace.add_tab(
                Document::new(
                    "# Second",
                    Some(PathBuf::from("a long name for a Markdown document.md")),
                ),
                Mode::Reader,
                window,
                cx,
            );
            let second = workspace.active().id();
            let root = cx.entity();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    let workspace = root.read(cx);
                    let rem = window.rem_size();
                    let width = |index| {
                        workspace
                            .tab_scroll
                            .bounds_for_item(index)
                            .unwrap()
                            .size
                            .width
                    };
                    if width(0) != rems(9.75).to_pixels(rem) || width(1) != rems(16.).to_pixels(rem)
                    {
                        *finished.borrow_mut() =
                            Err("horizontal tabs did not fit their titles within the width limits");
                        cx.quit();
                        return;
                    }
                    let from = tab_point(workspace, 0);
                    let to = tab_point(workspace, 1) + gpui::point(px(10.), Pixels::ZERO);
                    drag(from, to, window, cx);
                    if root.read(cx).tabs[1].id() != first || root.read(cx).active().id() != second
                    {
                        *finished.borrow_mut() =
                            Err("the horizontal drag failed to reorder the tabs");
                        cx.quit();
                        return;
                    }
                    root.update(cx, |workspace, cx| {
                        workspace.set_tab_position(TabPosition::Right, cx)
                    });
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, cx| {
                            let workspace = root.read(cx);
                            let from = tab_point(workspace, 1);
                            let to = tab_point(workspace, 0) - gpui::point(Pixels::ZERO, px(10.));
                            let viewport = workspace.tab_scroll.bounds();
                            let center = gpui::point(viewport.left(), viewport.center().y);
                            let initial = workspace.tab_sidebar_width;
                            drag(from, to, window, cx);
                            if root.read(cx).tabs[0].id() != first
                                || root.read(cx).active().id() != second
                            {
                                *finished.borrow_mut() =
                                    Err("the vertical drag failed to reorder the tabs");
                                cx.quit();
                                return;
                            }
                            drag(
                                center,
                                center - gpui::point(px(32.), Pixels::ZERO),
                                window,
                                cx,
                            );
                            if root.read(cx).tab_sidebar_width <= initial {
                                *finished.borrow_mut() =
                                    Err("dragging the divider did not resize the sidebar");
                                cx.quit();
                                return;
                            }
                            window.on_next_frame(move |window, _| {
                                window.on_next_frame(move |window, cx| {
                                    let workspace = root.read(cx);
                                    let expanded = workspace.tab_sidebar_width;
                                    let viewport = workspace.tab_scroll.bounds();
                                    let position =
                                        gpui::point(viewport.left(), viewport.center().y);
                                    window.dispatch_event(
                                        PlatformInput::MouseDown(MouseDownEvent {
                                            position,
                                            button: MouseButton::Left,
                                            click_count: 2,
                                            ..Default::default()
                                        }),
                                        cx,
                                    );
                                    let fitted = root.read(cx).tab_sidebar_width;
                                    *finished.borrow_mut() = if fitted > expanded {
                                        Ok(())
                                    } else {
                                        Err("double-click did not fit the longest tab label")
                                    };
                                    cx.quit();
                                });
                            });
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_tab_menu_saves_its_document_only_when_dirty() -> Result<(), Box<dyn std::error::Error>> {
    fn after_layout(window: &Window, run: impl FnOnce(&mut Window, &mut App) + 'static) {
        window.on_next_frame(move |window, _| window.on_next_frame(run));
    }

    let themes = Themes::load()?;
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("draft.md");
    let clean_path = directory.path().join("clean.md");
    fs::write(&path, "original\r\n")?;
    fs::write(&clean_path, "clean\r\n")?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let document = Document::from_draft("edited\r\n", "original\r\n", Some(path.clone()));
        let clean = Document::new("clean\r\n", Some(clean_path));
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                let mut workspace = Workspace::new(None, None, themes, None, window, cx);
                workspace.add_tab(document, Mode::Reader, window, cx);
                workspace.add_tab(clean, Mode::Reader, window, cx);
                workspace
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window");
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            after_layout(window, move |window, cx| {
                let workspace = root.read(cx);
                let scroll = &workspace.tab_scroll;
                let top = WindowFrame::new(window).content_bounds(window).top();
                if (scroll.bounds().top() - top - BAR_HEIGHT.to_pixels(window.rem_size())).abs() > px(1.) {
                    *finished.borrow_mut() = Err("the title bar did not use the shared bar height");
                    cx.quit();
                    return;
                }
                let dirty = workspace.tabs[0].id();
                let active = workspace.active().id();
                let dirty_position = scroll.bounds_for_item(0).unwrap().center();
                let clean_position = scroll.bounds_for_item(1).unwrap().center();
                click_at(clean_position, MouseButton::Right, window, cx);
                if root.read(cx).tab_menu.is_none_or(|menu| menu.id != active) {
                    *finished.borrow_mut() = Err("right-click did not open the clean tab menu");
                    cx.quit();
                    return;
                }
                after_layout(window, move |window, cx| {
                    let first_item = gpui::point(px(22.), px(16.));
                    if crate::menu::probe::shown() != ["save-document-as"] {
                        *finished.borrow_mut() = Err("Save was offered for a clean document");
                        cx.quit();
                        return;
                    }
                    click_at(dirty_position, MouseButton::Right, window, cx);
                    if root.read(cx).tab_menu.is_none_or(|menu| menu.id != dirty)
                        || root.read(cx).active().id() != active
                    {
                        *finished.borrow_mut() = Err("right-click did not target the inactive dirty tab");
                        cx.quit();
                        return;
                    }
                    after_layout(window, move |window, cx| {
                        click_at(dirty_position + first_item, MouseButton::Left, window, cx);
                        let workspace = root.read(cx);
                        *finished.borrow_mut() = if workspace.tab_menu.is_none()
                            && workspace.active().id() == active
                            && !workspace.tabs[0].editor.read(cx).document().is_dirty()
                            && fs::read(&path).is_ok_and(|bytes| bytes == b"edited\r\n")
                        {
                            Ok(())
                        } else {
                            Err("Save did not write the clicked tab’s draft with its original line endings")
                        };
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
fn reloads_mark_changes_and_flag_background_and_removed_files()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let folder = dunce::canonicalize(directory.path())?;
    let (first, second) = (folder.join("first.md"), folder.join("second.md"));
    fs::write(&first, "# First\n\nUnchanged\n")?;
    fs::write(&second, "# Second\n\nOne\n\nTwo\n\nThree\n")?;
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            window.on_next_frame(move |window, cx| {
                let result = root.update(cx, |workspace, cx| {
                    let changes = |workspace: &Workspace, index: usize, cx: &App| {
                        workspace.tabs[index]
                            .editor
                            .read(cx)
                            .changes()
                            .map(|changes| {
                                changes
                                    .targets
                                    .iter()
                                    .map(|target| target.line)
                                    .collect::<Vec<_>>()
                            })
                    };
                    workspace.open_path(first.clone(), window, cx);
                    workspace.open_path(second.clone(), window, cx);
                    let (background, active) = (workspace.selected - 1, workspace.selected);
                    fs::write(&first, "# First\n\nUnchanged\n\nAdded\n")
                        .map_err(|e| e.to_string())?;
                    fs::write(&second, "# Second\n\nOne\n\nEdited\n\nThree\n")
                        .map_err(|e| e.to_string())?;
                    workspace.files_changed(vec![first.clone(), second.clone()], cx);
                    if changes(workspace, active, cx) != Some(vec![4])
                        || workspace.tabs[active]
                            .reload
                            .as_ref()
                            .is_none_or(|r| r.unseen)
                        || workspace.tabs[background]
                            .reload
                            .as_ref()
                            .is_none_or(|r| !r.unseen)
                    {
                        return Err("the reloads were not marked or flagged".to_owned());
                    }

                    // A second reload keeps the earlier changes marked.
                    fs::write(&second, "# Second\n\nEdited\n\nThree\n\nFour\n")
                        .map_err(|e| e.to_string())?;
                    workspace.files_changed(vec![second.clone()], cx);
                    let targets = changes(workspace, active, cx).unwrap_or_default();
                    if targets.len() != 2 {
                        return Err(format!("the changes did not accumulate: {targets:?}"));
                    }
                    workspace.step_change(-1, window, cx);
                    let last = workspace.tabs[active]
                        .reload
                        .as_ref()
                        .and_then(|r| r.current);
                    workspace.step_change(1, window, cx);
                    let first_change = workspace.tabs[active]
                        .reload
                        .as_ref()
                        .and_then(|r| r.current);
                    if (last, first_change) != (Some(1), Some(0)) {
                        return Err("the change navigation did not wrap around".to_owned());
                    }
                    workspace.hide_changes(cx);
                    if changes(workspace, active, cx).is_some() {
                        return Err("hiding the changes left them marked".to_owned());
                    }

                    workspace.select_tab(background, window, cx);
                    if workspace.tabs[background]
                        .reload
                        .as_ref()
                        .is_none_or(|r| r.unseen)
                    {
                        return Err("selecting the reloaded tab left it flagged".to_owned());
                    }

                    fs::remove_file(&second).map_err(|e| e.to_string())?;
                    workspace.files_changed(vec![second.clone()], cx);
                    let tab = &workspace.tabs[active];
                    if tab.disk.as_ref().is_none_or(|change| !change.is_missing())
                        || tab.editor.read(cx).document().path() != Some(second.as_path())
                    {
                        return Err("the removed file was not kept open with a warning".to_owned());
                    }
                    Ok(())
                });
                *finished.borrow_mut() = result;
                cx.quit();
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn theme_dropdown_selects_light_dark_and_system() -> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the theme menu did not open".into())));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                let mut workspace = Workspace::new(None, None, themes, None, window, cx);
                workspace.open_settings(window, cx);
                workspace
            })
        }) else {
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                *finished.borrow_mut() = (|| -> Result<(), Box<dyn std::error::Error>> {
                    let inset = window.client_inset().unwrap_or_default();
                    let top = inset + BAR_HEIGHT.to_pixels(window.rem_size());
                    click_at(
                        point(
                            inset + px(26.),
                            top + rems(12.375).to_pixels(window.rem_size()),
                        ),
                        MouseButton::Left,
                        window,
                        cx,
                    );
                    if root.read(cx).settings_selection
                        != Some(settings::SettingsChoice::Theme(ThemeMode::System))
                    {
                        return Err("the theme picker did not start in system mode".into());
                    }
                    let accent = root.read(cx).system_accent;
                    for (keys, mode) in [
                        (&["down", "enter"][..], ThemeMode::Light),
                        (&["enter", "down", "enter"][..], ThemeMode::Dark),
                        (&["enter", "up", "up", "enter"][..], ThemeMode::System),
                    ] {
                        for key in keys {
                            window.dispatch_keystroke(Keystroke::parse(key)?, cx);
                        }
                        let workspace = root.read(cx);
                        if workspace.theme_mode != mode
                            || workspace.palette().background
                                != workspace
                                    .themes
                                    .resolve(mode, window.appearance(), accent)
                                    .background
                            || accent.is_some_and(|color| workspace.palette().accent != color)
                        {
                            return Err("theme selection or desktop accent was lost".into());
                        }
                    }
                    Ok(())
                })();
                cx.quit();
            });
        });
    });
    outcome.replace(Ok(()))
}

#[test]
#[ignore = "requires a native display server"]
fn drag_panel_grip_to_occupied_right_edge() -> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
    let finished = outcome.clone();
    application().run(move |cx| {
        let bounds = WindowBounds::centered(None, size(px(1000.), px(700.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| {
                    let mut workspace = Workspace::new(
                        Some(Document::new("# Note", None)),
                        None,
                        themes,
                        None,
                        window,
                        cx,
                    );
                    workspace.sidebar_open = true;
                    workspace.outline_open = true;

                    workspace
                })
            },
        ) else {
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                let frame = WindowFrame::new(window).content_bounds(window);
                let bar = BAR_HEIGHT.to_pixels(window.rem_size());
                let from = point(frame.left() + bar * 0.25, frame.top() + bar * 2.5);
                let to = point(
                    frame.right() - px(2.),
                    frame.top() + frame.size.height * 0.75,
                );
                let start_drag = move |window: &mut Window, cx: &mut App| {
                    window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            position: from,
                            button: MouseButton::Left,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: to,
                            pressed_button: Some(MouseButton::Left),
                            ..Default::default()
                        }),
                        cx,
                    );
                };
                start_drag(window, cx);
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
                if cx.has_active_drag() || root.read(cx).docks.folder != docks::Side::Left {
                    *finished.borrow_mut() = Err("Escape did not cancel the panel drag");
                    cx.quit();
                    return;
                }
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        position: to,
                        button: MouseButton::Left,
                        ..Default::default()
                    }),
                    cx,
                );
                after_draw(window, move |window, cx| {
                    start_drag(window, cx);
                    after_draw(window, move |window, cx| {
                        if root.read(cx).dock_drag.is_none() {
                            *finished.borrow_mut() = Err("header did not start a drag");
                            cx.quit();
                            return;
                        }
                        window.dispatch_event(
                            PlatformInput::MouseUp(MouseUpEvent {
                                position: to,
                                button: MouseButton::Left,
                                click_count: 1,
                                ..Default::default()
                            }),
                            cx,
                        );
                        after_draw(window, move |window, cx| {
                            let workspace = root.read(cx);
                            let outline = workspace.outline_scroll.0.borrow().base_handle.bounds();
                            let document = workspace.active().reader.viewport_bounds();
                            if workspace.docks.folder != docks::Side::Right
                                || !workspace.docks.outline_first
                                || (outline.bottom() - frame.center().y - bar * 0.5).abs() > px(2.)
                                || outline.left() < document.right() - px(1.)
                            {
                                *finished.borrow_mut() =
                                    Err("drop did not place the folder after the outline");
                                cx.quit();
                                return;
                            }
                            let mid = point(outline.center().x, outline.bottom());
                            drag(mid, mid + point(Pixels::ZERO, px(50.)), window, cx);
                            let edge = point(document.right(), document.center().y);
                            drag(edge, edge + point(px(-30.), Pixels::ZERO), window, cx);
                            let docks = root.read(cx).docks;
                            *finished.borrow_mut() = if docks.ratio > 0.5
                                && root.read(cx).folder_width > split::DEFAULT_NAVIGATION_WIDTH
                            {
                                Ok(())
                            } else {
                                Err("stack and width dividers did not resize")
                            };
                            cx.quit();
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

fn open_document_window(
    markdown: &'static str,
    themes: Themes,
    cx: &mut App,
) -> Option<gpui::WindowHandle<Workspace>> {
    bind_keys(cx);
    let bounds = Bounds::centered(None, size(px(940.), px(620.)), cx);
    cx.open_window(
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
                    Some(Document::new(markdown, None)),
                    None,
                    themes,
                    None,
                    window,
                    cx,
                )
            })
        },
    )
    .ok()
}

/// Double-clicks at `from`, then drags to `to` with the button held.
fn double_click_drag(from: Point<Pixels>, to: Point<Pixels>, window: &mut Window, cx: &mut App) {
    for click_count in [1, 2] {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: from,
                button: MouseButton::Left,
                click_count,
                ..Default::default()
            }),
            cx,
        );
        if click_count == 1 {
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position: from,
                    button: MouseButton::Left,
                    click_count,
                    ..Default::default()
                }),
                cx,
            );
        }
    }
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position: to,
            button: MouseButton::Left,
            click_count: 2,
            ..Default::default()
        }),
        cx,
    );
}

fn press(value: &'static str, window: &mut Window, cx: &mut App) -> Result<(), String> {
    let key = Keystroke::parse(value).map_err(|error| error.to_string())?;
    window.dispatch_keystroke(key, cx);
    Ok(())
}

#[test]
#[ignore = "requires a native display server"]
fn shortcuts_the_wheel_and_settings_zoom_the_interface() -> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Some(handle) = open_document_window("# Title\n\nSome text.\n", themes, cx) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                let result = (|| {
                    let expect = |window: &Window, size: f32, step: &str| {
                        if window.rem_size() == px(size) {
                            Ok(())
                        } else {
                            Err(format!(
                                "{step} left the rem size at {:?}",
                                window.rem_size()
                            ))
                        }
                    };
                    press("ctrl-=", window, cx)?;
                    expect(window, 17., "Ctrl+=")?;
                    press("ctrl-+", window, cx)?;
                    expect(window, 18., "Ctrl++")?;
                    press("ctrl--", window, cx)?;
                    expect(window, 17., "Ctrl+-")?;
                    let center = window.viewport_size().center();
                    send_scroll(window, cx, center, ScrollDelta::Lines(point(0., 3.)));
                    expect(window, 17., "a plain wheel notch")?;
                    let wheel = |delta, window: &mut Window, cx: &mut App| {
                        window.dispatch_event(
                            PlatformInput::Scroll(ScrollEvent {
                                position: center,
                                delta,
                                modifiers: gpui::Modifiers::control(),
                                ..Default::default()
                            }),
                            cx,
                        );
                    };
                    wheel(ScrollDelta::Lines(point(0., 3.)), window, cx);
                    expect(window, 18., "Ctrl and a wheel notch up")?;
                    wheel(ScrollDelta::Pixels(point(px(0.), px(-30.))), window, cx);
                    expect(window, 18., "Ctrl and half a precise step down")?;
                    wheel(ScrollDelta::Pixels(point(px(0.), px(-30.))), window, cx);
                    expect(window, 17., "Ctrl and a full precise step down")?;
                    press("ctrl-0", window, cx)?;
                    expect(window, 16., "Ctrl+0")?;
                    root.update(cx, |workspace, cx| {
                        workspace.open_settings(window, cx);
                        window.focus(&workspace.scale_focus, cx);
                    });
                    press("right", window, cx)?;
                    expect(window, 17., "Right on the scale setting")?;
                    press("left", window, cx)?;
                    press("left", window, cx)?;
                    expect(window, 15., "Left on the scale setting")?;
                    press("enter", window, cx)?;
                    expect(window, 16., "Enter on the scale setting")?;
                    press("ctrl-=", window, cx)?;
                    Ok::<_, String>(())
                })();
                if result.is_err() {
                    *finished.borrow_mut() = result;
                    cx.quit();
                    return;
                }
                after_draw(window, move |_, cx| {
                    *finished.borrow_mut() = if root.read(cx).rem_size == px(17.) {
                        Ok(())
                    } else {
                        Err("the workspace did not lay out again at the new scale".to_owned())
                    };
                    cx.quit();
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_reader_selects_copies_and_offers_a_context_menu() -> Result<(), Box<dyn std::error::Error>> {
    const MARKDOWN: &str = "# Title\n\nFirst paragraph with words.\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nSee [the site](https://example.com).\n";

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Some(handle) = open_document_window(MARKDOWN, themes, cx) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            window.on_next_frame(move |window, cx| {
                let result = (|| {
                    press("ctrl-1", window, cx)?;
                    if root.read(cx).mode != Mode::Source {
                        return Err("Ctrl+1 did not select Source".to_owned());
                    }
                    press("ctrl-2", window, cx)?;
                    if root.read(cx).mode != Mode::Reader {
                        return Err("Ctrl+2 did not select Reader".to_owned());
                    }
                    Ok(())
                })();
                if result.is_err() {
                    *finished.borrow_mut() = result;
                    cx.quit();
                    return;
                }
                after_draw(window, move |window, cx| {
                    let result = (|| {
                        let editor = root.read(cx).active().editor.clone();
                        let point = |needle, offset, cx: &App| {
                            editor
                                .read(cx)
                                .reader_selection
                                .text_point(needle, offset)
                                .ok_or(format!("{needle:?} did not paint"))
                        };
                        let from = point("First", 0, cx)?;
                        let to = point("2", 1, cx)?;
                        drag(from, to, window, cx);
                        if !root.read(cx).reader_has_focus(window) {
                            return Err("selecting did not give the reader the keyboard".into());
                        }
                        // The test window cannot read back the platform clipboard.
                        let copied = crate::reader::selected_text(&editor, cx);
                        if copied.as_deref() != Some("First paragraph with words.\n\nA\tB\n1\t2") {
                            return Err(format!("Ctrl+C copied {copied:?}"));
                        }
                        let copied = crate::reader::selected_markdown(&editor, cx);
                        if copied.as_deref()
                            != Some(
                                "First paragraph with words.\n\n| A | B |\n|---|---|\n| 1 | 2 |",
                            )
                        {
                            return Err(format!("Ctrl+Shift+C copied {copied:?}"));
                        }
                        let first = point("First", 1, cx)?;
                        let with = point("with", 1, cx)?;
                        double_click_drag(first, with, window, cx);
                        let copied = crate::reader::selected_text(&editor, cx);
                        if copied.as_deref() != Some("First paragraph with") {
                            return Err(format!("double-click then drag selected {copied:?}"));
                        }
                        let link = point("the site", 2, cx)?;
                        click_at(link, MouseButton::Right, window, cx);
                        let expected = MenuKind::Reader {
                            link: Some("https://example.com".into()),
                        };
                        if editor.read(cx).context_menu().map(|menu| &menu.kind) != Some(&expected)
                        {
                            return Err("right-clicking a link did not open the reader menu".into());
                        }
                        if editor
                            .read(cx)
                            .reader_selection
                            .range(editor.read(cx).reader_revision())
                            .is_none()
                        {
                            return Err("opening the menu cleared the selection".into());
                        }
                        press("escape", window, cx)?;
                        if editor.read(cx).context_menu().is_some() {
                            return Err("Escape did not close the reader menu".into());
                        }
                        press("ctrl-a", window, cx)?;
                        let copied = crate::reader::selected_text(&editor, cx).unwrap_or_default();
                        if !copied.starts_with("Title\n\nFirst")
                            || !copied.ends_with("See the site.")
                        {
                            return Err(format!("Ctrl+A then Ctrl+C copied {copied:?}"));
                        }
                        Ok(())
                    })();
                    *finished.borrow_mut() = result;
                    cx.quit();
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_reader_copies_formulas_and_scripts_as_their_source() -> Result<(), Box<dyn std::error::Error>>
{
    const MARKDOWN: &str =
        "Area $\\pi r^2$ and $\\frac{1}$.\n\n$$\\sum_{i=1}^{n} i$$\n\nEnd with H<sub>2</sub>O.\n";

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Some(handle) = open_document_window(MARKDOWN, themes, cx) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            window.on_next_frame(move |window, cx| {
                let _ = press("ctrl-2", window, cx);
                after_draw(window, move |window, cx| {
                    let result = (|| {
                        let editor = root.read(cx).active().editor.clone();
                        let area = editor
                            .read(cx)
                            .reader_selection
                            .text_point("Area", 0)
                            .ok_or("the paragraph did not paint")?;
                        let end = editor
                            .read(cx)
                            .reader_selection
                            .text_point("O.", 1)
                            .ok_or("the last paragraph did not paint")?;
                        drag(area, end, window, cx);
                        let copied = crate::reader::selected_text(&editor, cx);
                        let expected =
                            "Area $\\pi r^2$ and $\\frac{1}$.\n\n$$\\sum_{i=1}^{n} i$$\n\nEnd with H2O";
                        if copied.as_deref() != Some(expected) {
                            return Err(format!("copied {copied:?}"));
                        }
                        Ok(())
                    })();
                    *finished.borrow_mut() = result;
                    cx.quit();
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn editors_open_their_context_menu_under_the_pointer() -> Result<(), Box<dyn std::error::Error>> {
    const MARKDOWN: &str = "Alpha beta\n\nGamma **delta**\n";

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Some(handle) = open_document_window(MARKDOWN, themes, cx) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            window.on_next_frame(move |window, cx| {
                let _ = press("ctrl-1", window, cx);
                after_draw(window, move |window, cx| {
                    let editor = root.read(cx).active().editor.clone();
                    let result = (|| -> Result<Point<Pixels>, String> {
                        press("ctrl-a", window, cx)?;
                        let inside = editor
                            .read(cx)
                            .point_for_byte(3)
                            .ok_or("the source did not paint")?;
                        click_at(inside, MouseButton::Right, window, cx);
                        let source = editor.read(cx);
                        if !matches!(
                            source.context_menu().map(|menu| &menu.kind),
                            Some(MenuKind::Editor { .. })
                        ) {
                            return Err("right-clicking the source did not open its menu".into());
                        }
                        if source.selected_range() != (0..MARKDOWN.len()) {
                            return Err("right-clicking the selection changed it".into());
                        }
                        press("escape", window, cx)?;
                        if editor.read(cx).context_menu().is_some() {
                            return Err("Escape did not close the editor menu".into());
                        }
                        Ok(inside)
                    })();
                    let inside = match result {
                        Ok(inside) => inside,
                        Err(error) => {
                            *finished.borrow_mut() = Err(error);
                            cx.quit();
                            return;
                        }
                    };
                    // Escape draws the open menu before closing it: click once it is gone.
                    after_draw(window, move |window, cx| {
                        let result = (|| {
                            click_at(inside, MouseButton::Left, window, cx);
                            let beta = editor
                                .read(cx)
                                .point_for_byte(7)
                                .ok_or("the source did not paint")?;
                            click_at(beta, MouseButton::Right, window, cx);
                            let source = editor.read(cx);
                            if !source.selected_range().is_empty() || source.position() != (0, 7) {
                                return Err(format!(
                                    "right-clicking outside the selection left the caret at {:?}",
                                    source.position()
                                ));
                            }
                            let alpha = editor.read(cx).point_for_byte(2).ok_or("no Alpha")?;
                            let beta = editor.read(cx).point_for_byte(8).ok_or("no beta")?;
                            double_click_drag(alpha, beta, window, cx);
                            if editor.read(cx).selected_range() != (0..10) {
                                return Err(format!(
                                    "double-click then drag selected {:?} instead of whole words",
                                    editor.read(cx).selected_range()
                                ));
                            }
                            press("ctrl-home", window, cx)?;
                            press("ctrl-right", window, cx)?;
                            press("ctrl-right", window, cx)?;
                            press("ctrl-shift-left", window, cx)?;
                            if editor.read(cx).selected_range() != (6..10) {
                                return Err(format!(
                                    "Ctrl+arrows selected {:?} instead of the second word",
                                    editor.read(cx).selected_range()
                                ));
                            }
                            press("ctrl-4", window, cx)?;
                            if editor.read(cx).context_menu().is_some() {
                                return Err("changing mode kept the editor menu".into());
                            }
                            Ok(())
                        })();
                        if result.is_err() {
                            *finished.borrow_mut() = result;
                            cx.quit();
                            return;
                        }
                        crate::reader::paint_probe::clear_hits();
                        after_draw(window, move |window, cx| {
                            let result = (|| {
                                let gamma = MARKDOWN.find("Gamma").ok_or("missing paragraph")?;
                                let target = crate::reader::paint_probe::hit(gamma)
                                    .ok_or("the rendered paragraph did not paint")?;
                                click_at(target, MouseButton::Right, window, cx);
                                let source = editor.read(cx);
                                if !matches!(
                                    source.context_menu().map(|menu| &menu.kind),
                                    Some(MenuKind::Editor { .. })
                                ) || !source.live().is_some_and(|live| live.editing)
                                    || source.position().0 != 2
                                {
                                    return Err(
                                        "right-clicking a rendered block did not edit it with the menu"
                                            .into(),
                                    );
                                }
                                Ok(())
                            })();
                            *finished.borrow_mut() = result;
                            cx.quit();
                        });
                    });
                });
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

/// Moves through the submenus of `path` in the open menu, then clicks its last item.
fn choose_menu_path(path: &[&str], window: &mut Window, cx: &mut App) -> Result<(), String> {
    let mut item = Bounds::default();
    for id in path {
        item = crate::menu::probe::bounds(id).ok_or(format!("the menu did not show {id}"))?;
        // Each hover draws at once: the compositor may report its own pointer before the
        // next frame.
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: item.center(),
                ..Default::default()
            }),
            cx,
        );
        window.draw(cx).clear(cx);
    }
    click_at(item.center(), MouseButton::Left, window, cx);
    Ok(())
}

#[test]
#[ignore = "requires a native display server"]
fn the_editor_menu_changes_the_case_of_a_word_or_the_selection()
-> Result<(), Box<dyn std::error::Error>> {
    const MARKDOWN: &str = "bonjour le monde\n";

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Some(handle) = open_document_window(MARKDOWN, themes, cx) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            window.on_next_frame(move |window, cx| {
                let _ = press("ctrl-1", window, cx);
                let editor = root.read(cx).active().editor.clone();
                cx.spawn(async move |cx| {
                    let text = |cx: &mut gpui::AsyncApp| {
                        editor.read_with(cx, |editor, _| editor.document().rope().to_string())
                    };
                    // The word under the caret, then the whole selection through a nested
                    // submenu.
                    let steps: [(Option<&str>, usize, &[&str], &str, Option<_>); 2] = [
                        (
                            None,
                            9,
                            &["change-case", "uppercase"],
                            "bonjour LE monde\n",
                            None,
                        ),
                        (
                            Some("ctrl-a"),
                            3,
                            &["change-case", "programming-case", "kebab-case"],
                            "bonjour-le-monde\n",
                            Some(0.."bonjour-le-monde\n".len()),
                        ),
                    ];
                    let mut result = Ok(());
                    for (keys, byte, path, expected, selected) in steps {
                        result = cx
                            .update_window(handle.into(), |_, window, cx| {
                                if let Some(keys) = keys {
                                    press(keys, window, cx)?;
                                }
                                window.draw(cx).clear(cx);
                                crate::menu::probe::forget();
                                let target = editor
                                    .read(cx)
                                    .point_for_byte(byte)
                                    .ok_or("the source did not paint")?;
                                click_at(target, MouseButton::Right, window, cx);
                                Ok(())
                            })
                            .unwrap_or_else(|error| Err(error.to_string()));
                        if result.is_err() {
                            break;
                        }
                        // Wait for the menu to paint: a loaded machine can take several frames.
                        for _ in 0..40 {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(50))
                                .await;
                            if crate::menu::probe::bounds(path[0]).is_some() {
                                break;
                            }
                        }
                        let shown = crate::menu::probe::shown();
                        if keys.is_none()
                            && (!shown.iter().any(|id| id == "pascal-case")
                                || shown.iter().any(|id| id == "lowercase" || id == "snake-case"))
                        {
                            result = Err(format!("the menu offered conversions of le: {shown:?}"));
                            break;
                        }
                        result = cx
                            .update_window(handle.into(), |_, window, cx| {
                                choose_menu_path(path, window, cx)
                            })
                            .unwrap_or_else(|error| Err(error.to_string()));
                        if result.is_err() {
                            break;
                        }
                        let (converted, selection, caret) = editor.read_with(cx, |editor, _| {
                            (
                                editor.document().rope().to_string(),
                                editor.selected_range(),
                                editor.position(),
                            )
                        });
                        let kept = match &selected {
                            Some(selected) => selection == *selected,
                            None => selection.is_empty() && caret == (0, byte),
                        };
                        if converted != expected || !kept {
                            result = Err(format!(
                                "{path:?} gave {converted:?} with {selection:?} and the caret at {caret:?}"
                            ));
                            break;
                        }
                    }
                    if result.is_ok() {
                        result = cx
                            .update_window(handle.into(), |_, window, cx| press("ctrl-z", window, cx))
                            .unwrap_or_else(|error| Err(error.to_string()));
                        let undone = text(cx);
                        if result.is_ok() && undone != "bonjour LE monde\n" {
                            result = Err(format!("undoing the conversion gave {undone:?}"));
                        }
                    }
                    *finished.borrow_mut() = result;
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn context_menus_hide_tooltips_while_open() -> Result<(), Box<dyn std::error::Error>> {
    const MARKDOWN: &str = "See [the site](https://example.com).\n";

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Some(handle) = open_document_window(MARKDOWN, themes, cx) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                let editor = root.read(cx).active().editor.clone();
                let Some(link) = editor.read(cx).reader_selection.text_point("the site", 2) else {
                    *finished.borrow_mut() = Err("the link did not paint".into());
                    cx.quit();
                    return;
                };
                // The folder button at the left end of the status bar.
                let half = BAR_HEIGHT.to_pixels(window.rem_size()) / 2.;
                let content = WindowFrame::new(window).content_bounds(window);
                let button = point(content.left() + half, content.bottom() - half);
                window
                    .spawn(cx, async move |cx| {
                        let result = async {
                            crate::icons::tests::wait_for_tooltip(button, cx).await?;
                            cx.update(|window, cx| click_at(link, MouseButton::Right, window, cx))
                                .map_err(|error| error.to_string())?;
                            crate::icons::tests::expect_no_tooltip(
                                button,
                                std::time::Duration::from_millis(1500),
                                cx,
                            )
                            .await?;
                            cx.update(|window, cx| press("escape", window, cx))
                                .map_err(|error| error.to_string())??;
                            crate::icons::tests::wait_for_tooltip(button, cx).await?;
                            Ok::<(), String>(())
                        }
                        .await;
                        *finished.borrow_mut() = result;
                        let _ = cx.update(|_, cx| cx.quit());
                    })
                    .detach();
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn visual_editing_adds_blocks_between_blocks_and_drops_empty_ones()
-> Result<(), Box<dyn std::error::Error>> {
    const MARKDOWN: &str = "# Title\nPara one\n\nPara two";
    const OPENED: &str = "# Title\n\n\n\nPara one\n\nPara two";

    fn key(value: &'static str, window: &mut Window, cx: &mut App) -> Result<(), String> {
        let key = Keystroke::parse(value).map_err(|error| error.to_string())?;
        window.dispatch_keystroke(key, cx);
        Ok(())
    }

    fn text(editor: &Entity<crate::source::SourceEditor>, cx: &App) -> String {
        editor.read(cx).document().rope().to_string()
    }

    fn editing(editor: &Entity<crate::source::SourceEditor>, cx: &App) -> bool {
        editor.read(cx).live().is_some_and(|live| live.editing)
    }

    fn open(
        editor: &Entity<crate::source::SourceEditor>,
        line: usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        let revision = editor.read(cx).document().revision();
        editor.update(cx, |source, cx| {
            source.insert_block(revision, line, window, cx)
        });
    }

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(940.), px(620.)), cx);
        let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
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
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.change_mode(Mode::LivePreview, window, cx);
            let root = cx.entity();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    let painted = crate::reader::paint_probe::take();
                    let row = |index| {
                        painted
                            .iter()
                            .rev()
                            .find(|(painted, _)| *painted == index)
                            .map(|(_, bounds)| *bounds)
                    };
                    let (Some(title), Some(para)) = (row(0), row(1)) else {
                        *finished.borrow_mut() = Err("the blocks did not paint".to_owned());
                        cx.quit();
                        return;
                    };
                    let rem = window.rem_size();
                    let padding = rems(0.5).to_pixels(rem);
                    let middle = ((title.bottom() - padding) + (para.top() + padding)) / 2.;
                    let plus = point(title.left() + rems(0.75).to_pixels(rem), middle);
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: point(title.center().x, middle),
                            ..Default::default()
                        }),
                        cx,
                    );
                    let finished = finished.clone();
                    window.on_next_frame(move |window, _| {
                        // Moving onto the button keeps it, though it covers the editor.
                        window.on_next_frame(move |window, cx| {
                            window.dispatch_event(
                                PlatformInput::MouseMove(MouseMoveEvent {
                                    position: plus,
                                    ..Default::default()
                                }),
                                cx,
                            );
                            window.on_next_frame(move |window, cx| {
                        let result = (|| {
                            let editor = root.read(cx).active().editor.clone();
                            if root.read(cx).markdown_tools_enabled(cx) {
                                return Err("the toolbar was enabled with no block open".to_owned());
                            }
                            if !editor.read(cx).insertion_shown() {
                                return Err("the plus disappeared under the pointer".to_owned());
                            }
                            click_at(plus, MouseButton::Left, window, cx);
                            if text(&editor, cx) != OPENED
                                || editor.read(cx).position() != (2, 0)
                                || !editing(&editor, cx)
                            {
                                return Err(format!(
                                    "the plus between the blocks produced {:?}",
                                    text(&editor, cx)
                                ));
                            }
                            if !root.read(cx).markdown_tools_enabled(cx) {
                                return Err(
                                    "the toolbar stayed disabled in the new block".to_owned()
                                );
                            }
                            key("escape", window, cx)?;
                            if text(&editor, cx) != MARKDOWN || editing(&editor, cx) {
                                return Err("Escape kept the empty block".to_owned());
                            }
                            key("ctrl-z", window, cx)?;
                            if text(&editor, cx) != MARKDOWN {
                                return Err("undo brought back the removed block".to_owned());
                            }

                            open(&editor, 1, window, cx);
                            key("enter", window, cx)?;
                            if text(&editor, cx) != MARKDOWN || editing(&editor, cx) {
                                return Err("Enter kept the empty block".to_owned());
                            }

                            open(&editor, 0, window, cx);
                            if text(&editor, cx) != format!("\n\n{MARKDOWN}")
                                || editor.read(cx).position() != (0, 0)
                            {
                                return Err(
                                    "the plus before the first block misplaced it".to_owned()
                                );
                            }
                            let start = MARKDOWN.find("Para two").ok_or("missing block")? + 2;
                            editor.update(cx, |source, cx| source.activate_at(start, window, cx));
                            if text(&editor, cx) != MARKDOWN || editor.read(cx).position() != (3, 0)
                            {
                                return Err(
                                    "leaving the empty block for another kept it".to_owned()
                                );
                            }

                            open(&editor, 1, window, cx);
                            root.update(cx, |workspace, cx| {
                                workspace.apply_markdown(Markdown::Inline(Inline::Bold), window, cx)
                            });
                            key("x", window, cx)?;
                            key("escape", window, cx)?;
                            let written = "# Title\n\n**x**\n\nPara one\n\nPara two";
                            if text(&editor, cx) != written {
                                return Err("the toolbar did not format the new block".to_owned());
                            }

                            let last = editor.read(cx).document().rope().len_lines();
                            open(&editor, last, window, cx);
                            key("y", window, cx)?;
                            key("backspace", window, cx)?;
                            if text(&editor, cx) != format!("{written}\n\n") {
                                return Err("the plus after the last block misplaced it".to_owned());
                            }
                            let viewport = editor
                                .read(cx)
                                .live()
                                .ok_or("preview went away")?
                                .list
                                .viewport_bounds();
                            click_at(
                                point(viewport.center().x, viewport.bottom() - px(8.)),
                                MouseButton::Left,
                                window,
                                cx,
                            );
                            if text(&editor, cx) != written || editing(&editor, cx) {
                                return Err(format!(
                                    "clicking below the document kept the emptied block: {:?}",
                                    text(&editor, cx)
                                ));
                            }
                            open(&editor, 1, window, cx);
                            let line = crate::source::LINE_HEIGHT.to_pixels(window.rem_size());
                            if editor
                                .read(cx)
                                .live()
                                .and_then(|live| live.height)
                                .is_none_or(|height| (height - line).abs() > px(0.5))
                            {
                                return Err("the new block did not open one line high".to_owned());
                            }
                            root.update(cx, |workspace, cx| {
                                workspace.apply_markdown(
                                    Markdown::Table {
                                        columns: 8,
                                        rows: 8,
                                    },
                                    window,
                                    cx,
                                )
                            });
                            Ok(editor)
                        })();
                        let editor = match result {
                            Ok(editor) => editor,
                            Err(error) => {
                                *finished.borrow_mut() = Err(error);
                                cx.quit();
                                return;
                            }
                        };
                        window.on_next_frame(move |window, cx| {
                            *finished.borrow_mut() = (|| {
                                let source = editor.read(cx);
                                let live = source.live().ok_or("preview went away")?;
                                let lines = live.rows[live.active].lines.len();
                                let height = live.height.ok_or("the table row was not measured")?;
                                let needed = crate::source::LINE_HEIGHT.to_pixels(window.rem_size())
                                    * lines as f32;
                                if lines != 9 || (height - needed).abs() > px(0.5) {
                                    return Err(format!(
                                        "the new table has {lines} lines in {height:?}, below {needed:?}"
                                    ));
                                }
                                let block = live
                                    .list
                                    .bounds_for_item(live.active)
                                    .ok_or("the table was not laid out")?;
                                let before = text(&editor, cx);
                                let margin = point(
                                    block.left() + rems(0.5).to_pixels(window.rem_size()),
                                    block.center().y,
                                );
                                click_at(margin, MouseButton::Left, window, cx);
                                if text(&editor, cx) != before || editing(&editor, cx) {
                                    return Err(
                                        "clicking beside the column kept the block open".to_owned()
                                    );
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
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_outline_follows_the_visible_caret_and_otherwise_the_view()
-> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;

    let themes = Themes::load()?;
    let fixture = (0..80)
        .map(|index| format!("# Heading {index}\n\nParagraph {index}.\n\n"))
        .collect::<String>();
    let outcome = Rc::new(RefCell::new(
        Err("the window did not finish drawing".into()),
    ));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| {
                Workspace::new(Some(Document::new(&fixture, None)), None, themes, None, window, cx)
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            let result = async {
                let timer = cx.background_executor().clone();
                handle.update(cx, |workspace, window, cx| {
                    workspace.outline_open = true;
                    workspace.change_mode(Mode::Source, window, cx);
                    workspace.go_to_document_line(12, window, cx);
                })?;
                timer.timer(Duration::from_millis(120)).await;
                handle.update(cx, |workspace, _, cx| {
                    workspace
                        .active()
                        .editor
                        .update(cx, |editor, cx| editor.scroll_to_line(0., cx));
                })?;
                timer.timer(Duration::from_millis(120)).await;
                let active = handle.update(cx, |workspace, _, cx| workspace.active_outline_heading(cx))?;
                if active != Some(3) {
                    return Err(format!("the outline did not follow the visible caret: {active:?}").into());
                }
                handle.update(cx, |workspace, _, cx| {
                    workspace
                        .active()
                        .editor
                        .update(cx, |editor, cx| editor.scroll_to_line(200., cx));
                })?;
                timer.timer(Duration::from_millis(120)).await;
                let (active, revealed) = handle.update(cx, |workspace, _, cx| {
                    (workspace.active_outline_heading(cx), workspace.outline_revealed)
                })?;
                if active != Some(50) || revealed != Some(50) {
                    return Err(format!(
                        "the outline did not follow the view once the caret left it: {active:?}, {revealed:?}"
                    )
                    .into());
                }
                Ok::<_, Box<dyn std::error::Error>>(())
            }
            .await;
            *finished.borrow_mut() = result;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outcome.replace(Ok(()))
}

#[test]
#[ignore = "requires a native display server, Enchant or Windows and a French dictionary"]
fn source_underlines_and_corrects_misspelt_words() -> Result<(), Box<dyn std::error::Error>> {
    const MARKDOWN: &str = "Le chat dort sur le canapé du salon pendant que la pluie tombe \
                            doucement sur le jardin, et il rêve d’une sour**ris**.\n\n`sourris`\n";
    const WORD: &str = "sour**ris";

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Some(handle) = open_document_window(MARKDOWN, themes, cx) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |_, window, cx| {
            let root = cx.entity();
            window.on_next_frame(move |window, cx| {
                let _ = press("ctrl-1", window, cx);
                let editor = root.read(cx).active().editor.clone();
                let word = MARKDOWN.find(WORD).unwrap_or_default();
                cx.spawn(async move |cx| {
                    let mut result = Err("the document was not checked".to_owned());
                    for _ in 0..100 {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(50))
                            .await;
                        match editor.read_with(cx, |editor, _| editor.misspelt_ranges()) {
                            Some(ranges) if ranges == [word..word + WORD.len()] => {
                                result = Ok(());
                                break;
                            }
                            Some(ranges) => {
                                result = Err(format!("misspelt {ranges:?}"));
                                break;
                            }
                            None => {}
                        }
                    }
                    if result.is_ok() {
                        result = cx
                            .update_window(handle.into(), |_, window, cx| {
                                let after = editor
                                    .read(cx)
                                    .point_for_byte(word + WORD.len())
                                    .ok_or("the source did not paint")?;
                                click_at(after, MouseButton::Right, window, cx);
                                if editor.read(cx).has_correction() {
                                    return Err(
                                        "the character after the word offered a correction"
                                            .to_owned(),
                                    );
                                }
                                if !editor.read(cx).offers_paragraph_language() {
                                    return Err(
                                        "a correct word offered no paragraph language".to_owned()
                                    );
                                }
                                press("escape", window, cx)?;
                                let target = editor
                                    .read(cx)
                                    .point_for_byte(word + 2)
                                    .ok_or("the source did not paint")?;
                                click_at(target, MouseButton::Right, window, cx);
                                Ok(())
                            })
                            .unwrap_or_else(|error| Err(error.to_string()));
                    }
                    if result.is_ok() {
                        let mut suggestions = Vec::new();
                        for _ in 0..100 {
                            suggestions = editor.read_with(cx, |editor, _| {
                                editor
                                    .correction_suggestions()
                                    .map(<[String]>::to_vec)
                                    .unwrap_or_default()
                            });
                            if !suggestions.is_empty() {
                                break;
                            }
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(20))
                                .await;
                        }
                        if !suggestions.iter().any(|word| word == "souris") {
                            result = Err(format!("suggested {suggestions:?}"));
                        }
                    }
                    if result.is_ok() {
                        result = cx
                            .update_window(handle.into(), |_, window, cx| {
                                let shown = crate::menu::probe::shown();
                                if !shown.iter().any(|id| id.contains("spelling-language")) {
                                    return Err(format!("the menu offered no language: {shown:?}"));
                                }
                                press("escape", window, cx)?;
                                if editor.read(cx).correction_suggestions().is_some() {
                                    return Err("closing the menu kept the correction".to_owned());
                                }
                                Ok(())
                            })
                            .unwrap_or_else(|error| Err(error.to_string()));
                    }
                    // Choosing English from the submenu underlines the French words of the
                    // paragraph, until automatic detection is chosen again.
                    let english = crate::spell::Speller::system().and_then(|speller| {
                        speller
                            .languages()
                            .into_iter()
                            .position(|(_, name)| name == "English")
                    });
                    let steps = english.map(|index| {
                        [
                            (format!("spelling-language-{index}"), true),
                            ("spelling-automatic-language".to_owned(), false),
                        ]
                    });
                    for (choice, english) in steps.into_iter().flatten() {
                        if result.is_err() {
                            break;
                        }
                        let executor = cx.background_executor().clone();
                        let pause = || executor.timer(std::time::Duration::from_millis(50));
                        result = cx
                            .update_window(handle.into(), |_, window, cx| {
                                let target = editor
                                    .read(cx)
                                    .point_for_byte(word + 2)
                                    .ok_or("the source did not paint")?;
                                // The last frame may still show the previous menu, since Escape draws
                                // before closing it: let the user see it gone before right-clicking.
                                window.draw(cx).clear(cx);
                                crate::menu::probe::forget();
                                click_at(target, MouseButton::Right, window, cx);
                                Ok(())
                            })
                            .unwrap_or_else(|error| Err(error.to_string()));
                        // Wait for the menu to paint: a loaded machine can take several frames.
                        for _ in 0..40 {
                            pause().await;
                            if crate::menu::probe::bounds("spelling-paragraph-language").is_some() {
                                break;
                            }
                        }
                        // Each hover draws at once: the compositor may report its own pointer
                        // before the next frame.
                        result = result.and_then(|()| {
                            cx.update_window(handle.into(), |_, window, cx| {
                                let parent =
                                    crate::menu::probe::bounds("spelling-paragraph-language")
                                        .ok_or("the menu offered no paragraph language")?;
                                window.dispatch_event(
                                    PlatformInput::MouseMove(MouseMoveEvent {
                                        position: parent.center(),
                                        ..Default::default()
                                    }),
                                    cx,
                                );
                                window.draw(cx).clear(cx);
                                let item = crate::menu::probe::bounds(&choice)
                                    .ok_or(format!("hovering did not open {choice}"))?;
                                // The pointer crosses the submenu before choosing an item.
                                window.dispatch_event(
                                    PlatformInput::MouseMove(MouseMoveEvent {
                                        position: item.center(),
                                        ..Default::default()
                                    }),
                                    cx,
                                );
                                window.draw(cx).clear(cx);
                                let item = crate::menu::probe::bounds(&choice)
                                    .ok_or(format!("hovering {choice} closed the submenu"))?;
                                click_at(item.center(), MouseButton::Left, window, cx);
                                Ok(())
                            })
                            .unwrap_or_else(|error| Err(error.to_string()))
                        });
                        if result.is_err() {
                            break;
                        }
                        result = Err(format!("choosing {choice} did not check the paragraph"));
                        for _ in 0..100 {
                            pause().await;
                            let count = editor
                                .read_with(cx, |editor, _| editor.misspelt_ranges())
                                .map(|ranges| ranges.len());
                            if count.is_some_and(|count| (count > 5) == english) {
                                result = Ok(());
                                break;
                            }
                        }
                    }
                    // Choosing a suggestion keeps the formatting marks inside the word.
                    if result.is_ok() {
                        result = cx
                            .update_window(handle.into(), |_, window, cx| {
                                let target = editor
                                    .read(cx)
                                    .point_for_byte(word + 2)
                                    .ok_or("the source did not paint")?;
                                window.draw(cx).clear(cx);
                                crate::menu::probe::forget();
                                click_at(target, MouseButton::Right, window, cx);
                                Ok(())
                            })
                            .unwrap_or_else(|error| Err(error.to_string()));
                    }
                    if result.is_ok() {
                        let mut item = None;
                        for _ in 0..100 {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(20))
                                .await;
                            item = editor
                                .read_with(cx, |editor, _| {
                                    editor
                                        .correction_suggestions()?
                                        .iter()
                                        .position(|word| word == "souris")
                                })
                                .and_then(|index| {
                                    crate::menu::probe::bounds(&format!(
                                        "spelling-suggestion-{index}"
                                    ))
                                });
                            if item.is_some() {
                                break;
                            }
                        }
                        result = item
                            .ok_or_else(|| "the menu did not suggest the word".to_owned())
                            .and_then(|item| {
                                cx.update_window(handle.into(), |_, window, cx| {
                                    click_at(item.center(), MouseButton::Left, window, cx);
                                    let text = editor.read(cx).document().rope().to_string();
                                    if text == MARKDOWN.replace(WORD, "sour**is") {
                                        Ok(())
                                    } else {
                                        Err(format!("the correction wrote {text:?}"))
                                    }
                                })
                                .unwrap_or_else(|error| Err(error.to_string()))
                            });
                    }
                    *finished.borrow_mut() = result;
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_find_bar_searches_the_source_and_replaces_matches() -> Result<(), Box<dyn std::error::Error>>
{
    use std::time::Duration;

    const MARKDOWN: &str = "# Alpha\n\nbeta [label](beta.md) Beta\n\n```\nbeta\n```\n";
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        bind_keys(cx);
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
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
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            let frame = async |cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
            };
            // Runs `step` on the window, then lets it draw.
            macro_rules! step {
                ($cx:expr, |$workspace:ident, $window:ident, $app:ident| $body:block) => {{
                    let result: Result<(), String> = $cx
                        .update_window(handle.into(), |root, $window, $app| {
                            let root = root.downcast::<Workspace>().unwrap();
                            let $workspace = root;
                            $body
                        })
                        .unwrap_or_else(|error| Err(error.to_string()));
                    frame($cx).await;
                    result
                }};
            }
            let keys = |keys: &[&'static str], window: &mut Window, cx: &mut App| {
                for key in keys {
                    window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
                }
            };
            let selected = |workspace: &Entity<Workspace>, cx: &App| {
                let editor = workspace.read(cx).active().editor.read(cx);
                let range = editor.selected_range();
                editor
                    .document()
                    .rope()
                    .byte_slice(range.clone())
                    .to_string()
                    + &format!("@{}", range.start)
            };
            let result = async {
                step!(cx, |root, window, cx| {
                    root.update(cx, |workspace, cx| {
                        workspace.change_mode(Mode::Source, window, cx)
                    });
                    Ok(())
                })?;
                step!(cx, |root, window, cx| {
                    keys(&["ctrl-f"], window, cx);
                    if !root.read(cx).find.open {
                        return Err("Ctrl+F did not open the find bar".into());
                    }
                    Ok(())
                })?;
                step!(cx, |_root, window, cx| {
                    keys(&["b", "e", "t", "a"], window, cx);
                    Ok(())
                })?;
                step!(cx, |root, _window, cx| {
                    let workspace = root.read(cx);
                    let editor = workspace.active().editor.read(cx);
                    if editor.search_matches().len() != 4 || selected(&root, cx) != "beta@9" {
                        return Err(format!(
                            "typing found {} matches and selected {}",
                            editor.search_matches().len(),
                            selected(&root, cx)
                        ));
                    }
                    Ok(())
                })?;
                step!(cx, |root, window, cx| {
                    keys(&["enter"], window, cx);
                    let next = selected(&root, cx);
                    keys(&["shift-enter", "shift-enter"], window, cx);
                    let previous = selected(&root, cx);
                    if next != "beta@22" || previous != "beta@41" {
                        return Err(format!(
                            "Enter selected {next}, Shift+Enter twice {previous}"
                        ));
                    }
                    keys(&["alt-c"], window, cx);
                    Ok(())
                })?;
                step!(cx, |root, _window, cx| {
                    let workspace = root.read(cx);
                    if !workspace.find.options.case_sensitive
                        || workspace.active().editor.read(cx).search_matches().len() != 3
                    {
                        return Err("Alt+C did not match the case".into());
                    }
                    Ok(())
                })?;
                step!(cx, |root, window, cx| {
                    root.update(cx, |workspace, cx| {
                        workspace.change_mode(Mode::Reader, window, cx)
                    });
                    keys(&["f3"], window, cx);
                    Ok(())
                })?;
                frame(cx).await;
                step!(cx, |root, window, cx| {
                    let workspace = root.read(cx);
                    let editor = workspace.active().editor.read(cx);
                    if editor.search_hit().get().is_none() {
                        return Err(format!(
                            "the reader did not paint the selected match {}",
                            selected(&root, cx)
                        ));
                    }
                    // In a link destination, the match highlights the link label.
                    for _ in 0..4 {
                        if selected(&root, cx) == "beta@22" {
                            break;
                        }
                        root.update(cx, |workspace, cx| workspace.find_next(true, window, cx));
                    }
                    Ok(())
                })?;
                frame(cx).await;
                step!(cx, |root, window, cx| {
                    if root
                        .read(cx)
                        .active()
                        .editor
                        .read(cx)
                        .search_hit()
                        .get()
                        .is_none()
                    {
                        return Err(
                            "the link label did not show the match in its destination".into()
                        );
                    }
                    keys(&["ctrl-h"], window, cx);
                    let workspace = root.read(cx);
                    if workspace.mode != Mode::Source || !workspace.find.replace {
                        return Err(
                            "Ctrl+H in Reader did not switch to Source with replacement".into()
                        );
                    }
                    Ok(())
                })?;
                step!(cx, |_root, window, cx| {
                    keys(&["g", "o"], window, cx);
                    Ok(())
                })?;
                step!(cx, |root, window, cx| {
                    keys(&["enter"], window, cx);
                    let text = root
                        .read(cx)
                        .active()
                        .editor
                        .read(cx)
                        .document()
                        .rope()
                        .to_string();
                    if text != MARKDOWN.replacen("beta.md", "go.md", 1)
                        || selected(&root, cx) != "beta@39"
                    {
                        return Err(format!("Enter replaced into {text:?}"));
                    }
                    keys(&["ctrl-alt-enter"], window, cx);
                    let text = root
                        .read(cx)
                        .active()
                        .editor
                        .read(cx)
                        .document()
                        .rope()
                        .to_string();
                    if text != "# Alpha\n\ngo [label](go.md) Beta\n\n```\ngo\n```\n" {
                        return Err(format!("Replace All produced {text:?}"));
                    }
                    Ok(())
                })?;
                step!(cx, |root, window, cx| {
                    keys(&["escape"], window, cx);
                    let workspace = root.read(cx);
                    let editor = workspace.active().editor.clone();
                    if workspace.find.open
                        || editor.read(cx).search_marks().is_some()
                        || !editor.read(cx).focus_handle(cx).is_focused(window)
                    {
                        return Err("Escape did not close the bar and return to the editor".into());
                    }
                    keys(&["ctrl-z"], window, cx);
                    let text = editor.read(cx).document().rope().to_string();
                    if text != MARKDOWN.replacen("beta.md", "go.md", 1) {
                        return Err(format!(
                            "undo did not restore Replace All at once: {text:?}"
                        ));
                    }
                    Ok(())
                })?;
                // The status bar's third command, after the folder and outline toggles.
                let toggle = |window: &mut Window| {
                    let frame = WindowFrame::new(window).content_bounds(window);
                    let bar = BAR_HEIGHT.to_pixels(window.rem_size());
                    point(frame.left() + bar * 2.5, frame.bottom() - bar / 2.)
                };
                step!(cx, |root, window, cx| {
                    click_at(toggle(window), MouseButton::Left, window, cx);
                    if !root.read(cx).find.open {
                        return Err("the status bar button did not open the find bar".into());
                    }
                    Ok(())
                })?;
                step!(cx, |root, window, cx| {
                    click_at(toggle(window), MouseButton::Left, window, cx);
                    if root.read(cx).find.open {
                        return Err("the status bar button did not close the find bar".into());
                    }
                    Ok(())
                })?;
                Ok::<(), String>(())
            }
            .await;
            *finished.borrow_mut() = result;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn split_reader_scrolls_up_into_a_measured_block_at_once() -> Result<(), Box<dyn std::error::Error>>
{
    let text = "A short paragraph on a single line.\n\n".repeat(80);
    let document = Document::new(&text, None);
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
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
            workspace.change_mode(Mode::Split, window, cx);
            workspace.follow_source(80., cx);
            let weak = cx.weak_entity();
            after_draw(window, move |_, cx| {
                let checked = weak.update(cx, |workspace, cx| -> Result<(), String> {
                    let tab = &mut workspace.tabs[workspace.selected];
                    let top = tab.reader_anchor();
                    if top.item < 2 {
                        return Err(format!("the Reader stayed at block {}", top.item));
                    }
                    // The block above the Reader's top was measured in the leading overdraw.
                    let above = scroll::BlockAnchor {
                        item: top.item - 1,
                        fraction: 0.5,
                    };
                    tab.scroll_reader(above, cx);
                    let reached = tab.reader_anchor();
                    if tab.pending_reader.is_some()
                        || reached.item != above.item
                        || (reached.fraction - above.fraction).abs() > 0.01
                    {
                        return Err(format!(
                            "scrolling up to block {} left the Reader at block {} ({})",
                            above.item, reached.item, reached.fraction
                        ));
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
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn the_session_is_saved_shortly_after_a_change() -> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.toml");
    let outcome: Rc<RefCell<Result<(), Box<dyn std::error::Error>>>> = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".into(),
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            let result = async {
                let timer = cx.background_executor().clone();
                let saved_mode = || -> Result<Option<String>, Box<dyn std::error::Error>> {
                    let Ok(text) = fs::read_to_string(&path) else {
                        return Ok(None);
                    };
                    let table: toml::Table = toml::from_str(&text)?;
                    Ok(table
                        .get("mode")
                        .and_then(|mode| mode.as_str())
                        .map(str::to_owned))
                };
                handle.update(cx, |workspace, window, cx| {
                    workspace.enable_session(path.clone(), None, window, cx);
                })?;
                for (mode, name) in [(Mode::Source, "source"), (Mode::Split, "split")] {
                    handle.update(cx, |workspace, window, cx| {
                        workspace.change_mode(mode, window, cx);
                    })?;
                    timer.timer(Duration::from_millis(300)).await;
                    if saved_mode()?.as_deref() == Some(name) {
                        return Err("the session was written before the save delay".into());
                    }
                    timer.timer(Duration::from_millis(1500)).await;
                    if saved_mode()?.as_deref() != Some(name) {
                        return Err(
                            format!("the session was not saved after switching to {name}").into(),
                        );
                    }
                }
                Ok(())
            }
            .await;
            *finished.borrow_mut() = result;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outcome.replace(Ok(()))
}

#[test]
#[ignore = "requires a native display server"]
fn resetting_preferences_restores_the_installed_state() -> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let directory = tempfile::tempdir()?;
    let saved = directory.path().join("saved.md");
    fs::write(&saved, "# Saved\n")?;
    let outcome: Rc<RefCell<Result<(), String>>> = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".into(),
    )));
    let finished = outcome.clone();
    let folder = directory.path().to_owned();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        let _ = handle.update(cx, move |workspace, window, cx| {
            workspace.open_paths(&[folder.clone(), saved.clone()], window, cx);
            workspace.add_tab(
                Document::from_draft("Draft", "", None),
                Mode::Source,
                window,
                cx,
            );
            workspace.markdown_completion = false;
            workspace.spell_check = false;
            workspace.auto_save = false;
            workspace.code_minimap = true;
            workspace.full_width = true;
            workspace.tab_position = TabPosition::Left;
            workspace.sidebar_open = true;
            workspace.outline_open = true;
            workspace.split_reversed = true;
            workspace.set_theme_mode(ThemeMode::Dark, cx);
            let other = match Language::system() {
                Language::French => Language::English,
                Language::English => Language::French,
            };
            workspace.select_language(other, cx);
            workspace.zoom(zoom::Zoom::In, window, cx);
            let recent = (
                workspace.recent_files.clone(),
                workspace.recent_folders.clone(),
            );
            workspace.open_settings(window, cx);
            workspace.request_reset_preferences(window, cx);
            let root = cx.entity();
            after_draw(window, move |window, cx| {
                let checked = if !window.has_active_prompt() || root.read(cx).settings_open {
                    Err("Reset preferences did not close the menu and ask for confirmation")
                } else {
                    root.update(cx, |workspace, cx| {
                        workspace.reset_preferences(window, cx);
                        let documents: Vec<_> = workspace
                            .tabs
                            .iter()
                            .map(|tab| tab.editor.read(cx).document().rope().to_string())
                            .collect();
                        if !workspace.markdown_completion
                            || !workspace.spell_check
                            || !workspace.auto_save
                            || workspace.code_minimap
                            || workspace.full_width
                            || workspace.tab_position != TabPosition::Top
                            || workspace.sidebar_open
                            || workspace.outline_open
                            || workspace.split_reversed
                            || workspace.theme_mode != ThemeMode::System
                            || I18n::get(cx).language() != Language::system()
                            || window.rem_size() != crate::dimensions::DEFAULT_REM_SIZE
                        {
                            Err("a setting or the layout kept its changed value")
                        } else if documents != ["Draft"] || workspace.mode != Mode::Reader {
                            Err("the reset did not keep only the unsaved draft in Reader")
                        } else if workspace.project_folder.is_some() {
                            Err("the opened folder stayed open")
                        } else if (
                            workspace.recent_files.clone(),
                            workspace.recent_folders.clone(),
                        ) != recent
                            || workspace.recent_files.is_empty()
                        {
                            Err("the recent paths changed")
                        } else {
                            Ok(())
                        }
                    })
                };
                *finished.borrow_mut() = checked.map_err(str::to_owned);
                cx.quit();
            });
        });
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

#[test]
#[ignore = "requires a native display server"]
fn resetting_preferences_restores_a_maximized_window() -> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome: Rc<RefCell<Result<(), Box<dyn std::error::Error>>>> = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".into(),
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(move |cx| Workspace::new(None, None, themes, None, window, cx))
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".into());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            let result = async {
                let timer = cx.background_executor().clone();
                handle.update(cx, |_, window, _| window.zoom_window())?;
                timer.timer(Duration::from_millis(500)).await;
                if !handle.update(cx, |_, window, _| window.is_maximized())? {
                    return Err("the test window could not be maximized".into());
                }
                handle.update(cx, |workspace, window, cx| {
                    workspace.reset_preferences(window, cx);
                })?;
                timer.timer(Duration::from_millis(800)).await;
                let (maximized, size) = handle.update(cx, |_, window, _| {
                    (
                        window.is_maximized(),
                        window.window_bounds().get_bounds().size,
                    )
                })?;
                let expected = crate::dimensions::default_window_size();
                if maximized
                    || (size.width - expected.width).abs() > px(1.)
                    || (size.height - expected.height).abs() > px(1.)
                {
                    return Err(format!(
                        "the window stayed maximized ({maximized}) or measured {size:?}"
                    )
                    .into());
                }
                Ok(())
            }
            .await;
            *finished.borrow_mut() = result;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outcome.replace(Ok(()))
}

/// Runs `check` on a window showing `markdown` in Reader, then quits.
fn check_document_window(
    markdown: &'static str,
    check: impl AsyncFnOnce(gpui::WindowHandle<Workspace>, &mut gpui::AsyncApp) -> Result<(), String>
    + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        let Some(handle) = open_document_window(markdown, themes, cx) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            draw(cx).await;
            *finished.borrow_mut() = check(handle, cx).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

/// Lets the window draw.
async fn draw(cx: &mut gpui::AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(100))
        .await;
}

/// Changes the workspace, then lets the window draw.
async fn change<T>(
    handle: gpui::WindowHandle<Workspace>,
    cx: &mut gpui::AsyncApp,
    run: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> T,
) -> Result<T, String> {
    let result = handle.update(cx, run).map_err(|error| error.to_string())?;
    draw(cx).await;
    Ok(result)
}

/// Presses each key, letting the window draw after it.
async fn press_all(
    handle: gpui::WindowHandle<Workspace>,
    cx: &mut gpui::AsyncApp,
    keys: &[&'static str],
) -> Result<(), String> {
    for key in keys {
        cx.update_window(handle.into(), |_, window, cx| press(key, window, cx))
            .map_err(|error| error.to_string())??;
        draw(cx).await;
    }
    Ok(())
}

fn source_text(workspace: &Workspace, cx: &App) -> String {
    let editor = workspace.active().editor.read(cx);
    editor.document().rope().to_string()
}

#[test]
#[ignore = "requires a native display server"]
fn digit_shortcuts_work_without_shift_on_azerty_keyboards() -> Result<(), Box<dyn std::error::Error>>
{
    check_document_window("Text", async |handle, cx| {
        for (key, mode) in [
            ("ctrl-&", Mode::Source),
            ("ctrl-é", Mode::Reader),
            ("ctrl-\"", Mode::Split),
            ("ctrl-'", Mode::LivePreview),
        ] {
            press_all(handle, cx, &[key]).await?;
            if !change(handle, cx, |workspace, _, _| workspace.mode == mode).await? {
                return Err(format!("{key} did not change the view mode"));
            }
        }
        press_all(handle, cx, &["ctrl-=", "ctrl-à"]).await?;
        let rem_size = change(handle, cx, |_, window, _| window.rem_size()).await?;
        if rem_size != crate::dimensions::DEFAULT_REM_SIZE {
            return Err(format!("ctrl-à left the rem size at {rem_size:?}"));
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn view_and_tab_shortcuts_close_the_palette() -> Result<(), Box<dyn std::error::Error>> {
    check_document_window("Text", async |handle, cx| {
        change(handle, cx, |workspace, window, cx| {
            workspace.add_tab(Document::new("Other", None), Mode::Reader, window, cx);
        })
        .await?;
        for shortcut in ["ctrl-1", "ctrl-tab"] {
            press_all(handle, cx, &["ctrl-shift-p"]).await?;
            if !change(handle, cx, |workspace, _, _| workspace.picker.is_some()).await? {
                return Err("Ctrl+Shift+P did not open the palette".into());
            }
            press_all(handle, cx, &[shortcut]).await?;
            if change(handle, cx, |workspace, _, _| workspace.picker.is_some()).await? {
                return Err(format!("{shortcut} left the palette over the document"));
            }
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn a_welcome_tab_offers_no_export_and_no_save() -> Result<(), Box<dyn std::error::Error>> {
    check_document_window("Text", async |handle, cx| {
        let exports = |workspace: &Workspace| {
            let exports = |index: &&usize| {
                matches!(
                    export::COMMANDS[**index].1,
                    export::Command::Export(_) | export::Command::Find(_)
                )
            };
            workspace.matches.iter().filter(exports).count()
        };
        press_all(handle, cx, &["ctrl-shift-p"]).await?;
        if change(handle, cx, |workspace, _, _| exports(workspace)).await? == 0 {
            return Err("the palette did not offer to export a document".into());
        }
        press_all(handle, cx, &["escape", "ctrl-n", "ctrl-shift-p"]).await?;
        if change(handle, cx, |workspace, _, _| exports(workspace)).await? != 0 {
            return Err("the palette offered to export the welcome page".into());
        }
        press_all(handle, cx, &["escape", "ctrl-s", "ctrl-shift-s"]).await?;
        if change(handle, cx, |workspace, _, _| workspace.dialog_open).await? {
            return Err("saving the welcome page opened a dialog".into());
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn the_highlighted_result_survives_caret_moves_and_index_updates()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let folder = dunce::canonicalize(directory.path())?;
    for name in ["b.md", "c.md", "d.md"] {
        fs::write(folder.join(name), "")?;
    }
    check_document_window("Text", async move |handle, cx| {
        press_all(handle, cx, &["ctrl-shift-p", "t", "down", "down", "left"]).await?;
        let index = change(handle, cx, |workspace, _, _| workspace.match_index).await?;
        if index != 2 {
            return Err(format!("moving the caret highlighted result {index}"));
        }
        press_all(handle, cx, &["escape"]).await?;
        let opened = folder.clone();
        change(handle, cx, |workspace, window, cx| {
            workspace.open_path(opened, window, cx)
        })
        .await?;
        press_all(handle, cx, &["ctrl-p", "down"]).await?;
        let before = change(handle, cx, |workspace, _, _| workspace.highlighted_file()).await?;
        fs::write(folder.join("a.md"), "").map_err(|error| error.to_string())?;
        change(handle, cx, |workspace, _, cx| workspace.refresh_folder(cx)).await?;
        draw(cx).await;
        let (after, count) = change(handle, cx, |workspace, _, _| {
            (workspace.highlighted_file(), workspace.matches.len())
        })
        .await?;
        if before != Some("c.md".into()) || after != before || count != 4 {
            return Err(format!(
                "the index update moved the highlight from {before:?} to {after:?} of {count}"
            ));
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn find_starts_at_the_moved_caret_and_escapes_a_selection_for_regex()
-> Result<(), Box<dyn std::error::Error>> {
    check_document_window("alpha\nbeta\nalpha\nbeta f(x\n", async |handle, cx| {
        let selection = |workspace: &mut Workspace, cx: &App| {
            workspace.active().editor.read(cx).selected_range()
        };
        press_all(handle, cx, &["ctrl-1", "ctrl-f"]).await?;
        change(handle, cx, |workspace, window, cx| {
            workspace.go_to_document_line(2, window, cx)
        })
        .await?;
        // Moves to the search field without going through Ctrl+F.
        change(handle, cx, |workspace, window, cx| {
            let field = workspace.find.query_focus(cx);
            window.focus(&field, cx);
        })
        .await?;
        press_all(handle, cx, &["b", "e", "t", "a"]).await?;
        // GPUI reports no focus change in an inactive window, as in headless Mutter.
        let (found, active) = change(handle, cx, |workspace, window, cx| {
            (selection(workspace, cx), window.is_window_active())
        })
        .await?;
        if active && found != (17..21) {
            return Err(format!(
                "the search selected {found:?} instead of the next match"
            ));
        }
        press_all(handle, cx, &["escape", "ctrl-end", "left", "shift-left"]).await?;
        press_all(handle, cx, &["shift-left", "shift-left"]).await?;
        change(handle, cx, |workspace, _, _| {
            workspace.find.options.regex = true
        })
        .await?;
        press_all(handle, cx, &["ctrl-f"]).await?;
        let matches = change(handle, cx, |workspace, _, cx| {
            workspace.active().editor.read(cx).search_matches().to_vec()
        })
        .await?;
        if matches.len() != 1 || matches[0] != (22..25) {
            return Err(format!("the selected text matched {matches:?} as a regex"));
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn escape_closes_the_html_menu_and_undo_spares_the_document_behind_the_settings()
-> Result<(), Box<dyn std::error::Error>> {
    check_document_window("Text", async |handle, cx| {
        press_all(handle, cx, &["ctrl-1", "x"]).await?;
        change(handle, cx, |workspace, _, cx| {
            workspace.html_menu = true;
            cx.notify();
        })
        .await?;
        press_all(handle, cx, &["escape"]).await?;
        if change(handle, cx, |workspace, _, _| workspace.html_menu).await? {
            return Err("Escape left the HTML tag menu open".into());
        }
        press_all(handle, cx, &["ctrl-2"]).await?;
        change(handle, cx, |workspace, window, cx| {
            workspace.open_settings(window, cx)
        })
        .await?;
        press_all(handle, cx, &["ctrl-z"]).await?;
        let text = change(handle, cx, |workspace, _, cx| source_text(workspace, cx)).await?;
        if text != "xText" {
            return Err(format!(
                "Ctrl+Z changed the document behind the settings: {text:?}"
            ));
        }
        press_all(handle, cx, &["escape", "ctrl-z"]).await?;
        let text = change(handle, cx, |workspace, _, cx| source_text(workspace, cx)).await?;
        if text != "Text" {
            return Err(format!("Ctrl+Z did not undo in Reader: {text:?}"));
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn words_are_counted_in_the_background_after_a_pause() -> Result<(), Box<dyn std::error::Error>> {
    check_document_window("one two", async |handle, cx| {
        let count = |workspace: &mut Workspace| workspace.word_count.map(|(.., count)| count);
        press_all(handle, cx, &["ctrl-1"]).await?;
        change(handle, cx, |workspace, _, cx| {
            workspace.show_word_count = true;
            cx.notify();
        })
        .await?;
        draw(cx).await;
        let first = change(handle, cx, |workspace, _, _| count(workspace)).await?;
        let typed = change(handle, cx, |workspace, window, cx| {
            workspace.active().editor.update(cx, |editor, cx| {
                editor.replace_text(0..0, "zero ", window, cx);
            });
            count(workspace)
        })
        .await?;
        let waiting = change(handle, cx, |workspace, _, _| count(workspace)).await?;
        for _ in 0..5 {
            draw(cx).await;
        }
        let last = change(handle, cx, |workspace, _, _| count(workspace)).await?;
        if (first, typed, waiting, last) != (Some(2), Some(2), Some(2), Some(3)) {
            return Err(format!(
                "the counts were {first:?}, {typed:?}, {waiting:?} then {last:?}"
            ));
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn source_and_reader_keep_the_displayed_place() -> Result<(), Box<dyn std::error::Error>> {
    let markdown = (0..200).map(|index| format!("Paragraph {index}\n\n"));
    check_document_window(markdown.collect::<String>().leak(), async |handle, cx| {
        let reader_line = |workspace: &mut Workspace, cx: &App| {
            let tab = workspace.active();
            scroll::for_block(tab.editor.read(cx).document(), tab.reader_anchor())
                .unwrap_or_default()
        };
        press_all(handle, cx, &["ctrl-1"]).await?;
        change(handle, cx, |workspace, _, cx| {
            let editor = workspace.active().editor.clone();
            editor.update(cx, |editor, cx| editor.scroll_to_line(200., cx));
        })
        .await?;
        press_all(handle, cx, &["ctrl-2"]).await?;
        let shown = change(handle, cx, |workspace, _, cx| reader_line(workspace, cx)).await?;
        if (shown - 200.).abs() > 1. {
            return Err(format!("Reader opened at line {shown} instead of 200"));
        }
        change(handle, cx, |workspace, _, cx| {
            workspace.follow_source(100., cx)
        })
        .await?;
        press_all(handle, cx, &["ctrl-1"]).await?;
        let shown = change(handle, cx, |workspace, _, cx| {
            workspace.active().editor.read(cx).top_line()
        })
        .await?;
        if (shown - 100.).abs() > 1. {
            return Err(format!("Source opened at line {shown} instead of 100"));
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn opening_files_keeps_the_view_mode_and_reports_every_failure()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let folder = dunce::canonicalize(directory.path())?;
    let note = folder.join("note.md");
    fs::write(&note, "Note")?;
    check_document_window("Text", async move |handle, cx| {
        press_all(handle, cx, &["ctrl-1"]).await?;
        let paths = [folder.join("first.md"), note, folder.join("second.md")];
        let (source, detail) = change(handle, cx, |workspace, window, cx| {
            workspace.open_paths(&paths, window, cx);
            let detail = workspace.notices.front().map(|notice| {
                let detail = notice.detail(&I18n::get(cx));
                detail.to_string()
            });
            (workspace.mode == Mode::Source, detail.unwrap_or_default())
        })
        .await?;
        if !source {
            return Err("opening a file left Source".into());
        }
        if !detail.contains("first.md") || !detail.contains("second.md") {
            return Err(format!("the error only reported {detail:?}"));
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn undo_composition_and_vertical_moves_place_the_caret() -> Result<(), Box<dyn std::error::Error>> {
    use gpui::EntityInputHandler;
    use std::time::Duration;

    let themes = Themes::load()?;
    let outcome = Rc::new(RefCell::new(Err(
        "the window did not finish drawing".to_owned()
    )));
    let finished = outcome.clone();
    application().run(move |cx| {
        bind_keys(cx);
        let bounds = WindowBounds::centered(None, size(px(640.), px(480.)), cx);
        let options = WindowOptions {
            window_bounds: Some(bounds),
            ..Default::default()
        };
        let Ok(handle) = cx.open_window(options, move |window, cx| {
            cx.new(move |cx| {
                Workspace::new(
                    Some(Document::new(&"ligne\n".repeat(60), None)),
                    None,
                    themes,
                    None,
                    window,
                    cx,
                )
            })
        }) else {
            *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
            cx.quit();
            return;
        };
        cx.spawn(async move |cx| {
            // Runs `step` on the active editor, then lets the window draw.
            macro_rules! step {
                (|$editor:ident, $window:ident, $app:ident| $body:block) => {{
                    let result: Result<(), String> = cx
                        .update_window(handle.into(), |root, $window, $app| {
                            let root = root.downcast::<Workspace>().unwrap();
                            let $editor = root.read($app).active().editor.clone();
                            $body
                        })
                        .unwrap_or_else(|error| Err(error.to_string()));
                    cx.background_executor()
                        .timer(Duration::from_millis(80))
                        .await;
                    result?
                }};
            }
            let keys = |keys: &[&'static str], window: &mut Window, cx: &mut App| {
                for key in keys {
                    window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
                }
            };
            let open = |editor: &Entity<SourceEditor>,
                        text: &str,
                        caret: usize,
                        window: &mut Window,
                        cx: &mut App| {
                editor.update(cx, |editor, cx| {
                    editor.set_document(Document::new(text, None), cx);
                    editor.activate_at(caret, window, cx);
                });
            };
            let text = |editor: &Entity<SourceEditor>, cx: &App| {
                editor.read(cx).document().rope().to_string()
            };
            let mode = |mode: Mode, cx: &mut gpui::AsyncApp| {
                handle
                    .update(cx, |workspace, window, cx| {
                        workspace.change_mode(mode, window, cx)
                    })
                    .map_err(|error| error.to_string())
            };
            let result: Result<(), String> = async {
                // Source was never drawn, so its height cannot give the page.
                mode(Mode::LivePreview, cx)?;
                step!(|_editor, _window, _cx| { Ok(()) });
                step!(|editor, window, cx| {
                    editor.update(cx, |editor, cx| editor.activate_at(0, window, cx));
                    Ok(())
                });
                step!(|editor, window, cx| {
                    keys(&["pagedown"], window, cx);
                    let line = editor.read(cx).position().0;
                    if line < 5 {
                        return Err(format!("a page in Visual Editing went to line {line}"));
                    }
                    Ok(())
                });
                step!(|editor, window, cx| {
                    let document = "Un.\n\nDeux.\n";
                    open(&editor, document, 0, window, cx);
                    Ok(())
                });
                // Moving the empty new block keeps the marks of the other blocks.
                step!(|editor, window, cx| {
                    editor.update(cx, |editor, cx| {
                        let revision = editor.document().revision();
                        editor.insert_block(revision, 2, window, cx);
                        let revision = editor.document().revision();
                        editor.insert_block(revision, 0, window, cx);
                        if editor.misspelt_ranges().is_none() {
                            return Err("moving a new block lost the misspellings".to_owned());
                        }
                        Ok(())
                    })
                });

                mode(Mode::Source, cx)?;
                step!(|editor, window, cx| {
                    open(&editor, "x\r\ny", 1, window, cx);
                    keys(&["a", "ctrl-z", "b"], window, cx);
                    let typed = text(&editor, cx);
                    if typed != "xb\r\ny" {
                        return Err(format!("typing after an undo produced {typed:?}"));
                    }
                    // Undo selects the replaced text again, redo follows the change.
                    keys(&["ctrl-a", "c", "ctrl-z"], window, cx);
                    let undone = editor.read(cx).selected_range();
                    keys(&["home", "ctrl-y"], window, cx);
                    let redone = editor.read(cx).selected_range();
                    if undone != (0..5) || redone != (1..1) {
                        return Err(format!("undo selected {undone:?}, redo {redone:?}"));
                    }
                    Ok(())
                });
                step!(|editor, window, cx| {
                    open(&editor, "", 0, window, cx);
                    editor.update(cx, |editor, cx| {
                        editor.replace_text_in_range(None, "f", window, cx);
                        editor.replace_and_mark_text_in_range(None, "^", None, window, cx);
                        editor.replace_text_in_range(None, "ê", window, cx);
                        editor.replace_text_in_range(None, "t", window, cx);
                    });
                    let composed = text(&editor, cx);
                    keys(&["ctrl-z"], window, cx);
                    let undone = text(&editor, cx);
                    if composed != "fêt" || !undone.is_empty() {
                        return Err(format!("undoing {composed:?} produced {undone:?}"));
                    }
                    Ok(())
                });
                step!(|editor, window, cx| {
                    open(&editor, "abcdef\nab\nabcdef", 5, window, cx);
                    Ok(())
                });
                step!(|editor, window, cx| {
                    keys(&["down", "down"], window, cx);
                    let kept = editor.read(cx).position();
                    keys(&["up", "left", "down"], window, cx);
                    let forgotten = editor.read(cx).position();
                    if kept != (2, 5) || forgotten != (2, 1) {
                        return Err(format!(
                            "vertical moves went to {kept:?}, then {forgotten:?}"
                        ));
                    }
                    Ok(())
                });
                step!(|editor, window, cx| {
                    let lines = "a\r\n\nb";
                    open(&editor, lines, 0, window, cx);
                    keys(&["ctrl-a", "tab"], window, cx);
                    let indented = text(&editor, cx);
                    let selected = editor.read(cx).selected_range();
                    keys(&["shift-tab"], window, cx);
                    let outdented = text(&editor, cx);
                    if indented != "    a\r\n\n    b" || selected != (0..13) || outdented != lines {
                        return Err(format!(
                            "Tab produced {indented:?} with {selected:?}, Shift+Tab {outdented:?}"
                        ));
                    }
                    Ok(())
                });

                // Each paragraph wraps over many rows, of which a page shows few.
                let paragraph = "mot ".repeat(200);
                step!(|editor, window, cx| {
                    let document = format!("{paragraph}\n\n").repeat(20);
                    open(&editor, &document, 0, window, cx);
                    Ok(())
                });
                step!(|editor, window, cx| {
                    keys(&["pagedown"], window, cx);
                    let position = editor.read(cx).position();
                    if position.0 > 2 || position == (0, 0) {
                        return Err(format!("a page in Source went to {position:?}"));
                    }
                    Ok(())
                });
                step!(|editor, window, cx| {
                    editor.update(cx, |editor, cx| {
                        let end = editor.document().rope().line_to_byte(21) - 2;
                        editor.activate_at(end, window, cx);
                        editor.scroll_to_line(0., cx);
                        editor.center_caret(cx);
                        if editor.visible_caret_line().is_none() {
                            return Err("the centered caret is off-screen".to_owned());
                        }
                        Ok(())
                    })
                });

                // Two changes before the next frame.
                step!(|editor, window, cx| {
                    open(&editor, "Un mot", 0, window, cx);
                    Ok(())
                });
                step!(|editor, window, cx| {
                    keys(&["a", "right", "b"], window, cx);
                    editor.update(cx, |editor, cx| {
                        editor.step_history(false, window, cx);
                        editor.step_history(false, window, cx);
                        if editor.document().rope() != "Un mot"
                            || editor.misspelt_ranges().is_none()
                        {
                            return Err("undoing twice lost the misspellings".to_owned());
                        }
                        Ok(())
                    })
                });
                step!(|editor, _window, cx| {
                    let editor = editor.read(cx);
                    if editor.needs_spelling() {
                        return Err("the document waits for a check".to_owned());
                    }
                    if let Some(speller) = crate::spell::Speller::system() {
                        speller.accept(0, "mdenmdenmden", true);
                        if !editor.needs_spelling() {
                            return Err("accepting a word checks no other document".to_owned());
                        }
                    }
                    Ok(())
                });
                Ok(())
            }
            .await;
            *finished.borrow_mut() = result;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outcome.replace(Ok(())).map_err(Into::into)
}

/// Opens `text` from a file named `note.md` in a window without watcher nor session.
fn check_file_window(
    text: &'static str,
    check: impl AsyncFnOnce(
        gpui::WindowHandle<Workspace>,
        &mut gpui::AsyncApp,
        &Path,
    ) -> Result<(), String>
    + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let path = dunce::canonicalize(directory.path())?.join("note.md");
    fs::write(&path, text)?;
    check_document_window("", async move |handle, cx| {
        change(handle, cx, |workspace, window, cx| {
            workspace.open_path(path.clone(), window, cx);
            workspace.change_mode(Mode::Source, window, cx);
        })
        .await?;
        let checked = check(handle, cx, &path).await;
        drop(directory);
        checked
    })
}

fn write_text(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|error| error.to_string())
}

fn edit_source(workspace: &Workspace, start: usize, text: &str, cx: &mut Context<Workspace>) {
    workspace.active().editor.update(cx, |editor, cx| {
        let _ = editor.document_mut().apply_edit(start..start, text);
        cx.notify();
    });
}

#[test]
#[ignore = "requires a native display server"]
fn a_reload_keeps_the_caret_and_can_be_undone() -> Result<(), Box<dyn std::error::Error>> {
    check_file_window("one\n\ntwo\n\nthree\n", async |handle, cx, path| {
        for mode in [Mode::Source, Mode::LivePreview] {
            write_text(path, "one\n\ntwo\n\nthree\n")?;
            change(handle, cx, |workspace, window, cx| {
                workspace.recheck_disk(cx);
                workspace.change_mode(mode, window, cx);
            })
            .await?;
            change(handle, cx, |workspace, window, cx| {
                workspace.active().editor.update(cx, |editor, cx| {
                    // Between "th" and "ree".
                    editor.activate_at(12, window, cx);
                });
            })
            .await?;
            write_text(path, "ONE\n\nadded\n\ntwo\n\nthree\n")?;
            let path = path.to_owned();
            change(handle, cx, move |workspace, _, cx| {
                workspace.files_changed(vec![path], cx);
                if workspace.active().reload.is_none() {
                    return Err("the reload was not marked".to_owned());
                }
                Ok(())
            })
            .await??;
            press_all(handle, cx, &["x"]).await?;
            let text = change(handle, cx, |workspace, _, cx| source_text(workspace, cx)).await?;
            if text != "ONE\n\nadded\n\ntwo\n\nthxree\n" {
                return Err(format!("the caret did not follow its text: {text:?}"));
            }
            press_all(handle, cx, &["ctrl-z", "ctrl-z"]).await?;
            let text = change(handle, cx, |workspace, _, cx| source_text(workspace, cx)).await?;
            if text != "one\n\ntwo\n\nthree\n" {
                return Err(format!("the reload was not undone: {text:?}"));
            }
            change(handle, cx, |workspace, window, cx| {
                workspace.save(false, window, cx);
                workspace.ignore_external_change(cx);
                workspace.save(false, window, cx);
            })
            .await?;
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn a_background_check_spares_a_tab_edited_or_saved_meanwhile()
-> Result<(), Box<dyn std::error::Error>> {
    check_file_window("old\n", async |handle, cx, path| {
        write_text(path, "external\n")?;
        // The edit and the save happen before the reading comes back.
        change(handle, cx, |workspace, _, cx| {
            workspace.recheck_disk(cx);
            edit_source(workspace, 0, "my ", cx);
        })
        .await?;
        let text = change(handle, cx, |workspace, _, cx| source_text(workspace, cx)).await?;
        if text != "my old\n" {
            return Err(format!("the check replaced an edit: {text:?}"));
        }
        change(handle, cx, |workspace, window, cx| {
            workspace.recheck_disk(cx);
            workspace.save(false, window, cx);
            workspace.ignore_external_change(cx);
            workspace.save(false, window, cx);
        })
        .await?;
        let (text, saved) = change(handle, cx, |workspace, _, cx| {
            let tab = workspace.active();
            let dirty = tab.editor.read(cx).document().is_dirty();
            (source_text(workspace, cx), tab.disk.is_none() && !dirty)
        })
        .await?;
        if text != "my old\n" || !saved {
            return Err(format!("the check undid a save: {text:?}"));
        }
        write_text(path, "external again\n")?;
        change(handle, cx, |workspace, _, cx| workspace.recheck_disk(cx)).await?;
        let text = change(handle, cx, |workspace, _, cx| source_text(workspace, cx)).await?;
        if text != "external again\n" {
            return Err(format!("the check missed a change: {text:?}"));
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn saving_a_renamed_file_still_warns_about_its_changes() -> Result<(), Box<dyn std::error::Error>> {
    check_file_window("old\n", async |handle, cx, path| {
        // Another path now leads to the file: a new case on Windows, a link elsewhere.
        let renamed = path.with_file_name("Note.md");
        fs::rename(path, &renamed).map_err(|error| error.to_string())?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&renamed, path).map_err(|error| error.to_string())?;
        write_text(&renamed, "external\n")?;
        let warned = change(handle, cx, |workspace, window, cx| {
            edit_source(workspace, 0, "my ", cx);
            workspace.save(false, window, cx);
            workspace.active().disk.is_some()
        })
        .await?;
        let text = fs::read_to_string(&renamed).map_err(|error| error.to_string())?;
        if !warned || text != "external\n" {
            return Err(format!("the external change was overwritten: {text:?}"));
        }
        Ok(())
    })
}

#[cfg(windows)]
#[test]
#[ignore = "requires a native display server"]
fn an_auto_save_waits_for_a_held_file_and_reports_a_lasting_failure_once()
-> Result<(), Box<dyn std::error::Error>> {
    use std::os::windows::fs::OpenOptionsExt;

    check_file_window("old\n", async |handle, cx, path| {
        // Waits for the active tab to count this many failures, and tells whether a dialog is open.
        let failures = async |count: u32, cx: &mut gpui::AsyncApp| -> Result<bool, String> {
            for _ in 0..200 {
                let (reached, dialog) = change(handle, cx, |workspace, _, _| {
                    (workspace.active().save_failures, workspace.dialog_open)
                })
                .await?;
                if reached == count {
                    return Ok(dialog);
                }
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
            }
            Err(format!("the auto-save did not reach {count} failures"))
        };
        // Shares reading and writing, not deletion.
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(path)
            .map_err(|error| error.to_string())?;
        change(handle, cx, |workspace, _, cx| {
            edit_source(workspace, 0, "my ", cx)
        })
        .await?;
        if failures(1, cx).await? {
            return Err("the first failure was not kept quiet".into());
        }
        drop(held);
        failures(0, cx).await?;
        let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
        if text != "my old\n" {
            return Err(format!("the auto-save did not try again: {text:?}"));
        }

        let set_readonly = |readonly| -> Result<(), String> {
            let mut permissions = fs::metadata(path)
                .map_err(|error| error.to_string())?
                .permissions();
            permissions.set_readonly(readonly);
            fs::set_permissions(path, permissions).map_err(|error| error.to_string())
        };
        set_readonly(true)?;
        change(handle, cx, |workspace, _, cx| {
            edit_source(workspace, 0, "again ", cx)
        })
        .await?;
        if !failures(2, cx).await? {
            return Err("a lasting failure was not reported".into());
        }
        press_all(handle, cx, &["escape"]).await?;
        change(handle, cx, |workspace, _, cx| {
            edit_source(workspace, 0, "and ", cx)
        })
        .await?;
        let reported = failures(3, cx).await?;
        set_readonly(false)?;
        if reported {
            return Err("the same failure was reported again".into());
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn a_restored_draft_is_saved_automatically() -> Result<(), Box<dyn std::error::Error>> {
    check_file_window("old\n", async |handle, cx, path| {
        let session = path.with_file_name("session.toml");
        let location = path.display().to_string().replace('\\', "\\\\");
        write_text(
            &session,
            &format!(
                "mode = 'source'\n[[tabs]]\npath = \"{location}\"\n\
                 [tabs.draft]\ntext = \"new\\n\"\nsaved = \"old\\n\"\n"
            ),
        )?;
        change(handle, cx, |workspace, window, cx| {
            let restored = Session::restore(&session);
            workspace.restore_session(session, restored, window, cx);
        })
        .await?;
        let timer = cx.background_executor().clone();
        timer
            .timer(AUTO_SAVE_DELAY + Duration::from_millis(300))
            .await;
        let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
        if text != "new\n" {
            return Err(format!("the restored draft was not saved: {text:?}"));
        }
        Ok(())
    })
}

/// Shows `text` in the active tab and lets it draw.
async fn show_text(
    handle: gpui::WindowHandle<Workspace>,
    cx: &mut gpui::AsyncApp,
    text: &str,
) -> Result<(), String> {
    change(handle, cx, |workspace, _, cx| {
        workspace.active().editor.update(cx, |editor, cx| {
            let path = editor.document().path().map(Path::to_owned);
            editor.set_document(Document::new(text, path), cx);
        });
    })
    .await
}

#[test]
#[ignore = "requires a native display server"]
fn the_reader_shows_and_copies_every_kind_of_text() -> Result<(), Box<dyn std::error::Error>> {
    check_document_window("", async |handle, cx| {
        for (markdown, expected) in [
            (
                "$E = mc^2$\n\n- $x$\n\n<sup>2</sup>\n",
                "$E = mc^2$\n\n$x$\n\n2",
            ),
            (
                "| A | B |\n|:--|--:|\n| $$x^2$$ | $y$ |\n",
                "A\tB\n$$x^2$$\t$y$",
            ),
            (
                "<hr>\nImportant text\n\nAfter\n",
                "Important text\n\n\nAfter",
            ),
            ("- [ ] one\n- [x] two\n", "one\ntwo"),
        ] {
            show_text(handle, cx, markdown).await?;
            let copied = change(handle, cx, |workspace, window, cx| {
                workspace.change_mode(Mode::Reader, window, cx);
                let editor = workspace.active().editor.clone();
                crate::reader::select_all(&editor, cx);
                crate::reader::selected_text(&editor, cx)
            })
            .await?;
            if copied.as_deref() != Some(expected) {
                return Err(format!("{markdown:?} was copied as {copied:?}"));
            }
        }
        show_text(handle, cx, "![](missing.png)\n").await?;
        let copied = change(handle, cx, |workspace, _, cx| {
            let editor = workspace.active().editor.clone();
            crate::reader::select_all(&editor, cx);
            crate::reader::copy_selection(&editor, false, cx)
        })
        .await?;
        if copied {
            return Err("an image alone emptied the clipboard".into());
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn the_reader_selects_aligned_text_under_the_pointer() -> Result<(), Box<dyn std::error::Error>> {
    const TABLE: &str = "| Left | Right |\n|:--|--:|\n| x | alpha beta gamma |\n";

    check_document_window(TABLE, async |handle, cx| {
        press_all(handle, cx, &["ctrl-2"]).await?;
        for word in ["alpha", "gamma"] {
            let position = change(handle, cx, |workspace, _, cx| {
                let editor = workspace.active().editor.clone();
                editor.read(cx).reader_selection.text_point(word, 2)
            })
            .await?
            .ok_or("the table did not paint")?;
            cx.update_window(handle.into(), |_, window, cx| {
                let button = MouseButton::Left;
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button,
                        position,
                        click_count: 2,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button,
                        position,
                        click_count: 2,
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .map_err(|error| error.to_string())?;
            draw(cx).await;
            let selected = change(handle, cx, |workspace, _, cx| {
                crate::reader::selected_text(&workspace.active().editor, cx)
            })
            .await?;
            if selected.as_deref() != Some(word) {
                return Err(format!("double-clicking {word:?} selected {selected:?}"));
            }
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn dragging_beyond_the_reader_scrolls_the_split_source() -> Result<(), Box<dyn std::error::Error>> {
    check_document_window("", async |handle, cx| {
        let text: String = (0..80).map(|row| format!("Paragraph {row}.\n\n")).collect();
        show_text(handle, cx, &text).await?;
        press_all(handle, cx, &["ctrl-3"]).await?;
        let (start, bottom) = change(handle, cx, |workspace, _, cx| {
            let tab = workspace.active();
            let start = tab
                .editor
                .read(cx)
                .reader_selection
                .text_point("Paragraph 1.", 2);
            (start, tab.reader.viewport_bounds().bottom())
        })
        .await?;
        let start = start.ok_or("the Reader did not paint")?;
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position: start,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(start.x, bottom + px(400.)),
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }),
                cx,
            );
        })
        .map_err(|error| error.to_string())?;
        draw(cx).await;
        let (reader, source) = change(handle, cx, |workspace, _, cx| {
            let tab = workspace.active();
            let source = tab.editor.read(cx).top_line();
            (tab.reader.logical_scroll_top().item_ix, source)
        })
        .await?;
        if reader == 0 || source <= 0. {
            return Err(format!(
                "the Reader is at block {reader}, the source at line {source}"
            ));
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn adding_a_paragraph_in_visual_editing_keeps_the_view_in_place()
-> Result<(), Box<dyn std::error::Error>> {
    check_document_window("", async |handle, cx| {
        let text: String = (0..40).map(|row| format!("Paragraph {row}\n\n")).collect();
        show_text(handle, cx, &text).await?;
        press_all(handle, cx, &["ctrl-4"]).await?;
        let caret = text.find("Paragraph 5\n").ok_or("no paragraph")? + "Paragraph 5".len();
        let top = |workspace: &Workspace, cx: &App| {
            let live = workspace.active().editor.read(cx).live()?;
            let bounds = live.list.bounds_for_item(live.active)?;
            Some(bounds.top())
        };
        change(handle, cx, |workspace, window, cx| {
            let editor = workspace.active().editor.clone();
            editor.update(cx, |editor, cx| editor.activate_at(caret, window, cx));
        })
        .await?;
        let before = change(handle, cx, |workspace, _, cx| top(workspace, cx)).await?;
        change(handle, cx, |workspace, window, cx| {
            let editor = workspace.active().editor.clone();
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(Some(caret..caret), "\n\nNew", window, cx);
            });
        })
        .await?;
        let after = change(handle, cx, |workspace, _, cx| top(workspace, cx)).await?;
        let moved = before.zip(after).map(|(before, after)| after - before);
        if !moved.is_some_and(|moved| moved > Pixels::ZERO && moved < px(100.)) {
            return Err(format!(
                "the edited block went from {before:?} to {after:?}"
            ));
        }
        Ok(())
    })
}

/// The test runs on a stack of the size that Windows gives to the interface.
#[test]
#[ignore = "requires a native display server"]
fn deeply_nested_blocks_do_not_overflow_the_stack() -> Result<(), Box<dyn std::error::Error>> {
    let run = || {
        check_document_window("", async |handle, cx| {
            let quotes = format!("{} deep\n", ">".repeat(5_000));
            let items: String = (0..300)
                .map(|depth| format!("{}- item {depth}\n", "  ".repeat(depth)))
                .collect();
            for (text, end) in [(quotes, "deep"), (items, "item 299")] {
                show_text(handle, cx, &text).await?;
                for mode in ["ctrl-2", "ctrl-4"] {
                    press_all(handle, cx, &[mode]).await?;
                }
                let copied = change(handle, cx, |workspace, _, cx| {
                    let editor = workspace.active().editor.clone();
                    crate::reader::select_all(&editor, cx);
                    crate::reader::selected_text(&editor, cx)
                })
                .await?
                .unwrap_or_default();
                if !copied.ends_with(end) {
                    return Err(format!("the deepest text is missing: {copied:?}"));
                }
            }
            Ok(())
        })
        .map_err(|error| error.to_string())
    };
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(run)?
        .join()
        .map_err(|_| "the window thread panicked")??;
    Ok(())
}

#[test]
#[ignore = "requires a native display server"]
fn images_follow_their_files_and_leave_with_their_tab() -> Result<(), Box<dyn std::error::Error>> {
    const MARKDOWN: &str = "![](picture.png)\n\n| A |\n|---|\n| ![](picture.png) |\n";

    check_file_window(MARKDOWN, async |handle, cx, path| {
        let store = |height| {
            image::RgbaImage::new(20, height)
                .save(path.with_file_name("picture.png"))
                .map_err(|error| error.to_string())
        };
        let heights = async |cx: &mut gpui::AsyncApp| {
            change(handle, cx, |_, window, _| {
                crate::reader::paint_probe::take();
                window.refresh();
            })
            .await?;
            change(handle, cx, |_, _, _| {
                let mut heights = [Pixels::ZERO; 2];
                for (row, bounds) in crate::reader::paint_probe::take() {
                    heights[row] = bounds.size.height;
                }
                heights
            })
            .await
        };
        store(20)?;
        press_all(handle, cx, &["ctrl-2"]).await?;
        draw(cx).await;
        let small = heights(cx).await?;
        store(120)?;
        // Local images are checked again after a second.
        cx.background_executor()
            .timer(Duration::from_millis(1_100))
            .await;
        heights(cx).await?;
        draw(cx).await;
        let large = heights(cx).await?;
        for (small, large) in small.into_iter().zip(large) {
            if (large - small - px(100.)).abs() > px(1.) {
                return Err(format!("the image row went from {small:?} to {large:?}"));
            }
        }
        let images = change(handle, cx, |workspace, window, cx| {
            let images = workspace.active().editor.read(cx).images.downgrade();
            workspace.close_tab(workspace.active().id(), window, cx);
            images
        })
        .await?;
        if images.upgrade().is_some() {
            return Err("the images outlived their tab".into());
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a native display server"]
fn dropped_images_are_linked_where_they_fell_while_typing_goes_on()
-> Result<(), Box<dyn std::error::Error>> {
    check_file_window("one two\n", async |handle, cx, path| {
        let folder = path.parent().ok_or("no folder")?.to_owned();
        let picture = folder.join("picture.png");
        image::RgbaImage::new(1_000, 1_000)
            .save(&picture)
            .map_err(|error| error.to_string())?;
        change(handle, cx, |workspace, window, cx| {
            let editor = workspace.active().editor.clone();
            editor.update(cx, |editor, cx| {
                let files = ExternalPaths(vec![picture].into());
                editor.drop_files(&files, Some(4), window, cx);
                // The image is converted meanwhile.
                editor.replace_text_in_range(Some(4..4), "typed ", window, cx);
                editor.replace_text_in_range(Some(0..0), "zero ", window, cx);
            });
        })
        .await?;
        let mut text = String::new();
        for _ in 0..50 {
            text = change(handle, cx, |workspace, _, cx| source_text(workspace, cx)).await?;
            if text.contains("![]") {
                break;
            }
        }
        let caret = change(handle, cx, |workspace, _, cx| {
            workspace.active().editor.read(cx).selected_range()
        })
        .await?;
        let link = text
            .strip_prefix("zero one ")
            .and_then(|text| text.strip_suffix("typed two\n"));
        let Some(name) = link.and_then(|link| link.strip_prefix("![](")?.strip_suffix(')')) else {
            return Err(format!("the image was linked in {text:?}"));
        };
        if caret != (5..5) || !folder.join(name).is_file() {
            return Err(format!("the caret is at {caret:?}, the image at {name:?}"));
        }
        Ok(())
    })
}
