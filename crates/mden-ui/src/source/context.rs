//! Clipboard commands and the context menu of the source editor.

use std::ops::Range;

use gpui::{AnyElement, ClipboardEntry, ClipboardItem, Context, Pixels, Point, Window, prelude::*};

use super::{
    SourceEditor,
    markdown::{Inline, Markdown},
};
use crate::{
    case::Case,
    i18n::{I18n, Message},
    icons::Icon,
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
        self.spelling.close_menu();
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

    /// The selection, or else the word under the caret, with its text.
    fn case_target(&self) -> Option<(Range<usize>, String)> {
        let mut range = self.selection();
        if range.is_empty() {
            range = self.word_range(self.caret);
        }
        let text = self
            .document
            .rope()
            .get_byte_slice(range.clone())?
            .to_string();
        text.chars()
            .any(char::is_alphanumeric)
            .then_some((range, text))
    }

    /// Converts the case of the selection, which it keeps, or of the word under the caret.
    fn change_case(&mut self, case: Case, window: &mut Window, cx: &mut Context<Self>) {
        let Some((range, text)) = self.case_target() else {
            return;
        };
        let converted = case.convert(&text);
        if converted == text {
            return;
        }
        let selected = self.anchor != self.caret;
        let backward = self.caret < self.anchor;
        let caret = self.caret;
        let inserted = self.replace(range, &converted, window, cx);
        if selected {
            let (anchor, caret) = if backward {
                (inserted.end, inserted.start)
            } else {
                (inserted.start, inserted.end)
            };
            self.anchor = anchor;
            self.choose(caret, true, window, cx);
        } else if converted.len() == text.len() {
            self.choose(caret, false, window, cx);
        }
        cx.notify();
    }

    /// A submenu of the case conversions that change the selection or the word under the caret.
    fn case_items(&self, cx: &mut Context<Self>) -> Option<MenuItem> {
        let (_, text) = self.case_target()?;
        let i18n = I18n::get(cx);
        let owner = cx.weak_entity();
        let item = |id: &'static str, icon: Icon, label: Message, case: Case| {
            let owner = owner.clone();
            MenuItem::new(id, icon, i18n.text(label), move |window, cx| {
                let _ = owner.update(cx, |editor, cx| editor.change_case(case, window, cx));
            })
            .available(case.convert(&text) != text)
        };
        let programming = [
            ("camel-case", Message::CamelCase, Case::Camel),
            ("pascal-case", Message::PascalCase, Case::Pascal),
            ("snake-case", Message::SnakeCase, Case::Snake),
            ("kebab-case", Message::KebabCase, Case::Kebab),
            ("constant-case", Message::ConstantCase, Case::Constant),
        ]
        .into_iter()
        .map(|(id, label, case)| item(id, Icon::Variable, label, case))
        .collect();
        Some(
            MenuItem::submenu(
                "change-case",
                Icon::CaseSensitive,
                i18n.text(Message::ChangeCase),
                vec![
                    item(
                        "uppercase",
                        Icon::CaseUpper,
                        Message::Uppercase,
                        Case::Upper,
                    ),
                    item(
                        "lowercase",
                        Icon::CaseLower,
                        Message::Lowercase,
                        Case::Lower,
                    ),
                    item(
                        "sentence-case",
                        Icon::TextInitial,
                        Message::SentenceCase,
                        Case::Sentence,
                    ),
                    item("title-case", Icon::Type, Message::TitleCase, Case::Title),
                    item(
                        "toggle-case",
                        Icon::ArrowUpDown,
                        Message::ToggleCase,
                        Case::Toggle,
                    ),
                    MenuItem::submenu(
                        "programming-case",
                        Icon::Variable,
                        i18n.text(Message::ProgrammingCase),
                        programming,
                    )
                    .separated(),
                ],
            )
            .separated(),
        )
    }

    pub(super) fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.choose(self.document.rope().len_bytes(), true, window, cx);
    }

    /// Opens the editor menu, noting whether the clipboard holds something to paste.
    pub(crate) fn open_editor_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let paste = cx.read_from_clipboard().is_some_and(|item| {
            item.entries().iter().any(|entry| match entry {
                ClipboardEntry::String(text) => !text.text().is_empty(),
                ClipboardEntry::Image(_) => !self.query && self.document.path().is_some(),
                _ => false,
            })
        });
        self.spelling.close_menu();
        self.open_context_menu(position, MenuKind::Editor { paste }, cx);
    }

    /// Opens the menu, moving the caret under the pointer unless it points into the selection.
    pub(super) fn secondary_click(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.selecting = None;
        let byte = self.byte_at(position);
        if let Some((byte, wrap_end)) = byte {
            let selected = self.selection();
            if selected.is_empty() || !(selected.start..=selected.end).contains(&byte) {
                self.choose_position(byte, wrap_end, false, window, cx);
            }
        }
        self.open_editor_menu(position, cx);
        if let Some(character) = self.character_at(position) {
            self.prepare_correction(character, cx);
        }
    }

    pub(super) fn editor_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context_menu.as_ref()?;
        let MenuKind::Editor { paste } = menu.kind else {
            return None;
        };
        let i18n = I18n::get(cx);
        let selection = self.selection();
        let selected = !selection.is_empty();
        let length = self.document.rope().len_bytes();
        let owner = cx.weak_entity();
        let item = |id: &'static str, icon: Icon, label: Message, command: Command| {
            let owner = owner.clone();
            MenuItem::new(id, icon, i18n.text(label), move |window, cx| {
                let _ = owner.update(cx, |editor, cx| command(editor, window, cx));
            })
        };
        let mut items = self.correction_items(cx);
        items.extend(self.language_items(cx));
        items.extend([
            item("undo", Icon::Undo, Message::Undo, |editor, window, cx| {
                editor.step_history(false, window, cx)
            })
            .shortcut("Ctrl+Z")
            .available(self.document.can_undo())
            .separated(),
            item("redo", Icon::Redo, Message::Redo, |editor, window, cx| {
                editor.step_history(true, window, cx)
            })
            .shortcut("Ctrl+Y")
            .available(self.document.can_redo()),
            item("cut", Icon::Scissors, Message::Cut, |editor, window, cx| {
                editor.copy_selection(true, window, cx)
            })
            .shortcut("Ctrl+X")
            .available(selected)
            .separated(),
            item("copy", Icon::Copy, Message::Copy, |editor, window, cx| {
                editor.copy_selection(false, window, cx)
            })
            .shortcut("Ctrl+C")
            .available(selected),
            item(
                "paste",
                Icon::ClipboardPaste,
                Message::Paste,
                |editor, window, cx| editor.paste(window, cx),
            )
            .shortcut("Ctrl+V")
            .available(paste),
            item(
                "delete",
                Icon::Trash,
                Message::Delete,
                Self::delete_selection,
            )
            .shortcut(i18n.text(Message::DeleteKey))
            .available(selected),
        ]);
        if !self.query {
            let format: [(&'static str, Icon, Message, &'static str, Command); 4] = [
                (
                    "bold",
                    Icon::Bold,
                    Message::Bold,
                    "Ctrl+B",
                    |editor, window, cx| {
                        editor.apply_markdown(Markdown::Inline(Inline::Bold), window, cx)
                    },
                ),
                (
                    "italic",
                    Icon::Italic,
                    Message::Italic,
                    "Ctrl+I",
                    |editor, window, cx| {
                        editor.apply_markdown(Markdown::Inline(Inline::Italic), window, cx)
                    },
                ),
                (
                    "inline-code",
                    Icon::Code,
                    Message::InlineCode,
                    "Ctrl+E",
                    |editor, window, cx| {
                        editor.apply_markdown(Markdown::Inline(Inline::Code), window, cx)
                    },
                ),
                (
                    "link",
                    Icon::Link,
                    Message::Link,
                    "Ctrl+K",
                    |editor, window, cx| {
                        editor.apply_markdown(Markdown::Inline(Inline::Link), window, cx)
                    },
                ),
            ];
            items.extend(format.into_iter().enumerate().map(
                |(index, (id, icon, label, shortcut, command))| {
                    let format = item(id, icon, label, command)
                        .shortcut(shortcut)
                        .available(selected);
                    if index == 0 {
                        format.separated()
                    } else {
                        format
                    }
                },
            ));
        }
        items.extend(self.case_items(cx));
        items.push(
            item(
                "select-all",
                Icon::SquareDashedText,
                Message::SelectAll,
                Self::select_all,
            )
            .shortcut("Ctrl+A")
            .available(selection != (0..length))
            .separated(),
        );
        menu::context_menu(
            "editor-context-menu",
            menu.position,
            items,
            self.theme,
            move |_, cx| {
                let _ = owner.update(cx, |editor, cx| editor.close_context_menu(cx));
            },
        )
        .map(IntoElement::into_any_element)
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
