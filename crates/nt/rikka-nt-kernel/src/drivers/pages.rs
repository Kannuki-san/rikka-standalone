use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use rikka_nt_abi::NtStatus;
use rikka_nt_machine::Machine;
use rikka_nt_ring0_abi::{MEMORY_BASE, MUST_SHARE, PAGE_LEN, program_page};
use rikka_nt_shared::{Descriptor, Private};
use rustix::fd::AsFd;

use super::host::failed;
use crate::memory::{Access, Page, Query};
use crate::process::Process;
use crate::session::Session;

const PAGE: usize = PAGE_LEN as usize;
const MOST_PAGES: u64 = 0x1_0000;

#[derive(Clone, Copy, Debug)]
struct Shared {
    physical: u64,
    is_taken: bool,
}

#[derive(Debug, Default)]
struct Known {
    pages: BTreeMap<(u32, u64), Shared>,
    held: HashMap<u64, u32>,
    left_over: HashSet<u64>,
}

static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();

fn known() -> MutexGuard<'static, Known> {
    let known = KNOWN.get_or_init(Mutex::default);
    known.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn process_of(id: u64) -> Result<Arc<Process>, NtStatus> {
    let found = Session::current().process_or_rest(id as u32);
    found.ok_or(NtStatus::INVALID_CID)
}

fn may(process: &Process, page: u64, access: Access) -> bool {
    match process.memory.query(page as usize) {
        Query::Used {
            page: Page::Committed(protect),
            ..
        } => !protect.is_guard() && protect.allows(access),
        _ => false,
    }
}

pub(super) fn bring(
    machine: &Machine,
    [id, page, spare, writes]: [u64; 4],
) -> Result<u64, NtStatus> {
    let shared = known().pages.get(&(id as u32, page)).copied();
    let process = {
        let _shared = Private::leave();
        process_of(id)?
    };
    let may = |access| {
        let _shared = Private::leave();
        may(&process, page, access)
    };
    if !may(if writes != 0 {
        Access::Write
    } else {
        Access::Read
    }) {
        return Err(NtStatus::ACCESS_VIOLATION);
    }
    if let Some(shared) = shared {
        let rights = if may(Access::Write) {
            program_page::WRITES
        } else {
            0
        };
        return Ok(shared.physical | program_page::IS_SHARED | rights);
    }
    if writes != 0 {
        return Err(NtStatus(MUST_SHARE));
    }
    let to = machine.memory().place(spare, PAGE);
    let to = to.ok_or(NtStatus::INVALID_PARAMETER)?;
    let to = unsafe { std::slice::from_raw_parts_mut(to.cast(), PAGE) };
    process.read_memory(page, to).map(|()| spare)
}

fn file_of(machine: &Machine) -> Result<Arc<Descriptor>, NtStatus> {
    static FILE: OnceLock<Arc<Descriptor>> = OnceLock::new();
    if let Some(file) = FILE.get() {
        return Ok(file.clone());
    }
    let file: OwnedFd = machine
        .memory()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|_| NtStatus::NO_MEMORY)?;
    let _shared = Private::leave();
    let made = Arc::new(Descriptor::new(file));
    Ok(FILE.get_or_init(|| made).clone())
}

