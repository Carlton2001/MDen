use std::{ops::Range, path::Path, rc::Rc};

use gpui::{
    AnyElement, App, BorderStyle, Bounds, ClipboardItem, CursorStyle, DispatchPhase, Div, Entity,
    ExternalPaths, FontStyle, FontWeight, HighlightStyle, ListState, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Rems, Resource, SharedString, StyledText, TextAlign,
    TextLayout, Window, canvas, div, list, point, prelude::*, quad, rems, rgb, size,
};

use mden_core::{
    BlockKind, BlockNode, Disclosure, Document, Events, SpannedEvent,
    html::{ColorScheme, InlineHtml, InlineStyle},
};
use mden_export::{image_path, presentation};
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Tag, TagEnd};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    changes::{ChangeMarks, mark_row},
    dimensions::{DEFAULT_REM_SIZE, RULE_WIDTH},
    i18n::{I18n, Message},
    icons::Icon,
    live::{Content, FIRST_ROW_TOP_PADDING, ROW_PADDING},
    menu::{self, MenuItem, MenuKind},
    source::{LINE_HEIGHT, NavigateToLine, OpenMarkdownLink, SearchMarks, SourceEditor},
    syntax::Syntax,
    theme::{INTERFACE_FONT, MONOSPACE, Palette},
};

mod html_image;
mod images;
mod links;
mod math;
mod position;
mod search;
mod selection;
pub(crate) use images::Images;
use links::LinkAction;
use selection::{Fragments, Joiner};
pub(crate) use selection::{Revision, Selection};

pub(crate) const READING_COLUMN_WIDTH: Rems = rems(60.);
pub(crate) const COLUMN_PADDING: Rems = rems(1.5);
const READING_FONT_SIZE: Rems = rems(1.);
/// Size of superscripts and subscripts relative to the text.
const SCRIPT_SCALE: f32 = 0.7;
/// Nested quotations and list items drawn inside each other. Deeper ones stay at the last level,
/// since GPUI lays out nested elements recursively.
const MAX_NESTING: usize = 32;

pub(crate) fn reader(
    editor: gpui::Entity<SourceEditor>,
    state: ListState,
    theme: Palette,
    width_limit: Option<Rems>,
    scrolled: Rc<dyn Fn(&mut App)>,
) -> impl IntoElement {
    let rows = editor.clone();
    let list = list(state.clone(), move |index, window, cx: &mut App| {
        let source = rows.read(cx);
        let selection = &source.reader_selection;
        let fragments = Fragments::painting(
            index,
            selection.range(source.reader_revision()),
            rgb(theme.selection).into(),
            selection.hits(),
        );
        reader_row(
            index,
            &rows,
            theme,
            width_limit,
            window.rem_size(),
            fragments,
            cx,
        )
    })
    .size_full();
    selection_surface(editor, state, scrolled, list)
}

/// Renders a row of the reader. Copying renders rows again only to read their selected texts.
fn reader_row(
    index: usize,
    editor: &Entity<SourceEditor>,
    theme: Palette,
    width_limit: Option<Rems>,
    rem_size: Pixels,
    fragments: Rc<Fragments>,
    cx: &App,
) -> AnyElement {
    let source = editor.read(cx);
    let document = source.document();
    let ast = document.ast();
    if let Some(frontmatter) = &ast.frontmatter
        && index == 0
    {
        let mark = source.changes().and_then(ChangeMarks::frontmatter);
        let rope = document.rope();
        let marks = source.search_marks().and_then(|marks| {
            // The source bytes of the contents, to show the matches in them.
            let block = rope
                .get_byte_slice(frontmatter.byte_range.clone())?
                .to_string();
            let start = frontmatter.byte_range.start + block.find(&frontmatter.contents)?;
            Some((marks, start))
        });
        let row = column(width_limit).child(metadata(
            &frontmatter.contents,
            theme,
            editor,
            &fragments,
            marks,
            cx,
        ));
        return center_column(mark_row(row, mark, false, false, (0.5, 0.5), theme));
    }
    let offset = usize::from(ast.frontmatter.is_some());
    let block_index = index.saturating_sub(offset);
    let Some(block) = ast.blocks.get(block_index) else {
        return div().into_any_element();
    };
    let body = match disclosure_row(source, block_index) {
        DisclosureRow::Hidden => return div().into_any_element(),
        DisclosureRow::Header(section) => disclosure_header(source, section, editor, theme, cx),
        DisclosureRow::Content => render_block(
            index,
            block,
            document,
            theme,
            &source.syntax,
            &Interaction {
                editor: editor.clone(),
                revision: document.revision(),
                live: false,
                rem_size,
                text_system: cx.text_system().clone(),
                i18n: I18n::get(cx),
                images: source.images.clone(),
                fragments: Some(fragments),
                search: source.search_marks(),
            },
        ),
    };
    let row = column(width_limit)
        .when(index == 0, |row| row.pt_8())
        .child(body);
    let row = mark_block(row, source.changes(), block_index, index == 0, theme);
    #[cfg(test)]
    let row = paint_probe::observe(row, index);
    center_column(row)
}

/// Selects rendered text with the pointer, and opens the reader menu. Calls `scrolled` once a
/// selection has scrolled the document.
fn selection_surface(
    editor: Entity<SourceEditor>,
    state: ListState,
    scrolled: Rc<dyn Fn(&mut App)>,
    list: impl IntoElement,
) -> impl IntoElement {
    let press = editor.clone();
    let secondary = editor.clone();
    div()
        .relative()
        .size_full()
        .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
            press.update(cx, |source, cx| {
                let revision = source.reader_revision();
                source.close_context_menu(cx);
                source.reader_selection.press(
                    event.position,
                    event.click_count,
                    event.modifiers.shift,
                    revision,
                );
                cx.notify();
            });
        })
        .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, _, cx| {
            secondary.update(cx, |source, cx| {
                source.reader_selection.stop_selecting();
                let link = source.reader_selection.link_at(event.position);
                source.open_context_menu(event.position, MenuKind::Reader { link }, cx);
            });
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    editor.read(cx).reader_selection.begin_frame();
                    let dragged = editor.clone();
                    let state = state.clone();
                    let scrolled = scrolled.clone();
                    // Follows the pointer outside the pane, scrolling toward it.
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        dragged.update(cx, |source, cx| {
                            if !source.reader_selection.is_selecting() {
                                return;
                            }
                            if !event.dragging() {
                                source.reader_selection.stop_selecting();
                                return;
                            }
                            let y = event.position.y;
                            let beyond = if y < bounds.top() {
                                y - bounds.top()
                            } else {
                                (y - bounds.bottom()).max(Pixels::ZERO)
                            };
                            let scrolls = beyond != Pixels::ZERO;
                            if scrolls {
                                state.scroll_by(beyond);
                                let scrolled = scrolled.clone();
                                window.on_next_frame(move |_, cx| scrolled(cx));
                            }
                            if source.reader_selection.drag(event.position) || scrolls {
                                cx.notify();
                            }
                        });
                    });
                    let released = editor.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                            released
                                .update(cx, |source, _| source.reader_selection.stop_selecting());
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
        .child(list)
}

