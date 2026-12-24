use std::{borrow::Cow, fmt::Write as _, path::Path};

use base64::{Engine, engine::general_purpose::STANDARD};
use mden_core::{
    BlockKind, BlockNode, Document, DocumentAst,
    html::{HtmlImage, ImageWidth, InlineHtml, tagfilter},
};
use pulldown_cmark::{CowStr, Event, Tag, TagEnd, html::push_html};

use crate::{image, presentation, safe_link, title};

const HEADER: &str = r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data: https: http:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
"#;

/// The color of the body text, also used to draw formulas.
const TEXT_COLOR: &str = "#24292f";

const STYLE: &str = r#"
body { max-width: 76ch; margin: 3rem auto; padding: 0 1.25rem; color: #24292f; background: #fff; font: 1rem/1.65 system-ui, sans-serif; overflow-wrap: anywhere; }
img { max-width: 100%; height: auto; }
.image-center { text-align: center; }
.image-right { text-align: right; }
pre { white-space: pre-wrap; line-height: 1.5; tab-size: 4; }
blockquote > :first-child { margin-top: 0; }
blockquote > :last-child { margin-bottom: 0; }
.markdown-alert-title::before { content: ""; display: inline-block; vertical-align: -.15em; width: 1.1em; height: 1.1em; margin-inline-end: .4em; background: var(--icon) center / contain no-repeat; }
.markdown-alert-title { font-weight: 700; color: var(--accent); }
.markdown-alert-title + * { margin-top: .3em; }
table { border-collapse: collapse; }
.footnote-definition { margin-block: .6em; padding-inline-start: 1.5em; }
.footnote-definition-label { float: left; margin-inline-start: -1.5em; }
.footnote-definition > p { margin-block: .3em; }
.page-break { border-top: 1px dashed #9ca8b3; margin-block: 2rem; }
.math-display { display: block; margin-block: .8em; text-align: center; overflow-x: auto; }
.math-error { color: #b42318; }
@media print {
  @page { size: A4; margin: 20mm; }
  body { max-width: none; margin: 0; padding: 0; font-size: 11pt; line-height: 1.45; }
  .page-break { display: none; }
  .page-break + :not(.page-break) { page-break-before: always; break-before: page; }
  h1, h2, h3, h4, h5, h6, summary, .markdown-alert-title { break-after: avoid; }
  .print-group { page-break-inside: avoid; break-inside: avoid; }
  p, li { orphans: 2; widows: 2; }
  pre, blockquote, figure, img, tr { break-inside: avoid; }
  pre, blockquote, table { -webkit-print-color-adjust: exact; print-color-adjust: exact; }
  pre, blockquote { -webkit-box-decoration-break: clone; box-decoration-break: clone; }
  img { max-height: 256mm; object-fit: contain; }
  table { width: 100%; }
  thead { display: table-header-group; }
}
</style>
</head>
<body>
"#;

/// Embeds the local images of raw HTML as well: the exported page cannot load them.
fn sanitizer(document: &Document) -> ammonia::Builder<'static> {
    let path = document.path().map(Path::to_owned);
    let mut sanitizer = ammonia::Builder::default();
    sanitizer
        .link_rel(None)
        .add_tags(&[
            "details", "summary", "picture", "source", "input", "mark", "kbd", "wbr",
        ])
        .add_generic_attributes(&["id", "class", "aria-hidden"])
        .add_tag_attributes("a", &["name"])
        .add_tag_attributes("details", &["open"])
        .add_tag_attributes("div", &["align"])
        .add_tag_attributes("p", &["align"])
        .add_tag_attributes("input", &["checked", "disabled", "type"])
        .set_tag_attribute_value("input", "type", "checkbox")
        .set_tag_attribute_value("input", "disabled", "")
        .add_tag_attributes("source", &["media", "srcset", "type", "sizes"])
        .add_tag_attributes("img", &["srcset", "style"])
        .add_tag_attributes("td", &["style"])
        .add_tag_attributes("th", &["style"])
        .filter_style_properties(
            ["text-align", "width", "vertical-align"]
                .into_iter()
                .collect(),
        )
        .url_schemes(
            ["http", "https", "ftp", "mailto", "xmpp", "data"]
                .into_iter()
                .collect(),
        )
        .attribute_filter(move |element, name, value| match (element, name) {
            ("a", "href") => safe_link(value).map(Cow::Borrowed),
            ("img", "src") if value.starts_with("data:") => value
                .starts_with("data:image/")
                .then_some(Cow::Borrowed(value)),
            ("img", "src") => image_src(path.as_deref(), value).map(Cow::Owned),
            // Without its local variants, an image falls back to its source.
            ("img" | "source", "srcset") => ["data:image/", "https://", "http://"]
                .iter()
                .any(|allowed| value.trim_start().starts_with(allowed))
                .then_some(Cow::Borrowed(value)),
            _ => Some(Cow::Borrowed(value)),
        });
    for heading in ["h1", "h2", "h3", "h4", "h5", "h6"] {
        sanitizer.add_tag_attributes(heading, &["align"]);
    }
    sanitizer
}

fn standalone_image(block: &BlockNode) -> bool {
    let events: Vec<_> = block.events().iter().map(|span| span.event).collect();
    matches!(
        events.as_slice(),
        [
            Event::Start(Tag::Paragraph),
            Event::Start(Tag::Image { .. }),
            ..,
            Event::End(TagEnd::Image),
            Event::End(TagEnd::Paragraph),
        ]
    )
}

// WebKit can ignore break-after on adjacent blocks. Give it a single box
// for a heading and its introduction, or a paragraph introducing an image or code sample.
fn keep_with_next(block: &BlockNode, next: &BlockNode) -> bool {
    match block.kind {
        BlockKind::Heading => matches!(next.kind, BlockKind::Heading | BlockKind::Paragraph),
        BlockKind::Paragraph if !standalone_image(block) => match next.kind {
            BlockKind::HtmlBlock => HtmlImage::from_block(next).is_some(),
            BlockKind::Paragraph => standalone_image(next),
            BlockKind::CodeBlock => true,
            _ => false,
        },
        _ => false,
    }
}

/// One spelling of the label for the references and the definition of a note, which links and
/// numbers compare exactly. It is also their anchor: no heading has a colon in its own.
fn note_label(ast: &DocumentAst, label: &str) -> CowStr<'static> {
    let label = ast.footnote(label).map_or(label, |note| &note.label);
    format!("fn:{label}").into()
}

pub fn render(document: &Document) -> String {
    let mut output = String::from(HEADER);
    output.push_str("<title>");
    push_html(
        &mut output,
        [Event::Text(title(document).into())].into_iter(),
    );
    output.push_str("</title>\n");
    use presentation::{BORDER, QUOTE_BACKGROUND, QUOTE_RULE, SURFACE, TABLE_HEADER, TABLE_TEXT};
    writeln!(output, r#"<style>
pre, blockquote {{ margin: 1em 0; padding: .8em 1em; border: 1px solid #{BORDER:06x}; border-radius: .4em; background: #{SURFACE:06x}; }}
blockquote {{ --accent: #{QUOTE_RULE:06x}; border-inline-start: .25em solid var(--accent); background: #{QUOTE_BACKGROUND:06x}; }}
td, th {{ border: 1px solid #{BORDER:06x}; padding: .35em .65em; }}
th {{ background: #{TABLE_HEADER:06x}; color: #{TABLE_TEXT:06x}; font-weight: 700; }}
tbody tr:nth-child(even) {{ background: #{SURFACE:06x}; }}"#).unwrap();
    for style in &presentation::ALERTS {
        writeln!(output, ".markdown-alert-{} {{ --accent: #{:06x}; background: #{:06x}; --icon: url(data:image/svg+xml;base64,{}); }}",
            style.label.to_ascii_lowercase(), style.accent, style.tint, STANDARD.encode(style.colored_svg())).unwrap();
    }
    output.push_str(STYLE);
    let ast = document.ast();
    let mut grouped = false;
    let events = ast.blocks.iter().enumerate().flat_map(|(index, block)| {
        let join = ast
            .blocks
            .get(index + 1)
            .is_some_and(|next| keep_with_next(block, next));
        let start = (!grouped && join).then(|| Event::Html("<div class=\"print-group\">\n".into()));
        let end = (grouped && !join).then(|| Event::Html("</div>\n".into()));
        grouped = join;
        let picture = (block.kind == BlockKind::HtmlBlock)
            .then(|| HtmlImage::from_block(block))
            .flatten()
            .map(|picture| Event::Html(picture_html(document, picture).into()));
        let is_break = block.kind == BlockKind::PageBreak;
        let page_break = (is_break
            && index > 0
            && ast.blocks[index - 1].kind != BlockKind::PageBreak
            && ast.blocks[index + 1..]
                .iter()
                .any(|next| next.kind != BlockKind::PageBreak))
        .then(|| Event::Html("<div class=\"page-break\" aria-hidden=\"true\"></div>\n".into()));
        let mut disclosure = [None, None, None];
        let mut replace = is_break || picture.is_some();
        if let Some(section) = ast.disclosures.at(index).next() {
            if section.start == index {
                replace = true;
                let opening = match (section.open, section.summary.is_some()) {
                    (true, true) => "<details open>\n<summary>",
                    (true, false) => "<details open>\n",
                    (false, true) => "<details>\n<summary>",
                    (false, false) => "<details>\n",
                };
                disclosure[0] = Some(Event::Html(opening.into()));
                if let Some((_, label)) = &section.summary {
                    disclosure[1] = Some(Event::Text(label.as_str().into()));
                    disclosure[2] = Some(Event::Html("</summary>\n".into()));
                }
            } else if section.end == index {
                replace = true;
                disclosure[0] = Some(Event::Html("</details>\n".into()));
            } else if section.is_marker(index) {
                replace = true;
            }
        }
        start
            .into_iter()
            .chain(page_break)
            .chain(picture)
            .chain(disclosure.into_iter().flatten())
            .chain(
                block
                    .events()
                    .iter()
                    .filter(move |_| !replace)
                    .filter_map(|span| {
                        if let Some(html) = span.html {
                            inline_html(html)
                        } else {
                            Some(match span.event {
                                Event::Html(raw) | Event::InlineHtml(raw) => {
                                    Event::Html(tagfilter(raw).into_owned().into())
                                }
                                Event::InlineMath(latex) => Event::Html(math(latex, false).into()),
                                Event::DisplayMath(latex) => Event::Html(math(latex, true).into()),
                                Event::FootnoteReference(label) => {
                                    Event::FootnoteReference(note_label(ast, label))
                                }
                                Event::Start(Tag::FootnoteDefinition(label)) => {
                                    Event::Start(Tag::FootnoteDefinition(note_label(ast, label)))
                                }
                                event => event.clone(),
                            })
                        }
                    }),
            )
            .chain(end)
    });
    let events = events.flat_map(|event| {
        let title = match &event {
            Event::Start(Tag::BlockQuote(Some(kind))) => Some(Event::Html(
                format!(
                    "<div class=\"markdown-alert-title\">{}</div>\n",
                    presentation::alert(*kind).label
                )
                .into(),
            )),
            _ => None,
        };
        std::iter::once(event).chain(title)
    });
    let mut headings = document.ast().outline.iter();
    let mut images = Vec::new();
    let mut links = Vec::new();
    let mut body = String::new();
    push_html(
        &mut body,
        events.filter_map(|event| match event {
            Event::Start(Tag::Heading {
                level,
                id,
                classes,
                attrs,
            }) => {
                let anchor = headings
                    .next()
                    .map(|heading| heading.anchor.as_str().into());
                Some(Event::Start(Tag::Heading {
                    level,
                    id: id.or(anchor),
                    classes,
                    attrs,
                }))
            }
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let src = image_src(document.path(), &dest_url);
                images.push(src.is_some());
                src.map(|src| {
                    Event::Start(Tag::Image {
                        link_type,
                        dest_url: src.into(),
                        title,
                        id,
                    })
                })
            }
            Event::End(TagEnd::Image) => images.pop().filter(|active| *active).map(|_| event),
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let allowed = safe_link(&dest_url).is_some();
                links.push(allowed);
                allowed.then_some(Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                }))
            }
            Event::End(TagEnd::Link) => links.pop().filter(|active| *active).map(|_| event),
            event => Some(event),
        }),
    );
    output.push_str(&sanitizer(document).clean(&body).to_string());
    output.push_str("</body>\n</html>\n");
    output
}

fn image_src(document: Option<&Path>, destination: &str) -> Option<String> {
    if safe_link(destination).is_some()
        && let Some((scheme, rest)) = destination.split_once("://")
        && !rest.is_empty()
        && ["https", "http"]
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
    {
        return Some(destination.to_owned());
    }
    image(document, destination).map(|asset| {
        format!(
            "data:{};base64,{}",
            asset.mime,
            STANDARD.encode(asset.contents)
        )
    })
}

fn inline_html(html: &InlineHtml) -> Option<Event<'static>> {
    let markup = match html {
        InlineHtml::Break => "<br />".into(),
        InlineHtml::Rule => "<hr />".into(),
        InlineHtml::Start(style) => format!("<{}>", style.tag()).into(),
        InlineHtml::End(style) => format!("</{}>", style.tag()).into(),
        InlineHtml::Anchor(name) => format!("<a id=\"{}\"></a>", escape(name)).into(),
        InlineHtml::Omit => return None,
    };
    Some(Event::Html(markup))
}

/// A formula drawn as an SVG image in the color of the text, or its source when invalid.
fn math(latex: &str, display: bool) -> String {
    let class = if display {
        "math-display"
    } else {
        "math-inline"
    };
    let Ok(formula) = mden_math::render(latex, display) else {
        let delimiter = if display { "$$" } else { "$" };
        let error = if mden_math::ENABLED {
            " math-error"
        } else {
            ""
        };
        return format!(
            "<code class=\"{class}{error}\">{}</code>",
            escape(&format!("{delimiter}{latex}{delimiter}"))
        );
    };
    let svg = String::from_utf8_lossy(&formula.svg).replace("#000000", TEXT_COLOR);
    let scale = mden_math::SCALE;
    format!(
        "<span class=\"{class}\"><img src=\"data:image/svg+xml;base64,{}\" alt=\"{}\" style=\"width: {:.3}em; vertical-align: {:.3}em\"></span>",
        STANDARD.encode(svg),
        escape(latex),
        formula.width * scale,
        (formula.ascent - formula.height) * scale,
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn picture_html(document: &Document, picture: HtmlImage) -> String {
    use pulldown_cmark::Alignment;

    let alt = escape(&picture.alt);
    let data = |path| image_src(document.path(), path);
    let mut sources = String::new();
    let mut fallback = data(&picture.src);
    for source in &picture.sources {
        let mut candidates = Vec::new();
        for candidate in &source.candidates {
            if let Some(src) = data(&candidate.src) {
                fallback.get_or_insert_with(|| src.clone());
                candidates.push(
                    candidate
                        .descriptor
                        .as_ref()
                        .map_or_else(|| src.clone(), |descriptor| format!("{src} {descriptor}")),
                );
            }
        }
        if !candidates.is_empty() {
            sources.push_str("<source");
            for (name, value) in [
                ("media", &source.media),
                ("type", &source.image_type),
                ("sizes", &source.sizes),
            ] {
                if let Some(value) = value {
                    write!(sources, " {name}=\"{}\"", escape(value)).ok();
                }
            }
            write!(sources, " srcset=\"{}\">", escape(&candidates.join(", "))).ok();
        }
    }
    let Some(fallback) = fallback else {
        return alt;
    };
    let class = match picture.alignment {
        Alignment::Center => " class=\"image-center\"",
        Alignment::Right => " class=\"image-right\"",
        _ => "",
    };
    let mut html = format!("<div{class}>");
    if !sources.is_empty() {
        html.push_str("<picture>");
        html.push_str(&sources);
    }
    write!(html, "<img src=\"{}\" alt=\"{alt}\"", escape(&fallback)).ok();
    match picture.width {
        Some(ImageWidth::Pixels(width)) => {
            write!(html, " width=\"{width}\"").ok();
        }
        Some(ImageWidth::Percent(width)) => {
            write!(html, " style=\"width:{width}%\"").ok();
        }
        None => {}
    }
    html.push('>');
    if !sources.is_empty() {
        html.push_str("</picture>");
    }
    html.push_str("</div>\n");
    html
}
