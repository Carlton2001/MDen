use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui::{
    AnyElement, Bounds, Context, Pixels, Task, Window, anchored, deferred, div, prelude::*, rems,
    rgb,
};
use mden_core::{Document, Events};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};

use crate::{
    dimensions::RULE_WIDTH,
    files::{FileIndex, fuzzy_score},
    i18n::{I18n, Message},
};

use super::{EditorLayout, SourceEditor, markdown::container_indent};

const MAX_SUGGESTIONS: usize = 8;
const DESTINATION_ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'.')
    .remove(b'-')
    .remove(b'_')
    .remove(b'~');

type WorkspaceFiles = (PathBuf, Rc<FileIndex>);

pub(super) struct Completion {
    enabled: bool,
    files: Option<WorkspaceFiles>,
    pairs: Vec<Pair>,
    pending: Option<Task<()>>,
    menu: Option<Menu>,
    anchor: Option<Bounds<Pixels>>,
}

impl Default for Completion {
    fn default() -> Self {
        Self {
            enabled: true,
            files: None,
            pairs: Vec::new(),
            pending: None,
            menu: None,
            anchor: None,
        }
    }
}

impl Completion {
    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(super) fn dismiss(&mut self) {
        self.menu = None;
        self.pending = None;
        self.anchor = None;
    }

    pub(super) fn reset(&mut self) {
        self.dismiss();
        self.pairs.clear();
    }

    pub(super) fn edit(&mut self, start: usize, old_end: usize, new_end: usize) {
        self.pairs.retain_mut(|pair| {
            if old_end <= pair.range.start {
                pair.range =
                    pair.range.start - old_end + new_end..pair.range.end - old_end + new_end;
            } else if start >= pair.range.end {
                return true;
            } else if start >= pair.range.start + pair.open.len() && old_end <= pair.close_start() {
                pair.range.end = pair.range.end - old_end + new_end;
            } else {
                return false;
            }
            true
        });
    }
}

pub(super) struct Pair {
    range: Range<usize>,
    open: &'static str,
    close: &'static str,
}

impl Pair {
    fn close_start(&self) -> usize {
        self.range.end - self.close.len()
    }

    fn empty_at(&self, caret: usize) -> bool {
        self.close_start() == caret && self.range.start + self.open.len() == caret
    }
}

pub(super) fn opening_pair(document: &Document, caret: usize, typed: &str) -> Option<Pair> {
    let rope = document.rope();
    let (open, close) = match typed {
        "*" => ("**", "**"),
        "~" => ("~~", "~~"),
        "`" => ("`", "`"),
        "[" => ("[", "]"),
        "(" => ("(", ")"),
        _ => return None,
    };
    let start = caret.checked_sub(open.len() - typed.len())?;
    if rope.get_byte_slice(start..caret)? != open[..open.len() - typed.len()] {
        return None;
    }
    let mut before = rope.chars_at(rope.byte_to_char(start));
    before.reverse();
    let previous = before.next();
    let left_boundary = if typed == "(" {
        previous == Some(']')
    } else if typed == "[" {
        previous != Some('\\')
    } else {
        previous
            .is_none_or(|character| character.is_whitespace() || "!([{>\"'«“‘".contains(character))
    };
    let right_boundary = rope
        .chars_at(rope.byte_to_char(caret))
        .next()
        .is_none_or(|character| character.is_whitespace() || ")]},.!?;:\"'»”’".contains(character));
    (left_boundary && right_boundary && markdown_at(document, start)).then_some(Pair {
        range: start..caret + typed.len() + close.len(),
        open,
        close,
    })
}

