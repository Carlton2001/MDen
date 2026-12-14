use std::{collections::HashMap, fmt::Write, io, sync::LazyLock};

use mden_core::{
    BlockKind, Document, SpannedEvent,
    html::{ColorScheme, HtmlImage, ImageWidth, InlineHtml, InlineStyle},
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Tag, TagEnd};
use typst::{
    Library, World,
    diag::{FileError, FileResult, SourceDiagnostic},
    foundations::{Bytes, Datetime, NativeElement, Value},
    introspection::MetadataElem,
    layout::PagedDocument,
    syntax::{FileId, Source, VirtualPath},
    text::{Font, FontBook},
    utils::LazyHash,
};

use mden_math::quoted;

use crate::{image, presentation, safe_link, title};

static LIBRARY: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));
mod fonts;
use fonts::{CODE, FONTS, TEXT};

#[derive(Clone, PartialEq, Eq)]
pub struct PdfStyle {
    pub text: String,
    pub code: String,
    pub size: u8,
}

impl Default for PdfStyle {
    fn default() -> Self {
        Self {
            text: TEXT.into(),
            code: CODE.into(),
            size: 11,
        }
    }
}

impl PdfStyle {
    pub const MIN_SIZE: u8 = 8;
    pub const MAX_SIZE: u8 = 18;
}

/// Markdown and image snapshot reused while adjusting typography.
pub struct PdfSource {
    path: Option<std::path::PathBuf>,
    body: String,
    images: HashMap<FileId, Bytes>,
}

/// One immutable layout shared by the preview and the final PDF.
pub struct Pdf {
    source: Option<std::path::PathBuf>,
    layout: PagedDocument,
    breaks: Vec<Vec<PdfBreak>>,
    manual_breaks: Vec<Option<usize>>,
}

/// Start of a Markdown block, measured from the top of the rendered page.
#[derive(Clone, Copy, Debug)]
pub struct PdfBreak {
    pub byte: usize,
    pub top: f32,
}

impl Pdf {
    pub fn break_positions(&self, index: usize) -> &[PdfBreak] {
        self.breaks.get(index).map_or(&[], Vec::as_slice)
    }

    /// Index of the source block that forced this page to start, if any.
    pub fn manual_break_before(&self, page: usize) -> Option<usize> {
        self.manual_breaks.get(page).copied().flatten()
    }

    pub fn page_count(&self) -> usize {
        self.layout.pages.len()
    }

    pub fn page(&self, index: usize) -> Option<::image::RgbaImage> {
        self.render_page(index, 2.)
    }

    pub fn thumbnail(&self, index: usize) -> Option<::image::RgbaImage> {
        self.render_page(index, 0.35)
    }

    fn render_page(&self, index: usize, scale: f32) -> Option<::image::RgbaImage> {
        let page = self.layout.pages.get(index)?;
        let pixels = typst_render::render(page, scale);
        ::image::RgbaImage::from_raw(pixels.width(), pixels.height(), pixels.take())
    }

    pub fn write(&self, destination: &std::path::Path) -> io::Result<()> {
        crate::write_output(self.source.as_deref(), destination, || {
            typst_pdf::pdf(&self.layout, &typst_pdf::PdfOptions::default()).map_err(diagnostics)
        })
    }

    pub fn compile(document: &Document) -> io::Result<Self> {
        PdfSource::new(document).compile(PdfStyle::default())
    }
}

