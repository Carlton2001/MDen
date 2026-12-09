use std::path::Path;

use gpui::{
    App, DefiniteLength, IntoElement, RenderOnce, Resource, Window, div, img, prelude::*, px,
    relative,
};
use mden_core::{
    BlockNode,
    html::{ColorScheme, HtmlImage as SourceImage, ImageWidth},
};
use pulldown_cmark::Alignment;

use super::image_resource;
use crate::{icons::attach_tooltip, theme::Palette};

#[derive(IntoElement)]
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
        theme: Palette,
    ) -> Self {
        Self {
            choices: location.into_iter().collect(),
            alt,
            alignment: Alignment::None,
            width: None,
            title: (!title.is_empty()).then_some(title),
            id,
            theme,
        }
    }
}

impl RenderOnce for ReaderImage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let row = div()
            .w_full()
            .flex()
            .py_2()
            .when(self.alignment == Alignment::Center, |row| {
                row.justify_center()
            })
            .when(self.alignment == Alignment::Right, |row| row.justify_end());
        for resource in &self.choices {
            match window.use_asset::<gpui::ImgResourceLoader>(resource, cx) {
                Some(Ok(image)) => {
                    let dimensions = image.size(0);
                    let frame = div()
                        .id(("image", self.id))
                        .relative()
                        .w(self
                            .width
                            .unwrap_or_else(|| px(dimensions.width.0 as f32).into()))
                        .max_w_full()
                        .flex_shrink_0()
                        .aspect_ratio(dimensions.width.0 as f32 / dimensions.height.0 as f32)
                        .child(img(image).absolute().inset_0().size_full());
                    return row.child(frame.when_some(self.title, |frame, title| {
                        attach_tooltip(frame, gpui::SharedString::from(title), self.theme)
                    }));
                }
                Some(Err(_)) => continue,
                None => return row,
            }
        }
        row.child(
            div()
                .text_color(gpui::rgb(self.theme.muted))
                .child(self.alt),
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
