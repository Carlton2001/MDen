use std::{
    borrow::Cow,
    cell::{Cell, OnceCell},
    rc::Rc,
};

use gpui::{
    Anchor, AssetSource, Bounds, Context, Div, Pixels, Rems, Render, Role, SharedString, Stateful,
    Svg, Window, anchored, canvas, div, point, prelude::*, px, rems, rgb, svg,
};

use crate::{
    dimensions::{BAR_HEIGHT, RULE_WIDTH},
    theme::{INTERFACE_FONT, Palette},
};

/// Built-in icons used by the GPUI renderer.
pub struct IconAssets;

const MDEN_ICON: &str = "icons/mden/mden-titlebar.svg";
const MDEN_COPPER: u32 = 0xb87333;

macro_rules! lucide_icons {
    ($($icon:ident => $file:literal),+ $(,)?) => {
        #[derive(Clone, Copy)]
        pub(crate) enum Icon {
            Mden,
            $($icon),+
        }

        impl Icon {
            pub(crate) fn path(self) -> &'static str {
                match self {
                    Self::Mden => MDEN_ICON,
                    $(Self::$icon => concat!("icons/lucide/", $file, ".svg")),+
                }
            }
        }

        impl AssetSource for IconAssets {
            fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
                let bytes: &'static [u8] = match path {
                    MDEN_ICON => include_bytes!("../../../assets/icons/mden/mden-titlebar.svg"),
                    $(concat!("icons/lucide/", $file, ".svg") =>
                        include_bytes!(concat!("../../../assets/icons/lucide/", $file, ".svg"))),+,
                    _ => return Ok(None),
                };
                Ok(Some(Cow::Borrowed(bytes)))
            }

            fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
                Ok([Icon::Mden, $(Icon::$icon),+].into_iter()
                    .map(Icon::path)
                    .filter(|file| file.starts_with(path))
                    .map(SharedString::from)
                    .collect())
            }
        }
    };
}

lucide_icons! {
    ArrowLeftRight => "arrow-left-right",
    Bold => "bold",
    BookOpen => "book-open",
    ChevronDown => "chevron-down",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    Check => "check",
    Code => "code",
    CodeXml => "code-xml",
    Columns => "columns-2",
    Copy => "copy",
    Eye => "eye",
    FileText => "file-text",
    Folder => "folder",
    FolderOpen => "folder-open",
    Grid => "grid-3x3",
    Heading1 => "heading-1",
    Heading2 => "heading-2",
    Heading3 => "heading-3",
    Heading4 => "heading-4",
    Heading5 => "heading-5",
    Heading6 => "heading-6",
    Image => "image",
    Italic => "italic",
    Link => "link",
    List => "list",
    ListOrdered => "list-ordered",
    ListTodo => "list-todo",
    ListTree => "list-tree",
    Minus => "minus",
    Moon => "moon",
    MoveHorizontal => "move-horizontal",
    PanelLeft => "panel-left",
    PanelsTopLeft => "panels-top-left",
    Pilcrow => "pilcrow",
    Plus => "plus",
    Quote => "quote",
    Refresh => "refresh-cw",
    Square => "square",
    SquareCode => "square-code",
    Strikethrough => "strikethrough",
    Sun => "sun",
    X => "x",
}

impl Icon {
    pub fn render(self, color: u32) -> Svg {
        self.sized(color, rems(0.9375))
    }

    pub(crate) fn sized(self, color: u32, size: Rems) -> Svg {
        let color = match self {
            Self::Mden => MDEN_COPPER,
            _ => color,
        };
        svg()
            .path(self.path())
            .size(size)
            .flex_shrink_0()
            .text_color(rgb(color))
    }

    pub fn button(
        self,
        id: &'static str,
        label: impl Into<ControlLabel>,
        show_label: bool,
        selected: bool,
        theme: Palette,
    ) -> Stateful<Div> {
        self.control(id, label, show_label, selected, theme, rems(0.9375))
            .h(rems(1.625))
            .min_w(rems(1.625))
            .when(show_label, |button| button.px_2())
            .rounded_md()
    }

    pub fn bar_button(
        self,
        id: &'static str,
        label: impl Into<ControlLabel>,
        show_label: bool,
        selected: bool,
        theme: Palette,
    ) -> Stateful<Div> {
        let icon_size = match self {
            Self::Mden => rems(1.25),
            _ => rems(1.),
        };
        self.control(id, label, show_label, selected, theme, icon_size)
            .h_full()
            .when(show_label, |button| button.min_w(BAR_HEIGHT).px_2())
            .when(!show_label, |button| button.w(BAR_HEIGHT))
    }

