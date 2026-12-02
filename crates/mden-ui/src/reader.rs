use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use gpui::{
    AnyElement, App, BorderStyle, Bounds, ClipboardItem, CursorStyle, Div, Entity, ExternalPaths,
    FontStyle, FontWeight, HighlightStyle, ListState, ObjectFit, Pixels, Rems, SharedString,
    StyledText, TextLayout, Window, canvas, div, img, list, point, prelude::*, quad, rems, rgb,
    size,
};

use mden_core::{BlockKind, BlockNode};
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, Tag, TagEnd};

use crate::{
    dimensions::RULE_WIDTH,
    i18n::{I18n, Message},
    icons::Icon,
    live::{Content, FIRST_ROW_TOP_PADDING, ROW_PADDING},
    source::{LINE_HEIGHT, SourceEditor},
    syntax::Syntax,
    theme::{MONOSPACE, Palette},
};

pub(crate) const SPLIT_COLUMN_WIDTH: Rems = rems(60.);
const READING_COLUMN_WIDTH: Rems = rems(42.5);
const COLUMN_PADDING: Rems = rems(1.5);
const READING_FONT_SIZE: Rems = rems(1.);

pub(crate) fn reading_column_width(window: &Window) -> Rems {
    if cfg!(target_os = "windows") {
        return READING_COLUMN_WIDTH;
    }

    let rem_size = window.rem_size();
    let text_system = window.text_system();
    let font = text_system.resolve_font(&gpui::Font::default());
    let digit = text_system.layout_width(font, READING_FONT_SIZE.to_pixels(rem_size), '0');
    if digit > Pixels::ZERO {
        rems(digit / rem_size * 76.) + COLUMN_PADDING * 2.
    } else {
        READING_COLUMN_WIDTH
    }
}

pub(crate) fn reader(
    editor: gpui::Entity<SourceEditor>,
    state: ListState,
    syntax: std::rc::Rc<Syntax>,
    theme: Palette,
    width_limit: Option<Rems>,
) -> impl IntoElement {
    list(state, move |index, window, cx: &mut App| {
        let document = editor.read(cx).document();
        let ast = document.ast();
        if let Some(frontmatter) = &ast.frontmatter
            && index == 0
        {
            return center_column(
                column(width_limit).child(metadata(&frontmatter.contents, theme)),
            );
        }
        let offset = usize::from(ast.frontmatter.is_some());
        let Some(block) = ast.blocks.get(index.saturating_sub(offset)) else {
            return div().into_any_element();
        };
        let row = column(width_limit)
            .when(index == 0, |row| row.pt_8())
            .child(render_block(
                index,
                block,
                document.path(),
                theme,
                &syntax,
                &Interaction {
                    editor: editor.clone(),
                    revision: document.revision(),
                    live: false,
                    rem_size: window.rem_size(),
                    i18n: I18n::get(cx),
                },
            ));
        #[cfg(test)]
        let row = paint_probe::observe(row, index);
        center_column(row)
    })
    .size_full()
}

