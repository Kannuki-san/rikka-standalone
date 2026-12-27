use rikka_nt_abi::{Handle, NtStatus};
use rikka_nt_machine::Machine;
use rikka_nt_ring0_abi::{TRACE_HEAD_LEN, TracedEvent};

use super::host::failed;
use crate::services::{DriverEvent, write_for_driver};

const NAME_LEN: usize = 16;
const PIECE_LEN: usize = 16;
const MOST_PIECES: usize = 128;

fn read<const LEN: usize>(machine: &Machine, address: u64) -> Result<[u8; LEN], NtStatus> {
    let bytes = machine.read(address, LEN).map_err(failed)?;
    bytes
        .first_chunk()
        .copied()
        .ok_or(NtStatus::ACCESS_VIOLATION)
}

pub(super) fn write(machine: &Machine, address: u64) -> Result<u64, NtStatus> {
    let [provider, process, thread, head, related, pieces, count] = machine
        .read_words::<{ size_of::<TracedEvent>() / size_of::<u64>() }>(address)
        .map_err(failed)?;
    let count = count as usize;
    if count > MOST_PIECES {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let described = machine.read(pieces, count * PIECE_LEN).map_err(failed)?;
    let mut gathered = Vec::with_capacity(count);
    for piece in described.as_chunks::<PIECE_LEN>().0 {
        let whole = u128::from_le_bytes(*piece);
        let (at, len, kind) = (whole as u64, (whole >> 64) as u32, (whole >> 96) as u32);
        gathered.push((kind, machine.read(at, len as usize).map_err(failed)?));
    }
    let related = match related {
        0 => None,
        related => Some(read::<NAME_LEN>(machine, related)?),
    };
    write_for_driver(DriverEvent {
        provider: Handle(provider),
        process: process as u32,
        thread: thread as u32,
        head: read::<TRACE_HEAD_LEN>(machine, head)?,
        related,
        pieces: gathered,
    })
    .map(|_| 0)
}
