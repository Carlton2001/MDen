//! Underlines misspelt words in the source editor and offers corrections in its context menu.

use std::{ops::Range, sync::Arc, time::Duration};

use gpui::{AppContext, Context, ElementId, SharedString, TextRun, UnderlineStyle, px, rgb};

use super::SourceEditor;
use crate::{
    i18n::{I18n, Message},
    icons::Icon,
    menu::MenuItem,
    spell::{self, Misspelling, Prose, Speller},
};

/// The pause in typing before the document is checked again.
const DELAY: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(super) struct Spelling {
    enabled: bool,
    /// The revision of the last check started.
    revision: Option<u64>,
    /// The revision `misspellings` describe.
    shown: Option<u64>,
    task: Option<gpui::Task<()>>,
    misspellings: Vec<Misspelling>,
    /// Where each checked block starts in the revision `shown`, with its dictionary.
    blocks: Vec<(usize, usize)>,
    /// The words accepted when the last check started, in any document.
    accepted: usize,
    /// The prose of the last check, whose unchanged blocks serve the next one.
    prose: Arc<Prose>,
    /// Whether the caret was last moved by typing, which hides the word being typed.
    pub(super) typing: bool,
    pub(super) correction: Option<Correction>,
    /// The source ranges of the blocks whose language the user chose, with its dictionary.
    chosen: Arc<[(Range<usize>, usize)]>,
    /// The revision `chosen` describes.
    chosen_at: Option<u64>,
    /// The checked block under the pointer when the context menu opened.
    pub(super) paragraph: Option<Paragraph>,
}

/// A block whose language the context menu can change.
pub(super) struct Paragraph {
    /// The revision `range` belongs to.
    revision: u64,
    range: Range<usize>,
    /// The dictionary the block is checked with, when known.
    dictionary: Option<usize>,
    /// Whether the user chose the language of the block.
    chosen: bool,
}

/// The misspelt word under the pointer when the context menu opened.
pub(super) struct Correction {
    /// The revision `misspelling` belongs to.
    revision: u64,
    misspelling: Misspelling,
    /// Filled in when the checker answers, which can wait for a check in progress.
    suggestions: Option<Vec<String>>,
    _lookup: gpui::Task<()>,
}

impl Spelling {
    /// Keeps the misspellings away from an edit of `old` that now ends at `new_end`.
    fn edit(&mut self, old: Range<usize>, new_end: usize, before: u64, after: u64) {
        if !self.chosen.is_empty() {
            self.chosen = if self.chosen_at == Some(before) {
                self.chosen
                    .iter()
                    .filter_map(|(range, dictionary)| {
                        let start = if range.start <= old.start {
                            range.start
                        } else if range.start >= old.end {
                            range.start - old.end + new_end
                        } else {
                            new_end
                        };
                        let end = if range.end < old.start {
                            range.end
                        } else if range.end >= old.end {
                            range.end - old.end + new_end
                        } else {
                            new_end
                        };
                        (start < end).then_some((start..end, *dictionary))
                    })
                    .collect()
            } else {
                // A change was missed, so the blocks can no longer be located.
                Arc::default()
            };
            self.chosen_at = Some(after);
        }
        self.edit_misspellings(old, new_end, before, after);
    }

    fn edit_misspellings(&mut self, old: Range<usize>, new_end: usize, before: u64, after: u64) {
        if self.shown != Some(before) {
            return;
        }
        self.misspellings.retain_mut(|misspelling| {
            if misspelling.range.end < old.start {
                true
            } else if misspelling.range.start > old.end {
                misspelling.range = misspelling.range.start - old.end + new_end
                    ..misspelling.range.end - old.end + new_end;
                true
            } else {
                false
            }
        });
        self.blocks.retain_mut(|(start, _)| {
            if *start < old.start {
                true
            } else if *start > old.end {
                *start = *start - old.end + new_end;
                true
            } else {
                false
            }
        });
        self.shown = Some(after);
    }

    /// Follows the latest change of `document`, right after it.
    pub(super) fn follow(&mut self, document: &mden_core::Document) {
        if let Some(change) = document.last_change()
            && change.after == document.revision()
        {
            self.edit(
                change.old.clone(),
                change.new_end,
                change.before,
                change.after,
            );
        }
    }

    /// Forgets the word and block noted for a context menu.
    pub(super) fn close_menu(&mut self) {
        self.correction = None;
        self.paragraph = None;
    }

