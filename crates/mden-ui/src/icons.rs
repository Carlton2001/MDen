use std::{
    borrow::Cow,
    cell::{Cell, OnceCell},
    rc::Rc,
};

use gpui::{
    Anchor, AnyElement, AssetSource, Bounds, Context, Div, ImageSource, Pixels, Rems, Render,
    Resource, Role, SharedString, Stateful, Window, anchored, canvas, div, img, point, prelude::*,
    px, rems, rgb, svg,
};

use crate::{
    dimensions::{BAR_HEIGHT, RULE_WIDTH},
    theme::{INTERFACE_FONT, Palette},
};

/// Built-in icons used by the GPUI renderer.
pub struct IconAssets;

const MDEN_ICON: &str = "icons/mden/mden.svg";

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
                    MDEN_ICON => include_bytes!("../../../assets/icons/mden/mden.svg"),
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
    OctagonAlert => "octagon-alert",
    TriangleAlert => "triangle-alert",
    MessageSquareMore => "message-square-more",
    Lightbulb => "lightbulb",
    Info => "info",
    ArrowLeftRight => "arrow-left-right",
    ArrowUpDown => "arrow-up-down",
    Anchor => "anchor",
    Lock => "lock",
    LockOpen => "lock-open",
    Bold => "bold",
    BookOpen => "book-open",
    BookPlus => "book-plus",
    ChevronDown => "chevron-down",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronUp => "chevron-up",
    ClipboardPaste => "clipboard-paste",
    CaseLower => "case-lower",
    CaseSensitive => "case-sensitive",
    CaseUpper => "case-upper",
    Check => "check",
    Code => "code",
    CodeXml => "code-xml",
    Columns => "columns-2",
    Copy => "copy",
    CornerDownLeft => "corner-down-left",
    Eye => "eye",
    EyeOff => "eye-off",
    FileText => "file-text",
    Folder => "folder",
    FolderOpen => "folder-open",
    GripHorizontal => "grip-horizontal",
    GripVertical => "grip-vertical",
    Grid => "grid-3x3",
    Heading1 => "heading-1",
    Heading2 => "heading-2",
    Heading3 => "heading-3",
    Heading4 => "heading-4",
    Heading5 => "heading-5",
    Heading6 => "heading-6",
    Highlighter => "highlighter",
    Image => "image",
    Italic => "italic",
    Keyboard => "keyboard",
    Languages => "languages",
    Link => "link",
    List => "list",
    ListCollapse => "list-collapse",
    ListOrdered => "list-ordered",
    ListRestart => "list-restart",
    ListTodo => "list-todo",
    ListTree => "list-tree",
    LocateFixed => "locate-fixed",
    Minus => "minus",
    MoveHorizontal => "move-horizontal",
    PanelsTopLeft => "panels-top-left",
    Pilcrow => "pilcrow",
    Plus => "plus",
    Quote => "quote",
    Redo => "redo-2",
    Regex => "regex",
    Replace => "replace",
    ReplaceAll => "replace-all",
    Save => "save",
    SaveAll => "save-all",
    Scissors => "scissors",
    Search => "search",
    SpellCheck => "spell-check",
    Square => "square",
    SquareDashedText => "square-dashed-text",
    SquareCode => "square-code",
    Strikethrough => "strikethrough",
    Subscript => "subscript",
    Superscript => "superscript",
    TextInitial => "text-initial",
    Trash => "trash",
    Type => "type",
    Undo => "undo-2",
    Underline => "underline",
    Variable => "variable",
    WandSparkles => "wand-sparkles",
    WholeWord => "whole-word",
    X => "x",
}

impl Icon {
    pub fn render(self, color: u32) -> AnyElement {
        self.sized(color, rems(0.9375))
    }

    pub(crate) fn sized(self, color: u32, size: Rems) -> AnyElement {
        if matches!(self, Self::Mden) {
            let source = ImageSource::Resource(Resource::Embedded(self.path().into()));
            return img(source).size(size).flex_shrink_0().into_any_element();
        }
        svg()
            .path(self.path())
            .size(size)
            .flex_shrink_0()
            .text_color(rgb(color))
            .into_any_element()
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
            .hover(move |button| button.bg(rgb(theme.raised)))
    }

