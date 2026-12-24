use std::{fmt::Write as _, ops::Range};

use mden_core::{Document, LineEnding};
use pulldown_cmark::{Alignment, Event, Tag, TagEnd};
use unicode_width::UnicodeWidthStr;

pub struct TableEdit {
    pub range: Range<usize>,
    pub markdown: String,
    pub caret: usize,
}

struct Row<'a> {
    prefix: &'a str,
    cells: Vec<&'a str>,
    starts: Vec<usize>,
    terminated: bool,
}

impl<'a> Row<'a> {
    fn parse(line: &'a str, prefix: usize) -> Self {
        let content = line.trim_end_matches(['\r', '\n']);
        let terminated = content.len() < line.len();
        let (prefix, content) = content.split_at(prefix.min(content.len()));
        let content = content.trim_end_matches([' ', '\t']);
        let mut row = Self {
            prefix,
            cells: Vec::new(),
            starts: Vec::new(),
            terminated,
        };
        let mut start = usize::from(content.starts_with('|'));
        let mut escaped = false;
        for (index, byte) in content.bytes().enumerate().skip(start) {
            if byte == b'|' && !escaped {
                row.push_cell(content, start..index);
                start = index + 1;
            }
            // Like the parser, whatever the backslashes before this one.
            escaped = byte == b'\\';
        }
        if start < content.len() || row.cells.is_empty() {
            row.push_cell(content, start..content.len());
        }
        row
    }

    fn push_cell(&mut self, content: &'a str, range: Range<usize>) {
        self.starts.push(self.prefix.len() + range.start);
        self.cells.push(content[range].trim_matches([' ', '\t']));
    }
}

