use rikka_nt_kernel::subsystem::process_id;

use crate::handles::{HandleKind, Handles};
use crate::heap::Heap;
use crate::session::DESKTOP_IDENTITY;
use crate::worlds::Worlds;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Procedure {
    pub(crate) address: u64,
    pub(crate) is_ansi: bool,
}

#[derive(Clone, Copy, Debug)]
struct Known {
    procedure: Procedure,
    process: u32,
    index: u32,
    at: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Procedures(Vec<Known>);

const IS_HANDLE: u64 = !0xffff;
const HANDLE_BITS: u64 = 0xffff_0000;

impl Procedures {
    pub(crate) fn behind(&self, value: u64) -> Option<Procedure> {
        if value & HANDLE_BITS != HANDLE_BITS {
            return None;
        }
        let index = value as u32 & 0xffff;
        let known = self.0.iter().find(|known| known.index == index)?;
        Some(known.procedure)
    }

    pub(crate) fn told(
        &mut self,
        (shared, desktop): (&Worlds, &Worlds),
        (handles, heap): (&mut Handles, &mut Heap),
        procedure: Procedure,
        is_ansi: bool,
    ) -> u64 {
        const LEN: usize = 0x20;
        const ADDRESS_AT: usize = 0x10;
        if procedure.is_ansi == is_ansi || procedure.address == 0 {
            return procedure.address;
        }
        let process = process_id();
        let is_it = |known: &&Known| known.process == process && known.procedure == procedure;
        if let Some(known) = self.0.iter().find(is_it) {
            return IS_HANDLE | u64::from(known.index);
        }
        let Some(at) = heap.allocate(LEN) else {
            return procedure.address;
        };
        desktop.clear(at, LEN);
        desktop.put(at + ADDRESS_AT, procedure.address);
        let kind = HandleKind::Procedure;
        let Some(handle) = handles.insert(shared, kind, at as u64, 0, DESKTOP_IDENTITY) else {
            heap.free(at);
            return procedure.address;
        };
        let index = handle & 0xffff;
        self.0.push(Known {
            procedure,
            process,
            index,
            at,
        });
        IS_HANDLE | u64::from(index)
    }

    pub(crate) fn forget_process(&mut self, heap: &mut Heap, process: u32) {
        self.0.retain(|known| {
            if known.process == process {
                heap.free(known.at);
            }
            known.process != process
        });
    }
}
