//! The find and replace bar.

use std::{ops::Range, rc::Rc};

use gpui::{
    AnyElement, Context, Entity, Focusable, KeyDownEvent, MouseButton, Subscription, Window,
    canvas, div, prelude::*, rems, rgb,
};
use mden_core::{Search, SearchQuery};
use serde::{Deserialize, Serialize};

use super::{Mode, Workspace, bar_separator};
use crate::{
    dimensions::{BAR_HEIGHT, RULE_WIDTH},
    i18n::{FluentArgs, I18n, Message},
    icons::{Icon, stepper},
    reader, scroll,
    scrollbar::TRACK_WIDTH,
    source::SourceEditor,
    theme::Palette,
};

/// Height of the text fields of the bar.
const FIELD_HEIGHT: gpui::Rems = rems(1.75);
/// Frames to wait for the reader to paint the selected match before giving up on refining
/// its scroll position.
const REVEAL_FRAMES: u8 = 3;

/// The search options, saved with the session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Clone, Copy)]
enum FindOption {
    CaseSensitive,
    WholeWord,
    Regex,
}

pub(super) struct FindBar {
    pub open: bool,
    /// Whether the replacement row shows, outside Reader.
    pub replace: bool,
    pub options: FindOptions,
    query: Entity<SourceEditor>,
    replacement: Entity<SourceEditor>,
    pattern: String,
    search: Option<Rc<Search>>,
    invalid: bool,
    /// The editor that holds the search.
    searched: Option<Entity<SourceEditor>>,
    /// Where typing searches from: the start of the selection when the search began.
    pub origin: usize,
    /// The match to scroll into sight once the reader has painted it.
    reveal: Option<(Range<usize>, u8)>,
    _subscriptions: [Subscription; 2],
}

impl FindBar {
    pub fn new(theme: Palette, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let top = (FIELD_HEIGHT - crate::source::LINE_HEIGHT) * 0.5 - RULE_WIDTH;
        let query = cx.new(|cx| SourceEditor::query(theme, cx).with_top(top));
        let replacement = cx.new(|cx| SourceEditor::query(theme, cx).with_top(top));
        let observer = cx.observe_in(&query, window, |workspace, query, window, cx| {
            let pattern = query.read(cx).document().rope().to_string();
            if workspace.find.open && pattern != workspace.find.pattern {
                workspace.find.pattern = pattern;
                workspace.apply_search(true, window, cx);
            }
        });
        let focus = query.read(cx).focus_handle(cx);
        let focused = cx.on_focus(&focus, window, |workspace, _, cx| {
            // A selected match comes from the search in progress, which keeps its origin.
            let editor = workspace.active().editor.read(cx);
            if editor.current_match().is_none() {
                workspace.find.origin = editor.selected_range().start;
            }
        });
        Self {
            open: false,
            replace: false,
            options: FindOptions::default(),
            query,
            replacement,
            pattern: String::new(),
            search: None,
            invalid: false,
            searched: None,
            origin: 0,
            reveal: None,
            _subscriptions: [observer, focused],
        }
    }

    pub fn set_theme(&self, theme: Palette, cx: &mut Context<Workspace>) {
        for field in [&self.query, &self.replacement] {
            field.update(cx, |field, cx| field.set_theme(theme, cx));
        }
    }

    #[cfg(test)]
    pub fn query_focus(&self, cx: &gpui::App) -> gpui::FocusHandle {
        self.query.read(cx).focus_handle(cx)
    }

    fn query(&self, options: FindOptions) -> SearchQuery {
        SearchQuery {
            pattern: self.pattern.clone(),
            case_sensitive: options.case_sensitive,
            whole_word: options.whole_word,
            is_regex: options.regex,
        }
    }
}

