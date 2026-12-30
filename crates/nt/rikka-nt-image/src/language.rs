use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use crate::Resources;
use crate::resources::{DIALOG, MENU, TEXTS, VERSION};
use crate::templates::{texts_of_dialog, texts_of_menu, texts_of_table};

type Reader = fn(&[u8]) -> Vec<String>;

const READERS: [(u16, Reader); 3] = [
    (MENU, texts_of_menu),
    (DIALOG, texts_of_dialog),
    (TEXTS, texts_of_table),
];

const ARABIC: u16 = 0x0401;
const BULGARIAN: u16 = 0x0402;
const TRADITIONAL_CHINESE: u16 = 0x0404;
const GREEK: u16 = 0x0408;
const ENGLISH: u16 = 0x0409;
const HEBREW: u16 = 0x040d;
const JAPANESE: u16 = 0x0411;
const KOREAN: u16 = 0x0412;
const RUSSIAN: u16 = 0x0419;
const THAI: u16 = 0x041e;
const UKRAINIAN: u16 = 0x0422;
const SIMPLIFIED_CHINESE: u16 = 0x0804;

const WITH_OWN_LETTERS: [u16; 10] = [
    ARABIC,
    BULGARIAN,
    TRADITIONAL_CHINESE,
    GREEK,
    HEBREW,
    JAPANESE,
    KOREAN,
    RUSSIAN,
    THAI,
    UKRAINIAN,
];

const LETTERS: [(u16, RangeInclusive<char>); 9] = [
    (JAPANESE, '\u{3041}'..='\u{309f}'),
    (JAPANESE, '\u{30a1}'..='\u{30fa}'),
    (JAPANESE, '\u{ff66}'..='\u{ff9d}'),
    (KOREAN, '\u{ac00}'..='\u{d7a3}'),
    (RUSSIAN, '\u{0400}'..='\u{04ff}'),
    (GREEK, '\u{0386}'..='\u{03ce}'),
    (HEBREW, '\u{05d0}'..='\u{05ea}'),
    (ARABIC, '\u{0621}'..='\u{064a}'),
    (THAI, '\u{0e01}'..='\u{0e4e}'),
];

fn labelled(label: u16) -> Option<u16> {
    const PRIMARY: u16 = 0x3ff;
    const SIMPLIFIED: [u16; 3] = [0x0004, SIMPLIFIED_CHINESE, 0x1004];
    if SIMPLIFIED.contains(&label) {
        return Some(SIMPLIFIED_CHINESE);
    }
    let mut known = WITH_OWN_LETTERS.into_iter();
    known.find(|known| known & PRIMARY == label & PRIMARY)
}

fn language_of(text: &str, label: Option<u16>) -> Option<u16> {
    const PAST_LATIN: char = '\u{0250}';
    let mut has_latin = false;
    let mut has_own = false;
    for letter in text.chars().filter(|letter| letter.is_alphabetic()) {
        if letter < PAST_LATIN {
            has_latin = true;
            continue;
        }
        has_own = true;
        let known = LETTERS.iter().find(|(_, range)| range.contains(&letter));
        if let Some((language, _)) = known {
            return match label {
                Some(BULGARIAN | UKRAINIAN) if *language == RUSSIAN => label,
                _ => Some(*language),
            };
        }
    }
    if has_own {
        label
    } else {
        has_latin.then_some(ENGLISH)
    }
}

impl Resources<'_> {
    /// The language, by its number, of a program that shows its texts in a
    /// single one with letters of its own. Their letters tell it, because many
    /// programs label Japanese texts as English; the label only tells apart
    /// languages that share letters. A program that brings its texts in
    /// several languages has none.
    #[must_use]
    pub fn language(self) -> Option<u16> {
        const MOST_TEXTS: usize = 4096;
        const LEAST_SHARE: usize = 4;
        let versions = self.in_one_language(VERSION);
        let versions = versions.filter_map(|(label, _)| labelled(label));
        let texts = READERS.into_iter().flat_map(|(kind, read)| {
            self.in_one_language(kind).flat_map(move |(label, bytes)| {
                let label = labelled(label);
                read(bytes).into_iter().map(move |text| (label, text))
            })
        });
        let texts = texts
            .take(MOST_TEXTS)
            .filter_map(|(label, text)| language_of(&text, label));
        let mut counts = BTreeMap::<u16, usize>::new();
        for language in versions.chain(texts) {
            *counts.entry(language).or_default() += 1;
        }
        let all: usize = counts.values().sum();
        counts.remove(&ENGLISH);
        let (language, count) = counts.into_iter().max_by_key(|(_, count)| *count)?;
        (count * LEAST_SHARE >= all).then_some(language)
    }
}
