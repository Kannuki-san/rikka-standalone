use std::io;
use std::os::fd::AsFd as _;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use rikka_android_binder::ParcelFile;
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};

use crate::bell::{NOT_EMPTY, NOT_FULL, ring, wait};
use crate::descriptor::{Descriptor, Region};

const NAME: &str = "rikka-android-queue";
const COUNTER_LEN: usize = 8;
const READ: usize = 0;
const WRITTEN: usize = 1;
const ITEMS: usize = 2;
const BELL: usize = 3;

/// One end of a queue of items that all have the same length.
#[derive(Debug)]
pub struct Queue {
    memory: NonNull<u8>,
    len: usize,
    descriptor: Descriptor,
}

unsafe impl Send for Queue {}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

impl Queue {
    /// Makes a queue with room for a number of items.
    pub fn new(item_len: usize, count: usize) -> io::Result<Self> {
        let items = Region {
            offset: 2 * COUNTER_LEN,
            len: item_len * count,
        };
        let bell = Region {
            offset: (items.offset + items.len).next_multiple_of(COUNTER_LEN),
            len: size_of::<u32>(),
        };
        let counter = |index: usize| Region {
            offset: index * COUNTER_LEN,
            len: COUNTER_LEN,
        };
        let memory = memfd_create(NAME, MemfdFlags::CLOEXEC)?;
        ftruncate(&memory, (bell.offset + bell.len) as u64)?;
        Self::open(Descriptor {
            memory: ParcelFile(memory),
            regions: vec![counter(READ), counter(WRITTEN), items, bell],
            item_len,
        })
    }

    /// Opens the other end of a queue. One without a bell cannot be waited for.
    pub fn open(descriptor: Descriptor) -> io::Result<Self> {
        let [read, written, items, bell @ ..] = descriptor.regions.as_slice() else {
            return Err(invalid("queue has other parts"));
        };
        let has_counters = [read, written]
            .iter()
            .all(|region| region.len == COUNTER_LEN && region.offset.is_multiple_of(COUNTER_LEN));
        let is_whole = descriptor.item_len > 0
            && items.len >= descriptor.item_len
            && items.len.is_multiple_of(descriptor.item_len);
        let can_ring = bell
            .iter()
            .all(|bell| bell.len == size_of::<u32>() && bell.offset.is_multiple_of(bell.len));
        if !has_counters || !is_whole || !can_ring || bell.len() > 1 {
            return Err(invalid("queue is laid out in another way"));
        }
        let ends = descriptor
            .regions
            .iter()
            .map(|region| region.offset.checked_add(region.len));
        let len = ends
            .max()
            .flatten()
            .ok_or_else(|| invalid("queue is too long"))?;
        if rustix::fs::fstat(&descriptor.memory.0)?.st_size < len as i64 {
            return Err(invalid("queue is longer than its memory"));
        }
        let memory = unsafe {
            mmap(
                ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                descriptor.memory.0.as_fd(),
                0,
            )
        }?;
        Ok(Self {
            memory: NonNull::new(memory.cast()).ok_or_else(|| invalid("queue has no memory"))?,
            len,
            descriptor,
        })
    }

    /// What another process opens this queue with.
    #[must_use]
    pub fn descriptor(&self) -> Descriptor {
        self.descriptor.clone()
    }

    fn counter(&self, index: usize) -> &AtomicU64 {
        let place = unsafe { self.memory.add(self.descriptor.regions[index].offset) };
        unsafe { AtomicU64::from_ptr(place.as_ptr().cast()) }
    }

    fn bell(&self) -> Option<&AtomicU32> {
        let bell = self.descriptor.regions.get(BELL)?;
        let place = unsafe { self.memory.add(bell.offset) };
        Some(unsafe { AtomicU32::from_ptr(place.as_ptr().cast()) })
    }

    fn wait(&self, bit: u32, patience: Option<Duration>) -> bool {
        self.bell().is_some_and(|bell| wait(bell, bit, patience))
    }

    fn ring(&self, bit: u32) {
        if let Some(bell) = self.bell() {
            ring(bell, bit);
        }
    }

    /// The bytes that wait to be read. The other end may be broken, so that they
    /// are never more than there is room for.
    #[must_use]
    pub fn readable(&self) -> usize {
        let written = self.counter(WRITTEN).load(Ordering::Acquire);
        let read = self.counter(READ).load(Ordering::Acquire);
        (written.wrapping_sub(read) as usize).min(self.capacity())
    }

    /// The bytes that may be written.
    #[must_use]
    pub fn writable(&self) -> usize {
        self.capacity() - self.readable()
    }

    /// The bytes there is room for.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.descriptor.regions[ITEMS].len
    }

    fn parts(&self, position: u64, len: usize) -> [(NonNull<u8>, usize); 2] {
        let capacity = self.capacity();
        let at = (position % capacity as u64) as usize;
        let first = len.min(capacity - at);
        let start = unsafe { self.memory.add(self.descriptor.regions[ITEMS].offset) };
        [(unsafe { start.add(at) }, first), (start, len - first)]
    }

    /// Reads whole items into all of `bytes`, or nothing if there are too few.
    pub fn read(&mut self, bytes: &mut [u8]) -> bool {
        if self.readable() < bytes.len() {
            return false;
        }
        let position = self.counter(READ).load(Ordering::Relaxed);
        let mut at = 0;
        for (from, len) in self.parts(position, bytes.len()) {
            unsafe { ptr::copy_nonoverlapping(from.as_ptr(), bytes[at..].as_mut_ptr(), len) };
            at += len;
        }
        let read = position.wrapping_add(bytes.len() as u64);
        self.counter(READ).store(read, Ordering::Release);
        true
    }

    /// Writes all of `bytes`, which are whole items, or nothing if there is too
    /// little room.
    pub fn write(&mut self, bytes: &[u8]) -> bool {
        if self.writable() < bytes.len() {
            return false;
        }
        let position = self.counter(WRITTEN).load(Ordering::Relaxed);
        let mut at = 0;
        for (to, len) in self.parts(position, bytes.len()) {
            unsafe { ptr::copy_nonoverlapping(bytes[at..].as_ptr(), to.as_ptr(), len) };
            at += len;
        }
        let written = position.wrapping_add(bytes.len() as u64);
        self.counter(WRITTEN).store(written, Ordering::Release);
        true
    }

    /// Reads, and waits for the other end if there is too little. Tells whether
    /// it came in time.
    pub fn wait_read(&mut self, bytes: &mut [u8], patience: Option<Duration>) -> bool {
        while !self.read(bytes) {
            if !self.wait(NOT_EMPTY, patience) {
                return false;
            }
        }
        self.ring(NOT_FULL);
        true
    }

    /// Writes, and waits for the other end if there is no room.
    pub fn wait_write(&mut self, bytes: &[u8], patience: Option<Duration>) -> bool {
        while !self.write(bytes) {
            if !self.wait(NOT_FULL, patience) {
                return false;
            }
        }
        self.ring(NOT_EMPTY);
        true
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        let _ = unsafe { munmap(self.memory.as_ptr().cast(), self.len) };
    }
}
