use core::hint::spin_loop;
use core::ops::Range;
use core::ptr::NonNull;
use core::slice;
use core::sync::atomic::{AtomicU32, Ordering};

use rikka_nt_executive::PageMap;
pub(crate) use rikka_nt_ring0_abi::PageRights as Rights;
use rikka_nt_ring0_abi::page_entry::{
    FRAME, GLOBAL, INDEX_BITS, LARGE, PRESENT, ROOT_LEVEL, WRITABLE,
};
use rikka_nt_ring0_abi::{Boot, MEMORY_BASE, PAGE_LEN};

use crate::level::Spin;
use crate::{apic, cpu, processor};

const IS_FOR_PROGRAMS: u64 = 1 << 2;
const IS_SNAPSHOT: u64 = 1 << 9;
const ENTRIES: usize = 1 << INDEX_BITS;
const KERNEL_ENTRIES: usize = ENTRIES / 2;

const SYSTEM_BASE: u64 = 0xffff_c000_0000_0000;
const SYSTEM_PAGES: usize = 4 << 18;
const FEW_PAGES: usize = 32;

struct Space {
    frames: PageMap<'static>,
    addresses: PageMap<'static>,
}

static SPACE: Spin<Option<Space>> = Spin::new(None);
static STILL_KNOWN_BY: AtomicU32 = AtomicU32::new(0);

fn known(physical: u64) -> *mut u64 {
    (MEMORY_BASE + physical) as *mut u64
}

fn address_of(page: usize) -> u64 {
    SYSTEM_BASE + page as u64 * PAGE_LEN
}

fn page_of(address: u64) -> Option<usize> {
    let page = address.checked_sub(SYSTEM_BASE)? / PAGE_LEN;
    (page < SYSTEM_PAGES as u64).then_some(page as usize)
}

const fn span(level: u32) -> u64 {
    PAGE_LEN << (INDEX_BITS * level)
}

fn entry_in(table: u64, address: u64, level: u32) -> *mut u64 {
    let index = address / span(level) % (1 << INDEX_BITS);
    unsafe { known(table & FRAME).add(index as usize) }
}

fn find(address: u64) -> Option<(*mut u64, u32)> {
    find_from(cpu::tables(), address)
}

fn find_from(root: u64, address: u64) -> Option<(*mut u64, u32)> {
    let mut table = root;
    for level in (0..=ROOT_LEVEL).rev() {
        let entry = entry_in(table, address, level);
        let value = unsafe { entry.read_volatile() };
        if value & PRESENT == 0 {
            return None;
        }
        if level == 0 || value & LARGE != 0 {
            return Some((entry, level));
        }
        table = value;
    }
    None
}

pub(crate) fn physical(address: u64) -> Option<(u64, usize)> {
    let (entry, level) = find(address)?;
    let span = span(level);
    let within = address % span;
    let base = unsafe { entry.read_volatile() } & FRAME & !(span - 1);
    Some((base + within, (span - within) as usize))
}

impl Space {
    fn frame(&mut self) -> Option<u64> {
        let frame = self.frames.take(1, 1)? as u64 * PAGE_LEN;
        unsafe { known(frame).cast::<u8>().write_bytes(0, PAGE_LEN as usize) };
        Some(frame)
    }

    fn entry(&mut self, root: u64, address: u64) -> Option<*mut u64> {
        let mut table = root;
        let is_for_programs = if address < MEMORY_BASE {
            IS_FOR_PROGRAMS
        } else {
            0
        };
        for level in (1..=ROOT_LEVEL).rev() {
            let entry = entry_in(table, address, level);
            let mut value = unsafe { entry.read_volatile() };
            if value & PRESENT == 0 {
                value = self.frame()? | PRESENT | WRITABLE | is_for_programs;
                unsafe { entry.write_volatile(value) };
            }
            table = value;
        }
        Some(entry_in(table, address, 0))
    }

    fn map(&mut self, pages: Range<usize>, rights: Rights) -> Option<()> {
        for page in pages {
            let entry = self.entry(cpu::tables(), address_of(page))?;
            let frame = self.frame()?;
            unsafe { entry.write_volatile(frame | rights.bits()) };
        }
        Some(())
    }

    fn unmap(&mut self, pages: Range<usize>) {
        for page in pages.clone() {
            let Some((entry, 0)) = find(address_of(page)) else {
                continue;
            };
            let frame = unsafe { entry.replace(0) } & FRAME;
            self.frames.give_back((frame / PAGE_LEN) as usize);
        }
        forget(pages);
    }
}

fn forget(pages: Range<usize>) {
    if pages.len() <= FEW_PAGES {
        for page in pages {
            cpu::forget_page(address_of(page));
        }
    } else {
        cpu::forget_all_pages();
    }
    forget_on_others();
}

