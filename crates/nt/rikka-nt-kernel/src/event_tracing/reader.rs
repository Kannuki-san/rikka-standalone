use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_abi::memory::PAGE_SIZE;

use super::collectors::{Collector, Found};
use crate::cpu::{User, copy_out};
use crate::memory::Protect;
use crate::narrow::Width;
use crate::objects::{Event, Object};
use crate::process::Process;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub(crate) space: u64,
    pub(crate) len: usize,
    pub(crate) taken: u64,
    pub(crate) list: u64,
    pub(crate) count: u64,
    pub(crate) lost: u64,
}

#[derive(Debug)]
struct Reader {
    collector: Arc<Collector>,
    number: u64,
    place: Place,
    arrived: Arc<Object>,
    left: Arc<Object>,
}

#[derive(Debug)]
pub(crate) struct Connection(Arc<Reader>);

const LINK_AT: u64 = 0x20;

fn add(at: u64, count: u32) -> Result<(), NtStatus> {
    User::<u32>::new(at).read()?;
    unsafe { AtomicU32::from_ptr(at as *mut u32) }.fetch_add(count, Ordering::AcqRel);
    Ok(())
}

impl Place {
    fn claim(&self, len: usize) -> Result<Option<u64>, NtStatus> {
        const BITS: usize = u32::BITS as usize;
        let pages = self.len / PAGE_SIZE;
        let wanted = len.div_ceil(PAGE_SIZE);
        let taken = User::<u32>::new(self.taken);
        let bits = taken.read_all(pages.div_ceil(BITS))?;
        let is_taken = |page: usize| bits[page / BITS] >> (page % BITS) & 1 != 0;
        let mut run = 0;
        let last = (0..pages).find(|page| {
            run = if is_taken(*page) { 0 } else { run + 1 };
            run == wanted
        });
        let Some(last) = last else {
            return Ok(None);
        };
        let first = last + 1 - wanted;
        for page in first..=last {
            let word = taken.at(page / BITS).address();
            unsafe { AtomicU32::from_ptr(word as *mut u32) }
                .fetch_or(1 << (page % BITS), Ordering::AcqRel);
        }
        Ok(Some(self.space + (first * PAGE_SIZE) as u64))
    }

    fn link(&self, buffer: u64) -> Result<(), NtStatus> {
        let link = buffer + LINK_AT;
        let width = Width::of_process();
        width.read(self.list)?;
        match width {
            Width::Wide => {
                let head = unsafe { AtomicU64::from_ptr(self.list as *mut u64) };
                let mut before = head.load(Ordering::Acquire);
                loop {
                    width.write(link, before)?;
                    match head.compare_exchange(before, link, Ordering::AcqRel, Ordering::Acquire) {
                        Ok(_) => return Ok(()),
                        Err(now) => before = now,
                    }
                }
            }
            Width::Narrow => {
                let head = unsafe { AtomicU32::from_ptr(self.list as *mut u32) };
                let mut before = head.load(Ordering::Acquire);
                loop {
                    width.write(link, before.into())?;
                    let own = link as u32;
                    match head.compare_exchange(before, own, Ordering::AcqRel, Ordering::Acquire) {
                        Ok(_) => return Ok(()),
                        Err(now) => before = now,
                    }
                }
            }
        }
    }
}

impl Reader {
    fn deliver(&self, buffer: &[u8]) -> Result<bool, NtStatus> {
        let Some(at) = self.place.claim(buffer.len())? else {
            return Ok(false);
        };
        let range = at as usize..at as usize + buffer.len().next_multiple_of(PAGE_SIZE);
        Process::current()
            .memory
            .commit(range, Protect::READ_WRITE)?;
        copy_out(at, buffer)?;
        self.place.link(at)?;
        add(self.place.count, 1)?;
        self.arrived.expect::<Event>()?.set()?;
        Ok(true)
    }

    fn run(&self) -> Result<(), NtStatus> {
        loop {
            match self.collector.take(self.number) {
                Found::Events { full, lost_before } => {
                    if lost_before != 0 {
                        add(self.place.lost, lost_before)?;
                    }
                    if !self.deliver(&full)? {
                        self.collector.put_back(self.number, full);
                    }
                }
                Found::Nothing => self.collector.flush(),
                Found::End => break,
            }
        }
        self.left.expect::<Event>()?.set().map(drop)
    }
}

impl Connection {
    pub(crate) fn open(
        collector: Arc<Collector>,
        place: Place,
        arrived: Arc<Object>,
        left: Arc<Object>,
    ) -> Result<Self, NtStatus> {
        arrived.expect::<Event>()?;
        left.expect::<Event>()?;
        let reader = Arc::new(Reader {
            number: collector.add_reader(),
            collector,
            place,
            arrived,
            left,
        });
        let served = reader.clone();
        let thread = std::thread::Builder::new().name("rikka-nt-events".into());
        rikka_nt_shared::spawn(thread, move || {
            if let Err(status) = served.run() {
                tracing::warn!(%status, "failed to hand on events");
            }
        })
        .map_err(|_| NtStatus::INSUFFICIENT_RESOURCES)?;
        Ok(Self(reader))
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.collector.remove_reader(self.0.number);
    }
}
