/// The length of `EVENT_HEADER`.
pub const HEAD_LEN: usize = 0x50;
/// The length of `EVENT_TRACE_HEADER`.
pub const CLASSIC_HEAD_LEN: usize = 0x30;

const LEN_AT: usize = 0x00;
const KIND_AT: usize = 0x02;
const FLAGS_AT: usize = 0x04;
const THREAD_AT: usize = 0x08;
const PROCESS_AT: usize = 0x0c;
const TIME_AT: usize = 0x10;
const PROVIDER_AT: usize = 0x18;
const LEVEL_AT: usize = 0x2c;
const KEYWORD_AT: usize = 0x30;

/// Who writes an event.
#[derive(Clone, Copy, Debug)]
pub struct Writer {
    pub process: u32,
    pub thread: u32,
    /// Whether its pointers have 32 bits.
    pub is_narrow: bool,
}

/// What an event has besides its data: `EVENT_HEADER_EXT_TYPE_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum Extra {
    RelatedActivity = 1,
    /// What the data of an event that describes itself looks like.
    Schema = 11,
    /// The name of a provider that describes itself.
    Traits = 12,
}

/// An event with a header as its writer made it and the data that belongs to
/// it.
#[derive(Clone, Debug)]
pub struct Event {
    bytes: Vec<u8>,
}

impl Event {
    /// Completes the header with who writes the event. Nothing comes of events
    /// that are too long to be told.
    #[must_use]
    pub fn new(
        mut head: [u8; HEAD_LEN],
        provider: [u8; 16],
        writer: Writer,
        extras: &[(Extra, &[u8])],
        data: &[u8],
    ) -> Option<Self> {
        const NARROW: u16 = 0xc012;
        const WIDE: u16 = 0xc013;
        const HAS_EXTRAS: u16 = 0x01;
        const IS_FROM_NARROW: u16 = 0x20;
        const IS_FROM_WIDE: u16 = 0x40;
        let (kind, mut flags) = if writer.is_narrow {
            (NARROW, IS_FROM_NARROW)
        } else {
            (WIDE, IS_FROM_WIDE)
        };
        if !extras.is_empty() {
            flags |= HAS_EXTRAS;
        }
        head[FLAGS_AT] |= flags as u8;
        head[PROVIDER_AT..PROVIDER_AT + provider.len()].copy_from_slice(&provider);
        let mut bytes = head.to_vec();
        for (index, (kind, extra)) in extras.iter().enumerate() {
            push_extra(&mut bytes, *kind, extra, index + 1 < extras.len())?;
        }
        bytes.extend_from_slice(data);
        Self::completed(bytes, kind, writer)
    }

    /// The same for `EVENT_TRACE_HEADER`, with which programs told of events
    /// before there were manifests.
    #[must_use]
    pub fn classic(head: [u8; CLASSIC_HEAD_LEN], writer: Writer, data: &[u8]) -> Option<Self> {
        const NARROW: u16 = 0xc00a;
        const WIDE: u16 = 0xc014;
        let kind = if writer.is_narrow { NARROW } else { WIDE };
        Self::completed([&head, data].concat(), kind, writer)
    }

    fn completed(mut bytes: Vec<u8>, kind: u16, writer: Writer) -> Option<Self> {
        let len = u16::try_from(bytes.len()).ok()?;
        let mut put = |at: usize, field: &[u8]| bytes[at..at + field.len()].copy_from_slice(field);
        put(LEN_AT, &len.to_le_bytes());
        put(KIND_AT, &kind.to_le_bytes());
        put(THREAD_AT, &writer.thread.to_le_bytes());
        put(PROCESS_AT, &writer.process.to_le_bytes());
        Some(Self { bytes })
    }

    /// The event as it happened at `time`.
    #[must_use]
    pub fn at(&self, time: u64) -> Vec<u8> {
        let mut bytes = self.bytes.clone();
        bytes[TIME_AT..TIME_AT + 8].copy_from_slice(&time.to_le_bytes());
        bytes
    }

    #[must_use]
    pub fn level(&self) -> u8 {
        self.bytes[LEVEL_AT]
    }

    #[must_use]
    pub fn keyword(&self) -> u64 {
        let bytes = self.bytes[KEYWORD_AT..].first_chunk();
        bytes.map_or(0, |bytes| u64::from_le_bytes(*bytes))
    }
}

fn push_extra(bytes: &mut Vec<u8>, kind: Extra, data: &[u8], is_followed: bool) -> Option<()> {
    const HEAD_LEN: usize = 8;
    const ALIGNMENT: usize = 8;
    let len = u16::try_from(data.len()).ok()?;
    let whole = (HEAD_LEN + data.len()).next_multiple_of(ALIGNMENT);
    let end = bytes.len() + whole;
    for field in [
        u16::try_from(whole).ok()?,
        kind as u16,
        u16::from(is_followed),
        len,
    ] {
        bytes.extend(field.to_le_bytes());
    }
    bytes.extend_from_slice(data);
    bytes.resize(end, 0);
    Some(())
}