    fn control(
        self,
        id: &'static str,
        label: impl Into<ControlLabel>,
        show_label: bool,
        selected: bool,
        theme: Palette,
        icon_size: Rems,
    ) -> Stateful<Div> {
        let label = label.into();
        let color = if selected {
            theme.accent
        } else {
            theme.foreground
        };
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label.title.clone())
            .when_some(label.description.clone(), |button, description| {
                button.aria_description(description)
            })
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap_1()
            .text_color(rgb(color))
            .when(selected, |button| button.bg(rgb(theme.raised)))
            .hover(move |button| button.bg(rgb(theme.raised)))
            .child(self.sized(color, icon_size))
            .when(show_label, |button| button.child(label.title.clone()))
            .when(
                !show_label || label.shortcut.is_some() || label.description.is_some(),
                |button| attach_tooltip(button, label, theme),
            )
    }
}

#[derive(Clone)]
pub(crate) struct ControlLabel {
    title: SharedString,
    shortcut: Option<&'static str>,
    description: Option<SharedString>,
}

impl ControlLabel {
    pub(crate) fn with_description(mut self, description: SharedString) -> Self {
        self.description = Some(description);
        self
    }
}

impl From<&'static str> for ControlLabel {
    fn from(label: &'static str) -> Self {
        SharedString::from(label).into()
    }
}

impl From<SharedString> for ControlLabel {
    fn from(title: SharedString) -> Self {
        Self {
            title,
            shortcut: None,
            description: None,
        }
    }
}

