use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

use gpui::{Context, FontWeight, Role, SharedString, Window, div, prelude::*, rems, rgb};

use super::{Workspace, button, panels::navigation_path_name};
use crate::{
    i18n::{I18n, Message},
    icons::{Icon, attach_tooltip},
};

pub(super) const RECENT_PATH_LIMIT: usize = 8;
const MISSING_OPACITY: f32 = 0.5;

pub(super) fn remember_path(paths: &mut Vec<PathBuf>, path: PathBuf) {
    paths.retain(|entry| entry != &path);
    paths.insert(0, path);
    paths.truncate(RECENT_PATH_LIMIT);
}

fn compact_path(path: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let parts = path.graphemes(true).collect::<Vec<_>>();
    if parts.len() <= 42 {
        return path.to_owned();
    }
    format!(
        "{}…{}",
        parts[..10].concat(),
        parts[parts.len() - 31..].concat()
    )
}

fn check_recent_path(path: &Path, folder: bool) -> io::Result<()> {
    let metadata = fs::metadata(path)?;
    if folder {
        fs::read_dir(path)?;
    } else if metadata.is_file() {
        fs::File::open(path)?;
    } else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    Ok(())
}

impl Workspace {
    pub(super) fn refresh_recent_paths(&mut self, cx: &mut Context<Self>) {
        let paths: Vec<_> = self
            .recent_files
            .iter()
            .cloned()
            .map(|path| (false, path))
            .chain(self.recent_folders.iter().cloned().map(|path| (true, path)))
            .collect();
        self.recent_check = (!paths.is_empty()).then(|| {
            cx.spawn(async move |weak, cx| {
                let errors = cx
                    .background_spawn(async move {
                        paths
                            .into_iter()
                            .filter_map(|(folder, path)| {
                                let error = check_recent_path(&path, folder).err()?;
                                Some(((folder, path), error.kind()))
                            })
                            .collect::<HashMap<_, _>>()
                    })
                    .await;
                let _ = weak.update(cx, |workspace, cx| {
                    if workspace.recent_errors != errors {
                        workspace.recent_errors = errors;
                        cx.notify();
                    }
                });
            })
        });
    }

    fn open_recent_path(
        &mut self,
        folder: bool,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recent_check = None;
        let result = check_recent_path(path, folder).and_then(|()| {
            if folder {
                self.open_folder_path(path.to_owned(), window, cx);
                Ok(())
            } else {
                self.open_file(path.to_owned(), window, cx)
            }
        });
        let key = (folder, path.to_owned());
        match result {
            Ok(()) => {
                self.recent_errors.remove(&key);
            }
            Err(error) => {
                self.recent_errors.insert(key, error.kind());
            }
        }
        cx.notify();
    }

