use std::{cell::Cell, rc::Rc};

use gpui::{
    AnimationExt, Bounds, Context, FontWeight, KeyDownEvent, Modifiers, MouseDownEvent, Pixels,
    Role, SpringAnimation, SpringConfig, Toggled, Window, anchored, canvas, deferred, div,
    prelude::*, rems, rgb,
};

use crate::{dimensions::RULE_WIDTH, icons::Icon, theme::Palette};

use super::Workspace;

impl Workspace {
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_menu = None;
        self.table_grid = None;
        self.settings_open = true;
        window.focus(&self.settings_focus, cx);
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        if self.settings_focus.is_focused(window) {
            self.focus_panel(window, cx);
        }
        cx.notify();
    }

    pub(super) fn settings_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.settings_open;
        div()
            .relative()
            .flex_shrink_0()
            .h_full()
            .child(
                Icon::FileText
                    .bar_button("mden-settings", "MDen", true, open, self.palette())
                    .aria_label("MDen settings")
                    .aria_expanded(open)
                    .gap_2()
                    .px_3()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.settings_open {
                            this.close_settings(window, cx);
                        } else {
                            this.open_settings(window, cx);
                        }
                    })),
            )
            .when(open, |button| {
                let trigger = Rc::new(Cell::new(Bounds::default()));
                let measure = trigger.clone();
                button
                    .child(
                        canvas(move |bounds, _, _| measure.set(bounds), |_, (), _, _| {})
                            .absolute()
                            .inset_0(),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(gpui::relative(1.))
                            .left_0()
                            .child(deferred(
                                anchored()
                                    .snap_to_window()
                                    .child(self.settings_menu(trigger, cx)),
                            )),
                    )
            })
    }

    fn settings_menu(
        &self,
        trigger: Rc<Cell<Bounds<Pixels>>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.palette();
        let enabled = self.markdown_completion;
        div()
            .id("mden-settings-menu")
            .occlude()
            .w(rems(15.))
            .p_1()
            .rounded_md()
            .border(RULE_WIDTH)
            .border_color(rgb(theme.border))
            .bg(rgb(theme.surface))
            .shadow_md()
            .on_mouse_down_out(
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if !trigger.get().contains(&event.position) {
                        this.close_settings(window, cx);
                    }
                }),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(rgb(theme.muted))
                    .child("Settings"),
            )
            .child(
                div()
                    .id("markdown-completion-setting")
                    .role(Role::Switch)
                    .aria_label("Markdown completion")
                    .aria_toggled(if enabled {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .track_focus(&self.settings_focus)
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(rems(2.))
                    .px_2()
                    .rounded(rems(0.3125))
                    .text_sm()
                    .hover(move |row| row.bg(rgb(theme.raised)))
                    .child(Icon::CodeXml.sized(theme.foreground, rems(0.875)))
                    .child(div().flex_1().child("Markdown completion"))
                    .child(setting_switch(enabled, theme))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_markdown_completion(cx)))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers != Modifiers::none() {
                            return;
                        }
                        match event.keystroke.key.as_str() {
                            "escape" => this.close_settings(window, cx),
                            "enter" | "space" => this.toggle_markdown_completion(cx),
                            _ => return,
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    })),
            )
    }
}

// Match the proportions and spring motion of Oxyde's settings switches.
fn setting_switch(enabled: bool, theme: Palette) -> impl IntoElement {
    let surface = gpui::Hsla::from(rgb(theme.surface));
    let foreground = gpui::Hsla::from(rgb(theme.foreground));
    let muted = gpui::Hsla::from(rgb(theme.muted));
    let accent = gpui::Hsla::from(rgb(theme.accent));
    let light = surface.l > foreground.l;
    let (track, outline, thumb) = if light {
        (
            surface.blend(muted.opacity(0.14)),
            surface.blend(muted.opacity(0.45)),
            surface.blend(muted.opacity(0.85)),
        )
    } else {
        (
            surface.blend(muted.opacity(0.20)),
            surface.blend(muted.opacity(0.55)),
            surface.blend(foreground.opacity(0.85)),
        )
    };
    let thumb_on = gpui::Hsla::from(rgb(theme.background));
    let spring = if enabled {
        SpringConfig::new(3600., 120., 1.)
    } else {
        SpringConfig::new(5625., 150., 1.)
    };
    div()
        .flex()
        .flex_none()
        .h(rems(1.))
        .border(rems(0.0625))
        .p(rems(0.0625))
        .rounded(rems(0.25))
        .with_spring(
            "completion-switch-thumb",
            SpringAnimation::new(spring)
                .to(if enabled { 1. } else { 0. })
                .with_epsilon(0.01),
            move |track_element, progress: f32| {
                let progress = progress.clamp(0., 1.);
                let travel = rems(0.875);
                track_element
                    .bg(track.blend(accent.opacity(progress)))
                    .border_color(outline.blend(accent.opacity(progress)))
                    .child(
                        div()
                            .flex_none()
                            .relative()
                            .h_full()
                            .aspect_square()
                            .left(travel * progress)
                            .rounded(rems(0.125))
                            .bg(thumb.blend(thumb_on.opacity(progress))),
                    )
                    .child(div().flex_none().w(travel))
            },
        )
}
