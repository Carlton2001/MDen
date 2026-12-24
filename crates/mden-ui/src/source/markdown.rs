use std::ops::Range;

use gpui::{Context, Window};
use mden_core::Document;
use pulldown_cmark::{Event, Tag};

use super::SourceEditor;

pub(crate) const TABLE_GRID_SIZE: usize = 8;
const TABLE_TEMPLATE: &str = "\
| Column 1 | Column 2 | Column 3 |
| -------- | -------- | -------- |
| Text     | Text     | Text     |
| Text     | Text     | Text     |";

pub(super) fn container_indent(prefix: &str) -> String {
    prefix
        .chars()
        .map(|character| match character {
            '>' | '\t' => character,
            _ => ' ',
        })
        .collect()
}

pub(super) fn continue_list(document: &Document, caret: usize) -> Option<(Range<usize>, String)> {
    let rope = document.rope();
    let row = rope.byte_to_line(caret);
    let line_start = rope.line_to_byte(row);
    let line = rope.line(row).to_string();
    let line = line.trim_end_matches(['\r', '\n']);
    let content = line.trim_start_matches([' ', '\t']);
    let block = document
        .ast()
        .block_at_byte(line_start + line.len() - content.len())?;
    let (index, item) = block
        .events()
        .iter()
        .enumerate()
        .filter(|(_, span)| {
            span.byte_range.start >= line_start
                && matches!(span.event, Event::Start(Tag::Item | Tag::CodeBlock(_)))
        })
        .take_while(|(_, span)| span.byte_range.start <= caret)
        .last()?;
    if !matches!(item.event, Event::Start(Tag::Item)) {
        return None;
    }

    let rest = line.get(item.byte_range.start - line_start..)?;
    let marker_and_text = rest.trim_start_matches([' ', '\t']);
    let marker_start = line.len() - marker_and_text.len();
    let marker_end = marker_and_text
        .find([' ', '\t'])
        .unwrap_or(marker_and_text.len());
    let task = block
        .events()
        .slice(index + 1..)
        .iter()
        .find(|span| !matches!(span.event, Event::Start(Tag::Paragraph)))
        .filter(|span| matches!(span.event, Event::TaskListMarker(_)));
    let body_start = task
        .as_ref()
        .map_or(line_start + marker_start + marker_end, |span| {
            span.byte_range.end
        });
    if caret < body_start {
        return None;
    }
    if rope
        .get_byte_slice(body_start..item.byte_range.end)?
        .chars()
        .all(char::is_whitespace)
    {
        return Some((
            line_start + marker_start..line_start + line.len(),
            String::new(),
        ));
    }

    let marker = &marker_and_text[..marker_end];
    let next = match marker.as_bytes().last()? {
        b'.' | b')' => {
            let (digits, delimiter) = marker.split_at(marker.len() - 1);
            let next = digits.parse::<u32>().ok()?.checked_add(1)?;
            // CommonMark accepts up to nine digits in a list marker.
            if next > 999_999_999 {
                return None;
            }
            format!("{next:0width$}{delimiter}", width = digits.len())
        }
        b'-' | b'+' | b'*' => marker.to_owned(),
        _ => return None,
    };
    let mut text = String::from("\n");
    // When nested markers share a line, indent to the innermost marker.
    text.push_str(&container_indent(&line[..marker_start]));
    text.push_str(&next);
    text.push(' ');
    if task.is_some() {
        text.push_str("[ ] ");
    }
    Some((caret..caret, text))
}