pub(super) fn share(machine: &Machine, [id, start, len]: [u64; 3]) -> Result<u64, NtStatus> {
    if len / PAGE_LEN > MOST_PAGES {
        return Err(NtStatus::NO_MEMORY);
    }
    let file = file_of(machine)?;
    let id = id as u32;
    let missing: Vec<u64> = {
        let known = known();
        (start..start + len)
            .step_by(PAGE)
            .filter(|&page| !known.pages.contains_key(&(id, page)))
            .collect()
    };
    if missing.is_empty() {
        return Ok(0);
    }
    let mut taken = Vec::new();
    for &page in &missing {
        match machine.take(PAGE) {
            Ok(place) => taken.push((page, place - MEMORY_BASE)),
            Err(error) => {
                give_back_all(machine, &taken);
                return Err(failed(error));
            }
        }
    }
    let moved = {
        let _shared = Private::leave();
        let taken = taken.clone();
        process_of(id.into()).and_then(|process| {
            process.within(move |process| {
                let file = file.get().map_err(|_| NtStatus::NO_MEMORY)?;
                Ok(process.memory.share(&taken, file))
            })
        })
    };
    let moved = moved.inspect_err(|_| give_back_all(machine, &taken))?;
    let mut known = known();
    for (index, &(page, physical)) in taken.iter().enumerate() {
        if index < moved {
            let shared = Shared {
                physical,
                is_taken: true,
            };
            known.pages.insert((id, page), shared);
        } else {
            machine.give_back(MEMORY_BASE + physical);
        }
    }
    if moved == taken.len() {
        Ok(0)
    } else {
        Err(NtStatus::ACCESS_VIOLATION)
    }
}

fn give_back_all(machine: &Machine, taken: &[(u64, u64)]) {
    for (_, physical) in taken {
        machine.give_back(MEMORY_BASE + physical);
    }
}

pub(super) fn hold([id, page, writes]: [u64; 3]) -> Result<u64, NtStatus> {
    if writes != 0 {
        let _shared = Private::leave();
        if !may(&*process_of(id)?, page, Access::Write) {
            return Err(NtStatus::ACCESS_VIOLATION);
        }
    }
    let mut known = known();
    let shared = known.pages.get(&(id as u32, page)).copied();
    let physical = shared.ok_or(NtStatus::ACCESS_VIOLATION)?.physical;
    *known.held.entry(physical).or_default() += 1;
    Ok(physical)
}

pub(super) fn let_go(machine: &Machine, physical: u64) {
    let mut known = known();
    let Some(count) = known.held.get_mut(&physical) else {
        return;
    };
    *count -= 1;
    if *count == 0 {
        known.held.remove(&physical);
        if known.left_over.remove(&physical) {
            machine.give_back(MEMORY_BASE + physical);
        }
    }
}

pub(super) fn forget(machine: &Machine, id: u32, range: &Range<u64>) {
    let mut known = known();
    let keys = (id, range.start)..(id, range.end);
    let gone: Vec<_> = known.pages.range(keys).map(|(key, _)| *key).collect();
    for key in gone {
        let Some(shared) = known.pages.remove(&key).filter(|shared| shared.is_taken) else {
            continue;
        };
        if known.held.contains_key(&shared.physical) {
            known.left_over.insert(shared.physical);
        } else {
            machine.give_back(MEMORY_BASE + shared.physical);
        }
    }
}

pub(super) fn map_into(machine: &Machine, [id, frames, count]: [u64; 3]) -> Result<u64, NtStatus> {
    if count > MOST_PAGES {
        return Err(NtStatus::NO_MEMORY);
    }
    let file = file_of(machine)?;
    let bytes = machine.read(frames, count as usize * 8).map_err(failed)?;
    let (words, _) = bytes.as_chunks::<8>();
    let places: Vec<u64> = words
        .iter()
        .map(|word| u64::from_le_bytes(*word) * PAGE_LEN)
        .collect();
    if places.iter().any(|&place| place >= machine.memory().len()) {
        return Err(NtStatus::NOT_SUPPORTED);
    }
    let mapped = {
        let _shared = Private::leave();
        let places = places.clone();
        process_of(id)?.within(move |process| {
            let file = file.get().map_err(|_| NtStatus::NO_MEMORY)?;
            process.memory.map_scattered(&places, file)
        })?
    } as u64;
    let mut known = known();
    for (page, physical) in (mapped..).step_by(PAGE).zip(places) {
        let shared = Shared {
            physical,
            is_taken: false,
        };
        known.pages.insert((id as u32, page), shared);
    }
    Ok(mapped)
}

pub(super) fn unmap_from([id, address, _]: [u64; 3]) -> Result<u64, NtStatus> {
    let _shared = Private::leave();
    process_of(id)?.within(move |process| process.memory.unmap(address as usize, false))?;
    Ok(0)
}