/// The text selected in the reader, as displayed.
pub(crate) fn selected_text(editor: &Entity<SourceEditor>, cx: &App) -> Option<String> {
    let source = editor.read(cx);
    let range = source.reader_selection.range(source.reader_revision())?;
    let ast = source.document().ast();
    let last = (ast.blocks.len() + usize::from(ast.frontmatter.is_some())).checked_sub(1)?;
    let theme = source.theme();
    let rows = (range.0.row..=range.1.row.min(last))
        .map(|row| {
            let fragments = Fragments::collecting(row, range);
            drop(reader_row(
                row,
                editor,
                theme,
                None,
                DEFAULT_REM_SIZE,
                fragments.clone(),
                cx,
            ));
            fragments.take()
        })
        .collect();
    Some(selection::join(rows))
}

/// The Markdown source of the blocks the reader selection touches.
pub(crate) fn selected_markdown(editor: &Entity<SourceEditor>, cx: &App) -> Option<String> {
    let source = editor.read(cx);
    let (start, end) = source.reader_selection.range(source.reader_revision())?;
    let document = source.document();
    let ast = document.ast();
    let offset = usize::from(ast.frontmatter.is_some());
    let bytes = |row: usize| {
        if row < offset {
            ast.frontmatter
                .as_ref()
                .map(|frontmatter| frontmatter.byte_range.clone())
        } else {
            ast.blocks
                .get(row - offset)
                .or(ast.blocks.last())
                .map(|block| block.byte_range.clone())
        }
    };
    let range = bytes(start.row)?.start..bytes(end.row)?.end;
    let markdown = document.rope().byte_slice(range).to_string();
    Some(markdown.trim_end_matches(['\r', '\n']).to_owned())
}

/// Copies the reader selection as displayed text or as Markdown. Returns whether it copied.
pub(crate) fn copy_selection(editor: &Entity<SourceEditor>, markdown: bool, cx: &mut App) -> bool {
    let copied = if markdown {
        selected_markdown(editor, cx)
    } else {
        selected_text(editor, cx)
    };
    // Images alone have no text to copy.
    let Some(copied) = copied.filter(|copied| !copied.is_empty()) else {
        return false;
    };
    cx.write_to_clipboard(ClipboardItem::new_string(copied));
    true
}

pub(crate) fn select_all(editor: &Entity<SourceEditor>, cx: &mut App) {
    editor.update(cx, |source, cx| {
        let revision = source.reader_revision();
        source.reader_selection.select_all(revision);
        cx.notify();
    });
}

/// The context menu of the reader, while one is open.
pub(crate) fn reader_menu(editor: &Entity<SourceEditor>, cx: &App) -> Option<AnyElement> {
    let source = editor.read(cx);
    let menu = source.context_menu()?;
    let MenuKind::Reader { link } = &menu.kind else {
        return None;
    };
    let i18n = I18n::get(cx);
    let revision = source.reader_revision();
    let selected = source.reader_selection.range(revision).is_some();
    let empty = source.document().rope().len_bytes() == 0;
    let copy = |markdown: bool| {
        let editor = editor.clone();
        move |_: &mut Window, cx: &mut App| {
            copy_selection(&editor, markdown, cx);
        }
    };
    let mut items = vec![
        MenuItem::new("copy", Icon::Copy, i18n.text(Message::Copy), copy(false))
            .shortcut("Ctrl+C")
            .available(selected),
        MenuItem::new(
            "copy-as-markdown",
            Icon::CodeXml,
            i18n.text(Message::CopyAsMarkdown),
            copy(true),
        )
        .shortcut("Ctrl+Shift+C")
        .available(selected),
    ];
    if let Some(link) = link.clone() {
        items.push(MenuItem::new(
            "copy-link-address",
            Icon::Link,
            i18n.text(Message::CopyLinkAddress),
            move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(link.to_string())),
        ));
    }
    let all = editor.clone();
    items.push(
        MenuItem::new(
            "select-all",
            Icon::SquareDashedText,
            i18n.text(Message::SelectAll),
            move |_, cx| select_all(&all, cx),
        )
        .shortcut("Ctrl+A")
        .available(!empty && !source.reader_selection.selects_all(revision))
        .separated(),
    );
    let dismiss = editor.clone();
    menu::context_menu(
        "reader-context-menu",
        menu.position,
        items,
        source.theme(),
        move |_, cx| {
            dismiss.update(cx, |source, cx| source.close_context_menu(cx));
        },
    )
    .map(IntoElement::into_any_element)
}

/// Marks a block row that changed in the last reload.
fn mark_block(
    row: Div,
    changes: Option<&ChangeMarks>,
    block: usize,
    first: bool,
    theme: Palette,
) -> Div {
    let Some(changes) = changes else {
        return row;
    };
    let top = if first { 2. } else { 0.5 };
    mark_row(
        row,
        changes.block(block),
        changes.removed_before(block),
        changes.removed_after(block),
        (top, 0.5),
        theme,
    )
}

