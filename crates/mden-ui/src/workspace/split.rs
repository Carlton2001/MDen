use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, Context, CursorStyle, DispatchPhase, HitboxBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, WeakEntity, Window, canvas, fill, point, prelude::*, px,
    rems, rgb, size,
};

use crate::{dimensions::RULE_WIDTH, theme::Palette};

use super::{
    Workspace,
    tabs::{MAX_TAB_SIDEBAR_FRACTION, MIN_TAB_SIDEBAR_WIDTH},
};

const HOVER_DELAY: Duration = Duration::from_millis(250);
pub(super) const DEFAULT_NAVIGATION_WIDTH: f32 = 14.875;
pub(super) const MIN_NAVIGATION_WIDTH: f32 = 8.;

#[derive(Default)]
struct Pointer {
    grab: Cell<Option<Pixels>>,
    hover: Cell<Option<Instant>>,
}

#[derive(IntoElement)]
pub(super) struct Divider {
    pub owner: WeakEntity<Workspace>,
    pub position: DividerPosition,
    pub theme: Palette,
}

#[derive(Clone, Copy)]
pub(super) enum DividerPosition {
    Split(f32),
    Tabs {
        width: f32,
        right: bool,
    },
    Navigation {
        panel: NavigationPanel,
        width: Pixels,
        maximum: Pixels,
    },
}

#[derive(Clone, Copy)]
pub(super) enum NavigationPanel {
    Folder,
    Outline,
}

impl NavigationPanel {
    fn set_width(
        self,
        workspace: &mut Workspace,
        width: Pixels,
        maximum: Pixels,
        rem: Pixels,
        cx: &mut Context<Workspace>,
    ) {
        let maximum = maximum / rem;
        let width = (width / rem).clamp(MIN_NAVIGATION_WIDTH.min(maximum), maximum);
        let current = match self {
            Self::Folder => &mut workspace.folder_width,
            Self::Outline => &mut workspace.outline_width,
        };
        if *current != width {
            *current = width;
            cx.notify();
        }
    }
}

