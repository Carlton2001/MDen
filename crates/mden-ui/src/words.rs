//! Word boundaries for selecting and moving through text.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

fn is_word(segment: &str) -> bool {
    segment.chars().any(char::is_alphanumeric)
}

fn segments(text: &str) -> impl DoubleEndedIterator<Item = (Range<usize>, bool)> + '_ {
    text.split_word_bound_indices()
        .map(|(start, segment)| (start..start + segment.len(), is_word(segment)))
}

/// The word, run of spaces or punctuation mark at `offset`, preferring a word that ends there.
pub(crate) fn word_at(text: &str, offset: usize) -> Range<usize> {
    let offset = text.floor_char_boundary(offset.min(text.len()));
    let mut before: Option<(Range<usize>, bool)> = None;
    for (range, word) in segments(text) {
        if range.contains(&offset) {
            return match before {
                Some((before, true)) if !word && before.end == offset => before,
                _ => range,
            };
        }
        before = Some((range, word));
    }
    before.map_or(offset..offset, |(range, _)| range)
}

/// The end of the word at or after `offset`, or the end of the text.
pub(crate) fn next_word_end(text: &str, offset: usize) -> usize {
    segments(text)
        .find(|(range, word)| *word && range.end > offset)
        .map_or(text.len(), |(range, _)| range.end)
}

/// The start of the word before `offset`, or the start of the text.
pub(crate) fn previous_word_start(text: &str, offset: usize) -> usize {
    segments(text)
        .rev()
        .find(|(range, word)| *word && range.start < offset)
        .map_or(0, |(range, _)| range.start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_words_and_their_boundaries() {
        let text = "Un **mot** déjà, ici.";
        assert_eq!(&text[word_at(text, 6)], "mot");
        // At the end of a word, the word wins over the following space.
        assert_eq!(&text[word_at(text, 2)], "Un");
        assert_eq!(&text[word_at(text, 13)], "déjà");
        assert_eq!(&text[word_at(text, text.len())], ".");
        assert_eq!(next_word_end(text, 0), 2);
        assert_eq!(next_word_end(text, 2), 8);
        assert_eq!(next_word_end(text, 20), 22);
        assert_eq!(next_word_end(text, 22), text.len());
        assert_eq!(
            previous_word_start(text, text.len()),
            text.find("ici").unwrap()
        );
        assert_eq!(previous_word_start(text, 5), 0);
        assert_eq!(previous_word_start(text, 0), 0);
    }
}
