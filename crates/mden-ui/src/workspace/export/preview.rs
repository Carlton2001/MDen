use std::{collections::HashMap, io, path::PathBuf, sync::Arc};

use gpui::{
    App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, ObjectFit,
    PromptButton, PromptLevel, PromptResponse, RenderImage, Role, ScrollStrategy, Stateful, Task,
    UniformListScrollHandle, Window, anchored, div, img, point, prelude::*, px, relative, rems,
    rgb, rgba, uniform_list,
};
use mden_core::{Document, DocumentId};
use mden_export::{Format, Pdf, PdfBreak, PdfSource, PdfStyle};

use super::Workspace;
use crate::{
    i18n::{I18n, Message},
    icons::{Icon, attach_tooltip},
    scrollbar::{Axis, ScrollTarget, TRACK_WIDTH, scrollbar},
    source::SourceEditor,
    theme::{INTERFACE_FONT, Palette},
    workspace::frame::WindowFrame,
};

impl Workspace {
    pub(super) fn preview_pdf(
        &mut self,
        source: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dialog_open = true;
        let theme = self.palette();
        let editor = self.active().editor.clone();
        let preview = cx.new(|cx| Preview::new(theme, self.pdf_style.clone(), editor, cx));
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum BreakAction {
    Cut(usize),
    Join(usize),
    Undo,
}

struct Preview {
    theme: Palette,
    focus: FocusHandle,
    editor: Entity<SourceEditor>,
    snapshot: (DocumentId, u64),
    selected: Option<usize>,
    pointer: Option<BreakAction>,
    pages: UniformListScrollHandle,
    thumbnails: HashMap<usize, Arc<RenderImage>>,
    pending: HashMap<usize, Task<()>>,
    undo_pages: Vec<usize>,
    source: Option<Arc<PdfSource>>,
    style: PdfStyle,
    menu: Option<FontMenu>,
    preparing: Option<Task<()>>,
    /// Whether a layout is being compiled, and whether the style changed since it started.
    compiling: bool,
    outdated: bool,
    pdf: Option<Arc<Pdf>>,
    error: Option<io::Error>,
    index: usize,
    image: Option<Arc<RenderImage>>,
    content_bottom: f32,
    rendering: Option<Task<()>>,
}

impl EventEmitter<PromptResponse> for Preview {}
impl Focusable for Preview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Preview {
    fn new(
        theme: Palette,
        style: PdfStyle,
        editor: Entity<SourceEditor>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|view, cx| {
            view.clear_layout(cx);
            // Otherwise the compilation frees the memory when it ends.
            if !view.compiling {
                cx.background_executor()
                    .spawn(async { mden_export::release_memory() })
                    .detach();
            }
        })
        .detach();
        let document = editor.read(cx).document();
        let mut view = Self {
            snapshot: (document.id(), document.revision()),
            editor,
            selected: None,
            pointer: None,
            pages: UniformListScrollHandle::new(),
            thumbnails: HashMap::new(),
            pending: HashMap::new(),
            undo_pages: Vec::new(),
            theme,
            focus: cx.focus_handle(),
            source: None,
            style,
            menu: None,
            preparing: None,
            compiling: false,
            outdated: false,
            pdf: None,
            error: None,
            index: 0,
            image: None,
            content_bottom: 0.,
            rendering: None,
        };
        view.refresh_source(cx);
        view
    }

    fn refresh_source(&mut self, cx: &mut Context<Self>) {
        let document = self.editor.read(cx).document();
        self.snapshot = (document.id(), document.revision());
        let path = document.path().map(ToOwned::to_owned);
        let text = document.rope().clone();
        self.source = None;
        self.clear_layout(cx);
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { PdfSource::new(&Document::new(&text.to_string(), path)) });
        self.preparing = Some(cx.spawn(async move |weak, cx| {
            let source = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.source = Some(Arc::new(source));
                view.recompile(cx);
            });
        }));
    }

    fn positions(&self) -> &[PdfBreak] {
        self.pdf
            .as_ref()
            .map_or(&[], |pdf| pdf.break_positions(self.index))
    }

    fn edit_break(&mut self, action: BreakAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.image.is_none() || self.menu.is_some() {
            return;
        }
        let document = self.editor.read(cx).document();
        if self.snapshot != (document.id(), document.revision()) {
            self.error = Some(io::Error::other(
                I18n::get(cx).text(Message::PdfChanged).to_string(),
            ));
            cx.emit(PromptResponse(0));
            return;
        }
        let page = match action {
            BreakAction::Undo => {
                let Some(page) = self.undo_pages.pop() else {
                    return;
                };
                self.editor
                    .update(cx, |editor, cx| editor.step_history(false, window, cx));
                page
            }
            BreakAction::Cut(i) => {
                let Some(&target) = self.positions().get(i) else {
                    return;
                };
                self.editor.update(cx, |editor, cx| {
                    editor.insert_page_break(target.byte, window, cx)
                });
                self.index + 1
            }
            BreakAction::Join(page) => {
                let Some(block) = self
                    .pdf
                    .as_ref()
                    .and_then(|pdf| pdf.manual_break_before(page))
                else {
                    return;
                };
                self.editor
                    .update(cx, |editor, cx| editor.remove_page_break(block, window, cx));
                page.saturating_sub(1)
            }
        };
        if self.editor.read(cx).document().revision() == self.snapshot.1 {
            return;
        }
        if action != BreakAction::Undo {
            self.undo_pages.push(self.index);
        }
        self.index = page;
        self.refresh_source(cx);
    }

    fn recompile(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(source) = self.source.clone() else {
            return;
        };
        // Drop the previous renderer and PDF so a pending export can never
        // use the layout for the old controls.
        self.clear_layout(cx);
        // A compilation cannot be interrupted: run one at a time, and skip the styles in between.
        self.outdated = self.compiling;
        if self.compiling {
            return;
        }
        self.compiling = true;
        let style = self.style.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |weak, cx| {
            let result = executor.spawn(async move { source.compile(style) }).await;
            let updated = weak.update(cx, |view, cx| {
                view.compiling = false;
                if view.outdated {
                    view.recompile(cx);
                    return;
                }
                match result {
                    Ok(pdf) => {
                        let index = view.index.min(pdf.page_count().saturating_sub(1));
                        view.pdf = Some(Arc::new(pdf));
                        view.load(index, cx);
                    }
                    Err(error) => {
                        view.error = Some(error);
                        cx.emit(PromptResponse(0));
                    }
                }
            });
            if updated.is_err() {
                executor
                    .spawn(async { mden_export::release_memory() })
                    .await;
            }
        })
        .detach();
    }

    fn clear_layout(&mut self, cx: &mut App) {
        self.rendering = None;
        self.pdf = None;
        self.pending.clear();
        for (_, image) in self.thumbnails.drain() {
            cx.defer(move |cx| cx.drop_image(image, None));
        }
        self.clear_image(cx);
    }

    fn clear_image(&mut self, cx: &mut App) {
        self.pointer = None;
        self.selected = None;
        if let Some(image) = self.image.take() {
            cx.defer(move |cx| cx.drop_image(image, None));
        }
    }

    fn load(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(pdf) = self.pdf.clone().filter(|pdf| index < pdf.page_count()) else {
            return;
        };
        self.pages.scroll_to_item(index, ScrollStrategy::Nearest);
        self.index = index;
        self.clear_image(cx);
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let mut pixels = pdf.page(index)?;
            // Exclude the blank tail below the last block from hit testing.
            let bottom = pixels
                .rows()
                .rev()
                .position(|mut row| row.any(|pixel| pixel.0[..3] != [255; 3]))
                .map_or(0., |blank| 1. - blank as f32 / pixels.height() as f32);
            // GPUI textures use BGRA.
            for pixel in pixels.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Some((
                Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
                bottom,
            ))
        });
        self.rendering = Some(cx.spawn(async move |weak, cx| {
            let image = task.await;
            let _ = weak.update(cx, |view, cx| {
                if let Some((image, bottom)) = image {
                    view.image = Some(image);
                    view.content_bottom = bottom;
                } else {
                    view.error = Some(io::Error::other("Typst: invalid page"));
                    cx.emit(PromptResponse(0));
                }
                cx.notify();
            });
        }));
    }

    fn break_target(
        target: Stateful<Div>,
        action: BreakAction,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        target
            .role(Role::Button)
            .on_mouse_move(cx.listener(move |view, _, _, cx| {
                view.pointer = Some(action);
                view.selected = None;
                cx.notify();
            }))
            .on_hover(cx.listener(move |view, hovered, _, cx| {
                if !hovered && view.pointer == Some(action) {
                    view.pointer = None;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.edit_break(action, window, cx);
            }))
    }

    fn paper(&self, image: Arc<RenderImage>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = self.theme;
        let size = image.size(0);
        let positions = self.positions();
        let ratio = size.width.0 as f32 / size.height.0 as f32;
        let paper = div()
            .relative()
            .w_full()
            .aspect_ratio(ratio)
            .child(
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
            .when(self.menu.is_none(), |paper| {
                paper.children(positions.iter().enumerate().map(|(i, target)| {
                    let top = target.top - 0.003;
                    let bottom = positions
                        .get(i + 1)
                        .map_or(self.content_bottom + 0.006, |next| next.top - 0.003);
                    let selected = self.selected == Some(i);
                    let guide = match self.pointer {
                        Some(BreakAction::Cut(index)) => index == i,
                        _ => self.selected.unwrap_or(0) == i,
                    };
                    let accent = theme.accent;
                    let block = div()
                        .id(("pdf-block", i))
                        .absolute()
                        .left_0()
                        .w_full()
                        .top(relative(top))
                        .h(relative((bottom - top).max(0.)))
                        .border_t_2()
                        .border_color(rgba(0))
                        .hover(move |row| {
                            row.border_color(rgb(accent)).bg(rgba((accent << 8) | 14))
                        })
                        .when(selected, |row| {
                            row.border_color(rgb(accent)).bg(rgba((accent << 8) | 32))
                        })
                        .when(guide, |row| {
                            row.child(
                                div()
                                    .absolute()
                                    .left_1()
                                    .top_0()
                                    .child(Icon::Scissors.sized(accent, rems(0.875))),
                            )
                        })
                        .aria_label(I18n::get(cx).text(Message::InsertPageBreak));
                    let target = Self::break_target(block, BreakAction::Cut(i), cx);
                    attach_tooltip(
                        target,
                        (I18n::get(cx).text(Message::InsertPageBreak), "B"),
                        theme,
                    )
                    .absolute()
                }))
            });

        // Constrain the width first so the overlay also fits narrow windows.
        div()
            .h_full()
            .aspect_ratio(ratio)
            .max_w_full()
            .flex()
            .items_center()
            .child(paper)
    }

    fn page_strip(&self, count: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        let theme = self.theme;
        let list = uniform_list("pdf-pages", count, move |range, _, cx| {
            owner
                .update(cx, |view, cx| {
                    // Keep nearby pages warm. The list also measures row zero separately.
                    if range.end > 1 {
                        let keep = range.start.saturating_sub(4)..range.end + 4;
                        view.thumbnails.retain(|i, image| {
                            if *i == 0 || keep.contains(i) {
                                return true;
                            }
                            let image = image.clone();
                            cx.defer(move |cx| cx.drop_image(image, None));
                            false
                        });
                        view.pending.retain(|i, _| *i == 0 || keep.contains(i));
                    }
                    range.map(|i| view.thumbnail_row(i, cx)).collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .track_scroll(&self.pages)
        .pr(TRACK_WIDTH)
        .size_full();
        div()
            .relative()
            .flex_shrink_0()
            .w(rems(9.))
            .h_full()
            .bg(rgb(theme.surface))
            .rounded_md()
            .child(list)
            .child(scrollbar(
                "pdf-pages-scroll",
                Axis::Vertical,
                ScrollTarget::Handle(self.pages.0.borrow().base_handle.clone()),
                theme,
            ))
    }

    fn thumbnail_row(&mut self, i: usize, cx: &mut Context<Self>) -> Div {
        let Some(pdf) = self.pdf.clone() else {
            return div();
        };
        let theme = self.theme;
        let join = pdf.manual_break_before(i).is_some();
        if !self.thumbnails.contains_key(&i) && !self.pending.contains_key(&i) {
            let task = cx.background_executor().spawn(async move {
                let mut pixels = pdf.thumbnail(i)?;
                for pixel in pixels.pixels_mut() {
                    pixel.0.swap(0, 2);
                }
                Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
            });
            self.pending.insert(
                i,
                cx.spawn(async move |weak, cx| {
                    if let Some(image) = task.await {
                        let _ = weak.update(cx, |view, cx| {
                            view.thumbnails.insert(i, image);
                            view.pending.remove(&i);
                            cx.notify();
                        });
                    }
                }),
            );
        }
        let gap = div()
            .h(rems(1.875))
            .w(rems(8.))
            .flex()
            .items_center()
            .justify_center()
            .map(|gap| {
                if !join {
                    return gap.into_any_element();
                }
                let label = I18n::get(cx).text(Message::PdfJoin);
                let target = gap
                    .id(("join", i))
                    .aria_label(label.clone())
                    .hover(move |gap| gap.bg(rgb(theme.raised)))
                    .child(Icon::Link.sized(theme.accent, rems(1.125)));
                attach_tooltip(
                    Self::break_target(target, BreakAction::Join(i), cx),
                    label,
                    theme,
                )
                .into_any_element()
            });
        let active = self.index == i;
        let thumb = div()
            .id(("thumbnail", i))
            .role(Role::Button)
            .aria_selected(active)
            .relative()
            .w(rems(6.5))
            .h(rems(9.2))
            .border_2()
            .border_color(rgb(if active { theme.accent } else { theme.border }))
            .hover(move |row| row.border_color(rgb(theme.accent)))
            .when_some(self.thumbnails.get(&i).cloned(), |row, image| {
                row.child(img(image).size_full().object_fit(ObjectFit::Contain))
            })
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .px_1()
                    .text_xs()
                    .bg(rgb(theme.surface))
                    .text_color(rgb(theme.foreground))
                    .child((i + 1).to_string()),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                if view.index != i && view.menu.is_none() {
                    view.load(i, cx);
                }
            }));
        div()
            .flex()
            .flex_col()
            .items_center()
            .w(rems(8.))
            .h(rems(11.25))
            .child(gap)
            .child(thumb)
    }

    fn toggle_fonts(&mut self, field: FontField, cx: &mut Context<Self>) {
        self.pointer = None;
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

    fn activate(&mut self, action: Message, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Message::InsertPageBreak => {
                if let Some(BreakAction::Cut(i)) =
                    self.selected.map(BreakAction::Cut).or(self.pointer)
                {
                    self.edit_break(BreakAction::Cut(i), window, cx);
                }
            }
            Message::PdfJoin => self.edit_break(BreakAction::Join(self.index), window, cx),
            Message::PdfUndoBreak => self.edit_break(BreakAction::Undo, window, cx),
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
        if (modifiers.control || modifiers.platform)
            && !modifiers.alt
            && !modifiers.shift
            && event.keystroke.key == "z"
            && self.menu.is_none()
        {
            self.edit_break(BreakAction::Undo, window, cx);
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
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
        if matches!(key, "up" | "down") && self.image.is_some() && !self.positions().is_empty() {
            self.pointer = None;
            let last = self.positions().len() - 1;
            self.selected = Some(if key == "down" {
                self.selected.map_or(0, |i| (i + 1).min(last))
            } else {
                self.selected.map_or(last, |i| i.saturating_sub(1))
            });
            cx.notify();
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        let action = match key {
            "b" => Message::InsertPageBreak,
            "delete" => Message::PdfJoin,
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
        self.activate(action, window, cx);
        cx.stop_propagation();
        window.prevent_default();
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let i18n = I18n::get(cx);
        let count = self.pdf.as_ref().map_or(0, |pdf| pdf.page_count());
        let button =
            |id: &'static str, action, enabled: bool| {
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
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.activate(action, window, cx)
                            }))
                    })
            };
        let setting = |id: &'static str, action, value: &'static str, shortcut, enabled: bool| {
            let label = i18n.text(action);
            let control =
                div()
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
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.activate(action, window, cx)
                            }))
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
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.activate(action, window, cx);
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
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .when_some(self.image.clone(), |page, image| {
                page.child(self.paper(image, cx))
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
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(page)
                    .child(self.page_strip(count, cx)),
            )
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
                    .when(!self.undo_pages.is_empty(), |row| {
                        row.child(attach_tooltip(
                            button("undo-break", Message::PdfUndoBreak, self.image.is_some()),
                            (i18n.text(Message::PdfUndoBreak), "Ctrl+Z"),
                            theme,
                        ))
                    })
                    .child(button("cancel", Message::Cancel, true))
                    .child(button("export", Message::ExportPdf, self.image.is_some())),
            )
            .when_some(self.pointer, |overlay, action| {
                let icon = if matches!(action, BreakAction::Join(_)) {
                    Icon::Link
                } else {
                    Icon::Scissors
                };
                // GPUI prepaints prompts after the deferred pass. Keep the
                // pointer inside the prompt and paint it last, above its controls.
                overlay.child(
                    anchored()
                        .position(window.mouse_position() + point(px(12.), px(12.)))
                        .child(
                            div()
                                .p_1()
                                .rounded_full()
                                .bg(rgb(theme.surface))
                                .shadow_md()
                                .child(icon.sized(theme.accent, rems(1.125))),
                        ),
                )
            });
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
    fn pdf_preview_compiles_one_layout_at_a_time() -> Result<(), Box<dyn std::error::Error>> {
        let themes = Themes::load()?;
        let outcome = Rc::new(RefCell::new(Err("the test did not finish".to_string())));
        let finished = outcome.clone();
        gpui_platform::application()
            .with_assets(IconAssets)
            .run(move |cx| {
                let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
                    let draft = Document::new(&"Some text to lay out.\n\n".repeat(200), None);
                    cx.new(move |cx| Workspace::new(Some(draft), None, themes, None, window, cx))
                }) else {
                    cx.quit();
                    return;
                };
                let _ = handle.update(cx, move |workspace, window, cx| {
                    let editor = workspace.active().editor.clone();
                    let theme = workspace.palette();
                    let view = cx.new(|cx| Preview::new(theme, PdfStyle::default(), editor, cx));
                    window
                        .spawn(cx, async move |cx| {
                            let mut result = Err("the last style was not compiled".to_string());
                            let mut overlapped = false;
                            let mut resized = false;
                            for _ in 0..400 {
                                cx.background_executor()
                                    .timer(Duration::from_millis(25))
                                    .await;
                                let done = cx.update(|window, cx| {
                                    view.update(cx, |view, cx| {
                                        if view.source.is_none() {
                                            return false;
                                        }
                                        if !resized {
                                            resized = true;
                                            for _ in 0..3 {
                                                view.activate(Message::PdfLarger, window, cx);
                                            }
                                            overlapped = view.compiling && view.outdated;
                                        }
                                        view.image.is_some() && !view.compiling
                                    })
                                });
                                if done.unwrap_or(true) {
                                    result = Ok(());
                                    break;
                                }
                            }
                            let _ = cx.update(|_, cx| {
                                let view = view.read(cx);
                                *finished.borrow_mut() = result.and_then(|()| {
                                    (overlapped && !view.outdated && view.style.size == 14)
                                        .then_some(())
                                        .ok_or_else(|| "the styles were compiled together".into())
                                });
                                cx.quit();
                            });
                        })
                        .detach();
                });
            });
        outcome.replace(Ok(())).map_err(Into::into)
    }

    #[test]
    #[ignore = "requires a native display server"]
    fn pdf_preview_navigates_and_cancels_from_mden_menu() -> Result<(), Box<dyn std::error::Error>>
    {
        let themes = Themes::load()?;
        let draft = format!(
            "One\r\n\r\n```\r\n{}```\r\n\r\n<!-- pagebreak -->\r\n\r\nTwo",
            "line\r\n".repeat(28)
        );
        let insert = Keystroke::parse("b")?;
        let undo = Keystroke::parse("ctrl-z")?;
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
                let original = draft.clone();
                let Ok(handle) = cx.open_window(WindowOptions::default(), move |window, cx| {
                    let draft = Document::new(&draft, None);
                    cx.new(move |cx| Workspace::new(Some(draft), None, themes, None, window, cx))
                }) else {
                    cx.quit();
                    return;
                };
                let _ = handle.update(cx, move |workspace, window, cx| {
                    workspace.open_settings(window, cx);
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |window, cx| {
                            for key in [previous, enter] {
                                window.dispatch_keystroke(key, cx);
                            }
                        });
                    });
                    let root = cx.entity();
                    window
                        .spawn(cx, async move |cx| {
                            let result = async {
                                let mut use_mouse = false;
                                for (index, key) in [
                                    (0, down.clone()),
                                    (0, insert.clone()),
                                    (1, undo.clone()),
                                    (0, insert),
                                    (1, undo),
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
                                        return Err(format!(
                                            "page {index} did not render before {key:?}"
                                        ));
                                    }
                                    if key.key == "z" {
                                        let expected = original.replacen(
                                            "```",
                                            "<!-- pagebreak -->\r\n\r\n```",
                                            1,
                                        );
                                        let matches = cx
                                            .update(|_, cx| {
                                                root.read(cx)
                                                    .active()
                                                    .editor
                                                    .read(cx)
                                                    .document()
                                                    .rope()
                                                    == expected.as_str()
                                            })
                                            .map_err(|error| error.to_string())?;
                                        if !matches {
                                            return Err(
                                                "incorrect page break or line endings".into()
                                            );
                                        }
                                    }
                                    if use_mouse && matches!(key.key.as_str(), "b" | "z") {
                                        cx.background_executor()
                                            .timer(Duration::from_millis(100))
                                            .await;
                                        let entity =
                                            preview.borrow().as_ref().unwrap().upgrade().unwrap();
                                        let position = cx
                                            .update(|window, cx| {
                                                let view = entity.read(cx);
                                                let pages = view.pages.0.borrow();
                                                let bounds = pages.base_handle.bounds();
                                                if key.key == "b" {
                                                    // The code block spans the middle of the page.
                                                    return WindowFrame::new(window)
                                                        .content_bounds(window)
                                                        .center()
                                                        - point(bounds.size.width / 2., px(0.));
                                                }
                                                let height =
                                                    pages.last_item_size.unwrap().contents.height
                                                        / view.pdf.as_ref().unwrap().page_count()
                                                            as f32;
                                                point(
                                                    bounds.center().x,
                                                    bounds.top()
                                                        + pages.base_handle.offset().y
                                                        + height
                                                        + window.rem_size() * 0.9,
                                                )
                                            })
                                            .map_err(|error| error.to_string())?;
                                        // Draw the hover icon before clicking. A direct click skips this frame.
                                        cx.update(|window, cx| {
                                            window.dispatch_event(
                                                gpui::PlatformInput::MouseMove(
                                                    gpui::MouseMoveEvent {
                                                        position,
                                                        ..Default::default()
                                                    },
                                                ),
                                                cx,
                                            );
                                        })
                                        .map_err(|error| error.to_string())?;
                                        cx.background_executor()
                                            .timer(Duration::from_millis(100))
                                            .await;
                                        let expected = if key.key == "b" {
                                            BreakAction::Cut(0)
                                        } else {
                                            BreakAction::Join(1)
                                        };
                                        if !cx
                                            .update(|_, cx| {
                                                entity.read(cx).pointer == Some(expected)
                                            })
                                            .map_err(|error| error.to_string())?
                                        {
                                            return Err(format!(
                                                "missing hover icon before {key:?}"
                                            ));
                                        }
                                        cx.update(|window, cx| {
                                            crate::workspace::tests::click_at(
                                                position,
                                                gpui::MouseButton::Left,
                                                window,
                                                cx,
                                            )
                                        })
                                        .map_err(|error| error.to_string())?;
                                        continue;
                                    }
                                    if key.key == "z" {
                                        use_mouse = true;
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
                                        && root.read(cx).active().editor.read(cx).document().rope()
                                            == original.as_str()
                                        && !root.read(cx).dialog_open
                                        && !root.read(cx).settings_open
                                        && root.read(cx).pdf_style
                                            == PdfStyle {
                                                text: first(source.text_fonts()),
                                                code: first(source.code_fonts()),
                                                size: 12,
                                            })
                                    .then_some(())
                                    .ok_or_else(
                                        || {
                                            "preview did not close with the selected fonts and size"
                                                .to_string()
                                        },
                                    )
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
