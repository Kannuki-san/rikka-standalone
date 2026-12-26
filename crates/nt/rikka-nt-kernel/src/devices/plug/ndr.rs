use rikka_nt_abi::{Guid, NtStatus};

const DAMAGED: NtStatus = NtStatus::INVALID_PARAMETER;
const COMMON_HEADER: [u8; 8] = [1, 0x10, 8, 0, 0xcc, 0xcc, 0xcc, 0xcc];
const BLOCK: usize = 8;

#[derive(Debug)]
pub(super) struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Result<Self, NtStatus> {
        const HEADERS_LEN: usize = 16;
        let is_known = bytes.starts_with(&COMMON_HEADER[..4]) && bytes.len() >= HEADERS_LEN;
        if !is_known {
            return Err(DAMAGED);
        }
        Ok(Self {
            bytes: &bytes[HEADERS_LEN..],
            at: 0,
        })
    }

    pub(super) fn word(&mut self) -> Result<u32, NtStatus> {
        self.at = self.at.next_multiple_of(4);
        let word = self.bytes.get(self.at..).and_then(<[u8]>::first_chunk);
        self.at += 4;
        word.map(|word| u32::from_le_bytes(*word)).ok_or(DAMAGED)
    }

    pub(super) fn has_target(&mut self) -> Result<bool, NtStatus> {
        self.word().map(|number| number != 0)
    }

    pub(super) fn bytes(&mut self, len: usize) -> Result<&'a [u8], NtStatus> {
        let end = self.at.checked_add(len).ok_or(DAMAGED)?;
        let bytes = self.bytes.get(self.at..end).ok_or(DAMAGED)?;
        self.at = end;
        Ok(bytes)
    }

    pub(super) fn id(&mut self) -> Result<Guid, NtStatus> {
        self.at = self.at.next_multiple_of(4);
        let bytes = self.bytes(size_of::<Guid>())?;
        bytes.try_into().map(Guid).map_err(|_| DAMAGED)
    }

    pub(super) fn array(&mut self, size: usize) -> Result<&'a [u8], NtStatus> {
        let count = self.word()? as usize;
        self.bytes(count.checked_mul(size).ok_or(DAMAGED)?)
    }

    pub(super) fn text(&mut self) -> Result<String, NtStatus> {
        let (_room, _start) = (self.word()?, self.word()?);
        let len = self.word()? as usize;
        let bytes = self.bytes(len.checked_mul(2).ok_or(DAMAGED)?)?;
        let text = crate::text::from_utf16_bytes(bytes)?;
        Ok(text.trim_end_matches('\0').to_owned())
    }
}

#[derive(Debug, Default)]
pub(super) struct Writer {
    bytes: Vec<u8>,
    pointers: u32,
}

impl Writer {
    fn align(&mut self) {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
    }

    pub(super) fn word(&mut self, word: u32) {
        self.align();
        self.bytes.extend(word.to_le_bytes());
    }

    pub(super) fn bytes(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
    }

    pub(super) fn pointer(&mut self, has_target: bool) {
        const FIRST: u32 = 0x0002_0000;
        if has_target {
            self.word(FIRST + self.pointers * 4);
            self.pointers += 1;
        } else {
            self.word(0);
        }
    }

    pub(super) fn text(&mut self, text: &str) {
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let len = units.len() as u32;
        for word in [len, 0, len] {
            self.word(word);
        }
        self.bytes(
            &units
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
    }

    pub(super) fn into_part(mut self) -> Vec<u8> {
        self.bytes
            .resize(self.bytes.len().next_multiple_of(BLOCK), 0);
        let mut part = (self.bytes.len() as u64).to_le_bytes().to_vec();
        part.append(&mut self.bytes);
        part
    }
}

pub(super) const STREAM_START: [u8; 8] = COMMON_HEADER;
