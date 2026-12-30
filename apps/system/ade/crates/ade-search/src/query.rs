use std::ops::Range;

use crate::folding::{Folding, folded};

/// The words looked for. Letter case and character width do not matter, nor does the order of the
/// words.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Query {
    terms: Vec<String>,
}

impl Query {
    #[must_use]
    pub fn new(text: &str) -> Query {
        let mut terms: Vec<String> = Vec::new();
        for term in folded(text).split_whitespace() {
            if !terms.iter().any(|known| known == term) {
                terms.push(term.to_owned());
            }
        }
        Query { terms }
    }

    #[must_use]
    pub fn is_blank(&self) -> bool {
        self.terms.is_empty()
    }

    /// Whether every word is in `text`, which a blank query always is.
    #[must_use]
    pub fn is_in(&self, text: &str) -> bool {
        self.missing_from(text).is_blank()
    }

    /// Where the words are in `text`: byte ranges in order that never touch.
    #[must_use]
    pub fn marks(&self, text: &str) -> Vec<Range<usize>> {
        if self.is_blank() {
            return Vec::new();
        }
        let folding = Folding::of(text);
        let mut found: Vec<Range<usize>> = self
            .terms
            .iter()
            .flat_map(|term| {
                folding
                    .text()
                    .match_indices(term.as_str())
                    .map(|(at, found)| folding.source(at..at + found.len()))
            })
            .collect();
        found.sort_unstable_by_key(|range| (range.start, range.end));
        let mut marks: Vec<Range<usize>> = Vec::with_capacity(found.len());
        for range in found {
            match marks.last_mut() {
                Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                _ => marks.push(range),
            }
        }
        marks
    }

    pub(crate) fn has(&self, letter: char) -> bool {
        self.terms.iter().any(|term| term.contains(letter))
    }

    pub(crate) fn missing_from(&self, text: &str) -> Query {
        let folded = folded(text);
        Query {
            terms: self
                .terms
                .iter()
                .filter(|term| !folded.contains(term.as_str()))
                .cloned()
                .collect(),
        }
    }

    pub(crate) fn first_in_folded(&self, folded: &str) -> usize {
        self.terms
            .iter()
            .filter_map(|term| folded.find(term.as_str()))
            .min()
            .unwrap_or_default()
    }

    pub(crate) fn is_in_folded(&self, folded: &str) -> bool {
        self.terms.iter().all(|term| folded.contains(term.as_str()))
    }
}
