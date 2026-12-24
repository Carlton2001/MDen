use std::{collections::HashMap, fmt::Write, io, sync::LazyLock};

use mden_core::{
    BlockKind, Document, EventsIter, SpannedEvent,
    html::{ColorScheme, HtmlImage, ImageWidth, InlineHtml, InlineStyle},
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Tag, TagEnd};
use typst::{
    Library, World,
    diag::{FileError, FileResult, SourceDiagnostic},
    foundations::{Bytes, Datetime, NativeElement, Value},
    introspection::MetadataElem,
    layout::PagedDocument,
    syntax::{FileId, Source, VirtualPath},
    text::{Font, FontBook},
    utils::LazyHash,
    visualize::{ExchangeFormat, RasterImage, SvgImage},
};

use mden_math::quoted;

use crate::{Image, image, presentation, safe_link, title};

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

/// Longest destination of a Typst link, in bytes.
const URL_LIMIT: usize = 8000;

/// Largest side, in points, of an image drawn within its line of text.
const INLINE_IMAGE_SIZE: f64 = 240.;

/// Weight of the nested elements to typeset, beyond which their contents are flattened: Typst
/// refuses to typeset deeper ones. See [`weight`].
const DEPTH_LIMIT: usize = 48;
const INLINE_WEIGHT: usize = 2;
const NOTE_WEIGHT: usize = 4;

/// The share of [`DEPTH_LIMIT`] that an element uses, if it can be flattened.
fn weight(tag: &Tag) -> usize {
    match tag {
        Tag::BlockQuote(Some(_)) => 6,
        Tag::BlockQuote(None) => 5,
        Tag::List(_) => 2,
        Tag::Emphasis | Tag::Strong | Tag::Strikethrough => INLINE_WEIGHT,
        _ => 0,
    }
}

/// Longest run of characters sure to fit the 170 mm of a line of text of `size` points.
fn line_characters(size: u8) -> usize {
    (482. / (0.65 * f32::from(size))) as usize
}

/// How many of the last layouts Typst keeps, to show again at once a style already tried. A page
/// takes about 1 MB in each, so that a long document keeps fewer of them.
fn kept_layouts(pages: usize) -> usize {
    (300 / pages.max(1)).clamp(1, 8)
}

