use std::collections::{HashMap, VecDeque};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::files::Errand;
use crate::heap::Private;
use crate::lock::Mutex;
use crate::worker::Worker;

const MOST: usize = 1 << 18;
const REMEMBERED: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    index: u32,
    generation: u32,
}

struct Slot {
    generation: AtomicU32,
    owner: AtomicU32,
    is_kept: AtomicBool,
}

#[derive(Default)]
struct Free {
    indices: Vec<u32>,
    next: u32,
}

struct Table {
    slots: Box<[Slot]>,
    free: Mutex<Free>,
    dropped: Mutex<VecDeque<Key>>,
    dropped_count: AtomicU64,
    workers: Mutex<HashMap<u32, Arc<Worker>>>,
}

static TABLE: OnceLock<&'static Table> = OnceLock::new();
static LOCAL: OnceLock<Box<[AtomicU64]>> = OnceLock::new();
static SEEN: AtomicU64 = AtomicU64::new(0);

fn table() -> &'static Table {
    TABLE.get_or_init(|| {
        let _shared = Private::leave();
        Box::leak(Box::new(Table {
            slots: (0..MOST)
                .map(|_| Slot {
                    generation: AtomicU32::new(0),
                    owner: AtomicU32::new(0),
                    is_kept: AtomicBool::new(false),
                })
                .collect(),
            free: Mutex::default(),
            dropped: Mutex::new(VecDeque::with_capacity(REMEMBERED)),
            dropped_count: AtomicU64::new(0),
            workers: Mutex::default(),
        }))
    })
}

fn local() -> &'static [AtomicU64] {
    LOCAL.get_or_init(|| {
        let _private = Private::enter();
        (0..MOST).map(|_| AtomicU64::new(0)).collect()
    })
}

/// Makes what all processes share, before the first of them splits off.
pub fn prepare() {
    table();
    local();
}

/// Starts the thread that hands files of this process to others.
pub fn join() -> io::Result<()> {
    const NAME: &str = "rikka-nt-files";
    let worker = Worker::start(NAME)?;
    let _shared = Private::leave();
    table().workers.lock().insert(std::process::id(), worker);
    Ok(())
}

pub(crate) fn process_left(process: u32) {
    let worker = table().workers.lock().remove(&process);
    if let Some(worker) = worker {
        worker.retire();
    }
}

fn close_entry(entry: u64) {
    let number = entry as u32;
    if number != 0 {
        drop(unsafe { OwnedFd::from_raw_fd(number as i32 - 1) });
    }
}

impl Key {
    pub(crate) fn to_bytes(self) -> [u8; 8] {
        (u64::from(self.generation) << 32 | u64::from(self.index)).to_le_bytes()
    }

    pub(crate) fn from_bytes(bytes: [u8; 8]) -> Self {
        let both = u64::from_le_bytes(bytes);
        Self {
            index: both as u32,
            generation: (both >> 32) as u32,
        }
    }

    fn slot(self) -> &'static Slot {
        &table().slots[self.index as usize]
    }

    fn is_current(self) -> bool {
        self.slot().generation.load(Ordering::Acquire) == self.generation
    }

    fn local(self) -> Option<i32> {
        let entry = local()[self.index as usize].load(Ordering::Acquire);
        ((entry >> 32) as u32 == self.generation && entry as u32 != 0)
            .then(|| entry as u32 as i32 - 1)
    }

    fn set_local(self, file: OwnedFd) {
        let entry = self.entry(file.into_raw_fd());
        close_entry(local()[self.index as usize].swap(entry, Ordering::AcqRel));
    }

    fn adopt(self, file: OwnedFd) -> i32 {
        let place = &local()[self.index as usize];
        let entry = self.entry(file.as_raw_fd());
        loop {
            let before = place.load(Ordering::Acquire);
            if let Some(number) = self.local() {
                return number;
            }
            let swapped =
                place.compare_exchange(before, entry, Ordering::AcqRel, Ordering::Acquire);
            if swapped.is_ok() {
                close_entry(before);
                return file.into_raw_fd();
            }
        }
    }

    fn drop_local(self) {
        let place = &local()[self.index as usize];
        let before = place.load(Ordering::Acquire);
        let is_own = (before >> 32) as u32 == self.generation;
        if is_own
            && place
                .compare_exchange(before, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            close_entry(before);
        }
    }

    fn entry(self, number: i32) -> u64 {
        u64::from(self.generation) << 32 | (number as u64 + 1)
    }

    fn keep(self) -> io::Result<()> {
        let slot = self.slot();
        let Some(file) = self
            .local()
            .filter(|_| !slot.is_kept.load(Ordering::Acquire))
        else {
            return Ok(());
        };
        let file = unsafe { BorrowedFd::borrow_raw(file) };
        Errand::Keep(self).run(Some(file))?;
        slot.is_kept.store(true, Ordering::Release);
        Ok(())
    }

    #[cold]
    fn import(self) -> io::Result<i32> {
        let missing = || io::Error::from(io::ErrorKind::NotFound);
        let slot = self.slot();
        if !slot.is_kept.load(Ordering::Acquire) {
            let owner = slot.owner.load(Ordering::Acquire);
            let worker = table().workers.lock().get(&owner).cloned();
            let given = worker.and_then(|worker| worker.run(move || self.keep()));
            let is_left_behind = || slot.is_kept.load(Ordering::Acquire);
            match given {
                Some(given) => given?,
                None if is_left_behind() => {}
                None => return Err(missing()),
            }
        }
        let file = Errand::Fetch(self).run(None)?;
        catch_up();
        Ok(self.adopt(file.ok_or_else(missing)?))
    }
}

