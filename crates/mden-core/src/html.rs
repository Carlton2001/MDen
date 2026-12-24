use std::borrow::Cow;

use pulldown_cmark::{Alignment, Event};
use quick_xml::{
    Reader,
    escape::unescape,
    events::{BytesStart, Event as Token},
};

use crate::{BlockNode, ast::StoredEvent};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InlineStyle {
    Strong,
    Emphasis,
    Strike,
    Underline,
    Code,
    Keyboard,
    Subscript,
    Superscript,
    Mark,
}

impl InlineStyle {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Strong => "strong",
            Self::Emphasis => "em",
            Self::Strike => "del",
            Self::Underline => "ins",
            Self::Code => "code",
            Self::Keyboard => "kbd",
            Self::Subscript => "sub",
            Self::Superscript => "sup",
            Self::Mark => "mark",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InlineHtml {
    Break,
    Rule,
    Start(InlineStyle),
    End(InlineStyle),
    Anchor(String),
    Omit,
}

enum InlineToken {
    Html(InlineHtml),
    AnchorStart(String),
    AnchorEnd,
}

fn inline_token(raw: &str) -> Option<InlineToken> {
    let raw = raw.trim();
    let tag = raw.strip_prefix('<')?;
    let mut reader = Reader::from_str(raw);
    reader.config_mut().allow_unmatched_ends = true;
    let event = reader.read_event().ok()?;
    if matches!(event, Token::Comment(_)) && matches!(reader.read_event().ok()?, Token::Eof) {
        return Some(InlineToken::Html(InlineHtml::Omit));
    }
    let (name, closing) = match &event {
        Token::Start(start) | Token::Empty(start) => (start.name(), false),
        Token::End(end) => (end.name(), true),
        _ => return None,
    };
    let name = name.as_ref().to_ascii_lowercase();
    if name == "a" {
        if closing {
            return matches!(reader.read_event().ok()?, Token::Eof)
                .then_some(InlineToken::AnchorEnd);
        }
        let Token::Start(start) = event else {
            return None;
        };
        let mut attributes = start.html_attributes();
        let attribute = attributes.next()?.ok()?;
        let key = attribute.key.as_ref();
        if !(key.eq_ignore_ascii_case("name") || key.eq_ignore_ascii_case("id"))
            || attributes.next().is_some()
        {
            return None;
        }
        let name = decode(&attribute.value).into_owned();
        if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return None;
        }
        return match reader.read_event().ok()? {
            Token::Eof => Some(InlineToken::AnchorStart(name)),
            Token::End(end)
                if end.name().as_ref().eq_ignore_ascii_case("a")
                    && matches!(reader.read_event().ok()?, Token::Eof) =>
            {
                Some(InlineToken::Html(InlineHtml::Anchor(name)))
            }
            _ => None,
        };
    }
    if !matches!(reader.read_event().ok()?, Token::Eof) {
        return None;
    }
    let style = match name.as_str() {
        "br" if !closing => return Some(InlineToken::Html(InlineHtml::Break)),
        "hr" if !closing => return Some(InlineToken::Html(InlineHtml::Rule)),
        "b" | "strong" => InlineStyle::Strong,
        "i" | "em" | "var" => InlineStyle::Emphasis,
        "s" | "strike" | "del" => InlineStyle::Strike,
        "u" | "ins" => InlineStyle::Underline,
        "code" | "samp" => InlineStyle::Code,
        "kbd" => InlineStyle::Keyboard,
        "sub" => InlineStyle::Subscript,
        "sup" => InlineStyle::Superscript,
        "mark" => InlineStyle::Mark,
        _ => return None,
    };
    if tag.ends_with("/>") {
        return None;
    }
    Some(InlineToken::Html(if closing {
        InlineHtml::End(style)
    } else {
        InlineHtml::Start(style)
    }))
}

