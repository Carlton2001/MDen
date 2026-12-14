//! Clipboard commands and the context menu of the source editor.

use gpui::{AnyElement, ClipboardItem, Context, Pixels, Point, Window, prelude::*};

use super::{
    SourceEditor,
    markdown::{Inline, Markdown},
};
use crate::{
    i18n::{I18n, Message},
    menu::{self, ContextMenu, MenuItem, MenuKind},
};

type Command = fn(&mut SourceEditor, &mut Window, &mut Context<SourceEditor>);

impl SourceEditor {
    pub(crate) fn context_menu(&self) -> Option<&ContextMenu> {
        self.context_menu.as_ref()
    }

    pub(crate) fn open_context_menu(
        &mut self,
        position: Point<Pixels>,
        kind: MenuKind,
        cx: &mut Context<Self>,
    ) {
        self.completion.dismiss();
        self.context_menu = Some(ContextMenu { position, kind });
        cx.notify();
    }

    /// Returns whether a menu was open.
    pub(crate) fn close_context_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.context_menu.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// Copies the selection, then removes it when cutting.
    pub(super) fn copy_selection(
        &mut self,
        cut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.selection();
        if selected.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.document
                .rope()
                .byte_slice(selected.clone())
                .to_string(),
        ));
        if cut {
            self.replace(selected, "", window, cx);
        }
    }

    fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selection();
        if !selected.is_empty() {
            self.replace(selected, "", window, cx);
        }
    }

    pub(super) fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.choose(self.document.rope().len_bytes(), true, window, cx);
    }

    /// Opens the menu, moving the caret under the pointer unless it points into the selection.
    pub(super) fn secondary_click(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.selecting = false;
        if let Some((byte, wrap_end)) = self.byte_at(position) {
            let selected = self.selection();
            if selected.is_empty() || !(selected.start..=selected.end).contains(&byte) {
                self.choose_position(byte, wrap_end, false, window, cx);
            }
        }
        self.open_context_menu(position, MenuKind::Editor, cx);
    }

    pub(super) fn editor_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self
            .context_menu
            .as_ref()
            .filter(|menu| menu.kind == MenuKind::Editor)?;
        let i18n = I18n::get(cx);
        let selected = !self.selection().is_empty();
        let owner = cx.weak_entity();
        let item = |id: &'static str, label: Message, command: Command| {
            let owner = owner.clone();
            MenuItem::new(id, i18n.text(label), move |window, cx| {
                let _ = owner.update(cx, |editor, cx| command(editor, window, cx));
            })
        };
        let mut items = vec![
            item("undo", Message::Undo, |editor, window, cx| {
                editor.step_history(false, window, cx)
            })
            .shortcut("Ctrl+Z")
            .enabled(self.document.can_undo()),
            item("redo", Message::Redo, |editor, window, cx| {
                editor.step_history(true, window, cx)
            })
            .shortcut("Ctrl+Y")
            .enabled(self.document.can_redo()),
            item("cut", Message::Cut, |editor, window, cx| {
                editor.copy_selection(true, window, cx)
            })
            .shortcut("Ctrl+X")
            .enabled(selected)
            .separated(),
            item("copy", Message::Copy, |editor, window, cx| {
                editor.copy_selection(false, window, cx)
            })
            .shortcut("Ctrl+C")
            .enabled(selected),
            item("paste", Message::Paste, |editor, window, cx| {
                editor.paste(window, cx)
            })
            .shortcut("Ctrl+V"),
            item("delete", Message::Delete, Self::delete_selection)
                .shortcut(i18n.text(Message::DeleteKey))
                .enabled(selected),
        ];
        if !self.query {
            let format: [(&'static str, Message, &'static str, Command); 4] = [
                ("bold", Message::Bold, "Ctrl+B", |editor, window, cx| {
                    editor.apply_markdown(Markdown::Inline(Inline::Bold), window, cx)
                }),
                ("italic", Message::Italic, "Ctrl+I", |editor, window, cx| {
                    editor.apply_markdown(Markdown::Inline(Inline::Italic), window, cx)
                }),
                (
                    "inline-code",
                    Message::InlineCode,
                    "Ctrl+E",
                    |editor, window, cx| {
                        editor.apply_markdown(Markdown::Inline(Inline::Code), window, cx)
                    },
                ),
                ("link", Message::Link, "Ctrl+K", |editor, window, cx| {
                    editor.apply_markdown(Markdown::Inline(Inline::Link), window, cx)
                }),
            ];
            items.extend(format.into_iter().enumerate().map(
                |(index, (id, label, shortcut, command))| {
                    let format = item(id, label, command)
                        .shortcut(shortcut)
                        .enabled(selected);
                    if index == 0 {
                        format.separated()
                    } else {
                        format
                    }
                },
            ));
        }
        items.push(
            item("select-all", Message::SelectAll, Self::select_all)
                .shortcut("Ctrl+A")
                .separated(),
        );
        Some(
            menu::context_menu(
                "editor-context-menu",
                menu.position,
                items,
                self.theme,
                move |_, cx| {
                    let _ = owner.update(cx, |editor, cx| editor.close_context_menu(cx));
                },
            )
            .into_any_element(),
        )
    }
}

#[cfg(test)]
impl SourceEditor {
    pub(crate) fn selected_range(&self) -> std::ops::Range<usize> {
        self.selection()
    }

    /// A point on the painted text at `byte`.
    pub(crate) fn point_for_byte(&self, byte: usize) -> Option<Point<Pixels>> {
        let layout = self.layout.as_ref()?;
        let line = layout.lines.iter().rev().find(|line| line.offset <= byte)?;
        Some(gpui::point(
            line.x(byte) + gpui::px(1.),
            line.origin.y + layout.line_height / 2.,
        ))
    }
}
