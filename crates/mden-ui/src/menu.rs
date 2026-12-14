//! Context menus shared by the tab strip, the editors and the reader.

use std::rc::Rc;

use gpui::{
    App, ElementId, Pixels, Point, SharedString, Window, anchored, deferred, div, prelude::*, px,
    rems, rgb,
};

use crate::{dimensions::RULE_WIDTH, theme::Palette};

/// The view whose commands an open context menu offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MenuKind {
    /// The source editor, including the Code pane in Split and the active block in Visual Editing.
    Editor,
    /// The rendered document in Reader and Split, with the destination of the link under the pointer.
    Reader { link: Option<SharedString> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ContextMenu {
    pub position: Point<Pixels>,
    pub kind: MenuKind,
}

type Command = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct MenuItem {
    id: ElementId,
    label: SharedString,
    shortcut: Option<SharedString>,
    enabled: bool,
    separated: bool,
    run: Command,
}

impl MenuItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: SharedString,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label,
            shortcut: None,
            enabled: true,
            separated: false,
            run: Rc::new(run),
        }
    }

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Starts a new group below a rule.
    pub fn separated(mut self) -> Self {
        self.separated = true;
        self
    }
}

/// Renders a menu at `position` above the rest of the window.
///
/// Choosing an enabled item runs it and then `dismiss`, which also runs when the pointer goes
/// down outside the menu.
pub(crate) fn context_menu(
    id: impl Into<ElementId>,
    position: Point<Pixels>,
    items: Vec<MenuItem>,
    theme: Palette,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let dismiss: Command = Rc::new(dismiss);
    let outside = dismiss.clone();
    deferred(
        anchored()
            .position(position)
            .snap_to_window_with_margin(px(4.))
            .child(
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
                            .items_baseline()
                            .justify_between()
                            .gap(rems(1.5))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .text_sm()
                            .text_color(rgb(if item.enabled {
                                theme.foreground
                            } else {
                                theme.muted
                            }))
                            .child(div().whitespace_nowrap().child(item.label))
                            .children(item.shortcut.map(|shortcut| {
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .text_color(rgb(theme.muted))
                                    .child(shortcut)
                            }))
                            .when(item.enabled, |row| {
                                row.hover(move |row| row.bg(rgb(theme.raised))).on_click(
                                    move |_, window, cx| {
                                        run(window, cx);
                                        dismiss(window, cx);
                                        cx.stop_propagation();
                                    },
                                )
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
    )
}
