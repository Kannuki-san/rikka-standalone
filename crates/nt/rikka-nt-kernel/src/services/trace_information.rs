use std::sync::Arc;

use rikka_nt_abi::NtStatus;

use super::arguments::{DONE, Reply};
use super::fields::Fields;
use crate::cpu::User;
use crate::descriptor::Parts;
use crate::event_tracing::Collector;
use crate::security::{Sid, trace_access};
use crate::session::Session;

mod class {
    pub(super) const KERNEL_VERSION: u32 = 0;
    pub(super) const GROUP_MASKS: u32 = 1;
    pub(super) const PERFORMANCE: u32 = 2;
    pub(super) const PROFILE_INTERVAL: u32 = 3;
    pub(super) const SECURITY: u32 = 4;
    pub(super) const STACK_TRACING: u32 = 6;
}

const HANDLE_AT: usize = 8;

fn collector(from: User<u8>, len: u32) -> Result<Arc<Collector>, NtStatus> {
    if (len as usize) < HANDLE_AT + size_of::<u64>() {
        return Err(NtStatus::INFO_LENGTH_MISMATCH);
    }
    let handle = from.byte_offset(HANDLE_AT).cast::<u64>().read()?;
    let collectors = &Session::current().tracing.collectors;
    collectors
        .numbered(handle as u16)
        .ok_or(NtStatus::INVALID_PARAMETER)
}

pub(super) fn query(to: User<u8>, len: u32, returned: User<u32>) -> Reply {
    const VERSION: u32 = 0x55;
    const INTERVAL: u32 = 10_000;
    if (len as usize) < size_of::<u32>() {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let class = to.cast::<u32>().read()?;
    let fields = match class {
        class::KERNEL_VERSION => Fields::default().half(class).half(VERSION),
        class::GROUP_MASKS => {
            collector(to, len)?;
            return Err(NtStatus::INVALID_PARAMETER);
        }
        class::PERFORMANCE => {
            let collectors = Session::current().tracing.collectors.all();
            let written = collectors.iter().map(|collector| collector.written_len());
            Fields::default().half(class).half(0).word(written.sum())
        }
        class::PROFILE_INTERVAL => Fields::default().half(class).half(INTERVAL),
        class::SECURITY => {
            const WANTED_AT: usize = 4;
            let collector = collector(to, len)?;
            let wanted = to.byte_offset(WANTED_AT).cast().read()?;
            let owner = Sid::administrators();
            let access = Parts::usual(&owner, &Sid::system(), trace_access());
            Fields::default()
                .half(class)
                .half(wanted)
                .word(collector.number.into())
                .bytes(&access.encode(wanted))
        }
        class::STACK_TRACING => Fields::default()
            .half(class)
            .half(0)
            .word(collector(to, len)?.number.into()),
        class => {
            tracing::debug!(class, len, "unknown information of tracing");
            return Err(NtStatus::INVALID_INFO_CLASS);
        }
    };
    let bytes = fields.into_bytes();
    if let Some(returned) = returned.given() {
        returned.write(bytes.len() as u32)?;
    }
    if (len as usize) < bytes.len() {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    to.write_all(&bytes)?;
    DONE
}
