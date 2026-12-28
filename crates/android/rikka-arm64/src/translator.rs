use std::arch::asm;
use std::collections::btree_map::{BTreeMap, Entry};
use std::collections::hash_map::HashMap;
use std::collections::HashSet;
use std::io;
use std::ops::{Range, RangeInclusive};
use std::ptr;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError, RwLock};

use crate::context::{Context, Reason};
use crate::translate::{HostState, Translation, Translator as Emitter, detour};

const ROOM: usize = 1 << 30;
const ALIGNMENT: usize = 16;
const PAGE: u64 = 4096;
const USUAL_CONTROL: u32 = 0x1f80;
const CONTROL_ROUNDING: u32 = 13;
const CONTROL_FLUSHING: u32 = 1 << 15 | 1 << 6;
const FLUSHES: u32 = 1 << 24;

#[derive(Debug)]
struct Block {
    code: u64,
    spans: Box<[Range<u64>]>,
}

#[derive(Clone, Debug)]
struct Start {
    address: u64,
    tagged: HashSet<u64>,
}

#[derive(Debug, Default)]
struct Blocks {
    known: HashMap<u64, Block>,
    starts: BTreeMap<u64, Start>,
    pages: BTreeMap<u64, Vec<u64>>,
}

impl Blocks {
    fn add(&mut self, address: u64, block: Block, tagged: HashSet<u64>) {
        for page in block.spans.iter().flat_map(pages) {
            let addresses = self.pages.entry(page).or_default();
            if !addresses.contains(&address) {
                addresses.push(address);
            }
        }
        self.starts.insert(block.code, Start { address, tagged });
        self.known.insert(address, block);
    }

    fn take(&mut self, range: &Range<u64>) -> Vec<(u64, Block)> {
        let near = self
            .pages
            .range(range.start / PAGE..=(range.end - 1) / PAGE);
        let mut addresses: Vec<u64> = near.flat_map(|(_, addresses)| addresses).copied().collect();
        addresses.retain(|address| {
            self.known.get(address).is_some_and(|block| {
                let mut spans = block.spans.iter();
                spans.any(|span| span.start < range.end && range.start < span.end)
            })
        });
        let mut taken = Vec::new();
        for address in addresses {
            let Some(block) = self.known.remove(&address) else {
                continue;
            };
            for page in block.spans.iter().flat_map(pages) {
                if let Entry::Occupied(mut entry) = self.pages.entry(page) {
                    entry.get_mut().retain(|other| *other != address);
                    if entry.get().is_empty() {
                        entry.remove();
                    }
                }
            }
            taken.push((address, block));
        }
        taken
    }
}

fn pages(span: &Range<u64>) -> RangeInclusive<u64> {
    span.start / PAGE..=(span.end - 1) / PAGE
}

/// Runs programs for ARM64 by translating what they come to into code of the
/// host, which all their threads share.
pub struct Translator {
    room: u64,
    used: Mutex<usize>,
    blocks: RwLock<Blocks>,
    tagged: Mutex<HashSet<u64>>,
    is_code: Box<dyn Fn(u64) -> bool + Send + Sync>,
    count: AtomicU64,
}

impl Drop for Translator {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.room as *mut _, ROOM) };
    }
}

impl std::fmt::Debug for Translator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Translator")
            .field("count", &self.count)
            .finish_non_exhaustive()
    }
}

/// Why a program does not go on by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The next instruction is one the caller has to look after.
    Instruction,
    /// No program is at the next address.
    Elsewhere,
    /// Somebody interrupted the context.
    Interrupted,
    /// The next instruction uses memory that is not there.
    Fault,
}

fn control(fpcr: u32) -> u32 {
    let rounding = match fpcr >> 22 & 3 {
        0 => 0,
        1 => 2,
        2 => 1,
        _ => 3,
    };
    let flushing = if fpcr & FLUSHES != 0 {
        CONTROL_FLUSHING
    } else {
        0
    };
    USUAL_CONTROL | rounding << CONTROL_ROUNDING | flushing
}

fn set_control(value: u32) {
    unsafe { asm!("ldmxcsr [{}]", in(reg) &value, options(nostack, readonly)) };
}

/// Whether this machine has the instructions translated code is made of.
#[must_use]
pub fn is_supported() -> bool {
    is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("fma")
        && is_x86_feature_detected!("lzcnt")
        && is_x86_feature_detected!("aes")
        && is_x86_feature_detected!("pclmulqdq")
        && is_x86_feature_detected!("f16c")
}

