use std::{cell::Cell, rc::Rc};

use gpui::{
    AnimationExt, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent, Modifiers,
    MouseDownEvent, Pixels, Role, SharedString, SpringAnimation, SpringConfig, Toggled, Window,
    anchored, canvas, deferred, div, prelude::*, rems, rgb,
};

use crate::{
    dimensions::RULE_WIDTH,
    i18n::{I18n, Language, Message},
    icons::Icon,
    spell::Speller,
    theme::Palette,
};

use super::{ThemeMode, Workspace, export::Command};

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
    /// A language of the spell checker, by its index among the installed ones.
    SpellLanguage(usize),
}

impl SettingsChoice {
    fn options(self) -> Vec<Self> {
        match self {
            Self::Theme(_) => vec![
                Self::Theme(ThemeMode::System),
                Self::Theme(ThemeMode::Light),
                Self::Theme(ThemeMode::Dark),
            ],
            Self::Language(_) => vec![
                Self::Language(Language::French),
                Self::Language(Language::English),
            ],
            Self::SpellLanguage(_) => (0..Speller::system()
                .map_or(0, |speller| speller.languages().len()))
                .map(Self::SpellLanguage)
                .collect(),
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
            Self::SpellLanguage(index) => Speller::system()
                .and_then(|speller| speller.languages().get(index))
                .map_or_else(SharedString::default, |language| {
                    language.name().to_owned().into()
                }),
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
            .when(self.choosing_spell_languages(), |menu| {
                menu.child(self.settings_dropdown(
                    self.spell_languages_choice(),
                    &self.spell_languages_focus,
                    &i18n,
                    theme,
                    cx,
                ))
            })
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
            SettingsChoice::SpellLanguage(_) => ("spell-languages", Message::Dictionaries),
        };
        let label = i18n.text(label);
        let value = match current {
            SettingsChoice::SpellLanguage(_) => self.spell_language_names(),
            _ => current.label(i18n),
        };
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
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme.muted))
                            .child(value),
                    )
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
                            let checked = self.settings_checked(option, current);
                            let focus = focus.clone();
                            div()
                                .id(("option", index))
                                .role(Role::ListBoxOption)
                                .aria_label(name.clone())
                                .aria_selected(checked)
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
                                .when(checked, |row| {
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
        let mut controls = vec![&self.settings_focus, &self.spell_check_focus];
        if self.choosing_spell_languages() {
            controls.push(&self.spell_languages_focus);
        }
        controls.extend([
            &self.auto_save_focus,
            &self.minimap_focus,
            &self.language_focus,
            &self.theme_focus,
        ]);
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
        let choice = if self.language_focus.is_focused(window) {
            Some(SettingsChoice::Language(I18n::get(cx).language()))
        } else if self.theme_focus.is_focused(window) {
            Some(SettingsChoice::Theme(self.theme_mode))
        } else if self.spell_languages_focus.is_focused(window) {
            Some(self.spell_languages_choice())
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
            SettingsChoice::SpellLanguage(index) => {
                // Several languages can be checked, so the list stays open.
                self.settings_selection = Some(choice);
                self.toggle_spell_language(index, cx);
            }
        }
        cx.notify();
    }

    /// Whether the menu offers the languages of the spell checker, when there is a choice.
    pub(super) fn choosing_spell_languages(&self) -> bool {
        self.spell_check && Speller::system().is_some_and(|speller| speller.languages().len() > 1)
    }

    /// The first language checked, which the list highlights when it opens.
    fn spell_languages_choice(&self) -> SettingsChoice {
        let index = Speller::system()
            .and_then(|speller| {
                let checked = speller.checked_languages(&self.spell_languages);
                speller
                    .languages()
                    .iter()
                    .position(|language| checked.contains(&language.code.as_str()))
            })
            .unwrap_or_default();
        SettingsChoice::SpellLanguage(index)
    }

    fn spell_language_names(&self) -> SharedString {
        let Some(speller) = Speller::system() else {
            return SharedString::default();
        };
        let checked = speller.checked_languages(&self.spell_languages);
        speller
            .languages()
            .iter()
            .filter(|language| checked.contains(&language.code.as_str()))
            .map(|language| language.name())
            .collect::<Vec<_>>()
            .join(", ")
            .into()
    }

    fn settings_checked(&self, option: SettingsChoice, current: SettingsChoice) -> bool {
        match option {
            SettingsChoice::SpellLanguage(index) => Speller::system().is_some_and(|speller| {
                speller.languages().get(index).is_some_and(|language| {
                    speller
                        .checked_languages(&self.spell_languages)
                        .contains(&language.code.as_str())
                })
            }),
            _ => option == current,
        }
    }

    /// Checks or unchecks a language of the spell checker, keeping at least one checked.
    fn toggle_spell_language(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(speller) = Speller::system() else {
            return;
        };
        let Some(language) = speller.languages().get(index) else {
            return;
        };
        let checked = speller.checked_languages(&self.spell_languages);
        // Languages chosen on another system are kept, should their dictionaries be installed.
        let mut chosen = self.spell_languages.clone();
        for code in &checked {
            if !chosen.iter().any(|chosen| chosen == code) {
                chosen.push((*code).to_owned());
            }
        }
        if checked.contains(&language.code.as_str()) {
            if checked.len() == 1 {
                return;
            }
            chosen.retain(|code| *code != language.code);
        } else {
            chosen.push(language.code.clone());
        }
        self.spell_languages = chosen;
        self.configure_editor_completion(cx);
    }

    fn select_language(&mut self, language: Language, cx: &mut Context<Self>) {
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
