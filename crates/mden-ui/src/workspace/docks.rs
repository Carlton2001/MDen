use super::{
    TabPosition, Workspace,
    split::{Divider, DividerPosition, NavigationPanel},
};
use crate::{
    dimensions::{BAR_HEIGHT, RULE_WIDTH},
    icons::Icon,
    theme::Palette,
};
use NavigationPanel::{Folder, Outline};
use gpui::{Context, Div, Pixels, SharedString, Window, div, prelude::*, relative, rems, rgb};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Side {
    Left,
    Right,
}

fn read_side<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
    default: Side,
) -> Result<Side, D::Error> {
    Ok(match TabPosition::deserialize(deserializer)? {
        TabPosition::Left => Side::Left,
        TabPosition::Right => Side::Right,
        TabPosition::Top | TabPosition::Bottom => default,
    })
}
fn folder_side<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Side, D::Error> {
    read_side(d, Side::Left)
}
fn outline_side<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Side, D::Error> {
    read_side(d, Side::Right)
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Docks {
    #[serde(deserialize_with = "folder_side")]
    pub folder: Side,
    #[serde(deserialize_with = "outline_side")]
    pub outline: Side,
    pub locked: bool,
    pub outline_first: bool,
    pub ratio: f32,
}

impl Default for Docks {
    fn default() -> Self {
        Self {
            folder: Side::Left,
            outline: Side::Right,
            locked: false,
            outline_first: false,
            ratio: 0.5,
        }
    }
}

impl Docks {
    pub fn validated(mut self) -> Self {
        self.ratio = if self.ratio.is_finite() {
            self.ratio.clamp(0.2, 0.8)
        } else {
            0.5
        };
        self
    }
    fn place(&mut self, panel: NavigationPanel, edge: Side, first: bool) {
        match panel {
            Folder => self.folder = edge,
            Outline => self.outline = edge,
        }
        self.outline_first = (panel == Outline) == first;
    }
}

impl Side {
    pub(super) fn chevron(self) -> Icon {
        match self {
            Self::Left => Icon::ChevronLeft,
            Self::Right => Icon::ChevronRight,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DockDrag {
    Panel(NavigationPanel),
    Tabs,
}

pub(super) struct DockPreview(pub SharedString, pub Palette);
impl Render for DockPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .h(BAR_HEIGHT)
            .px_3()
            .text_xs()
            .rounded_md()
            .shadow_md()
            .border(RULE_WIDTH)
            .border_color(rgb(self.1.accent))
            .bg(rgb(self.1.surface))
            .text_color(rgb(self.1.foreground))
            .child(self.0.clone())
    }
}

pub(super) struct DockLayout {
    panel: NavigationPanel,
    edge: Side,
    extent: Pixels,
    maximum: Pixels,
    stacked: bool,
    overlay: bool,
}

impl Workspace {
    pub(super) fn drop_zones(&self, dragging: DockDrag, cx: &mut Context<Self>) -> Div {
        let accent = rgb(self.palette().accent);
        let mut zones = div().absolute().inset_0().occlude();
        for (i, position) in [
            TabPosition::Left,
            TabPosition::Right,
            TabPosition::Top,
            TabPosition::Bottom,
        ]
        .into_iter()
        .enumerate()
        {
            let mut strip = div().absolute().flex().flex_col();
            let side = match position {
                TabPosition::Left => Some(Side::Left),
                TabPosition::Right => Some(Side::Right),
                _ => None,
            };
            let occupied = if let Some(edge) = side {
                strip = strip
                    .top_0()
                    .h_full()
                    .w(relative(0.2))
                    .when(edge == Side::Left, |s| s.left_0())
                    .when(edge == Side::Right, |s| s.right_0());
                match dragging {
                    DockDrag::Panel(Outline) => self.sidebar_open && self.docks.folder == edge,
                    DockDrag::Panel(Folder) => {
                        self.outline_open && !self.showing_welcome() && self.docks.outline == edge
                    }
                    DockDrag::Tabs => false,
                }
            } else if dragging == DockDrag::Tabs {
                strip = strip
                    .left(relative(0.2))
                    .w(relative(0.6))
                    .h(relative(0.1))
                    .when(position == TabPosition::Top, |s| s.top_0())
                    .when(position == TabPosition::Bottom, |s| s.bottom_0());
                false
            } else {
                continue;
            };
            for index in 0..if occupied { 2 } else { 1 } {
                strip = strip.child(
                    div()
                        .id(("dock-target", i * 2 + index))
                        .flex_1()
                        .group("dock-target")
                        .p_1()
                        .when(occupied && index == 0, |target| target.pb(rems(0.125)))
                        .when(occupied && index == 1, |target| target.pt(rems(0.125)))
                        .child(
                            div()
                                .size_full()
                                .border_1()
                                .border_color(accent.opacity(0.5))
                                .bg(accent.opacity(0.10))
                                .group_drag_over::<DockDrag>("dock-target", move |style| {
                                    style.bg(accent.opacity(0.32)).border_color(accent)
                                }),
                        )
                        .on_drop(cx.listener(move |this, drag: &DockDrag, _, cx| {
                            match *drag {
                                DockDrag::Tabs => this.set_tab_position(position, cx),
                                DockDrag::Panel(panel) => {
                                    if let Some(edge) = side {
                                        let current = match panel {
                                            Folder => this.docks.folder,
                                            Outline => this.docks.outline,
                                        };
                                        if occupied || current != edge {
                                            this.docks.place(panel, edge, index == 0);
                                        }
                                    }
                                }
                            }
                            this.dock_drag = None;
                            cx.notify();
                        })),
                );
            }
            zones = zones.child(strip);
        }
        zones
    }

    pub(super) fn dock_layout(
        &self,
        panel: NavigationPanel,
        available: &mut Pixels,
    ) -> Option<DockLayout> {
        let d = self.docks;
        let folder = self.sidebar_open;
        let outline = self.outline_open && !self.showing_welcome();
        let stacked = folder && outline && d.folder == d.outline;
        let (edge, width) = match panel {
            Folder if folder => (d.folder, self.folder_width),
            Outline if outline && !stacked => (d.outline, self.outline_width),
            _ => return None,
        };
        let overlay = panel == Outline && *available < rems(30.).to_pixels(self.rem_size);
        let maximum = *available
            * if overlay {
                0.85
            } else if panel == Folder {
                0.45
            } else {
                0.4
            };
        let extent = rems(width).to_pixels(self.rem_size).min(maximum);
        if !overlay {
            *available -= extent;
        }
        Some(DockLayout {
            panel,
            edge,
            extent,
            maximum,
            stacked,
            overlay,
        })
    }
    pub(super) fn dock(
        &self,
        center: Div,
        layout: Option<DockLayout>,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(DockLayout {
            panel,
            edge,
            extent,
            maximum,
            stacked,
            overlay,
        }) = layout
        else {
            return center;
        };
        let d = self.docks;
        let theme = self.palette();
        let owner = cx.weak_entity();
        let divider = |position| Divider {
            owner: owner.clone(),
            position,
            theme,
        };
        let mut group = div()
            .relative()
            .flex()
            .flex_shrink_0()
            .overflow_hidden()
            .flex_col()
            .w(extent)
            .h_full();
        let order = if d.outline_first {
            [Outline, Folder]
        } else {
            [Folder, Outline]
        };
        for (index, item) in order.into_iter().enumerate() {
            if !stacked && item != panel {
                continue;
            }
            let child = match item {
                Folder => self.folder_panel(cx).into_any_element(),
                Outline => self.outline_panel(cx).into_any_element(),
            };
            group = group.child(
                div()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .flex_1()
                    .when(stacked && index == 0, |p| {
                        p.flex_none().flex_basis(relative(d.ratio))
                    })
                    .child(child),
            );
        }
        if stacked {
            group = group.child(divider(DividerPosition::Stack { ratio: d.ratio }));
        }
        let mut row = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .overflow_hidden();
        if overlay {
            row = row.child(center).child(
                group
                    .absolute()
                    .top_0()
                    .when(edge == Side::Left, |g| g.left_0())
                    .when(edge == Side::Right, |g| g.right_0())
                    .occlude(),
            );
        } else if edge == Side::Left {
            row = row.child(group).child(center)
        } else {
            row = row.child(center).child(group)
        }
        row.child(divider(DividerPosition::Navigation {
            panel,
            edge,
            width: extent,
            maximum,
        }))
    }
}