fn forget_on_others() {
    let others = processor::online().saturating_sub(1);
    if others == 0 {
        return;
    }
    STILL_KNOWN_BY.store(others, Ordering::Release);
    apic::interrupt_others(apic::FORGET_PAGES);
    while STILL_KNOWN_BY.load(Ordering::Acquire) != 0 {
        spin_loop();
    }
}

pub(crate) fn forget_as_asked() {
    cpu::forget_all_pages();
    STILL_KNOWN_BY.fetch_sub(1, Ordering::AcqRel);
}

pub(crate) fn begin(boot: &Boot) {
    let frames = (boot.memory_len / PAGE_LEN) as usize;
    let frame_words = PageMap::words_for(frames);
    let words = frame_words + PageMap::words_for(SYSTEM_PAGES);
    let place = known(boot.free_from);
    let words_len = words as u64 * 8;
    let used = (boot.free_from + words_len).div_ceil(PAGE_LEN) as usize;
    let words = unsafe { slice::from_raw_parts_mut(place, words) };
    let (of_frames, of_addresses) = words.split_at_mut(frame_words);
    let mut space = Space {
        frames: PageMap::new(of_frames, frames),
        addresses: PageMap::new(of_addresses, SYSTEM_PAGES),
    };
    assert!(space.frames.claim(0..used), "memory of the kernel is free");
    space
        .entry(cpu::tables(), SYSTEM_BASE)
        .expect("memory for tables");
    *SPACE.lock() = Some(space);
}

pub(crate) fn take(pages: usize, rights: Rights) -> Option<NonNull<u8>> {
    let mut space = SPACE.lock();
    let space = space.as_mut()?;
    let first = space.addresses.take(pages + 1, 1)?;
    let mapped = first..first + pages;
    if space.map(mapped.clone(), rights).is_none() {
        space.unmap(mapped);
        space.addresses.give_back(first);
        return None;
    }
    NonNull::new(address_of(first) as *mut u8)
}

pub(crate) fn give_back(first: NonNull<u8>) -> Option<usize> {
    let mut space = SPACE.lock();
    let space = space.as_mut()?;
    let page = page_of(first.as_ptr() as u64)?;
    let taken = space.addresses.run_at(page)?;
    let mapped = taken.start..taken.end - 1;
    space.unmap(mapped.clone());
    space.addresses.give_back(page);
    Some(mapped.len())
}

pub(crate) fn protect(address: u64, pages: usize, rights: Rights) -> bool {
    let _space = SPACE.lock();
    let Some(first) = page_of(address) else {
        return false;
    };
    for page in first..first + pages {
        let Some((entry, 0)) = find(address_of(page)) else {
            return false;
        };
        unsafe {
            let frame = entry.read_volatile() & FRAME;
            entry.write_volatile(frame | rights.bits());
        }
    }
    forget(first..first + pages);
    true
}

pub(crate) fn take_frames(count: usize, step: usize, within: Range<u64>) -> Option<u64> {
    let mut space = SPACE.lock();
    let frames = &mut space.as_mut()?.frames;
    let len = frames.len() as u64;
    let within = within.start.div_ceil(PAGE_LEN).min(len)..(within.end / PAGE_LEN).min(len);
    let within = within.start as usize..within.end as usize;
    let first = frames.take_within(count, step, within)?;
    Some(first as u64 * PAGE_LEN)
}

pub(crate) fn take_frame() -> Option<u64> {
    SPACE.lock().as_mut()?.frame()
}

pub(crate) fn give_back_frames(first: u64) {
    if let Some(space) = SPACE.lock().as_mut() {
        space.frames.give_back((first / PAGE_LEN) as usize);
    }
}

pub(crate) fn frame_count() -> u64 {
    let space = SPACE.lock();
    let space = space.as_ref();
    space.map_or(0, |space| space.frames.len() as u64)
}

pub(crate) fn place_of(physical: u64) -> *mut u8 {
    known(physical).cast()
}

pub(crate) fn map_frames(
    frames: impl ExactSizeIterator<Item = u64>,
    rights: Rights,
) -> Option<u64> {
    let mut space = SPACE.lock();
    let space = space.as_mut()?;
    let first = space.addresses.take(frames.len() + 1, 1)?;
    for (page, frame) in (first..).zip(frames) {
        let Some(entry) = space.entry(cpu::tables(), address_of(page)) else {
            clear(first..page);
            space.addresses.give_back(first);
            return None;
        };
        unsafe { entry.write_volatile(frame & FRAME | rights.bits()) };
    }
    Some(address_of(first))
}

