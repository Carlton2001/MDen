use std::{io, path::PathBuf, sync::Arc};

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, ObjectFit, PromptButton,
    PromptLevel, PromptResponse, RenderImage, Role, ScrollStrategy, Task, UniformListScrollHandle,
    Window, div, img, prelude::*, rems, rgb, uniform_list,
};
use mden_export::{Format, Pdf, PdfSource, PdfStyle};

use super::Workspace;
use crate::{
    i18n::{I18n, Message},
    icons::{Icon, attach_tooltip},
    scrollbar::{Axis, ScrollTarget, TRACK_WIDTH, scrollbar},
    theme::{INTERFACE_FONT, Palette},
    workspace::frame::WindowFrame,
};

impl Workspace {
    pub(super) fn preview_pdf(
        &mut self,
        source: Option<PathBuf>,
        task: Task<PdfSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dialog_open = true;
        let theme = self.palette();
        let preview = cx.new(|cx| Preview::new(theme, self.pdf_style.clone(), task, cx));
        let view = preview.clone();
        cx.set_prompt_builder(move |_, _, _, _, handle, window, cx| {
            handle.with_view(view.clone(), window, cx)
        });
        let i18n = I18n::get(cx);
        let answer = window.prompt(
            PromptLevel::Info,
            &i18n.text(Message::PdfPreview),
            None,
            &[
                PromptButton::cancel(i18n.text(Message::Cancel)),
                PromptButton::ok(i18n.text(Message::ExportPdf)),
            ],
            cx,
        );
        cx.reset_prompt_builder();
        cx.spawn_in(window, async move |weak, cx| {
            let answer = answer.await;
            let _ = cx.update(|window, cx| {
                let (style, pdf, error) = preview.update(cx, |view, _| {
                    (view.style.clone(), view.pdf.take(), view.error.take())
                });
                weak.update(cx, |workspace, cx| {
                    workspace.pdf_style = style;
                    workspace.finish_dialog(cx);
                    if let Some(error) = error {
                        workspace.show_error(Message::ExportFailed, error, cx);
                    } else if let (Ok(1), Some(pdf)) = (answer, pdf) {
                        workspace.save_export(
                            Format::Pdf,
                            source,
                            move |path| pdf.write(path),
                            window,
                            cx,
                        );
                    }
                })
            });
        })
        .detach();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FontField {
    Text,
    Code,
}

struct FontMenu {
    field: FontField,
    names: &'static [String],
    highlighted: usize,
    scroll: UniformListScrollHandle,
}

struct Preview {
    theme: Palette,
    focus: FocusHandle,
    source: Option<Arc<PdfSource>>,
    style: PdfStyle,
    menu: Option<FontMenu>,
    compiling: Option<Task<()>>,
    pdf: Option<Arc<Pdf>>,
    error: Option<io::Error>,
    index: usize,
    image: Option<Arc<RenderImage>>,
    rendering: Option<Task<()>>,
}

impl EventEmitter<PromptResponse> for Preview {}
impl Focusable for Preview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Preview {
    fn new(theme: Palette, style: PdfStyle, task: Task<PdfSource>, cx: &mut Context<Self>) -> Self {
        cx.on_release(|view, cx| view.clear_image(cx)).detach();
        cx.spawn(async move |weak, cx| {
            let source = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.source = Some(Arc::new(source));
                view.recompile(cx);
            });
        })
        .detach();
        Self {
            theme,
            focus: cx.focus_handle(),
            source: None,
            style,
            menu: None,
            compiling: None,
            pdf: None,
            error: None,
            index: 0,
            image: None,
            rendering: None,
        }
    }

