use std::collections::{BTreeMap, BTreeSet};

use xkbcommon::xkb::keysyms::KEY_Escape;
use xkbcommon::xkb::{self, Keycode, Keymap, Keysym, State};

use crate::keys::{all_keys, code_of};
use crate::{Error, Modifiers, Result};

const FIRST_KEYCODE: u32 = 8;
const ESCAPE: u32 = 1;
/// Numbers for keys whose own number another key of the layout has taken.
const OTHER_KEYS: i32 = 0x1000;
const NUMBER_PAD: std::ops::RangeInclusive<i32> = 144..=163;
const NONE: Modifiers = Modifiers(0);
const COMBINATIONS: [Modifiers; 6] = [
    NONE,
    Modifiers::SHIFT,
    Modifiers::CAPS_LOCK,
    Modifiers::SHIFT.and(Modifiers::CAPS_LOCK),
    Modifiers::RIGHT_ALT,
    Modifiers::RIGHT_ALT.and(Modifiers::SHIFT),
];
const DEAD_KEYS: [(u32, u16); 17] = [
    (0xfe50, 0x300),
    (0xfe51, 0x301),
    (0xfe52, 0x302),
    (0xfe53, 0x303),
    (0xfe54, 0x304),
    (0xfe55, 0x306),
    (0xfe56, 0x307),
    (0xfe57, 0x308),
    (0xfe58, 0x30a),
    (0xfe59, 0x30b),
    (0xfe5a, 0x30c),
    (0xfe5b, 0x327),
    (0xfe5c, 0x328),
    (0xfe5d, 0x345),
    (0xfe60, 0x323),
    (0xfe61, 0x309),
    (0xfe62, 0x31b),
];

/// What a key types, by the keys that are held with it.
type Typed = Vec<(Modifiers, u16)>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    code: i32,
    sym: Keysym,
    typed: Typed,
}

/// What the keys of the person's keyboard mean, for each of the layouts the
/// person switches between.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout(Vec<BTreeMap<u32, Key>>);

/// What one press of a key means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meaning {
    /// A key by Android's number.
    Key(i32),
    /// A character, whichever key it is on.
    Character(char),
}

fn typed(sym: Keysym) -> Option<u16> {
    let dead = DEAD_KEYS.iter().find(|(key, _)| *key == sym.raw());
    dead.map(|(_, accent)| *accent)
        .or_else(|| u16::try_from(u32::from(letter(sym)?)).ok())
}

fn letter(sym: Keysym) -> Option<char> {
    sym.key_char().filter(|character| !character.is_control())
}

impl Layout {
    /// Reads a keymap as the compositor describes it.
    pub fn parse(keymap: &str) -> Result<Self> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let format = xkb::KEYMAP_FORMAT_TEXT_V1;
        let flags = xkb::KEYMAP_COMPILE_NO_FLAGS;
        Keymap::new_from_string(&context, keymap.to_owned(), format, flags)
            .map(|keymap| {
                Self(
                    (0..keymap.num_layouts())
                        .map(|group| keys(&keymap, group))
                        .collect(),
                )
            })
            .ok_or(Error::Keymap)
    }

    /// Whether no keyboard looks like this: programs that type for the person
    /// lay out what they need as they go, on keys that mean nothing.
    #[must_use]
    pub fn is_made_up(&self) -> bool {
        let first = self.0.first().and_then(|keys| keys.get(&ESCAPE));
        first.is_none_or(|key| key.sym.raw() != KEY_Escape)
    }

    /// The number Android has for a key of Linux, which follows what is on the
    /// key and not where it is.
    #[must_use]
    pub fn code(&self, key: u32, group: u32) -> Option<i32> {
        Some(self.key(key, group)?.code)
    }

    /// What a key of a made up layout stands for.
    #[must_use]
    pub fn meaning(&self, key: u32, group: u32) -> Option<Meaning> {
        let sym = self.key(key, group)?.sym;
        let character = letter(sym).map(Meaning::Character);
        character.or_else(|| code_of(sym.raw()).map(Meaning::Key))
    }

    fn key(&self, key: u32, group: u32) -> Option<&Key> {
        self.0.get(group as usize)?.get(&key)
    }

    /// The characters of each key that types some, by Android's numbers.
    pub(crate) fn characters(&self, group: u32) -> impl Iterator<Item = (i32, &Typed)> {
        let keys = self
            .0
            .get(group as usize)
            .into_iter()
            .flat_map(BTreeMap::values);
        keys.filter(|key| !key.typed.is_empty())
            .map(|key| (key.code, &key.typed))
    }
}

fn keys(keymap: &Keymap, group: u32) -> BTreeMap<u32, Key> {
    let bit = |name: &str| match keymap.mod_get_index(name) {
        xkb::MOD_INVALID => 0,
        index => 1 << index,
    };
    let (shift, lock, third) = (
        bit(xkb::MOD_NAME_SHIFT),
        bit(xkb::MOD_NAME_CAPS),
        bit(xkb::MOD_NAME_ISO_LEVEL3_SHIFT),
    );
    let mut state = State::new(keymap);
    let mut sym_with = |key: u32, held: Modifiers| {
        let mask = |modifier: Modifiers, bit: u32| {
            if held.0 & modifier.0 != 0 { bit } else { 0 }
        };
        let pressed = mask(Modifiers::SHIFT, shift) | mask(Modifiers::RIGHT_ALT, third);
        state.update_mask(pressed, 0, mask(Modifiers::CAPS_LOCK, lock), 0, 0, group);
        state.key_get_one_sym(Keycode::new(key + FIRST_KEYCODE))
    };
    let mut keys: BTreeMap<_, _> = all_keys()
        .map(|(key, code)| {
            let mut typed_with = |held| Some((held, typed(sym_with(key, held))?));
            let typed = match NUMBER_PAD.contains(&code) || typed_with(NONE).is_none() {
                true => Vec::new(),
                false => COMBINATIONS.into_iter().filter_map(typed_with).collect(),
            };
            let sym = sym_with(key, NONE);
            (key, Key { code, sym, typed })
        })
        .collect();
    number(&mut keys);
    keys
}

/// Gives keys the numbers of what is on them. Those that have none keep the
/// number of their place, unless another key has it now.
fn number(keys: &mut BTreeMap<u32, Key>) {
    let mut taken = BTreeSet::new();
    let mut others = Vec::new();
    for (number, key) in keys.iter_mut().filter(|(_, key)| !key.typed.is_empty()) {
        match code_of(key.sym.raw()).filter(|code| taken.insert(*code)) {
            Some(code) => key.code = code,
            None => others.push(*number),
        }
    }
    for number in others {
        if let Some(key) = keys.get_mut(&number)
            && !taken.insert(key.code)
        {
            key.code = OTHER_KEYS + number as i32;
        }
    }
}
