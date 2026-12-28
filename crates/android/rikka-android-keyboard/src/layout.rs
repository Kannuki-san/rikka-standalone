use xkbcommon::xkb::{self, Keycode, Keymap, Keysym, State};

use crate::keys::all_keys;
use crate::{Error, Modifiers, Result};

const FIRST_KEYCODE: u32 = 8;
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

/// What the keys of the person's keyboard type, for each of the layouts the
/// person switches between.
#[derive(Clone, Debug)]
pub struct Layout(Vec<Vec<(i32, Typed)>>);

fn typed(sym: Keysym) -> Option<u16> {
    let dead = DEAD_KEYS.iter().find(|(key, _)| *key == sym.raw());
    dead.map(|(_, accent)| *accent).or_else(|| {
        let character = sym.key_char().filter(|character| !character.is_control())?;
        u16::try_from(u32::from(character)).ok()
    })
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
                        .map(|group| characters(&keymap, group))
                        .collect(),
                )
            })
            .ok_or(Error::Keymap)
    }

    /// The characters of each key that types some, by Android's numbers.
    pub(crate) fn characters(&self, group: u32) -> &[(i32, Typed)] {
        self.0.get(group as usize).map_or(&[], Vec::as_slice)
    }
}

fn characters(keymap: &Keymap, group: u32) -> Vec<(i32, Typed)> {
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
    let mut type_with = |key: u32, held: Modifiers| {
        let mask = |modifier: Modifiers, bit: u32| {
            if held.0 & modifier.0 != 0 { bit } else { 0 }
        };
        let pressed = mask(Modifiers::SHIFT, shift) | mask(Modifiers::RIGHT_ALT, third);
        state.update_mask(pressed, 0, mask(Modifiers::CAPS_LOCK, lock), 0, 0, group);
        typed(state.key_get_one_sym(Keycode::new(key + FIRST_KEYCODE)))
    };
    let keys = all_keys().filter(|(_, code)| !NUMBER_PAD.contains(code));
    keys.filter_map(|(key, code)| {
        let base = type_with(key, NONE)?;
        let others = COMBINATIONS.into_iter().skip(1);
        let others = others.filter_map(|held| Some((held, type_with(key, held)?)));
        Some((code, std::iter::once((NONE, base)).chain(others).collect()))
    })
    .collect()
}
