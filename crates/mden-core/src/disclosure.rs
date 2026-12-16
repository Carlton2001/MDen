use std::{collections::VecDeque, ops::Range, sync::LazyLock};

use pulldown_cmark::{Event, Tag, TagEnd};
use regex::Regex;

use crate::BlockNode;

#[derive(Clone, Debug, PartialEq)]
pub struct Disclosure {
    pub start: usize,
    pub end: usize,
    pub summary: Option<(usize, String)>,
    pub open: bool,
    parent: Option<usize>,
}

impl Disclosure {
    pub fn is_marker(&self, block: usize) -> bool {
        block == self.start
            || block == self.end
            || self
                .summary
                .as_ref()
                .is_some_and(|(summary, _)| block == *summary)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disclosures {
    sections: Vec<Disclosure>,
    innermost: Vec<Option<usize>>,
}

impl Disclosures {
    /// Sections containing this block, from innermost to outermost, including their markers.
    pub fn at(&self, block: usize) -> impl Iterator<Item = &Disclosure> {
        let inner = self.innermost.get(block).copied().flatten();
        std::iter::successors(inner, |&index| self.sections[index].parent)
            .map(|index| &self.sections[index])
    }

    pub(crate) fn index(blocks: &[BlockNode]) -> Self {
        let mut pending = Vec::<Disclosure>::new();
        let mut sections = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            match &block.index.marker {
                Some(Marker::Open(open)) => pending.push(Disclosure {
                    start: index,
                    end: index,
                    summary: None,
                    open: *open,
                    parent: None,
                }),
                Some(Marker::Summary(label)) => {
                    if let Some(section) = pending.last_mut().filter(|item| item.start + 1 == index)
                    {
                        section.summary = Some((index, label.clone()));
                    }
                }
                Some(Marker::Close) => {
                    if let Some(mut section) = pending.pop() {
                        section.end = index;
                        sections.push(section);
                    }
                }
                None => {}
            }
        }
        if sections.is_empty() {
            return Self::default();
        }
        sections.sort_unstable_by_key(|section| section.start);
        let mut innermost = vec![None; blocks.len()];
        let mut parent: Option<usize> = None;
        let mut next = 0;
        for (index, inner) in innermost.iter_mut().enumerate() {
            while let Some(current) = parent.filter(|&current| sections[current].end < index) {
                parent = sections[current].parent;
            }
            if let Some(section) = sections.get_mut(next).filter(|item| item.start == index) {
                section.parent = parent;
                parent = Some(next);
                next += 1;
            }
            *inner = parent;
        }
        Self {
            sections,
            innermost,
        }
    }
}

/// An HTML block that opens, labels or closes a disclosure section.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Marker {
    Open(bool),
    Summary(String),
    Close,
}

pub(crate) fn marker(line: &str) -> Option<Marker> {
    static OPEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)^<details(?:[\t ]+(open)(?:[\t ]*=[\t ]*(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s"'=<>`]+))?)?[\t ]*>$"#)
            .expect("valid details opening tag pattern")
    });
    static SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^<summary[\t ]*>(.*)</summary[\t ]*>$").expect("valid summary tag pattern")
    });
    let line = line.trim();
    if !line.starts_with('<') || line.contains(['\n', '\r']) {
        return None;
    }
    if line
        .strip_suffix('>')?
        .trim_end()
        .eq_ignore_ascii_case("</details")
    {
        return Some(Marker::Close);
    }
    if let Some(open) = OPEN.captures(line) {
        return Some(Marker::Open(open.get(1).is_some()));
    }
    let label = SUMMARY.captures(line)?.get(1)?.as_str();
    Some(Marker::Summary(label.trim().to_owned()))
}

/// CommonMark groups consecutive HTML lines, even when they belong to different sections.
/// Keep all other HTML blocks intact, including comments and mixed HTML content.
pub(crate) fn split_marker_blocks<'a>(
    source: &'a str,
    mut events: impl Iterator<Item = (Event<'a>, Range<usize>)> + 'a,
) -> impl FnMut(bool) -> Option<(Event<'a>, Range<usize>)> + 'a {
    let mut pending = VecDeque::new();
    move |top_level| {
        if let Some(event) = pending.pop_front() {
            return Some(event);
        }
        let (event, range) = events.next()?;
        if !top_level || !matches!(event, Event::Start(Tag::HtmlBlock)) {
            return Some((event, range));
        }
        let text = &source[range.clone()];
        let lines = || text.split_inclusive('\n');
        if lines().nth(1).is_none() || !lines().all(|line| marker(line).is_some()) {
            return Some((event, range));
        }
        for (event, _) in events.by_ref() {
            if matches!(event, Event::End(TagEnd::HtmlBlock)) {
                break;
            }
        }
        let mut start = range.start;
        for line in lines() {
            let span = start..start + line.len();
            start = span.end;
            pending.extend([
                (Event::Start(Tag::HtmlBlock), span.clone()),
                (Event::Html(line.into()), span.clone()),
                (Event::End(TagEnd::HtmlBlock), span),
            ]);
        }
        pending.pop_front()
    }
}
