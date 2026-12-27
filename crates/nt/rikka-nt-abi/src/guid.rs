use core::fmt;

use crate::Plain;

/// The identifier of an interface or class.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct Guid(pub [u8; 16]);

unsafe impl Plain for Guid {}

const fn digit(letter: u8) -> u8 {
    match letter {
        b'0'..=b'9' => letter - b'0',
        b'a'..=b'f' => letter - b'a' + 10,
        b'A'..=b'F' => letter - b'A' + 10,
        _ => panic!("not a digit of an identifier"),
    }
}

impl Guid {
    /// Reads an identifier as `00000000-0000-0000-c000-000000000046`.
    ///
    /// # Panics
    ///
    /// Panics when the text is no identifier.
    #[must_use]
    pub const fn new(text: &str) -> Self {
        const PLACES: [usize; 16] = [6, 4, 2, 0, 11, 9, 16, 14, 19, 21, 24, 26, 28, 30, 32, 34];
        let text = text.as_bytes();
        assert!(text.len() == 36);
        let mut bytes = [0; 16];
        let mut index = 0;
        while index < bytes.len() {
            let at = PLACES[index];
            bytes[index] = digit(text[at]) << 4 | digit(text[at + 1]);
            index += 1;
        }
        Self(bytes)
    }

    /// Reads an identifier that may be in braces, as programs write them.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        const DASHES: [usize; 4] = [8, 13, 18, 23];
        let bare = text
            .strip_prefix('{')
            .and_then(|text| text.strip_suffix('}'))
            .unwrap_or(text);
        let is_right = |(at, letter): (usize, u8)| {
            if DASHES.contains(&at) {
                letter == b'-'
            } else {
                letter.is_ascii_hexdigit()
            }
        };
        (bare.len() == 36 && bare.bytes().enumerate().all(is_right)).then(|| Self::new(bare))
    }

    /// The identifier in braces, as the registry and names of devices have it.
    #[must_use]
    pub const fn braced(self) -> impl fmt::Display {
        Braced(self)
    }
}

struct Braced(Guid);

impl fmt::Display for Braced {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{{{}}}", self.0)
    }
}

impl fmt::Display for Guid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self([a, b, c, d, e, f, g, h, rest @ ..]) = *self;
        let first = u32::from_le_bytes([a, b, c, d]);
        let second = u16::from_le_bytes([e, f]);
        let third = u16::from_le_bytes([g, h]);
        write!(
            formatter,
            "{first:08x}-{second:04x}-{third:04x}-{:02x}{:02x}-",
            rest[0], rest[1]
        )?;
        rest[2..]
            .iter()
            .try_for_each(|byte| write!(formatter, "{byte:02x}"))
    }
}

impl fmt::Debug for Guid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}