/// Indents by one step the lines that `range` touches, or outdents them: the range to replace,
/// its new text, and where `range` ends up.
pub(super) fn indent_lines(
    document: &Document,
    range: Range<usize>,
    outdent: bool,
) -> (Range<usize>, String, Range<usize>) {
    const INDENT: &str = "    ";
    let rope = document.rope();
    let (first, last) = touched_lines(document, &range);
    let start = rope.line_to_byte(first);
    let mut text = String::new();
    let mut selection = range.clone();
    for row in first..=last {
        let line = rope.line(row).to_string();
        let content = line.trim_end_matches(['\r', '\n']);
        let line_start = rope.line_to_byte(row);
        let removed = if !outdent {
            0
        } else if content.starts_with('\t') {
            1
        } else {
            let spaces = content.len() - content.trim_start_matches(' ').len();
            spaces.min(INDENT.len())
        };
        let added = if outdent || content.is_empty() {
            ""
        } else {
            INDENT
        };
        text.push_str(added);
        text.push_str(&line[removed..]);
        for (moved, byte) in [
            (&mut selection.start, range.start),
            (&mut selection.end, range.end),
        ] {
            if byte > line_start {
                *moved = *moved + added.len() - removed.min(byte - line_start);
            }
        }
    }
    (start..rope.line_to_byte(last + 1), text, selection)
}

/// The first and last lines that `range` touches, leaving out a line it only reaches the start of.
fn touched_lines(document: &Document, range: &Range<usize>) -> (usize, usize) {
    let rope = document.rope();
    let first = rope.byte_to_line(range.start);
    let last = rope.byte_to_line(range.end);
    let reached = last > first && rope.line_to_byte(last) == range.end;
    (first, last - usize::from(reached))
}

#[derive(Clone, Copy)]
pub(crate) enum Markdown {
    Heading(u8),
    Inline(Inline),
    CodeBlock,
    CodeTemplate,
    NoteTemplate,
    #[cfg(any(test, feature = "pdf-export"))]
    PageBreak,
    Quote,
    Bullets,
    NumberedList,
    Tasks,
    Rule,
    Table {
        columns: usize,
        rows: usize,
    },
    TableTemplate,
    LineBreak,
    Details,
    Anchor,
}

#[derive(Clone, Copy)]
pub(crate) enum Inline {
    Bold,
    Italic,
    Strikethrough,
    Code,
    Link,
    Image,
    Underline,
    Highlight,
    Subscript,
    Superscript,
    Keyboard,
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
        self.apply_markdown_edit(edit, window, cx);
    }

    #[cfg(feature = "pdf-export")]
    pub(crate) fn insert_page_break(
        &mut self,
        byte: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edit = Markdown::PageBreak.edit(&self.document, byte..byte);
        self.apply_markdown_edit(edit, window, cx);
    }

    #[cfg(feature = "pdf-export")]
    pub(crate) fn remove_page_break(
        &mut self,
        block: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(range) = page_break_lines(&self.document, block) else {
            return;
        };
        self.replace(range, "", window, cx);
    }

    pub(super) fn expand_table_template(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edit = Markdown::table_template(&self.document, range);
        self.apply_markdown_edit(edit, window, cx);
    }

    fn apply_markdown_edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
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

/// Remove consecutive markers as one boundary. Keep a blank line between paragraphs.
#[cfg(any(test, feature = "pdf-export"))]
fn page_break_lines(document: &Document, block: usize) -> Option<Range<usize>> {
    let markers = document
        .ast()
        .blocks
        .get(block..)?
        .iter()
        .take_while(|node| node.kind == mden_core::BlockKind::PageBreak);
    let mut markers = markers.peekable();
    let first = markers.peek()?.line_range.start;
    let mut end = markers.last()?.line_range.end;
    let rope = document.rope();
    let blank = |line| {
        rope.get_line(line)
            .is_some_and(|text| text.chars().all(char::is_whitespace))
    };
    let before = first > 0 && blank(first - 1);
    let after = blank(end);
    if before && after {
        end += 1;
    }
    let mut stop = rope.line_to_byte(end);
    if !before && !after {
        stop = rope.line_to_byte(end - 1)
            + rope
                .line(end - 1)
                .to_string()
                .trim_end_matches(['\r', '\n'])
                .len();
    }
    Some(rope.line_to_byte(first)..stop)
}

struct Edit {
    range: Range<usize>,
    text: String,
    selection: Option<Range<usize>>,
}

