use std::sync::{Mutex, MutexGuard, PoisonError};

use kvm_bindings::kvm_userspace_memory_region;
use kvm_ioctls::VmFd;
use rikka_nt_ring0_abi::PAGE_LEN;

use crate::error::failed_to;
use crate::{Error, Result};

const FIRST_SLOT: u32 = 2;
const FIRST: u64 = 64 << 30;
const ROOM: u64 = 1 << 30;
const MOST: usize = 400;

#[derive(Debug)]
pub(crate) struct Attached(Mutex<Vec<Option<(u64, u64)>>>);

impl Attached {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn places(&self) -> MutexGuard<'_, Vec<Option<(u64, u64)>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(vm: &VmFd, index: usize, address: u64, len: u64) -> Result<()> {
        let region = kvm_userspace_memory_region {
            slot: FIRST_SLOT + index as u32,
            flags: 0,
            guest_phys_addr: FIRST + index as u64 * ROOM,
            memory_size: len,
            userspace_addr: address,
        };
        unsafe { vm.set_user_memory_region(region) }.map_err(failed_to("attach memory"))
    }

    pub(crate) fn add(&self, vm: &VmFd, address: u64, len: u64) -> Result<u64> {
        let len = len.next_multiple_of(PAGE_LEN);
        if len > ROOM {
            return Err(Error::MemoryFull);
        }
        let mut places = self.places();
        let free = places.iter().position(Option::is_none);
        let index = free.unwrap_or(places.len());
        if index >= MOST {
            return Err(Error::MemoryFull);
        }
        Self::change(vm, index, address, len)?;
        if index == places.len() {
            places.push(None);
        }
        places[index] = Some((address, len));
        Ok(FIRST + index as u64 * ROOM)
    }

    pub(crate) fn remove(&self, vm: &VmFd, physical: u64) -> Result<(u64, u64)> {
        let index = physical.checked_sub(FIRST).map(|at| (at / ROOM) as usize);
        let mut places = self.places();
        let place = index.and_then(|index| places.get_mut(index));
        let found = place.and_then(Option::take);
        let found = found.ok_or(Error::Address(physical))?;
        Self::change(vm, index.unwrap_or_default(), found.0, 0)?;
        Ok(found)
    }
}
