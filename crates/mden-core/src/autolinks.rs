use std::{ops::Range, sync::LazyLock};

use pulldown_cmark::{Event, LinkType, Tag, TagEnd};
use regex::Regex;

use crate::SpannedEvent;

static CANDIDATES: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:https?|ftp)://[^\s<>]+|www\.[^\s<>]+|",
        r"xmpp:[\pL\pN._+\-]+@[\pL\pN_\-]+(?:\.[\pL\pN_\-]+)+(?:/[\pL\pN@.]+)?|",
        r"(?:mailto:)?[\pL\pN._+\-]+@[\pL\pN_\-]+(?:\.[\pL\pN_\-]+)+",
    ))
});

#[derive(Default)]
pub(crate) struct SpannedEvents {
    events: Vec<SpannedEvent>,
    literal_depth: usize,
    written: usize,
    pending_text: Option<Range<usize>>,
}

impl SpannedEvents {
    pub fn reuse(events: Vec<SpannedEvent>, keep_all: bool) -> Self {
        let written = if keep_all { events.len() } else { 0 };
        Self {
            events,
            written,
            literal_depth: 0,
            pending_text: None,
        }
    }

    pub fn push(&mut self, source: &str, event: Event<'_>, range: Range<usize>) {
        if self.literal_depth == 0
            && let Event::Text(text) = &event
            && source.get(range.clone()) == Some(text.as_ref())
        {
            if let Some(pending) = &mut self.pending_text
                && pending.end == range.start
            {
                pending.end = range.end;
                return;
            }
            self.flush_text(source);
            self.pending_text = Some(range);
            return;
        }
        self.flush_text(source);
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
            _ => {}
        }
        self.store(event, range);
    }

    pub fn finish(mut self, source: &str) -> Vec<SpannedEvent> {
        self.flush_text(source);
        self.events.truncate(self.written);
        self.events
    }

    fn flush_text(&mut self, source: &str) {
        if let Some(range) = self.pending_text.take() {
            let text = &source[range.clone()];
            if (text.contains('@') || text.contains("://") || text.contains("www."))
                && let Ok(regex) = &*CANDIDATES
            {
                self.push_links(source, text, range.start, regex);
            } else {
                self.store(Event::Text(text.into()), range);
            }
        }
    }

    fn store(&mut self, event: Event<'_>, byte_range: Range<usize>) {
        if let Some(slot) = self.events.get_mut(self.written) {
            if slot.event != event {
                slot.event = event.into_static();
            }
            slot.byte_range = byte_range;
            slot.html = None;
        } else {
            self.events.push(SpannedEvent {
                event: event.into_static(),
                byte_range,
                html: None,
            });
        }
        self.written += 1;
    }

    fn push_links(&mut self, source: &str, text: &str, offset: usize, regex: &Regex) {
        let mut end = 0;
        for candidate in regex.find_iter(text) {
            let mut start = candidate.start();
            let mut value = candidate.as_str();
            let previous = source[..offset + start].chars().next_back();
            let boundary = previous.is_none_or(|c| c.is_whitespace() || "*_~(\"'".contains(c))
                || previous == Some('/') && value.starts_with("mailto:");
            if !boundary {
                if value.contains("://") || value.starts_with("www.") || previous == Some('@') {
                    continue;
                }
                if let Some((scheme, address)) = value.split_once(':') {
                    start += scheme.len() + 1;
                    value = address;
                }
            }
            let Some((label, destination)) = link(value) else {
                continue;
            };

            self.push_text(&text[end..start], offset + end);
            end = start + label.len();
            let range = offset + start..offset + end;
            self.store(
                Event::Start(Tag::Link {
                    link_type: LinkType::Autolink,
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

fn link(candidate: &str) -> Option<(&str, String)> {
    let url = trim_url(candidate);
    if let Some((_, rest)) = url.split_once("://") {
        let domain = rest.split(['/', '?', '#', ':']).next()?;
        return is_domain(domain, false).then(|| (url, url.to_owned()));
    }
    if let Some(rest) = url.strip_prefix("www.") {
        let domain = rest.split(['/', '?', '#', ':']).next()?;
        return is_domain(domain, true).then(|| (url, format!("http://{url}")));
    }
    let (_, address) = candidate.split_once('@')?;
    let domain = address.split('/').next()?;
    if !domain.chars().next_back()?.is_alphanumeric() {
        return None;
    }
    if candidate.starts_with("xmpp:") || candidate.starts_with("mailto:") {
        let label = candidate.trim_end_matches('.');
        return Some((label, label.to_owned()));
    }
    Some((candidate, format!("mailto:{candidate}")))
}

fn is_domain(domain: &str, require_dot: bool) -> bool {
    let mut parts = domain.rsplit('.');
    let valid_final_part = |part: &str| !part.is_empty() && !part.contains('_');
    parts.next().is_some_and(valid_final_part)
        && parts.next().map_or(!require_dot, valid_final_part)
        && domain.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || !c.is_ascii() && !c.is_whitespace()
                || matches!(c, '.' | '_' | '-')
        })
        && !domain.contains("..")
        && !domain.starts_with('.')
}

fn trim_url(url: &str) -> &str {
    let punctuation = ['?', '!', '.', ',', ':', '*', '_', '~', '"', '\''];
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
