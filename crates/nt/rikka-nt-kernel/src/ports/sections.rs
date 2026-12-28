use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_abi::memory::PAGE_SIZE;
use rikka_nt_shared::Mutex;

use super::{Attached, Message};
use crate::memory::{AddressSpace, Placement, Protect};
use crate::objects::{Object, Section};

#[derive(Debug)]
pub(crate) struct PortSection {
    pub(crate) handle: u64,
    object: Arc<Object>,
    len: u64,
    used: Mutex<BTreeMap<u64, u64>>,
}

#[derive(Debug)]
pub(crate) struct Region {
    section: Arc<PortSection>,
    offset: u64,
    pub(crate) len: u64,
}

impl Drop for Region {
    fn drop(&mut self) {
        self.section.used.lock().remove(&self.offset);
    }
}

impl PortSection {
    pub(crate) fn new(object: Arc<Object>, len: u64) -> Result<Arc<Self>, NtStatus> {
        static LAST: AtomicU64 = AtomicU64::new(0);
        const STEP: u64 = 0x10;
        object.expect::<Section>()?;
        Ok(Arc::new(Self {
            handle: (LAST.fetch_add(1, Ordering::Relaxed) + 1) * STEP,
            object,
            len,
            used: Mutex::default(),
        }))
    }

    pub(crate) fn region(self: &Arc<Self>, len: u64) -> Result<Arc<Region>, NtStatus> {
        let len = if len == 0 { self.len } else { len };
        let len = len.next_multiple_of(PAGE_SIZE as u64);
        let mut used = self.used.lock();
        let mut offset = 0;
        for (&start, &taken) in used.iter() {
            if start - offset >= len {
                break;
            }
            offset = start + taken;
        }
        if offset + len > self.len {
            return Err(NtStatus::NO_MEMORY);
        }
        used.insert(offset, len);
        drop(used);
        Ok(Arc::new(Region {
            section: self.clone(),
            offset,
            len,
        }))
    }
}

#[derive(Debug, Default)]
pub(crate) struct Views {
    mapped: Mutex<BTreeMap<u64, Arc<Region>>>,
    received: Mutex<BTreeMap<u32, u64>>,
    kept: Mutex<BTreeMap<u32, Arc<Message>>>,
}

impl Views {
    pub(crate) fn map(&self, memory: &AddressSpace, region: Arc<Region>) -> Result<u64, NtStatus> {
        let section = region.section.object.expect::<Section>()?;
        let range = section.map(
            memory,
            Placement::ANYWHERE,
            region.offset,
            region.len as usize,
            Protect::READ_WRITE,
        )?;
        let base = range.start as u64;
        self.mapped.lock().insert(base, region);
        Ok(base)
    }

    pub(crate) fn get(&self, base: u64) -> Option<Arc<Region>> {
        self.mapped.lock().get(&base).cloned()
    }

    pub(crate) fn unmap(&self, memory: &AddressSpace, base: u64) -> Result<(), NtStatus> {
        let region = self
            .mapped
            .lock()
            .remove(&base)
            .ok_or(NtStatus::INVALID_PARAMETER)?;
        memory.unmap(base as usize, false)?;
        drop(region);
        self.received.lock().retain(|_, address| *address != base);
        Ok(())
    }

    pub(crate) fn remember(&self, message: u32, base: u64) {
        self.received.lock().insert(message, base);
    }

    pub(crate) fn release(&self, memory: &AddressSpace, message: u32) -> Result<(), NtStatus> {
        let base = self.received.lock().remove(&message);
        base.map_or(Ok(()), |base| self.unmap(memory, base))
    }

    pub(crate) fn keep(&self, message: Arc<Message>) {
        self.kept.lock().insert(message.id, message);
    }

    pub(crate) fn object_of(&self, message: u32, index: usize) -> Option<Attached> {
        let mut kept = self.kept.lock();
        let known = kept.get(&message)?;
        let (object, count) = known.with_attachments(|given| {
            let object = given.objects.get(index).cloned();
            (object, given.objects.len())
        });
        if index + 1 == count {
            kept.remove(&message);
        }
        object
    }
}