    pub(super) fn reset(&mut self) {
        *self = Self {
            enabled: self.enabled,
            ..Self::default()
        };
    }

    /// The misspelling containing the character that starts at `byte`.
    fn at(&self, revision: u64, byte: usize) -> Option<&Misspelling> {
        if !self.enabled || self.shown != Some(revision) {
            return None;
        }
        let index = self
            .misspellings
            .partition_point(|misspelling| misspelling.range.end <= byte);
        self.misspellings
            .get(index)
            .filter(|misspelling| misspelling.range.start <= byte)
    }
}

impl SourceEditor {
    pub(crate) fn configure_spelling(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.spelling.enabled != enabled {
            self.spelling = Spelling {
                enabled,
                ..Spelling::default()
            };
            cx.notify();
        }
    }

    pub(crate) fn needs_spelling(&self) -> bool {
        self.spelling.enabled
            && !self.query
            && (self.spelling.revision != Some(self.document.revision())
                || self.spelling.accepted != spell::accepted_words())
    }

    /// Checks the document after a pause in typing, or at once when nothing is shown yet.
    pub(crate) fn prepare_spelling(&mut self, cx: &mut Context<Self>) {
        let revision = self.document.revision();
        self.spelling.revision = Some(revision);
        self.spelling.accepted = spell::accepted_words();
        let delay = if self.spelling.shown.is_some() {
            DELAY
        } else {
            Duration::ZERO
        };
        self.spelling.task = Some(cx.spawn(async move |editor, cx| {
            cx.background_executor().timer(delay).await;
            let Ok(Some((prose, chosen))) = editor.update(cx, |editor, _| {
                (editor.document.revision() == revision).then(|| {
                    let spelling = &mut editor.spelling;
                    spelling.prose = Arc::new(Prose::new(&editor.document, &spelling.prose));
                    (Arc::clone(&spelling.prose), Arc::clone(&spelling.chosen))
                })
            }) else {
                return;
            };
            let checked = cx
                .background_spawn(async move {
                    Speller::system().map(|speller| speller.check(&prose, &chosen))
                })
                .await
                .unwrap_or_default();
            let _ = editor.update(cx, |editor, cx| {
                if editor.document.revision() == revision {
                    editor.spelling.misspellings = checked.misspellings;
                    editor.spelling.blocks = checked.blocks;
                    editor.spelling.shown = Some(revision);
                    cx.notify();
                }
            });
        }));
    }

    /// Underlines the misspelt words of the text at `offset` that `runs` describe.
    pub(super) fn underline_misspellings(
        &self,
        runs: Vec<TextRun>,
        offset: usize,
        len: usize,
    ) -> Vec<TextRun> {
        if !self.spelling.enabled || self.spelling.shown != Some(self.document.revision()) {
            return runs;
        }
        let end = offset + len;
        let first = self
            .spelling
            .misspellings
            .partition_point(|misspelling| misspelling.range.end <= offset);
        let typing = self.spelling.typing && self.anchor == self.caret;
        let marks: Vec<Range<usize>> = self.spelling.misspellings[first..]
            .iter()
            .take_while(|misspelling| misspelling.range.start < end)
            .map(|misspelling| &misspelling.range)
            .filter(|range| !(typing && range.start <= self.caret && self.caret <= range.end))
            .map(|range| range.start.max(offset) - offset..range.end.min(end) - offset)
            .collect();
        if marks.is_empty() {
            return runs;
        }
        let style = UnderlineStyle {
            thickness: px(1.),
            color: Some(rgb(self.theme.danger).into()),
            wavy: true,
        };
        underline(runs, &marks, style)
    }