    pub fn bar_button(
        self,
        id: &'static str,
        label: impl Into<ControlLabel>,
        show_label: bool,
        selected: bool,
        theme: Palette,
    ) -> Stateful<Div> {
        self.bar_button_with_enabled(id, label, show_label, selected, theme, true)
    }

    pub(crate) fn bar_button_with_enabled(
        self,
        id: &'static str,
        label: impl Into<ControlLabel>,
        show_label: bool,
        selected: bool,
        theme: Palette,
        enabled: bool,
    ) -> Stateful<Div> {
        let icon_size = match self {
            Self::Mden => rems(1.25),
            _ => rems(1.),
        };
        self.control(id, label, show_label, selected, theme, icon_size)
            .h_full()
            .when(show_label, |button| button.min_w(BAR_HEIGHT).px_2())
            .when(!show_label, |button| button.w(BAR_HEIGHT))
            .when(enabled, |button| {
                button.hover(move |style| style.bg(rgb(theme.raised)))
            })
            .when(!enabled, |button| button.opacity(0.45))
    }

    /// One half of a full-height command split horizontally, for [`stepper`].
    pub(crate) fn half_bar_button(
        self,
        id: &'static str,
        label: impl Into<ControlLabel>,
        theme: Palette,
        enabled: bool,
    ) -> Stateful<Div> {
        self.control(id, label, false, false, theme, rems(0.75))
            .w_full()
            .flex_1()
            .when(enabled, |button| {
                button.hover(move |style| style.bg(rgb(theme.raised)))
            })
            .when(!enabled, |button| button.opacity(0.45))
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
            .child(self.sized(color, icon_size))
            .when(show_label, |button| button.child(label.title.clone()))
            .when(
                !show_label || label.shortcut.is_some() || label.description.is_some(),
                |button| attach_tooltip(button, label, theme),
            )
    }
}

/// Two half-height commands stacked in one full-height button, keeping both directions together.
pub(crate) fn stepper(previous: Stateful<Div>, next: Stateful<Div>) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .h_full()
        .w(rems(1.75))
        .child(previous.rounded_t_md())
        .child(next.rounded_b_md())
}

#[derive(Clone)]
pub(crate) struct ControlLabel {
    title: SharedString,
    shortcut: Option<&'static str>,
    description: Option<SharedString>,
    tooltip_visible: Option<Rc<TooltipVisibility>>,
}

type TooltipVisibility = dyn Fn(Bounds<Pixels>, &Window) -> bool;

impl ControlLabel {
    pub(crate) fn with_description(mut self, description: SharedString) -> Self {
        self.description = Some(description);
        self
    }

