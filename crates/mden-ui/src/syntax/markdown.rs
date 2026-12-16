//! Syntect's colours of the Markdown source. A full analysis runs in the background; an edit
//! colours a bounded number of lines again during render.
use mden_syntax::{MAX_BYTES, MAX_SPANS, Session, Span, State, grammar};
use ropey::Rope;
use std::{borrow::Cow, ops::Range};

/// The path that selects the Markdown grammar.
const MARKDOWN: &str = "document.md";
/// Lines between two saved states of the Markdown analysis.
const CHECKPOINT_LINES: usize = 32;
/// Lines that an edit colours again at most, about 2 ms, before a full analysis takes over.
const MAX_EDITED_LINES: usize = 160;

/// Syntect's state at the start of the line at `byte`.
#[derive(Clone)]
struct Checkpoint {
    byte: usize,
    state: State,
}

/// Colours of a Markdown source, which an edit updates from the line before it to the first
/// line where syntect is in the same state as before.
pub(super) struct Markdown {
    pub(super) spans: Vec<Span>,
    /// The state every `CHECKPOINT_LINES` lines or so, starting at the first line.
    checkpoints: Vec<Checkpoint>,
}

/// Colours `line` unless the spans reached their limit.
fn colour(session: &mut Session, line: &str, byte: usize, spans: &mut Vec<Span>) -> bool {
    spans.len() < MAX_SPANS && session.line(line, byte, spans)
}

impl Markdown {
    /// Colours `text`, or returns None when it is beyond the limits of the analysis.
    pub(super) fn analyse(text: &Rope) -> Option<Self> {
        if text.len_bytes() > MAX_BYTES {
            return None;
        }
        let mut session = Session::start(grammar(MARKDOWN, "")?);
        let mut markdown = Self {
            spans: Vec::new(),
            checkpoints: vec![Checkpoint {
                byte: 0,
                state: session.state(),
            }],
        };
        let mut byte = 0;
        for (index, line) in text.lines().enumerate() {
            if line.len_bytes() == 0 {
                break;
            }
            if index > 0 && index % CHECKPOINT_LINES == 0 {
                markdown.checkpoints.push(Checkpoint {
                    byte,
                    state: session.state(),
                });
            }
            let line = Cow::from(line);
            if !colour(&mut session, &line, byte, &mut markdown.spans) {
                return None;
            }
            byte += line.len();
        }
        Some(markdown)
    }

    /// Updates the colours after `old` became the text ending at `new_end` in `text`. Returns
    /// the range coloured again, and whether the colours after it still hold. When they do
    /// not, the colours from that range on keep their place but may be wrong.
    pub(super) fn edit(
        &mut self,
        text: &Rope,
        old: Range<usize>,
        new_end: usize,
    ) -> (Range<usize>, bool) {
        let delta = new_end as isize - old.end as isize;
        // States before the edit still hold, such as the first one, at the start of the text.
        let valid = self
            .checkpoints
            .partition_point(|checkpoint| checkpoint.byte <= old.start);
        let Some(restart) = valid.checked_sub(1).map(|index| &self.checkpoints[index]) else {
            return (0..0, false);
        };
        let begin = restart.byte;
        let Some(grammar) = grammar(MARKDOWN, "") else {
            return (begin..begin, false);
        };
        let mut session = Session::resume(grammar, &restart.state);
        // Checkpoints whose line break follows the edit, where the colouring can stop.
        let mut next = self
            .checkpoints
            .partition_point(|checkpoint| checkpoint.byte <= old.end);
        let mut spans = Vec::new();
        let mut checkpoints = Vec::new();
        let mut byte = begin;
        let mut index = text.byte_to_line(begin);
        let mut lines = 0;
        let (end, converged) = loop {
            while self
                .checkpoints
                .get(next)
                .is_some_and(|checkpoint| checkpoint.byte.wrapping_add_signed(delta) < byte)
            {
                next += 1;
            }
            if let Some(checkpoint) = self.checkpoints.get(next)
                && checkpoint.byte.wrapping_add_signed(delta) == byte
                && session.is_at(&checkpoint.state)
            {
                break (byte, true);
            }
            if byte >= text.len_bytes() {
                next = self.checkpoints.len();
                break (byte, true);
            }
            if lines == MAX_EDITED_LINES {
                break (byte, false);
            }
            if lines > 0 && lines % CHECKPOINT_LINES == 0 {
                checkpoints.push(Checkpoint {
                    byte,
                    state: session.state(),
                });
            }
            let line = Cow::from(text.line(index));
            if !colour(&mut session, &line, byte, &mut spans) {
                break (byte, false);
            }
            byte += line.len();
            index += 1;
            lines += 1;
        };

        // Colours after the edit move with their text.
        let after = if converged { end } else { end.max(new_end) }.wrapping_add_signed(-delta);
        let first = self.spans.partition_point(|span| span.range.start < begin);
        let last = self.spans.partition_point(|span| span.range.start < after);
        let mut moved = self.spans.split_off(last);
        for span in &mut moved {
            span.range.start = span.range.start.wrapping_add_signed(delta);
            span.range.end = span.range.end.wrapping_add_signed(delta);
        }
        self.spans.truncate(first);
        self.spans.append(&mut spans);
        self.spans.append(&mut moved);

        let mut kept = if converged {
            self.checkpoints.split_off(next)
        } else {
            Vec::new()
        };
        for checkpoint in &mut kept {
            checkpoint.byte = checkpoint.byte.wrapping_add_signed(delta);
        }
        self.checkpoints.truncate(valid);
        self.checkpoints.append(&mut checkpoints);
        self.checkpoints.append(&mut kept);
        (begin..end, converged)
    }
}