pub(crate) fn preview(
    editor: Entity<SourceEditor>,
    state: ListState,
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
        let content = row.content;
        let document = source.document();
        let rem_size = window.rem_size();
        let active = focused && live.editing && index == live.active;
        let ast = document.ast();
        let disclosure = match row.content {
            Content::Block(block) => disclosure_row(source, block),
            Content::Source => {
                let preceding = ast
                    .blocks
                    .partition_point(|block| block.line_range.end <= row.lines.start);
                if preceding.checked_sub(1).is_some_and(|block| {
                    ast.disclosures
                        .at(block)
                        .any(|section| section.end > block && !source.disclosure_open(section))
                }) {
                    DisclosureRow::Hidden
                } else {
                    DisclosureRow::Content
                }
            }
            Content::Frontmatter => DisclosureRow::Content,
        };
        if !active {
            match disclosure {
                DisclosureRow::Hidden => return div().into_any_element(),
                DisclosureRow::Header(section) => {
                    let row = column(width_limit)
                        .py(ROW_PADDING)
                        .when(index == 0, |row| row.pt(FIRST_ROW_TOP_PADDING))
                        .child(disclosure_header(source, section, &editor, theme, cx));
                    #[cfg(test)]
                    let row = paint_probe::observe(row, index);
                    return center_column(row);
                }
                DisclosureRow::Content => {}
            }
        }
        let render = || match row.content {
            Content::Frontmatter => document
                .ast()
                .frontmatter
                .as_ref()
                .map_or_else(
                    || div(),
                    |value| metadata_contents(&value.contents, theme, None, None),
                )
                .into_any_element(),
            Content::Block(block) => render_block(
                index,
                &document.ast().blocks[block],
                document,
                theme,
                &source.syntax,
                &Interaction {
                    editor: editor.clone(),
                    revision: document.revision(),
                    live: true,
                    rem_size,
                    text_system: cx.text_system().clone(),
                    i18n: I18n::get(cx),
                    images: source.images.clone(),
                    fragments: None,
                    search: source.search_marks(),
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
            let secondary = editor.clone();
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
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    secondary.update(cx, |source, cx| {
                        if source.document().revision() == revision {
                            source.activate_at(start, window, cx);
                            source.open_editor_menu(event.position, cx);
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
        let row = match content {
            Content::Block(block) => mark_block(row, source.changes(), block, index == 0, theme),
            Content::Frontmatter => {
                let mark = source.changes().and_then(ChangeMarks::frontmatter);
                mark_row(row, mark, false, false, (2., 0.5), theme)
            }
            Content::Source => row,
        };
        #[cfg(test)]
        let row = paint_probe::observe(row, index);
        center_column(row)
    })
    .size_full()
}

enum DisclosureRow<'a> {
    Header(&'a Disclosure),
    Hidden,
    Content,
}

fn disclosure_row(source: &SourceEditor, block: usize) -> DisclosureRow<'_> {
    let mut row = DisclosureRow::Content;
    for section in source.document().ast().disclosures.at(block) {
        if section.start == block {
            row = DisclosureRow::Header(section);
        } else if !source.disclosure_open(section) || section.is_marker(block) {
            return DisclosureRow::Hidden;
        }
    }
    row
}

fn disclosure_header(
    source: &SourceEditor,
    section: &Disclosure,
    editor: &Entity<SourceEditor>,
    theme: Palette,
    cx: &App,
) -> AnyElement {
    let start = section.start;
    let revision = source.document().revision();
    let label = section.summary.as_ref().map_or_else(
        || I18n::get(cx).text(Message::Details),
        |(_, summary)| summary.clone().into(),
    );
    let icon = if source.disclosure_open(section) {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let editor = editor.clone();
    div()
        .id(("disclosure", start))
        .flex()
        .items_center()
        .gap_2()
        .rounded_sm()
        .text_size(READING_FONT_SIZE)
        .line_height(rems(1.625))
        .hover(|style| style.bg(rgb(theme.surface)))
        .child(
            div()
                .flex_shrink_0()
                .child(icon.sized(theme.muted, rems(1.))),
        )
        .child(label)
        .on_click(move |_, _, cx| {
            editor.update(cx, |source, cx| {
                if source.document().revision() == revision {
                    source.toggle_disclosure(start, cx);
                }
            });
        })
        .into_any_element()
}

fn metadata(
    contents: &str,
    theme: Palette,
    editor: &Entity<SourceEditor>,
    fragments: &Rc<Fragments>,
    marks: Option<(SearchMarks, usize)>,
    cx: &App,
) -> Div {
    let open = editor.read(cx).metadata_open;
    let icon = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let editor = editor.clone();
    div()
        .rounded_md()
        .bg(rgb(theme.surface))
        .child(
            div()
                .id("metadata")
                .flex()
                .items_center()
                .gap_2()
                .px_4()
                .py_2()
                .child(icon.render(theme.muted))
                .child(I18n::get(cx).text(Message::Metadata))
                .on_click(move |_, _, cx| {
                    editor.update(cx, |source, cx| source.toggle_metadata(cx))
                }),
        )
        .when(open, |panel| {
            panel.child(metadata_contents(contents, theme, Some(fragments), marks))
        })
}

fn metadata_contents(
    contents: &str,
    theme: Palette,
    fragments: Option<&Rc<Fragments>>,
    marks: Option<(SearchMarks, usize)>,
) -> Div {
    let content = SharedString::from(contents.to_owned());
    let found = marks.as_ref().map(|(marks, start)| {
        let spans = [(0..contents.len(), *start..*start + contents.len())];
        (
            search::find(contents, &spans, &[], &[], marks),
            marks.hit.clone(),
        )
    });
    let highlights = found
        .as_ref()
        .map_or_else(Vec::new, |(found, _)| found.highlight(Vec::new(), theme));
    let (text, hit) = selectable(&content, highlights, fragments, Joiner::Line, None, &[]);
    let record = found.and_then(|(found, cell)| {
        Some(search::record(
            text.layout().clone(),
            found.current()?,
            cell,
        ))
    });
    div()
        .rounded_md()
        .bg(rgb(theme.surface))
        .p_4()
        .text_sm()
        .text_color(rgb(theme.muted))
        .font_family(MONOSPACE)
        .child(div().relative().child(text).children(hit).children(record))
}

/// Text the reader can select, with the selection drawn and an area recording pointer hits.
fn selectable(
    content: &SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    fragments: Option<&Rc<Fragments>>,
    joiner: Joiner,
    links: Option<selection::Links>,
    replacements: selection::Replacements,
) -> (StyledText, Option<AnyElement>) {
    let Some(fragments) = fragments else {
        return (
            StyledText::new(content.clone()).with_highlights(highlights),
            None,
        );
    };
    let slot = fragments.replacing_slot(content, joiner, replacements);
    let text =
        StyledText::new(content.clone()).with_highlights(fragments.highlights(highlights, &slot));
    let hit = fragments
        .hit_area(
            &slot,
            text.layout().clone(),
            content.clone(),
            links.unwrap_or_else(|| Rc::new([])),
        )
        .map(|hit| {
            div()
                .absolute()
                .inset_0()
                .cursor(CursorStyle::IBeam)
                .child(hit)
                .into_any_element()
        });
    (text, hit)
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
    text_system: std::sync::Arc<gpui::TextSystem>,
    i18n: I18n,
    images: Entity<Images>,
    /// Numbers the selectable texts of a reader row.
    fragments: Option<Rc<Fragments>>,
    /// The matches of the find bar.
    search: Option<SearchMarks>,
}

fn render_block(
    index: usize,
    block: &BlockNode,
    document: &Document,
    theme: Palette,
    syntax: &Syntax,
    interaction: &Interaction,
) -> AnyElement {
    let scheme = if theme.is_dark() {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    };
    if block.kind == BlockKind::HtmlBlock
        && let Some(image) =
            html_image::ReaderImage::from_block(block, document.path(), scheme, theme)
    {
        return image.shown(interaction.images.clone()).into_any_element();
    }
    if block.kind == BlockKind::PageBreak {
        let line = || {
            div()
                .flex_1()
                .border_t(RULE_WIDTH)
                .border_dashed()
                .border_color(rgb(theme.border))
        };
        return div()
            .w_full()
            .my_3()
            .flex()
            .items_center()
            .gap_3()
            .text_sm()
            .text_color(rgb(theme.muted))
            .child(line())
            .child(interaction.i18n.text(Message::PageBreak))
            .child(line())
            .into_any_element();
    }
    let body = div().text_size(READING_FONT_SIZE).line_height(rems(1.625));
    div()
        .id(("markdown-block", index))
        .child(render_flow(
            block,
            document,
            body,
            theme,
            syntax,
            interaction,
        ))
        .into_any_element()
}

fn render_code(
    block: &BlockNode,
    index: usize,
    events: Events<'_>,
    theme: Palette,
    syntax: &Syntax,
    interaction: &Interaction,
) -> AnyElement {
    let mut language = None;
    let mut source = String::new();
    let mut spans = Vec::new();
    for span in events {
        match span.event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                language = info.split_whitespace().next()
            }
            Event::Text(text) => {
                let start = source.len();
                source.push_str(text);
                spans.push((start..source.len(), span.byte_range.clone()));
            }
            _ => {}
        }
    }
    let source = source.strip_suffix('\n').unwrap_or(&source);
    let mut highlights = syntax.highlight((block.id, index), source, theme);
    let found = interaction
        .search
        .as_ref()
        .map(|marks| search::find(source, &spans, &[], &[], marks));
    if let Some(found) = &found {
        highlights = found.highlight(highlights, theme);
    }
    let content: SharedString = source.to_owned().into();
    let (text, hit) = selectable(
        &content,
        highlights,
        interaction.fragments.as_ref(),
        Joiner::Line,
        None,
        &[],
    );
    let record = found
        .zip(interaction.search.as_ref())
        .and_then(|(found, marks)| {
            Some(search::record(
                text.layout().clone(),
                found.current()?,
                marks.hit.clone(),
            ))
        });
    let copy = content.clone();
    div()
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
                .relative()
                .font_family(MONOSPACE)
                .child(text)
                .children(hit)
                .children(record),
        )
        .into_any_element()
}

fn heading(body: Div, level: HeadingLevel) -> Div {
    let size = match level {
        HeadingLevel::H1 => 2.125,
        HeadingLevel::H2 => 1.6875,
        HeadingLevel::H3 => 1.375,
        HeadingLevel::H4 => 1.1875,
        HeadingLevel::H5 => 1.0625,
        HeadingLevel::H6 => 1.,
    };
    body.text_size(rems(size))
        .line_height(rems(size * 1.25))
        .font_weight(FontWeight::SEMIBOLD)
        .when(level == HeadingLevel::H6, |heading| heading.italic())
        .pt_2()
}

fn render_flow(
    block: &BlockNode,
    document: &Document,
    mut body: Div,
    theme: Palette,
    syntax: &Syntax,
    interaction: &Interaction,
) -> Div {
    let mut inline = Inline::new(theme, interaction.rem_size).measured(interaction);
    let mut containers = Vec::new();
    let mut lists = Vec::new();
    let mut markers = Vec::new();
    // Containers beyond `MAX_NESTING`, whose content stays in the last one.
    let mut flattened = 0_usize;
    let mut events = block.events().iter().enumerate();
    while let Some((index, span)) = events.next() {
        match span.event {
            Event::Start(Tag::FootnoteDefinition(label)) => {
                if let Some(note) = document.ast().footnote(label) {
                    body = body
                        .border_t(RULE_WIDTH)
                        .border_color(rgb(theme.border))
                        .pt_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme.accent))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("[{}]", note.number)),
                        );
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                containers.push(inline.append_to(body, ("before-heading", index), interaction));
                body = heading(div(), *level);
            }
            Event::End(TagEnd::Heading(_)) => {
                let content = inline.append_to(body, ("heading", index), interaction);
                body = containers.pop().expect("heading parent").child(content);
            }
            Event::Start(tag @ (Tag::Table(_) | Tag::CodeBlock(_))) => {
                body = inline.append_to(body, ("before-panel", index), interaction);
                let close = tag.to_end();
                let (end, _) = events
                    .find(|(_, event)| matches!(event.event,Event::End(end) if *end == close))
                    .expect("matched panel");
                let panel = block.events().slice(index..=end);
                body = if matches!(tag, Tag::Table(_)) {
                    body.child(render_table(index, panel, document, theme, interaction))
                } else {
                    body.child(render_code(block, index, panel, theme, syntax, interaction))
                };
            }
            _ if matches!(span.event, Event::Rule) || span.html == Some(&InlineHtml::Rule) => {
                body = inline
                    .append_to(body, ("before-rule", index), interaction)
                    .child(div().w_full().h(RULE_WIDTH).bg(rgb(theme.border)).my_3());
            }
            Event::Start(Tag::BlockQuote(_) | Tag::Item) if containers.len() >= MAX_NESTING => {
                body = inline.append_to(body, ("before-flattened", index), interaction);
                flattened += 1;
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::Item) if flattened > 0 => {
                body = inline.append_to(body, ("flattened", index), interaction);
                flattened -= 1;
            }
            Event::TaskListMarker(_) if flattened > 0 => {}
            Event::Start(Tag::BlockQuote(kind)) => {
                let id = ("quote-before", index);
                body = inline.append_to(body, id, interaction);
                containers.push(body);
                body = quote(*kind, theme, interaction);
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                let id = ("quote-end", index);
                body = inline.append_to(body, id, interaction);
                let parent = containers.pop().expect("matched block quote");
                body = parent.child(body);
            }
            Event::Start(Tag::List(start)) => lists.push(*start),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                containers.push(inline.append_to(body, ("before-item", index), interaction));
                body = div().flex_1().min_w_0();
                let task = block
                    .events()
                    .slice(index + 1..)
                    .iter()
                    .find(|span| !matches!(span.event, Event::Start(Tag::Paragraph)))
                    .is_some_and(|span| matches!(span.event, Event::TaskListMarker(_)));
                let label = if let Some(Some(number)) = lists.last_mut() {
                    let label = format!("{number}.");
                    *number = number.saturating_add(1);
                    label
                } else {
                    "•".to_owned()
                };
                markers.push((!task).then(|| div().child(label).into_any_element()));
            }
            Event::End(TagEnd::Item) => {
                let content = inline.append_to(body, ("item", index), interaction);
                let marker = markers.pop().expect("matched item");
                body = containers.pop().expect("item parent").child(
                    div()
                        .flex()
                        .w_full()
                        .gap_2()
                        .py_0p5()
                        .child(div().flex_shrink_0().min_w(rems(0.75)).children(marker))
                        .child(content),
                );
            }
            Event::End(TagEnd::Paragraph) => inline.line_break(),
            Event::TaskListMarker(checked) => {
                let start = inline.text.len();
                inline.push("\u{2003}", false);
                inline.targets.push(Target {
                    text: start..inline.text.len(),
                    source: span.byte_range.clone(),
                    task: Some(*checked),
                    link: false,
                });
                let marker = Interaction {
                    fragments: None,
                    ..interaction.clone()
                };
                let marker = inline.append_to(div(), ("task-marker", index), &marker);
                *markers.last_mut().expect("task in list") = Some(marker.into_any_element());
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                let alt = image_alt(&mut events);
                // Close the text run before the image so prose remains in source order.
                body = inline
                    .append_to(body, ("image-before", index), interaction)
                    .child(
                        html_image::ReaderImage::markdown(
                            span.byte_range.start,
                            image_resource(document.path(), dest_url),
                            alt,
                            title.to_string(),
                            Alignment::None,
                            theme,
                        )
                        .shown(interaction.images.clone()),
                    );
            }
            Event::DisplayMath(latex) => {
                body = inline
                    .append_to(body, ("math-before", index), interaction)
                    .child(math::display(
                        index,
                        latex,
                        span.byte_range.start,
                        theme,
                        interaction,
                    ));
            }
            _ => inline.mapped_event(&span, interaction.live, document),
        }
    }
    inline.append_to(body, "block-text", interaction)
}