impl Translator {
    /// Begins without any code. `is_code` tells whether instructions of a
    /// program can be read at an address.
    pub fn new(is_code: impl Fn(u64) -> bool + Send + Sync + 'static) -> io::Result<Self> {
        let protection = libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC;
        let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE;
        let room = unsafe { libc::mmap(ptr::null_mut(), ROOM, protection, flags, -1, 0) };
        if room == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            room: room as u64,
            used: Mutex::new(0),
            blocks: RwLock::default(),
            tagged: Mutex::default(),
            is_code: Box::new(is_code),
            count: AtomicU64::new(0),
        })
    }

    fn known(&self, address: u64) -> Option<u64> {
        let blocks = self.blocks.read().unwrap_or_else(PoisonError::into_inner);
        blocks.known.get(&address).map(|block| block.code)
    }

    unsafe fn find(&self, address: u64) -> Option<u64> {
        if let Some(code) = self.known(address) {
            return Some(code);
        }
        if address % 4 != 0 || !(self.is_code)(address) {
            return None;
        }
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(code) = self.known(address) {
            return Some(code);
        }
        let origin = self.room + *used as u64;
        let Translation {
            code,
            spans,
            tagged,
        } = {
            let tagged = self.tagged.lock().unwrap_or_else(PoisonError::into_inner);
            unsafe { Emitter::translate(address, origin, &*self.is_code, &tagged) }
        };
        assert!(
            *used + code.len() + ALIGNMENT < ROOM,
            "no room is left for translated code"
        );
        unsafe { ptr::copy_nonoverlapping(code.as_ptr(), origin as *mut u8, code.len()) };
        *used += code.len().next_multiple_of(ALIGNMENT);
        let block = Block {
            code: origin,
            spans,
        };
        let mut blocks = self.blocks.write().unwrap_or_else(PoisonError::into_inner);
        blocks.add(address, block, tagged);
        self.count.fetch_add(1, Ordering::Relaxed);
        Some(origin)
    }

    /// Leads the host out of what it does for an instruction that a fault has
    /// stopped. Returns where it goes on and with which stack, or nothing if the
    /// context does not run. A signal handler may call this for the context of
    /// its thread.
    pub fn catch(&self, context: &mut Context, host: &HostState) -> Option<(u64, u64)> {
        let way_out = context.way_out_of_fault()?;
        if (self.room..self.room + ROOM as u64).contains(&host.pc) {
            context.fault = Some(host.clone());
        }
        Some(way_out)
    }

    unsafe fn recover(&self, context: &mut Context) -> bool {
        let Some(host) = context.fault.take() else {
            return false;
        };
        let start = {
            let blocks = self.blocks.read().unwrap_or_else(PoisonError::into_inner);
            let start = blocks.starts.range(..=host.pc).next_back();
            start.map(|(code, start)| (*code, start.clone()))
        };
        let Some((code, start)) = start else {
            return false;
        };
        let is_code = &*self.is_code;
        let cpu = &mut context.cpu;
        let found = unsafe {
            Emitter::recover(start.address, code, is_code, &start.tagged, &host, cpu)
        };
        if found.is_none() || !host.is_address_unknown {
            return false;
        }
        let address = context.cpu.pc;
        if start.tagged.contains(&address) {
            return false;
        }
        let mut tagged = self.tagged.lock().unwrap_or_else(PoisonError::into_inner);
        let is_new = tagged.insert(address);
        drop(tagged);
        if is_new {
            self.invalidate(address..address + 1);
        }
        true
    }

    /// Forgets code made from addresses whose instructions have changed.
    pub fn invalidate(&self, range: Range<u64>) {
        if range.is_empty() {
            return;
        }
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        let mut blocks = self.blocks.write().unwrap_or_else(PoisonError::into_inner);
        for (address, block) in blocks.take(&range) {
            let code = detour(address);
            let at = self.room + *used as u64;
            unsafe { ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len()) };
            *used += code.len().next_multiple_of(ALIGNMENT);
            let by = (at as i64 - (block.code as i64 + 5)) as i32;
            let mut jump = [0x90; 8];
            jump[0] = 0xe9;
            jump[1..5].copy_from_slice(&by.to_le_bytes());
            let place = unsafe { AtomicU64::from_ptr(block.code as *mut u64) };
            place.store(u64::from_le_bytes(jump), Ordering::Release);
        }
    }

    /// Runs the program of a thread until it needs its caller.
    ///
    /// # Safety
    ///
    /// The program does what it wants with the memory of this process.
    pub unsafe fn run(&self, context: &mut Context) -> Stop {
        let mut place = None;
        loop {
            if context.take_interrupt() {
                return Stop::Interrupted;
            }
            let address = context.cpu.pc;
            let Some(code) = (unsafe { self.find(address) }) else {
                return Stop::Elsewhere;
            };
            if let Some(place) = place.take() {
                let by = (code as i64 - (place as i64 + 4)) as i32;
                let place = unsafe { AtomicI32::from_ptr(place as *mut i32) };
                place.store(by, Ordering::Release);
            }
            context.remember(address, code);
            let wanted = control(context.cpu.fpcr);
            if wanted != USUAL_CONTROL {
                set_control(wanted);
            }
            let left = unsafe { context.enter(code) };
            if wanted != USUAL_CONTROL {
                set_control(USUAL_CONTROL);
            }
            const LINK: u64 = Reason::Link as u64;
            const STOP: u64 = Reason::Stop as u64;
            const FAULT: u64 = Reason::Fault as u64;
            match left.reason {
                LINK => place = Some(left.place),
                STOP => return Stop::Instruction,
                FAULT if unsafe { self.recover(context) } => {}
                FAULT => return Stop::Fault,
                _ => {}
            }
        }
    }
}
