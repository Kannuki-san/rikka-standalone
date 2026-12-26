use rikka_nt_image::FlatImage;
use rikka_nt_kernel::subsystem::windows_image;

pub(crate) const VK_PACKET: u8 = 0xe7;
pub(crate) const VK_SHIFT: u8 = 0x10;
pub(crate) const VK_CONTROL: u8 = 0x11;
pub(crate) const VK_MENU: u8 = 0x12;
pub(crate) const VK_CAPITAL: u8 = 0x14;
pub(crate) const VK_NUMLOCK: u8 = 0x90;
pub(crate) const VK_F10: u8 = 0x79;
const VK_LEFT_SHIFT: u8 = 0xa0;

const EXTENDED: u16 = 0x100;
const NUMPAD: u16 = 0x800;

const NO_CHARACTER: u16 = 0xf000;
const DEAD_CHARACTER: u16 = 0xf001;
const LIGATURE: u16 = 0xf002;
const NO_COLUMN: u8 = 0x0f;
const SHIFT_BIT: u8 = 1;
const CONTROL_BIT: u8 = 2;
const ALT_BIT: u8 = 4;
const FOLLOWS_CAPS_LOCK: u8 = 1;

pub(crate) type KeyStates = [u8; 256];
pub(crate) const HELD: u8 = 0x80;
pub(crate) const TOGGLED: u8 = 0x01;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScanCode(pub(crate) u16);

impl ScanCode {
    pub(crate) fn from_linux(code: u32) -> Option<Self> {
        const EXTENDED_KEYS: [(u32, u16); 34] = [
            (96, 0xe01c),
            (97, 0xe01d),
            (98, 0xe035),
            (99, 0xe037),
            (100, 0xe038),
            (102, 0xe047),
            (103, 0xe048),
            (104, 0xe049),
            (105, 0xe04b),
            (106, 0xe04d),
            (107, 0xe04f),
            (108, 0xe050),
            (109, 0xe051),
            (110, 0xe052),
            (111, 0xe053),
            (113, 0xe020),
            (114, 0xe02e),
            (115, 0xe030),
            (117, 0x59),
            (119, 0xe11d),
            (121, 0x7e),
            (124, 0x7d),
            (125, 0xe05b),
            (126, 0xe05c),
            (127, 0xe05d),
            (89, 0x73),
            (92, 0x79),
            (93, 0x70),
            (94, 0x7b),
            (158, 0xe06a),
            (159, 0xe069),
            (163, 0xe019),
            (164, 0xe022),
            (165, 0xe010),
        ];
        const FIRST_HIGH_FUNCTION_KEY: u32 = 183;
        const HIGH_FUNCTION_KEYS: u32 = 11;
        match code {
            1..=88 if code != 84 => Some(Self(code as u16)),
            FIRST_HIGH_FUNCTION_KEY.. if code < FIRST_HIGH_FUNCTION_KEY + HIGH_FUNCTION_KEYS => {
                Some(Self((0x64 + code - FIRST_HIGH_FUNCTION_KEY) as u16))
            }
            _ => EXTENDED_KEYS
                .iter()
                .find(|(linux, _)| *linux == code)
                .map(|(_, scan)| Self(*scan)),
        }
    }

    pub(crate) fn is_extended(self) -> bool {
        self.0 & 0xff00 == 0xe000
    }