    pub(crate) fn with_tooltip_visibility(
        mut self,
        visible: impl Fn(Bounds<Pixels>, &Window) -> bool + 'static,
    ) -> Self {
        self.tooltip_visible = Some(Rc::new(visible));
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
            tooltip_visible: None,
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
            tooltip_visible: None,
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
        // Long labels wrap rather than stretch across the window.
        let max_width = rems(24.);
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
        // A context menu hides tooltips, which would otherwise cover it.
        let target = self
            .anchor
            .get()
            .filter(|_| !crate::menu::is_open())
            .map(|anchor| anchor.get())
            .filter(|bounds| {
                self.label
                    .tooltip_visible
                    .as_ref()
                    .is_none_or(|visible| visible(*bounds, window))
            });
        #[cfg(test)]
        let content = div().relative().child(content).child(
            canvas(
                |_, _, _| (),
                move |bounds, (), _, _| {
                    tests::TOOLTIP_BOUNDS.set(target.map(|target| (target, bounds)));
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );

        anchored()
            .anchor(Anchor::TopCenter)
            .offset(point(px(0.), px(4.)))
            .when_some(target, |tooltip, target| {
                tooltip.attach(target, Anchor::BottomCenter).child(content)
            })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        cell::RefCell,
        time::{Duration, Instant},
    };

    use gpui::{
        App, AppContext, AsyncWindowContext, MouseMoveEvent, PlatformInput, Point, WindowBounds,
        WindowOptions, size,
    };

    use super::*;
    use crate::Themes;

    type TooltipBounds = (Bounds<Pixels>, Bounds<Pixels>);

    thread_local! {
        pub(super) static TOOLTIP_BOUNDS: Cell<Option<TooltipBounds>> = const { Cell::new(None) };
    }

    const BUTTON_LEFT: Pixels = px(160.);
    const TOP_BUTTON_TOP: Pixels = px(50.);
    const BOTTOM_BUTTON_BOTTOM: Pixels = px(8.);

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
                        .left(BUTTON_LEFT)
                        .top(TOP_BUTTON_TOP),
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
                        .left(BUTTON_LEFT)
                        .bottom(BOTTOM_BUTTON_BOTTOM),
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

    pub(crate) async fn wait_for_tooltip(
        position: Point<Pixels>,
        cx: &mut AsyncWindowContext,
    ) -> Result<TooltipBounds, String> {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            let painted = cx
                .update(|window, cx| {
                    // Draw with the synthetic pointer position before the compositor can replace it.
                    move_pointer(position, window, cx);
                    TOOLTIP_BOUNDS.set(None);
                    window.draw(cx).clear(cx);
                    TOOLTIP_BOUNDS
                        .take()
                        .filter(|(control, _)| control.contains(&position))
                })
                .map_err(|error| error.to_string())?;
            if let Some(bounds) = painted {
                return Ok(bounds);
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        Err(format!(
            "no tooltip was painted for the control at {position:?}"
        ))
    }

    /// Fails if a tooltip is painted for the control at `position` within `duration`.
    pub(crate) async fn expect_no_tooltip(
        position: Point<Pixels>,
        duration: Duration,
        cx: &mut AsyncWindowContext,
    ) -> Result<(), String> {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            let painted = cx
                .update(|window, cx| {
                    move_pointer(position, window, cx);
                    TOOLTIP_BOUNDS.set(None);
                    window.draw(cx).clear(cx);
                    TOOLTIP_BOUNDS.take().is_some()
                })
                .map_err(|error| error.to_string())?;
            if painted {
                return Err(format!("a tooltip was painted at {position:?}"));
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires a native display server"]
    fn tooltips_center_on_controls_and_flip_at_the_bottom_edge()
    -> Result<(), Box<dyn std::error::Error>> {
        let themes = Themes::load()?;
        let outcome = Rc::new(RefCell::new(Err(
            "the window did not finish drawing".to_owned()
        )));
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
                *finished.borrow_mut() = Err("GPUI could not open the test window".to_owned());
                cx.quit();
                return;
            };
            let _ = handle.update(cx, move |_, window, _| {
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |window, cx| {
                        let x = BUTTON_LEFT + px(3.);
                        let top = TOP_BUTTON_TOP + px(3.);
                        let bottom = window.viewport_size().height - BOTTOM_BUTTON_BOTTOM - px(3.);
                        window.spawn(cx, async move |cx| {
                            let result = async {
                                for (position, above) in [
                                    (point(x, top), false),
                                    (point(x, bottom), true),
                                ] {
                                    let (control, tooltip) = wait_for_tooltip(position, cx).await?;
                                    let gap = if above {
                                        control.top() - tooltip.bottom()
                                    } else {
                                        tooltip.top() - control.bottom()
                                    };
                                    if (tooltip.center().x - control.center().x).abs() > px(1.)
                                        || (gap - px(4.)).abs() > px(1.)
                                    {
                                        let side = if above { "above" } else { "below" };
                                        return Err(format!(
                                            "expected a centered tooltip four pixels {side} the control, got {tooltip:?} for {control:?}"
                                        ));
                                    }
                                }
                                Ok(())
                            }
                            .await;
                            *finished.borrow_mut() = result;
                            let _ = cx.update(|_, cx| cx.quit());
                        }).detach();
                    });
                });
            });
        });
        outcome.replace(Ok(())).map_err(Into::into)
    }
}
