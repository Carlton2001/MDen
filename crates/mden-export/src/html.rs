use std::{borrow::Cow, fmt::Write as _, sync::LazyLock};

use base64::{Engine, engine::general_purpose::STANDARD};
use mden_core::{
    BlockKind, Document,
    html::{HtmlImage, ImageWidth, InlineHtml, tagfilter},
};
use pulldown_cmark::{Event, Tag, TagEnd, html::push_html};

use crate::{image, safe_link, title};

const HEADER: &str = r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data: https: http:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
"#;

const STYLE: &str = r#"<style>
body { max-width: 76ch; margin: 3rem auto; padding: 0 1.25rem; color: #24292f; background: #fff; font: 1rem/1.65 system-ui, sans-serif; overflow-wrap: anywhere; }
img { max-width: 100%; height: auto; }
.image-center { text-align: center; }
.image-right { text-align: right; }
blockquote { margin-inline: 0; padding-inline: 1rem; border-inline-start: .25rem solid #b5c3d0; }
.markdown-alert-note, .markdown-alert-tip, .markdown-alert-important, .markdown-alert-warning, .markdown-alert-caution { padding: .5rem 1rem; background: #f5f7fa; border-inline-start: .25rem solid #506e8d; }
.markdown-alert-title { font-weight: 700; }
pre { padding: .75rem; background: #f0f3f6; white-space: pre-wrap; }
table { border-collapse: collapse; }
td, th { border: 1px solid #c5cdd5; padding: .3rem .6rem; }
.page-break { border-top: 1px dashed #9ca8b3; margin-block: 2rem; }
@media print {
  body { max-width: none; margin: 0; padding: 0; }
  .page-break { break-after: page; page-break-after: always; border: 0; margin: 0; }
  pre, img { break-inside: avoid; }
}
</style>
</head>
<body>
"#;

static SANITIZER: LazyLock<ammonia::Builder<'static>> = LazyLock::new(|| {
    let mut sanitizer = ammonia::Builder::default();
    sanitizer
        .link_rel(None)
        .add_tags(&[
            "details", "summary", "picture", "source", "input", "mark", "kbd", "wbr",
        ])
        .add_generic_attributes(&["id", "class", "aria-hidden"])
        .add_tag_attributes("a", &["name"])
        .add_tag_attributes("details", &["open"])
        .add_tag_attributes("input", &["checked", "disabled", "type"])
        .set_tag_attribute_value("input", "type", "checkbox")
        .set_tag_attribute_value("input", "disabled", "")
        .add_tag_attributes("source", &["media", "srcset", "type", "sizes"])
        .add_tag_attributes("img", &["srcset", "style"])
        .add_tag_attributes("td", &["style"])
        .add_tag_attributes("th", &["style"])
        .filter_style_properties(["text-align", "width"].into_iter().collect())
        .url_schemes(
            ["http", "https", "ftp", "mailto", "xmpp", "data"]
                .into_iter()
                .collect(),
        )
        .attribute_filter(|element, name, value| match (element, name) {
            ("a", "href") => safe_link(value).map(Cow::Borrowed),
            ("img", "src") if value.starts_with("data:") => value
                .starts_with("data:image/")
                .then_some(Cow::Borrowed(value)),
            _ => Some(Cow::Borrowed(value)),
        });
    sanitizer
});

pub fn render(document: &Document) -> String {
    let mut output = String::from(HEADER);
    output.push_str("<title>");
    push_html(
        &mut output,
        [Event::Text(title(document).into())].into_iter(),
    );
    output.push_str("</title>\n");
    output.push_str(STYLE);
    let ast = document.ast();
    let events = ast.blocks.iter().enumerate().flat_map(|(index, block)| {
        let picture = (block.kind == BlockKind::HtmlBlock)
            .then(|| HtmlImage::from_block(block))
            .flatten()
            .map(|picture| Event::Html(picture_html(document, picture).into()));
        let page_break = (block.kind == BlockKind::PageBreak)
            .then(|| Event::Html("<div class=\"page-break\" aria-hidden=\"true\"></div>\n".into()));
        let mut disclosure = [None, None, None];
        let mut replace = page_break.is_some() || picture.is_some();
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
        page_break
            .into_iter()
            .chain(picture)
            .chain(disclosure.into_iter().flatten())
            .chain(
                block
                    .events
                    .iter()
                    .filter(move |_| !replace)
                    .filter_map(|span| {
                        if let Some(html) = &span.html {
                            inline_html(html)
                        } else {
                            Some(match &span.event {
                                Event::Html(raw) | Event::InlineHtml(raw) => {
                                    Event::Html(tagfilter(raw).into_owned().into())
                                }
                                event => event.clone(),
                            })
                        }
                    }),
            )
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
                let src = image_src(document, &dest_url);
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
    output.push_str(&SANITIZER.clean(&body).to_string());
    output.push_str("</body>\n</html>\n");
    output
}

fn image_src(document: &Document, destination: &str) -> Option<String> {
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

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn picture_html(document: &Document, picture: HtmlImage) -> String {
    use pulldown_cmark::Alignment;

    let alt = escape(&picture.alt);
    let data = |path| image_src(document, path);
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