pub(crate) fn preview(
    editor: Entity<SourceEditor>,
    state: ListState,
    syntax: std::rc::Rc<Syntax>,
    theme: Palette,
    focused: bool,
    width_limit: Option<Rems>,
) -> impl IntoElement {
    list(state, move |index, window, cx: &mut App| {
        let source = editor.read(cx);
        let Some(live) = source.live() else {
            return div().into_any_element();
        };
        let Some(row) = live.rows.get(index) else {
            return div().into_any_element();
        };
        let document = source.document();
        let rem_size = window.rem_size();
        let active = focused && live.editing && index == live.active;
        let render = || match row.content {
            Content::Frontmatter => document
                .ast()
                .frontmatter
                .as_ref()
                .map_or_else(|| div(), |value| metadata(&value.contents, theme))
                .into_any_element(),
            Content::Block(block) => render_block(
                index,
                &document.ast().blocks[block],
                document.path(),
                theme,
                &syntax,
                &Interaction {
                    editor: editor.clone(),
                    revision: document.revision(),
                    live: true,
                    rem_size,
                    i18n: I18n::get(cx),
                },
            ),
            Content::Source => div().into_any_element(),
        };
        let body = div().relative().min_h(LINE_HEIGHT);
        let body = if active {
            let body = if let Some(height) = live.height {
                body.h(height.max(LINE_HEIGHT.to_pixels(rem_size)))
            } else {
                body.child(div().invisible().child(render()))
            };
            body.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_sm()
                    .bg(rgb(theme.surface))
                    .child(SourceEditor::surface(editor.clone(), true)),
            )
            .into_any_element()
        } else {
            let activate = editor.clone();
            let drop = editor.clone();
            let start = document.rope().line_to_byte(row.lines.start);
            let revision = document.revision();
            body.id(("preview-block", index))
                .cursor(CursorStyle::IBeam)
                .on_click(move |_, window, cx| {
                    activate.update(cx, |source, cx| {
                        if source.document().revision() == revision {
                            source.activate_at(start, window, cx);
                        }
                    });
                })
                .on_drop(move |files: &ExternalPaths, window, cx| {
                    drop.update(cx, |source, cx| {
                        let byte = (source.document().revision() == revision).then_some(start);
                        source.drop_files(files, byte, window, cx);
                    });
                })
                .child(render())
                .into_any_element()
        };
        let row = column(width_limit)
            .py(ROW_PADDING)
            .when(index == 0, |row| row.pt(FIRST_ROW_TOP_PADDING))
            .child(body);
        #[cfg(test)]
        let row = paint_probe::observe(row, index);
        center_column(row)
    })
    .size_full()
}

fn metadata(contents: &str, theme: Palette) -> Div {
    div()
        .rounded_md()
        .bg(rgb(theme.surface))
        .p_4()
        .text_sm()
        .text_color(rgb(theme.muted))
        .font_family(MONOSPACE)
        .child(contents.to_owned())
}

fn column(width_limit: Option<Rems>) -> Div {
    div()
        .w_full()
        .when_some(width_limit, |column, limit| column.max_w(limit))
        .px(COLUMN_PADDING)
        .py_2()
}

fn center_column(column: Div) -> AnyElement {
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(column)
        .into_any_element()
}

#[derive(Clone)]
struct Interaction {
    editor: Entity<SourceEditor>,
    revision: u64,
    live: bool,
    rem_size: Pixels,
    i18n: I18n,
}

