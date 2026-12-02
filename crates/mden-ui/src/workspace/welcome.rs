use std::path::PathBuf;

use gpui::{Context, FontWeight, Role, SharedString, div, prelude::*, rems, rgb};

use super::{Workspace, button};
use crate::{
    i18n::{I18n, Message},
    icons::{Icon, attach_tooltip},
};

pub(super) const RECENT_PATH_LIMIT: usize = 8;

pub(super) fn remember_path(paths: &mut Vec<PathBuf>, path: PathBuf) {
    paths.retain(|entry| entry != &path);
    paths.insert(0, path);
    paths.truncate(RECENT_PATH_LIMIT);
}

impl Workspace {
    pub(super) fn welcome_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let action = |id, label, primary| {
            button(id, i18n.text(label), primary, theme)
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
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::MEDIUM)
                        .child(i18n.text(if self.tabs.len() == 1 {
                            Message::NoDocument
                        } else {
                            Message::NewTab
                        })),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme.muted))
                        .child(i18n.text(Message::DropFilesOrFolder)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap_1()
                        .mt_2()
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
                                this.change_mode(this.new_document_mode(), window, cx);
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
                                .max_w(rems(34.))
                                .mt_4()
                                .gap_4()
                                .text_left()
                                .when(!self.recent_files.is_empty(), |lists| {
                                    lists.child(self.recent_paths(false, cx))
                                })
                                .when(!self.recent_folders.is_empty(), |lists| {
                                    lists.child(self.recent_paths(true, cx))
                                }),
                        )
                    },
                ),
        )
    }

    fn recent_paths(&self, folders: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.palette();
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
                    .child(I18n::get(cx).text(heading)),
            )
            .children(paths.iter().enumerate().map(|(index, path)| {
                let path = path.clone();
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                let name = name.replace(['\r', '\n'], " ");
                let display = path.to_string_lossy().replace(['\r', '\n'], " ");
                let row = div()
                    .id(("recent-path", index))
                    .role(Role::Button)
                    .aria_label(display.clone())
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(move |row| row.bg(rgb(theme.raised)))
                    .focus_visible(move |row| row.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_path(path.clone(), window, cx);
                    }))
                    .child(div().flex_shrink_0().child(icon.render(theme.muted)))
                    .child(div().min_w_0().flex_1().truncate().text_sm().child(name))
                    .child(
                        div()
                            .min_w_0()
                            .max_w(gpui::relative(0.55))
                            .truncate()
                            .text_xs()
                            .text_color(rgb(theme.muted))
                            .child(display.clone()),
                    );
                attach_tooltip(row, SharedString::from(display), theme)
            }))
    }
}
