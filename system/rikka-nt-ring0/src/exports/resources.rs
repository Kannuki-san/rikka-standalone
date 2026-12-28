use core::slice;

use crate::status::{INVALID_PARAMETER, SUCCESS};

const NO_RESOURCES: u32 = 0xc000_0089;
const TYPE_NOT_FOUND: u32 = 0xc000_008a;
const NAME_NOT_FOUND: u32 = 0xc000_008b;
const LANGUAGE_NOT_FOUND: u32 = 0xc000_0204;
const MESSAGE_NOT_FOUND: u32 = 0xc000_0109;

const IS_NAME: u32 = 1 << 31;
const IS_DIRECTORY: u32 = 1 << 31;
const LAST_NUMBER: u64 = 0xffff;
const FLAGS: u64 = 3;

#[repr(C)]
struct Directory {
    flags: u32,
    time: u32,
    version: [u16; 2],
    named: u16,
    numbered: u16,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Entry {
    name: u32,
    place: u32,
}

#[repr(C)]
pub(super) struct Data {
    address: u32,
    len: u32,
    code_page: u32,
    reserved: u32,
}

#[derive(Clone, Copy)]
struct Tree {
    base: u64,
    root: u64,
}

impl Tree {
    unsafe fn of(base: u64) -> Option<Self> {
        const HEADERS_AT: u64 = 0x3c;
        const RESOURCES_AT: u64 = 0x18 + 0x70 + 2 * 8;
        let base = base & !FLAGS;
        unsafe {
            let headers = ((base + HEADERS_AT) as *const u32).read_unaligned();
            let headers = base + u64::from(headers);
            let root = ((headers + RESOURCES_AT) as *const u32).read_unaligned();
            (root != 0).then_some(Self {
                base,
                root: base + u64::from(root),
            })
        }
    }

    unsafe fn entries(&self, directory: u64) -> &[Entry] {
        unsafe {
            let head = &*(directory as *const Directory);
            let count = usize::from(head.named) + usize::from(head.numbered);
            let first = (directory + size_of::<Directory>() as u64) as *const Entry;
            slice::from_raw_parts(first, count)
        }
    }

    unsafe fn is_named(&self, entry: Entry, wanted: u64) -> bool {
        if wanted <= LAST_NUMBER {
            return entry.name & IS_NAME == 0 && u64::from(entry.name) == wanted;
        }
        if entry.name & IS_NAME == 0 {
            return false;
        }
        unsafe {
            let text = (self.root + u64::from(entry.name & !IS_NAME)) as *const u16;
            let len = usize::from(text.read());
            let own = slice::from_raw_parts(text.add(1), len);
            let wanted = wanted as *const u16;
            let is_same = own
                .iter()
                .enumerate()
                .all(|(at, &letter)| wanted.add(at).read() == letter);
            is_same && wanted.add(len).read() == 0
        }
    }

    unsafe fn find(&self, path: &[u64]) -> Result<*const Data, u32> {
        const FAILURES: [u32; 3] = [TYPE_NOT_FOUND, NAME_NOT_FOUND, LANGUAGE_NOT_FOUND];
        let mut directory = self.root;
        for (depth, failure) in FAILURES.into_iter().enumerate() {
            let entries = unsafe { self.entries(directory) };
            let wanted = path.get(depth).copied();
            let is_wanted = |entry: &&Entry| {
                wanted.is_some_and(|wanted| unsafe { self.is_named(**entry, wanted) })
            };
            let is_language = depth + 1 == FAILURES.len();
            let found = entries.iter().find(is_wanted);
            let found = found.or_else(|| entries.first().filter(|_| is_language));
            let place = found.ok_or(failure)?.place;
            let next = self.root + u64::from(place & !IS_DIRECTORY);
            if place & IS_DIRECTORY == 0 {
                return Ok(next as *const Data);
            }
            directory = next;
        }
        Err(INVALID_PARAMETER)
    }
}

pub(super) unsafe extern "win64" fn find(
    base: u64,
    path: *const u64,
    depth: u32,
    to: *mut *const Data,
) -> u32 {
    unsafe {
        let Some(tree) = Tree::of(base) else {
            return NO_RESOURCES;
        };
        match tree.find(slice::from_raw_parts(path, depth as usize)) {
            Ok(found) => {
                to.write(found);
                SUCCESS
            }
            Err(status) => status,
        }
    }
}

pub(super) unsafe extern "win64" fn access(
    base: u64,
    data: *const Data,
    address: *mut u64,
    len: *mut u32,
) -> u32 {
    unsafe {
        if let Some(address) = address.as_mut() {
            *address = (base & !FLAGS) + u64::from((*data).address);
        }
        if let Some(len) = len.as_mut() {
            *len = (*data).len;
        }
    }
    SUCCESS
}

#[repr(C)]
struct Block {
    first: u32,
    last: u32,
    place: u32,
}

pub(super) unsafe extern "win64" fn find_message(
    base: u64,
    table: u32,
    language: u32,
    id: u32,
    to: *mut *const u8,
) -> u32 {
    const FIRST: u64 = 1;
    unsafe {
        let Some(tree) = Tree::of(base) else {
            return NO_RESOURCES;
        };
        let data = match tree.find(&[table.into(), FIRST, language.into()]) {
            Ok(data) => &*data,
            Err(status) => return status,
        };
        let messages = tree.base + u64::from(data.address);
        let count = (messages as *const u32).read() as usize;
        let blocks = slice::from_raw_parts((messages + 4) as *const Block, count);
        let holds = |block: &&Block| (block.first..=block.last).contains(&id);
        let Some(block) = blocks.iter().find(holds) else {
            return MESSAGE_NOT_FOUND;
        };
        let mut entry = (messages + u64::from(block.place)) as *const u8;
        for _ in block.first..id {
            let len = entry.cast::<u16>().read();
            entry = entry.add(len.into());
        }
        to.write(entry);
    }
    SUCCESS
}
