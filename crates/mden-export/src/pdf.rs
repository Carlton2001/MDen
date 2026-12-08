use std::{collections::HashMap, fmt::Write, io, sync::LazyLock};

use mden_core::{
    BlockKind, Document, SpannedEvent,
    html::{ColorScheme, HtmlImage, InlineHtml, InlineStyle},
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Tag, TagEnd};
use typst::{
    Library, World,
    diag::{FileError, FileResult, SourceDiagnostic},
    foundations::{Bytes, Datetime},
    layout::PagedDocument,
    syntax::{FileId, Source, VirtualPath},
    text::{Font, FontBook},
    utils::LazyHash,
};

use crate::{image, safe_link, title};

static LIBRARY: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));
static FONTS: LazyLock<(LazyHash<FontBook>, Vec<Font>)> = LazyLock::new(|| {
    let fonts: Vec<_> = typst_assets::fonts()
        .flat_map(|data| Font::iter(Bytes::new(data)))
        .collect();
    (LazyHash::new(FontBook::from_fonts(&fonts)), fonts)
});

pub fn render(document: &Document) -> io::Result<Vec<u8>> {
    let mut conversion = Conversion {
        document,
        output: String::new(),
        images: HashMap::new(),
        notes: HashMap::new(),
    };
    writeln!(
        conversion.output,
        "#set document(title: {})",
        quoted(title(document))
    )
    .ok();
    conversion.output.push_str(
        "#set page(margin: 25mm)\n#set par(justify: false)\n#show link: set text(fill: rgb(\"245a96\"))\n",
    );
    let ast = document.ast();
    for (index, block) in ast.blocks.iter().enumerate() {
        if let Some(section) = ast.disclosures.at(index).next() {
            if section.start == index {
                if let Some((_, label)) = &section.summary {
                    conversion.text(label);
                    conversion.output.push_str("\n\n");
                }
                continue;
            }
            if section.is_marker(index) {
                continue;
            }
        }
        match block.kind {
            BlockKind::PageBreak => conversion.output.push_str("#pagebreak()\n"),
            BlockKind::Footnote => continue,
            _ => {
                if block.kind == BlockKind::HtmlBlock
                    && let Some(picture) = HtmlImage::from_block(block)
                {
                    let rendered = picture
                        .variants(ColorScheme::Light)
                        .any(|path| conversion.embed_image(path, &picture.alt));
                    if !rendered && !conversion.embed_image(&picture.src, &picture.alt) {
                        conversion.text(&picture.alt);
                    }
                } else {
                    conversion.events(&mut block.events.iter(), None, false);
                }
            }
        }
        conversion.output.push_str("\n\n");
    }
    let source = Source::new(file_id("document.typ"), conversion.output);
    let world = PdfWorld {
        source,
        images: conversion.images,
    };
    let compiled = typst::compile::<PagedDocument>(&world)
        .output
        .map_err(diagnostics)?;
    typst_pdf::pdf(&compiled, &typst_pdf::PdfOptions::default()).map_err(diagnostics)
}

fn diagnostics(errors: impl IntoIterator<Item = SourceDiagnostic>) -> io::Error {
    let messages: Vec<_> = errors.into_iter().map(|error| error.message).collect();
    io::Error::other(format!("Typst: {}", messages.join(", ")))
}

fn file_id(path: &str) -> FileId {
    FileId::new(None, VirtualPath::new(path))
}

struct PdfWorld {
    source: Source,
    images: HashMap<FileId, Bytes>,
}

impl World for PdfWorld {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &FONTS.0
    }
    fn main(&self) -> FileId {
        self.source.id()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main() {
            Ok(self.source.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.images.get(&id).cloned().ok_or(FileError::AccessDenied)
    }
    fn font(&self, index: usize) -> Option<Font> {
        FONTS.1.get(index).cloned()
    }
    fn today(&self, _: Option<i64>) -> Option<Datetime> {
        None
    }
}

type Events<'a> = std::slice::Iter<'a, SpannedEvent>;

struct Conversion<'a> {
    document: &'a Document,
    output: String,
    images: HashMap<FileId, Bytes>,
    notes: HashMap<&'a str, usize>,
}