/// Frees the results that Typst memoizes to compile again, once a preview is closed.
pub fn release_memory() {
    typst::comemo::evict(0);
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
            let pdf = typst_pdf::pdf(&self.layout, &typst_pdf::PdfOptions::default());
            release_memory();
            pdf.map_err(diagnostics)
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
                .map(|item| (item.anchor.as_str(), item.byte_range.start))
                .collect(),
            document,
            output: String::new(),
            images: HashMap::new(),
            notes: HashMap::new(),
            depth: 0,
            inline_html: Vec::new(),
            columns: 1,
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
#set raw(tab-size: 4)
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
// A repeated table header repeats its labels, and the contents of an image or of an unused note
// have none in the document.
#let jump(target, body) = context {
  let targets = query(label(target))
  if targets.len() > 0 { link(targets.first().location(), body) } else { body }
}
#show raw.where(block: true): it => panel(it)
#show quote.where(block: true): it => panel(it.body, accent: quote-rule, background: quote-background)
#let picture(src, alt, width, position) = layout(size => {
  let requested = if type(width) == ratio { size.width * width } else { width }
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
                        conversion.events(&mut block.events().iter(), None);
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
        let size = style.size.clamp(PdfStyle::MIN_SIZE, PdfStyle::MAX_SIZE);
        let markup = format!(
            r#"#set text(font: {}, size: {size}pt)
#let code-font = {}
#show raw: set text(font: code-font)
#let breakable(text, columns) = text.replace(
  regex("[!-\u{{52f}}]{{" + str(calc.quo({}, columns) + 1) + ",}}"),
  run => run.text.clusters().join("\u{{200b}}"),
)
{}"#,
            quoted(FONTS.resolve(&style.text, TEXT)),
            quoted(FONTS.resolve(&style.code, CODE)),
            line_characters(size),
            self.body,
        );
        let source = Source::new(file_id("document.typ"), markup);
        let world = PdfWorld {
            source,
            images: &self.images,
        };
        let compiled = typst::compile::<PagedDocument>(&world).output;
        let pages = compiled.as_ref().map_or(0, |layout| layout.pages.len());
        typst::comemo::evict(kept_layouts(pages));
        let compiled = compiled.map_err(diagnostics)?;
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
        } else if let Some(text) = mden_math::library_source(id) {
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

/// An image in a format that Typst reads.
struct Picture {
    contents: Bytes,
    extension: &'static str,
    /// Natural width and height in points. CSS and Typst's SVG count 96 pixels per inch.
    size: (f64, f64),
}

impl Picture {
    /// Decodes the image, as a broken one would fail the whole export.
    fn decode(asset: Image) -> Option<Self> {
        let (contents, format, extension) = match asset.mime {
            "image/png" => (asset.contents, ExchangeFormat::Png, "png"),
            "image/jpeg" => (asset.contents, ExchangeFormat::Jpg, "jpg"),
            "image/gif" => (asset.contents, ExchangeFormat::Gif, "gif"),
            "image/svg+xml" => {
                let contents = Bytes::new(asset.contents);
                let svg = SvgImage::new(contents.clone()).ok()?;
                return Some(Self {
                    contents,
                    extension: "svg",
                    size: (svg.width() * 0.75, svg.height() * 0.75),
                });
            }
            _ => {
                let mut png = io::Cursor::new(Vec::new());
                ::image::load_from_memory(&asset.contents)
                    .ok()?
                    .write_to(&mut png, ::image::ImageFormat::Png)
                    .ok()?;
                (png.into_inner(), ExchangeFormat::Png, "png")
            }
        };
        let contents = Bytes::new(contents);
        let raster = RasterImage::plain(contents.clone(), format).ok()?;
        Some(Self {
            contents,
            extension,
            size: (
                f64::from(raster.width()) * 0.75,
                f64::from(raster.height()) * 0.75,
            ),
        })
    }
}

type Events<'a> = EventsIter<'a>;

struct Conversion<'a> {
    document: &'a Document,
    output: String,
    images: HashMap<FileId, Bytes>,
    /// The PDF number of each note, by its number in the document.
    notes: HashMap<usize, usize>,
    headings: HashMap<&'a str, usize>,
    /// Weight of the elements open around the current one.
    depth: usize,
    /// Whether each open HTML element was converted rather than flattened.
    inline_html: Vec<bool>,
    /// Columns of the current table, or 1.
    columns: usize,
}

