use std::cmp::Ordering as Order;
use std::fs::File;
use std::io;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, Ordering, fence};

use rustix::mm::{MapFlags, ProtFlags};
use rustix::thread::futex;

use crate::{Error, Result};

/// The length from which on a value counts as long, its final zero included.
/// Only read-only properties may be that long.
pub const VALUE_LIMIT: usize = 92;

const MAGIC: u32 = 0x504f_5250;
const VERSION: u32 = 0xfc6e_d0ab;

const HEADER_LEN: usize = 128;
const USED: usize = 0;
const SERIAL: usize = 4;
const MAGIC_AT: usize = 8;
const VERSION_AT: usize = 12;

const NODE_LEN: usize = 20;
const NODE_PROPERTY: usize = 4;
const NODE_LEFT: usize = 8;
const NODE_RIGHT: usize = 12;
const NODE_CHILDREN: usize = 16;

const PROPERTY_LEN: usize = 4 + VALUE_LIMIT;
const VALUE: usize = 4;
const LONG_OFFSET: usize = VALUE + 56;

const IS_DIRTY: u32 = 1;
const IS_LONG: u32 = 1 << 16;
const LEN_SHIFT: u32 = 24;
const COUNTER: u32 = 0xff_ffff;
const LONG_NOTICE: &[u8] = b"Must use __system_property_read_callback() to read";

const READ_ONLY: &str = "ro.";

/// The memory all programs read properties from, laid out as bionic expects a
/// single `/dev/__properties__` file to be.
///
/// Readers take no lock: they follow the serial of a property and wake on it.
#[derive(Debug)]
pub struct Area {
    memory: NonNull<u8>,
    len: usize,
}

unsafe impl Send for Area {}

