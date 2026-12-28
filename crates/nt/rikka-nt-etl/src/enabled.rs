use super::Event;

/// Which events of a provider somebody wants: `TRACE_ENABLE_INFO`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Enabled {
    /// The least important level.
    pub level: u8,
    /// `EVENT_ENABLE_PROPERTY_*`.
    pub properties: u32,
    pub any_of: u64,
    pub all_of: u64,
}

mod property {
    pub(super) const SKIPS_KEYWORDLESS: u32 = 0x10;
    pub(super) const TAKES_KEYWORDLESS: u32 = 0x40;
}

/// What a session asks of a provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    Disable,
    Enable(Enabled),
    /// To write events that tell of its state.
    Capture(Enabled),
}

impl Wish {
    /// Reads one, or nothing where it is none.
    #[must_use]
    pub fn read(bytes: &[u8; Enabled::LEN]) -> Option<Self> {
        let half = |at: usize| u32::from_le_bytes([0, 1, 2, 3].map(|index| bytes[at + index]));
        let word = |at: usize| u64::from(half(at)) | u64::from(half(at + 4)) << 32;
        let enabled = Enabled {
            level: bytes[4],
            properties: half(8),
            any_of: word(0x10),
            all_of: word(0x18),
        }
        .explicit();
        match half(0) {
            0 => Some(Self::Disable),
            1 => Some(Self::Enable(enabled)),
            2 => Some(Self::Capture(enabled)),
            _ => None,
        }
    }

    /// The structure for a provider, from the session `logger`.
    #[must_use]
    pub fn bytes(self, logger: u16) -> [u8; Enabled::LEN] {
        let mut bytes = [0; Enabled::LEN];
        let (code, enabled) = match self {
            Self::Disable => return bytes,
            Self::Enable(enabled) => (1u32, enabled),
            Self::Capture(enabled) => (2, enabled),
        };
        let mut put = |at: usize, field: &[u8]| bytes[at..at + field.len()].copy_from_slice(field);
        put(0, &code.to_le_bytes());
        put(4, &[enabled.level]);
        put(6, &logger.to_le_bytes());
        put(8, &enabled.properties.to_le_bytes());
        put(0x10, &enabled.any_of.to_le_bytes());
        put(0x18, &enabled.all_of.to_le_bytes());
        bytes
    }
}

impl Enabled {
    pub const LEN: usize = 0x20;

    /// All events of a provider.
    pub const ALL: Self = Self {
        level: u8::MAX,
        properties: property::TAKES_KEYWORDLESS,
        any_of: u64::MAX,
        all_of: 0,
    };

    fn explicit(mut self) -> Self {
        if self.level == 0 {
            self.level = Self::ALL.level;
        }
        if self.any_of == 0 {
            self.any_of = Self::ALL.any_of;
        }
        if self.properties & property::SKIPS_KEYWORDLESS == 0 {
            self.properties |= property::TAKES_KEYWORDLESS;
        }
        self.properties &= !property::SKIPS_KEYWORDLESS;
        self
    }

    /// What a provider has to write for those who want either.
    #[must_use]
    pub fn joined(self, other: Self) -> Self {
        Self {
            level: self.level.max(other.level),
            properties: self.properties | other.properties,
            any_of: self.any_of | other.any_of,
            all_of: self.all_of & other.all_of,
        }
    }

    #[must_use]
    pub fn wants(&self, event: &Event) -> bool {
        let is_meant = match event.keyword() {
            0 => self.properties & property::TAKES_KEYWORDLESS != 0,
            keyword => keyword & self.any_of != 0 && keyword & self.all_of == self.all_of,
        };
        event.level() <= self.level && is_meant
    }
}
