/// The length of `WMI_BUFFER_HEADER`, after which events begin.
pub const HEADER_LEN: usize = 0x48;
const ALIGNMENT: usize = 8;

const SAVED_AT: usize = 0x04;
const CURRENT_AT: usize = 0x08;
const TIME_AT: usize = 0x10;
const SEQUENCE_AT: usize = 0x18;
const LOGGER_AT: usize = 0x2a;
const STATE_AT: usize = 0x2c;
const OFFSET_AT: usize = 0x30;
const KIND_AT: usize = 0x36;

/// What a buffer is for: `ETW_BUFFER_TYPE_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum BufferKind {
    Events = 0,
    /// To begin a file, which its only event describes.
    FileHeader = 4,
}

/// Events on their way, up to a fixed length.
#[derive(Clone, Debug)]
pub struct Buffer {
    kind: BufferKind,
    bytes: Vec<u8>,
    len: usize,
    logger: u16,
}

impl Buffer {
    #[must_use]
    pub fn new(kind: BufferKind, len: usize, logger: u16) -> Self {
        let mut bytes = Vec::with_capacity(len);
        bytes.resize(HEADER_LEN, 0);
        Self {
            kind,
            bytes,
            len,
            logger,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.len() == HEADER_LEN
    }

    /// Adds an event if there is room for it.
    #[must_use]
    pub fn push(&mut self, event: &[u8]) -> bool {
        let padded = event.len().next_multiple_of(ALIGNMENT);
        if self.bytes.len() + padded > self.len {
            return false;
        }
        self.bytes.extend_from_slice(event);
        self.bytes
            .resize(self.bytes.len().next_multiple_of(ALIGNMENT), 0);
        true
    }

    fn put(&mut self, at: usize, bytes: &[u8]) {
        self.bytes[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// The whole buffer with its header, as the `sequence`-th one completed at
    /// `time`.
    #[must_use]
    pub fn finish(mut self, sequence: u64, time: u64) -> Vec<u8> {
        const FILLER: u8 = 0xff;
        const IS_COMPLETE: u32 = 3;
        let filled = (self.bytes.len() as u32).to_le_bytes();
        let kind = self.kind as u16;
        let logger = self.logger.to_le_bytes();
        self.put(0, &(self.len as u32).to_le_bytes());
        for at in [SAVED_AT, CURRENT_AT, OFFSET_AT] {
            self.put(at, &filled);
        }
        self.put(TIME_AT, &time.to_le_bytes());
        self.put(SEQUENCE_AT, &sequence.to_le_bytes());
        self.put(LOGGER_AT, &logger);
        self.put(STATE_AT, &IS_COMPLETE.to_le_bytes());
        self.put(KIND_AT, &kind.to_le_bytes());
        self.bytes.resize(self.len, FILLER);
        self.bytes
    }
}
