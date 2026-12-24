use std::path::Path;

use gpui::{
    App, DefiniteLength, Entity, IntoElement, RenderOnce, Resource, Window, div, img, prelude::*,
    px, relative,
};
use mden_core::{
    BlockNode,
    html::{ColorScheme, HtmlImage as SourceImage, ImageWidth},
};
use pulldown_cmark::Alignment;

use super::{
    image_resource,
    images::{Images, State},
};
use crate::{icons::attach_tooltip, theme::Palette};

pub(super) struct ReaderImage {
    choices: Vec<Resource>,
    alt: String,
    alignment: Alignment,
    width: Option<DefiniteLength>,
    title: Option<String>,
    id: usize,
    theme: Palette,
}

impl ReaderImage {
    pub(super) fn from_block(
        block: &BlockNode,
        path: Option<&Path>,
        scheme: ColorScheme,
        theme: Palette,
    ) -> Option<Self> {
        let image = SourceImage::from_block(block)?;
        let choices: Vec<_> = image
            .variants(scheme)
            .filter_map(|src| image_resource(path, src))
            .chain(image_resource(path, &image.src))
            .collect();
        if choices.is_empty() {
            return None;
        }
        let width = image.width.map(|width| match width {
            ImageWidth::Pixels(pixels) => px(pixels as f32).into(),
            ImageWidth::Percent(percent) => relative(percent / 100.),
        });
        Some(Self {
            choices,
            alt: image.alt,
            alignment: image.alignment,
            width,
            title: None,
            id: 0,
            theme,
        })
    }

    pub(super) fn markdown(
        id: usize,
        location: Option<Resource>,
        alt: String,
        title: String,
        alignment: Alignment,
        theme: Palette,
    ) -> Self {
        Self {
            choices: location.into_iter().collect(),
            alt,
            alignment,
            width: None,
            title: (!title.is_empty()).then_some(title),
            id,
            theme,
        }
    }

    pub(super) fn shown(self, images: Entity<Images>) -> ShownImage {
        ShownImage {
            image: self,
            images,
        }
    }
}

/// An image drawn from the images loaded for its document.
#[derive(IntoElement)]
pub(super) struct ShownImage {
    image: ReaderImage,
    images: Entity<Images>,
}

impl RenderOnce for ShownImage {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { image, images } = self;
        let row = div()
            .w_full()
            .flex()
            .py_2()
            .when(image.alignment == Alignment::Center, |row| {
                row.justify_center()
            })
            .when(image.alignment == Alignment::Right, |row| row.justify_end());
        for resource in &image.choices {
            match images.update(cx, |images, cx| images.load(resource, cx)) {
                State::Ready(picture) => {
                    let frame = div()
                        .id(("image", image.id))
                        .relative()
                        .w(image.width.unwrap_or_else(|| picture.size.width.into()))
                        .max_w_full()
                        .flex_shrink_0()
                        .aspect_ratio(picture.size.width / picture.size.height)
                        .child(img(picture.image).absolute().inset_0().size_full());
                    return row.child(frame.when_some(image.title, |frame, title| {
                        attach_tooltip(frame, gpui::SharedString::from(title), image.theme)
                    }));
                }
                State::Failed => continue,
                State::Loading => return row,
            }
        }
        row.child(
            div()
                .text_color(gpui::rgb(image.theme.muted))
                .child(image.alt),
        )
    }
}

#[cfg(test)]
mod tests {
    use mden_core::{BlockKind, Document};
    use std::path::PathBuf;

    use super::*;

    fn parse(source: &str) -> Option<ReaderImage> {
        let document = Document::new(source, Some(PathBuf::from("project/README.md")));
        let block = document.ast().blocks.first()?;
        assert_eq!(block.kind, BlockKind::HtmlBlock);
        let themes = crate::theme::Themes::load().unwrap();
        ReaderImage::from_block(block, document.path(), ColorScheme::Dark, themes.dark)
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
            image.choices,
            [Resource::from(PathBuf::from(
                "project/screenshots/win-dark-1920.webp"
            ))]
        );
        assert_eq!(image.alt, "Oxyde on Windows");
        assert_eq!(image.alignment, Alignment::Center);
        assert_eq!(image.width, Some(relative(1.)));

        let image = parse("<P ALIGN=right>\n<IMG SRC=\"a&amp;b.webp\" WIDTH=240>\n</P>").unwrap();
        assert_eq!(
            image.choices,
            [Resource::from(PathBuf::from("project/a&b.webp"))]
        );
        assert_eq!(image.alignment, Alignment::Right);
        assert_eq!(image.width, Some(px(240.).into()));
        assert!(parse("<img src=\"local.webp\">").is_some());
    }

    #[test]
    fn leaves_mixed_html_and_unsupported_image_schemes_literal() {
        for html in [
            "<p>Text <img src=\"local.webp\" /></p>",
            "<p><img src=\"local.webp\" /><br></p>",
            "<div><img src=\"local.webp\" /></div>",
            "<img src=\"ftp://example.com/image.webp\">",
            "<img src=\"%2f%5cexample.com/image.webp\">",
        ] {
            assert!(parse(html).is_none(), "{html}");
        }
    }

    #[test]
    fn picture_selects_a_source_for_the_theme_before_the_fallback() {
        let img = parse(concat!(
            "<picture>\n",
            "<source media=\"(prefers-color-scheme: light)\" srcset=\"light.svg\">\n",
            "<source media=\"(prefers-color-scheme: dark)\" srcset=\"https://example.com/dark.svg\">\n",
            "<img src=\"fallback.svg\" alt=\"Screenshot\">\n",
            "</picture>\n",
        )).unwrap();
        assert_eq!(
            img.choices,
            [
                Resource::Uri("https://example.com/dark.svg".into()),
                Resource::from(PathBuf::from("project/fallback.svg")),
            ]
        );
    }
}
