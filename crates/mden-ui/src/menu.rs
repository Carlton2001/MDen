//! Context menus shared by the tab strip, the editors and the reader.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{
    Anchor, Anchored, App, ElementId, Pixels, Point, SharedString, Window, anchored, deferred, div,
    prelude::*, px, relative, rems, rgb,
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
    /// The items whose submenus are open, from the menu to the innermost submenu.
    static SUBMENUS: RefCell<Vec<ElementId>> = const { RefCell::new(Vec::new()) };
    /// The open submenus under the pointer, one bit per depth. They lie outside their menu.
    static IN_SUBMENU: Cell<u64> = const { Cell::new(0) };
}

/// Forgets the menus of the previous frame. The window root calls it before rendering.
pub(crate) fn begin_frame() {
    if !OPEN.replace(false) {
        close_submenu();
    }
}

fn close_submenu() {
    SUBMENUS.take();
    IN_SUBMENU.set(0);
}

/// Opens the submenu of `item`, at `depth`, in place of any open at that depth or deeper.
/// Returns whether the open submenus changed.
fn open_submenu(depth: usize, item: Option<ElementId>) -> bool {
    SUBMENUS.with_borrow_mut(|open| {
        let changed = open.get(depth) != item.as_ref() || open.len() > depth + 1;
        open.truncate(depth);
        open.extend(item);
        // The submenus closed lose the pointer without seeing it leave.
        IN_SUBMENU.set(IN_SUBMENU.get() & ((1 << (open.len() + 1)) - 1));
        changed
    })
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
    checked: bool,
    run: Command,
    /// The items shown beside this one while it is hovered, instead of a command.
    submenu: Vec<MenuItem>,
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
            checked: false,
            run: Rc::new(run),
            submenu: Vec::new(),
        }
    }

    /// An item that opens `items` beside the menu when hovered or clicked.
    pub fn submenu(
        id: impl Into<ElementId>,
        icon: Icon,
        label: SharedString,
        items: Vec<MenuItem>,
    ) -> Self {
        let mut item = Self::new(id, icon, label, |_, _| {});
        item.submenu = items;
        item
    }

    /// Marks the current choice among the items of a group.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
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
        if !item.submenu.is_empty() {
            item.submenu = self::visible(std::mem::take(&mut item.submenu));
            if item.submenu.is_empty() {
                continue;
            }
        }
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
    Some(deferred(anchored.child(
        panel(id, items, theme, dismiss, 0).on_mouse_down_out(move |_, window, cx| {
            if IN_SUBMENU.get() == 0 {
                close_submenu();
                outside(window, cx);
            }
        }),
    )))
}

fn panel(
    id: impl Into<ElementId>,
    items: Vec<MenuItem>,
    theme: Palette,
    dismiss: Command,
    depth: usize,
) -> gpui::Stateful<gpui::Div> {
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
        .children(
            items
                .into_iter()
                .map(move |item| row(item, theme, dismiss.clone(), depth)),
        )
}

