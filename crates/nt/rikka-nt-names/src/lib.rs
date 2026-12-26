//! The short names Windows gives files besides their own, for programs that
//! know only eight characters and three more: `PROGRA~1`.

use std::collections::HashMap;

const BASE_LEN: usize = 8;
const EXTENSION_LEN: usize = 3;
const START_LEN: usize = 6;
const FIRST_WITH_CHECKSUM: u32 = 5;

fn is_illegal(letter: char) -> bool {
    matches!(
        letter,
        '"' | '*' | '+' | ',' | '/' | ':' | ';' | '<' | '=' | '>' | '?' | '[' | '\\' | ']' | '|'
    )
}

fn is_plain(letter: char) -> bool {
    letter.is_ascii_graphic() && !is_illegal(letter) && letter != '.'
}

/// Whether a name is short enough by itself.
#[must_use]
pub fn is_short(name: &str) -> bool {
    let (base, extension) = name.split_once('.').unwrap_or((name, ""));
    let fits = |part: &str, most: usize| part.len() <= most && part.chars().all(is_plain);
    !base.is_empty()
        && fits(base, BASE_LEN)
        && fits(extension, EXTENSION_LEN)
        && !(extension.is_empty() && name.contains('.'))
}

fn checksum(name: &str) -> u16 {
    let units: Vec<u16> = name.encode_utf16().collect();
    let &[first, second, ref rest @ ..] = units.as_slice() else {
        return units.first().copied().unwrap_or(0);
    };
    rest.chunks(2)
        .fold((first << 8).wrapping_add(second), |sum, pair| {
            let turned = sum.rotate_right(1);
            let next = pair.get(1).copied().unwrap_or(0);
            turned.wrapping_add(pair[0] << 8).wrapping_add(next)
        })
}

fn usable(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter_map(|letter| match letter {
        ' ' | '.' => None,
        letter if is_illegal(letter) => Some('_'),
        letter if letter.is_ascii_graphic() => Some(letter.to_ascii_uppercase()),
        _ => None,
    })
}

/// Whether the short names of two names could begin alike, which is quickly
/// told.
#[must_use]
pub fn may_begin_alike(one: &str, other: &str) -> bool {
    const TOLD_BY: usize = 2;
    usable(one).take(TOLD_BY).eq(usable(other).take(TOLD_BY))
}

/// The short name with a number, which counts from one, for a name that is
/// not short.
#[must_use]
pub fn short_name(name: &str, number: u32) -> String {
    const LEAST: usize = 2;
    let bare = name.trim_start_matches('.');
    let (base, extension) = match bare.rsplit_once('.') {
        Some((base, extension)) if !extension.is_empty() => (base, extension),
        _ => (bare, ""),
    };
    let mut start: String = usable(base).take(START_LEN).collect();
    let needs_checksum = number >= FIRST_WITH_CHECKSUM;
    if start.len() <= LEAST || needs_checksum {
        start.truncate(LEAST);
        start.push_str(&format!("{:04X}", checksum(name)));
    }
    let number = if needs_checksum {
        number - FIRST_WITH_CHECKSUM + 1
    } else {
        number
    };
    let number = format!("~{number}");
    start.truncate(BASE_LEN - number.len());
    let extension: String = usable(extension).take(EXTENSION_LEN).collect();
    if extension.is_empty() {
        format!("{start}{number}")
    } else {
        format!("{start}{number}.{extension}")
    }
}

/// The short names the names of a folder got. They stay theirs for as long as
/// the names are there, because programs delete one file after the other by
/// short names they read before.
#[derive(Debug, Default)]
pub struct ShortNames {
    short: HashMap<String, String>,
    owners: HashMap<String, String>,
}

impl ShortNames {
    /// Gives names that are not short, have no short name and of which short
    /// ones begin alike the next free ones in their order.
    pub fn give(&mut self, alike: &[&str], is_taken: impl Fn(&str) -> bool) {
        for name in alike {
            let is_free = |short: &String| !is_taken(short) && !self.owners.contains_key(short);
            let free = (1..).map(|number| short_name(name, number)).find(is_free);
            if let Some(short) = free {
                self.owners.insert(short.clone(), (*name).to_owned());
                self.short.insert((*name).to_owned(), short);
            }
        }
    }

    /// The short name a name got.
    #[must_use]
    pub fn of(&self, name: &str) -> Option<&String> {
        self.short.get(name)
    }

    /// Whose a short name is.
    #[must_use]
    pub fn owner(&self, short: &str) -> Option<&String> {
        self.owners.get(short)
    }

    /// All short names by the names that got them.
    #[must_use]
    pub fn all(&self) -> &HashMap<String, String> {
        &self.short
    }

    /// Frees the short name of a name that is gone.
    pub fn remove(&mut self, name: &str) {
        if let Some(short) = self.short.remove(name) {
            self.owners.remove(&short);
        }
    }

    /// Frees the short names of all names that are gone.
    pub fn retain(&mut self, is_there: impl Fn(&str) -> bool) {
        self.short.retain(|name, _| is_there(name));
        self.owners.retain(|_, name| is_there(name));
    }
}