fn render_block(
    index: usize,
    block: &BlockNode,
    path: Option<&Path>,
    theme: Palette,
    syntax: &Syntax,
    interaction: &Interaction,
) -> AnyElement {
    if matches!(block.kind, BlockKind::ThematicBreak | BlockKind::PageBreak) {
        return div()
            .w_full()
            .h(RULE_WIDTH)
            .bg(rgb(theme.border))
            .my_3()
            .into_any_element();
    }
    if block.kind == BlockKind::CodeBlock {
        let mut language = None;
        let mut source = String::new();
        for span in &block.events {
            match &span.event {
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                    language = info.split_whitespace().next()
                }
                Event::Text(text) => source.push_str(text),
                _ => {}
            }
        }
        let source = source.strip_suffix('\n').unwrap_or(&source);
        let highlights = syntax.highlight(language, source, theme);
        let content: SharedString = source.to_owned().into();
        let copy = content.clone();
        return div()
            .id(("code-block", index))
            .group("code-block")
            .rounded_md()
            .border(RULE_WIDTH)
            .border_color(rgb(theme.border))
            .bg(rgb(theme.surface))
            .text_sm()
            .px_4()
            .py_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_2()
                    .text_xs()
                    .text_color(rgb(theme.muted))
                    .child(language.map_or_else(
                        || interaction.i18n.text(Message::PlainText),
                        |language| language.to_owned().into(),
                    ))
                    .child(
                        Icon::Copy
                            .button(
                                "copy-code",
                                interaction.i18n.text(Message::CopyCode),
                                false,
                                false,
                                theme,
                            )
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                                cx.stop_propagation();
                            }),
                    ),
            )
            .child(
                div()
                    .font_family(MONOSPACE)
                    .child(StyledText::new(content).with_highlights(highlights)),
            )
            .into_any_element();
    }
    if block.kind == BlockKind::Table {
        return render_table(index, block, theme, interaction).into_any_element();
    }
    let mut inline = Inline::new(theme, interaction.rem_size);
    let mut lists = Vec::new();
    let mut images = Vec::new();
    let mut image = None;
    for (index, span) in block.events.iter().enumerate() {
        match &span.event {
            Event::Start(Tag::List(start)) => lists.push(*start),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                inline.line_break();
                let indentation = "\u{2003}".repeat(lists.len().saturating_sub(1));
                inline.push(&indentation, false);
                let task = block.events[index + 1..]
                    .iter()
                    .find(|span| !matches!(span.event, Event::Start(Tag::Paragraph)))
                    .is_some_and(|span| matches!(span.event, Event::TaskListMarker(_)));
                if let Some(Some(number)) = lists.last_mut() {
                    if !task {
                        inline.push(&format!("{number}.  "), false);
                    }
                    *number = number.saturating_add(1);
                } else if !task {
                    inline.push("•  ", false);
                }
            }
            Event::End(TagEnd::Item | TagEnd::Paragraph) => inline.line_break(),
            Event::TaskListMarker(checked) => {
                let start = inline.text.len();
                inline.push("\u{2003}", false);
                inline.targets.push(Target {
                    text: start..inline.text.len(),
                    source: span.byte_range.clone(),
                    task: Some(*checked),
                });
                inline.push("\u{00a0}", false);
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                image = Some((local_image(path, dest_url), String::new()));
            }
            Event::End(TagEnd::Image) => {
                if let Some((location, alt)) = image.take() {
                    if let Some(location) = location {
                        images.push((location, alt));
                    } else {
                        inline.push(&alt, false);
                    }
                }
            }
            Event::Text(text) | Event::Code(text) if let Some((_, alt)) = &mut image => {
                alt.push_str(text)
            }
            event => inline.mapped_event(event, &span.byte_range, interaction.live),
        }
    }

    let label = match block.kind {
        BlockKind::Callout(BlockQuoteKind::Note) => Some(interaction.i18n.text(Message::Note)),
        BlockKind::Callout(BlockQuoteKind::Tip) => Some(interaction.i18n.text(Message::Tip)),
        BlockKind::Callout(BlockQuoteKind::Important) => {
            Some(interaction.i18n.text(Message::Important))
        }
        BlockKind::Callout(BlockQuoteKind::Warning) => {
            Some(interaction.i18n.text(Message::Warning))
        }
        BlockKind::Callout(BlockQuoteKind::Caution) => {
            Some(interaction.i18n.text(Message::Caution))
        }
        _ => None,
    };
    let heading_size = block.events.iter().find_map(|span| match &span.event {
        Event::Start(Tag::Heading { level, .. }) => Some(match level {
            pulldown_cmark::HeadingLevel::H1 => 2.125,
            pulldown_cmark::HeadingLevel::H2 => 1.6875,
            pulldown_cmark::HeadingLevel::H3 => 1.375,
            _ => 1.125,
        }),
        _ => None,
    });
    let mut body = div().text_size(READING_FONT_SIZE).line_height(rems(1.625));
    if let Some(size) = heading_size {
        body = body
            .text_size(rems(size))
            .line_height(rems(size * 1.25))
            .font_weight(FontWeight::SEMIBOLD)
            .pt_2();
    }
    if matches!(block.kind, BlockKind::BlockQuote | BlockKind::Callout(_)) {
        body = body
            .border_l(rems(0.125))
            .border_color(rgb(theme.accent))
            .pl_4()
            .pr_3()
            .py_2()
            .bg(rgb(theme.surface));
    }
    if let Some(label) = label {
        body = body.child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.accent))
                .child(label),
        );
    }
    if !inline.text.trim().is_empty() || !inline.targets.is_empty() {
        body = body.child(inline.interactive(("block-text", index), interaction));
    }
    for (location, alt) in images {
        body = body.child(
            div()
                .py_2()
                .child(
                    img(location)
                        .w_full()
                        .h(rems(18.75))
                        .object_fit(ObjectFit::Contain),
                )
                .when(!alt.is_empty(), |row| {
                    row.child(div().text_sm().text_color(rgb(theme.muted)).child(alt))
                }),
        );
    }
    body.into_any_element()
}