fn clear(pages: Range<usize>) {
    for page in pages.clone() {
        if let Some((entry, 0)) = find(address_of(page)) {
            unsafe { entry.write_volatile(0) };
        }
    }
    forget(pages);
}

pub(crate) fn unmap_frames(address: u64) -> Option<usize> {
    let mut space = SPACE.lock();
    let space = space.as_mut()?;
    let page = page_of(address)?;
    let taken = space.addresses.run_at(page)?;
    let mapped = taken.start..taken.end - 1;
    clear(mapped.clone());
    space.addresses.give_back(page);
    Some(mapped.len())
}

pub(crate) fn begin_program() -> Option<u64> {
    let mut space = SPACE.lock();
    let root = space.as_mut()?.frame()?;
    unsafe {
        let from = known(cpu::tables() & FRAME).add(KERNEL_ENTRIES);
        known(root)
            .add(KERNEL_ENTRIES)
            .copy_from_nonoverlapping(from, ENTRIES - KERNEL_ENTRIES);
    }
    Some(root)
}

fn forget_everywhere() {
    cpu::forget_all_pages();
    forget_on_others();
}

pub(crate) fn map_of_program(
    root: u64,
    address: u64,
    frame: u64,
    rights: Rights,
    is_snapshot: bool,
) -> bool {
    let mut space = SPACE.lock();
    let Some(space) = space.as_mut() else {
        return false;
    };
    let Some(entry) = space.entry(root, address) else {
        return false;
    };
    let snapshot = if is_snapshot { IS_SNAPSHOT } else { 0 };
    let value = frame | rights.bits() & !GLOBAL | IS_FOR_PROGRAMS | snapshot;
    let before = unsafe { entry.replace(value) };
    if before & PRESENT != 0 {
        forget_everywhere();
        if before & IS_SNAPSHOT != 0 {
            let frame = (before & FRAME) / PAGE_LEN;
            space.frames.give_back(frame as usize);
        }
    }
    true
}

unsafe fn sweep(
    space: &mut Space,
    table: u64,
    level: u32,
    base: u64,
    range: &Range<u64>,
    is_wanted: &impl Fn(u64) -> bool,
) -> bool {
    let entries = if level == ROOT_LEVEL {
        KERNEL_ENTRIES
    } else {
        ENTRIES
    };
    let mut any = false;
    for index in 0..entries {
        let start = base + index as u64 * span(level);
        if start >= range.end || start + span(level) <= range.start {
            continue;
        }
        unsafe {
            let entry = known(table & FRAME).add(index);
            let value = entry.read_volatile();
            if value & PRESENT == 0 {
                continue;
            }
            if level != 0 {
                any |= sweep(space, value, level - 1, start, range, is_wanted);
            } else if is_wanted(value) {
                entry.write_volatile(0);
                any = true;
                if value & IS_SNAPSHOT != 0 {
                    let frame = (value & FRAME) / PAGE_LEN;
                    space.frames.give_back(frame as usize);
                }
            }
        }
    }
    any
}

const PROGRAM_END: u64 = 1 << 47;

pub(crate) fn drop_snapshots(root: u64) {
    let mut space = SPACE.lock();
    let Some(space) = space.as_mut() else {
        return;
    };
    let is_snapshot = |value| value & IS_SNAPSHOT != 0;
    unsafe {
        sweep(space, root, ROOT_LEVEL, 0, &(0..PROGRAM_END), &is_snapshot);
        if cpu::tables() == root {
            cpu::set_tables(root);
        }
    }
}

pub(crate) fn forget_of_program(root: u64, range: &Range<u64>) {
    let mut space = SPACE.lock();
    let Some(space) = space.as_mut() else {
        return;
    };
    if unsafe { sweep(space, root, ROOT_LEVEL, 0, range, &|_| true) } {
        forget_everywhere();
    }
}

unsafe fn free_tables(space: &mut Space, table: u64, level: u32) {
    let entries = if level == ROOT_LEVEL {
        KERNEL_ENTRIES
    } else {
        ENTRIES
    };
    if level != 0 {
        for index in 0..entries {
            unsafe {
                let value = known(table & FRAME).add(index).read_volatile();
                if value & PRESENT != 0 {
                    free_tables(space, value, level - 1);
                }
            }
        }
    }
    space
        .frames
        .give_back(((table & FRAME) / PAGE_LEN) as usize);
}

pub(crate) unsafe fn end_program(root: u64) {
    forget_of_program(root, &(0..PROGRAM_END));
    if let Some(space) = SPACE.lock().as_mut() {
        unsafe { free_tables(space, root, ROOT_LEVEL) };
    }
}