pub(crate) fn catch_up() {
    for_dropped(&SEEN, |key| {
        key.drop_local();
    });
}

pub(crate) fn for_dropped(seen: &AtomicU64, mut each: impl FnMut(Key)) {
    let table = table();
    let count = table.dropped_count.load(Ordering::Acquire);
    let seen = seen.swap(count, Ordering::AcqRel);
    if seen >= count {
        return;
    }
    let missed = (count - seen).min(REMEMBERED as u64) as usize;
    let _private = Private::enter();
    let keys: Vec<Key> = {
        let dropped = table.dropped.lock();
        dropped.iter().rev().take(missed).copied().collect()
    };
    keys.into_iter().for_each(&mut each);
}

/// A file that goes along with a process that splits off, which becomes its
/// maker.
#[derive(Clone, Copy, Debug)]
pub struct Carried(Key);

impl Carried {
    pub(crate) fn give_to(self, process: u32) {
        let own = std::process::id();
        let owner = &self.0.slot().owner;
        let _ = owner.compare_exchange(own, process, Ordering::AcqRel, Ordering::Relaxed);
        self.0.drop_local();
    }
}

/// A file every process of the session can use, for as long as any holds
/// this.
#[derive(Debug)]
pub struct Descriptor(Key);

impl Descriptor {
    pub fn new(file: OwnedFd) -> Self {
        let table = table();
        catch_up();
        let index = {
            let mut free = table.free.lock();
            free.indices.pop().unwrap_or_else(|| {
                free.next += 1;
                free.next - 1
            })
        };
        let slot = &table.slots[index as usize];
        slot.owner.store(std::process::id(), Ordering::Relaxed);
        slot.is_kept.store(false, Ordering::Relaxed);
        let key = Key {
            index,
            generation: slot.generation.load(Ordering::Acquire),
        };
        key.set_local(file);
        Self(key)
    }

    /// The file as one that goes along with a new process.
    pub fn carried(&self) -> Carried {
        Carried(self.0)
    }

    pub(crate) fn mark_kept(&self) -> Key {
        self.0.slot().is_kept.store(true, Ordering::Release);
        self.0
    }

    /// Has the server keep the file, so that it is there even if this process
    /// ends without a word.
    pub fn leave_copy(&self) -> io::Result<()> {
        self.0.keep()
    }

    /// The file as this process has it.
    pub fn get(&self) -> io::Result<BorrowedFd<'_>> {
        let number = match self.0.local() {
            Some(number) => number,
            None => self.0.import()?,
        };
        Ok(unsafe { BorrowedFd::borrow_raw(number) })
    }
}

fn placeholder() -> BorrowedFd<'static> {
    static NOTHING: OnceLock<OwnedFd> = OnceLock::new();
    NOTHING
        .get_or_init(|| {
            use rustix::fs::{Mode, OFlags};
            let flags = OFlags::PATH | OFlags::CLOEXEC;
            rustix::fs::open("/", flags, Mode::empty()).unwrap_or_else(|_| std::process::abort())
        })
        .as_fd()
}

impl AsFd for Descriptor {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.get().unwrap_or_else(|error| {
            tracing::error!("lost a file of another process: {error}");
            placeholder()
        })
    }
}

impl From<OwnedFd> for Descriptor {
    fn from(file: OwnedFd) -> Self {
        Self::new(file)
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        let table = table();
        let key = self.0;
        let slot = key.slot();
        let is_kept = slot.is_kept.load(Ordering::Acquire);
        key.drop_local();
        slot.generation.fetch_add(1, Ordering::AcqRel);
        if is_kept {
            let _shared = Private::leave();
            let mut dropped = table.dropped.lock();
            if dropped.len() == REMEMBERED {
                dropped.pop_front();
            }
            dropped.push_back(key);
            drop(dropped);
            table.dropped_count.fetch_add(1, Ordering::AcqRel);
            let _ = Errand::Forget.run(None);
        }
        let _shared = Private::leave();
        table.free.lock().indices.push(key.index);
    }
}

/// Gives the server every file this process made that others may still need,
/// before it ends.
pub fn leave() {
    let own = std::process::id();
    let made = table().free.lock().next;
    for index in 0..made {
        let slot = &table().slots[index as usize];
        let key = Key {
            index,
            generation: slot.generation.load(Ordering::Acquire),
        };
        if slot.owner.load(Ordering::Relaxed) == own
            && key.local().is_some()
            && key.is_current()
            && let Err(error) = key.keep()
        {
            tracing::warn!("failed to leave a file behind: {error}");
        }
    }
}