impl<T: Into<SharedString>> From<(T, &'static str)> for ControlLabel {
    fn from((label, shortcut): (T, &'static str)) -> Self {
        (label, Some(shortcut)).into()
    }
}

impl<T: Into<SharedString>> From<(T, Option<&'static str>)> for ControlLabel {
    fn from((title, shortcut): (T, Option<&'static str>)) -> Self {
        Self {
            title: title.into(),
            shortcut,
            description: None,
        }
    }
}

type TooltipAnchor = Rc<Cell<Bounds<Pixels>>>;

pub(crate) fn attach_tooltip(
    button: Stateful<Div>,
    label: impl Into<ControlLabel>,
    theme: Palette,
) -> Stateful<Div> {
    let label = label.into();
    let anchor = Rc::new(OnceCell::<TooltipAnchor>::new());
    let measured = anchor.clone();
    button
        .relative()
        .child(
            canvas(
                move |bounds, window, _| {
                    // The tooltip view can outlive a render of its button.
                    let target = window.with_global_id("tooltip-anchor".into(), |id, window| {
                        window.with_element_state(id, |target: Option<TooltipAnchor>, _| {
                            let target = target.unwrap_or_default();
                            target.set(bounds);
                            (target.clone(), target)
                        })
                    });
                    measured.get_or_init(|| target);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .tooltip(move |_, cx| {
            cx.new(|_| IconTooltip {
                label: label.clone(),
                theme,
                anchor: anchor.clone(),
            })
            .into()
        })
}

struct IconTooltip {
    label: ControlLabel,
    theme: Palette,
    anchor: Rc<OnceCell<TooltipAnchor>>,
}

impl Render for IconTooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let max_width = if self.label.description.is_some() {
            rems(24.)
        } else {
            rems(36.)
        };
        let heading = div()
            .flex()
            .items_baseline()
            .justify_between()
            .gap(rems(0.75))
            .child(
                div()
                    .min_w_0()
                    .text_size(rems(0.8125))
                    .child(self.label.title.clone()),
            )
            .when_some(self.label.shortcut, |row, shortcut| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(rgb(self.theme.muted))
                        .child(shortcut),
                )
            });
        let content = div()
            .rounded_md()
            .border(RULE_WIDTH)
            .border_color(rgb(self.theme.border))
            .bg(rgb(self.theme.surface))
            .font_family(INTERFACE_FONT)
            .text_color(rgb(self.theme.foreground))
            .flex()
            .flex_col()
            .gap_1()
            .max_w(
                (window.viewport_size().width - px(16.))
                    .min(max_width.to_pixels(window.rem_size())),
            )
            .px_2()
            .py_1()
            .child(heading)
            .when_some(self.label.description.clone(), |tooltip, description| {
                tooltip.child(
                    div()
                        .text_xs()
                        .text_color(rgb(self.theme.muted))
                        .child(description),
                )
            });
        #[cfg(test)]
        let content = div().relative().child(content).child(
            canvas(
                |bounds, _, _| tests::TOOLTIP_BOUNDS.set(Some(bounds)),
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );

        anchored()
            .anchor(Anchor::TopCenter)
            .offset(point(px(0.), px(4.)))
            .when_some(self.anchor.get(), |tooltip, target| {
                tooltip
                    .attach(target.get(), Anchor::BottomCenter)
                    .child(content)
            })
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, time::Duration};

    use gpui::{
        App, AppContext, MouseMoveEvent, PlatformInput, Point, WindowBounds, WindowOptions, size,
    };

    use super::*;
    use crate::Themes;

    thread_local! {
        pub(super) static TOOLTIP_BOUNDS: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
    }

    struct Controls(Palette);

    impl Render for Controls {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .relative()
                .child(
                    Icon::Copy
                        .button("copy", "Copy code", false, false, self.0)
                        .absolute()
                        .left(px(160.))
                        .top(px(50.)),
                )
                .child(
                    Icon::Copy
                        .button(
                            "copy-bottom",
                            ControlLabel::from(("Visual Editing", "Ctrl+4"))
                                .with_description("Click a block to edit its Markdown.".into()),
                            false,
                            false,
                            self.0,
                        )
                        .absolute()
                        .left(px(160.))
                        .bottom(px(8.)),
                )
        }
    }

    fn move_pointer(position: Point<Pixels>, window: &mut Window, cx: &mut App) {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                ..Default::default()
            }),
            cx,
        );
    }

    #[test]
    #[ignore = "requires a native display server"]
    fn tooltips_center_on_controls_and_flip_at_the_bottom_edge()
    -> Result<(), Box<dyn std::error::Error>> {
        let themes = Themes::load()?;
        let outcome = Rc::new(RefCell::new(Err("the window did not finish drawing")));
        let finished = outcome.clone();
        let app = gpui_platform::application().with_assets(IconAssets);
        app.run(move |cx| {
            let bounds = WindowBounds::centered(None, size(px(420.), px(300.)), cx);
            let Ok(handle) = cx.open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    ..WindowOptions::default()
                },
                move |_, cx| cx.new(|_| Controls(themes.dark)),
            ) else {
                *finished.borrow_mut() = Err("GPUI could not open the test window");
                cx.quit();
                return;
            };
            let _ = handle.update(cx, move |_, window, _| {
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |window, cx| {
                        let inset = window.client_inset().unwrap_or_default();
                        let x = inset + px(160.);
                        let top = inset + px(50.);
                        let bottom = window.viewport_size().height - inset - px(8.);
                        let button_size = rems(1.625).to_pixels(window.rem_size());
                        let center_x = x + button_size / 2.;
                        TOOLTIP_BOUNDS.set(None);
                        move_pointer(point(x + px(3.), top + px(3.)), window, cx);
                        window.spawn(cx, async move |cx| {
                            cx.background_executor().timer(Duration::from_millis(650)).await;
                            let advance = cx.update(|window, cx| {
                                let positioned = TOOLTIP_BOUNDS.take().is_some_and(|bounds| {
                                    (bounds.center().x - center_x).abs() <= px(1.)
                                        && (bounds.top() - (top + button_size + px(4.))).abs() <= px(1.)
                                });
                                if positioned {
                                    move_pointer(point(x + px(3.), (top + bottom) / 2.), window, cx);
                                } else {
                                    *finished.borrow_mut() = Err("the tooltip was not centered beneath the first control");
                                    cx.quit();
                                }
                                positioned
                            });
                            if !matches!(advance, Ok(true)) {
                                return;
                            }
                            cx.background_executor().timer(Duration::from_millis(100)).await;
                            let _ = cx.update(|window, cx| {
                                TOOLTIP_BOUNDS.set(None);
                                move_pointer(point(x + px(3.), bottom - px(3.)), window, cx);
                            });
                            cx.background_executor().timer(Duration::from_millis(650)).await;
                            let _ = cx.update(|_, cx| {
                                let positioned = TOOLTIP_BOUNDS.take().is_some_and(|bounds| {
                                    (bounds.center().x - center_x).abs() <= px(1.)
                                        && (bounds.bottom() - (bottom - button_size - px(4.))).abs() <= px(1.)
                                });
                                *finished.borrow_mut() = if positioned {
                                    Ok(())
                                } else {
                                    Err("the tooltip did not flip above the bottom control")
                                };
                                cx.quit();
                            });
                        }).detach();
                    });
                });
            });
        });
        outcome.replace(Ok(())).map_err(Into::into)
    }
}
