use std::path::{Path, PathBuf};

use gpui::{
    App, DefiniteLength, IntoElement, RenderOnce, Resource, Window, div, img, prelude::*, px,
    relative,
};
use mden_core::BlockNode;
use pulldown_cmark::{Alignment, Event};
use quick_xml::{Reader, escape::unescape, events::Event as HtmlEvent};

use super::local_image;

#[derive(IntoElement)]
pub(super) struct HtmlImage {
    location: PathBuf,
    alt: String,
    alignment: Alignment,
    width: Option<DefiniteLength>,
}

impl HtmlImage {
    pub(super) fn from_block(block: &BlockNode, path: Option<&Path>) -> Option<Self> {
        let html: String = block
            .events
            .iter()
            .filter_map(|span| match &span.event {
                Event::Html(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect();
        let mut reader = Reader::from_str(&html);
        reader.config_mut().trim_text(true);
        // HTML permits a void img tag inside p without an XML-style closing slash.
        reader.config_mut().check_end_names = false;

        let mut alignment = Alignment::None;
        let (tag, wrapped) = match reader.read_event().ok()? {
            HtmlEvent::Start(p) if p.name().as_ref().eq_ignore_ascii_case("p") => {
                for attribute in p.html_attributes() {
                    let attribute = attribute.ok()?;
                    if attribute.key.as_ref().eq_ignore_ascii_case("align") {
                        let value = unescape(&attribute.value).ok()?;
                        if value.eq_ignore_ascii_case("center") {
                            alignment = Alignment::Center;
                        } else if value.eq_ignore_ascii_case("right") {
                            alignment = Alignment::Right;
                        }
                    }
                }
                (reader.read_event().ok()?, true)
            }
            tag => (tag, false),
        };

        let (HtmlEvent::Start(image) | HtmlEvent::Empty(image)) = tag else {
            return None;
        };
        if !image.name().as_ref().eq_ignore_ascii_case("img") {
            return None;
        }
        let mut location = None;
        let mut alt = String::new();
        let mut width = None;
        for attribute in image.html_attributes() {
            let attribute = attribute.ok()?;
            let key = attribute.key.as_ref();
            if key.eq_ignore_ascii_case("src") {
                let src = unescape(&attribute.value).ok()?;
                let src = src.trim();
                if !src.is_empty() {
                    location = local_image(path, src);
                }
            } else if key.eq_ignore_ascii_case("alt") {
                alt = unescape(&attribute.value).ok()?.into_owned();
            } else if key.eq_ignore_ascii_case("width") {
                let value = unescape(&attribute.value).ok()?;
                width = image_width(value.trim());
            }
        }
        if wrapped
            && !matches!(reader.read_event().ok()?, HtmlEvent::End(p) if p.name().as_ref().eq_ignore_ascii_case("p"))
        {
            return None;
        }
        if !matches!(reader.read_event().ok()?, HtmlEvent::Eof) {
            return None;
        }

        Some(Self {
            location: location?,
            alt,
            alignment,
            width,
        })
    }
}

fn image_width(value: &str) -> Option<DefiniteLength> {
    if let Some(percent) = value.strip_suffix('%') {
        let percent: f32 = percent.parse().ok()?;
        return (percent.is_finite() && percent >= 0.).then(|| relative(percent.min(100.) / 100.));
    }
    let pixels: u32 = value.parse().ok()?;
    Some(px(pixels as f32).into())
}

impl RenderOnce for HtmlImage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let resource = Resource::from(self.location);
        let row = div()
            .w_full()
            .flex()
            .py_2()
            .when(self.alignment == Alignment::Center, |row| {
                row.justify_center()
            })
            .when(self.alignment == Alignment::Right, |row| row.justify_end());
        match window.use_asset::<gpui::ImgResourceLoader>(&resource, cx) {
            Some(Ok(image)) => {
                let dimensions = image.size(0);
                row.child(
                    div()
                        .relative()
                        .w(self
                            .width
                            .unwrap_or_else(|| px(dimensions.width.0 as f32).into()))
                        .max_w_full()
                        .aspect_ratio(dimensions.width.0 as f32 / dimensions.height.0 as f32)
                        .child(img(image).absolute().inset_0().size_full()),
                )
            }
            Some(Err(_)) => row.child(self.alt),
            None => row,
        }
    }
}

#[cfg(test)]
mod tests {
    use mden_core::{BlockKind, Document};

    use super::*;

    fn parse(source: &str) -> Option<HtmlImage> {
        let document = Document::new(source, Some(PathBuf::from("project/README.md")));
        let block = document.ast().blocks.first()?;
        assert_eq!(block.kind, BlockKind::HtmlBlock);
        HtmlImage::from_block(block, document.path())
    }

    #[test]
    fn recognizes_readme_images_with_alignment_and_width() {
        let image = parse(concat!(
            "<p align=\"center\">\n",
            "  <img src=\"screenshots/win-dark-1920.webp\" alt=\"Oxyde on Windows\" width=\"100%\" />\n",
            "</p>\n",
        ))
        .unwrap();
        assert_eq!(
            image.location,
            Path::new("project/screenshots/win-dark-1920.webp")
        );
        assert_eq!(image.alt, "Oxyde on Windows");
        assert_eq!(image.alignment, Alignment::Center);
        assert_eq!(image.width, Some(relative(1.)));

        let image = parse("<P ALIGN=right>\n<IMG SRC=\"a&amp;b.webp\" WIDTH=240>\n</P>").unwrap();
        assert_eq!(image.location, Path::new("project/a&b.webp"));
        assert_eq!(image.alignment, Alignment::Right);
        assert_eq!(image.width, Some(px(240.).into()));
        assert!(parse("<img src=\"local.webp\">").is_some());
    }

    #[test]
    fn leaves_mixed_html_and_remote_images_literal() {
        for html in [
            "<p>Text <img src=\"local.webp\" /></p>",
            "<p><img src=\"local.webp\" /><br></p>",
            "<div><img src=\"local.webp\" /></div>",
            "<img src=\"https://example.com/image.webp\">",
            "<img src=\"%2f%5cexample.com/image.webp\">",
        ] {
            assert!(parse(html).is_none(), "{html}");
        }
    }
}
