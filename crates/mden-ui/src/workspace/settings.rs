use std::{cell::Cell, rc::Rc};

use gpui::{
    AnimationExt, Bounds, Context, FontWeight, KeyDownEvent, Modifiers, MouseDownEvent, Pixels,
    Role, SpringAnimation, SpringConfig, Toggled, Window, anchored, canvas, deferred, div,
    prelude::*, rems, rgb,
};

use crate::{
    dimensions::RULE_WIDTH,
    i18n::{I18n, Language, Message},
    icons::Icon,
    theme::Palette,
};

use super::Workspace;

impl Workspace {
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_menu = None;
        self.table_grid = None;
        self.settings_open = true;
        self.language_selection = None;
        window.focus(&self.settings_focus, cx);
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.language_selection = None;
        if self.settings_focus.is_focused(window) || self.language_focus.is_focused(window) {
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
                    .aria_label(I18n::get(cx).text(Message::MdenSettings))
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
        let i18n = I18n::get(cx);
        let completion = i18n.text(Message::MarkdownCompletion);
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
            .on_key_down(cx.listener(Self::settings_key))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(rgb(theme.muted))
                    .child(i18n.text(Message::Settings)),
            )
            .child(
                div()
                    .id("markdown-completion-setting")
                    .role(Role::Switch)
                    .aria_label(completion.clone())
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
                    .child(div().flex_1().child(completion))
                    .child(setting_switch(enabled, theme))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.language_selection = None;
                        window.focus(&this.settings_focus, cx);
                        this.toggle_markdown_completion(cx);
                    })),
            )
            .child(self.language_picker(&i18n, theme, cx))
    }

    fn language_picker(
        &self,
        i18n: &I18n,
        theme: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let language = i18n.language();
        let label = i18n.text(Message::Language);
        let selection = self.language_selection;
        div()
            .child(
                div()
                    .id("language-setting")
                    .role(Role::ComboBox)
                    .aria_label(label.clone())
                    .aria_value(language.name())
                    .aria_expanded(selection.is_some())
                    .track_focus(&self.language_focus)
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(rems(2.))
                    .px_2()
                    .rounded_md()
                    .text_sm()
                    .hover(move |row| row.bg(rgb(theme.raised)))
                    .child(div().flex_1().child(label.clone()))
                    .child(div().text_color(rgb(theme.muted)).child(language.name()))
                    .child(Icon::ChevronDown.sized(theme.muted, rems(0.875)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.language_selection =
                            this.language_selection.is_none().then_some(language);
                        window.focus(&this.language_focus, cx);
                        cx.notify();
                    })),
            )
            .when_some(selection, |picker, highlighted| {
                picker.child(
                    div()
                        .id("language-options")
                        .role(Role::ListBox)
                        .aria_label(label)
                        .p_1()
                        .rounded_md()
                        .border(RULE_WIDTH)
                        .border_color(rgb(theme.border))
                        .children(
                            Language::ALL
                                .into_iter()
                                .enumerate()
                                .map(|(index, option)| {
                                    div()
                                        .id(("language-option", index))
                                        .role(Role::ListBoxOption)
                                        .aria_label(option.name())
                                        .aria_selected(option == language)
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .h(rems(2.))
                                        .px_2()
                                        .rounded_md()
                                        .text_sm()
                                        .when(option == highlighted, |row| {
                                            row.bg(rgb(theme.raised))
                                        })
                                        .hover(move |row| row.bg(rgb(theme.raised)))
                                        .child(div().flex_1().child(option.name()))
                                        .when(option == language, |row| {
                                            row.child(Icon::Check.sized(theme.accent, rems(0.875)))
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            window.focus(&this.language_focus, cx);
                                            this.select_language(option, cx);
                                        }))
                                }),
                        ),
                )
            })
    }

    fn settings_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers != Modifiers::none()
            && !(key.key == "tab" && key.modifiers == Modifiers::shift())
        {
            return;
        }
        let language_focused = self.language_focus.is_focused(window);
        match key.key.as_str() {
            "tab" => {
                self.language_selection = None;
                let focus = if language_focused {
                    &self.settings_focus
                } else {
                    &self.language_focus
                };
                window.focus(focus, cx);
            }
            "escape" => {
                if self.language_selection.take().is_none() {
                    self.close_settings(window, cx);
                }
            }
            "enter" | "space" if language_focused => {
                if let Some(language) = self.language_selection {
                    self.select_language(language, cx);
                } else {
                    self.language_selection = Some(I18n::get(cx).language());
                }
            }
            "enter" | "space" => self.toggle_markdown_completion(cx),
            "up" | "down" if language_focused => {
                self.language_selection = Some(match self.language_selection {
                    None => I18n::get(cx).language(),
                    Some(_) if key.key == "up" => Language::ALL[0],
                    Some(_) => Language::ALL[1],
                });
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn select_language(&mut self, language: Language, cx: &mut Context<Self>) {
        self.language_selection = None;
        if language != I18n::get(cx).language() {
            I18n::set_language(language, cx);
            for tab in &self.tabs {
                tab.reader.remeasure();
                tab.editor.update(cx, |editor, cx| {
                    if let Some(live) = editor.live() {
                        live.list.remeasure();
                    }
                    cx.notify();
                });
            }
            if self.picker == Some(super::Picker::Commands) {
                self.update_matches(cx);
            }
        }
        cx.notify();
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