/// An item of a menu, or of a submenu at `depth` above zero.
fn row(item: MenuItem, theme: Palette, dismiss: Command, depth: usize) -> impl IntoElement {
    let run = item.run;
    let id = item.id;
    let has_submenu = !item.submenu.is_empty();
    let open = has_submenu && SUBMENUS.with_borrow(|open| open.get(depth) == Some(&id));
    let hovered = id.clone();
    let clicked = id.clone();
    let submenu_dismiss = dismiss.clone();
    #[cfg(test)]
    let placed = id.to_string();
    let row = div()
        .id(id)
        .role(gpui::Role::MenuItem)
        .relative()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded_md()
        .text_sm()
        .text_color(rgb(theme.foreground))
        .hover(move |row| row.bg(rgb(theme.raised)))
        .when(open, |row| row.bg(rgb(theme.raised)))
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
        .when(item.checked, |row| {
            row.child(Icon::Check.sized(theme.accent, rems(0.875)))
        })
        .when(has_submenu, |row| {
            row.child(Icon::ChevronRight.sized(theme.muted, rems(0.875)))
        })
        // Hovering an item opens its submenu and closes the others of its menu, while the
        // submenus containing it stay open.
        .on_hover(move |&entered, window, _| {
            if entered && open_submenu(depth, has_submenu.then(|| hovered.clone())) {
                window.refresh();
            }
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if has_submenu {
                open_submenu(depth, Some(clicked.clone()));
                window.refresh();
            } else {
                close_submenu();
                run(window, cx);
                dismiss(window, cx);
            }
        })
        .when(open, |row| {
            row.child(
                div()
                    .absolute()
                    .top(-rems(0.3125))
                    .left(relative(1.))
                    .child(
                        deferred(
                            anchored().snap_to_window_with_margin(px(4.)).child(
                                panel("submenu", item.submenu, theme, submenu_dismiss, depth + 1)
                                    .ml(rems(0.25))
                                    .on_hover(move |&inside, _, _| {
                                        let bit = 1 << (depth + 1);
                                        let under = IN_SUBMENU.get();
                                        IN_SUBMENU.set(if inside {
                                            under | bit
                                        } else {
                                            under & !bit
                                        });
                                    }),
                            ),
                        )
                        .with_priority(1),
                    ),
            )
        });
    // Where the item was drawn, for tests.
    #[cfg(test)]
    let row = row.child(
        gpui::canvas(
            move |bounds, _, _| probe::place(&placed, bounds),
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    );
    div()
        .when(item.separated, |group| {
            group
                .mt_1()
                .pt_1()
                .border_t(RULE_WIDTH)
                .border_color(rgb(theme.border))
        })
        .child(row)
}

/// The commands of the last menu rendered, for tests.
#[cfg(test)]
pub(crate) mod probe {
    use std::cell::RefCell;

    use gpui::{Bounds, Pixels};

    thread_local! {
        static SHOWN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static PLACED: RefCell<Vec<(String, Bounds<Pixels>)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn place(id: &str, bounds: Bounds<Pixels>) {
        PLACED.with_borrow_mut(|placed| {
            placed.retain(|(placed, _)| placed != id);
            placed.push((id.to_owned(), bounds));
        });
    }

    /// Where the item `id` was last drawn.
    pub fn bounds(id: &str) -> Option<Bounds<Pixels>> {
        PLACED.with_borrow(|placed| {
            placed
                .iter()
                .find(|(placed, _)| placed == id)
                .map(|&(_, bounds)| bounds)
        })
    }

    /// Forgets where menus were drawn, so that waiting for an item sees only the next menu.
    pub fn forget() {
        PLACED.with_borrow_mut(Vec::clear);
    }

    pub(super) fn record(items: &[super::MenuItem]) {
        // Only the items drawn in this frame are placed.
        PLACED.with_borrow_mut(Vec::clear);
        fn ids(items: &[super::MenuItem], shown: &mut Vec<String>) {
            for item in items {
                shown.push(item.id.to_string());
                ids(&item.submenu, shown);
            }
        }
        SHOWN.with_borrow_mut(|shown| {
            shown.clear();
            ids(items, shown);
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

    #[test]
    fn hides_submenus_without_commands() {
        let item = |id: &'static str, available: bool| {
            MenuItem::new(id, Icon::Languages, id.into(), |_, _| {}).available(available)
        };
        let shown: Vec<_> = visible(vec![
            MenuItem::submenu(
                "empty",
                Icon::Languages,
                "empty".into(),
                vec![item("a", false)],
            ),
            MenuItem::submenu(
                "languages",
                Icon::Languages,
                "languages".into(),
                vec![item("b", false), item("c", true)],
            ),
        ])
        .into_iter()
        .map(|item| {
            let children: Vec<_> = item
                .submenu
                .iter()
                .map(|child| child.label.clone())
                .collect();
            (item.label, children)
        })
        .collect();
        assert_eq!(
            shown,
            [(
                SharedString::from("languages"),
                vec![SharedString::from("c")]
            )]
        );
    }
}
