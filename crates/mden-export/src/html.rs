use base64::{Engine, engine::general_purpose::STANDARD};
use mden_core::{BlockKind, Document};
use pulldown_cmark::{Event, Tag, TagEnd, html::push_html};

use crate::{image, literal_html, safe_link, title};

const HEADER: &str = r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
"#;

const STYLE: &str = r#"<style>
body { max-width: 76ch; margin: 3rem auto; padding: 0 1.25rem; color: #24292f; background: #fff; font: 1rem/1.65 system-ui, sans-serif; overflow-wrap: anywhere; }
img { max-width: 100%; height: auto; }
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

pub fn render(document: &Document) -> String {
    let mut output = String::from(HEADER);
    output.push_str("<title>");
    push_html(
        &mut output,
        [Event::Text(title(document).into())].into_iter(),
    );
    output.push_str("</title>\n");
    output.push_str(STYLE);
    let events = document.ast().blocks.iter().flat_map(|block| {
        let page_break = (block.kind == BlockKind::PageBreak)
            .then(|| Event::Html("<div class=\"page-break\" aria-hidden=\"true\"></div>\n".into()));
        page_break.into_iter().chain(
            block
                .events
                .iter()
                .filter(move |_| block.kind != BlockKind::PageBreak)
                .map(|span| literal_html(span.event.clone())),
        )
    });
    let mut headings = document.ast().outline.iter();
    let mut images = Vec::new();
    let mut links = Vec::new();
    push_html(
        &mut output,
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
                let asset = image(document, &dest_url);
                images.push(asset.is_some());
                asset.map(|asset| {
                    Event::Start(Tag::Image {
                        link_type,
                        dest_url: format!(
                            "data:{};base64,{}",
                            asset.mime,
                            STANDARD.encode(asset.contents)
                        )
                        .into(),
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
    output.push_str("</body>\n</html>\n");
    output
}
