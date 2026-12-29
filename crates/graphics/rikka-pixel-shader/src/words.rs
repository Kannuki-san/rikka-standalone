#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Name,
    Number,
    Sign,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Word<'a> {
    pub(crate) text: &'a str,
    pub(crate) kind: Kind,
    pub(crate) line: usize,
}

/// Splits code into names, numbers and single signs, without its comments.
pub(crate) fn words(code: &str) -> Vec<Word<'_>> {
    let mut found = Vec::new();
    let mut line = 1;
    let mut rest = code;
    while let Some(first) = rest.chars().next() {
        let (length, kind) = if first.is_whitespace() {
            line += usize::from(first == '\n');
            (first.len_utf8(), None)
        } else if rest.starts_with("//") {
            (rest.find('\n').unwrap_or(rest.len()), None)
        } else if rest.starts_with("/*") {
            let end = rest.find("*/").map_or(rest.len(), |end| end + 2);
            line += rest[..end].matches('\n').count();
            (end, None)
        } else if first.is_alphabetic() || first == '_' {
            let is_part = |one: char| one.is_alphanumeric() || one == '_';
            let end = rest.find(|one| !is_part(one)).unwrap_or(rest.len());
            (end, Some(Kind::Name))
        } else if first.is_ascii_digit() {
            let is_part = |one: char| one.is_ascii_alphanumeric() || one == '.';
            let end = rest.find(|one| !is_part(one)).unwrap_or(rest.len());
            (end, Some(Kind::Number))
        } else {
            (first.len_utf8(), Some(Kind::Sign))
        };
        let (text, left) = rest.split_at(length);
        if let Some(kind) = kind {
            found.push(Word { text, kind, line });
        }
        rest = left;
    }
    found
}
