use crate::record::{Record, Version, reason};

/// Why a journal answers nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The question makes no sense or is about another journal.
    Invalid,
    /// The journal has forgotten the changes the question begins with.
    Forgotten,
    /// Not even one record fits.
    NoRoom,
}

/// What a reader wants to know: `READ_USN_JOURNAL_DATA`.
#[derive(Clone, Copy, Debug)]
pub struct Query {
    pub(crate) start: u64,
    pub(crate) journal: u64,
    pub(crate) version: Version,
    reasons: u32,
    only_closed: bool,
    waits: bool,
}

impl Query {
    /// Reads one of either version.
    ///
    /// # Errors
    ///
    /// Fails when it is cut short or allows no version of records there is.
    pub fn read(bytes: &[u8]) -> Result<Self, Refusal> {
        const VERSIONS_AT: usize = 0x28;
        let word = |at: usize| -> Result<u64, Refusal> {
            let bytes = bytes.get(at..).and_then(<[u8]>::first_chunk);
            bytes
                .map(|bytes| u64::from_le_bytes(*bytes))
                .ok_or(Refusal::Invalid)
        };
        let reasons = word(0x08)?;
        let versions = bytes.get(VERSIONS_AT..).and_then(<[u8]>::first_chunk);
        let version = match versions {
            None => Version::Second,
            Some([least_low, least_high, most_low, most_high]) => {
                let least = u16::from_le_bytes([*least_low, *least_high]);
                let most = u16::from_le_bytes([*most_low, *most_high]);
                match (least, most) {
                    (..=3, 3..) => Version::Third,
                    (..=2, 2) => Version::Second,
                    _ => return Err(Refusal::Invalid),
                }
            }
        };
        Ok(Self {
            start: word(0)?,
            reasons: reasons as u32,
            only_closed: reasons >> 32 != 0,
            waits: word(0x18)? != 0,
            journal: word(0x20)?,
            version,
        })
    }

    /// Whether the reader rather waits than learns that nothing happened.
    #[must_use]
    pub fn waits(&self) -> bool {
        self.waits
    }

    pub(crate) fn wants(&self, record: &Record) -> bool {
        record.reason & self.reasons != 0
            && (!self.only_closed || record.reason & reason::CLOSE != 0)
    }
}