impl<'a> Conversion<'a> {
    fn events(&mut self, events: &mut Events<'a>, until: Option<TagEnd>, in_note: bool) {
        while let Some(span) = events.next() {
            if let Some(html) = &span.html {
                self.inline_html(html);
                continue;
            }
            match &span.event {
                Event::End(end) if Some(*end) == until => return,
                Event::Start(tag) => self.tag(tag, events, in_note),
                Event::Text(text) | Event::InlineHtml(text) => self.text(text),
                Event::Code(code) => {
                    write!(self.output, "#raw({})", quoted(code)).ok();
                }
                Event::Html(text) => {
                    write!(self.output, "#raw({}, block: true)", quoted(text)).ok();
                }
                Event::FootnoteReference(label) if !in_note => self.note(label),
                Event::FootnoteReference(label) => self.text(label),
                Event::SoftBreak => self.output.push(' '),
                Event::HardBreak => self.output.push_str("#linebreak()"),
                Event::Rule => self.output.push_str("#line(length: 100%, stroke: .5pt)"),
                Event::TaskListMarker(checked) => self.text(if *checked { "[x] " } else { "[ ] " }),
                _ => {}
            }
        }
    }

    fn inline_html(&mut self, html: &InlineHtml) {
        match html {
            InlineHtml::Break => self.output.push_str("#linebreak()"),
            InlineHtml::Rule => self.output.push_str("#line(length: 100%, stroke: .5pt)"),
            InlineHtml::Start(style) => self.output.push_str(match style {
                InlineStyle::Strong => "#strong[",
                InlineStyle::Emphasis => "#emph[",
                InlineStyle::Strike => "#strike[",
                InlineStyle::Underline => "#underline[",
                InlineStyle::Subscript => "#sub[",
                InlineStyle::Superscript => "#super[",
                InlineStyle::Code | InlineStyle::Keyboard => "#text(font: \"DejaVu Sans Mono\")[",
                InlineStyle::Mark => "#highlight[",
            }),
            InlineHtml::End(_) => self.output.push(']'),
            InlineHtml::Anchor(name) => {
                write!(
                    self.output,
                    "#box(width: 0pt)#label({})",
                    quoted(&format!("mden-anchor-{name}"))
                )
                .ok();
            }
            InlineHtml::Omit => {}
        }
    }

    fn tag(&mut self, tag: &'a Tag<'static>, events: &mut Events<'a>, in_note: bool) {
        let close = tag.to_end();
        let open = match tag {
            Tag::Heading { level, .. } => format!("#heading(level: {})[", *level as u8),
            Tag::Emphasis => "#emph[".into(),
            Tag::Strong => "#strong[".into(),
            Tag::Strikethrough => "#strike[".into(),
            Tag::BlockQuote(None) => "#quote(block: true)[".into(),
            Tag::BlockQuote(Some(kind)) => {
                let label = match kind {
                    pulldown_cmark::BlockQuoteKind::Note => "Note",
                    pulldown_cmark::BlockQuoteKind::Tip => "Tip",
                    pulldown_cmark::BlockQuoteKind::Important => "Important",
                    pulldown_cmark::BlockQuoteKind::Warning => "Warning",
                    pulldown_cmark::BlockQuoteKind::Caution => "Caution",
                };
                format!(
                    "#block(fill: luma(95%), inset: 9pt, width: 100%)[#strong({})\n\n",
                    quoted(label)
                )
            }
            Tag::Link { dest_url, .. } => {
                if let Some(name) = dest_url.strip_prefix('#')
                    && let Ok(name) = percent_encoding::percent_decode_str(name).decode_utf8()
                    && self
                        .document
                        .ast()
                        .named_anchors
                        .contains_key(name.as_ref())
                {
                    format!("#link(label({}))[", quoted(&format!("mden-anchor-{name}")))
                } else if let Some(url) = safe_link(dest_url).filter(|url| url.contains(':')) {
                    format!("#link({})[", quoted(url))
                } else {
                    self.events(events, Some(close), in_note);
                    return;
                }
            }
            Tag::CodeBlock(kind) => {
                let mut code = String::new();
                for span in events.by_ref() {
                    match &span.event {
                        Event::End(TagEnd::CodeBlock) => break,
                        Event::Text(text) => code.push_str(text),
                        _ => {}
                    }
                }
                write!(
                    self.output,
                    "#raw({}, block: true",
                    quoted(code.trim_end_matches('\n'))
                )
                .ok();
                if let CodeBlockKind::Fenced(info) = kind
                    && let Some(language) = info.split_whitespace().next()
                {
                    write!(self.output, ", lang: {}", quoted(language)).ok();
                }
                self.output.push(')');
                return;
            }
            Tag::Image { dest_url, .. } => {
                self.image(dest_url, events);
                return;
            }
            Tag::List(start) => {
                if let Some(start) = start {
                    write!(
                        self.output,
                        "#enum(start: {}, ",
                        (*start).min(i64::MAX as u64)
                    )
                    .ok();
                } else {
                    self.output.push_str("#list(");
                }
                while let Some(span) = events.next() {
                    match span.event {
                        Event::End(end) if end == close => break,
                        Event::Start(Tag::Item) => {
                            self.output.push('[');
                            self.events(events, Some(TagEnd::Item), in_note);
                            self.output.push_str("], ");
                        }
                        _ => {}
                    }
                }
                self.output.push(')');
                return;
            }
            Tag::Table(columns) => {
                self.table(columns, events, in_note);
                return;
            }
            _ => {
                self.events(events, Some(close), in_note);
                if matches!(tag, Tag::Paragraph) {
                    self.output.push_str("\n\n");
                }
                return;
            }
        };
        self.output.push_str(&open);
        self.events(events, Some(close), in_note);
        self.output.push(']');
    }