fn markdown_at(document: &Document, byte: usize) -> bool {
    let rope = document.rope();
    let eof = byte == rope.len_bytes() && byte > 0;
    let ast = document.ast();
    !ast.frontmatter
        .as_ref()
        .is_some_and(|matter| matter.byte_range.contains(&byte))
        && !ast
            .block_at_byte(if eof { byte - 1 } else { byte })
            .is_some_and(|block| {
                block.events().iter().enumerate().any(|(index, span)| {
                    if span.byte_range.contains(&byte) {
                        return matches!(
                            span.event,
                            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock)
                                | Event::Code(_)
                                | Event::InlineHtml(_)
                        );
                    }
                    if !eof || span.byte_range.end != byte {
                        return false;
                    }
                    let same_line = rope.byte_to_line(byte - 1) == rope.byte_to_line(byte);
                    match span.event {
                        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) => {
                            same_line || !ends_with_fence(document, block.events().slice(index..))
                        }
                        Event::Start(Tag::CodeBlock(CodeBlockKind::Indented) | Tag::HtmlBlock) => {
                            same_line
                        }
                        _ => false,
                    }
                })
            })
}

fn ends_with_fence(document: &Document, events: Events<'_>) -> bool {
    let rope = document.rope();
    let Some(fence) = events.first().map(|span| span.byte_range) else {
        return false;
    };
    let opener_end = rope.line_to_byte(rope.byte_to_line(fence.start) + 1);
    // Code text spans include any fence-like lines that the parser treated as literal.
    let body_end = events
        .slice(1..)
        .iter()
        .take_while(|span| !matches!(span.event, Event::End(TagEnd::CodeBlock)))
        .last()
        .map_or(opener_end, |span| span.byte_range.end);
    rope.get_byte_slice(body_end..fence.end)
        .is_some_and(|tail| tail.chars().any(|character| matches!(character, '`' | '~')))
}

enum BlockTemplate {
    Fence { indent: String, marker: String },
    Table(Range<usize>),
}

