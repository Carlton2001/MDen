//! Context menus shared by the tab strip, the editors and the reader.

use std::{cell::Cell, rc::Rc};

use gpui::{
    Anchor, Anchored, App, ElementId, Pixels, Point, SharedString, Window, anchored, deferred, div,
    prelude::*, px, rems, rgb,
};

use crate::{dimensions::RULE_WIDTH, icons::Icon, theme::Palette};

/// The view whose commands an open context menu offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MenuKind {
    /// The source editor, including the Code pane in Split and the active block in Visual
    /// Editing, with whether the clipboard held something to paste when the menu opened.
    Editor { paste: bool },
    /// The rendered document in Reader and Split, with the destination of the link under the pointer.
    Reader { link: Option<SharedString> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ContextMenu {
    pub position: Point<Pixels>,
    pub kind: MenuKind,
}

type Command = Rc<dyn Fn(&mut Window, &mut App)>;

thread_local! {
    /// Whether the frame being drawn shows a context menu.
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Forgets the menus of the previous frame. The window root calls it before rendering.
pub(crate) fn begin_frame() {
    OPEN.set(false);
}

/// Whether a context menu is shown, in which case tooltips stay hidden.
pub(crate) fn is_open() -> bool {
    OPEN.get()
}

pub(crate) struct MenuItem {
    id: ElementId,
    icon: Icon,
    label: SharedString,
    shortcut: Option<SharedString>,
    available: bool,
    separated: bool,
    run: Command,
}

impl MenuItem {
    pub fn new(
        id: impl Into<ElementId>,
        icon: Icon,
        label: SharedString,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            label,
            shortcut: None,
            available: true,
            separated: false,
            run: Rc::new(run),
        }
    }

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Leaves the command out of the menu when it cannot run.
    pub fn available(mut self, available: bool) -> Self {
        self.available = available;
        self
    }

    /// Starts a new group below a rule.
    pub fn separated(mut self) -> Self {
        self.separated = true;
        self
    }
}

/// Keeps the available items, with a rule between non-empty groups.
fn visible(items: Vec<MenuItem>) -> Vec<MenuItem> {
    let mut visible: Vec<MenuItem> = Vec::new();
    let mut separated = false;
    for mut item in items {
        separated |= item.separated;
        if !item.available {
            continue;
        }
        item.separated = separated && !visible.is_empty();
        separated = false;
        visible.push(item);
    }
    visible
}

/// Renders a menu at `position` above the rest of the window, or nothing when no command is
/// available.
///
/// Choosing an item runs it and then `dismiss`, which also runs when the pointer goes down
/// outside the menu.
pub(crate) fn context_menu(
    id: impl Into<ElementId>,
    position: Point<Pixels>,
    items: Vec<MenuItem>,
    theme: Palette,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<impl IntoElement> {
    menu(
        anchored()
            .position(position)
            .snap_to_window_with_margin(px(4.)),
        id,
        items,
        theme,
        dismiss,
    )
}

/// Renders a menu that drops from the element containing it, with its `anchor` corner on the
/// container's origin, as [`context_menu`] does at a pointer position.
pub(crate) fn dropdown_menu(
    id: impl Into<ElementId>,
    anchor: Anchor,
    items: Vec<MenuItem>,
    theme: Palette,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<impl IntoElement> {
    menu(
        anchored().anchor(anchor).snap_to_window_with_margin(px(4.)),
        id,
        items,
        theme,
        dismiss,
    )
}

fn menu(
    anchored: Anchored,
    id: impl Into<ElementId>,
    items: Vec<MenuItem>,
    theme: Palette,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<impl IntoElement> {
    let items = visible(items);
    #[cfg(test)]
    probe::record(&items);
    if items.is_empty() {
        return None;
    }
    OPEN.set(true);
    let dismiss: Command = Rc::new(dismiss);
    let outside = dismiss.clone();
    Some(deferred(
        anchored.child(
            div()
                .id(id)
                .role(gpui::Role::Menu)
                .occlude()
                // Grows with longer labels instead of squeezing the shortcuts.
                .min_w(rems(13.))
                .p_1()
                .rounded_lg()
                .border(RULE_WIDTH)
                .border_color(rgb(theme.border))
                .bg(rgb(theme.surface))
                .shadow_md()
                .on_mouse_down_out(move |_, window, cx| outside(window, cx))
                .children(items.into_iter().map(move |item| {
                    let dismiss = dismiss.clone();
                    let run = item.run;
                    let row = div()
                        .id(item.id)
                        .role(gpui::Role::MenuItem)
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .text_sm()
                        .text_color(rgb(theme.foreground))
                        .hover(move |row| row.bg(rgb(theme.raised)))
                        .child(item.icon.sized(theme.muted, rems(1.)))
                        .child(div().flex_1().whitespace_nowrap().child(item.label))
                        .children(item.shortcut.map(|shortcut| {
                            div()
                                .flex_shrink_0()
                                .ml(rems(1.5))
                                .whitespace_nowrap()
                                .text_xs()
                                .text_color(rgb(theme.muted))
                                .child(shortcut)
                        }))
                        .on_click(move |_, window, cx| {
                            run(window, cx);
                            dismiss(window, cx);
                            cx.stop_propagation();
                        });
                    div()
                        .when(item.separated, |group| {
                            group
                                .mt_1()
                                .pt_1()
                                .border_t(RULE_WIDTH)
                                .border_color(rgb(theme.border))
                        })
                        .child(row)
                })),
        ),
    ))
}

/// The commands of the last menu rendered, for tests.
#[cfg(test)]
pub(crate) mod probe {
    use std::cell::RefCell;

    thread_local! {
        static SHOWN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn record(items: &[super::MenuItem]) {
        SHOWN.with_borrow_mut(|shown| {
            *shown = items.iter().map(|item| item.id.to_string()).collect();
        });
    }

    pub fn shown() -> Vec<String> {
        SHOWN.with_borrow(Clone::clone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_unavailable_commands_and_empty_groups() {
        let item = |id: &'static str, available: bool, separated: bool| {
            let item = MenuItem::new(id, Icon::Copy, id.into(), |_, _| {}).available(available);
            if separated { item.separated() } else { item }
        };
        let shown: Vec<_> = visible(vec![
            item("undo", false, false),
            item("cut", false, true),
            item("paste", true, false),
            item("bold", false, true),
            item("select-all", true, true),
        ])
        .into_iter()
        .map(|item| (item.label, item.separated))
        .collect();
        assert_eq!(
            shown,
            [
                (SharedString::from("paste"), false),
                (SharedString::from("select-all"), true)
            ]
        );
    }
}