impl PdfSource {
    pub fn new(document: &Document) -> Self {
        // Preview preparation runs off the UI thread, including initial font discovery.
        LazyLock::force(&FONTS);
        let ast = document.ast();
        let mut conversion = Conversion {
            headings: ast
                .outline
                .iter()
                .filter(|item| {
                    ast.block_at_byte(item.byte_range.start)
                        .is_some_and(|block| block.kind != BlockKind::Footnote)
                })
                .map(|item| (item.anchor.as_str(), item.byte_range.start))
                .collect(),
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
        use presentation::{
            BORDER, QUOTE_BACKGROUND, QUOTE_RULE, SURFACE, TABLE_HEADER, TABLE_TEXT,
        };
        writeln!(
            conversion.output,
            r#"
#let border = 0.6pt + rgb("{BORDER:06x}")
#let surface = rgb("{SURFACE:06x}")
#let quote-rule = rgb("{QUOTE_RULE:06x}")
#let quote-background = rgb("{QUOTE_BACKGROUND:06x}")
#let table-header = rgb("{TABLE_HEADER:06x}")
#let table-text = rgb("{TABLE_TEXT:06x}")"#
        )
        .unwrap();
        conversion.output.push_str(mden_math::IMPORT);
        writeln!(
            conversion.output,
            "#show math.equation: set text(font: {}, size: {}em)",
            quoted(mden_math::FONT_FAMILY),
            mden_math::SCALE
        )
        .unwrap();
        conversion.output.push_str(
            r#"
#set page(paper: "a4", margin: 20mm)
#set par(justify: false)
#show link: set text(fill: rgb("245a96"))
#set table(
  stroke: border,
  inset: (x: 0.65em, y: 0.4em),
  fill: (_, y) => if y == 0 { table-header } else if calc.even(y) { surface },
)
#show table.cell.where(y: 0): set text(weight: "bold", fill: table-text)
#let content-height = 297mm - 2 * 20mm
#let panel(body, background: surface, accent: none) = layout(size => {
  let frame = block.with(
    width: size.width, inset: (x: 1em, y: 0.8em), radius: 0.4em, fill: background,
    stroke: if accent == none { border } else { (rest: border, left: 0.25em + accent) },
  )
  let height = measure(frame(body)).height
  frame(breakable: height > content-height, body)
})
#let callout(label, accent, tint, icon, body) = {
  panel(accent: rgb(accent), background: rgb(tint))[
    #block(sticky: true, below: 0.55em, [ #box(baseline: 15%, image(icon, width: 1.1em)) #text(fill: rgb(accent), weight: "bold", label)])
    #body
  ]
}
#show raw.where(block: true): it => panel(it)
#show quote.where(block: true): it => panel(it.body, accent: quote-rule, background: quote-background)
#let picture(src, alt, width, position) = layout(size => {
  let requested = if width == auto {
    measure(image(src)).width
  } else if type(width) == ratio {
    size.width * width
  } else { width }
  let photo = image(src, width: calc.min(requested, size.width), alt: alt)
  align(position, if measure(photo).height > content-height {
    image(src, height: content-height, alt: alt)
  } else { photo })
})
"#,
        );
        for (index, block) in ast.blocks.iter().enumerate() {
            // Keep indentation with the block when inserting a standalone comment.
            let byte = document.rope().line_to_byte(block.line_range.start);
            if let Some(section) = ast.disclosures.at(index).next() {
                if section.start == index {
                    if let Some((_, label)) = &section.summary {
                        write!(conversion.output, "#metadata({byte})").unwrap();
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
                BlockKind::PageBreak => {
                    // Negative metadata distinguishes manual breaks from source byte offsets.
                    writeln!(
                        conversion.output,
                        "#pagebreak(weak: true)#metadata(-{})",
                        index + 1
                    )
                    .unwrap();
                }
                BlockKind::Footnote => continue,
                _ => {
                    let start = conversion.output.len();
                    write!(conversion.output, "#metadata({byte})").unwrap();
                    let content = conversion.output.len();
                    if block.kind == BlockKind::HtmlBlock
                        && let Some(picture) = HtmlImage::from_block(block)
                    {
                        let rendered = picture
                            .variants(ColorScheme::Light)
                            .chain(std::iter::once(picture.src.as_str()))
                            .any(|path| {
                                conversion.embed_image(
                                    path,
                                    &picture.alt,
                                    picture.width,
                                    picture.alignment,
                                )
                            });
                        if !rendered {
                            conversion.text(&picture.alt);
                        }
                    } else {
                        conversion.events(&mut block.events.iter(), None, false);
                    }
                    if conversion.output.len() == content {
                        conversion.output.truncate(start);
                        continue;
                    }
                }
            }
            conversion.output.push_str("\n\n");
        }
        Self {
            path: document.path().map(ToOwned::to_owned),
            body: conversion.output,
            images: conversion.images,
        }
    }

    pub fn text_fonts(&self) -> &'static [String] {
        &FONTS.text
    }

    pub fn code_fonts(&self) -> &'static [String] {
        &FONTS.code
    }

    pub fn compile(&self, style: PdfStyle) -> io::Result<Pdf> {
        let markup = format!(
            "#set text(font: {}, size: {}pt)\n#let code-font = {}\n#show raw: set text(font: code-font)\n{}",
            quoted(FONTS.resolve(&style.text, TEXT)),
            style.size.clamp(PdfStyle::MIN_SIZE, PdfStyle::MAX_SIZE),
            quoted(FONTS.resolve(&style.code, CODE)),
            self.body,
        );
        let source = Source::new(file_id("document.typ"), markup);
        let world = PdfWorld {
            source,
            images: &self.images,
        };
        let compiled = typst::compile::<PagedDocument>(&world)
            .output
            .map_err(diagnostics)?;
        let mut breaks = vec![Vec::new(); compiled.pages.len()];
        let mut manual_breaks = vec![None; compiled.pages.len()];
        let mut pending_break = None;
        let inspector = &compiled.introspector;
        for marker in inspector.query(&MetadataElem::elem().select()) {
            let Some(location) = marker.location() else {
                continue;
            };
            let Some(Value::Int(byte)) = marker.to_packed::<MetadataElem>().map(|m| &m.value)
            else {
                continue;
            };
            if *byte < 0 {
                pending_break.get_or_insert((-1 - *byte) as usize);
                continue;
            }
            let position = inspector.position(location);
            let page = position.page.get() - 1;
            if let Some(block) = pending_break.take()
                && page > 0
            {
                manual_breaks[page] = Some(block);
            }
            // A break at the top margin would leave the page unchanged.
            if position.point.y.to_mm() > 20.1 {
                breaks[page].push(PdfBreak {
                    byte: *byte as usize,
                    top: (position.point.y / compiled.pages[page].frame.height()) as f32,
                });
            }
        }
        Ok(Pdf {
            breaks,
            manual_breaks,
            source: self.path.clone(),
            layout: compiled,
        })
    }
}

