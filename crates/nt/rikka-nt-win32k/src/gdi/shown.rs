use std::sync::Mutex;

use rikka_nt_abi::NtStatus;
use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{Protect, User, allocate, copy_out, process_id};

#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub(super) enum PartKind {
    DeviceContext,
    Region,
}

const KINDS: usize = 2;

impl PartKind {
    const fn len(self) -> usize {
        match self {
            Self::DeviceContext => super::dc::attributes::LEN,
            Self::Region => 0x20,
        }
    }
}

static FREE: [Mutex<Vec<u64>>; KINDS] = [const { Mutex::new(Vec::new()) }; KINDS];

#[derive(Debug)]
pub(super) struct ShownPart {
    address: u64,
    kind: PartKind,
    process: u32,
}

impl ShownPart {
    pub(super) fn new(kind: PartKind) -> Result<Self, NtStatus> {
        const CHUNK_LEN: usize = 0x1_0000;
        let mut free = FREE[kind as usize]
            .lock()
            .map_err(|_| NtStatus::UNSUCCESSFUL)?;
        if free.is_empty() {
            let chunk = allocate(CHUNK_LEN, Protect::READ_WRITE)?;
            free.extend(chunk.step_by(kind.len()).rev().map(|at| at as u64));
        }
        let address = free.pop().ok_or(NtStatus::NO_MEMORY)?;
        copy_out(address, &vec![0; kind.len()])?;
        Ok(Self {
            address,
            kind,
            process: process_id(),
        })
    }

    pub(super) fn address(&self) -> u64 {
        self.address
    }

    pub(super) fn is_here(&self) -> bool {
        self.process == process_id()
    }

    pub(super) fn field<T: Plain>(&self, offset: usize) -> User<T> {
        User::new(self.address + offset as u64)
    }
}

impl Drop for ShownPart {
    fn drop(&mut self) {
        if self.is_here()
            && let Ok(mut free) = FREE[self.kind as usize].lock()
        {
            free.push(self.address);
        }
    }
}
