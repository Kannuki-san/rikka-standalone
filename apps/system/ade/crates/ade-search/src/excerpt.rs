use std::ops::Range;

use crate::query::Query;

const LEAD: usize = 24;
const LONGEST: usize = 240;
const ELLIPSIS: char = '…';
const MARKUP: [char; 6] = ['#', '*', '-', '>', '`', ' '];
const EMPHASIS: [char; 2] = ['*', '`'];

/// One line of a message around the first place the query is in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Excerpt {
    text: String,
    marks: Vec<Range<usize>>,
}

impl Excerpt {
    pub(crate) fn around(message: &str, found: usize, query: &Query) -> Excerpt {
        let line = message[..found].rfind('\n').map_or(0, |end| end + 1);
        let start = lead_start(&message[line..found]) + line;

        let mut text = String::new();
        if message[line..start].contains(|letter| !MARKUP.contains(&letter)) {
            text.push(ELLIPSIS);
        }
        let mut spaced = false;
        let is_emphasis = |letter: char| EMPHASIS.contains(&letter) && !query.has(letter);
        for letter in message[start..].chars().take(LONGEST) {
            match letter.is_whitespace() {
                true => spaced = !text.is_empty(),
                false if is_emphasis(letter) => {}
                false => {
                    if std::mem::take(&mut spaced) {
                        text.push(' ');
                    }
                    text.push(letter);
                }
            }
        }
        Excerpt {
            marks: query.marks(&text),
            text,
        }
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Where the query is in the text, as byte ranges in order.
    #[must_use]
    pub fn marks(&self) -> &[Range<usize>] {
        &self.marks
    }
}

fn lead_start(before: &str) -> usize {
    let cut = before
        .char_indices()
        .rev()
        .nth(LEAD - 1)
        .map_or(0, |(at, _)| at);
    if cut == 0 {
        return before.len() - before.trim_start_matches(MARKUP).len();
    }
    let lead = &before[cut..];
    match lead.find(char::is_whitespace) {
        Some(space) => before.len() - lead[space..].trim_start().len(),
        None => cut,
    }
}