pub(crate) fn annotate_inline(events: &mut [StoredEvent]) {
    let mut open = Vec::new();
    let mut depth = 0;
    let mut anchor = None;
    // The first line of a comment of an HTML block, whose lines are events of their own.
    let mut comment = None;
    for index in 0..events.len() {
        if let Event::Html(raw) = &events[index].event {
            if let Some(start) = comment {
                if let Some((_, rest)) = raw.split_once("-->") {
                    // Text after the comment keeps its line visible.
                    let end = index + usize::from(rest.trim().is_empty());
                    for line in &mut events[start..end] {
                        line.html = Some(InlineHtml::Omit);
                    }
                    comment = None;
                }
                continue;
            }
            if let Some(rest) = raw.trim_start().strip_prefix("<!--")
                && !rest.contains("-->")
            {
                comment = Some(index);
                continue;
            }
            // The line break of a hidden line is an event of its own after `\r\n`.
            if raw.trim().is_empty()
                && index > 0
                && events[index - 1].html == Some(InlineHtml::Omit)
            {
                events[index].html = Some(InlineHtml::Omit);
                continue;
            }
        }
        let token = match &events[index].event {
            Event::InlineHtml(raw) | Event::Html(raw) => inline_token(raw),
            Event::Start(_) => {
                depth += 1;
                None
            }
            Event::End(_) => {
                while open.pop_if(|&mut (_, _, scope)| scope >= depth).is_some() {}
                comment = None;
                depth -= 1;
                None
            }
            _ => None,
        };
        match token {
            Some(InlineToken::Html(InlineHtml::Start(style))) => open.push((index, style, depth)),
            Some(InlineToken::Html(InlineHtml::End(style))) => {
                if let Some(&(start, _, _)) = open
                    .last()
                    .filter(|&&(_, tag, scope)| tag == style && scope == depth)
                {
                    open.pop();
                    events[start].html = Some(InlineHtml::Start(style));
                    events[index].html = Some(InlineHtml::End(style));
                }
            }
            Some(InlineToken::Html(tag)) => events[index].html = Some(tag),
            Some(InlineToken::AnchorStart(name)) => anchor = Some((index, name)),
            Some(InlineToken::AnchorEnd) => {
                if let Some((start, name)) = anchor.take().filter(|(start, _)| *start + 1 == index)
                {
                    events[start].html = Some(InlineHtml::Anchor(name));
                    events[index].html = Some(InlineHtml::Omit);
                }
            }
            None => {}
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorScheme {
    Light,
    Dark,
}

impl ColorScheme {
    fn matches(self, media: Option<&str>) -> bool {
        let Some(media) = media else { return true };
        let compact: String = media.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        compact.eq_ignore_ascii_case(match self {
            Self::Light => "(prefers-color-scheme:light)",
            Self::Dark => "(prefers-color-scheme:dark)",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageWidth {
    Pixels(u32),
    Percent(f32),
}

#[derive(Debug)]
pub struct HtmlImage {
    pub src: String,
    pub alt: String,
    pub alignment: Alignment,
    pub width: Option<ImageWidth>,
    pub sources: Vec<ImageSource>,
}

#[derive(Debug)]
pub struct ImageSource {
    pub media: Option<String>,
    pub image_type: Option<String>,
    pub sizes: Option<String>,
    pub candidates: Vec<ImageCandidate>,
}

#[derive(Debug)]
pub struct ImageCandidate {
    pub src: String,
    pub descriptor: Option<String>,
}

impl HtmlImage {
    pub fn variants(&self, theme: ColorScheme) -> impl Iterator<Item = &str> {
        self.sources
            .iter()
            .filter(move |source| theme.matches(source.media.as_deref()))
            .flat_map(|source| {
                source
                    .candidates
                    .iter()
                    .map(|candidate| candidate.src.as_str())
            })
    }

    pub fn from_block(block: &BlockNode) -> Option<Self> {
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
        reader.config_mut().check_end_names = false;
        let (tag, alignment, wrapped) = match reader.read_event().ok()? {
            Token::Start(p) if p.name().as_ref().eq_ignore_ascii_case("p") => {
                let align = attribute(&p, "align")?.unwrap_or_default();
                let alignment = match align.to_ascii_lowercase().as_str() {
                    "center" => Alignment::Center,
                    "right" => Alignment::Right,
                    _ => Alignment::None,
                };
                (reader.read_event().ok()?, alignment, true)
            }
            tag => (tag, Alignment::None, false),
        };
        let mut sources = Vec::new();
        let (tag, picture) = match tag {
            Token::Start(picture) if picture.name().as_ref().eq_ignore_ascii_case("picture") => {
                let image = loop {
                    let tag = reader.read_event().ok()?;
                    match &tag {
                        Token::Start(source) | Token::Empty(source)
                            if source.name().as_ref().eq_ignore_ascii_case("source") =>
                        {
                            if let Some(srcset) = attribute(source, "srcset")? {
                                sources.push(ImageSource {
                                    media: attribute(source, "media")?
                                        .filter(|value| !value.is_empty()),
                                    image_type: attribute(source, "type")?,
                                    sizes: attribute(source, "sizes")?,
                                    candidates: image_candidates(&srcset),
                                });
                            }
                        }
                        Token::Comment(_) => {}
                        _ => break tag,
                    }
                };
                (image, true)
            }
            tag => (tag, false),
        };
        let (Token::Start(img) | Token::Empty(img)) = tag else {
            return None;
        };
        if !img.name().as_ref().eq_ignore_ascii_case("img") {
            return None;
        }
        let src = attribute(&img, "src")?.filter(|src| !src.is_empty())?;
        let alt = attribute(&img, "alt")?.unwrap_or_default();
        let width = attribute(&img, "width")?.as_deref().and_then(image_width);
        if picture
            && !matches!(reader.read_event().ok()?, Token::End(end) if end.name().as_ref().eq_ignore_ascii_case("picture"))
        {
            return None;
        }
        if wrapped
            && !matches!(reader.read_event().ok()?, Token::End(end) if end.name().as_ref().eq_ignore_ascii_case("p"))
        {
            return None;
        }
        matches!(reader.read_event().ok()?, Token::Eof).then_some(Self {
            src,
            alt,
            alignment,
            width,
            sources,
        })
    }
}

fn image_candidates(mut value: &str) -> Vec<ImageCandidate> {
    let mut candidates = Vec::new();
    while !value.is_empty() {
        value = value.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if value.is_empty() {
            break;
        }
        let stop = value
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(value.len());
        let (url, rest) = value.split_at(stop);
        let src = url.trim_end_matches(',');
        let descriptor = if src.len() == url.len() {
            let (descriptor, rest) = rest.split_once(',').unwrap_or((rest, ""));
            value = rest;
            let descriptor = descriptor.trim();
            (!descriptor.is_empty()).then(|| descriptor.to_owned())
        } else {
            value = rest;
            None
        };
        candidates.push(ImageCandidate {
            src: src.to_owned(),
            descriptor,
        });
    }
    candidates
}

fn attribute(node: &BytesStart<'_>, key: &str) -> Option<Option<String>> {
    for attribute in node.html_attributes() {
        let attribute = attribute.ok()?;
        if attribute.key.as_ref().eq_ignore_ascii_case(key) {
            return Some(Some(decode(&attribute.value).trim().to_owned()));
        }
    }
    Some(None)
}

/// Expand the entities of an attribute, keeping an `&` that starts none as browsers do.
fn decode(value: &str) -> Cow<'_, str> {
    if let Ok(decoded) = unescape(value) {
        return decoded;
    }
    let mut decoded = String::with_capacity(value.len());
    let mut pieces = value.split('&');
    decoded.push_str(pieces.next().unwrap_or_default());
    for piece in pieces {
        let entity = piece.split_once(';').and_then(|(name, rest)| {
            let character = unescape(&format!("&{name};")).ok()?.into_owned();
            Some((character, rest))
        });
        match entity {
            Some((character, rest)) => {
                decoded.push_str(&character);
                decoded.push_str(rest);
            }
            None => {
                decoded.push('&');
                decoded.push_str(piece);
            }
        }
    }
    Cow::Owned(decoded)
}

fn image_width(value: &str) -> Option<ImageWidth> {
    if let Some(percent) = value.strip_suffix('%') {
        let percent: f32 = percent.parse().ok()?;
        return (percent.is_finite() && percent >= 0.)
            .then(|| ImageWidth::Percent(percent.min(100.)));
    }
    let pixels = value.strip_suffix("px").unwrap_or(value).trim_end();
    pixels.parse().ok().map(ImageWidth::Pixels)
}

/// Apply the GFM raw HTML tag filter. This operates on parser HTML events only.
pub fn tagfilter(raw: &str) -> Cow<'_, str> {
    let mut output = String::new();
    let mut copied = 0;
    for (offset, _) in raw.match_indices('<') {
        let rest = &raw[offset + 1..];
        let name = rest.strip_prefix('/').unwrap_or(rest);
        let end = name
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(name.len());
        let (name, rest) = name.split_at(end);
        if (rest.is_empty()
            || rest.starts_with("/>")
            || rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '>'))
            && [
                "title",
                "textarea",
                "style",
                "xmp",
                "iframe",
                "noembed",
                "noframes",
                "script",
                "plaintext",
            ]
            .iter()
            .any(|tag| name.eq_ignore_ascii_case(tag))
        {
            output.push_str(&raw[copied..offset]);
            output.push_str("&lt;");
            copied = offset + 1;
        }
    }
    if copied == 0 {
        Cow::Borrowed(raw)
    } else {
        output.push_str(&raw[copied..]);
        Cow::Owned(output)
    }
}