impl RenderOnce for Divider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            owner,
            position,
            theme,
        } = self;
        let key = match position {
            DividerPosition::Split(_) => "split-divider",
            DividerPosition::Tabs { right: false, .. } => "tabs-left-divider",
            DividerPosition::Tabs { right: true, .. } => "tabs-right-divider",
            DividerPosition::Navigation {
                panel: NavigationPanel::Folder,
                ..
            } => "folder-divider",
            DividerPosition::Navigation {
                panel: NavigationPanel::Outline,
                ..
            } => "outline-divider",
        };
        let pointer = window
            .use_keyed_state(key, cx, |_, _| Rc::new(Pointer::default()))
            .read(cx)
            .clone();
        canvas(
            move |area, window, _| {
                let center = match position {
                    DividerPosition::Split(ratio) => area.left() + area.size.width * ratio,
                    DividerPosition::Tabs { width, right } => {
                        let width = rems(width)
                            .to_pixels(window.rem_size())
                            .min(area.size.width * MAX_TAB_SIDEBAR_FRACTION);
                        if right {
                            area.right() - width
                        } else {
                            area.left() + width
                        }
                    }
                    DividerPosition::Navigation { panel, width, .. } => match panel {
                        NavigationPanel::Folder => area.left() + width,
                        NavigationPanel::Outline => area.right() - width,
                    },
                };
                let hit_width = rems(0.4375).to_pixels(window.rem_size());
                let bounds = Bounds::new(
                    point(center - hit_width / 2., area.top()),
                    size(hit_width, area.size.height),
                );
                (
                    area,
                    center,
                    window.insert_hitbox(bounds, HitboxBehavior::BlockMouse),
                )
            },
            move |_, (area, center, hit), window, _| {
                let dragging = pointer.grab.get().is_some();
                let active = dragging
                    || pointer
                        .hover
                        .get()
                        .is_some_and(|start| start.elapsed() >= HOVER_DELAY);
                let width =
                    if active { rems(0.1875) } else { RULE_WIDTH }.to_pixels(window.rem_size());
                let color = rgb(if active { theme.accent } else { theme.border });
                let line = Bounds::new(
                    point(center - width / 2., area.top()),
                    size(width, area.size.height),
                );
                window.paint_quad(fill(line, color));
                window.set_cursor_style(CursorStyle::ResizeLeftRight, &hit);
                if dragging {
                    window.set_window_cursor_style(CursorStyle::ResizeLeftRight);
                }

                let mover = pointer.clone();
                let move_hit = hit.clone();
                let move_owner = owner.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if let Some(grab) = mover.grab.get() {
                        if event.dragging() && area.size.width > Pixels::ZERO {
                            let left = event.position.x - area.left() - grab;
                            match position {
                                DividerPosition::Split(_) => {
                                    let minimum = (rems(9.375).to_pixels(window.rem_size())
                                        / area.size.width)
                                        .min(0.35);
                                    let ratio =
                                        (left / area.size.width).clamp(minimum, 1. - minimum);
                                    set_ratio(&move_owner, ratio, cx);
                                }
                                DividerPosition::Tabs { right, .. } => {
                                    let maximum = area.size.width * MAX_TAB_SIDEBAR_FRACTION
                                        / window.rem_size();
                                    let width = if right { area.size.width - left } else { left };
                                    let width = (width / window.rem_size())
                                        .clamp(MIN_TAB_SIDEBAR_WIDTH.min(maximum), maximum);
                                    let _ = move_owner.update(cx, |workspace, cx| {
                                        if workspace.tab_sidebar_width != width {
                                            workspace.tab_sidebar_width = width;
                                            cx.notify();
                                        }
                                    });
                                }
                                DividerPosition::Navigation { panel, maximum, .. } => {
                                    let width = match panel {
                                        NavigationPanel::Folder => left,
                                        NavigationPanel::Outline => area.size.width - left,
                                    };
                                    let _ = move_owner.update(cx, |workspace, cx| {
                                        panel.set_width(
                                            workspace,
                                            width,
                                            maximum,
                                            window.rem_size(),
                                            cx,
                                        );
                                    });
                                }
                            }
                            cx.stop_propagation();
                        } else {
                            mover.grab.set(None);
                            window.refresh();
                        }
                    }
                    if move_hit.is_hovered(window) {
                        if mover.hover.get().is_none() {
                            let start = Instant::now();
                            mover.hover.set(Some(start));
                            let pointer = mover.clone();
                            window
                                .spawn(cx, async move |cx| {
                                    cx.background_executor().timer(HOVER_DELAY).await;
                                    if pointer.hover.get() == Some(start) {
                                        let _ = cx.update(|window, _| window.refresh());
                                    }
                                })
                                .detach();
                        }
                    } else if mover.hover.replace(None).is_some() {
                        window.refresh();
                    }
                });

                let release = pointer.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && event.button == MouseButton::Left
                        && release.grab.replace(None).is_some()
                    {
                        window.refresh();
                        cx.stop_propagation();
                    }
                });

                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !hit.is_hovered(window)
                    {
                        return;
                    }
                    if event.click_count == 2 {
                        pointer.grab.set(None);
                        match position {
                            DividerPosition::Split(_) => set_ratio(&owner, 0.5, cx),
                            DividerPosition::Tabs { .. } => {
                                let _ = owner.update(cx, |workspace, cx| {
                                    workspace.fit_tab_sidebar(window, cx)
                                });
                            }
                            DividerPosition::Navigation { panel, maximum, .. } => {
                                let _ = owner.update(cx, |workspace, cx| {
                                    let width = workspace
                                        .navigation_content_width(panel, maximum, window, cx);
                                    panel.set_width(
                                        workspace,
                                        px(width.as_f32().ceil()),
                                        maximum,
                                        window.rem_size(),
                                        cx,
                                    );
                                });
                            }
                        }
                    } else {
                        pointer.grab.set(Some(event.position.x - center));
                    }
                    window.refresh();
                    cx.stop_propagation();
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

fn set_ratio(owner: &WeakEntity<Workspace>, ratio: f32, cx: &mut App) {
    let _ = owner.update(cx, |workspace, cx| {
        if workspace.split_ratio != ratio {
            workspace.split_ratio = ratio;
            let tab = &mut workspace.tabs[workspace.selected];
            let source = tab.editor.read(cx);
            tab.pending_reader = crate::scroll::for_line(source.document(), source.top_line());
            cx.notify();
        }
    });
}
