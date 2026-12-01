use std::{ops::Range, sync::LazyLock};

use pulldown_cmark::{Event, LinkType, Tag, TagEnd};
use regex::Regex;

use crate::SpannedEvent;

static CANDIDATES: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
    Regex::new(concat!(
        r"https?://[^\s<>]+|www\.[^\s<>]+|",
        r"xmpp:[\pL\pN._+\-]+@[\pL\pN_\-]+(?:\.[\pL\pN_\-]+)+(?:/[\pL\pN@.]+)?|",
        r"(?:mailto:)?[\pL\pN._+\-]+@[\pL\pN_\-]+(?:\.[\pL\pN_\-]+)+",
    ))
});

#[derive(Default)]
pub(crate) struct SpannedEvents {
    events: Vec<SpannedEvent>,
    literal_depth: usize,
    written: usize,
}

impl SpannedEvents {
    pub fn reuse(events: Vec<SpannedEvent>, keep_all: bool) -> Self {
        let written = if keep_all { events.len() } else { 0 };
        Self {
            events,
            written,
            literal_depth: 0,
        }
    }

    pub fn push(&mut self, source: &str, event: Event<'_>, range: Range<usize>) {
        match event {
            Event::Start(
                Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. } | Tag::MetadataBlock(_),
            ) => {
                self.literal_depth += 1;
            }
            Event::End(
                TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image | TagEnd::MetadataBlock(_),
            ) => {
                self.literal_depth -= 1;
            }
            Event::Text(ref text)
                if self.literal_depth == 0
                    && (text.contains('@') || text.contains("://") || text.contains("www."))
                    && source.get(range.clone()) == Some(text.as_ref())
                    && let Ok(regex) = &*CANDIDATES =>
            {
                self.push_links(source, text, range.start, regex);
                return;
            }
            _ => {}
        }
        self.store(event, range);
    }

    pub fn finish(mut self) -> Vec<SpannedEvent> {
        self.events.truncate(self.written);
        self.events
    }

    fn store(&mut self, event: Event<'_>, byte_range: Range<usize>) {
        if let Some(slot) = self.events.get_mut(self.written) {
            if slot.event != event {
                slot.event = event.into_static();
            }
            slot.byte_range = byte_range;
        } else {
            self.events.push(SpannedEvent {
                event: event.into_static(),
                byte_range,
            });
        }
        self.written += 1;
    }

    fn push_links(&mut self, source: &str, text: &str, offset: usize, regex: &Regex) {
        let mut end = 0;
        for candidate in regex.find_iter(text) {
            let start = candidate.start();
            let previous = source[..offset + start].chars().next_back();
            if previous.is_some_and(|c| !c.is_whitespace() && !"*_~(".contains(c)) {
                continue;
            }
            let Some((label, destination, link_type)) = link(candidate.as_str()) else {
                continue;
            };

            self.push_text(&text[end..start], offset + end);
            end = start + label.len();
            let range = offset + start..offset + end;
            self.store(
                Event::Start(Tag::Link {
                    link_type,
                    dest_url: destination.into(),
                    title: "".into(),
                    id: "".into(),
                }),
                range.clone(),
            );
            self.push_text(label, range.start);
            self.store(Event::End(TagEnd::Link), range);
        }
        self.push_text(&text[end..], offset + end);
    }

    fn push_text(&mut self, text: &str, start: usize) {
        if !text.is_empty() {
            self.store(Event::Text(text.into()), start..start + text.len());
        }
    }
}

fn link(candidate: &str) -> Option<(&str, String, LinkType)> {
    let url = trim_url(candidate);
    if let Some((_, rest)) = url.split_once("://") {
        let domain = rest.split(['/', '?', '#', ':']).next()?;
        return is_domain(domain).then(|| (url, url.to_owned(), LinkType::Autolink));
    }
    if let Some(rest) = url.strip_prefix("www.") {
        let domain = rest.split(['/', '?', '#', ':']).next()?;
        return is_domain(domain).then(|| (url, format!("http://{url}"), LinkType::Autolink));
    }
    let (_, address) = candidate.split_once('@')?;
    let domain = address.split('/').next()?;
    if !domain.chars().next_back()?.is_alphanumeric() {
        return None;
    }
    if candidate.starts_with("xmpp:") || candidate.starts_with("mailto:") {
        let label = candidate.trim_end_matches('.');
        return Some((label, label.to_owned(), LinkType::Autolink));
    }
    Some((candidate, format!("mailto:{candidate}"), LinkType::Email))
}

fn is_domain(domain: &str) -> bool {
    let mut parts = domain.rsplit('.');
    let valid_final_part = |part: &str| !part.is_empty() && !part.contains('_');
    parts.next().is_some_and(valid_final_part)
        && parts.next().is_some_and(valid_final_part)
        && domain
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !domain.contains("..")
        && !domain.starts_with('.')
}

fn trim_url(url: &str) -> &str {
    let punctuation = ['?', '!', '.', ',', ':', '*', '_', '~'];
    let mut url = url.trim_end_matches(punctuation);
    if url.ends_with(')') {
        let opened = url.bytes().filter(|&b| b == b'(').count();
        let closed = url.bytes().filter(|&b| b == b')').count();
        for _ in opened..closed {
            let Some(prefix) = url.strip_suffix(')') else {
                break;
            };
            url = prefix.trim_end_matches(punctuation);
        }
    }
    if let Some((prefix, entity)) = url.strip_suffix(';').and_then(|s| s.rsplit_once('&'))
        && !entity.is_empty()
        && entity.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return prefix;
    }
    url
}