fn local_image(path: Option<&Path>, destination: &str) -> Option<PathBuf> {
    let decoded = percent_encoding::percent_decode_str(destination)
        .decode_utf8()
        .ok()?;
    let destination = decoded.as_ref();
    if destination.contains("://")
        || destination.starts_with("//")
        || destination.starts_with("\\\\")
    {
        return None;
    }
    let location = Path::new(destination);
    if location.is_absolute() {
        Some(location.to_owned())
    } else {
        Some(path?.parent()?.join(location))
    }
}

fn render_table(
    index: usize,
    block: &BlockNode,
    theme: Palette,
    interaction: &Interaction,
) -> impl IntoElement {
    let mut table = div()
        .id(("table", index))
        .border(RULE_WIDTH)
        .rounded_md()
        .border_color(rgb(theme.border))
        .overflow_hidden();
    let mut row = div();
    let mut cell = Inline::new(theme, interaction.rem_size);
    let mut align = &[][..];
    let mut column = 0;
    let mut row_number = 0;
    for span in &block.events {
        match &span.event {
            Event::Start(Tag::Table(alignments)) => align = alignments,
            Event::Start(Tag::TableHead | Tag::TableRow) => {
                row = div().flex().w_full();
                column = 0;
                if matches!(span.event, Event::Start(Tag::TableHead)) {
                    row = row.bg(rgb(theme.surface)).font_weight(FontWeight::SEMIBOLD);
                } else {
                    row = row.border_t(RULE_WIDTH).border_color(rgb(theme.border));
                }
            }
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                table = table.child(std::mem::replace(&mut row, div()));
                row_number += 1;
            }
            Event::End(TagEnd::TableCell) => {
                let id = ("table-cell", row_number * align.len() + column);
                let rendered =
                    std::mem::replace(&mut cell, Inline::new(theme, interaction.rem_size))
                        .interactive(id, interaction);
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .when(align.get(column) == Some(&Alignment::Center), |cell| {
                            cell.text_center()
                        })
                        .when(align.get(column) == Some(&Alignment::Right), |cell| {
                            cell.text_right()
                        })
                        .child(rendered),
                );
                column += 1;
            }
            event => cell.mapped_event(event, &span.byte_range, interaction.live),
        }
    }
    table
}

struct Target {
    text: Range<usize>,
    source: Range<usize>,
    task: Option<bool>,
}

struct Inline {
    text: String,
    highlights: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    code_ranges: Vec<Range<usize>>,
    theme: Palette,
    emphasis: usize,
    strong: usize,
    link: usize,
    strike: usize,
    targets: Vec<Target>,
    strikethrough_thickness: Pixels,
}

impl Inline {
    fn new(theme: Palette, rem_size: Pixels) -> Self {
        Self {
            text: String::new(),
            highlights: Vec::new(),
            code_ranges: Vec::new(),
            theme,
            emphasis: 0,
            strong: 0,
            link: 0,
            strike: 0,
            targets: Vec::new(),
            strikethrough_thickness: RULE_WIDTH.to_pixels(rem_size),
        }
    }

    fn line_break(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }

