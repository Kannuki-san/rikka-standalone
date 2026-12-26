use rikka_nt_abi::{Guid, NtStatus};

use crate::cpu::User;
use crate::hardware::PropertyKey;
use crate::process::Process;

#[derive(Debug)]
pub(super) struct Input<'a> {
    bytes: &'a [u8],
    at: usize,
    is_narrow: bool,
}

fn until_zero(units: &[u16]) -> &[u16] {
    let end = units.iter().position(|unit| *unit == 0);
    &units[..end.unwrap_or(units.len())]
}

impl<'a> Input<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            at: 0,
            is_narrow: Process::current().narrow.is_some(),
        }
    }

    fn take<const N: usize>(&mut self, alignment: usize) -> Result<[u8; N], NtStatus> {
        let start = self.at.next_multiple_of(alignment);
        let taken = self.bytes.get(start..).and_then(<[u8]>::first_chunk);
        self.at = start + N;
        taken.copied().ok_or(NtStatus::INVALID_PARAMETER)
    }

    pub(super) fn byte(&mut self) -> Result<u8, NtStatus> {
        self.take::<1>(1).map(|[byte]| byte)
    }

    pub(super) fn half(&mut self) -> Result<u16, NtStatus> {
        self.take(2).map(u16::from_le_bytes)
    }

    pub(super) fn word(&mut self) -> Result<u32, NtStatus> {
        self.take(4).map(u32::from_le_bytes)
    }

    pub(super) fn id(&mut self) -> Result<Guid, NtStatus> {
        self.take(4).map(Guid)
    }

    pub(super) fn property(&mut self) -> Result<PropertyKey, NtStatus> {
        self.take(4).map(PropertyKey::from_bytes)
    }

    fn pointer(&mut self) -> Result<u64, NtStatus> {
        if self.is_narrow {
            self.word().map(u64::from)
        } else {
            self.take(8).map(u64::from_le_bytes)
        }
    }

    pub(super) fn contents(&mut self) -> Result<Vec<u8>, NtStatus> {
        let address = self.pointer()?;
        let len = self.word()?;
        if address == 0 {
            return Ok(Vec::new());
        }
        User::<u8>::new(address).read_all(len as usize)
    }

    pub(super) fn text(&mut self) -> Result<Option<String>, NtStatus> {
        let bytes = self.contents()?;
        if bytes.is_empty() {
            return Ok(None);
        }
        let (pairs, _) = bytes.as_chunks();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        String::from_utf16(until_zero(&units))
            .map(Some)
            .map_err(|_| NtStatus::INVALID_PARAMETER)
    }

    pub(super) fn name(&mut self) -> Result<String, NtStatus> {
        self.text()?.ok_or(NtStatus::INVALID_PARAMETER)
    }

    pub(super) fn skip(&mut self) -> Result<(), NtStatus> {
        self.word().map(drop)
    }
}
