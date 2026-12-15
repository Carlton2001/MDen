use std::{cell::Cell, rc::Rc};

use gpui::{
    AnimationExt, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent, Modifiers,
    MouseDownEvent, Pixels, PromptButton, PromptLevel, Role, SharedString, SpringAnimation,
    SpringConfig, Toggled, Window, anchored, canvas, deferred, div, prelude::*, rems, rgb,
};

use crate::{
    dimensions::{MAX_REM_SIZE, MIN_REM_SIZE, RULE_WIDTH},
    i18n::{FluentArgs, I18n, Language, Message},
    icons::{Icon, attach_tooltip},
    theme::{Palette, tabular_figures},
};

use super::{
    ThemeMode, Workspace,
    export::Command,
    prompt,
    zoom::{Zoom, scale_percentage},
};

#[derive(Clone, Copy)]
enum SettingsSwitch {
    MarkdownCompletion,
    SpellCheck,
    AutoSave,
    CodeMinimap,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsChoice {
    Theme(ThemeMode),
    Language(Language),
}

impl SettingsChoice {
    fn options(self) -> &'static [Self] {
        match self {
            Self::Theme(_) => &[
                Self::Theme(ThemeMode::System),
                Self::Theme(ThemeMode::Light),
                Self::Theme(ThemeMode::Dark),
            ],
            Self::Language(_) => &[
                Self::Language(Language::French),
                Self::Language(Language::English),
            ],
        }
    }

    fn label(self, i18n: &I18n) -> SharedString {
        match self {
            Self::Theme(mode) => i18n.text(match mode {
                ThemeMode::System => Message::SystemTheme,
                ThemeMode::Light => Message::LightTheme,
                ThemeMode::Dark => Message::DarkTheme,
            }),
            Self::Language(language) => language.name().into(),
        }
    }
}