impl<'a> Conversion<'a> {
    fn events(&mut self, events: &mut Events<'a>, until: Option<TagEnd>) {
        // Open elements whose contents are written without them.
        let mut flattened = 0;
        while let Some(span) = events.next() {
            if let Some(html) = span.html {
                self.inline_html(html);
                continue;
            }
            match span.event {
                Event::End(
                    TagEnd::BlockQuote(_)
                    | TagEnd::List(_)
                    | TagEnd::Item
                    | TagEnd::Emphasis
                    | TagEnd::Strong
                    | TagEnd::Strikethrough,
                ) if flattened > 0 => flattened -= 1,
                Event::End(end) if Some(*end) == until => return,
                // Lists read their items themselves, unless flattened.
                Event::Start(Tag::Item) => {
                    flattened += 1;
                    self.output.push_str("\n\n");
                    self.text("• ");
                }
                Event::Start(tag) if weight(tag) > 0 && self.depth + weight(tag) > DEPTH_LIMIT => {
                    flattened += 1;
                }
                Event::Start(tag) => {
                    self.depth += weight(tag);
                    self.tag(tag, events);
                    self.depth -= weight(tag);
                    if matches!(tag, Tag::Heading { .. }) {
                        write!(self.output, "<mden-heading-{}>", span.byte_range.start).ok();
                    }
                }
                Event::Text(text) | Event::InlineHtml(text) => self.text(text),
                Event::Code(code) => {
                    write!(self.output, "#raw({})", self.string(code)).ok();
                }
                Event::InlineMath(latex) => self.math(latex, false),
                Event::DisplayMath(latex) => self.math(latex, true),
                Event::Html(text) => {
                    let mut raw = text.to_string();
                    while let Some(SpannedEvent {
                        event: Event::Html(line),
                        html: None,
                        ..
                    }) = events.clone().next()
                    {
                        raw.push_str(line);
                        events.next();
                    }
                    write!(
                        self.output,
                        "#raw({}, block: true)",
                        self.string(raw.trim_end_matches(['\r', '\n']))
                    )
                    .ok();
                }
                Event::FootnoteReference(label) => self.note(label),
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
            InlineHtml::Start(style) => {
                let converted = self.depth + INLINE_WEIGHT <= DEPTH_LIMIT;
                self.inline_html.push(converted);
                if !converted {
                    return;
                }
                self.depth += INLINE_WEIGHT;
                self.output.push_str(match style {
                    InlineStyle::Strong => "#strong[",
                    InlineStyle::Emphasis => "#emph[",
                    InlineStyle::Strike => "#strike[",
                    InlineStyle::Underline => "#underline[",
                    InlineStyle::Subscript => "#sub[",
                    InlineStyle::Superscript => "#super[",
                    InlineStyle::Code | InlineStyle::Keyboard => "#text(font: code-font)[",
                    InlineStyle::Mark => "#highlight[",
                });
            }
            InlineHtml::End(_) => {
                if self.inline_html.pop() == Some(true) {
                    self.depth -= INLINE_WEIGHT;
                    self.output.push(']');
                }
            }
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

    fn tag(&mut self, tag: &'a Tag<'static>, events: &mut Events<'a>) {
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
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => {
                let email = (*link_type == LinkType::Email && !dest_url.starts_with("mailto:"))
                    .then(|| format!("mailto:{dest_url}"));
                let url = email.as_deref().unwrap_or(dest_url);
                if let Some(name) = dest_url.strip_prefix('#')
                    && let Ok(name) = percent_encoding::percent_decode_str(name).decode_utf8()
                    && let Some(target) = self.link_target(&name)
                {
                    format!("#jump({})[", quoted(&target))
                } else if let Some(url) =
                    safe_link(url).filter(|url| url.contains(':') && url.len() <= URL_LIMIT)
                {
                    format!("#link({})[", quoted(url))
                } else {
                    self.events(events, Some(close));
                    return;
                }
            }
            // Printed at the foot of the page that refers to it.
            Tag::FootnoteDefinition(_) => {
                let mut depth = 1;
                while depth > 0
                    && let Some(span) = events.next()
                {
                    match span.event {
                        Event::Start(Tag::FootnoteDefinition(_)) => depth += 1,
                        Event::End(TagEnd::FootnoteDefinition) => depth -= 1,
                        _ => {}
                    }
                }
                return;
            }
            Tag::CodeBlock(kind) => {
                let mut code = String::new();
                for span in events.by_ref() {
                    match span.event {
                        Event::End(TagEnd::CodeBlock) => break,
                        Event::Text(text) => code.push_str(text),
                        _ => {}
                    }
                }
                write!(
                    self.output,
                    "#raw({}, block: true",
                    self.string(code.trim_end_matches('\n'))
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
                        Event::End(end) if *end == close => break,
                        Event::Start(Tag::Item) => {
                            self.output.push('[');
                            self.events(events, Some(TagEnd::Item));
                            self.output.push_str("], ");
                        }
                        _ => {}
                    }
                }
                self.output.push(')');
                return;
            }
            Tag::Table(columns) => {
                self.table(columns, events);
                return;
            }
            _ => {
                self.events(events, Some(close));
                if matches!(tag, Tag::Paragraph) {
                    self.output.push_str("\n\n");
                }
                return;
            }
        };
        self.output.push_str(&open);
        self.events(events, Some(close));
        self.output.push(']');
    }

    fn table(&mut self, columns: &[Alignment], events: &mut Events<'a>) {
        write!(self.output, "#table(columns: {}, align: (", columns.len()).ok();
        for alignment in columns {
            self.output.push_str(match alignment {
                Alignment::Center => "center, ",
                Alignment::Right => "right, ",
                _ => "left, ",
            });
        }
        self.output.push_str("), ");
        let outside = std::mem::replace(&mut self.columns, columns.len().max(1));
        let notes = self.notes.len();
        let mut header = 0;
        while let Some(span) = events.next() {
            match span.event {
                Event::Start(Tag::TableHead) => {
                    self.output.push_str("table.header(");
                    header = self.output.len();
                }
                Event::End(TagEnd::TableHead) => {
                    // A repeated header would number its notes again on each page.
                    if self.notes.len() > notes {
                        self.output.insert_str(header, "repeat: false, ");
                    }
                    self.output.push_str("), ");
                }
                Event::Start(Tag::TableCell) => {
                    self.output.push('[');
                    self.events(events, Some(TagEnd::TableCell));
                    self.output.push_str("], ");
                }
                Event::End(TagEnd::Table) => break,
                _ => {}
            }
        }
        self.columns = outside;
        self.output.push(')');
    }

    fn image(&mut self, destination: &str, events: &mut Events<'a>) {
        let mut alt = String::new();
        let mut depth = 1;
        for span in events.by_ref() {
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
        let Some(asset) = image(self.document.path(), destination).and_then(Picture::decode) else {
            self.text(&alt);
            return;
        };
        let (width, height) = asset.size;
        if self.columns == 1 && width.max(height) <= INLINE_IMAGE_SIZE {
            let path = self.add_image(asset);
            write!(
                self.output,
                "#box(image({}, width: {width}pt, alt: {}))",
                quoted(&path),
                quoted(&alt)
            )
            .ok();
        } else {
            self.picture(asset, &alt, None, Alignment::Left);
        }
    }

    fn embed_image(
        &mut self,
        destination: &str,
        alt: &str,
        width: Option<ImageWidth>,
        alignment: Alignment,
    ) -> bool {
        let Some(asset) = image(self.document.path(), destination).and_then(Picture::decode) else {
            return false;
        };
        self.picture(asset, alt, width, alignment);
        true
    }

    fn picture(
        &mut self,
        asset: Picture,
        alt: &str,
        width: Option<ImageWidth>,
        alignment: Alignment,
    ) {
        let width = match width {
            Some(ImageWidth::Pixels(0) | ImageWidth::Percent(0.)) => return,
            Some(ImageWidth::Pixels(px)) => format!("{}pt", f64::from(px) * 0.75),
            Some(ImageWidth::Percent(percent)) => format!("{percent}%"),
            None => format!("{}pt", asset.size.0),
        };
        let position = match alignment {
            Alignment::Center => "center",
            Alignment::Right => "right",
            _ => "left",
        };
        let path = self.add_image(asset);
        write!(
            self.output,
            "#picture({}, {}, {width}, {position})",
            quoted(&path),
            quoted(alt)
        )
        .ok();
    }

    /// Adds an image to the files of the document and returns its path.
    fn add_image(&mut self, asset: Picture) -> String {
        let path = format!("image-{}.{}", self.images.len(), asset.extension);
        self.images.insert(file_id(&path), asset.contents);
        path
    }

    fn note(&mut self, label: &str) {
        let ast = self.document.ast();
        let Some(note) = ast.footnote(label) else {
            return;
        };
        let Some(index) = note.definition else {
            return;
        };
        if let Some(number) = self.notes.get(&note.number) {
            write!(self.output, "#footnote(<mden-note-{number}>)").ok();
            return;
        }
        if self.depth + NOTE_WEIGHT > DEPTH_LIMIT {
            self.text(label);
            return;
        }
        let number = self.notes.len() + 1;
        self.notes.insert(note.number, number);
        // A quotation or a list can hold the definition.
        let mut events = ast.blocks[index].events().iter();
        events.find(|span| {
            matches!(span.event, Event::Start(Tag::FootnoteDefinition(label))
                if ast.footnote(label).is_some_and(|other| other.number == note.number))
        });
        self.output.push_str("#footnote[");
        let columns = std::mem::replace(&mut self.columns, 1);
        self.depth += NOTE_WEIGHT;
        self.events(&mut events, Some(TagEnd::FootnoteDefinition));
        self.depth -= NOTE_WEIGHT;
        self.columns = columns;
        write!(self.output, "]<mden-note-{number}>").ok();
    }

    /// A Typst string, whose runs without spaces can break when longer than a line.
    fn string(&self, text: &str) -> String {
        let limit = line_characters(PdfStyle::MAX_SIZE) / self.columns;
        if text
            .split(char::is_whitespace)
            .any(|run| run.chars().nth(limit).is_some())
        {
            format!("breakable({}, {})", quoted(text), self.columns)
        } else {
            quoted(text)
        }
    }

    fn text(&mut self, text: &str) {
        write!(self.output, "#text({})", self.string(text)).ok();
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
                write!(self.output, "#raw({})", self.string(&source)).ok()
            }
        };
    }
}