fn block_template(document: &Document, caret: usize) -> Option<BlockTemplate> {
    let rope = document.rope();
    let row = rope.byte_to_line(caret);
    let line_start = rope.line_to_byte(row);
    let line = rope.line(row).to_string();
    let line = line.trim_end_matches(['\r', '\n']);
    let table = line.trim_end_matches([' ', '\t']) == "||";
    if caret != line_start + line.len()
        || (!table && !line.contains("```") && !line.contains("~~~"))
    {
        return None;
    }
    let content = line.trim_start_matches([' ', '\t']);
    let block = document.ast().block_at_byte(caret - content.len())?;
    if table
        && markdown_at(document, line_start)
        && !block.events().iter().any(|span| {
            matches!(span.event, Event::Start(Tag::Table(_)))
                && span.byte_range.contains(&line_start)
        })
    {
        return Some(BlockTemplate::Table(line_start..caret));
    }

    let index = block.events().iter().position(|span| {
        matches!(
            span.event,
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))
        ) && (line_start..caret).contains(&span.byte_range.start)
    })?;
    let fence = block.events().get(index)?;
    let opening = line
        .get(fence.byte_range.start - line_start..)?
        .trim_start_matches([' ', '\t']);
    let marker = opening.chars().next()?;
    let width = opening
        .chars()
        .take_while(|&character| character == marker)
        .count();
    if ends_with_fence(document, block.events().slice(index..)) {
        // The closing fence belongs to a block further down when that block opens in this one.
        let opens = |line: usize| {
            let line = rope.line(line).to_string();
            let line = line.trim_start_matches([' ', '\t', '>']);
            let info = line.trim_start_matches(marker);
            line.len() - info.len() >= width && !info.trim().is_empty() && !info.contains('`')
        };
        let last = rope.byte_to_line(fence.byte_range.end.saturating_sub(1));
        if !(row + 1..last).any(opens) {
            return None;
        }
    }
    let prefix = &line[..line.len() - opening.len()];
    Some(BlockTemplate::Fence {
        indent: container_indent(prefix),
        marker: marker.to_string().repeat(width),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Image,
    Heading,
    Footnote,
    Reference,
}

struct Request {
    kind: Kind,
    query: String,
    range: Range<usize>,
    closer: char,
    has_closer: bool,
    trailing_title: bool,
}

impl Request {
    fn at(document: &Document, caret: usize) -> Option<Self> {
        let rope = document.rope();
        let row = rope.byte_to_line(caret);
        let line_start = rope.line_to_byte(row);
        let line = rope.line(row).to_string();
        let line = line.trim_end_matches(['\r', '\n']);
        let (before, after) = line.split_at_checked(caret - line_start)?;
        let (kind, start, closer) = if let Some((head, query)) = before.rsplit_once("](")
            && let Some(label) = head.rfind('[')
            && !head[..label].ends_with('\\')
            && !query.contains(['(', ')', '[', ']', '<', '>', ':', '?'])
            && !query.starts_with('/')
            && !query.contains(" \"")
            && !query.contains(" '")
        {
            let kind = if query.starts_with('#') {
                Kind::Heading
            } else if head[..label].ends_with('!') {
                Kind::Image
            } else {
                Kind::File
            };
            if kind != Kind::Heading && query.contains('#') {
                return None;
            }
            (kind, head.len() + 2, ')')
        } else {
            let bracket = before.rfind('[')?;
            let label = &before[bracket + 1..];
            if label.contains(']') || before[..bracket].ends_with('\\') {
                return None;
            }
            if label.starts_with('^') {
                (Kind::Footnote, bracket + 2, ']')
            } else if before[..bracket].ends_with(']') {
                (Kind::Reference, bracket + 1, ']')
            } else {
                return None;
            }
        };
        if !markdown_at(document, line_start + start.saturating_sub(1)) {
            return None;
        }
        // If a matching closer is already on this line, replace the whole token.
        let tail = after
            .find(closer)
            .filter(|&end| !after[..end].contains(['[', '(', ')', ']', '\t']));
        let title = tail.filter(|_| closer == ')').and_then(|end| {
            after[..end].char_indices().find_map(|(index, character)| {
                (character.is_whitespace()
                    && after[index..end].trim_start().starts_with(['\'', '"']))
                .then_some(index)
            })
        });
        Some(Self {
            kind,
            query: before[start..].to_owned(),
            range: line_start + start..caret + title.or(tail).unwrap_or(0),
            closer,
            has_closer: tail.is_some() && title.is_none(),
            trailing_title: title.is_some(),
        })
    }
}

struct Suggestion {
    label: String,
    value: String,
    directory: bool,
}

impl Suggestion {
    fn text(label: &str, value: String) -> Self {
        Self {
            label: label.to_owned(),
            value,
            directory: false,
        }
    }
}

struct Menu {
    request: Request,
    items: Vec<Suggestion>,
    selected: usize,
}

fn ranked(mut items: Vec<Suggestion>, query: &str) -> Vec<Suggestion> {
    let query = query.to_lowercase();
    let mut seen = std::collections::HashSet::new();
    items.retain(|item| seen.insert(item.value.clone()));
    let mut matched: Vec<_> = items
        .into_iter()
        .filter_map(|item| {
            let label = item.label.to_lowercase();
            let value = item.value.to_lowercase();
            let score = if query.is_empty() {
                0
            } else {
                let score = fuzzy_score(&label, &query).or_else(|| fuzzy_score(&value, &query))?;
                score
                    + if label.starts_with(&query) || value.starts_with(&query) {
                        100
                    } else {
                        0
                    }
            };
            Some((score, item))
        })
        .collect();
    matched.sort_by(|(a, first), (b, second)| b.cmp(a).then(first.label.cmp(&second.label)));
    matched
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, item)| item)
        .collect()
}

