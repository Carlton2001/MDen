use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, PromptButton,
    PromptLevel, PromptResponse, Role, SharedString, Window, div, prelude::*, rems, rgb, rgba,
};

use crate::{
    dimensions::RULE_WIDTH,
    icons::Icon,
    theme::{INTERFACE_FONT, Palette},
};

use super::frame::WindowFrame;

pub(super) fn show(
    theme: Palette,
    title: &str,
    detail: Option<&str>,
    buttons: &[PromptButton],
    window: &mut Window,
    cx: &mut App,
) -> impl Future<Output = Option<usize>> + use<> {
    cx.set_prompt_builder(move |_, title, detail, buttons, handle, window, cx| {
        let view = cx.new(|cx| ClosePrompt {
            title: title.to_owned().into(),
            detail: detail.map(|detail| detail.to_owned().into()),
            buttons: buttons
                .iter()
                .map(|button| (button.clone(), cx.focus_handle()))
                .collect(),
            theme,
        });
        handle.with_view(view, window, cx)
    });
    let answer = window.prompt(PromptLevel::Warning, title, detail, buttons, cx);
    cx.reset_prompt_builder();
    async move { answer.await.ok() }
}

struct ClosePrompt {
    title: SharedString,
    detail: Option<SharedString>,
    buttons: Vec<(PromptButton, FocusHandle)>,
    theme: Palette,
}

impl EventEmitter<PromptResponse> for ClosePrompt {}

impl Focusable for ClosePrompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.buttons[self.cancel_index()].1.clone()
    }
}

impl ClosePrompt {
    fn cancel_index(&self) -> usize {
        self.buttons
            .iter()
            .position(|(button, _)| button.is_cancel())
            .expect("close confirmations have a cancel button")
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(PromptResponse(self.cancel_index())),
            "tab" => {
                let current = self
                    .buttons
                    .iter()
                    .position(|(_, focus)| focus.is_focused(window))
                    .unwrap_or_else(|| self.cancel_index());
                let count = self.buttons.len();
                let step = if event.keystroke.modifiers.shift {
                    count - 1
                } else {
                    1
                };
                window.focus(&self.buttons[(current + step) % count].1, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
    }
}

impl Render for ClosePrompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let overlay = div()
            .occlude()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(rgba(0x00000070))
            .font_family(INTERFACE_FONT)
            .text_color(rgb(theme.foreground))
            .child(
                div()
                    .id("close-prompt")
                    .role(Role::AlertDialog)
                    .aria_label(self.title.clone())
                    .on_key_down(cx.listener(Self::key_down))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .w_full()
                    .max_w(rems(29.))
                    .max_h_full()
                    .overflow_y_scroll()
                    .rounded_lg()
                    .border(RULE_WIDTH)
                    .border_color(rgb(theme.border))
                    .shadow_lg()
                    .bg(rgb(theme.surface))
                    .p_5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .size(rems(2.25))
                                    .rounded_md()
                                    .bg(rgb(theme.raised))
                                    .child(Icon::FileText.sized(theme.danger, rems(1.125))),
                            )
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.title.clone()),
                            ),
                    )
                    .children(
                        self.detail.clone().map(|detail| {
                            div().text_sm().text_color(rgb(theme.muted)).child(detail)
                        }),
                    )
                    .child(
                        div().flex().flex_wrap().justify_end().gap_2().children(
                            self.buttons
                                .iter()
                                .enumerate()
                                .map(|(index, (button, focus))| {
                                    let color = match button {
                                        PromptButton::Cancel(_) => theme.foreground,
                                        PromptButton::Ok(_) => theme.accent,
                                        PromptButton::Other(_) => theme.danger,
                                    };
                                    div()
                                        .id(index)
                                        .role(Role::Button)
                                        .track_focus(focus)
                                        .rounded_md()
                                        .border(RULE_WIDTH)
                                        .border_color(rgb(theme.border))
                                        .px_3()
                                        .py_2()
                                        .text_sm()
                                        .text_color(rgb(color))
                                        .hover(move |style| style.bg(rgb(theme.raised)))
                                        .focus(move |style| style.border_color(rgb(theme.accent)))
                                        .child(button.label().clone())
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(PromptResponse(index));
                                        }))
                                }),
                        ),
                    ),
            );
        WindowFrame::new(window).constrain_overlay(overlay)
    }
}