impl Area {
    /// Turns `file` into an empty area of `len` bytes.
    pub fn create(file: &File, len: usize) -> Result<Self> {
        file.set_len(0)?;
        file.set_len(len as u64)?;
        let memory = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                file,
                0,
            )
        }
        .map_err(io::Error::from)?;
        let memory = NonNull::new(memory.cast()).ok_or(Error::Full)?;
        let area = Self { memory, len };
        if len < HEADER_LEN + NODE_LEN + VALUE_LIMIT {
            return Err(Error::Full);
        }
        area.word(VERSION_AT).store(VERSION, Ordering::Relaxed);
        area.word(USED)
            .store((NODE_LEN + VALUE_LIMIT) as u32, Ordering::Relaxed);
        area.word(MAGIC_AT).store(MAGIC, Ordering::Release);
        Ok(area)
    }

    /// The value of a property, if it is set.
    pub fn get(&self, name: &str) -> Option<String> {
        let node = self.node(name)?;
        let property = self.follow(node + NODE_PROPERTY)?;
        let serial = self.data(property).load(Ordering::Acquire);
        let (at, len) = if serial & IS_LONG != 0 {
            let at = property + self.data(property + LONG_OFFSET).load(Ordering::Relaxed) as usize;
            let len = self.bytes(at, self.capacity() - at);
            (at, len.iter().position(|byte| *byte == 0)?)
        } else {
            (property + VALUE, (serial >> LEN_SHIFT) as usize)
        };
        Some(String::from_utf8_lossy(self.bytes(at, len)).into_owned())
    }

    /// Sets a property and wakes whoever waits for it. Properties that begin
    /// with `ro.` can be set once.
    pub fn set(&mut self, name: &str, value: &str) -> Result<()> {
        let is_read_only = name.starts_with(READ_ONLY);
        if name.is_empty() || name.split('.').any(str::is_empty) || name.contains('\0') {
            return Err(Error::Name);
        }
        if value.contains('\0') || value.len() >= VALUE_LIMIT && !is_read_only {
            return Err(Error::Value(name.to_owned()));
        }
        let node = self.node_or_new(name)?;
        match self.follow(node + NODE_PROPERTY) {
            Some(_) if is_read_only => return Err(Error::ReadOnly(name.to_owned())),
            Some(property) => self.replace(property, value.as_bytes()),
            None => {
                let property = self.add(name, value.as_bytes())?;
                self.data(node + NODE_PROPERTY)
                    .store(property as u32, Ordering::Release);
            }
        }
        let serial = self.word(SERIAL);
        serial.fetch_add(1, Ordering::Release);
        wake(serial);
        Ok(())
    }

    fn add(&mut self, name: &str, value: &[u8]) -> Result<usize> {
        let property = self.allocate(PROPERTY_LEN + name.len() + 1)?;
        self.write(property + PROPERTY_LEN, name.as_bytes());
        let serial = if value.len() < VALUE_LIMIT {
            self.write(property + VALUE, value);
            (value.len() as u32) << LEN_SHIFT
        } else {
            let long = self.allocate(value.len() + 1)?;
            self.write(long, value);
            self.write(property + VALUE, LONG_NOTICE);
            self.data(property + LONG_OFFSET)
                .store((long - property) as u32, Ordering::Relaxed);
            (LONG_NOTICE.len() as u32) << LEN_SHIFT | IS_LONG
        };
        self.data(property).store(serial, Ordering::Release);
        Ok(property)
    }

    fn replace(&mut self, property: usize, value: &[u8]) {
        let serial = self.data(property).load(Ordering::Relaxed);
        let old_len = (serial >> LEN_SHIFT) as usize;
        let mut old = [0; VALUE_LIMIT];
        old[..old_len].copy_from_slice(self.bytes(property + VALUE, old_len));
        self.write(NODE_LEN, &old[..=old_len]);
        fence(Ordering::Release);
        let dirty = serial | IS_DIRTY;
        self.data(property).store(dirty, Ordering::Relaxed);
        fence(Ordering::Release);
        self.write(property + VALUE, value);
        self.write(property + VALUE + value.len(), &[0]);
        fence(Ordering::Release);
        let next = (value.len() as u32) << LEN_SHIFT | (dirty.wrapping_add(1) & COUNTER);
        self.data(property).store(next, Ordering::Relaxed);
        wake(self.data(property));
    }

    fn node(&self, name: &str) -> Option<usize> {
        let mut node = 0;
        for part in name.split('.') {
            let mut link = node + NODE_CHILDREN;
            node = loop {
                let next = self.follow(link)?;
                match self.compare(part, next) {
                    Order::Equal => break next,
                    Order::Less => link = next + NODE_LEFT,
                    Order::Greater => link = next + NODE_RIGHT,
                }
            };
        }
        Some(node)
    }

    fn node_or_new(&mut self, name: &str) -> Result<usize> {
        let mut node = 0;
        for part in name.split('.') {
            let mut link = node + NODE_CHILDREN;
            node = loop {
                let Some(next) = self.follow(link) else {
                    let new = self.allocate(NODE_LEN + part.len() + 1)?;
                    self.data(new).store(part.len() as u32, Ordering::Relaxed);
                    self.write(new + NODE_LEN, part.as_bytes());
                    self.data(link).store(new as u32, Ordering::Release);
                    break new;
                };
                match self.compare(part, next) {
                    Order::Equal => break next,
                    Order::Less => link = next + NODE_LEFT,
                    Order::Greater => link = next + NODE_RIGHT,
                }
            };
        }
        Ok(node)
    }

    fn compare(&self, part: &str, node: usize) -> Order {
        let len = self.data(node).load(Ordering::Relaxed) as usize;
        let name = self.bytes(node + NODE_LEN, len);
        part.len()
            .cmp(&len)
            .then_with(|| part.as_bytes().cmp(name))
    }

    fn follow(&self, link: usize) -> Option<usize> {
        match self.data(link).load(Ordering::Acquire) {
            0 => None,
            at => Some(at as usize),
        }
    }

    fn allocate(&mut self, len: usize) -> Result<usize> {
        let used = self.word(USED);
        let at = used.load(Ordering::Relaxed) as usize;
        let end = at + len.next_multiple_of(size_of::<u32>());
        if end > self.capacity() {
            return Err(Error::Full);
        }
        used.store(end as u32, Ordering::Relaxed);
        Ok(at)
    }

    fn capacity(&self) -> usize {
        self.len - HEADER_LEN
    }

    fn word(&self, at: usize) -> &AtomicU32 {
        assert!(at + size_of::<u32>() <= self.len && at.is_multiple_of(align_of::<AtomicU32>()));
        unsafe { self.memory.add(at).cast().as_ref() }
    }

    fn data(&self, at: usize) -> &AtomicU32 {
        self.word(HEADER_LEN + at)
    }

    fn bytes(&self, at: usize, len: usize) -> &[u8] {
        assert!(at + len <= self.capacity());
        unsafe { std::slice::from_raw_parts(self.memory.add(HEADER_LEN + at).as_ptr(), len) }
    }

    fn write(&mut self, at: usize, bytes: &[u8]) {
        assert!(at + bytes.len() <= self.capacity());
        let to = unsafe { self.memory.add(HEADER_LEN + at) };
        unsafe { to.copy_from_nonoverlapping(NonNull::from(bytes).cast(), bytes.len()) };
    }
}

impl Drop for Area {
    fn drop(&mut self) {
        let _ = unsafe { rustix::mm::munmap(self.memory.as_ptr().cast(), self.len) };
    }
}

fn wake(serial: &AtomicU32) {
    let _ = futex::wake(serial, futex::Flags::empty(), i32::MAX as u32);
}
