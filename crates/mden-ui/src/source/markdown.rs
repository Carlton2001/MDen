use std::ops::Range;

use gpui::{Context, Window};
use mden_core::Document;

use super::SourceEditor;

pub(crate) const TABLE_GRID_SIZE: usize = 8;

#[derive(Clone, Copy)]
pub(crate) enum Markdown {
    Heading(u8),
    Inline(Inline),
    CodeBlock,
    Quote,
    Bullets,
    NumberedList,
    Tasks,
    Rule,
    Table { columns: usize, rows: usize },
}

#[derive(Clone, Copy)]
pub(crate) enum Inline {
    Bold,
    Italic,
    Strikethrough,
    Code,
    Link,
    Image,
}

impl SourceEditor {
    pub(crate) fn apply_markdown(
        &mut self,
        action: Markdown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edit = action.edit(&self.document, self.selection());
        window.focus(&self.focus, cx);
        let inserted = self.replace(edit.range, &edit.text, window, cx);
        if let Some(selection) = edit.selection {
            let ending = self.document.line_ending();
            let start = inserted.start + ending.normalize(&edit.text[..selection.start]).len();
            let end = start + ending.normalize(&edit.text[selection]).len();
            self.anchor = start;
            self.choose(end, true, window, cx);
        }
    }
}

struct Edit {
    range: Range<usize>,
    text: String,
    selection: Option<Range<usize>>,
}

impl Markdown {
    fn edit(self, document: &Document, range: Range<usize>) -> Edit {
        match self {
            Self::Heading(level) => Self::prefix_lines(document, range, |_, line, output| {
                let unindented = line.trim_start_matches(' ');
                let hashes = unindented.bytes().take_while(|&byte| byte == b'#').count();
                let content = if line.len() - unindented.len() <= 3
                    && (1..=6).contains(&hashes)
                    && (hashes == unindented.len() || unindented[hashes..].starts_with([' ', '\t']))
                {
                    unindented[hashes..].trim_start_matches([' ', '\t'])
                } else {
                    line
                };
                output.extend(std::iter::repeat_n('#', level.into()));
                output.push(' ');
                output.push_str(content);
            }),
            Self::Quote => Self::prefix_lines(document, range, |_, line, output| {
                output.push_str("> ");
                output.push_str(line);
            }),
            Self::Bullets => Self::prefix_lines(document, range, |_, line, output| {
                output.push_str("- ");
                output.push_str(line);
            }),
            Self::NumberedList => Self::prefix_lines(document, range, |index, line, output| {
                output.push_str(&format!("{}. {line}", index + 1));
            }),
            Self::Tasks => Self::prefix_lines(document, range, |_, line, output| {
                output.push_str("- [ ] ");
                output.push_str(line);
            }),
            Self::Rule => Self::block(document, range.start..range.start, "---", None),
            Self::Table { columns, rows } => {
                let row = format!("|{}", "   |".repeat(columns));
                let mut table = format!("{row}\n|{}", " --- |".repeat(columns));
                for _ in 1..rows {
                    table.push('\n');
                    table.push_str(&row);
                }
                Self::block(document, range.start..range.start, &table, Some(2..2))
            }
            Self::CodeBlock => {
                let selected = document.rope().byte_slice(range.clone()).to_string();
                let content = if selected.is_empty() {
                    "code"
                } else {
                    &selected
                };
                let fence = "`".repeat(longest_backtick_run(content).saturating_add(1).max(3));
                let prefix = format!("{fence}\n");
                let end = prefix.len() + content.len();
                let separator = if content.ends_with(['\r', '\n']) {
                    ""
                } else {
                    "\n"
                };
                let block = format!("{prefix}{content}{separator}{fence}");
                Self::block(document, range, &block, Some(prefix.len()..end))
            }
            Self::Inline(action) => action.edit(document, range),
        }
    }

    fn prefix_lines(
        document: &Document,
        range: Range<usize>,
        mut write_line: impl FnMut(usize, &str, &mut String),
    ) -> Edit {
        let rope = document.rope();
        let first = rope.byte_to_line(range.start);
        let mut last = rope.byte_to_line(range.end);
        if last > first && rope.line_to_byte(last) == range.end {
            last -= 1;
        }
        let mut text = String::new();
        let mut end = rope.line_to_byte(first);
        for (index, row) in (first..=last).enumerate() {
            if index > 0 {
                text.push('\n');
            }
            let line = rope.line(row).to_string();
            let content = line.trim_end_matches(['\r', '\n']);
            write_line(index, content, &mut text);
            end = rope.line_to_byte(row) + content.len();
        }
        Edit {
            range: rope.line_to_byte(first)..end,
            text,
            selection: None,
        }
    }