    pub(super) fn welcome_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let folder_name = self.folder.as_deref().map(navigation_path_name);
        let action = |id, label, primary| {
            let (icon, shortcut) = match id {
                "open-file" => (Some(Icon::FileText), Some("Ctrl+O")),
                "open-workspace" => (Some(Icon::FolderOpen), Some("Ctrl+Shift+O")),
                "create-file" => (Some(Icon::Plus), None),
                _ => (None, None),
            };
            let content = div()
                .flex()
                .items_center()
                .gap_2()
                .when_some(icon, |row, icon| {
                    row.child(icon.render(if primary {
                        theme.accent
                    } else {
                        theme.foreground
                    }))
                })
                .child(i18n.text(label))
                .when_some(shortcut, |row, key| {
                    row.child(div().text_xs().text_color(rgb(theme.muted)).child(key))
                });
            button(id, content, primary, theme)
                .role(Role::Button)
                .tab_index(0)
                .focus_visible(move |style| style.bg(rgb(theme.raised)))
        };
        div().id("welcome").size_full().overflow_y_scroll().child(
            div()
                .min_h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .p_4()
                .text_center()
                .child(Icon::Mden.sized(theme.foreground, rems(5.)))
                .child(
                    div().text_xl().font_weight(FontWeight::MEDIUM).child(
                        folder_name
                            .as_deref()
                            .map(SharedString::from)
                            .unwrap_or_else(|| {
                                i18n.text(if self.home_open {
                                    Message::OpenOrCreate
                                } else if self.tabs.len() == 1 {
                                    Message::NoDocument
                                } else {
                                    Message::NewTab
                                })
                            }),
                    ),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme.muted))
                        .child(i18n.text(if folder_name.is_some() && self.sidebar_open {
                            Message::ChooseFileInFolder
                        } else {
                            Message::DropFilesOrFolder
                        })),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap_1()
                        .mt_4()
                        .text_sm()
                        .child(action("open-file", Message::OpenMarkdown, true).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.choose_paths(false, false, window, cx);
                            }),
                        ))
                        .child(
                            action("open-workspace", Message::OpenFolder, false).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.choose_paths(true, false, window, cx);
                                }),
                            ),
                        )
                        .child(action("create-file", Message::NewDocument, false).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.create_document(window, cx);
                            }),
                        )),
                )
                .when(
                    !self.recent_files.is_empty() || !self.recent_folders.is_empty(),
                    |page| {
                        page.child(
                            div()
                                .flex()
                                .flex_col()
                                .w_full()
                                .max_w(rems(42.))
                                .mt_6()
                                .gap_6()
                                .text_left()
                                .when(!self.recent_files.is_empty(), |lists| {
                                    lists.child(self.recent_paths(false, cx))
                                })
                                .when(!self.recent_folders.is_empty(), |lists| {
                                    lists.child(self.recent_paths(true, cx))
                                })
                                .child(div().flex().justify_end().text_xs().child(
                                    action("clear-recent", Message::ClearRecent, false).on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.recent_files.clear();
                                            this.recent_folders.clear();
                                            this.recent_errors.clear();
                                            this.recent_check = None;
                                            window.focus(&this.focus, cx);
                                            cx.notify();
                                        }),
                                    ),
                                )),
                        )
                    },
                ),
        )
    }

    fn recent_paths(&self, folders: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let (id, heading, icon, paths) = if folders {
            (
                "recent-folders",
                Message::RecentFolders,
                Icon::Folder,
                &self.recent_folders,
            )
        } else {
            (
                "recent-files",
                Message::RecentFiles,
                Icon::FileText,
                &self.recent_files,
            )
        };
        div()
            .id(id)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .px_2()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(i18n.text(heading)),
            )
            .children(paths.iter().enumerate().map(|(index, path)| {
                let path = path.clone();
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                let name = name.replace(['\r', '\n'], " ");
                let display = path.to_string_lossy().replace(['\r', '\n'], " ");
                let error = self.recent_errors.get(&(folders, path.clone())).copied();
                let missing = error == Some(io::ErrorKind::NotFound);
                let status = error.map(|kind| {
                    i18n.text(if kind == io::ErrorKind::NotFound {
                        Message::RecentMissing
                    } else {
                        Message::RecentInaccessible
                    })
                });
                let open_path = path.clone();
                let open = div()
                    .id("open")
                    .role(Role::Button)
                    .aria_label(display.clone())
                    .when_some(status.clone(), |row, status| row.aria_description(status))
                    .tab_index(0)
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(move |row| row.bg(rgb(theme.raised)))
                    .focus_visible(move |row| row.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_recent_path(folders, &open_path, window, cx);
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .when(missing, |icon| icon.opacity(MISSING_OPACITY))
                            .child(icon.render(theme.muted)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_sm()
                            .when(missing, |name| name.opacity(MISSING_OPACITY))
                            .child(name),
                    )
                    .child(
                        div()
                            .when(missing, |status| status.opacity(MISSING_OPACITY))
                            .min_w_0()
                            .max_w(gpui::relative(0.55))
                            .truncate()
                            .text_xs()
                            .text_color(rgb(theme.muted))
                            .child(status.unwrap_or_else(|| compact_path(&display).into())),
                    );
                div()
                    .id(("recent-path", index))
                    .flex()
                    .items_center()
                    .child(attach_tooltip(
                        open,
                        SharedString::from(display.clone()),
                        theme,
                    ))
                    .child(
                        Icon::X
                            .button(
                                "remove",
                                i18n.text(Message::RemoveRecent),
                                false,
                                false,
                                theme,
                            )
                            .aria_description(display)
                            .tab_index(0)
                            .focus_visible(move |style| style.bg(rgb(theme.raised)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let list = if folders {
                                    &mut this.recent_folders
                                } else {
                                    &mut this.recent_files
                                };
                                list.retain(|entry| entry != &path);
                                this.recent_errors.remove(&(folders, path.clone()));
                                this.refresh_recent_paths(cx);
                                window.focus(&this.focus, cx);
                                cx.notify();
                            })),
                    )
            }))
    }
}
