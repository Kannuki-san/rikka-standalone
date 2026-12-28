use std::collections::BTreeMap;

use rikka_android_binder::Writer;

use crate::keys::named;
use crate::{Error, Layout, Result};

const FULL: i32 = 4;

/// Keys that are held while another is pressed, as Android's bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers(pub i32);

impl Modifiers {
    pub const SHIFT: Self = Self(0x1);
    pub const CAPS_LOCK: Self = Self(0x10_0000);
    pub const RIGHT_ALT: Self = Self(0x20);

    #[must_use]
    pub const fn and(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    fn named(name: &str) -> Option<Self> {
        Some(Self(match name {
            "base" => 0,
            "shift" => 0x1,
            "alt" => 0x2,
            "sym" => 0x4,
            "fn" => 0x8,
            "lalt" => 0x10,
            "ralt" => 0x20,
            "lshift" => 0x40,
            "rshift" => 0x80,
            "ctrl" => 0x1000,
            "lctrl" => 0x2000,
            "rctrl" => 0x4000,
            "meta" => 0x1_0000,
            "lmeta" => 0x2_0000,
            "rmeta" => 0x4_0000,
            "capslock" => 0x10_0000,
            "numlock" => 0x20_0000,
            "scrolllock" => 0x40_0000,
            _ => return None,
        }))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Behavior {
    modifiers: Modifiers,
    character: u16,
    fallback: i32,
    replacement: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Key {
    label: u16,
    number: u16,
    behaviors: Vec<Behavior>,
}

/// What each key of a keyboard types.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyCharacterMap {
    keys: BTreeMap<i32, Key>,
}

fn character(text: &str) -> Option<(u16, &str)> {
    let inner = text.strip_prefix('\'')?;
    let (character, rest) = match inner.strip_prefix('\\') {
        Some(escaped) if escaped.starts_with('u') => {
            let number = u16::from_str_radix(escaped.get(1..5)?, 16).ok()?;
            (number, &escaped[5..])
        }
        Some(escaped) => {
            let letter = match escaped.chars().next()? {
                'n' => '\n',
                't' => '\t',
                other => other,
            };
            (letter as u16, escaped.get(1..)?)
        }
        None => {
            let letter = inner.chars().next()?;
            (letter as u16, &inner[letter.len_utf8()..])
        }
    };
    Some((character, rest.strip_prefix('\'')?))
}

fn behavior(mut text: &str) -> Option<Behavior> {
    let mut behavior = Behavior::default();
    while !text.is_empty() {
        if text.starts_with('\'') {
            let (typed, rest) = character(text)?;
            behavior.character = typed;
            text = rest.trim_start();
            continue;
        }
        let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        text = rest.trim_start();
        if word == "none" {
            continue;
        }
        let (name, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        text = rest.trim_start();
        match word {
            "fallback" => behavior.fallback = named(name)?,
            "replace" => behavior.replacement = named(name)?,
            _ => return None,
        }
    }
    Some(behavior)
}

impl Key {
    fn property(&mut self, line: &str) -> Option<()> {
        let (names, value) = line.split_once(':')?;
        let value = value.trim();
        match names {
            "label" => self.label = character(value)?.0,
            "number" => self.number = character(value)?.0,
            _ => {
                let behavior = behavior(value)?;
                for names in names.split(',') {
                    let mut modifiers = Modifiers::default();
                    for name in names.split('+') {
                        modifiers = modifiers.and(Modifiers::named(name.trim())?);
                    }
                    self.behaviors.insert(
                        0,
                        Behavior {
                            modifiers,
                            ..behavior
                        },
                    );
                }
            }
        }
        Some(())
    }
}

impl KeyCharacterMap {
    /// Reads a file of Android's `usr/keychars`.
    pub fn parse(text: &str) -> Result<Self> {
        let mut map = Self::default();
        let mut open = None;
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("type ") {
                continue;
            }
            let broken = || Error::CharacterMap {
                line: index + 1,
                text: line.to_owned(),
            };
            let begun = line
                .strip_prefix("key ")
                .and_then(|rest| rest.strip_suffix('{'));
            if let Some(name) = begun {
                open = Some(named(name.trim()).ok_or_else(broken)?);
            } else if line == "}" {
                open = None;
            } else {
                let key = map.keys.entry(open.ok_or_else(broken)?).or_default();
                key.property(line).ok_or_else(broken)?;
            }
        }
        Ok(map)
    }

    /// Lets the keys type what they do on the person's keyboard. Keys that
    /// type nothing keep what they do.
    pub fn follow(&mut self, layout: &Layout, group: u32) {
        for (code, typed) in layout.characters(group) {
            let key = self.keys.entry(code).or_default();
            key.behaviors.retain(|behavior| behavior.character == 0);
            if let Some((_, first)) = typed.first() {
                let mut letters = char::from_u32(u32::from(*first)).into_iter();
                let upper = letters
                    .next()
                    .and_then(|letter| letter.to_uppercase().next());
                key.label = upper.map_or(*first, |letter| letter as u16);
            }
            for &(modifiers, character) in typed {
                let behavior = Behavior {
                    modifiers,
                    character,
                    ..Behavior::default()
                };
                key.behaviors.insert(0, behavior);
            }
        }
    }

    fn behavior(&self, code: i32, held: Modifiers) -> Option<&Behavior> {
        const EXACT: i32 =
            0x2 | 0x10 | 0x20 | 0x1000 | 0x2000 | 0x4000 | 0x1_0000 | 0x2_0000 | 0x4_0000;
        let key = self.keys.get(&code)?;
        key.behaviors.iter().find(|behavior| {
            let wanted = behavior.modifiers.0;
            held.0 & wanted == wanted && (held.0 & EXACT) & !wanted == 0
        })
    }

    /// The key that is pressed instead of one an app has no use for.
    #[must_use]
    pub fn replacement(&self, code: i32, held: Modifiers) -> Option<i32> {
        let behavior = self.behavior(code, held)?;
        Some(behavior.fallback).filter(|code| *code != 0)
    }

    /// The character a key types while others are held, or none.
    #[must_use]
    pub fn typed(&self, code: i32, held: Modifiers) -> Option<char> {
        let behavior = self.behavior(code, held)?;
        char::from_u32(behavior.character.into()).filter(|character| *character != '\0')
    }

    /// The key that types a character, and what must be held with it.
    #[must_use]
    pub fn key_for(&self, character: char) -> Option<(i32, Modifiers)> {
        let wanted = u16::try_from(u32::from(character)).ok()?;
        let keys = self.keys.iter().flat_map(|(code, key)| {
            let behaviors = key.behaviors.iter();
            behaviors.map(move |behavior| (*code, behavior))
        });
        keys.filter(|(code, behavior)| {
            behavior.character == wanted && self.typed(*code, behavior.modifiers) == Some(character)
        })
        .map(|(code, behavior)| (code, behavior.modifiers))
        .min_by_key(|(code, held)| (held.0.count_ones(), held.0, *code))
    }

    /// Writes it as Android's own class reads it.
    pub fn write(&self, parcel: &mut Writer) {
        parcel.string8(Some(""));
        parcel.i32(FULL);
        parcel.bool(true);
        parcel.i32(self.keys.len() as i32);
        for (code, key) in &self.keys {
            parcel.i32(*code);
            parcel.i32(key.label.into());
            parcel.i32(key.number.into());
            for behavior in &key.behaviors {
                parcel.i32(1);
                parcel.i32(behavior.modifiers.0);
                parcel.i32(behavior.character.into());
                parcel.i32(behavior.fallback);
                parcel.i32(behavior.replacement);
            }
            parcel.i32(0);
        }
        for _ in 0..3 {
            parcel.i32(0);
        }
    }
}
