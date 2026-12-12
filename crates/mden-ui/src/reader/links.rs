use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use gpui::{
    AnyElement, AvailableSpace, CursorStyle, Pixels, SharedString, TextAlign, TextLayout, canvas,
    div, point, prelude::*, size,
};

use super::Interaction;
use crate::{files::is_markdown, icons::attach_tooltip, theme::Palette};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum LinkAction {
    Anchor(String),
    Footnote(usize),
    External(SharedString),
    Local {
        path: PathBuf,
        fragment: Option<String>,
    },
}

impl LinkAction {
    pub fn parse(destination: &str, live: bool, has_document_path: bool) -> Option<Self> {
        let decode = |value: &str| {
            percent_encoding::percent_decode_str(value)
                .decode_utf8()
                .ok()
                .map(|value| value.into_owned())
        };
        if let Some(fragment) = destination.strip_prefix('#') {
            return decode(fragment).map(Self::Anchor);
        }
        if live || destination.chars().any(char::is_control) || destination.contains('\\') {
            return None;
        }
        if let Some((scheme, _)) = destination.split_once(':')
            && ["http", "https", "ftp", "mailto", "xmpp"]
                .iter()
                .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
        {
            return Some(Self::External(destination.to_owned().into()));
        }
        if !has_document_path {
            return None;
        }
        let (path, fragment) = destination
            .split_once('#')
            .map_or((destination, None), |(path, fragment)| {
                (path, decode(fragment))
            });
        if path.contains('?') {
            return None;
        }
        let path = decode(path)?;
        if path.starts_with('/') || path.contains([':', '\\']) || path.chars().any(char::is_control)
        {
            return None;
        }
        let path = Path::new(&path);
        is_markdown(path).then(|| Self::Local {
            path: path.to_owned(),
            fragment,
        })
    }
}

pub(super) struct Link {
    pub range: Range<usize>,
    pub destination: SharedString,
    pub action: Option<LinkAction>,
}

pub(super) fn overlay(
    layout: TextLayout,
    links: Vec<Link>,
    theme: Palette,
    interaction: Interaction,
) -> AnyElement {
    canvas(
        move |_, window, cx| {
            let bounds = layout.bounds();
            let line_height = layout.line_height();
            let align = window.text_style().text_align;
            let mut fragments = Vec::new();
            let mut y = bounds.top();
            let mut start = 0;
            for line in layout.line_layouts() {
                let unwrapped = &line.unwrapped_layout;
                let mut row_start = 0;
                let row_ends = line
                    .wrap_boundaries()
                    .iter()
                    .map(|boundary| line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix].index);
                for row_end in row_ends.chain([line.len()]) {
                    let left = unwrapped.x_for_index(row_start);
                    let right = unwrapped.x_for_index(row_end);
                    let spare_width = bounds.size.width - (right - left);
                    let offset = match align {
                        TextAlign::Left => Pixels::ZERO,
                        TextAlign::Center => spare_width / 2.,
                        TextAlign::Right => spare_width,
                    };
                    let from = start + row_start;
                    let to = start + row_end;
                    let first = links.partition_point(|link| link.range.end <= from);
                    for link in links[first..]
                        .iter()
                        .take_while(|link| link.range.start < to)
                    {
                        let x1 = unwrapped.x_for_index(link.range.start.max(from) - start);
                        let x2 = unwrapped.x_for_index(link.range.end.min(to) - start);
                        let width = (x2 - x1).abs();
                        if width <= Pixels::ZERO {
                            continue;
                        }
                        let origin = point(bounds.left() + offset + x1.min(x2) - left, y);
                        let mut hit = div()
                            .id(("link-fragment", fragments.len()))
                            .w(width)
                            .h(line_height);
                        if let Some(action) = link.action.clone() {
                            let interaction = interaction.clone();
                            hit =
                                hit.cursor(CursorStyle::PointingHand)
                                    .on_click(move |_, _, cx| {
                                        interaction.follow_link(&action, cx);
                                    });
                        }
                        let mut hit =
                            attach_tooltip(hit, link.destination.clone(), theme).into_any_element();
                        hit.layout_as_root(
                            size(width, line_height).map(AvailableSpace::Definite),
                            window,
                            cx,
                        );
                        hit.prepaint_at(origin, window, cx);
                        fragments.push(hit);
                    }
                    row_start = row_end;
                    y += line_height;
                }
                start += line.len() + 1;
            }
            fragments
        },
        |_, fragments, window, cx| {
            for mut fragment in fragments {
                fragment.paint(window, cx);
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_markdown_links_only_from_rendered_saved_documents() {
        assert_eq!(
            LinkAction::parse("../Guide%20MDen.MARKDOWN#%C3%A9t%C3%A9", false, true),
            Some(LinkAction::Local {
                path: PathBuf::from("../Guide MDen.MARKDOWN"),
                fragment: Some("été".into()),
            }),
        );
        assert_eq!(LinkAction::parse("SPECS.md", false, false), None);
        assert_eq!(LinkAction::parse("SPECS.md", true, true), None);
        assert_eq!(
            LinkAction::parse("#note", true, true),
            Some(LinkAction::Anchor("note".into()))
        );
        for destination in [
            "/guide.md",
            "//host/guide.md",
            "%2Fguide.md",
            "C%3A/guide.md",
            "file:///guide.md",
            "guide.pdf",
        ] {
            assert_eq!(
                LinkAction::parse(destination, false, true),
                None,
                "{destination}"
            );
        }
    }
}