/// Consumes the events of an image that has just started and returns its alternative text.
fn image_alt<'a>(events: &mut impl Iterator<Item = (usize, SpannedEvent<'a>)>) -> String {
    let mut alt = String::new();
    let mut depth = 1;
    for (_, span) in events {
        match span.event {
            Event::Start(Tag::Image { .. }) => depth += 1,
            Event::End(TagEnd::Image) => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Event::Text(text)
            | Event::Code(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text) => alt.push_str(text),
            Event::SoftBreak | Event::HardBreak => alt.push(' '),
            _ => {}
        }
    }
    alt
}

fn quote(kind: Option<BlockQuoteKind>, theme: Palette, interaction: &Interaction) -> Div {
    let panel = div().pl_4().pr_2().py_2().rounded_md().border_l(rems(0.25));
    let Some(kind) = kind else {
        let (rule, background) = if theme.is_dark() {
            (theme.muted, theme.surface)
        } else {
            (presentation::QUOTE_RULE, presentation::QUOTE_BACKGROUND)
        };
        return panel.border_color(rgb(rule)).bg(rgb(background));
    };
    let style = presentation::alert(kind);
    let (accent, tint) = if theme.is_dark() {
        (style.dark_accent, style.dark_tint)
    } else {
        (style.accent, style.tint)
    };
    let (label, icon) = match kind {
        BlockQuoteKind::Note => (Message::Note, Icon::Info),
        BlockQuoteKind::Tip => (Message::Tip, Icon::Lightbulb),
        BlockQuoteKind::Important => (Message::Important, Icon::MessageSquareMore),
        BlockQuoteKind::Warning => (Message::Warning, Icon::TriangleAlert),
        BlockQuoteKind::Caution => (Message::Caution, Icon::OctagonAlert),
    };
    panel.border_color(rgb(accent)).bg(rgb(tint)).child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .mb_1()
            .text_sm()
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(accent))
            .child(icon.sized(accent, rems(1.)))
            .child(interaction.i18n.text(label)),
    )
}