impl Markdown {
    fn edit(self, document: &Document, range: Range<usize>) -> Edit {
        match self {
            Self::Heading(level) => {
                Self::prefix_lines(document, range, false, |_, line, output| {
                    let unindented = line.trim_start_matches(' ');
                    let hashes = unindented.bytes().take_while(|&byte| byte == b'#').count();
                    let content = if line.len() - unindented.len() <= 3
                        && (1..=6).contains(&hashes)
                        && (hashes == unindented.len()
                            || unindented[hashes..].starts_with([' ', '\t']))
                    {
                        unindented[hashes..].trim_start_matches([' ', '\t'])
                    } else {
                        line
                    };
                    output.extend(std::iter::repeat_n('#', level.into()));
                    output.push(' ');
                    output.push_str(content);
                })
            }
            Self::Quote => Self::prefix_lines(document, range, true, |_, line, output| {
                output.push_str("> ");
                output.push_str(line);
            }),
            Self::Bullets => Self::prefix_lines(document, range, false, |_, line, output| {
                output.push_str("- ");
                output.push_str(line);
            }),
            Self::NumberedList => {
                Self::prefix_lines(document, range, false, |index, line, output| {
                    output.push_str(&format!("{}. {line}", index + 1));
                })
            }
            Self::Tasks => Self::prefix_lines(document, range, false, |_, line, output| {
                output.push_str("- [ ] ");
                output.push_str(line);
            }),
            #[cfg(any(test, feature = "pdf-export"))]
            Self::PageBreak => {
                let mut edit = Self::block(
                    document,
                    range.start..range.start,
                    "<!-- pagebreak -->",
                    None,
                );
                // Keep the caret on a fresh line even at the end of the document.
                if !edit.text.ends_with('\n') {
                    edit.text.push_str("\n\n");
                }
                edit
            }
            Self::Rule => Self::block(document, range.start..range.start, "---", None),
            Self::Table { columns, rows } => {
                Self::table_edit(document, range.start..range.start, columns, rows)
            }
            Self::TableTemplate => Self::table_template(document, range.start..range.start),
            Self::CodeBlock | Self::CodeTemplate => {
                let selected = document.rope().byte_slice(range.clone()).to_string();
                let content = if selected.is_empty() {
                    "code"
                } else {
                    &selected
                };
                let fence = "`".repeat(longest_backtick_run(content).saturating_add(1).max(3));
                let language = if matches!(self, Self::CodeTemplate) {
                    "text"
                } else {
                    ""
                };
                let prefix = format!("{fence}{language}\n");
                let end = prefix.len() + content.len();
                let separator = if content.ends_with(['\r', '\n']) {
                    ""
                } else {
                    "\n"
                };
                let block = format!("{prefix}{content}{separator}{fence}");
                let selection = if language.is_empty() {
                    prefix.len()..end
                } else {
                    fence.len()..fence.len() + language.len()
                };
                Self::block(document, range, &block, Some(selection))
            }
            Self::NoteTemplate => {
                let selected = document.rope().byte_slice(range.clone()).to_string();
                let content = if selected.is_empty() {
                    "Note"
                } else {
                    &selected
                };
                let prefix = "> [!NOTE]\n> ";
                let content = content.lines().collect::<Vec<_>>().join("\n> ");
                let block = format!("{prefix}{content}");
                Self::block(document, range, &block, Some(prefix.len()..block.len()))
            }
            Self::LineBreak => Edit {
                range: range.end..range.end,
                text: "<br>".into(),
                selection: None,
            },
            Self::Details => {
                let selected = document.rope().byte_slice(range.clone()).to_string();
                let content = selected.trim_matches(['\r', '\n']);
                let content = if content.is_empty() {
                    "Content"
                } else {
                    content
                };
                let prefix = "<details>\n<summary>";
                let summary = "Summary";
                let block = format!("{prefix}{summary}</summary>\n\n{content}\n\n</details>");
                let label = prefix.len()..prefix.len() + summary.len();
                Self::block(document, range, &block, Some(label))
            }
            Self::Anchor => {
                let prefix = "<a name=\"";
                let name = "anchor";
                Edit {
                    range: range.start..range.start,
                    text: format!("{prefix}{name}\"></a>"),
                    selection: Some(prefix.len()..prefix.len() + name.len()),
                }
            }
            Self::Inline(action) => action.edit(document, range),
        }
    }

