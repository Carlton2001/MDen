use std::ops::Range;

use regex::RegexBuilder;

use crate::{BlockId, Document};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SearchQuery {
    pub pattern: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub is_regex: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchMatch {
    pub byte_range: Range<usize>,
    /// Matches in blank lines and reference definitions may have no rendered block.
    pub block_id: Option<BlockId>,
}

impl SearchQuery {
    pub fn find_all(&self, document: &Document) -> Result<Vec<SearchMatch>, regex::Error> {
        if self.pattern.is_empty() {
            return Ok(Vec::new());
        }
        let mut pattern = if self.is_regex {
            self.pattern.clone()
        } else {
            regex::escape(&self.pattern)
        };
        if self.whole_word {
            pattern = format!(r"\b(?:{pattern})\b");
        }
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .build()?;
        let source = document.rope().to_string();
        Ok(regex
            .find_iter(&source)
            .map(|found| SearchMatch {
                byte_range: found.range(),
                block_id: document
                    .ast()
                    .block_at_byte(found.start())
                    .map(|block| block.id),
            })
            .collect())
    }
}