    fn push(&mut self, text: &str, code: bool) {
        let start = self.text.len();
        self.text.push_str(text);
        if code {
            self.code_ranges.push(start..self.text.len());
        }
        if self.strong > 0 || self.emphasis > 0 || self.link > 0 || self.strike > 0 || code {
            self.highlights.push((
                start..self.text.len(),
                HighlightStyle {
                    font_weight: (self.strong > 0).then_some(FontWeight::SEMIBOLD),
                    font_style: (self.emphasis > 0).then_some(FontStyle::Italic),
                    color: (self.link > 0 || code).then(|| rgb(self.theme.accent).into()),
                    background_color: code.then(|| rgb(self.theme.raised).into()),
                    strikethrough: (self.strike > 0).then_some(gpui::StrikethroughStyle {
                        thickness: self.strikethrough_thickness,
                        color: None,
                    }),
                    ..Default::default()
                },
            ));
        }
    }

    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                self.push(text, false)
            }
            Event::Code(text) => self.push(text, true),
            Event::FootnoteReference(label) => self.push(&format!("[{label}]"), false),
            Event::SoftBreak => self.push(" ", false),
            Event::HardBreak => self.line_break(),
            Event::Start(Tag::Strong) => self.strong += 1,
            Event::End(TagEnd::Strong) => self.strong = self.strong.saturating_sub(1),
            Event::Start(Tag::Emphasis) => self.emphasis += 1,
            Event::End(TagEnd::Emphasis) => self.emphasis = self.emphasis.saturating_sub(1),
            Event::Start(Tag::Link { .. }) => self.link += 1,
            Event::End(TagEnd::Link) => self.link = self.link.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => self.strike += 1,
            Event::End(TagEnd::Strikethrough) => self.strike = self.strike.saturating_sub(1),
            _ => {}
        }
    }

    fn mapped_event(&mut self, event: &Event<'_>, source: &Range<usize>, live: bool) {
        let start = self.text.len();
        self.event(event);
        if live && start < self.text.len() {
            self.targets.push(Target {
                text: start..self.text.len(),
                source: source.clone(),
                task: None,
            });
        }
    }

    fn interactive(
        mut self,
        id: impl Into<gpui::ElementId>,
        interaction: &Interaction,
    ) -> AnyElement {
        while self.text.ends_with('\n') {
            self.text.pop();
        }
        self.highlights.retain_mut(|(range, _)| {
            range.end = range.end.min(self.text.len());
            range.start < range.end
        });
        let len = self.text.len();
        let text = StyledText::new(self.text)
            .with_highlights(self.highlights)
            .with_font_family_overrides(self.code_ranges.into_iter().filter_map(|range| {
                let end = range.end.min(len);
                (range.start < end).then(|| (range.start..end, MONOSPACE.into()))
            }));
        if self.targets.is_empty() {
            return text.into_any_element();
        }
        let layout = text.layout().clone();
        #[cfg(test)]
        let probe = paint_probe::targets(&layout, &self.targets);
        let interaction = interaction.clone();
        let tasks: Vec<_> = self
            .targets
            .iter()
            .filter_map(|target| Some((target.text.start, target.task?)))
            .collect();
        let text = div()
            .id(id)
            .relative()
            .child(text)
            .when(!tasks.is_empty(), |text| {
                let layout = layout.clone();
                let theme = self.theme;
                text.child(
                    canvas(
                        |_, _, _| (),
                        move |_, (), window, cx| {
                            for &(index, checked) in &tasks {
                                if let Some(bounds) = checkbox_bounds(&layout, index, window) {
                                    paint_checkbox(bounds, checked, theme, window, cx);
                                }
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            });
        #[cfg(test)]
        let text = text.child(probe);
        text.on_click(move |event, window, cx| {
            let position = event.position();
            let index = layout.index_for_position(position).ok();
            let Some(target) = self.targets.iter().find(|target| {
                if target.task.is_some() {
                    checkbox_bounds(&layout, target.text.start, window)
                        .is_some_and(|bounds| bounds.contains(&position))
                } else {
                    index.is_some_and(|index| target.text.contains(&index))
                }
            }) else {
                return;
            };
            interaction.editor.update(cx, |source, cx| {
                if source.document().revision() != interaction.revision {
                    return;
                }
                if target.task.is_some() {
                    source.toggle_task(interaction.revision, target.source.clone(), window, cx);
                } else {
                    let relative = if target.text.len() == target.source.len() {
                        index.unwrap_or(target.text.start) - target.text.start
                    } else {
                        0
                    };
                    source.activate_at(target.source.start + relative, window, cx);
                }
                cx.stop_propagation();
            });
        })
        .into_any_element()
    }
}

fn checkbox_bounds(layout: &TextLayout, index: usize, window: &Window) -> Option<Bounds<Pixels>> {
    let origin = layout.position_for_index(index)?;
    let edge = rems(1.).to_pixels(window.rem_size());
    Some(Bounds::new(
        origin + point(Pixels::ZERO, (layout.line_height() - edge) / 2.),
        size(edge, edge),
    ))
}

fn paint_checkbox(
    bounds: Bounds<Pixels>,
    checked: bool,
    theme: Palette,
    window: &mut Window,
    cx: &App,
) {
    let rem = window.rem_size();
    let border = if checked { theme.accent } else { theme.muted };
    let background = if checked { theme.accent } else { theme.surface };
    window.paint_quad(quad(
        bounds,
        rems(0.25).to_pixels(rem),
        rgb(background),
        RULE_WIDTH.to_pixels(rem),
        rgb(border),
        BorderStyle::Solid,
    ));
    if checked {
        let edge = rems(0.75).to_pixels(rem);
        let offset = (bounds.size.width - edge) / 2.;
        let mark = Bounds::new(bounds.origin + point(offset, offset), size(edge, edge));
        let _ = window.paint_svg(
            mark,
            Icon::Check.path().into(),
            None,
            gpui::TransformationMatrix::default(),
            rgb(theme.background).into(),
            cx,
        );
    }
}

#[cfg(test)]
pub(crate) mod paint_probe {
    use std::cell::RefCell;

    use gpui::{Bounds, Point, TextLayout, canvas, point};

    use super::*;

    thread_local! {
        static PAINTED_BLOCKS: RefCell<Vec<(usize, Bounds<Pixels>)>> = const { RefCell::new(Vec::new()) };
        static PAINTED_TARGETS: RefCell<Vec<(usize, Point<Pixels>)>> = const { RefCell::new(Vec::new()) };
    }

    pub fn observe(row: Div, index: usize) -> Div {
        row.relative().child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let visible = bounds.intersect(&window.content_mask().bounds);
                    if visible.size.width > Pixels::ZERO && visible.size.height > Pixels::ZERO {
                        PAINTED_BLOCKS.with_borrow_mut(|painted| painted.push((index, visible)));
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    pub fn take() -> Vec<(usize, Bounds<Pixels>)> {
        PAINTED_BLOCKS.with_borrow_mut(std::mem::take)
    }

    pub(super) fn targets(layout: &TextLayout, targets: &[Target]) -> AnyElement {
        let layout = layout.clone();
        let offsets: Vec<_> = targets
            .iter()
            .map(|target| (target.text.start, target.source.start))
            .collect();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                for &(text, source) in &offsets {
                    if let Some(position) = layout.position_for_index(text) {
                        let hit = position
                            + point(
                                rems(0.125).to_pixels(window.rem_size()),
                                layout.line_height() / 2.,
                            );
                        if window.content_mask().bounds.contains(&hit) {
                            PAINTED_TARGETS.with_borrow_mut(|targets| targets.push((source, hit)));
                        }
                    }
                }
            },
        )
        .absolute()
        .size(RULE_WIDTH)
        .into_any_element()
    }

    pub fn hit(source: usize) -> Option<Point<Pixels>> {
        PAINTED_TARGETS.with_borrow(|targets| {
            targets
                .iter()
                .rev()
                .find(|(byte, _)| *byte == source)
                .map(|(_, hit)| *hit)
        })
    }

    pub fn clear_hits() {
        PAINTED_TARGETS.with_borrow_mut(Vec::clear);
    }
}