    fn recompile(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(source) = self.source.clone() else {
            return;
        };
        // Drop the previous renderer and PDF so a pending export can never
        // use the layout for the old controls.
        self.rendering = None;
        self.pdf = None;
        self.clear_image(cx);
        let style = self.style.clone();
        let task = cx
            .background_executor()
            .spawn(async move { source.compile(style) });
        self.compiling = Some(cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| match result {
                Ok(pdf) => {
                    let index = view.index.min(pdf.page_count().saturating_sub(1));
                    view.pdf = Some(Arc::new(pdf));
                    view.load(index, cx);
                }
                Err(error) => {
                    view.error = Some(error);
                    cx.emit(PromptResponse(0));
                }
            });
        }));
    }

    fn clear_image(&mut self, cx: &mut App) {
        if let Some(image) = self.image.take() {
            cx.defer(move |cx| cx.drop_image(image, None));
        }
    }

    fn load(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(pdf) = self.pdf.clone().filter(|pdf| index < pdf.page_count()) else {
            return;
        };
        self.index = index;
        self.clear_image(cx);
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let mut pixels = pdf.page(index)?;
            // GPUI textures use BGRA.
            for pixel in pixels.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
        });
        self.rendering = Some(cx.spawn(async move |weak, cx| {
            let image = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.image = image;
                if view.image.is_none() {
                    view.error = Some(io::Error::other("Typst: invalid page"));
                    cx.emit(PromptResponse(0));
                }
                cx.notify();
            });
        }));
    }

    fn toggle_fonts(&mut self, field: FontField, cx: &mut Context<Self>) {
        let Some(source) = &self.source else { return };
        if self.menu.take().is_some_and(|menu| menu.field == field) {
            cx.notify();
            return;
        }
        let (names, current) = match field {
            FontField::Text => (source.text_fonts(), &self.style.text),
            FontField::Code => (source.code_fonts(), &self.style.code),
        };
        let highlighted = names.iter().position(|name| name == current).unwrap_or(0);
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item(highlighted, ScrollStrategy::Center);
        self.menu = Some(FontMenu {
            field,
            names,
            highlighted,
            scroll,
        });
        cx.notify();
    }

    fn choose_font(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        let current = match menu.field {
            FontField::Text => &mut self.style.text,
            FontField::Code => &mut self.style.code,
        };
        if let Some(name) = menu.names.get(index).filter(|name| *name != current) {
            current.clone_from(name);
            self.recompile(cx);
        }
        cx.notify();
    }

    fn font_list(&self, menu: &FontMenu, cx: &Context<Self>) -> impl IntoElement + use<> {
        let names = menu.names;
        let highlighted = menu.highlighted;
        let selected = match menu.field {
            FontField::Text => self.style.text.clone(),
            FontField::Code => self.style.code.clone(),
        };
        let theme = self.theme;
        let owner = cx.weak_entity();
        let list = uniform_list("pdf-fonts", names.len(), move |range, _, _| {
            range
                .map(|index| {
                    let name = &names[index];
                    let owner = owner.clone();
                    div()
                        .id(("pdf-font", index))
                        .role(Role::ListBoxOption)
                        .aria_label(name.clone())
                        .aria_selected(name == &selected)
                        .flex()
                        .items_center()
                        .h(rems(2.))
                        .px_2()
                        .rounded_md()
                        .when(index == highlighted, |row| row.bg(rgb(theme.raised)))
                        .hover(move |row| row.bg(rgb(theme.raised)))
                        .child(div().flex_1().truncate().child(name.clone()))
                        .when(name == &selected, |row| {
                            row.child(Icon::Check.sized(theme.accent, rems(0.875)))
                        })
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |view, cx| view.choose_font(index, cx));
                        })
                })
                .collect()
        })
        .track_scroll(&menu.scroll)
        .pr(TRACK_WIDTH)
        .size_full();
        div()
            .absolute()
            .top_0()
            .occlude()
            .id("pdf-font-menu")
            .role(Role::ListBox)
            .w(rems(20.))
            .max_w_full()
            .h(rems(2. * names.len().min(9) as f32 + 0.625))
            .max_h_full()
            .bg(rgb(theme.surface))
            .border_1()
            .border_color(rgb(theme.border))
            .rounded_md()
            .shadow_lg()
            .text_sm()
            .p_1()
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .child(list)
                    .child(scrollbar(
                        "pdf-font-scroll",
                        Axis::Vertical,
                        ScrollTarget::Handle(menu.scroll.0.borrow().base_handle.clone()),
                        theme,
                    )),
            )
    }

    fn activate(&mut self, action: Message, cx: &mut Context<Self>) {
        match action {
            Message::PdfTextFont => self.toggle_fonts(FontField::Text, cx),
            Message::PdfCodeFont => self.toggle_fonts(FontField::Code, cx),
            Message::PdfSmaller if self.style.size > PdfStyle::MIN_SIZE => {
                self.style.size -= 1;
                self.recompile(cx);
            }
            Message::PdfLarger if self.style.size < PdfStyle::MAX_SIZE => {
                self.style.size += 1;
                self.recompile(cx);
            }
            Message::Cancel => cx.emit(PromptResponse(0)),
            Message::ExportPdf if self.image.is_some() => cx.emit(PromptResponse(1)),
            Message::PdfPrevious if self.index > 0 => self.load(self.index - 1, cx),
            Message::PdfNext => self.load(self.index + 1, cx),
            _ => {}
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        }
        let key = event.keystroke.key.as_str();
        if let Some(menu) = &mut self.menu {
            let index = menu.highlighted;
            match key {
                "escape" => self.menu = None,
                "enter" | "space" => self.choose_font(index, cx),
                "t" => self.toggle_fonts(FontField::Text, cx),
                "c" => self.toggle_fonts(FontField::Code, cx),
                _ => {
                    let last = menu.names.len().saturating_sub(1);
                    menu.highlighted = match key {
                        "up" => index.saturating_sub(1),
                        "down" => (index + 1).min(last),
                        "home" => 0,
                        "end" => last,
                        "pageup" => index.saturating_sub(8),
                        "pagedown" => (index + 8).min(last),
                        _ => return,
                    };
                    menu.scroll
                        .scroll_to_item(menu.highlighted, ScrollStrategy::Nearest);
                }
            }
            cx.notify();
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        let action = match key {
            "t" => Message::PdfTextFont,
            "c" => Message::PdfCodeFont,
            "-" => Message::PdfSmaller,
            "+" | "=" => Message::PdfLarger,
            "escape" => Message::Cancel,
            "enter" => Message::ExportPdf,
            "left" | "pageup" => Message::PdfPrevious,
            "right" | "pagedown" => Message::PdfNext,
            _ => return,
        };
        self.activate(action, cx);
        cx.stop_propagation();
        window.prevent_default();
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let i18n = I18n::get(cx);
        let count = self.pdf.as_ref().map_or(0, |pdf| pdf.page_count());
        let button = |id: &'static str, action, enabled: bool| {
            div()
                .id(id)
                .role(Role::Button)
                .px_3()
                .py_2()
                .rounded_md()
                .text_color(rgb(if !enabled {
                    theme.muted
                } else if action == Message::ExportPdf {
                    theme.accent
                } else {
                    theme.foreground
                }))
                .child(i18n.text(action))
                .when(enabled, |button| {
                    button
                        .hover(move |style| style.bg(rgb(theme.raised)))
                        .on_click(cx.listener(move |view, _, _, cx| view.activate(action, cx)))
                })
        };
        let setting = |id: &'static str, action, value: &'static str, shortcut, enabled: bool| {
            let label = i18n.text(action);
            let control = div()
                .id(id)
                .role(Role::Button)
                .aria_label(label.clone())
                .aria_value(value)
                .px_2()
                .py_1()
                .rounded_md()
                .bg(rgb(theme.surface))
                .text_color(rgb(if enabled {
                    theme.foreground
                } else {
                    theme.muted
                }))
                .child(value)
                .when(enabled, |row| {
                    row.hover(move |style| style.bg(rgb(theme.raised)))
                        .on_click(cx.listener(move |view, _, _, cx| view.activate(action, cx)))
                });
            attach_tooltip(control, (label, shortcut), theme)
        };
        let font = |field, id: &'static str, action, name: &str, shortcut| {
            let open = self.menu.as_ref().is_some_and(|m| m.field == field);
            let label = i18n.text(action);
            let control = div()
                .id(id)
                .role(Role::ComboBox)
                .aria_label(label.clone())
                .aria_value(name.to_owned())
                .aria_expanded(open)
                .flex()
                .items_center()
                .gap_2()
                .w(rems(11.))
                .px_2()
                .py_1()
                .rounded_md()
                .bg(rgb(if open { theme.raised } else { theme.surface }))
                .hover(move |row| row.bg(rgb(theme.raised)))
                .child(div().flex_1().truncate().child(name.to_owned()))
                .child(Icon::ChevronDown.sized(theme.muted, rems(0.875)))
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.activate(action, cx);
                }));
            attach_tooltip(control, (label, shortcut), theme)
        };
        let group = || div().flex().items_center().gap_2();
        let typography = group()
            .flex_wrap()
            .justify_center()
            .text_sm()
            .child(group().child(i18n.text(Message::PdfText)).child(font(
                FontField::Text,
                "text-font",
                Message::PdfTextFont,
                &self.style.text,
                "T",
            )))
            .child(group().child(i18n.text(Message::PdfCode)).child(font(
                FontField::Code,
                "code-font",
                Message::PdfCodeFont,
                &self.style.code,
                "C",
            )))
            .child(
                group()
                    .child(setting(
                        "smaller",
                        Message::PdfSmaller,
                        "A−",
                        "−",
                        self.style.size > PdfStyle::MIN_SIZE,
                    ))
                    .child(format!("{} pt", self.style.size))
                    .child(setting(
                        "larger",
                        Message::PdfLarger,
                        "A+",
                        "+",
                        self.style.size < PdfStyle::MAX_SIZE,
                    )),
            );
        let page = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .when_some(self.image.clone(), |page, image| {
                page.child(img(image).size_full().object_fit(ObjectFit::Contain))
            })
            .when(self.image.is_none(), |page| {
                page.child(i18n.text(Message::PdfLoading))
            })
            .when_some(self.menu.as_ref(), |page, menu| {
                page.child(self.font_list(menu, cx))
            });
        let overlay = div()
            .id("pdf-preview")
            .on_click(cx.listener(|view, _, _, cx| {
                if view.menu.take().is_some() {
                    cx.notify();
                }
            }))
            .occlude()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .p_3()
            .font_family(INTERFACE_FONT)
            .bg(rgb(theme.background))
            .text_color(rgb(theme.foreground))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(i18n.text(Message::PdfPreview))
            .child(typography)
            .child(page)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .text_sm()
                    .child(button("previous", Message::PdfPrevious, self.index > 0))
                    .when(count > 0, |bar| {
                        bar.child(format!("{} / {count}", self.index + 1))
                    })
                    .child(button("next", Message::PdfNext, self.index + 1 < count))
                    .child(button("cancel", Message::Cancel, true))
                    .child(button("export", Message::ExportPdf, self.image.is_some())),
            );
        WindowFrame::new(window).constrain_overlay(div().size_full().child(overlay))
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc, time::Duration};

    use gpui::{Keystroke, WindowOptions};
    use mden_core::Document;

    use super::*;
    use crate::{IconAssets, Themes};

    #[test]
    #[ignore = "requires a native display server"]
    fn pdf_preview_navigates_and_cancels_from_mden_menu() -> Result<(), Box<dyn std::error::Error>>
    {
        let themes = Themes::load()?;
        let previous = Keystroke::parse("shift-tab")?;
        let enter = Keystroke::parse("enter")?;
        let right = Keystroke::parse("right")?;
        let text = Keystroke::parse("t")?;
        let code = Keystroke::parse("c")?;
        let larger = Keystroke::parse("=")?;
        let down = Keystroke::parse("down")?;
        let confirm = enter.clone();
        let escape = Keystroke::parse("escape")?;
        let outcome = Rc::new(RefCell::new(Err("preview did not open".to_string())));
        let finished = outcome.clone();
        gpui_platform::application()
            .with_assets(IconAssets)
            .run(move |cx| {
                let preview = Rc::new(RefCell::new(None));
                let observed = preview.clone();
                cx.observe_new::<Preview>(move |_, _, cx| {
                    *observed.borrow_mut() = Some(cx.weak_entity());
                })
                .detach();
                let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
                    let draft = Document::new("One\n\n<!-- pagebreak -->\n\nTwo", None);
                    cx.new(move |cx| Workspace::new(Some(draft), None, themes, None, window, cx))
                }) else {
                    cx.quit();
                    return;
                };
                let _ = handle.update(cx, move |workspace, window, cx| {
                    workspace.open_settings(window, cx);
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, cx| {
                            for key in [previous.clone(), previous, enter] {
                                window.dispatch_keystroke(key, cx);
                            }
                        });
                    });
                    let root = cx.entity();
                    window
                        .spawn(cx, async move |cx| {
                            let result =
                                async {
                                    for (index, key) in [
                                        (0, right),
                                        (1, text),
                                        (1, down.clone()),
                                        (1, confirm.clone()),
                                        (1, code),
                                        (1, down),
                                        (1, confirm),
                                        (1, larger),
                                        (1, escape),
                                    ] {
                                        let mut ready = false;
                                        for _ in 0..100 {
                                            cx.background_executor()
                                                .timer(Duration::from_millis(25))
                                                .await;
                                            ready = cx
                                                .update(|window, cx| {
                                                    window.has_active_prompt()
                                                        && preview
                                                            .borrow()
                                                            .as_ref()
                                                            .and_then(|weak| weak.upgrade())
                                                            .is_some_and(|entity| {
                                                                let view = entity.read(cx);
                                                                view.index == index
                                                                    && view.image.is_some()
                                                            })
                                                })
                                                .map_err(|error| error.to_string())?;
                                            if ready {
                                                break;
                                            }
                                        }
                                        if !ready {
                                            return Err(format!("page {index} did not render"));
                                        }
                                        cx.update(|window, cx| window.dispatch_keystroke(key, cx))
                                            .map_err(|error| error.to_string())?;
                                    }
                                    cx.background_executor()
                                        .timer(Duration::from_millis(50))
                                        .await;
                                    cx.update(|window, cx| {
                                        let source = PdfSource::new(&Document::new("", None));
                                        let first = |fonts: &[String]| {
                                            fonts.get(1).unwrap_or(&fonts[0]).clone()
                                        };
                                        (!window.has_active_prompt()
                                            && !root.read(cx).dialog_open
                                            && !root.read(cx).settings_open
                                            && root.read(cx).pdf_style
                                                == PdfStyle {
                                                    text: first(source.text_fonts()),
                                                    code: first(source.code_fonts()),
                                                    size: 12,
                                                })
                                        .then_some(())
                                        .ok_or_else(|| {
                                            "preview did not close with the selected fonts and size"
                                                .to_string()
                                        })
                                    })
                                    .map_err(|error| error.to_string())?
                                }
                                .await;
                            let _ = cx.update(|_, cx| {
                                *finished.borrow_mut() = result;
                                cx.quit();
                            });
                        })
                        .detach();
                });
            });
        outcome.replace(Ok(())).map_err(Into::into)
    }
}