fn diagnostics(errors: impl IntoIterator<Item = SourceDiagnostic>) -> io::Error {
    let messages: Vec<_> = errors.into_iter().map(|error| error.message).collect();
    io::Error::other(format!("Typst: {}", messages.join(", ")))
}

fn file_id(path: &str) -> FileId {
    FileId::new(None, VirtualPath::new(path))
}

struct PdfWorld<'a> {
    source: Source,
    images: &'a HashMap<FileId, Bytes>,
}

impl World for PdfWorld<'_> {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &FONTS.book
    }
    fn main(&self) -> FileId {
        self.source.id()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main() {
            Ok(self.source.clone())
        } else if let Some(text) = id
            .package()
            .is_none()
            .then(|| mden_math::library_source(&id.vpath().as_rooted_path().to_string_lossy()))
            .flatten()
        {
            Ok(Source::new(id, text.into()))
        } else {
            Err(FileError::AccessDenied)
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.images.get(&id).cloned().ok_or(FileError::AccessDenied)
    }
    fn font(&self, index: usize) -> Option<Font> {
        FONTS.font(index)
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
    headings: HashMap<&'a str, usize>,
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
                Event::Start(tag) => {
                    self.tag(tag, events, in_note);
                    if matches!(tag, Tag::Heading { .. }) && !in_note {
                        write!(self.output, "<mden-heading-{}>", span.byte_range.start).ok();
                    }
                }
                Event::Text(text) | Event::InlineHtml(text) => self.text(text),
                Event::Code(code) => {
                    write!(self.output, "#raw({})", quoted(code)).ok();
                }
                Event::InlineMath(latex) => self.math(latex, false),
                Event::DisplayMath(latex) => self.math(latex, true),
                Event::Html(text) => {
                    let mut raw = text.to_string();
                    while let Some(SpannedEvent {
                        event: Event::Html(line),
                        html: None,
                        ..
                    }) = events.as_slice().first()
                    {
                        raw.push_str(line);
                        events.next();
                    }
                    write!(
                        self.output,
                        "#raw({}, block: true)",
                        quoted(raw.trim_end_matches(['\r', '\n']))
                    )
                    .ok();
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
                InlineStyle::Code | InlineStyle::Keyboard => "#text(font: code-font)[",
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

    fn link_target(&self, name: &str) -> Option<String> {
        if let Some(start) = self.headings.get(name) {
            Some(format!("mden-heading-{start}"))
        } else if self.document.ast().named_anchors.contains_key(name) {
            Some(format!("mden-anchor-{name}"))
        } else {
            None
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
                let style = presentation::alert(*kind);
                let path = format!("alert-{}.svg", style.label);
                self.images
                    .entry(file_id(&path))
                    .or_insert_with(|| Bytes::new(style.colored_svg().into_bytes()));
                format!(
                    "#callout({}, \"{:06x}\", \"{:06x}\", {})[",
                    quoted(style.label),
                    style.accent,
                    style.tint,
                    quoted(&path)
                )
            }
            Tag::Link { dest_url, .. } => {
                if let Some(name) = dest_url.strip_prefix('#')
                    && let Ok(name) = percent_encoding::percent_decode_str(name).decode_utf8()
                    && let Some(target) = self.link_target(&name)
                {
                    format!("#link(label({}))[", quoted(&target))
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
        self.output.push_str("), ");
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
                Event::Text(text)
                | Event::Code(text)
                | Event::InlineMath(text)
                | Event::DisplayMath(text) => alt.push_str(text),
                Event::SoftBreak | Event::HardBreak => alt.push(' '),
                _ => {}
            }
        }
        if !self.embed_image(destination, &alt, None, Alignment::Left) {
            self.text(&alt);
        }
    }

    fn embed_image(
        &mut self,
        destination: &str,
        alt: &str,
        width: Option<ImageWidth>,
        alignment: Alignment,
    ) -> bool {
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
        // Raster pixels have the same physical size as CSS pixels (96 per inch).
        // Typst already interprets intrinsic SVG dimensions at 96 dpi.
        let width = width.or_else(|| {
            let reader = ::image::ImageReader::new(io::Cursor::new(&asset.contents))
                .with_guessed_format()
                .ok()?;
            reader
                .into_dimensions()
                .ok()
                .map(|(width, _)| ImageWidth::Pixels(width))
        });
        let width = match width {
            Some(ImageWidth::Pixels(0) | ImageWidth::Percent(0.)) => return true,
            Some(ImageWidth::Pixels(px)) => format!("{}pt", f64::from(px) * 0.75),
            Some(ImageWidth::Percent(percent)) => format!("{percent}%"),
            None => "auto".into(),
        };
        let position = match alignment {
            Alignment::Center => "center",
            Alignment::Right => "right",
            _ => "left",
        };
        let path = format!("image-{}.{extension}", self.images.len());
        self.images
            .insert(file_id(&path), Bytes::new(asset.contents));
        write!(
            self.output,
            "#picture({}, {}, {width}, {position})",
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
        let ast = self.document.ast();
        if let Some(index) = ast.footnotes.get(label).and_then(|note| note.definition) {
            let block = &ast.blocks[index];
            let number = self.notes.len() + 1;
            self.notes.insert(label, number);
            self.output.push_str("#footnote[");
            let mut events = block.events.iter();
            events.next();
            self.events(&mut events, Some(TagEnd::FootnoteDefinition), true);
            write!(self.output, "]<mden-note-{number}>").ok();
        }
    }

    fn text(&mut self, text: &str) {
        write!(self.output, "#text({})", quoted(text)).ok();
    }

    /// Typesets a formula, or shows its source when Typst cannot.
    fn math(&mut self, latex: &str, display: bool) {
        match mden_math::render(latex, display)
            .ok()
            .and_then(|_| mden_math::expression(latex, display).ok())
        {
            Some(expression) => write!(self.output, "#{expression}").ok(),
            None => {
                let delimiter = if display { "$$" } else { "$" };
                let source = format!("{delimiter}{latex}{delimiter}");
                write!(self.output, "#raw({})", quoted(&source)).ok()
            }
        };
    }
}
