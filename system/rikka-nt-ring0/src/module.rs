use core::cell::UnsafeCell;
use core::mem::{offset_of, size_of};
use core::ptr;
use core::slice;

use rikka_nt_executive::dump::{Dump, DumpedModule};
use rikka_nt_executive::unwind::{Function, find_function};
use rikka_nt_ring0_abi::{KERNEL_BASE, KERNEL_PATH, Loading};

use crate::driver::UnicodeString;
use crate::image::{self, HEADERS_AT};
use crate::level::Spin;
use crate::list::ListEntry;
use crate::unloaded;

const MOST: usize = 256;
const OWN: usize = MOST;
const PATH_ROOM: usize = 260;
const LOADED: u32 = 0x4000;
const SIGNED: u32 = 0x20;
const EXCEPTIONS_AT: u64 = 0xa0;
const TIME_AT: u64 = 8;
const CHECKSUM_AT: u64 = 0x58;

#[repr(C)]
pub(crate) struct Entry {
    line: ListEntry,
    exceptions: u64,
    exceptions_len: u32,
    global_pointer: u64,
    debug: u64,
    base: u64,
    start: u64,
    len: u32,
    path: UnicodeString,
    name: UnicodeString,
    flags: u32,
    references: u16,
    signature: u16,
    section: u64,
    checksum: u32,
    coverage_len: u32,
    coverage: u64,
    imports: u64,
    spare: u64,
    exact_len: u32,
    time: u32,
    letters: [u16; PATH_ROOM],
}

const _: () = {
    assert!(offset_of!(Entry, base) == 0x30);
    assert!(offset_of!(Entry, path) == 0x48);
    assert!(offset_of!(Entry, flags) == 0x68);
    assert!(offset_of!(Entry, letters) == 0xa0);
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Module {
    pub(crate) base: u64,
    len: u64,
    functions: &'static [Function],
}

struct Known([Option<Module>; MOST]);

struct Entries(UnsafeCell<[Entry; MOST + 1]>);

unsafe impl Sync for Entries {}

#[repr(transparent)]
pub(crate) struct Head(UnsafeCell<ListEntry>);

unsafe impl Sync for Head {}

static ENTRIES: Entries = Entries(UnsafeCell::new(unsafe {
    core::mem::MaybeUninit::zeroed().assume_init()
}));
pub(crate) static HEAD: Head = Head(UnsafeCell::new(ListEntry::NONE));

static MODULES: Spin<Known> = Spin::new(Known([None; MOST]));

const fn widened<const LEN: usize>(text: &str) -> [u16; LEN] {
    let bytes = text.as_bytes();
    let mut letters = [0; LEN];
    let mut at = 0;
    while at < LEN {
        letters[at] = bytes[at] as u16;
        at += 1;
    }
    letters
}

pub(crate) fn base_at(address: u64) -> u64 {
    if address.wrapping_sub(KERNEL_BASE) < image::len() {
        return KERNEL_BASE;
    }
    containing(address).map_or(0, |module| module.base)
}

pub(crate) fn begin() {
    static PATH: [u16; KERNEL_PATH.len()] = widened(KERNEL_PATH);
    let own = Loading {
        base: KERNEL_BASE,
        len: image::len(),
        entry: image::start(),
        path: [PATH.as_ptr() as u64, size_of_val(&PATH) as u64],
        ..Loading::default()
    };
    unsafe {
        ListEntry::begin(HEAD.0.get());
        let entry = entry_at(OWN);
        describe(entry, &Module::at(own.base, own.len), &own, LOADED);
        ListEntry::insert_before(HEAD.0.get(), &raw mut (*entry).line);
    }
}

fn entry_at(index: usize) -> *mut Entry {
    unsafe { ENTRIES.0.get().cast::<Entry>().add(index) }
}

unsafe fn describe(entry: *mut Entry, module: &Module, loading: &Loading, flags: u32) {
    unsafe {
        let half = |at: u64| ((module.base + at) as *const u32).read_unaligned();
        let headers = u64::from(half(HEADERS_AT));
        entry.cast::<u8>().write_bytes(0, size_of::<Entry>());
        (*entry).exceptions = module.functions.as_ptr() as u64;
        (*entry).exceptions_len = size_of_val(module.functions) as u32;
        (*entry).base = module.base;
        (*entry).start = loading.entry;
        (*entry).len = loading.len as u32;
        (*entry).exact_len = loading.len as u32;
        (*entry).flags = flags;
        (*entry).references = 1;
        (*entry).time = half(headers + TIME_AT);
        (*entry).checksum = half(headers + CHECKSUM_AT);
        let count = (loading.path[1] as usize / 2).min(PATH_ROOM - 1);
        let letters = (&raw mut (*entry).letters).cast::<u16>();
        ptr::copy_nonoverlapping(loading.path[0] as *const u16, letters, count);
        let given = slice::from_raw_parts(letters, count);
        let after = given.iter().rposition(|&letter| letter == u16::from(b'\\'));
        let start = after.map_or(0, |after| after + 1);
        let text = |start: usize| UnicodeString {
            len: (count - start) as u16 * 2,
            room: (count - start) as u16 * 2 + 2,
            letters: letters.add(start),
        };
        (*entry).path = text(0);
        (*entry).name = text(start);
    }
}

impl Module {
    unsafe fn at(base: u64, len: u64) -> Self {
        unsafe {
            let half = |at: u64| ((base + at) as *const u32).read_unaligned();
            let headers = u64::from(half(HEADERS_AT));
            let (at, table_len) = (
                half(headers + EXCEPTIONS_AT),
                half(headers + EXCEPTIONS_AT + 4),
            );
            let functions = if at == 0 {
                &[]
            } else {
                let count = table_len as usize / size_of::<Function>();
                slice::from_raw_parts((base + u64::from(at)) as *const Function, count)
            };
            Self {
                base,
                len,
                functions,
            }
        }
    }

    pub(crate) fn function(&self, address: u64) -> Option<&'static Function> {
        find_function(self.functions, (address - self.base) as u32)
    }
}