    fn table_edit(document: &Document, range: Range<usize>, columns: usize, rows: usize) -> Edit {
        let row = format!("|{}", "   |".repeat(columns));
        let mut table = format!("{row}\n|{}", " --- |".repeat(columns));
        for _ in 1..rows {
            table.push('\n');
            table.push_str(&row);
        }
        Self::block(document, range, &table, Some(2..2))
    }

    fn table_template(document: &Document, range: Range<usize>) -> Edit {
        let first_header = 2..2 + "Column 1".len();
        Self::block(document, range, TABLE_TEMPLATE, Some(first_header))
    }

    /// Rewrites the lines that `range` touches. Among several lines, blank ones are left as they
    /// are unless `blank` is set. `write_line` receives the number of lines rewritten before.
    fn prefix_lines(
        document: &Document,
        range: Range<usize>,
        blank: bool,
        mut write_line: impl FnMut(usize, &str, &mut String),
    ) -> Edit {
        let rope = document.rope();
        let (first, last) = touched_lines(document, &range);
        let mut text = String::new();
        let mut end = rope.line_to_byte(first);
        let mut index = 0;
        for row in first..=last {
            if row > first {
                text.push('\n');
            }
            let line = rope.line(row).to_string();
            let content = line.trim_end_matches(['\r', '\n']);
            if !blank && first < last && content.trim().is_empty() {
                text.push_str(content);
            } else {
                write_line(index, content, &mut text);
                index += 1;
            }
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
            Self::Keyboard => "Ctrl",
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
            Self::Underline => ("<ins>", "</ins>"),
            Self::Highlight => ("<mark>", "</mark>"),
            Self::Subscript => ("<sub>", "</sub>"),
            Self::Superscript => ("<sup>", "</sup>"),
            Self::Keyboard => ("<kbd>", "</kbd>"),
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
        if !empty && matches!(self, Self::Bold | Self::Italic | Self::Strikethrough) {
            return Edit {
                range,
                text: format!(
                    "{}{}{}",
                    &selected[..leading],
                    wrap_paragraphs(content, prefix, suffix),
                    &selected[trailing..]
                ),
                selection: None,
            };
        }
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

/// Wraps each paragraph of `text`, since Markdown emphasis cannot cross a blank line.
fn wrap_paragraphs(text: &str, prefix: &str, suffix: &str) -> String {
    let mut wrapped = String::with_capacity(text.len());
    let mut paragraph = 0..0;
    let mut wrap = |paragraph: Range<usize>, separator: &str| {
        let paragraph = &text[paragraph];
        let content = paragraph.trim();
        if !content.is_empty() {
            let start = paragraph.len() - paragraph.trim_start().len();
            wrapped.push_str(&paragraph[..start]);
            wrapped.push_str(prefix);
            wrapped.push_str(content);
            wrapped.push_str(suffix);
            wrapped.push_str(&paragraph[start + content.len()..]);
        }
        wrapped.push_str(separator);
    };
    for line in text.split_inclusive('\n') {
        let end = paragraph.end + line.len();
        if line.trim().is_empty() {
            wrap(paragraph, line);
            paragraph = end..end;
        } else {
            paragraph.end = end;
        }
    }
    wrap(paragraph, "");
    wrapped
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
    use pulldown_cmark::TagEnd;

    #[test]
    fn page_break_removal_preserves_paragraphs_and_undo() {
        for marker in [
            "<!-- pagebreak -->",
            "\\newpage",
            "<!-- pagebreak -->\r\n\r\n\\newpage",
        ] {
            let text = format!("Avant\r\n\r\n{marker}\r\n\r\nAprès");
            let mut document = Document::new(&text, None);
            let range = page_break_lines(&document, 1).unwrap();
            document.apply_edit(range, "").unwrap();
            assert_eq!(document.rope(), "Avant\r\n\r\nAprès");
            assert!(document.undo());
            assert_eq!(document.rope(), text.as_str());
        }
    }

    #[test]
    fn page_break_preserves_selected_text_and_undo() -> Result<(), mden_core::EditError> {
        let mut document = Document::new("AvantAprès", None);
        let edit = Markdown::PageBreak.edit(&document, 5..11);
        document.apply_edit(edit.range, &edit.text)?;
        assert_eq!(
            document.rope().to_string(),
            "Avant\n\n<!-- pagebreak -->\n\nAprès"
        );
        assert_eq!(document.ast().blocks[1].kind, BlockKind::PageBreak);
        assert!(document.undo());
        assert_eq!(document.rope().to_string(), "AvantAprès");
        let end = document.rope().len_bytes();
        let edit = Markdown::PageBreak.edit(&document, end..end);
        assert!(edit.text.ends_with("<!-- pagebreak -->\n\n"));
        Ok(())
    }

    #[test]
    fn templates_select_the_language_and_quote_note_contents() {
        let empty = Document::new("", None);
        let code = Markdown::CodeTemplate.edit(&empty, 0..0);
        assert_eq!(code.text, "```text\ncode\n```");
        assert_eq!(&code.text[code.selection.unwrap()], "text");

        let table = Markdown::TableTemplate.edit(&empty, 0..0);
        assert_eq!(&table.text[table.selection.unwrap()], "Column 1");
        assert!(table.text.contains("| Column 1 | Column 2 | Column 3 |"));
        assert_eq!(table.text.matches("Text").count(), 6);

        let note = Document::new("Résumé\r\nSuite", None);
        let edit = Markdown::NoteTemplate.edit(&note, 0..note.rope().len_bytes());
        assert_eq!(edit.text, "> [!NOTE]\n> Résumé\n> Suite");
        assert_eq!(&edit.text[edit.selection.unwrap()], "Résumé\n> Suite");
    }

    #[test]
    fn pairs_bold_only_at_an_opening_in_markdown_prose() {
        for (source, expected) in [
            ("*¦", true),
            ("Été (*¦)", true),
            ("- Un *¦ deux", true),
            ("Été *¦suite", false),
            ("*fin*¦", false),
            ("**¦", false),
            ("\\*¦", false),
            ("`*¦`", false),
            ("```md\n*¦\n```", false),
            ("- Exemple\n\n  ```md\n  *¦\n  ```", false),
            ("---\nkey: *¦\n---\n", false),
        ] {
            let caret = source.find('¦').unwrap();
            let document = Document::new(&source.replace('¦', ""), None);
            assert_eq!(
                super::super::completion::opening_pair(&document, caret, "*").is_some(),
                expected,
                "{source}"
            );
        }
    }

    #[test]
    fn enter_continues_markdown_lists_or_clears_an_empty_item()
    -> Result<(), Box<dyn std::error::Error>> {
        for (source, expected) in [
            ("9. Été¦\r\n\r\nSuite", "9. Été\r\n10. \r\n\r\nSuite"),
            ("009) Été¦", "009) Été\n010) "),
            ("+ Un¦ deux", "+ Un\n+  deux"),
            ("- [X] Fait¦", "- [X] Fait\n- [ ] "),
            ("- Parent\n  * Enfant¦", "- Parent\n  * Enfant\n  * "),
            ("> 1. Premier¦", "> 1. Premier\n> 2. "),
            ("- - Enfant¦", "- - Enfant\n  - "),
            ("7. Avant\n8. ¦", "7. Avant\n"),
            ("- [x] Fait\n- [ ] ¦", "- [x] Fait\n"),
        ] {
            let caret = source.find('¦').ok_or("missing caret")?;
            let source = source.replace('¦', "");
            let mut document = Document::new(&source, None);
            let (range, text) = continue_list(&document, caret).ok_or(source.as_str())?;
            assert!(document.apply_edit(range, &text)?);
            assert_eq!(document.rope(), expected);
            assert!(document.undo());
            assert_eq!(document.rope(), source.as_str());
        }
        Ok(())
    }

    #[test]
    fn enter_uses_a_plain_newline_outside_a_list_marker_line() {
        for source in [
            "```md\n1. Code¦\n```",
            "    - Code¦",
            "- ```¦\n  code\n  ```",
            "- Un\n  deux¦",
            "- - -¦",
            "Prose\n2. Suite¦",
            "12¦. Premier",
        ] {
            let caret = source.find('¦').unwrap();
            let document = Document::new(&source.replace('¦', ""), None);
            assert_eq!(continue_list(&document, caret), None, "{source}");
        }
    }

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
            assert!(table.events().iter().any(|span| {
                matches!(&span.event, Event::Start(Tag::Table(alignments)) if alignments.len() == columns)
            }));
            assert_eq!(
                table
                    .events()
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

    #[test]
    fn formats_each_paragraph_and_leaves_blank_lines_out_of_lists() {
        let source = " Un\r\ndeux \r\n\r\n  trois\r\n";
        let document = Document::new(source, None);
        let all = 0..source.len();
        let bold = Markdown::Inline(Inline::Bold).edit(&document, all.clone());
        assert_eq!(bold.text, " **Un\r\ndeux** \r\n\r\n  **trois**\r\n");
        let list = Markdown::NumberedList.edit(&document, all.clone());
        assert_eq!(list.text, "1.  Un\n2. deux \n\n3.   trois");
        let quote = Markdown::Quote.edit(&document, all);
        assert_eq!(quote.text, ">  Un\n> deux \n> \n>   trois");
        // On its own, a blank line starts a list.
        assert_eq!(
            Markdown::Bullets.edit(&Document::new("", None), 0..0).text,
            "- "
        );
    }

    #[test]
    fn indents_and_outdents_the_selected_lines() {
        let source = "- é\r\n\n\tb\r\n  c\r\nd";
        let document = Document::new(source, None);
        // From the middle of the first line to the start of the last one, left out.
        let range = 2..source.len() - 1;
        let (edited, text, selection) = indent_lines(&document, range.clone(), false);
        assert_eq!(edited, 0..source.len() - 1);
        assert_eq!(text, "    - é\r\n\n    \tb\r\n      c\r\n");
        assert_eq!(selection, 6..text.len());

        let (_, text, selection) = indent_lines(&document, range, true);
        assert_eq!(text, "- é\r\n\nb\r\nc\r\n");
        assert_eq!(selection, 2..text.len());
        // A caret inside the removed indentation stays on its line.
        let c = source.find("  c").unwrap();
        let (_, _, selection) = indent_lines(&document, 0..c + 1, true);
        assert_eq!(selection, 0..c - 1);
    }

    #[test]
    fn wraps_and_inserts_html_tags() {
        let document = Document::new("Appuyez sur Entrée", None);
        let key = Markdown::Inline(Inline::Keyboard).edit(&document, 12..19);
        assert_eq!(key.text, "<kbd>Entrée</kbd>");
        let empty = Markdown::Inline(Inline::Underline).edit(&document, 0..0);
        assert_eq!(empty.text, "<ins>text</ins>");
        assert_eq!(
            empty.selection.map(|range| &empty.text[range]),
            Some("text")
        );

        let line_break = Markdown::LineBreak.edit(&document, 0..7);
        assert_eq!((line_break.range, line_break.text.as_str()), (7..7, "<br>"));

        let anchor = Markdown::Anchor.edit(&document, 0..0);
        assert_eq!(anchor.text, "<a name=\"anchor\"></a>");
        assert_eq!(
            anchor.selection.map(|range| &anchor.text[range]),
            Some("anchor")
        );

        let details = Markdown::Details.edit(&document, 0.."Appuyez sur Entrée".len());
        assert_eq!(
            details.text,
            "<details>\n<summary>Summary</summary>\n\nAppuyez sur Entrée\n\n</details>"
        );
        assert_eq!(
            details.selection.map(|range| &details.text[range]),
            Some("Summary")
        );
    }
}