    fn block(
        document: &Document,
        range: Range<usize>,
        block: &str,
        selection: Option<Range<usize>>,
    ) -> Edit {
        let rope = document.rope();
        let mut before = rope.chars_at(rope.byte_to_char(range.start));
        before.reverse();
        let prefix = Self::block_padding(before);
        let suffix = Self::block_padding(rope.chars_at(rope.byte_to_char(range.end)));
        Edit {
            range,
            text: format!("{prefix}{block}{suffix}"),
            selection: selection.map(|range| prefix.len() + range.start..prefix.len() + range.end),
        }
    }

    fn block_padding(neighbors: impl Iterator<Item = char>) -> &'static str {
        let mut neighbors = neighbors.filter(|&character| character != '\r');
        match neighbors.next() {
            Some('\n') => match neighbors.next() {
                Some(character) if character != '\n' => "\n",
                _ => "",
            },
            Some(_) => "\n\n",
            None => "",
        }
    }
}

impl Inline {
    fn edit(self, document: &Document, range: Range<usize>) -> Edit {
        let selected = document.rope().byte_slice(range.clone()).to_string();
        let leading = selected.len() - selected.trim_start().len();
        let trailing = selected.trim_end().len().max(leading);
        let content = &selected[leading..trailing];
        let placeholder = match self {
            Self::Link => "link text",
            Self::Image => "alt text",
            Self::Code => "code",
            _ => "text",
        };
        let empty = content.is_empty();
        let content = if empty { placeholder } else { content };
        let delimiter;
        let (prefix, suffix) = match self {
            Self::Bold => ("**", "**"),
            Self::Italic => ("*", "*"),
            Self::Strikethrough => ("~~", "~~"),
            Self::Link => ("[", "](url)"),
            Self::Image => ("![", "](url)"),
            Self::Code => {
                delimiter = "`".repeat(longest_backtick_run(content) + 1);
                (delimiter.as_str(), delimiter.as_str())
            }
        };
        let padding =
            if matches!(self, Self::Code) && (content.starts_with('`') || content.ends_with('`')) {
                " "
            } else {
                ""
            };
        let start = leading + prefix.len() + padding.len();
        let end = start + content.len();
        let selection = if empty {
            Some(start..end)
        } else if matches!(self, Self::Link | Self::Image) {
            Some(end + 2..end + 5)
        } else {
            None
        };
        Edit {
            range,
            text: format!(
                "{}{prefix}{padding}{content}{padding}{suffix}{}",
                &selected[..leading],
                &selected[trailing..]
            ),
            selection,
        }
    }
}

fn longest_backtick_run(text: &str) -> usize {
    text.split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mden_core::BlockKind;
    use pulldown_cmark::{Event, Tag, TagEnd};

    #[test]
    fn inserts_tables_with_the_requested_dimensions_and_preserves_surrounding_text()
    -> Result<(), Box<dyn std::error::Error>> {
        let source = "Résumé\r\nSuite";
        for (columns, rows) in [(1, 1), (3, 2), (TABLE_GRID_SIZE, TABLE_GRID_SIZE)] {
            let mut document = Document::new(source, None);
            let caret = "Résumé\r\n".len();
            let edit = Markdown::Table { columns, rows }.edit(&document, caret..caret);
            let cell = edit.selection.ok_or("first cell has no caret")?.start;
            let position = caret + document.line_ending().normalize(&edit.text[..cell]).len();
            assert!(document.apply_edit(edit.range, &edit.text)?);
            assert!(document.rope().to_string().starts_with("Résumé\r\n\r\n|"));
            assert!(document.rope().to_string().ends_with("|\r\n\r\nSuite"));
            assert_eq!(document.rope().byte_slice(position - 2..position), "| ");
            let table = document
                .ast()
                .blocks
                .iter()
                .find(|block| block.kind == BlockKind::Table)
                .ok_or("inserted text did not parse as a GFM table")?;
            assert!(table.events.iter().any(|span| {
                matches!(&span.event, Event::Start(Tag::Table(alignments)) if alignments.len() == columns)
            }));
            assert_eq!(
                table
                    .events
                    .iter()
                    .filter(|span| matches!(span.event, Event::End(TagEnd::TableRow)))
                    .count(),
                rows - 1
            );
            document.undo();
            assert_eq!(document.rope(), source);
        }
        Ok(())
    }

    #[test]
    fn preserves_unicode_and_excludes_the_next_line_at_the_selection_boundary() {
        let document = Document::new("## Été\r\nJour\r\nSuite", None);
        let end = "## Été\r\nJour\r\n".len();
        let edit = Markdown::Heading(3).edit(&document, 3..end);
        assert_eq!(edit.range, 0..end - 2);
        assert_eq!(edit.text, "### Été\n### Jour");

        let link = Inline::Link.edit(&document, 3.."## Été".len());
        assert_eq!(link.text, "[Été](url)");
        assert_eq!(link.selection.map(|range| &link.text[range]), Some("url"));
    }
}
