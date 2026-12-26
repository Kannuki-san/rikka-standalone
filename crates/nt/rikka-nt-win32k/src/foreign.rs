use xkbcommon::xkb;

use crate::keyboard::ScanCode;

const XKB_OFFSET: u32 = 8;

#[derive(Debug)]
pub(crate) enum Stroke {
    Key(ScanCode),
    Text(char),
}

pub(crate) struct ForeignKeymap(xkb::State);

unsafe impl Send for ForeignKeymap {}

impl std::fmt::Debug for ForeignKeymap {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ForeignKeymap")
            .finish_non_exhaustive()
    }
}

fn ordinary_key(symbol: xkb::Keysym) -> Option<u32> {
    use xkb::Keysym as K;
    const KEYS: [(K, u32); 38] = [
        (K::Escape, 1),
        (K::BackSpace, 14),
        (K::Tab, 15),
        (K::ISO_Left_Tab, 15),
        (K::Return, 28),
        (K::Control_L, 29),
        (K::Shift_L, 42),
        (K::Shift_R, 54),
        (K::Alt_L, 56),
        (K::Caps_Lock, 58),
        (K::F1, 59),
        (K::F2, 60),
        (K::F3, 61),
        (K::F4, 62),
        (K::F5, 63),
        (K::F6, 64),
        (K::F7, 65),
        (K::F8, 66),
        (K::F9, 67),
        (K::F10, 68),
        (K::F11, 87),
        (K::F12, 88),
        (K::KP_Enter, 96),
        (K::Control_R, 97),
        (K::Alt_R, 100),
        (K::Home, 102),
        (K::Up, 103),
        (K::Page_Up, 104),
        (K::Left, 105),
        (K::Right, 106),
        (K::End, 107),
        (K::Down, 108),
        (K::Page_Down, 109),
        (K::Insert, 110),
        (K::Delete, 111),
        (K::Super_L, 125),
        (K::Super_R, 126),
        (K::Menu, 127),
    ];
    KEYS.iter()
        .find(|(known, _)| *known == symbol)
        .map(|(_, code)| *code)
}

impl ForeignKeymap {
    pub(crate) fn new(keymap: &str) -> Option<Self> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_string(
            &context,
            keymap.to_owned(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )?;
        Some(Self(xkb::State::new(&keymap)))
    }

    pub(crate) fn stroke(&mut self, code: u32, is_pressed: bool) -> Option<Stroke> {
        let key = xkb::Keycode::new(code + XKB_OFFSET);
        let symbol = self.0.key_get_one_sym(key);
        let direction = if is_pressed {
            xkb::KeyDirection::Down
        } else {
            xkb::KeyDirection::Up
        };
        self.0.update_key(key, direction);
        match ordinary_key(symbol) {
            Some(code) => ScanCode::from_linux(code).map(Stroke::Key),
            None => symbol
                .key_char()
                .filter(|letter| !letter.is_control())
                .map(Stroke::Text),
        }
    }
}