fn document_suggestions(document: &Document, request: &Request) -> Vec<Suggestion> {
    let ast = document.ast();
    let items = match request.kind {
        Kind::Heading => ast
            .outline
            .iter()
            .map(|heading| Suggestion::text(&heading.title, format!("#{}", heading.anchor)))
            .chain(ast.named_anchors.keys().map(|name| {
                const FRAGMENT: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
                    .add(b'#')
                    .add(b'%')
                    .add(b'(')
                    .add(b')')
                    .add(b'\\')
                    .add(b'<')
                    .add(b'>');
                let fragment = percent_encoding::utf8_percent_encode(name, FRAGMENT);
                Suggestion::text(name, format!("#{fragment}"))
            }))
            .collect(),
        Kind::Footnote => ast
            .blocks
            .iter()
            .flat_map(|block| block.events())
            .filter_map(|span| match span.event {
                Event::Start(Tag::FootnoteDefinition(label)) => {
                    Some(Suggestion::text(label, label.to_string()))
                }
                _ => None,
            })
            .collect(),
        Kind::Reference => ast
            .link_references
            .iter()
            .map(|label| Suggestion::text(label, label.clone()))
            .collect(),
        _ => Vec::new(),
    };
    ranked(items, request.query.trim_start_matches('#'))
}

fn destination(path: &Path) -> Option<String> {
    let path = path
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()?
        .join("/");
    Some(utf8_percent_encode(&path, DESTINATION_ENCODE).to_string())
}

fn relative_path(base: &Path, target: &Path) -> Option<PathBuf> {
    let base: Vec<_> = base.components().collect();
    let target: Vec<_> = target.components().collect();
    let common = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return None;
    }
    Some(
        std::iter::repeat_n(std::ffi::OsStr::new(".."), base.len() - common)
            .chain(target[common..].iter().map(|part| part.as_os_str()))
            .collect(),
    )
}

fn file_suggestion(path: &Path, directory: bool) -> Option<Suggestion> {
    let mut label = path.to_str()?.to_owned();
    if cfg!(windows) {
        label = label.replace('\\', "/");
    }
    let mut value = destination(path)?;
    if directory {
        label.push('/');
        value.push('/');
    }
    Some(Suggestion {
        label,
        value,
        directory,
    })
}

fn directory_suggestions(
    base: &Path,
    path: &Path,
    source: Option<&Path>,
    image: bool,
) -> Vec<Suggestion> {
    fs::read_dir(base.join(path))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let kind = entry.file_type().ok()?;
            let relative = path.join(entry.file_name());
            if entry.file_name().to_str()?.starts_with('.')
                || source == Some(entry.path().as_path())
            {
                return None;
            }
            let image_path = || {
                image::ImageFormat::from_path(&relative).is_ok()
                    || relative
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
            };
            if kind.is_dir() || (kind.is_file() && (!image || image_path())) {
                file_suggestion(&relative, kind.is_dir())
            } else {
                None
            }
        })
        .collect()
}