impl Workspace {
    /// Opens the bar, with the replacement row for `Ctrl+H`, searching for the selected text.
    pub(super) fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.showing_welcome() || self.dialog_open {
            return;
        }
        if replace && self.mode == Mode::Reader {
            self.change_mode(Mode::Source, window, cx);
        }
        self.picker = None;
        self.settings_open = false;
        self.settings_selection = None;
        self.tab_menu = None;
        self.table_grid = None;
        self.html_menu = false;
        let editor = self.active().editor.clone();
        editor.update(cx, |editor, cx| editor.close_context_menu(cx));
        let selected = if self.mode == Mode::Reader {
            reader::selected_text(&editor, cx).filter(|text| !text.contains(['\n', '\r']))
        } else {
            editor.read(cx).selected_line()
        };
        let was_open = self.find.open;
        self.find.open = true;
        self.find.replace = replace || (was_open && self.find.replace);
        self.find.origin = editor.read(cx).selected_range().start;
        if let Some(mut text) = selected {
            if self.find.options.regex {
                text = SearchQuery::escape(&text);
            }
            self.find.pattern = text.clone();
            self.find
                .query
                .update(cx, |query, cx| query.set_text_selected(&text, cx));
        }
        let focused = if replace && !self.find.pattern.is_empty() {
            &self.find.replacement
        } else {
            &self.find.query
        };
        focused.update(cx, |field, cx| field.select_text(cx));
        window.focus(&focused.read(cx).focus_handle(cx), cx);
        self.apply_search(!was_open, window, cx);
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            return;
        }
        self.find.open = false;
        self.find.reveal = None;
        self.sync_find(cx);
        let focus = if self.mode == Mode::Reader || self.showing_welcome() {
            self.focus.clone()
        } else {
            self.active().editor.read(cx).focus_handle(cx)
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    fn toggle_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Reader {
            self.open_find(true, window, cx);
            return;
        }
        self.find.replace = !self.find.replace;
        if !self.find.replace
            && self
                .find
                .replacement
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            window.focus(&self.find.query.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn toggle_option(&mut self, option: FindOption, window: &mut Window, cx: &mut Context<Self>) {
        let options = &mut self.find.options;
        let flag = match option {
            FindOption::CaseSensitive => &mut options.case_sensitive,
            FindOption::WholeWord => &mut options.whole_word,
            FindOption::Regex => &mut options.regex,
        };
        *flag = !*flag;
        self.find.origin = self.active().editor.read(cx).selected_range().start;
        self.apply_search(true, window, cx);
        cx.notify();
    }

    /// Compiles the query and searches the displayed document. When `select` is set, selects
    /// the first match from where the search began.
    fn apply_search(&mut self, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (search, invalid) = match self.find.query(self.find.options).compile() {
            Ok(search) => (search.map(Rc::new), false),
            Err(_) => (None, true),
        };
        self.find.search = search;
        self.find.invalid = invalid;
        self.find.searched = None;
        self.sync_find(cx);
        if select {
            let origin = self.find.origin;
            let editor = self.active().editor.clone();
            let found = editor.update(cx, |editor, cx| {
                let index = editor.match_from(origin)?;
                editor.select_match(index, window, cx);
                Some(index)
            });
            if found.is_some() {
                self.reveal_match(cx);
            }
        }
        cx.notify();
    }

    /// Gives the search to the displayed editor and takes it from the one that had it.
    pub(super) fn sync_find(&mut self, cx: &mut Context<Self>) {
        let target =
            (self.find.open && !self.showing_welcome()).then(|| self.active().editor.clone());
        let current = self.find.searched.as_ref().map(Entity::entity_id);
        if target.as_ref().map(Entity::entity_id) != current {
            if let Some(previous) = self.find.searched.take() {
                previous.update(cx, |editor, cx| editor.set_search(None, cx));
            }
            if let Some(editor) = &target {
                let search = self.find.search.clone();
                editor.update(cx, |editor, cx| editor.set_search(search, cx));
            }
            self.find.searched = target;
        } else if let Some(editor) = &target
            && editor.read(cx).needs_search()
        {
            editor.update(cx, |editor, _| editor.refresh_search());
        }
    }

    /// Selects the next or previous match, opening the bar first if needed.
    pub(super) fn find_next(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            self.open_find(false, window, cx);
            return;
        }
        if self.showing_welcome() {
            return;
        }
        self.sync_find(cx);
        let editor = self.active().editor.clone();
        let found = editor.update(cx, |editor, cx| {
            let index = editor.adjacent_match(forward)?;
            editor.select_match(index, window, cx);
            Some(editor.selected_range().start)
        });
        if let Some(start) = found {
            self.find.origin = start;
            self.reveal_match(cx);
        }
        cx.notify();
    }

    fn replace_one(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.replacement_search(cx) else {
            return;
        };
        self.sync_find(cx);
        let replacement = self.find.replacement.read(cx).document().rope().to_string();
        let editor = self.active().editor.clone();
        let replaced = editor.update(cx, |editor, cx| {
            let index = editor.current_match()?;
            let range = editor.search_matches()[index].clone();
            let text = editor.document().rope().to_string();
            let replacement = search.replacement(&text, range.clone(), &replacement);
            let inserted = editor.replace_text(range, &replacement, window, cx);
            editor.refresh_search();
            let next = editor.match_from(inserted.end)?;
            editor.select_match(next, window, cx);
            Some(())
        });
        if replaced.is_some() {
            self.reveal_match(cx);
        } else if editor.read(cx).current_match().is_none() {
            self.find_next(true, window, cx);
        }
        cx.notify();
    }

    fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.replacement_search(cx) else {
            return;
        };
        self.sync_find(cx);
        let replacement = self.find.replacement.read(cx).document().rope().to_string();
        self.active().editor.update(cx, |editor, cx| {
            editor.replace_all(&search, &replacement, window, cx);
        });
        cx.notify();
    }

    /// The search to replace with, outside Reader.
    fn replacement_search(&self, cx: &Context<Self>) -> Option<Rc<Search>> {
        (self.find.open && self.mode != Mode::Reader && !self.showing_welcome())
            .then(|| self.find.search.clone())
            .flatten()
            .filter(|_| !self.active().editor.read(cx).search_matches().is_empty())
    }

    /// Scrolls the views to the selected match. Split's Reader pane follows the source.
    fn reveal_match(&mut self, cx: &mut Context<Self>) {
        if matches!(self.mode, Mode::Source | Mode::Split) {
            let editor = self.active().editor.clone();
            if let Some(line) = editor.update(cx, |editor, cx| editor.center_caret(cx))
                && self.mode == Mode::Split
            {
                self.follow_source(line, cx);
            }
            return;
        }
        let tab = &mut self.tabs[self.selected];
        let editor = tab.editor.read(cx);
        let Some(range) = editor.search_marks().and_then(|marks| marks.current) else {
            return;
        };
        editor.search_hit().set(None);
        self.find.reveal = Some((range.clone(), REVEAL_FRAMES));
        if self.mode == Mode::LivePreview {
            return;
        }
        let document = editor.document();
        let line = document.rope().byte_to_line(range.start) as f32;
        let Some(anchor) = scroll::for_line(document, line) else {
            return;
        };
        let viewport = tab.reader.viewport_bounds();
        let shown = tab.reader.bounds_for_item(anchor.item).is_some_and(|item| {
            let y = item.top() + item.size.height * anchor.fraction;
            y >= viewport.top() && y < viewport.bottom()
        });
        if !shown {
            tab.scroll_reader(anchor, cx);
        }
    }

    /// Once the reader has painted the selected match, scrolls it a third of the way down the
    /// view unless it is already well inside.
    fn finish_reveal(&mut self, cx: &mut Context<Self>) {
        let Some((range, frames)) = self.find.reveal.take() else {
            return;
        };
        let tab = &self.tabs[self.selected];
        let editor = tab.editor.read(cx);
        if editor.search_marks().and_then(|marks| marks.current) != Some(range.clone()) {
            return;
        }
        let Some(hit) = editor.search_hit().get() else {
            if frames > 1 {
                self.find.reveal = Some((range, frames - 1));
                cx.notify();
            }
            return;
        };
        let list = match (self.mode, editor.live()) {
            (Mode::LivePreview, Some(live)) => live.list.clone(),
            _ => tab.reader.clone(),
        };
        let viewport = list.viewport_bounds();
        let margin = hit.size.height * 2.;
        if hit.top() < viewport.top() + margin || hit.bottom() > viewport.bottom() - margin {
            list.scroll_by(hit.top() - (viewport.top() + viewport.size.height / 3.));
            cx.notify();
        }
    }

    pub(super) fn find_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        let in_replacement = self
            .find
            .replacement
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        match key.key.as_str() {
            "escape" if !modifiers.modified() => self.close_find(window, cx),
            "enter" if modifiers.control && modifiers.alt => self.replace_all(window, cx),
            "enter" if !modifiers.control && !modifiers.alt => {
                if in_replacement && !modifiers.shift {
                    self.replace_one(window, cx);
                } else {
                    self.find_next(!modifiers.shift, window, cx);
                }
            }
            "tab" if !modifiers.control && !modifiers.alt => {
                if self.find.replace && self.mode != Mode::Reader {
                    let field = if in_replacement {
                        &self.find.query
                    } else {
                        &self.find.replacement
                    };
                    field.update(cx, |field, cx| field.select_text(cx));
                    window.focus(&field.read(cx).focus_handle(cx), cx);
                }
            }
            "c" | "w" | "r" if modifiers.alt && !modifiers.control && !modifiers.shift => {
                let option = match key.key.as_str() {
                    "c" => FindOption::CaseSensitive,
                    "w" => FindOption::WholeWord,
                    _ => FindOption::Regex,
                };
                self.toggle_option(option, window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    /// The bar, floating at the top right of the pane that shows it.
    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.find.open || self.showing_welcome() {
            return None;
        }
        let theme = self.palette();
        let i18n = I18n::get(cx);
        let editor = self.active().editor.read(cx);
        let total = editor.search_matches().len();
        let current = editor.current_match();
        let replace = self.find.replace && self.mode != Mode::Reader;
        let status = if self.find.invalid {
            Some((i18n.text(Message::InvalidRegex), theme.danger))
        } else if self.find.pattern.is_empty() {
            None
        } else if total == 0 {
            Some((i18n.text(Message::NoMatches), theme.danger))
        } else if let Some(index) = current {
            let args = FluentArgs::from_iter([("current", index + 1), ("total", total)]);
            Some((
                i18n.format(Message::MatchPosition, Some(&args)),
                theme.muted,
            ))
        } else {
            let args = FluentArgs::from_iter([("total", total)]);
            Some((i18n.format(Message::MatchCount, Some(&args)), theme.muted))
        };
        let options = self.find.options;
        let option = |icon: Icon, id, label, shortcut, selected, option, cx: &mut Context<Self>| {
            icon.bar_button(id, (i18n.text(label), shortcut), false, selected, theme)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.toggle_option(option, window, cx)),
                )
        };
        let command = |icon: Icon,
                       id,
                       label: gpui::SharedString,
                       shortcut,
                       enabled,
                       cx: &mut Context<Self>,
                       run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            icon.bar_button_with_enabled(id, (label, shortcut), false, false, theme, enabled)
                .when(enabled, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
                })
        };
        // Reader cannot replace, so its bar has no chevron for the replacement row.
        let toggle = (self.mode != Mode::Reader).then(|| {
            Icon::from_open(replace)
                .bar_button(
                    "find-toggle-replace",
                    (i18n.text(Message::ToggleReplace), "Ctrl+H"),
                    false,
                    false,
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| this.toggle_replace(window, cx)))
        });
        let find_row = div()
            .flex()
            .items_center()
            .h(BAR_HEIGHT)
            // Without the chevron, the field keeps the same margin on its left as above it.
            .when(toggle.is_none(), |row| {
                row.pl((BAR_HEIGHT - FIELD_HEIGHT) / 2.)
            })
            .children(toggle)
            .child(field(
                &self.find.query,
                i18n.text(Message::FindPlaceholder),
                self.find.pattern.is_empty(),
                self.find.invalid,
                theme,
                cx,
            ))
            .child(option(
                Icon::CaseSensitive,
                "find-match-case",
                Message::MatchCase,
                "Alt+C",
                options.case_sensitive,
                FindOption::CaseSensitive,
                cx,
            ))
            .child(option(
                Icon::WholeWord,
                "find-whole-word",
                Message::WholeWord,
                "Alt+W",
                options.whole_word,
                FindOption::WholeWord,
                cx,
            ))
            .child(option(
                Icon::Regex,
                "find-regex",
                Message::UseRegex,
                "Alt+R",
                options.regex,
                FindOption::Regex,
                cx,
            ))
            .child(bar_separator(theme))
            // The counter takes only the width of its text, leaving the rest to the field.
            .when_some(status, |row, (text, color)| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .px_1()
                        .text_xs()
                        .whitespace_nowrap()
                        .font_features(crate::theme::tabular_figures())
                        .text_color(rgb(color))
                        .child(text),
                )
            })
            .child({
                let step = |icon: Icon, id, label, shortcut, forward, cx: &mut Context<Self>| {
                    icon.half_bar_button(id, (label, shortcut), theme, total > 0)
                        .when(total > 0, |button| {
                            button.on_click(cx.listener(move |this, _, window, cx| {
                                this.find_next(forward, window, cx)
                            }))
                        })
                };
                stepper(
                    step(
                        Icon::ChevronUp,
                        "find-previous",
                        i18n.text(Message::PreviousMatch),
                        "Shift+Enter",
                        false,
                        cx,
                    ),
                    step(
                        Icon::ChevronDown,
                        "find-next",
                        i18n.text(Message::NextMatch),
                        "Enter",
                        true,
                        cx,
                    ),
                )
            })
            .child(command(
                Icon::X,
                "find-close",
                i18n.text(Message::CloseFind),
                "Escape",
                true,
                cx,
                Self::close_find,
            ));
        let replace_row = replace.then(|| {
            div()
                .flex()
                .items_center()
                .h(BAR_HEIGHT)
                .child(div().w(BAR_HEIGHT).flex_shrink_0())
                .child(field(
                    &self.find.replacement,
                    i18n.text(Message::ReplacePlaceholder),
                    self.find.replacement.read(cx).document().rope().len_bytes() == 0,
                    false,
                    theme,
                    cx,
                ))
                .child(command(
                    Icon::Replace,
                    "find-replace",
                    i18n.text(Message::ReplaceOne),
                    "Enter",
                    total > 0,
                    cx,
                    Self::replace_one,
                ))
                .child(command(
                    Icon::ReplaceAll,
                    "find-replace-all",
                    i18n.text(Message::ReplaceAll),
                    "Ctrl+Alt+Enter",
                    total > 0,
                    cx,
                    Self::replace_all,
                ))
        });
        let weak = cx.weak_entity();
        Some(
            div()
                .id("find-bar")
                .absolute()
                .top(rems(0.375))
                .right(TRACK_WIDTH + rems(0.25))
                .w(rems(29.))
                .max_w(gpui::relative(0.92))
                .flex()
                .flex_col()
                // The bar clips the outer commands to its rounded corners.
                .rounded_md()
                .border(RULE_WIDTH)
                .border_color(rgb(theme.border))
                .bg(rgb(theme.surface))
                .shadow_md()
                .overflow_hidden()
                .occlude()
                .cursor_default()
                .font_family(crate::theme::INTERFACE_FONT)
                .text_color(rgb(theme.foreground))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(Self::find_key))
                .child(find_row)
                .children(replace_row)
                .when(self.find.reveal.is_some(), |bar| {
                    bar.child(
                        canvas(
                            |_, _, _| (),
                            move |_, (), _, cx| {
                                let weak = weak.clone();
                                cx.defer(move |cx| {
                                    let _ = weak
                                        .update(cx, |workspace, cx| workspace.finish_reveal(cx));
                                });
                            },
                        )
                        .absolute()
                        .size(RULE_WIDTH),
                    )
                })
                .into_any_element(),
        )
    }
}

/// A text field of the bar, with its placeholder while it is empty.
fn field(
    editor: &Entity<SourceEditor>,
    placeholder: gpui::SharedString,
    empty: bool,
    invalid: bool,
    theme: Palette,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let focus = editor.read(cx).focus_handle(cx);
    let border = if invalid { theme.danger } else { theme.border };
    div()
        .relative()
        .flex_1()
        .min_w(rems(6.))
        .h(FIELD_HEIGHT)
        .mx_1()
        .rounded_sm()
        .border(RULE_WIDTH)
        .border_color(rgb(border))
        .bg(rgb(theme.background))
        .overflow_hidden()
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus, cx)
        })
        .child(editor.clone())
        .when(empty, |field| {
            field.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .px(rems(0.375))
                    .text_size(rems(0.875))
                    .text_color(rgb(theme.muted))
                    .child(placeholder),
            )
        })
}

impl Icon {
    /// The chevron of a section that opens below it.
    fn from_open(open: bool) -> Self {
        if open {
            Self::ChevronDown
        } else {
            Self::ChevronRight
        }
    }
}
