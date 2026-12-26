/// The extended attribute of what differs from what Linux knows.
pub const MARKS: &str = "user.rikka.nt";
/// The descriptor of who may use the file.
pub const SECURITY: &str = "user.rikka.nt.security";
/// The data of a reparse point that is no link.
pub const REPARSE: &str = "user.rikka.nt.reparse";
/// What the names of streams follow.
pub const STREAM: &str = "user.rikka.nt.stream.";

const IS_MARKED: u32 = 0o1000;
const NO_FLAGS: u32 = u32::MAX;

/// Whether a file of a mode has any extended attributes of these.
pub fn has_any(mode: u32) -> bool {
    mode & IS_MARKED != 0
}

/// The mode of a file that has some.
pub fn marked(mode: u32) -> u32 {
    mode | IS_MARKED
}

/// What differs from what Linux knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// `FILE_ATTRIBUTE_*`.
    pub flags: Option<u32>,
    /// When the file was made, in units of 100 ns since 1601.
    pub created: Option<i64>,
}

impl Marks {
    pub const LEN: usize = 12;

    /// Reads what [`MARKS`] holds; anything of another length says nothing.
    pub fn decode(bytes: &[u8]) -> Self {
        let Ok(bytes) = <[u8; Self::LEN]>::try_from(bytes) else {
            return Self::default();
        };
        let (flags, created) = bytes.split_at(4);
        let flags = u32::from_le_bytes(flags.try_into().unwrap_or_default());
        let created = i64::from_le_bytes(created.try_into().unwrap_or_default());
        Self {
            flags: (flags != NO_FLAGS).then_some(flags),
            created: (created != 0).then_some(created),
        }
    }

    pub fn encode(self) -> [u8; Self::LEN] {
        let mut bytes = [0; Self::LEN];
        bytes[..4].copy_from_slice(&self.flags.unwrap_or(NO_FLAGS).to_le_bytes());
        bytes[4..].copy_from_slice(&self.created.unwrap_or_default().to_le_bytes());
        bytes
    }
}