    fn table(&mut self, columns: &[Alignment], events: &mut Events<'a>, in_note: bool) {
        write!(self.output, "#table(columns: {}, align: (", columns.len()).ok();
        for alignment in columns {
            self.output.push_str(match alignment {
                Alignment::Center => "center, ",
                Alignment::Right => "right, ",
                _ => "left, ",
            });
        }
        self.output.push_str("), stroke: .5pt, ");
        while let Some(span) = events.next() {
            match span.event {
                Event::Start(Tag::TableHead) => self.output.push_str("table.header("),
                Event::End(TagEnd::TableHead) => self.output.push_str("), "),
                Event::Start(Tag::TableCell) => {
                    self.output.push('[');
                    self.events(events, Some(TagEnd::TableCell), in_note);
                    self.output.push_str("], ");
                }
                Event::End(TagEnd::Table) => break,
                _ => {}
            }
        }
        self.output.push(')');
    }

    fn image(&mut self, destination: &str, events: &mut Events<'a>) {
        let mut alt = String::new();
        let mut depth = 1;
        for span in events.by_ref() {
            match &span.event {
                Event::Start(Tag::Image { .. }) => depth += 1,
                Event::End(TagEnd::Image) => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Event::Text(text) | Event::Code(text) => alt.push_str(text),
                Event::SoftBreak | Event::HardBreak => alt.push(' '),
                _ => {}
            }
        }
        if !self.embed_image(destination, &alt) {
            self.text(&alt);
        }
    }

    fn embed_image(&mut self, destination: &str, alt: &str) -> bool {
        let Some((asset, extension)) = image(self.document, destination).and_then(|asset| {
            let extension = match asset.mime {
                "image/png" => "png",
                "image/jpeg" => "jpg",
                "image/gif" => "gif",
                "image/svg+xml" => "svg",
                _ => return None,
            };
            Some((asset, extension))
        }) else {
            return false;
        };
        let path = format!("image-{}.{extension}", self.images.len());
        self.images
            .insert(file_id(&path), Bytes::new(asset.contents));
        write!(
            self.output,
            "#figure(image({}, width: 85%, alt: {}))",
            quoted(&path),
            quoted(alt)
        )
        .ok();
        true
    }

    fn note(&mut self, label: &'a str) {
        if let Some(number) = self.notes.get(label) {
            write!(self.output, "#footnote(<mden-note-{number}>)").ok();
            return;
        }
        if let Some(block) = self.document.ast().blocks.iter().find(|block| {
            matches!(block.events.first().map(|span| &span.event),
                Some(Event::Start(Tag::FootnoteDefinition(name))) if name.as_ref() == label)
        }) {
            let number = self.notes.len() + 1;
            self.notes.insert(label, number);
            self.output.push_str("#footnote[");
            let mut events = block.events.iter();
            events.next();
            self.events(&mut events, Some(TagEnd::FootnoteDefinition), true);
            write!(self.output, "] <mden-note-{number}>").ok();
        }
    }

    fn text(&mut self, text: &str) {
        write!(self.output, "#text({})", quoted(text)).ok();
    }
}

fn quoted(text: &str) -> String {
    let mut output = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            control if control.is_control() => {
                write!(output, "\\u{{{:x}}}", control as u32).ok();
            }
            character => output.push(character),
        }
    }
    output.push('"');
    output
}
