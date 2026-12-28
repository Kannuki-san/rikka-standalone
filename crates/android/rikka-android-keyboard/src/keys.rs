use std::collections::BTreeMap;
use std::sync::LazyLock;

use xkbcommon::xkb::keysyms;

const NUMBERS: &str = include_str!("../data/keys.txt");
const NAMES: &str = include_str!("../data/names.txt");

static KEY_CODES: LazyLock<BTreeMap<u32, i32>> = LazyLock::new(|| {
    let pairs = NUMBERS.lines().filter_map(|line| line.split_once(' '));
    pairs
        .filter_map(|(linux, android)| Some((linux.parse().ok()?, android.parse().ok()?)))
        .collect()
});

static NAMED: LazyLock<BTreeMap<&str, i32>> = LazyLock::new(|| {
    let pairs = NAMES.lines().filter_map(|line| line.split_once(' '));
    pairs
        .filter_map(|(name, code)| Some((name, code.parse().ok()?)))
        .collect()
});

/// The number Android has for a key of Linux.
#[must_use]
pub fn key_code(linux: u32) -> Option<i32> {
    KEY_CODES.get(&linux).copied()
}

pub(crate) fn all_keys() -> impl Iterator<Item = (u32, i32)> {
    KEY_CODES.iter().map(|(linux, android)| (*linux, *android))
}

pub(crate) fn named(name: &str) -> Option<i32> {
    NAMED.get(name).copied()
}

/// The number Android has for the key a symbol of X11 is on.
pub(crate) fn code_of(sym: u32) -> Option<i32> {
    const CHARACTERS: [(char, i32); 12] = [
        (' ', 62),
        (',', 55),
        ('.', 56),
        ('`', 68),
        ('-', 69),
        ('=', 70),
        ('[', 71),
        (']', 72),
        ('\\', 73),
        (';', 74),
        ('\'', 75),
        ('/', 76),
    ];
    const DIGIT: i32 = 7;
    const LETTER: i32 = 29;
    let character = char::from_u32(sym).filter(char::is_ascii);
    match character {
        Some(digit @ '0'..='9') => Some(DIGIT + i32::from(digit as u8 - b'0')),
        Some(letter) if letter.is_ascii_alphabetic() => {
            Some(LETTER + i32::from(letter.to_ascii_lowercase() as u8 - b'a'))
        }
        Some(other) => {
            let mut known = CHARACTERS.iter();
            known
                .find(|(known, _)| *known == other)
                .map(|(_, code)| *code)
        }
        None => key_code(match sym {
            keysyms::KEY_Escape => 1,
            keysyms::KEY_BackSpace => 14,
            keysyms::KEY_Tab => 15,
            keysyms::KEY_Return => 28,
            keysyms::KEY_Control_L => 29,
            keysyms::KEY_Shift_L => 42,
            keysyms::KEY_Shift_R => 54,
            keysyms::KEY_Alt_L => 56,
            keysyms::KEY_Caps_Lock => 58,
            keysyms::KEY_F1..=keysyms::KEY_F10 => sym - keysyms::KEY_F1 + 59,
            keysyms::KEY_F11 | keysyms::KEY_F12 => sym - keysyms::KEY_F11 + 87,
            keysyms::KEY_Control_R => 97,
            keysyms::KEY_Alt_R | keysyms::KEY_ISO_Level3_Shift => 100,
            keysyms::KEY_Home => 102,
            keysyms::KEY_Up => 103,
            keysyms::KEY_Prior => 104,
            keysyms::KEY_Left => 105,
            keysyms::KEY_Right => 106,
            keysyms::KEY_End => 107,
            keysyms::KEY_Down => 108,
            keysyms::KEY_Next => 109,
            keysyms::KEY_Insert => 110,
            keysyms::KEY_Delete => 111,
            keysyms::KEY_Super_L => 125,
            keysyms::KEY_Super_R => 126,
            keysyms::KEY_Menu => 127,
            _ => return None,
        }),
    }
}