fn image_resource(path: Option<&Path>, destination: &str) -> Option<Resource> {
    if let Some((scheme, rest)) = destination.split_once("://") {
        let allowed = ["http", "https"]
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed));
        return (allowed
            && !rest.is_empty()
            && !destination
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
            && !destination.contains('\\'))
        .then(|| Resource::Uri(destination.to_owned().into()));
    }
    image_path(path, destination).map(Resource::from)
}

fn render_table(
    index: usize,
    events: Events<'_>,
    document: &Document,
    theme: Palette,
    interaction: &Interaction,
) -> impl IntoElement {
    let (header, text) = if theme.is_dark() {
        (theme.raised, theme.accent)
    } else {
        (presentation::TABLE_HEADER, presentation::TABLE_TEXT)
    };
    let mut table = div()
        .id(("table", index))
        .border(RULE_WIDTH)
        .rounded_md()
        .border_color(rgb(theme.border))
        .overflow_hidden();
    let mut row = div();
    let mut body = div();
    let mut pictured = false;
    let mut cell = Inline::new(theme, interaction.rem_size).measured(interaction);
    let mut align = &[][..];
    let mut column = 0;
    let mut row_number: usize = 0;
    let mut events = events.iter().enumerate();
    while let Some((event, span)) = events.next() {
        match span.event {
            Event::Start(Tag::Table(alignments)) => align = alignments,
            Event::Start(Tag::TableHead | Tag::TableRow) => {
                row = div().flex().w_full();
                column = 0;
                if matches!(span.event, Event::Start(Tag::TableHead)) {
                    row = row
                        .bg(rgb(header))
                        .text_color(rgb(text))
                        .font_weight(FontWeight::BOLD);
                } else {
                    row = row
                        .border_t(RULE_WIDTH)
                        .border_color(rgb(theme.border))
                        .when(row_number.is_multiple_of(2), |row| {
                            row.bg(rgb(theme.surface))
                        });
                }
            }
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                table = table.child(std::mem::replace(&mut row, div()));
                row_number += 1;
            }
            Event::Start(Tag::TableCell) => {
                cell.align = match align.get(column) {
                    Some(Alignment::Center) => TextAlign::Center,
                    Some(Alignment::Right) => TextAlign::Right,
                    _ => TextAlign::Left,
                };
                if column > 0 {
                    cell.joiner = Joiner::Cell;
                }
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                let alt = image_alt(&mut events);
                let image = html_image::ReaderImage::markdown(
                    span.byte_range.start,
                    image_resource(document.path(), dest_url),
                    alt,
                    title.to_string(),
                    align.get(column).copied().unwrap_or(Alignment::None),
                    theme,
                );
                body = cell
                    .append_to(body, ("table-text", event), interaction)
                    .child(image.shown(interaction.images.clone()));
                pictured = true;
            }
            Event::End(TagEnd::TableCell) => {
                let id = ("table-cell", row_number * align.len() + column);
                let mut text = std::mem::replace(
                    &mut cell,
                    Inline::new(theme, interaction.rem_size).measured(interaction),
                );
                let content = std::mem::replace(&mut body, div());
                let content = if std::mem::take(&mut pictured) {
                    text.append_to(content, id, interaction)
                } else {
                    content.child(text.interactive(id, interaction))
                };
                row = row.child(
                    content
                        .flex_1()
                        .min_w_0()
                        .when(column > 0, |cell| {
                            cell.border_l(RULE_WIDTH).border_color(rgb(theme.border))
                        })
                        .px_3()
                        .py_2()
                        .when(align.get(column) == Some(&Alignment::Center), |cell| {
                            cell.text_center()
                        })
                        .when(align.get(column) == Some(&Alignment::Right), |cell| {
                            cell.text_right()
                        }),
                );
                column += 1;
            }
            _ => cell.mapped_event(&span, interaction.live, document),
        }
    }
    table
}