pub(crate) unsafe fn note(loading: &Loading) -> bool {
    let module = unsafe { Module::at(loading.base, loading.len) };
    let mut modules = MODULES.lock();
    let Some(index) = modules.0.iter().position(Option::is_none) else {
        return false;
    };
    modules.0[index] = Some(module);
    unsafe {
        let entry = entry_at(index);
        describe(entry, &module, loading, LOADED | SIGNED);
        ListEntry::insert_before(HEAD.0.get(), &raw mut (*entry).line);
    }
    true
}

pub(crate) fn forget(base: u64) {
    let mut modules = MODULES.lock();
    for (index, module) in modules.0.iter_mut().enumerate() {
        if module.is_some_and(|known| known.base == base) {
            *module = None;
            unsafe {
                let entry = entry_at(index);
                let end = (*entry).base + u64::from((*entry).len);
                unloaded::remember(&(*entry).name, (*entry).base..end);
                ListEntry::remove(&raw mut (*entry).line);
            }
        }
    }
}

pub(crate) fn dump(to: &mut Dump<'_>) {
    let _modules = MODULES.lock();
    let lines = unsafe { ListEntry::iterate(HEAD.0.get()) };
    to.add_modules(lines.map(|line| unsafe {
        let entry = line.cast::<Entry>();
        let UnicodeString { len, letters, .. } = (*entry).name;
        DumpedModule {
            entry: &*entry.cast(),
            name: slice::from_raw_parts(letters, usize::from(len / 2)),
        }
    }));
}

pub(crate) fn entry(base: u64) -> u64 {
    let modules = MODULES.lock();
    let is_it = |module: &Option<Module>| module.is_some_and(|known| known.base == base);
    let index = modules.0.iter().position(is_it);
    index.map_or(0, |index| entry_at(index) as u64)
}

pub(crate) fn containing(address: u64) -> Option<Module> {
    let modules = MODULES.lock();
    let mut known = modules.0.iter().flatten();
    known
        .find(|module| address.wrapping_sub(module.base) < module.len)
        .copied()
}
