/// The chip of a card, as `NvAPI_GPU_GetArchInfo` numbers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chip {
    /// `NV_GPU_ARCHITECTURE_ID`.
    pub architecture: u32,
    /// `NV_GPU_ARCH_IMPLEMENTATION_ID`.
    pub implementation: u32,
}

impl Chip {
    /// The chip of a name such as `AD107` or `TU117M`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        let (family, rest) = name.split_at_checked(2)?;
        let number: u32 = rest.get(..3)?.parse().ok()?;
        let architecture = match (family, number) {
            ("GK", 110..=119) => 0xf0,
            ("GK", 200..) => 0x100,
            ("GK", _) => 0xe0,
            ("GM", 200..) => 0x120,
            ("GM", _) => 0x110,
            ("GP", _) => 0x130,
            ("GV", _) => 0x140,
            ("TU", _) => 0x160,
            ("GA", _) => 0x170,
            ("AD", _) => 0x190,
            ("GB", 200..) => 0x1b0,
            _ => return None,
        };
        let implementation = match (family, number) {
            ("TU", 116) => 8,
            _ => number % 10,
        };
        Some(Self {
            architecture,
            implementation,
        })
    }

    pub(crate) fn first_of(generation: u32) -> Option<Self> {
        let name = match generation {
            2 => "GK104",
            3 => "GM204",
            4 => "GP104",
            5 => "GV100",
            6 => "TU104",
            7 => "GA104",
            8 => "AD104",
            10 => "GB203",
            _ => return None,
        };
        Self::named(name)
    }
}