    pub(crate) fn message_bits(self) -> u32 {
        u32::from(self.0 & 0xff) << 16 | u32::from(self.is_extended()) << 24
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Typed {
    Nothing,
    Characters([u16; 2], usize),
    Dead(u16),
}

#[derive(Debug)]
pub(crate) struct Layout {
    image: FlatImage,
    tables: u64,
    pub(crate) identifier: u32,
}

mod tables {
    pub(super) const MODIFIERS: u64 = 0x00;
    pub(super) const CHARACTERS: u64 = 0x08;
    pub(super) const DEAD_KEYS: u64 = 0x10;
    pub(super) const NAMES: u64 = 0x18;
    pub(super) const EXTENDED_NAMES: u64 = 0x20;
    pub(super) const KEYS: u64 = 0x30;
    pub(super) const KEY_COUNT: u64 = 0x38;
    pub(super) const EXTENDED_KEYS: u64 = 0x40;
    pub(super) const PAUSE_KEYS: u64 = 0x48;
}

impl Layout {
    pub(crate) fn load(name: &str, identifier: u32) -> Option<Self> {
        let image = windows_image(&format!("System32\\{name}.DLL"))?;
        let entry = image.exports().ok()?.find("KbdLayerDescriptor").ok()??;
        let code = image.bytes().get(entry as usize..entry as usize + 7)?;
        let [0x48, 0x8d, 0x05, offset @ ..] = code else {
            tracing::warn!(name, "unknown keyboard layout descriptor");
            return None;
        };
        let offset = i32::from_le_bytes(offset.try_into().ok()?);
        let tables =
            image.headers().preferred_base + u64::from(entry) + 7 + i64::from(offset) as u64;
        Some(Self {
            tables,
            image,
            identifier,
        })
    }

    fn bytes<const N: usize>(&self, address: u64) -> [u8; N] {
        let at = address.wrapping_sub(self.image.headers().preferred_base) as usize;
        at.checked_add(N)
            .and_then(|end| self.image.bytes().get(at..end))
            .and_then(|bytes| bytes.try_into().ok())
            .unwrap_or([0; N])
    }

    fn byte(&self, address: u64) -> u8 {
        self.bytes::<1>(address)[0]
    }

    fn short(&self, address: u64) -> u16 {
        u16::from_le_bytes(self.bytes(address))
    }

    fn word(&self, address: u64) -> u64 {
        u64::from_le_bytes(self.bytes(address))
    }

    fn table(&self, field: u64) -> u64 {
        self.word(self.tables + field)
    }

    fn extended_key(&self, field: u64, code: u8) -> u16 {
        let mut at = self.table(field);
        while at != 0 && self.byte(at) != 0 {
            if self.byte(at) == code {
                return self.short(at + 2);
            }
            at += 4;
        }
        0
    }

    fn raw_key(&self, scan: ScanCode) -> u16 {
        let code = scan.0 as u8;
        match scan.0 >> 8 {
            0xe0 => self.extended_key(tables::EXTENDED_KEYS, code),
            0xe1 => self.extended_key(tables::PAUSE_KEYS, code),
            _ if code < self.byte(self.tables + tables::KEY_COUNT) => {
                self.short(self.table(tables::KEYS) + u64::from(code) * 2)
            }
            _ => 0,
        }
    }

    pub(crate) fn virtual_key(&self, scan: ScanCode, states: &KeyStates) -> u8 {
        let raw = self.raw_key(scan);
        let key = raw as u8;
        if raw & NUMPAD != 0
            && !scan.is_extended()
            && states[usize::from(VK_NUMLOCK)] & TOGGLED != 0
            && states[usize::from(VK_SHIFT)] & HELD == 0
        {
            return numpad_key(key);
        }
        if key == 0xff { 0 } else { key }
    }

    pub(crate) fn scan_code(&self, key: u8) -> Option<ScanCode> {
        let wanted = match key {
            VK_SHIFT => VK_LEFT_SHIFT,
            VK_CONTROL => VK_LEFT_SHIFT + 2,
            VK_MENU => VK_LEFT_SHIFT + 4,
            key => key,
        };
        let plain =
            (1..self.byte(self.tables + tables::KEY_COUNT)).map(|code| ScanCode(code.into()));
        plain
            .chain((1..=0xff).map(|code| ScanCode(0xe000 | code)))
            .find(|scan| {
                let raw = self.raw_key(*scan);
                raw as u8 == wanted
                    || raw & NUMPAD != 0 && raw & EXTENDED == 0 && numpad_key(raw as u8) == wanted
            })
    }

    pub(crate) fn key_name(&self, scan: ScanCode) -> Option<String> {
        let field = if scan.is_extended() {
            tables::EXTENDED_NAMES
        } else {
            tables::NAMES
        };
        let mut at = self.table(field);
        while at != 0 && self.byte(at) != 0 {
            if self.byte(at) == scan.0 as u8 {
                let text = self.word(at + 8);
                let units: Vec<u16> = (0..)
                    .map(|index| self.short(text + index * 2))
                    .take_while(|&unit| unit != 0)
                    .collect();
                return Some(String::from_utf16_lossy(&units));
            }
            at += 16;
        }
        None
    }

    fn modifiers(&self, states: &KeyStates) -> u8 {
        let mut at = self.word(self.table(tables::MODIFIERS));
        let mut bits = 0;
        while self.byte(at) != 0 {
            if states[usize::from(self.byte(at))] & HELD != 0 {
                bits |= self.byte(at + 1);
            }
            at += 2;
        }
        bits
    }

    fn column(&self, bits: u8) -> Option<u8> {
        let modifiers = self.table(tables::MODIFIERS);
        if u16::from(bits) > self.short(modifiers + 8) {
            return None;
        }
        let column = self.byte(modifiers + 10 + u64::from(bits));
        (column != NO_COLUMN).then_some(column)
    }

    fn row(&self, key: u8) -> Option<(u64, u8, u64)> {
        let mut table = self.table(tables::CHARACTERS);
        loop {
            let rows = self.word(table);
            if rows == 0 {
                return None;
            }
            let (columns, len) = (self.byte(table + 8), u64::from(self.byte(table + 9)));
            let mut at = rows;
            while self.byte(at) != 0 {
                if self.byte(at) == key {
                    return Some((at, columns, len));
                }
                at += len;
            }
            table += 16;
        }
    }

    pub(crate) fn typed(&self, key: u8, states: &KeyStates) -> Typed {
        let mut bits = self.modifiers(states);
        if bits & (ALT_BIT | CONTROL_BIT) == ALT_BIT {
            bits &= !ALT_BIT;
        }
        let control = match key {
            b'A'..=b'Z' if bits & (CONTROL_BIT | ALT_BIT) == CONTROL_BIT => {
                Typed::Characters([u16::from(key & 0x1f), 0], 1)
            }
            _ => Typed::Nothing,
        };
        let Some((row, columns, len)) = self.row(key) else {
            return control;
        };
        let has_caps = states[usize::from(VK_CAPITAL)] & TOGGLED != 0;
        if has_caps && bits & !SHIFT_BIT == 0 && self.byte(row + 1) & FOLLOWS_CAPS_LOCK != 0 {
            bits ^= SHIFT_BIT;
        }
        let Some(column) = self.column(bits).filter(|column| *column < columns) else {
            return control;
        };
        let at = row + 2 + u64::from(column) * 2;
        match self.short(at) {
            NO_CHARACTER | LIGATURE => control,
            DEAD_CHARACTER => Typed::Dead(self.short(at + len)),
            unit => Typed::Characters([unit, 0], 1),
        }
    }

    pub(crate) fn composed(&self, accent: u16, letter: u16) -> Option<u16> {
        let mut at = self.table(tables::DEAD_KEYS);
        while at != 0 {
            let both = u32::from_le_bytes(self.bytes(at));
            if both == 0 {
                return None;
            }
            if both == u32::from(accent) << 16 | u32::from(letter) {
                return Some(self.short(at + 4));
            }
            at += 8;
        }
        None
    }

    pub(crate) fn key_for(&self, unit: u16) -> Option<u16> {
        let mut table = self.table(tables::CHARACTERS);
        loop {
            let rows = self.word(table);
            if rows == 0 {
                return None;
            }
            let (columns, len) = (self.byte(table + 8), u64::from(self.byte(table + 9)));
            let mut at = rows;
            while self.byte(at) != 0 {
                for column in 0..columns {
                    if self.short(at + 2 + u64::from(column) * 2) != unit {
                        continue;
                    }
                    let bits = (0..=7u8).find(|bits| self.column(*bits) == Some(column))?;
                    return Some(u16::from(bits) << 8 | u16::from(self.byte(at)));
                }
                at += len;
            }
            table += 16;
        }
    }
}

fn numpad_key(key: u8) -> u8 {
    const NUMPAD_ZERO: u8 = 0x60;
    const DECIMAL: u8 = 0x6e;
    match key {
        0x2d => NUMPAD_ZERO,
        0x23 => NUMPAD_ZERO + 1,
        0x28 => NUMPAD_ZERO + 2,
        0x22 => NUMPAD_ZERO + 3,
        0x25 => NUMPAD_ZERO + 4,
        0x0c => NUMPAD_ZERO + 5,
        0x27 => NUMPAD_ZERO + 6,
        0x24 => NUMPAD_ZERO + 7,
        0x26 => NUMPAD_ZERO + 8,
        0x21 => NUMPAD_ZERO + 9,
        0x2e => DECIMAL,
        key => key,
    }
}

pub(crate) fn identifier_in(layout: u32, system: u16) -> u32 {
    const PRIMARY: u16 = 0x3ff;
    const CHINESE: u16 = 0x04;
    const JAPANESE: u16 = 0x11;
    const KOREAN: u16 = 0x12;
    let language = u32::from(system);
    match system & PRIMARY {
        CHINESE | JAPANESE | KOREAN if layout == AMERICAN.1 => language << 16 | language,
        CHINESE | JAPANESE | KOREAN => layout & 0xffff_0000 | language,
        _ => layout,
    }
}

pub(crate) const AMERICAN: (&str, u32) = ("KBDUS", 0x0409_0409);

pub(crate) fn layout_for(keymap: &str) -> Option<(&'static str, u32)> {
    const JAPANESE: (&str, u32) = ("KBD106", 0x0411_0411);
    const LAYOUTS: [(&str, &str, u32); 13] = [
        ("us", AMERICAN.0, AMERICAN.1),
        ("jp", JAPANESE.0, JAPANESE.1),
        ("gb", "KBDUK", 0x0809_0809),
        ("de", "KBDGR", 0x0407_0407),
        ("fr", "KBDFR", 0x040c_040c),
        ("es", "KBDSP", 0x040a_040a),
        ("it", "KBDIT", 0x0410_0410),
        ("pt", "KBDPO", 0x0816_0816),
        ("br", "KBDBR", 0x0416_0416),
        ("se", "KBDSW", 0x041d_041d),
        ("no", "KBDNO", 0x0414_0414),
        ("dk", "KBDDA", 0x0406_0406),
        ("ru", "KBDRU", 0x0419_0419),
    ];
    let symbols = keymap
        .split_once("xkb_symbols \"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map_or("", |(name, _)| name);
    symbols.split(['+', '_', ':', '(']).find_map(|part| {
        LAYOUTS
            .iter()
            .find(|(xkb, _, _)| *xkb == part)
            .map(|(_, library, language)| (*library, *language))
    })
}