    /// Underlines the text being composed with an input method or a dead key.
    pub(super) fn underline_composition(
        &self,
        runs: Vec<TextRun>,
        offset: usize,
        len: usize,
    ) -> Vec<TextRun> {
        let Some(marked) = &self.marked else {
            return runs;
        };
        let range = marked.start.max(offset)..marked.end.min(offset + len);
        if range.is_empty() {
            return runs;
        }
        let style = UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        };
        let mark = range.start - offset..range.end - offset;
        underline(runs, std::slice::from_ref(&mark), style)
    }

    /// Notes the misspelt word containing the character at `byte`, if any, for the context menu about to open, and
    /// looks up its suggestions in the background.
    pub(super) fn prepare_correction(&mut self, byte: usize, cx: &mut Context<Self>) {
        self.spelling.close_menu();
        self.prepare_paragraph(byte);
        let Some(misspelling) = self.spelling.at(self.document.revision(), byte).cloned() else {
            return;
        };
        let Some(speller) = Speller::system() else {
            return;
        };
        let dictionary = misspelling.dictionary;
        let lookup = misspelling.word.clone();
        let task = cx.spawn(async move |editor, cx| {
            let suggestions = cx
                .background_spawn(async move { speller.suggestions(dictionary, &lookup) })
                .await;
            let _ = editor.update(cx, |editor, cx| {
                if let Some(correction) = &mut editor.spelling.correction {
                    correction.suggestions = Some(suggestions);
                    cx.notify();
                }
            });
        });
        self.spelling.correction = Some(Correction {
            revision: self.document.revision(),
            misspelling,
            suggestions: None,
            _lookup: task,
        });
    }

    /// The suggestions for the misspelt word under the menu, then the commands that accept it.
    pub(super) fn correction_items(&self, cx: &mut Context<Self>) -> Vec<MenuItem> {
        // A correction found before an edit no longer locates its word.
        let Some(correction) = self
            .spelling
            .correction
            .as_ref()
            .filter(|correction| correction.revision == self.document.revision())
        else {
            return Vec::new();
        };
        let i18n = I18n::get(cx);
        let owner = cx.weak_entity();
        let revision = correction.revision;
        let misspelling = &correction.misspelling;
        // An abbreviation such as `etc.` uses the period already there.
        let period = self
            .document
            .rope()
            .get_byte(misspelling.range.end)
            .is_some_and(|byte| byte == b'.');
        let mut items: Vec<MenuItem> = correction
            .suggestions
            .iter()
            .flatten()
            .filter_map(|suggestion| {
                let replacement = suggestion
                    .strip_suffix('.')
                    .filter(|_| period)
                    .unwrap_or(suggestion);
                Some((suggestion, misspelling.corrected(replacement)?))
            })
            .enumerate()
            .map(|(index, (suggestion, replacement))| {
                let owner = owner.clone();
                let range = misspelling.range.clone();
                MenuItem::new(
                    ("spelling-suggestion", index),
                    Icon::Replace,
                    suggestion.clone().into(),
                    move |window, cx| {
                        let _ = owner.update(cx, |editor, cx| {
                            if editor.document.revision() == revision {
                                editor.replace(range.clone(), &replacement, window, cx);
                                cx.notify();
                            }
                        });
                    },
                )
            })
            .collect();
        for (id, icon, label, ignore) in [
            (
                "spelling-add",
                Icon::BookPlus,
                Message::AddToDictionary,
                false,
            ),
            ("spelling-ignore", Icon::EyeOff, Message::IgnoreWord, true),
        ] {
            let owner = owner.clone();
            let word = misspelling.word.clone();
            let dictionary = misspelling.dictionary;
            let item = MenuItem::new(id, icon, i18n.text(label), move |_, cx| {
                let _ = owner.update(cx, |editor, cx| {
                    editor.accept_word(dictionary, &word, ignore, cx)
                });
            });
            items.push(if ignore { item } else { item.separated() });
        }
        items
    }

    /// Notes the checked block containing `byte`, whose language the menu offers to change.
    fn prepare_paragraph(&mut self, byte: usize) {
        if !self.spelling.enabled {
            return;
        }
        let revision = self.document.revision();
        let Some(block) = self.document.ast().blocks.iter().find(|block| {
            block.byte_range.start <= byte
                && byte < block.byte_range.end
                && spell::checked(block.kind)
        }) else {
            return;
        };
        let range = block.byte_range.clone();
        let chosen = (self.spelling.chosen_at == Some(revision))
            .then(|| {
                self.spelling
                    .chosen
                    .iter()
                    .find(|(chosen, _)| chosen.contains(&range.start))
                    .map(|&(_, dictionary)| dictionary)
            })
            .flatten();
        let checked = (self.spelling.shown == Some(revision))
            .then(|| {
                self.spelling
                    .blocks
                    .iter()
                    .find(|&&(start, _)| start == range.start)
                    .map(|&(_, dictionary)| dictionary)
            })
            .flatten();
        self.spelling.paragraph = Some(Paragraph {
            revision,
            range,
            dictionary: chosen.or(checked),
            chosen: chosen.is_some(),
        });
    }

    /// A submenu that checks the block under the menu in a language of the system, or detects
    /// its language again.
    pub(super) fn language_items(&self, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let Some(paragraph) = self
            .spelling
            .paragraph
            .as_ref()
            .filter(|paragraph| paragraph.revision == self.document.revision())
        else {
            return Vec::new();
        };
        let Some(speller) = Speller::system() else {
            return Vec::new();
        };
        let i18n = I18n::get(cx);
        let owner = cx.weak_entity();
        let languages = speller.languages();
        let choose = |id: ElementId, icon: Icon, label: SharedString, dictionary: Option<usize>| {
            let owner = owner.clone();
            let range = paragraph.range.clone();
            let revision = paragraph.revision;
            MenuItem::new(id, icon, label, move |_, cx| {
                let _ = owner.update(cx, |editor, cx| {
                    editor.choose_paragraph_language(revision, range.clone(), dictionary, cx);
                });
            })
            .checked(match dictionary {
                None => !paragraph.chosen,
                Some(dictionary) => paragraph.chosen && Some(dictionary) == paragraph.dictionary,
            })
        };
        let mut items = vec![choose(
            "spelling-automatic-language".into(),
            Icon::WandSparkles,
            i18n.text(Message::AutomaticLanguage),
            None,
        )];
        items.extend(
            languages
                .iter()
                .enumerate()
                .map(|(index, &(dictionary, name))| {
                    let item = choose(
                        ("spelling-language", index).into(),
                        Icon::Languages,
                        name.into(),
                        Some(dictionary),
                    );
                    if index == 0 { item.separated() } else { item }
                }),
        );
        let current = languages
            .iter()
            .find(|&&(dictionary, _)| Some(dictionary) == paragraph.dictionary)
            .map(|&(_, name)| SharedString::from(name));
        let menu = MenuItem::submenu(
            "spelling-paragraph-language",
            Icon::Languages,
            i18n.text(Message::ParagraphLanguage),
            items,
        );
        vec![match current {
            Some(current) => menu.shortcut(current),
            None => menu,
        }]
    }

    /// Checks the block of `range` with `dictionary` until MDen exits, or detects its language
    /// again when `dictionary` is `None`.
    fn choose_paragraph_language(
        &mut self,
        revision: u64,
        range: Range<usize>,
        dictionary: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.document.revision() != revision {
            return;
        }
        let mut chosen: Vec<(Range<usize>, usize)> = if self.spelling.chosen_at == Some(revision) {
            self.spelling
                .chosen
                .iter()
                .filter(|(chosen, _)| {
                    !chosen.contains(&range.start) && !range.contains(&chosen.start)
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        if let Some(dictionary) = dictionary {
            chosen.push((range, dictionary));
            chosen.sort_by_key(|(range, _)| range.start);
        }
        self.spelling.chosen = chosen.into();
        self.spelling.chosen_at = Some(revision);
        // Checks again at once.
        self.spelling.revision = None;
        self.spelling.shown = None;
        cx.notify();
    }

    fn accept_word(&mut self, dictionary: usize, word: &str, ignore: bool, cx: &mut Context<Self>) {
        let Some(speller) = Speller::system() else {
            return;
        };
        speller.accept(dictionary, word, ignore);
        self.spelling
            .misspellings
            .retain(|misspelling| misspelling.dictionary != dictionary || misspelling.word != word);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn has_correction(&self) -> bool {
        self.spelling.correction.is_some()
    }

    #[cfg(test)]
    pub(crate) fn offers_paragraph_language(&self) -> bool {
        self.spelling.paragraph.is_some()
    }

    #[cfg(test)]
    pub(crate) fn correction_suggestions(&self) -> Option<&[String]> {
        self.spelling
            .correction
            .as_ref()
            .and_then(|correction| correction.suggestions.as_deref())
    }

    #[cfg(test)]
    pub(crate) fn misspelt_ranges(&self) -> Option<Vec<Range<usize>>> {
        (self.spelling.shown == Some(self.document.revision())).then(|| {
            self.spelling
                .misspellings
                .iter()
                .map(|misspelling| misspelling.range.clone())
                .collect()
        })
    }
}

/// Splits `runs` so that the ranges of `marks`, sorted and relative to the text, are underlined.
fn underline(runs: Vec<TextRun>, marks: &[Range<usize>], style: UnderlineStyle) -> Vec<TextRun> {
    let mut underlined = Vec::with_capacity(runs.len() + marks.len() * 2);
    let mut marks = marks.iter().peekable();
    let mut position = 0;
    for run in runs {
        let end = position + run.len;
        let mut cursor = position;
        while cursor < end {
            while marks.next_if(|mark| mark.end <= cursor).is_some() {}
            let (next, marked) = match marks.peek() {
                Some(mark) if mark.start <= cursor => (mark.end.min(end), true),
                Some(mark) => (mark.start.min(end), false),
                None => (end, false),
            };
            underlined.push(TextRun {
                len: next - cursor,
                underline: if marked { Some(style) } else { run.underline },
                ..run.clone()
            });
            cursor = next;
        }
        if run.len == 0 {
            underlined.push(run);
        }
        position = end;
    }
    underlined
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(len: usize) -> TextRun {
        TextRun {
            len,
            font: gpui::font("Mono"),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    #[test]
    fn splits_runs_around_marks() {
        let style = UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: true,
        };
        let runs = underline(vec![run(4), run(6)], &[1..3, 3..6, 8..10], style);
        let shape: Vec<_> = runs
            .iter()
            .map(|run| (run.len, run.underline.is_some()))
            .collect();
        assert_eq!(
            shape,
            [
                (1, false),
                (2, true),
                (1, true),
                (2, true),
                (2, false),
                (2, true)
            ]
        );
    }

    #[test]
    fn edits_shift_or_drop_misspellings() {
        let mut spelling = Spelling {
            enabled: true,
            shown: Some(1),
            misspellings: [0..3, 5..8, 10..12]
                .into_iter()
                .map(|range| Misspelling {
                    range,
                    word: String::new(),
                    dictionary: 0,
                    marks: Vec::new(),
                })
                .collect(),
            blocks: vec![(0, 0), (9, 1), (10, 1)],
            ..Spelling::default()
        };
        spelling.edit(8..9, 11, 1, 2);
        assert_eq!(spelling.blocks, [(0, 0), (12, 1)]);
        let ranges: Vec<_> = spelling
            .misspellings
            .iter()
            .map(|misspelling| misspelling.range.clone())
            .collect();
        assert_eq!(ranges, [0..3, 12..14]);
        assert_eq!(spelling.at(2, 13).map(|m| m.range.clone()), Some(12..14));
        assert!(spelling.at(2, 14).is_none());
        assert!(spelling.at(1, 13).is_none());
    }

    #[test]
    fn chosen_languages_follow_the_edits() {
        let mut spelling = Spelling {
            enabled: true,
            chosen: vec![(0..10, 1), (20..30, 2)].into(),
            chosen_at: Some(1),
            ..Spelling::default()
        };
        // Typing inside the first block, then deleting the start of the second.
        spelling.edit(5..5, 8, 1, 2);
        assert_eq!(*spelling.chosen, [(0..13, 1), (23..33, 2)]);
        spelling.edit(20..25, 20, 2, 3);
        assert_eq!(*spelling.chosen, [(0..13, 1), (20..28, 2)]);
        // A missed change forgets the blocks.
        spelling.edit(0..1, 0, 5, 6);
        assert!(spelling.chosen.is_empty());
    }

    #[test]
    fn undo_keeps_the_misspellings_outside_the_change() {
        let mut document = mden_core::Document::new("Un chatt et une sourris.", None);
        let mut spelling = Spelling {
            enabled: true,
            shown: Some(document.revision()),
            misspellings: [3..8, 16..23]
                .into_iter()
                .map(|range| Misspelling {
                    range,
                    word: String::new(),
                    dictionary: 0,
                    marks: Vec::new(),
                })
                .collect(),
            ..Spelling::default()
        };
        let before = document.revision();
        document.apply_edit(0..2, "Le").unwrap();
        spelling.edit(0..2, 2, before, document.revision());
        document.apply_edit(0..0, "Oui, ").unwrap();
        spelling.edit(
            0..0,
            5,
            document.last_change().unwrap().before,
            document.revision(),
        );
        assert!(document.undo());
        spelling.follow(&document);
        assert_eq!(spelling.shown, Some(document.revision()));
        let ranges: Vec<_> = spelling
            .misspellings
            .iter()
            .map(|misspelling| misspelling.range.clone())
            .collect();
        assert_eq!(ranges, [3..8, 16..23]);
    }
}