impl Workspace {
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_menu = None;
        self.table_grid = None;
        self.html_menu = false;
        self.settings_open = true;
        self.settings_selection = None;
        window.focus(&self.settings_focus, cx);
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.settings_selection = None;
        if self
            .settings_controls()
            .iter()
            .any(|focus| focus.is_focused(window))
        {
            self.focus_panel(window, cx);
        }
        cx.notify();
    }

    pub(super) fn settings_button(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let open = self.settings_open;
        div()
            .relative()
            .flex_shrink_0()
            .h_full()
            .child(
                Icon::Mden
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
                                    .child(self.settings_menu(trigger, window, cx)),
                            )),
                    )
            })
    }

    fn settings_menu(
        &self,
        trigger: Rc<Cell<Bounds<Pixels>>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.palette();
        let i18n = I18n::get(cx);
        div()
            .id("mden-settings-menu")
            .occlude()
            .w(rems(17.))
            .max_h(window.viewport_size().height - rems(3.).to_pixels(window.rem_size()))
            .overflow_y_scroll()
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
            .child(self.settings_switch(SettingsSwitch::MarkdownCompletion, cx))
            .child(self.settings_switch(SettingsSwitch::SpellCheck, cx))
            .child(self.settings_switch(SettingsSwitch::AutoSave, cx))
            .child(self.settings_switch(SettingsSwitch::CodeMinimap, cx))
            .child(self.settings_dropdown(
                SettingsChoice::Language(i18n.language()),
                &self.language_focus,
                &i18n,
                theme,
                cx,
            ))
            .child(self.settings_dropdown(
                SettingsChoice::Theme(self.theme_mode),
                &self.theme_focus,
                &i18n,
                theme,
                cx,
            ))
            .child(self.settings_scale(window, &i18n, theme, cx))
            .child(self.reset_preferences_button(&i18n, theme, cx))
            .child(
                div()
                    .mt_1()
                    .border_t(RULE_WIDTH)
                    .border_color(rgb(theme.border))
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(rgb(theme.muted))
                    .child(i18n.text(Message::DocumentCommands)),
            )
            .children(self.document_commands.iter().enumerate().map(
                |(index, (label, command, focus))| {
                    let command = *command;
                    let label = i18n.text(*label);
                    div()
                        .id(("document-command", index))
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .flex()
                        .items_center()
                        .h(rems(2.))
                        .px_2()
                        .rounded_md()
                        .text_sm()
                        .child(label)
                        .map(|row| {
                            if self.showing_welcome() {
                                row.text_color(rgb(theme.muted))
                            } else {
                                row.track_focus(focus)
                                    .focus(move |style| style.bg(rgb(theme.raised)))
                                    .hover(move |style| style.bg(rgb(theme.raised)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.run_menu_command(command, window, cx);
                                    }))
                            }
                        })
                },
            ))
    }

    fn reset_preferences_button(
        &self,
        i18n: &I18n,
        theme: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label = i18n.text(Message::ResetPreferences);
        div()
            .id("reset-preferences")
            .role(Role::Button)
            .aria_label(label.clone())
            .track_focus(&self.reset_preferences_focus)
            .flex()
            .items_center()
            .gap_2()
            .h(rems(2.))
            .px_2()
            .rounded(rems(0.3125))
            .text_sm()
            .focus(move |row| row.bg(rgb(theme.raised)))
            .hover(move |row| row.bg(rgb(theme.raised)))
            .child(Icon::ListRestart.sized(theme.foreground, rems(0.875)))
            .child(label)
            .on_click(cx.listener(|this, _, window, cx| {
                this.request_reset_preferences(window, cx);
            }))
    }

    /// Asks before returning every setting of the menu to its default value.
    pub(super) fn request_reset_preferences(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_settings(window, cx);
        if self.dialog_open {
            return;
        }
        self.dialog_open = true;
        let i18n = I18n::get(cx);
        let answer = prompt::show(
            self.palette(),
            PromptLevel::Warning,
            &i18n.text(Message::ResetPreferencesTitle),
            Some(&i18n.text(Message::ResetPreferencesDetail)),
            &[
                PromptButton::cancel(i18n.text(Message::Cancel)),
                PromptButton::new(i18n.text(Message::Reset)),
            ],
            window,
            cx,
        );
        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let answer = answer.await;
                let _ = cx.update(|window, cx| {
                    weak.update(cx, |this, cx| {
                        this.finish_dialog(cx);
                        if answer == Some(1) {
                            this.reset_preferences(window, cx);
                        }
                    })
                });
            })
            .detach();
    }

    /// Returns MDen to its state after installation: every setting, the layout, the panels
    /// and the window size. Documents without unsaved edits close and the opened folder is
    /// forgotten; documents with unsaved edits and the recent paths are kept.
    pub(super) fn reset_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = super::Session::default();
        self.apply_preferences(&defaults, window, cx);
        self.select_language(Language::system(), cx);
        self.configure_editor_completion(cx);
        self.close_find(window, cx);
        let clean: Vec<_> = self
            .tabs
            .iter()
            .filter(|tab| !tab.editor.read(cx).document().is_dirty())
            .map(|tab| tab.id())
            .collect();
        for id in clean {
            self.close_tab(id, window, cx);
        }
        self.project_folder = None;
        self.project_tree = None;
        self.sync_folder(cx);
        self.update_watch(cx);
        for index in 0..self.tabs.len() {
            let tab = &self.tabs[index];
            tab.reader.remeasure();
            tab.editor.update(cx, |editor, cx| {
                editor.minimap = false;
                cx.notify();
            });
            self.queue_auto_save(index, cx);
        }
        self.change_mode(defaults.mode(), window, cx);
        window.refresh();
        super::frame::restore_default_size(window, cx);
        cx.notify();
    }

    fn run_menu_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.close_settings(window, cx);
        self.run_command(command, window, cx);
    }

    fn settings_switch(&self, setting: SettingsSwitch, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, label, icon, enabled, focus) = match setting {
            SettingsSwitch::MarkdownCompletion => (
                "markdown-completion-setting",
                Message::MarkdownCompletion,
                Icon::CodeXml,
                self.markdown_completion,
                &self.settings_focus,
            ),
            SettingsSwitch::SpellCheck => (
                "spell-check-setting",
                Message::SpellCheck,
                Icon::SpellCheck,
                self.spell_check,
                &self.spell_check_focus,
            ),
            SettingsSwitch::CodeMinimap => (
                "code-minimap-setting",
                Message::CodeMinimap,
                Icon::Columns,
                self.code_minimap,
                &self.minimap_focus,
            ),
            SettingsSwitch::AutoSave => (
                "auto-save-setting",
                Message::AutoSave,
                Icon::FileText,
                self.auto_save,
                &self.auto_save_focus,
            ),
        };
        let theme = self.palette();
        let label = I18n::get(cx).text(label);
        let focus = focus.clone();
        div()
            .id(id)
            .role(Role::Switch)
            .aria_label(label.clone())
            .aria_toggled(if enabled {
                Toggled::True
            } else {
                Toggled::False
            })
            .track_focus(&focus)
            .flex()
            .items_center()
            .gap_2()
            .h(rems(2.))
            .px_2()
            .rounded(rems(0.3125))
            .text_sm()
            .hover(move |row| row.bg(rgb(theme.raised)))
            .child(icon.sized(theme.foreground, rems(0.875)))
            .child(div().flex_1().child(label))
            .child(setting_switch(enabled, theme))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.settings_selection = None;
                window.focus(&focus, cx);
                this.toggle_setting(setting, cx);
            }))
    }

    fn toggle_setting(&mut self, setting: SettingsSwitch, cx: &mut Context<Self>) {
        match setting {
            SettingsSwitch::MarkdownCompletion => self.toggle_markdown_completion(cx),
            SettingsSwitch::SpellCheck => self.toggle_spell_check(cx),
            SettingsSwitch::CodeMinimap => {
                self.code_minimap = !self.code_minimap;
                self.active().editor.update(cx, |editor, cx| {
                    editor.minimap = self.code_minimap;
                    cx.notify();
                });
                cx.notify();
            }
            SettingsSwitch::AutoSave => {
                self.auto_save = !self.auto_save;
                for index in 0..self.tabs.len() {
                    self.queue_auto_save(index, cx);
                }
                cx.notify();
            }
        }
    }

    /// The interface scale, stepped by − and + as in Oxyde; a click on the value resets it.
    fn settings_scale(
        &self,
        window: &Window,
        i18n: &I18n,
        theme: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rem_size = window.rem_size();
        let label = i18n.text(Message::InterfaceScale);
        let args = FluentArgs::from_iter([("percentage", scale_percentage(rem_size))]);
        let value = i18n.format(Message::InterfaceScaleValue, Some(&args));
        let step = |icon: Icon, id, message, shortcut, zoom, enabled: bool| {
            icon.button(id, (i18n.text(message), shortcut), false, false, theme)
                .when(!enabled, |button| button.opacity(0.45))
                .when(enabled, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.settings_selection = None;
                        window.focus(&this.scale_focus, cx);
                        this.zoom(zoom, window, cx);
                    }))
                })
        };
        div()
            .id("interface-scale-setting")
            .role(Role::SpinButton)
            .aria_label(label.clone())
            .aria_value(value.clone())
            .track_focus(&self.scale_focus)
            .flex()
            .items_center()
            .gap_2()
            .h(rems(2.))
            .px_2()
            .rounded(rems(0.3125))
            .text_sm()
            .hover(move |row| row.bg(rgb(theme.raised)))
            .child(Icon::Type.sized(theme.foreground, rems(0.875)))
            .child(div().flex_1().child(label))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(step(
                        Icon::Minus,
                        "interface-scale-decrease",
                        Message::ZoomOut,
                        "Ctrl+-",
                        Zoom::Out,
                        rem_size > MIN_REM_SIZE,
                    ))
                    .child(
                        attach_tooltip(
                            div()
                                .id("interface-scale-value")
                                .role(Role::Button)
                                .aria_label(i18n.text(Message::ZoomReset))
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(rems(1.625))
                                .min_w(rems(3.))
                                .rounded_md()
                                .font_features(tabular_figures())
                                .hover(move |value| value.bg(rgb(theme.raised)))
                                .child(value),
                            (i18n.text(Message::ZoomReset), "Ctrl+0"),
                            theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.settings_selection = None;
                            window.focus(&this.scale_focus, cx);
                            this.zoom(Zoom::Reset, window, cx);
                        })),
                    )
                    .child(step(
                        Icon::Plus,
                        "interface-scale-increase",
                        Message::ZoomIn,
                        "Ctrl++",
                        Zoom::In,
                        rem_size < MAX_REM_SIZE,
                    )),
            )
    }

    fn settings_dropdown(
        &self,
        current: SettingsChoice,
        focus: &FocusHandle,
        i18n: &I18n,
        theme: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (id, label) = match current {
            SettingsChoice::Theme(_) => ("theme", Message::Theme),
            SettingsChoice::Language(_) => ("language", Message::Language),
        };
        let label = i18n.text(label);
        let value = current.label(i18n);
        let options = current.options();
        let selection = self
            .settings_selection
            .filter(|choice| options.contains(choice));
        let trigger_focus = focus.clone();
        div()
            .id(id)
            .child(
                div()
                    .id("setting")
                    .role(Role::ComboBox)
                    .aria_label(label.clone())
                    .aria_value(value.clone())
                    .aria_expanded(selection.is_some())
                    .track_focus(focus)
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(rems(2.))
                    .px_2()
                    .rounded_md()
                    .text_sm()
                    .hover(move |row| row.bg(rgb(theme.raised)))
                    .child(div().flex_1().child(label.clone()))
                    .child(div().text_color(rgb(theme.muted)).child(value))
                    .child(Icon::ChevronDown.sized(theme.muted, rems(0.875)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settings_selection = selection.is_none().then_some(current);
                        window.focus(&trigger_focus, cx);
                        cx.notify();
                    })),
            )
            .when_some(selection, |picker, highlighted| {
                picker.child(
                    div()
                        .id("options")
                        .role(Role::ListBox)
                        .aria_label(label)
                        .p_1()
                        .rounded_md()
                        .border(RULE_WIDTH)
                        .border_color(rgb(theme.border))
                        .children(options.iter().copied().enumerate().map(|(index, option)| {
                            let name = option.label(i18n);
                            let focus = focus.clone();
                            div()
                                .id(("option", index))
                                .role(Role::ListBoxOption)
                                .aria_label(name.clone())
                                .aria_selected(option == current)
                                .flex()
                                .items_center()
                                .gap_2()
                                .h(rems(2.))
                                .px_2()
                                .rounded_md()
                                .text_sm()
                                .when(option == highlighted, |row| row.bg(rgb(theme.raised)))
                                .hover(move |row| row.bg(rgb(theme.raised)))
                                .child(div().flex_1().child(name))
                                .when(option == current, |row| {
                                    row.child(Icon::Check.sized(theme.accent, rems(0.875)))
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    window.focus(&focus, cx);
                                    this.select_settings_choice(option, cx);
                                }))
                        })),
                )
            })
    }

    fn settings_controls(&self) -> Vec<&FocusHandle> {
        let mut controls = vec![
            &self.settings_focus,
            &self.spell_check_focus,
            &self.auto_save_focus,
            &self.minimap_focus,
            &self.language_focus,
            &self.theme_focus,
            &self.scale_focus,
            &self.reset_preferences_focus,
        ];
        if !self.showing_welcome() {
            controls.extend(self.document_commands.iter().map(|(_, _, focus)| focus));
        }
        controls
    }

    fn settings_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers != Modifiers::none()
            && !(key.key == "tab" && key.modifiers == Modifiers::shift())
        {
            return;
        }
        if self.scale_focus.is_focused(window) {
            let zoom = match key.key.as_str() {
                "left" | "-" => Some(Zoom::Out),
                "right" | "+" | "=" => Some(Zoom::In),
                "enter" | "space" => Some(Zoom::Reset),
                _ => None,
            };
            if let Some(zoom) = zoom {
                self.settings_selection = None;
                self.zoom(zoom, window, cx);
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        }
        let choice = if self.language_focus.is_focused(window) {
            Some(SettingsChoice::Language(I18n::get(cx).language()))
        } else if self.theme_focus.is_focused(window) {
            Some(SettingsChoice::Theme(self.theme_mode))
        } else {
            None
        };
        match key.key.as_str() {
            "tab" => {
                self.settings_selection = None;
                let controls = self.settings_controls();
                let index = controls
                    .iter()
                    .position(|focus| focus.is_focused(window))
                    .unwrap_or(0);
                let next = if key.modifiers.shift {
                    (index + controls.len() - 1) % controls.len()
                } else {
                    (index + 1) % controls.len()
                };
                window.focus(controls[next], cx);
            }
            "escape" => {
                if self.settings_selection.take().is_none() {
                    self.close_settings(window, cx);
                }
            }
            "enter" | "space" => {
                if let Some(selection) = self.settings_selection {
                    self.select_settings_choice(selection, cx);
                } else if let Some(choice) = choice {
                    self.settings_selection = Some(choice);
                } else if let Some((_, command, _)) = self
                    .document_commands
                    .iter()
                    .find(|(_, _, focus)| focus.is_focused(window))
                {
                    self.run_menu_command(*command, window, cx);
                } else if self.reset_preferences_focus.is_focused(window) {
                    self.request_reset_preferences(window, cx);
                } else if self.spell_check_focus.is_focused(window) {
                    self.toggle_setting(SettingsSwitch::SpellCheck, cx);
                } else if self.minimap_focus.is_focused(window) {
                    self.toggle_setting(SettingsSwitch::CodeMinimap, cx);
                } else if self.auto_save_focus.is_focused(window) {
                    self.toggle_setting(SettingsSwitch::AutoSave, cx);
                } else {
                    self.toggle_setting(SettingsSwitch::MarkdownCompletion, cx);
                }
            }
            "up" | "down" => {
                let Some(choice) = choice else { return };
                let options = choice.options();
                self.settings_selection = Some(
                    self.settings_selection
                        .and_then(|selected| options.iter().position(|&option| option == selected))
                        .map_or(choice, |index| {
                            let next = if key.key == "up" {
                                index.saturating_sub(1)
                            } else {
                                (index + 1).min(options.len() - 1)
                            };
                            options[next]
                        }),
                );
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn select_settings_choice(&mut self, choice: SettingsChoice, cx: &mut Context<Self>) {
        self.settings_selection = None;
        match choice {
            SettingsChoice::Theme(mode) => self.set_theme_mode(mode, cx),
            SettingsChoice::Language(language) => self.select_language(language, cx),
        }
        cx.notify();
    }

    pub(super) fn select_language(&mut self, language: Language, cx: &mut Context<Self>) {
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
            "switch-thumb",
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