impl SourceEditor {
    pub(super) fn complete_block(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.completion.enabled() {
            return false;
        }
        match block_template(&self.document, self.caret) {
            Some(BlockTemplate::Fence { indent, marker }) => {
                let inner_line = format!("\n{indent}");
                let caret = self.caret + self.document.line_ending().normalize(&inner_line).len();
                let text = format!("{inner_line}\n{indent}{marker}");
                self.replace_at(self.caret..self.caret, &text, Some(caret), window, cx);
            }
            Some(BlockTemplate::Table(range)) => self.expand_table_template(range, window, cx),
            None => return false,
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn completion_anchor(&self) -> Option<Bounds<Pixels>> {
        self.completion.anchor
    }

    pub(crate) fn configure_completion(
        &mut self,
        enabled: bool,
        files: Option<WorkspaceFiles>,
        cx: &mut Context<Self>,
    ) {
        if self.completion.enabled != enabled {
            self.completion.enabled = enabled;
            self.completion.reset();
            cx.notify();
        }
        self.completion.files = files;
    }

    pub(super) fn paired_input(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let caret = self.caret;
        if let Some(index) = self.completion.pairs.iter().rposition(|pair| {
            (pair.close_start()..pair.range.end).contains(&caret) && pair.close.starts_with(text)
        }) {
            let pair = &self.completion.pairs[index];
            // Permit `***`, `~~~` and runs of backticks for fences and literal Markdown.
            if pair.open == pair.close && pair.empty_at(caret) {
                let pair = self.completion.pairs.remove(index);
                self.replace(caret..pair.range.end, text, window, cx);
            } else {
                if caret + text.len() == pair.range.end {
                    self.completion.pairs.remove(index);
                }
                self.choose(caret + text.len(), false, window, cx);
            }
        } else if let Some(pair) = opening_pair(&self.document, caret, text) {
            self.replace_at(
                caret..caret,
                &format!("{text}{}", pair.close),
                Some(caret + text.len()),
                window,
                cx,
            );
            self.completion.pairs.push(pair);
        } else {
            return false;
        }
        true
    }

    pub(super) fn empty_pair(&self) -> Option<Range<usize>> {
        self.completion
            .pairs
            .iter()
            .rev()
            .find(|pair| pair.empty_at(self.caret))
            .map(|pair| pair.range.clone())
    }

    pub(super) fn refresh_completion(&mut self, cx: &mut Context<Self>) {
        self.completion.dismiss();
        if self.query || !self.completion.enabled || !self.selection().is_empty() {
            return;
        }
        let Some(request) = Request::at(&self.document, self.caret) else {
            return;
        };
        if !matches!(request.kind, Kind::File | Kind::Image) {
            let items = document_suggestions(&self.document, &request);
            self.show_completion(request, items, cx);
            return;
        }
        let source = self.document.path().map(Path::to_owned);
        let workspace = self.completion.files.as_ref();
        let Some(base) = source
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| workspace.map(|(root, _)| root.as_path()))
            .map(Path::to_owned)
        else {
            return;
        };
        let query = percent_decode_str(&request.query)
            .decode_utf8_lossy()
            .into_owned();
        if query.starts_with(['/', '\\']) || query.contains([':', '\\']) {
            return;
        }
        let typed_directory = query
            .rsplit_once('/')
            .map_or("", |(directory, _)| directory);
        let directory = if request.kind == Kind::Image && !query.contains('/') {
            self.assets_dir.clone()
        } else {
            PathBuf::from(typed_directory)
        };
        let indexed = workspace
            .filter(|_| request.kind == Kind::File && !query.contains('/'))
            .map(|(root, index)| {
                index
                    .search(&query)
                    .into_iter()
                    .filter_map(|i| {
                        let target = root.join(&index.paths[i]);
                        if source.as_ref() == Some(&target) {
                            return None;
                        }
                        file_suggestion(&relative_path(&base, &target)?, false)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        self.completion.pending = Some(cx.spawn(async move |editor, cx| {
            let image = request.kind == Kind::Image;
            let items = cx
                .background_spawn(async move {
                    let mut items =
                        directory_suggestions(&base, &directory, source.as_deref(), image);
                    items.extend(indexed);
                    ranked(items, &query)
                })
                .await;
            let _ = editor.update(cx, |editor, cx| {
                editor.completion.pending = None;
                editor.show_completion(request, items, cx);
            });
        }));
    }

    fn show_completion(
        &mut self,
        request: Request,
        items: Vec<Suggestion>,
        cx: &mut Context<Self>,
    ) {
        if !items.is_empty() {
            self.completion.menu = Some(Menu {
                request,
                items,
                selected: 0,
            });
            cx.notify();
        }
    }

    fn accept_completion(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.completion.menu.take() else {
            return;
        };
        let Some(item) = menu.items.get(index) else {
            return;
        };
        let mut range = menu.request.range;
        let mut replacement = item.value.clone();
        if !item.directory && !menu.request.trailing_title {
            range.end += usize::from(menu.request.has_closer);
            replacement.push(menu.request.closer);
        }
        self.replace(range, &replacement, window, cx);
        if item.directory {
            self.refresh_completion(cx);
        }
    }

    pub(super) fn completion_key(
        &mut self,
        event: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.modifiers != gpui::Modifiers::none() {
            return false;
        }
        if event.key == "escape" && self.completion.pending.is_some() {
            self.completion.dismiss();
            cx.notify();
            return true;
        }
        let Some(menu) = self.completion.menu.as_mut() else {
            return false;
        };
        match event.key.as_str() {
            "up" => menu.selected = menu.selected.saturating_sub(1),
            "down" => menu.selected = (menu.selected + 1).min(menu.items.len() - 1),
            "tab" => {
                let index = menu.selected;
                self.accept_completion(index, window, cx);
            }
            "escape" => self.completion.dismiss(),
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn position_completion(&mut self, layout: &EditorLayout, cx: &mut Context<Self>) {
        if self.completion.menu.is_none() {
            return;
        }
        let anchor = layout
            .lines
            .iter()
            .find(|line| line.visual_row == layout.caret_row)
            .and_then(|line| {
                let origin = gpui::point(line.x(self.caret), line.origin.y);
                layout
                    .bounds
                    .contains(&origin)
                    .then(|| Bounds::new(origin, gpui::size(Pixels::ZERO, layout.line_height)))
            });
        if self.completion.anchor != anchor {
            self.completion.anchor = anchor;
            let editor = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = editor.update(cx, |_, cx| cx.notify());
            });
        }
    }

    pub(super) fn completion_popup(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.completion.menu.as_ref()?;
        let target = self.completion.anchor?;
        if !self.focus.is_focused(window) {
            return None;
        }
        let theme = self.theme;
        let mut panel = div()
            .id("markdown-completion")
            .role(gpui::Role::ListBox)
            .aria_label(I18n::get(cx).text(Message::MarkdownSuggestions))
            .occlude()
            .min_w(rems(12.))
            .max_w(rems(26.))
            .border(RULE_WIDTH)
            .border_color(rgb(theme.border))
            .rounded_md()
            .shadow_md()
            .bg(rgb(theme.surface))
            .p_1()
            .text_sm();
        for (index, item) in menu.items.iter().enumerate() {
            panel = panel.child(
                div()
                    .id(("completion", index))
                    .role(gpui::Role::ListBoxOption)
                    .aria_selected(index == menu.selected)
                    .h(rems(1.75))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(index == menu.selected, |row| {
                        row.bg(rgb(theme.raised)).text_color(rgb(theme.accent))
                    })
                    .hover(move |row| row.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |editor, _, window, cx| {
                        editor.accept_completion(index, window, cx)
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(item.label.clone()),
                    )
                    .when(menu.request.kind == Kind::Heading, |row| {
                        row.child(
                            div()
                                .max_w(rems(10.))
                                .truncate()
                                .text_xs()
                                .text_color(rgb(theme.muted))
                                .child(item.value.clone()),
                        )
                    }),
            );
        }
        let height = rems(menu.items.len() as f32 * 1.75 + 0.75).to_pixels(window.rem_size());
        let popup = if target.bottom() + height > window.viewport_size().height {
            anchored()
                .anchor(gpui::Anchor::BottomLeft)
                .attach(target, gpui::Anchor::TopLeft)
        } else {
            anchored().attach(target, gpui::Anchor::BottomLeft)
        };
        Some(deferred(popup.snap_to_window().child(panel)).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_templates_use_the_opening_fence_and_ignore_already_closed_blocks() {
        for (source, expected_indent, expected_marker) in [
            ("```rust¦", "", "```"),
            ("  ````md¦\r\n\r\nSuite", "  ", "````"),
            ("- ```rs¦", "  ", "```"),
            ("> ~~~ text¦", "> ", "~~~"),
            ("```md¦\n> ```", "", "```"),
            ("```rust¦\n\nTexte\n\n```js\ncode\n```\n", "", "```"),
        ] {
            let caret = source.find('¦').unwrap();
            let document = Document::new(&source.replace('¦', ""), None);
            let Some(BlockTemplate::Fence { indent, marker }) = block_template(&document, caret)
            else {
                panic!("expected a fence template for {source:?}");
            };
            assert_eq!(indent, expected_indent);
            assert_eq!(marker, expected_marker);
        }
        for source in [
            "```rust¦\nfn main() {}\n```",
            "> ```rs¦\n> ```",
            "```rs¦\n```\r\n",
            "````md¦\n```js\ncode\n```\n````\n",
            "```\n||¦\n```",
            "| A | B |\n| --- | --- |\n||¦",
            "    ```rust¦",
            "Inline ```rust¦",
            "```¦rust",
        ] {
            let caret = source.find('¦').unwrap();
            let document = Document::new(&source.replace('¦', ""), None);
            assert!(block_template(&document, caret).is_none(), "{source:?}");
        }
        assert!(
            matches!(block_template(&Document::new("||", None), 2), Some(BlockTemplate::Table(range)) if range == (0..2))
        );
    }

    #[test]
    fn completes_headings_footnotes_and_references_from_the_document() {
        for (line, expected) in [
            ("[jump](#gu¦)", "#guide"),
            ("[^sou¦]", "source"),
            ("[link][doc¦]", "docs"),
        ] {
            let markdown = format!(
                "# Guide\n\n# Guide\n\n[^source]: Source text\n\n[docs]: guide.md\n\n{line}"
            );
            let caret = markdown.find('¦').unwrap();
            let document = Document::new(&markdown.replace('¦', ""), None);
            let request = Request::at(&document, caret).expect("completion context");
            assert!(request.has_closer);
            let items = document_suggestions(&document, &request);
            assert_eq!(
                items.first().map(|item| item.value.as_str()),
                Some(expected)
            );
            if expected == "#guide" {
                assert_eq!(
                    items.get(1).map(|item| item.value.as_str()),
                    Some("#guide-1")
                );
            }
        }
        let document = Document::new("```md\n[jump](#", None);
        assert!(Request::at(&document, document.rope().len_bytes()).is_none());

        let document = Document::new("[link](guide.md \"title\")", None);
        let request = Request::at(&document, "[link](gu".len()).unwrap();
        assert!(request.trailing_title);
        assert_eq!(document.rope().byte_slice(request.range), "guide.md");
    }

    #[test]
    fn suggests_relative_files_and_encodes_markdown_destinations() -> std::io::Result<()> {
        let workspace = tempfile::tempdir()?;
        let base = workspace.path();
        let assets = Path::new("assets");
        fs::create_dir(base.join(assets))?;
        fs::write(base.join(assets).join("Vue #1.png"), [])?;
        fs::write(base.join(assets).join("notes.md"), [])?;
        let items = directory_suggestions(base, assets, None, true);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].value, "assets/Vue%20%231.png");
        let relative = relative_path(&base.join("drafts"), &base.join("Guide.md")).unwrap();
        assert_eq!(destination(&relative).as_deref(), Some("../Guide.md"));
        Ok(())
    }

    #[test]
    fn pairs_inline_delimiters_and_leaves_fenced_code_literal() {
        for (source, typed, close) in [
            ("*", "*", Some("**")),
            ("~", "~", Some("~~")),
            ("", "`", Some("`")),
            ("!", "[", Some("]")),
            ("[link]", "(", Some(")")),
            ("```md\ncode\n", "[", None),
            ("```md\ncode\n```\n", "[", Some("]")),
            ("```md\ncode", "`", None),
            ("\\", "[", None),
        ] {
            let document = Document::new(source, None);
            assert_eq!(
                opening_pair(&document, source.len(), typed).map(|pair| pair.close),
                close,
                "{source:?} {typed}"
            );
        }
    }
}