struct Target {
    text: Range<usize>,
    source: Range<usize>,
    task: Option<bool>,
    link: bool,
}

impl Target {
    /// The source byte under a rendered index, when the text maps one to one.
    fn source_byte(&self, index: Option<usize>) -> usize {
        let relative = if self.text.len() == self.source.len() {
            index.unwrap_or(self.text.start) - self.text.start
        } else {
            0
        };
        self.source.start + relative
    }
}

struct ScriptRun {
    range: Range<usize>,
    style: HighlightStyle,
    superscript: bool,
    code: bool,
    /// The text drawn over spaces reserving its reduced width, or none when the range holds it.
    text: Option<SharedString>,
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
    underline: usize,
    html_code: usize,
    mark: usize,
    script: Vec<InlineStyle>,
    scripts: Vec<ScriptRun>,
    formulas: Vec<math::InlineMath>,
    /// Formulas and scripts copied as their source text.
    sources: Vec<(Range<usize>, SharedString)>,
    /// The alignment of a table cell.
    align: TextAlign,
    /// How the next text joins the previous one when copied.
    joiner: Joiner,
    /// Measures scripts so that they only take their reduced width.
    text_system: Option<std::sync::Arc<gpui::TextSystem>>,
    destination: Option<String>,
    trailing_separator: bool,
    has_explicit_break: bool,
    targets: Vec<Target>,
    links: Vec<links::Link>,
    strikethrough_thickness: Pixels,
    /// The source bytes each piece of text shows, and those of the links around them.
    spans: Vec<search::Span>,
    containers: Vec<search::Span>,
    open_links: Vec<(usize, Range<usize>)>,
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
            underline: 0,
            html_code: 0,
            mark: 0,
            script: Vec::new(),
            scripts: Vec::new(),
            formulas: Vec::new(),
            sources: Vec::new(),
            align: TextAlign::Left,
            joiner: Joiner::Line,
            text_system: None,
            destination: None,
            trailing_separator: false,
            has_explicit_break: false,
            targets: Vec::new(),
            links: Vec::new(),
            strikethrough_thickness: RULE_WIDTH.to_pixels(rem_size),
            spans: Vec::new(),
            containers: Vec::new(),
            open_links: Vec::new(),
        }
    }

    fn measured(mut self, interaction: &Interaction) -> Self {
        self.text_system = Some(interaction.text_system.clone());
        self
    }

    /// The width in ems of `text` drawn as a superscript or subscript, when it can be measured.
    fn script_width(&self, text: &str, code: bool) -> Option<f32> {
        let text_system = self.text_system.as_ref()?;
        let mut font = gpui::font(if code { MONOSPACE } else { INTERFACE_FONT });
        if self.strong > 0 {
            font.weight = FontWeight::SEMIBOLD;
        }
        if self.emphasis > 0 {
            font.style = FontStyle::Italic;
        }
        let font = text_system.resolve_font(&font);
        let size = gpui::px(100.);
        let mut width = Pixels::ZERO;
        for character in text.chars() {
            width += text_system.advance(font, size, character).ok()?.width;
        }
        Some(width / size * SCRIPT_SCALE)
    }

    fn line_break(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
            self.trailing_separator = true;
        }
    }

    fn push(&mut self, text: &str, code: bool) {
        let start = self.text.len();
        self.trailing_separator = false;
        let code = code || self.html_code > 0;
        // A script reserves its reduced width with spaces and the overlay draws its text.
        let script = if self.script.is_empty() || text.contains('\n') {
            None
        } else {
            self.script_width(text, code)
        };
        match script {
            Some(width) => self.text.push_str(&math::placeholder(width)),
            None => self.text.push_str(text),
        }
        if code && script.is_none() {
            self.code_ranges.push(start..self.text.len());
        }
        if self.strong > 0
            || self.emphasis > 0
            || self.link > 0
            || self.strike > 0
            || self.underline > 0
            || self.mark > 0
            || code
            || !self.script.is_empty()
        {
            let range = start..self.text.len();
            let mut style = HighlightStyle {
                font_weight: (self.strong > 0).then_some(FontWeight::SEMIBOLD),
                font_style: (self.emphasis > 0).then_some(FontStyle::Italic),
                color: (self.link > 0 || code).then(|| rgb(self.theme.accent).into()),
                background_color: (code || self.mark > 0).then(|| rgb(self.theme.raised).into()),
                underline: (self.underline > 0).then_some(gpui::UnderlineStyle {
                    thickness: self.strikethrough_thickness,
                    ..Default::default()
                }),
                strikethrough: (self.strike > 0).then_some(gpui::StrikethroughStyle {
                    thickness: self.strikethrough_thickness,
                    color: None,
                }),
                ..Default::default()
            };
            if let Some(kind) = self.script.last() {
                let replaced = script.map(|_| SharedString::from(text.to_owned()));
                if let Some(text) = &replaced {
                    self.sources.push((range.clone(), text.clone()));
                }
                self.scripts.push(ScriptRun {
                    range: range.clone(),
                    style,
                    superscript: *kind == InlineStyle::Superscript,
                    code,
                    text: replaced,
                });
                // Text styles blend highlight colours, so only fading hides the full-size glyphs.
                style.color = None;
                style.fade_out = Some(1.);
                style.underline = None;
                style.strikethrough = None;
            }
            self.highlights.push((range, style));
        }
    }

    fn event(&mut self, event: &Event<'_>) {
        match event {
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                self.push(text, false)
            }
            Event::Code(text) => self.push(text, true),
            Event::InlineMath(latex) => self.math(latex, false),
            // Only table cells keep display formulas in their text.
            Event::DisplayMath(latex) => self.math(latex, true),
            Event::SoftBreak if !self.text.ends_with('\n') => self.push(" ", false),
            Event::HardBreak => self.explicit_break(),
            Event::Start(Tag::Strong) => self.strong += 1,
            Event::End(TagEnd::Strong) => self.strong = self.strong.saturating_sub(1),
            Event::Start(Tag::Emphasis) => self.emphasis += 1,
            Event::End(TagEnd::Emphasis) => self.emphasis = self.emphasis.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => {
                self.link += 1;
                self.destination = Some(dest_url.to_string());
            }
            Event::End(TagEnd::Link) => {
                self.link = self.link.saturating_sub(1);
                self.destination = None;
            }
            Event::Start(Tag::Strikethrough) => self.strike += 1,
            Event::End(TagEnd::Strikethrough) => self.strike = self.strike.saturating_sub(1),
            _ => {}
        }
    }

    /// Reserves the width of a formula, or shows its source when Typst cannot typeset it.
    fn math(&mut self, latex: &str, display: bool) {
        let source = math::source(latex, display);
        let start = self.text.len();
        match mden_math::render(latex, false) {
            Ok(formula) => {
                self.trailing_separator = false;
                self.text
                    .push_str(&math::placeholder(formula.width * mden_math::SCALE));
                let range = start..self.text.len();
                self.formulas.push(math::InlineMath {
                    range: range.clone(),
                    formula,
                    color: (self.link > 0).then(|| rgb(self.theme.accent).into()),
                });
                self.sources.push((range, source));
            }
            Err(_) => {
                self.push(&source, true);
                // Highlights must not overlap: recolour the one `push` gave the source.
                if mden_math::ENABLED
                    && let Some((range, style)) = self.highlights.last_mut()
                    && range.start == start
                {
                    style.color = Some(rgb(self.theme.danger).into());
                }
            }
        }
    }

    fn explicit_break(&mut self) {
        self.text.push('\n');
        self.trailing_separator = false;
        self.has_explicit_break = true;
    }

    fn html_style(&mut self, style: InlineStyle, open: bool) {
        let count = match style {
            InlineStyle::Strong => &mut self.strong,
            InlineStyle::Emphasis => &mut self.emphasis,
            InlineStyle::Strike => &mut self.strike,
            InlineStyle::Underline => &mut self.underline,
            InlineStyle::Code | InlineStyle::Keyboard => &mut self.html_code,
            InlineStyle::Mark => &mut self.mark,
            InlineStyle::Subscript | InlineStyle::Superscript => {
                if open {
                    self.script.push(style);
                } else {
                    self.script.pop();
                }
                return;
            }
        };
        if open {
            *count += 1;
        } else {
            *count = count.saturating_sub(1);
        }
    }

    fn mapped_event(&mut self, span: &SpannedEvent<'_>, live: bool, document: &Document) {
        let start = self.text.len();
        match span.event {
            Event::Start(Tag::Link { .. }) => {
                self.open_links.push((start, span.byte_range.clone()))
            }
            Event::End(TagEnd::Link) => {
                if let Some((text, source)) = self.open_links.pop() {
                    self.containers.push((text..start, source));
                }
            }
            _ => {}
        }
        if let Event::FootnoteReference(label) = &span.event
            && let Some(note) = document.ast().footnote(label)
        {
            self.link += 1;
            self.html_style(InlineStyle::Superscript, true);
            self.push(&note.number.to_string(), false);
            self.html_style(InlineStyle::Superscript, false);
            self.link -= 1;
            let range = start..self.text.len();
            if let Some(index) = note.definition {
                self.links.push(links::Link {
                    range: range.clone(),
                    destination: format!("[^{label}]").into(),
                    action: Some(LinkAction::Footnote(
                        document.ast().blocks[index].line_range.start,
                    )),
                });
            }
            self.spans.push((range.clone(), span.byte_range.clone()));
            self.targets.push(Target {
                text: range,
                source: span.byte_range.clone(),
                task: None,
                link: note.definition.is_some(),
            });
            return;
        }
        match &span.html {
            Some(InlineHtml::Break) => self.explicit_break(),
            Some(InlineHtml::Rule) => self.line_break(),
            Some(InlineHtml::Start(style)) => self.html_style(*style, true),
            Some(InlineHtml::End(style)) => self.html_style(*style, false),
            Some(InlineHtml::Anchor(_) | InlineHtml::Omit) => {}
            None => self.event(span.event),
        }
        if start == self.text.len() {
            return;
        }
        self.spans
            .push((start..self.text.len(), span.byte_range.clone()));
        let mut clickable = false;
        if let Some(destination) = self.destination.as_deref() {
            let range = start..self.text.len();
            if let Some(previous) = self.links.last_mut()
                && previous.range.end == start
                && previous.destination.as_ref() == destination
            {
                previous.range.end = range.end;
                clickable = previous.action.is_some();
            } else {
                let action = LinkAction::parse(destination, live, document.path().is_some());
                clickable = action.is_some();
                self.links.push(links::Link {
                    range,
                    destination: destination.to_owned().into(),
                    action,
                });
            }
        }
        if live || clickable {
            self.targets.push(Target {
                text: start..self.text.len(),
                source: span.byte_range.clone(),
                task: None,
                link: clickable,
            });
        }
    }

    fn append_to(
        &mut self,
        body: Div,
        id: impl Into<gpui::ElementId>,
        interaction: &Interaction,
    ) -> Div {
        let text = Self {
            text: std::mem::take(&mut self.text),
            highlights: std::mem::take(&mut self.highlights),
            code_ranges: std::mem::take(&mut self.code_ranges),
            scripts: std::mem::take(&mut self.scripts),
            formulas: std::mem::take(&mut self.formulas),
            sources: std::mem::take(&mut self.sources),
            trailing_separator: std::mem::take(&mut self.trailing_separator),
            has_explicit_break: std::mem::take(&mut self.has_explicit_break),
            targets: std::mem::take(&mut self.targets),
            links: std::mem::take(&mut self.links),
            spans: std::mem::take(&mut self.spans),
            containers: std::mem::take(&mut self.containers),
            align: self.align,
            joiner: self.joiner,
            theme: self.theme,
            strikethrough_thickness: self.strikethrough_thickness,
            ..Self::new(self.theme, interaction.rem_size)
        };
        self.open_links.clear();
        // Formulas and scripts are painted over spaces.
        let shown = !text.text.trim().is_empty()
            || !text.formulas.is_empty()
            || !text.scripts.is_empty()
            || !text.targets.is_empty()
            || text.has_explicit_break;
        if !shown {
            return body;
        }
        self.joiner = Joiner::Line;
        body.child(text.interactive(id, interaction))
    }

    fn interactive(
        mut self,
        id: impl Into<gpui::ElementId>,
        interaction: &Interaction,
    ) -> AnyElement {
        if self.trailing_separator {
            self.text.pop();
        }
        self.highlights.retain_mut(|(range, _)| {
            range.end = range.end.min(self.text.len());
            range.start < range.end
        });
        let found = interaction.search.as_ref().map(|marks| {
            search::find(
                &self.text,
                &self.spans,
                &self.containers,
                &self.sources,
                marks,
            )
        });
        if let Some(found) = &found {
            self.highlights = found.highlight(std::mem::take(&mut self.highlights), self.theme);
        }
        let len = self.text.len();
        let content: SharedString = self.text.into();
        let links: selection::Links = self
            .links
            .iter()
            .map(|link| (link.range.clone(), link.destination.clone()))
            .collect();
        let (text, hit) = selectable(
            &content,
            self.highlights,
            interaction.fragments.as_ref(),
            self.joiner,
            Some(links),
            &self.sources,
        );
        let text =
            text.with_font_family_overrides(self.code_ranges.into_iter().filter_map(|range| {
                let end = range.end.min(len);
                (range.start < end).then(|| (range.start..end, MONOSPACE.into()))
            }));
        let current = found.and_then(|found| found.current());
        if hit.is_none()
            && current.is_none()
            && self.targets.is_empty()
            && self.scripts.is_empty()
            && self.formulas.is_empty()
            && self.links.is_empty()
        {
            return text.into_any_element();
        }
        let layout = text.layout().clone();
        let record = current
            .zip(interaction.search.as_ref())
            .map(|(range, marks)| search::record(layout.clone(), range, marks.hit.clone()));
        #[cfg(test)]
        let probe = paint_probe::targets(&layout, &self.targets);
        let interaction = interaction.clone();
        let tasks: Vec<_> = self
            .targets
            .iter()
            .filter_map(|target| Some((target.text.start, target.task?)))
            .collect();
        let targets: Rc<[Target]> = self.targets.into();
        let text = div()
            .id(id)
            .relative()
            .child(text)
            .children(hit)
            .children(record)
            .when(!self.scripts.is_empty(), |text| {
                text.child(script_overlay(layout.clone(), content, self.scripts))
            })
            .when(!self.formulas.is_empty(), |text| {
                text.child(math::overlay(layout.clone(), self.formulas))
            })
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
            })
            .when(!self.links.is_empty(), |text| {
                text.child(links::overlay(
                    layout.clone(),
                    self.links,
                    self.theme,
                    interaction.clone(),
                ))
            });
        #[cfg(test)]
        let text = text.child(probe);
        let live = interaction.live;
        let align = self.align;
        let secondary = (interaction.clone(), layout.clone(), targets.clone());
        text.when(live, |text| {
            // Opens the editor menu with the caret under the pointer.
            text.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                let (interaction, layout, targets) = &secondary;
                let Ok(index) = position::index_for_position(layout, event.position, align) else {
                    return;
                };
                let Some(target) = targets
                    .iter()
                    .find(|target| target.task.is_none() && target.text.contains(&index))
                else {
                    return;
                };
                interaction.editor.update(cx, |source, cx| {
                    if source.document().revision() == interaction.revision {
                        source.activate_at(target.source_byte(Some(index)), window, cx);
                        source.open_editor_menu(event.position, cx);
                    }
                });
                cx.stop_propagation();
            })
        })
        .on_click(move |event, window, cx| {
            let position = event.position();
            let index = position::index_for_position(&layout, position, align).ok();
            let Some(target) = targets.iter().find(|target| {
                if target.task.is_some() {
                    checkbox_bounds(&layout, target.text.start, window)
                        .is_some_and(|bounds| bounds.contains(&position))
                } else if target.link {
                    // The link overlay uses the bounds of the shaped and aligned text.
                    false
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
                    source.activate_at(target.source_byte(index), window, cx);
                }
                cx.stop_propagation();
            });
        })
        .into_any_element()
    }
}

