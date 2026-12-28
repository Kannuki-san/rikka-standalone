use crate::read::{u16_at, u32_at};
use crate::{Directory, Headers, Machine, Result};

/// What an image with managed code says of itself, the start of its
/// `IMAGE_COR20_HEADER`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Managed {
    /// Whether there is no code of a processor in it.
    pub is_pure: bool,
    /// Whether the processes it starts are rather of 32 bits.
    pub prefers_narrow: bool,
    needs_narrow: bool,
    version: (u16, u16),
}

impl Managed {
    /// How many bytes of the header this reads.
    pub const LEN: usize = 20;

    /// Where the header lies in the image laid out in memory, if it has any.
    pub fn place(headers: &Headers) -> Option<u32> {
        let place = headers.directory(Directory::ComDescriptor);
        place.map(|(address, _)| address)
    }

    /// Reads the header at the start of `bytes`.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        const PURE: u32 = 0x1;
        const NEEDS_NARROW: u32 = 0x2;
        const PREFERS_NARROW: u32 = 0x2_0000;
        let flags = u32_at(bytes, 16)?;
        Ok(Self {
            is_pure: flags & PURE != 0,
            prefers_narrow: flags & PREFERS_NARROW != 0,
            needs_narrow: flags & NEEDS_NARROW != 0,
            version: (u16_at(bytes, 4)?, u16_at(bytes, 6)?),
        })
    }

    /// Whether it knows of processors of 64 bits: older ones expect to run on
    /// 32 bits.
    pub fn knows_wide(&self) -> bool {
        self.version >= (2, 5)
    }

    /// Whether a program that is this image for `machine` runs in a process of
    /// 64 bits.
    pub fn runs_wide(&self, machine: Machine) -> bool {
        machine == Machine::X64 || self.is_pure && self.knows_wide() && !self.needs_narrow
    }
}
