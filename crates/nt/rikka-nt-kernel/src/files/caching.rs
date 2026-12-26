use std::sync::Arc;

use rikka_nt_abi::NtStatus;

use crate::io::Request;
use crate::services::Fields;

const READS: u32 = 0x1;
const HANDLES: u32 = 0x2;
const WRITES: u32 = 0x4;
const VERSION: u16 = 1;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Wish {
    level: u32,
}

impl Wish {
    pub(crate) fn read(input: &[u8]) -> Result<Self, NtStatus> {
        const IS_REQUEST: u32 = 0x1;
        let (halves, _) = input.as_chunks();
        let [_, level, flags] = *halves.first_chunk().ok_or(NtStatus::INVALID_PARAMETER)?;
        let [level, flags] = [level, flags].map(u32::from_le_bytes);
        match level {
            _ if flags & IS_REQUEST == 0 => Err(NtStatus::INVALID_PARAMETER),
            READS | 0x3 => Ok(Self { level }),
            _ if level & !(READS | HANDLES | WRITES) == 0 => Err(NtStatus::OPLOCK_NOT_GRANTED),
            _ => Err(NtStatus::INVALID_PARAMETER),
        }
    }
}

#[derive(Debug)]
pub(super) struct Cache {
    pub(super) owner: u64,
    wish: Wish,
    request: Arc<Request>,
}

impl Cache {
    pub(super) fn new(owner: u64, wish: Wish, request: &Arc<Request>) -> Self {
        Self {
            owner,
            wish,
            request: request.clone(),
        }
    }

    pub(super) fn end(self, access: u32, sharing: u32) {
        const LEN: u16 = 24;
        if !self.request.claim() {
            return;
        }
        let told = Fields::default()
            .short(VERSION)
            .short(LEN)
            .half(self.wish.level)
            .half(0)
            .half(0)
            .half(access)
            .half(sharing);
        self.request.complete(NtStatus::SUCCESS, &told.into_bytes());
    }
}