pub fn tab(document: &Document, caret: usize, backwards: bool) -> Option<TableEdit> {
    let rope = document.rope();
    let block = document.ast().block_at_byte(caret).or_else(|| {
        caret
            .checked_sub(1)
            .and_then(|byte| document.ast().block_at_byte(byte))
    })?;
    let mut events = block.events().iter();
    let (alignments, starts) = loop {
        let table = events.find(|span| matches!(span.event, Event::Start(Tag::Table(_))))?;
        let Event::Start(Tag::Table(alignments)) = &table.event else {
            return None;
        };
        let starts: Vec<_> = events
            .by_ref()
            .take_while(|span| !matches!(span.event, Event::End(TagEnd::Table)))
            .filter(|span| matches!(span.event, Event::Start(Tag::TableHead | Tag::TableRow)))
            .map(|span| span.byte_range.start)
            .collect();
        let row = rope.byte_to_line(caret);
        let first = rope.byte_to_line(*starts.first()?);
        let last = rope.byte_to_line(*starts.last()?).max(first + 1);
        if (first..=last).contains(&row) {
            break (alignments, starts);
        }
    };

    let columns = alignments.len();
    let first = rope.byte_to_line(starts[0]);
    let cursor_row = rope.byte_to_line(caret);
    let current = cursor_row - first;
    let column_byte = caret - rope.line_to_byte(cursor_row);
    let mut prefixes: Vec<_> = starts
        .iter()
        .map(|&start| start - rope.line_to_byte(rope.byte_to_line(start)))
        .collect();
    let separator = rope.line(first + 1).to_string();
    let separator_prefix = separator.find(['|', '-', ':'])?;
    prefixes.insert(1, separator_prefix);
    let last = first + prefixes.len() - 1;
    let lines: Vec<_> = (first..=last)
        .map(|row| rope.line(row).to_string())
        .collect();
    let mut rows: Vec<_> = lines
        .iter()
        .zip(prefixes)
        .map(|(line, prefix)| Row::parse(line, prefix))
        .collect();
    let column = rows[current]
        .starts
        .partition_point(|&start| start <= column_byte)
        .saturating_sub(1)
        .min(columns - 1);
    let (target_row, target_column) = match (current, column, backwards) {
        (1, _, true) => (0, columns - 1),
        (1, _, false) => (2, 0),
        (0, 0, true) => (0, 0),
        (2, 0, true) => (0, columns - 1),
        (row, 0, true) => (row - 1, columns - 1),
        (row, col, true) => (row, col - 1),
        (0, col, false) if col + 1 == columns => (2, 0),
        (row, col, false) if col + 1 == columns => (row + 1, 0),
        (row, col, false) => (row, col + 1),
    };

    if target_row == rows.len() {
        let prefix = rows[1].prefix;
        let last = rows.last_mut()?;
        let terminated = last.terminated;
        last.terminated = true;
        rows.push(Row {
            prefix,
            cells: Vec::new(),
            starts: Vec::new(),
            terminated,
        });
    }

    let mut widths = vec![3; columns];
    for (index, row) in rows.iter().enumerate() {
        if index != 1 {
            for (width, cell) in widths.iter_mut().zip(&row.cells) {
                *width = (*width).max(cell.width());
            }
        }
    }

    let start = rope.line_to_byte(first);
    let end = rope.line_to_byte(last + 1);
    let ending = match document.line_ending() {
        LineEnding::Lf => "\n",
        LineEnding::CrLf => "\r\n",
    };
    let mut markdown = String::new();
    let mut new_caret = start;
    for (row_index, row) in rows.iter().enumerate() {
        markdown.push_str(row.prefix);
        markdown.push('|');
        for column in 0..columns.max(row.cells.len()) {
            let alignment = alignments.get(column).copied().unwrap_or(Alignment::None);
            let width = widths.get(column).copied().unwrap_or_default();
            let cell = row.cells.get(column).copied().unwrap_or_default();
            markdown.push(' ');
            if row_index == 1 {
                let left = matches!(alignment, Alignment::Left | Alignment::Center);
                let right = matches!(alignment, Alignment::Right | Alignment::Center);
                if left {
                    markdown.push(':');
                }
                markdown.extend(std::iter::repeat_n(
                    '-',
                    width.saturating_sub(usize::from(left) + usize::from(right)),
                ));
                if right {
                    markdown.push(':');
                }
            } else {
                let padding = width.saturating_sub(cell.width());
                let left = match alignment {
                    Alignment::Right => padding,
                    Alignment::Center => padding / 2,
                    _ => 0,
                };
                let _ = write!(markdown, "{:left$}", "");
                if (row_index, column) == (target_row, target_column) {
                    new_caret = start + markdown.len();
                }
                markdown.push_str(cell);
                let _ = write!(markdown, "{:width$}", "", width = padding - left);
            }
            markdown.push_str(" |");
        }
        if row.terminated {
            markdown.push_str(ending);
        }
    }
    Some(TableEdit {
        range: start..end,
        markdown,
        caret: new_caret,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_and_navigates_gfm_cells_without_changing_content()
    -> Result<(), Box<dyn std::error::Error>> {
        let text = "| Name | Score |\r\n| :--- | ---: |\r\n| 界 \\| café | 42 |\r\n";
        let mut document = Document::new(text, None);
        let caret = text.find("界").ok_or("missing first cell")?;
        let edit = tab(&document, caret, false).ok_or("table was not detected")?;
        document.apply_edit(edit.range, &edit.markdown)?;
        let aligned = document.rope().to_string();
        assert_eq!(&aligned[edit.caret..edit.caret + 2], "42");
        assert!(aligned.contains("| 界 \\| café |    42 |\r\n"));
        let back =
            tab(&document, edit.caret, true).ok_or("table was not detected after padding")?;
        assert!(aligned[back.caret..].starts_with("界 \\| café"));
        assert_eq!(aligned, back.markdown);
        assert!(document.undo());
        assert_eq!(document.rope().to_string(), text);
        assert!(document.redo());
        assert_eq!(document.rope().to_string(), aligned);
        Ok(())
    }

    #[test]
    fn keeps_a_pipe_after_two_backslashes_in_its_cell() {
        let text = "| a \\| b | c |\n| --- | --- |\n| x \\\\| y | z |\n";
        let document = Document::new(text, None);
        let edit = tab(&document, text.find('z').unwrap(), true).unwrap();
        assert!(edit.markdown.ends_with("\n| x \\\\| y | z   |\n"));
        assert!(edit.markdown[edit.caret..].starts_with("x \\\\| y"));
    }

    #[test]
    fn passes_over_the_delimiter_and_adds_a_row_at_eof() -> Result<(), Box<dyn std::error::Error>> {
        let text = "A | B\n--- | ---";
        let document = Document::new(text, None);
        let edit = tab(&document, 4, false).ok_or("header-only table was not detected")?;
        assert_eq!(edit.range, 0..text.len());
        assert_eq!(edit.markdown, "| A   | B   |\n| --- | --- |\n|     |     |");
        assert!(edit.markdown[..edit.caret].ends_with("\n| "));
        Ok(())
    }

    #[test]
    fn preserves_container_prefixes_and_missing_cells() -> Result<(), Box<dyn std::error::Error>> {
        let text = "> | A | B |\n> | --- | --- |\n> | first |\n\nAfter";
        let document = Document::new(text, None);
        let edit = tab(&document, text.find("first").ok_or("no cell")?, false)
            .ok_or("quoted table was not detected")?;
        assert!(edit.markdown.ends_with("> | first |     |\n"));
        assert_eq!(&text[edit.range.end..], "\nAfter");
        assert!(edit.markdown[edit.caret..].starts_with("    |"));
        Ok(())
    }
}
