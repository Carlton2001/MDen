//! Case conversions offered by the editor menu.

use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Case {
    Upper,
    Lower,
    /// Lowercase, with a capital at the start of each sentence.
    Sentence,
    /// A capital at the start of each word, the rest in lowercase.
    Title,
    /// Every letter in the other case.
    Toggle,
    Camel,
    Pascal,
    Snake,
    Kebab,
    Constant,
}

impl Case {
    pub(crate) fn convert(self, text: &str) -> String {
        match self {
            Self::Upper => text.to_uppercase(),
            Self::Lower => text.to_lowercase(),
            Self::Sentence => sentence(text),
            Self::Title => title(text),
            Self::Toggle => text
                .chars()
                .flat_map(|character| -> Box<dyn Iterator<Item = char>> {
                    if character.is_uppercase() {
                        Box::new(character.to_lowercase())
                    } else if character.is_lowercase() {
                        Box::new(character.to_uppercase())
                    } else {
                        Box::new(std::iter::once(character))
                    }
                })
                .collect(),
            Self::Camel | Self::Pascal | Self::Snake | Self::Kebab | Self::Constant => {
                identifiers(text, self)
            }
        }
    }
}

fn capitalized(word: &str) -> String {
    let mut characters = word.chars();
    characters.next().map_or_else(String::new, |first| {
        first
            .to_uppercase()
            .chain(characters.as_str().to_lowercase().chars())
            .collect()
    })
}

/// Starts a sentence at the start of the text, after a terminal mark followed by a space, and
/// after a blank line.
fn sentence(text: &str) -> String {
    let mut converted = String::with_capacity(text.len());
    let mut capital = true;
    let mut ended = false;
    let mut line_is_blank = false;
    for character in text.chars() {
        if character.is_alphanumeric() {
            if capital {
                converted.extend(character.to_uppercase());
            } else {
                converted.extend(character.to_lowercase());
            }
            capital = false;
            ended = false;
            line_is_blank = false;
            continue;
        }
        converted.push(character);
        if matches!(character, '.' | '!' | '?' | '…') {
            ended = true;
        } else if character == '\n' {
            capital |= ended || line_is_blank;
            line_is_blank = true;
        } else if character.is_whitespace() {
            capital |= ended;
        } else {
            line_is_blank = false;
        }
    }
    converted
}

fn title(text: &str) -> String {
    text.split_word_bounds()
        .map(|segment| {
            if segment.chars().any(char::is_alphanumeric) {
                capitalized(segment)
            } else {
                segment.to_owned()
            }
        })
        .collect()
}

/// The words of an identifier, split at any other character and where the case changes.
fn words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut start = None;
    let mut previous: Option<char> = None;
    let mut characters = text.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        if !character.is_alphanumeric() {
            if let Some(word_start) = start.take() {
                words.push(&text[word_start..index]);
            }
            previous = None;
            continue;
        }
        if let (Some(word_start), Some(previous)) = (start, previous) {
            let next = characters.peek().map(|&(_, next)| next);
            let boundary = character.is_uppercase()
                && (previous.is_lowercase()
                    || previous.is_numeric()
                    || (previous.is_uppercase() && next.is_some_and(char::is_lowercase)));
            if boundary {
                words.push(&text[word_start..index]);
                start = Some(index);
            }
        }
        start.get_or_insert(index);
        previous = Some(character);
    }
    if let Some(word_start) = start {
        words.push(&text[word_start..]);
    }
    words
}

/// Converts each line into one identifier, keeping its indentation and trailing spaces.
fn identifiers(text: &str, case: Case) -> String {
    let mut converted = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let content = body.trim();
        let words = words(content);
        if words.is_empty() {
            converted.push_str(line);
            continue;
        }
        let indent = body.len() - body.trim_start().len();
        converted.push_str(&body[..indent]);
        let separator = match case {
            Case::Snake | Case::Constant => "_",
            Case::Kebab => "-",
            _ => "",
        };
        for (index, word) in words.into_iter().enumerate() {
            if index > 0 {
                converted.push_str(separator);
            }
            converted.push_str(&match case {
                Case::Camel if index == 0 => word.to_lowercase(),
                Case::Camel | Case::Pascal => capitalized(word),
                Case::Constant => word.to_uppercase(),
                _ => word.to_lowercase(),
            });
        }
        converted.push_str(&body[indent + content.len()..]);
        converted.push_str(&line[body.len()..]);
    }
    converted
}

#[cfg(test)]
mod tests {
    use super::Case::{self, *};

    fn convert(case: Case, text: &str) -> String {
        case.convert(text)
    }

    #[test]
    fn converts_typographic_cases() {
        let text = "bonjour le MONDE. ça va ? l'été, jean-pierre";
        assert_eq!(
            convert(Upper, text),
            "BONJOUR LE MONDE. ÇA VA ? L'ÉTÉ, JEAN-PIERRE"
        );
        assert_eq!(
            convert(Lower, text),
            "bonjour le monde. ça va ? l'été, jean-pierre"
        );
        assert_eq!(
            convert(Sentence, text),
            "Bonjour le monde. Ça va ? L'été, jean-pierre"
        );
        assert_eq!(
            convert(Title, text),
            "Bonjour Le Monde. Ça Va ? L'été, Jean-Pierre"
        );
        assert_eq!(
            convert(Toggle, text),
            "BONJOUR LE monde. ÇA VA ? L'ÉTÉ, JEAN-PIERRE"
        );
        assert_eq!(convert(Toggle, "Straße"), "sTRASSE");
    }

    #[test]
    fn starts_sentences_after_blank_lines_and_markup() {
        assert_eq!(
            convert(Sentence, "**UN** mot\nSUITE\n\n- AUTRE 3.14 fin"),
            "**Un** mot\nsuite\n\n- Autre 3.14 fin"
        );
    }

    #[test]
    fn converts_identifiers_line_by_line() {
        let text = "  bonjour le monde \r\nXMLHttpRequest\n\nhtml5Parser_v2-final";
        assert_eq!(
            convert(Camel, text),
            "  bonjourLeMonde \r\nxmlHttpRequest\n\nhtml5ParserV2Final"
        );
        assert_eq!(
            convert(Pascal, text),
            "  BonjourLeMonde \r\nXmlHttpRequest\n\nHtml5ParserV2Final"
        );
        assert_eq!(
            convert(Snake, text),
            "  bonjour_le_monde \r\nxml_http_request\n\nhtml5_parser_v2_final"
        );
        assert_eq!(
            convert(Kebab, text),
            "  bonjour-le-monde \r\nxml-http-request\n\nhtml5-parser-v2-final"
        );
        assert_eq!(
            convert(Constant, text),
            "  BONJOUR_LE_MONDE \r\nXML_HTTP_REQUEST\n\nHTML5_PARSER_V2_FINAL"
        );
        assert_eq!(convert(Snake, "été déjà"), "été_déjà");
    }
}