impl Interaction {
    fn follow_link(&self, link: &LinkAction, cx: &mut App) {
        self.editor.update(cx, |source, cx| {
            if source.document().revision() != self.revision {
                return;
            }
            // Selecting text inside a link does not follow it.
            if !self.live
                && source
                    .reader_selection
                    .range(source.reader_revision())
                    .is_some()
            {
                return;
            }
            match link {
                LinkAction::Footnote(line) => cx.emit(NavigateToLine(*line)),
                LinkAction::Anchor(name) => {
                    if let Some(line) = source.document().ast().anchor_line(name) {
                        cx.emit(NavigateToLine(line));
                    }
                }
                LinkAction::External(url) => cx.open_url(url),
                LinkAction::Local { path, fragment } => {
                    if let Some(base) = source.document().path().and_then(Path::parent) {
                        cx.emit(OpenMarkdownLink {
                            path: base.join(path),
                            fragment: fragment.clone(),
                        });
                    }
                }
            }
            cx.stop_propagation();
        });
    }
}

fn script_overlay(layout: TextLayout, text: SharedString, runs: Vec<ScriptRun>) -> AnyElement {
    canvas(
        |_, window: &mut Window, _| window.text_style(),
        move |_, base, window, cx| {
            let line_height = layout.line_height();
            let font_size = base.font_size.to_pixels(window.rem_size());
            let position_for_index =
                |index| position::position_for_index(&layout, index, base.text_align);
            for run in &runs {
                let mut style = base.clone().highlight(run.style);
                if run.code {
                    style.font_family = MONOSPACE.into();
                }
                let shift = font_size * if run.superscript { -0.22 } else { 0.23 };
                if let Some(script) = &run.text {
                    let Some(start) = position_for_index(run.range.start) else {
                        continue;
                    };
                    let line = window.text_system().shape_line(
                        script.clone(),
                        font_size * SCRIPT_SCALE,
                        &[style.to_run(script.len())],
                        None,
                    );
                    // Centre the text on the reserved spaces unless a line wraps inside them.
                    let left = match position_for_index(run.range.end) {
                        Some(end) if end.y == start.y => {
                            start.x + (end.x - start.x - line.width) / 2.
                        }
                        _ => start.x,
                    };
                    let position = point(left, start.y + shift);
                    let _ = line.paint(position, line_height, TextAlign::Left, None, window, cx);
                    continue;
                }
                for (offset, cluster) in text[run.range.clone()].grapheme_indices(true) {
                    if cluster.contains('\n') {
                        continue;
                    }
                    let Some(mut position) = position_for_index(run.range.start + offset) else {
                        continue;
                    };
                    position.y += shift;
                    let line = window.text_system().shape_line(
                        cluster.to_owned().into(),
                        font_size * SCRIPT_SCALE,
                        &[style.to_run(cluster.len())],
                        None,
                    );
                    let _ = line.paint(position, line_height, TextAlign::Left, None, window, cx);
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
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

#[cfg(test)]
mod tests {
    use gpui::TextStyle;

    use super::*;

    #[test]
    fn scripts_hide_their_full_size_glyphs_under_the_overlay()
    -> Result<(), Box<dyn std::error::Error>> {
        let theme = crate::Themes::load()?.light;
        let mut inline = Inline::new(theme, DEFAULT_REM_SIZE);
        inline.push("x", false);
        inline.html_style(InlineStyle::Superscript, true);
        inline.push("2", false);
        inline.html_style(InlineStyle::Superscript, false);
        let (range, style) = inline.highlights.last().ok_or("no highlight")?;
        assert_eq!(&inline.text[range.clone()], "2");
        assert_eq!(TextStyle::default().highlight(*style).color.a, 0.);
        assert_eq!(inline.scripts.len(), 1);
        Ok(())
    }
}
