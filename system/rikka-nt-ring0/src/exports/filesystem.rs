use core::mem::offset_of;
use core::ptr::{self, NonNull};

use rikka_nt_executive::Tag;

use super::executive::{Lookaside, begin_lookaside};
use super::object::bring_of;
use super::system;
use crate::driver::UnicodeString;
use crate::exports::zw;
use crate::io::{Device, FileObject, Irp};
use crate::level::Spin;
use crate::list::ListEntry;
use crate::status::{INSUFFICIENT_RESOURCES, INVALID_DEVICE_REQUEST, NOT_FOUND, SUCCESS};
use crate::{memory, object};

const TAG: Tag = Tag(u32::from_le_bytes(*b"FsRt"));
const RANGE_NOT_LOCKED: u32 = 0xc000_007e;
const LOCK_NOT_GRANTED: u32 = 0xc000_0055;
const OPLOCK_NOT_GRANTED: u32 = 0xc000_00e2;

#[repr(C)]
pub(super) struct ParameterList {
    signature: u32,
    flags: u32,
    parameters: ListEntry,
}

const PARAMETERS_AFTER: usize = 0x48;
const LINE_IN_PARAMETER: usize = 8;
const CLEANUP_IN_PARAMETER: usize = 0x28;

type Cleanup = unsafe extern "win64" fn(*mut u8, *const u8);

pub(super) unsafe extern "win64" fn allocate_list(_flags: u32, to: *mut *mut ParameterList) -> u32 {
    const SIGNATURE: u32 = 0x4c70_6345;
    const COMES_FROM_POOL: u32 = 2;
    let Some(made) = memory::take(size_of::<ParameterList>(), TAG) else {
        unsafe { to.write(ptr::null_mut()) };
        return INSUFFICIENT_RESOURCES;
    };
    unsafe {
        let list = made.cast::<ParameterList>().as_ptr();
        list.write(ParameterList {
            signature: SIGNATURE,
            flags: COMES_FROM_POOL,
            parameters: ListEntry::NONE,
        });
        ListEntry::begin(&raw mut (*list).parameters);
        to.write(list);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn free_list(list: *mut ParameterList) {
    const KIND_AT: usize = 0x18;
    unsafe {
        let head = &raw mut (*list).parameters;
        while !ListEntry::is_empty(head) {
            let line = (*head).next;
            ListEntry::remove(line);
            let parameter = line.byte_sub(LINE_IN_PARAMETER).cast::<u8>();
            let cleanup = parameter.add(CLEANUP_IN_PARAMETER);
            let cleanup = cleanup.cast::<Option<Cleanup>>().read();
            if let Some(cleanup) = cleanup {
                cleanup(parameter.add(PARAMETERS_AFTER), parameter.add(KIND_AT));
            }
            memory::give_back(NonNull::new_unchecked(parameter));
        }
        memory::give_back(NonNull::new_unchecked(list.cast()));
    }
}

pub(super) unsafe extern "win64" fn begin_parameters(
    list: *mut Lookaside,
    _flags: u32,
    len: usize,
    tag: u32,
) {
    unsafe { begin_lookaside(list, None, None, 0, len + PARAMETERS_AFTER, tag, 0) };
}

#[repr(C)]
struct Header {
    kind: i16,
    len: i16,
    flags: [u8; 4],
    resources: [u64; 2],
    sizes: [u64; 3],
    mutex: u64,
    contexts: ListEntry,
    lock: u64,
    file_contexts: *mut ListEntry,
}

const _: () = assert!(offset_of!(Header, contexts) == 0x38);

#[repr(C)]
pub(super) struct Context {
    line: ListEntry,
    owner: u64,
    instance: u64,
}

static CONTEXTS: Spin<()> = Spin::new(());

unsafe fn find(head: *mut ListEntry, owner: u64, instance: u64) -> *mut Context {
    unsafe {
        let mut entries = ListEntry::iterate(head);
        let is_wanted = |context: *mut Context| {
            (owner == 0 || (*context).owner == owner)
                && (instance == 0 || (*context).instance == instance)
        };
        entries
            .find(|entry| is_wanted(entry.cast()))
            .map_or(ptr::null_mut(), <*mut ListEntry>::cast)
    }
}

unsafe fn put(head: *mut ListEntry, context: *mut Context) -> u32 {
    let _contexts = CONTEXTS.lock();
    unsafe { ListEntry::insert_before((*head).next, &raw mut (*context).line) };
    SUCCESS
}

unsafe fn take(head: *mut ListEntry, owner: u64, instance: u64) -> *mut Context {
    let _contexts = CONTEXTS.lock();
    unsafe {
        let found = find(head, owner, instance);
        if !found.is_null() {
            ListEntry::remove(&raw mut (*found).line);
        }
        found
    }
}

unsafe fn stream_head(header: *mut u8) -> Option<*mut ListEntry> {
    const SUPPORTS_CONTEXTS: u8 = 2;
    const SECOND_FLAGS: usize = 2;
    let header = header.cast::<Header>();
    unsafe {
        let has = !header.is_null() && (*header).flags[SECOND_FLAGS] & SUPPORTS_CONTEXTS != 0;
        has.then(|| &raw mut (*header).contexts)
    }
}

pub(super) unsafe extern "win64" fn put_stream(header: *mut u8, context: *mut Context) -> u32 {
    unsafe {
        match stream_head(header) {
            Some(head) => put(head, context),
            None => INVALID_DEVICE_REQUEST,
        }
    }
}

pub(super) unsafe extern "win64" fn find_stream(
    header: *mut u8,
    owner: u64,
    instance: u64,
) -> *mut Context {
    let _contexts = CONTEXTS.lock();
    unsafe {
        let head = stream_head(header);
        head.map_or(ptr::null_mut(), |head| find(head, owner, instance))
    }
}

pub(super) unsafe extern "win64" fn take_stream(
    header: *mut u8,
    owner: u64,
    instance: u64,
) -> *mut Context {
    unsafe {
        let head = stream_head(header);
        head.map_or(ptr::null_mut(), |head| take(head, owner, instance))
    }
}

unsafe fn head_behind(place: *mut *mut ListEntry) -> Option<*mut ListEntry> {
    unsafe {
        if (*place).is_null() {
            let made = memory::take(size_of::<ListEntry>(), TAG)?.cast::<ListEntry>();
            ListEntry::begin(made.as_ptr());
            place.write(made.as_ptr());
        }
        Some(place.read())
    }
}

pub(super) unsafe extern "win64" fn put_file(
    place: *mut *mut ListEntry,
    context: *mut Context,
    _reserve: *mut u8,
) -> u32 {
    unsafe {
        match head_behind(place) {
            Some(head) => put(head, context),
            None => INSUFFICIENT_RESOURCES,
        }
    }
}

pub(super) unsafe extern "win64" fn find_file(
    place: *mut *mut ListEntry,
    owner: u64,
    instance: u64,
) -> *mut Context {
    let _contexts = CONTEXTS.lock();
    unsafe {
        if place.is_null() || (*place).is_null() {
            return ptr::null_mut();
        }
        find(place.read(), owner, instance)
    }
}

pub(super) unsafe extern "win64" fn take_file(
    place: *mut *mut ListEntry,
    owner: u64,
    instance: u64,
    _reserve: *mut u8,
) -> *mut Context {
    unsafe {
        if place.is_null() || (*place).is_null() {
            return ptr::null_mut();
        }
        take(place.read(), owner, instance)
    }
}

pub(super) unsafe extern "win64" fn put_handle(
    file: *mut FileObject,
    context: *mut Context,
) -> u32 {
    if file.is_null() {
        return INVALID_DEVICE_REQUEST;
    }
    unsafe { put(FileObject::contexts(file), context) }
}

pub(super) unsafe extern "win64" fn find_handle(
    file: *mut FileObject,
    owner: u64,
    instance: u64,
) -> *mut Context {
    if file.is_null() {
        return ptr::null_mut();
    }
    let _contexts = CONTEXTS.lock();
    unsafe { find(FileObject::contexts(file), owner, instance) }
}

pub(super) unsafe extern "win64" fn take_handle(
    file: *mut FileObject,
    owner: u64,
    instance: u64,
) -> *mut Context {
    if file.is_null() {
        return ptr::null_mut();
    }
    unsafe { take(FileObject::contexts(file), owner, instance) }
}

#[repr(C)]
pub(super) struct FileLock {
    complete: u64,
    unlock: u64,
    is_questionable: u8,
    spare: [u8; 3],
    ranges: *mut Range,
    last: [u64; 7],
}

struct Range {
    next: *mut Range,
    start: u64,
    end: u64,
    key: u32,
    process: u64,
    file: *mut FileObject,
    is_exclusive: bool,
}

#[derive(Clone, Copy)]
struct Asker {
    file: *mut FileObject,
    process: u64,
    key: u32,
}

impl Range {
    fn is_of(&self, asker: Asker) -> bool {
        ptr::eq(self.file, asker.file) && self.process == asker.process
    }

    fn meets(&self, start: u64, end: u64) -> bool {
        self.start < end && start < self.end
    }
}

static RANGES: Spin<()> = Spin::new(());

unsafe fn any(lock: *mut FileLock, mut is_wanted: impl FnMut(&Range) -> bool) -> bool {
    unsafe {
        let mut at = (*lock).ranges;
        while !at.is_null() {
            if is_wanted(&*at) {
                return true;
            }
            at = (*at).next;
        }
    }
    false
}

unsafe fn drop_ranges(
    lock: *mut FileLock,
    only_one: bool,
    is_wanted: impl Fn(&Range) -> bool,
) -> bool {
    let _ranges = RANGES.lock();
    let mut any = false;
    unsafe {
        let mut place = &raw mut (*lock).ranges;
        while !(*place).is_null() {
            let range = *place;
            if is_wanted(&*range) {
                place.write((*range).next);
                memory::give_back(NonNull::new_unchecked(range.cast()));
                any = true;
                if only_one {
                    break;
                }
            } else {
                place = &raw mut (*range).next;
            }
        }
        (*lock).is_questionable = (!(*lock).ranges.is_null()).into();
    }
    any
}

pub(super) unsafe extern "win64" fn allocate_lock(complete: u64, unlock: u64) -> *mut FileLock {
    let Some(made) = memory::take(size_of::<FileLock>(), TAG) else {
        return ptr::null_mut();
    };
    let lock = made.cast::<FileLock>().as_ptr();
    unsafe {
        lock.write(FileLock {
            complete,
            unlock,
            is_questionable: 0,
            spare: [0; 3],
            ranges: ptr::null_mut(),
            last: [0; 7],
        });
    }
    lock
}

pub(super) unsafe extern "win64" fn end_lock(lock: *mut FileLock) {
    unsafe { drop_ranges(lock, false, |_| true) };
}

pub(super) unsafe extern "win64" fn free_lock(lock: *mut FileLock) {
    unsafe {
        end_lock(lock);
        memory::give_back(NonNull::new_unchecked(lock.cast()));
    }
}

unsafe fn may_pass(
    lock: *mut FileLock,
    (start, end): (u64, u64),
    asker: Asker,
    writes: bool,
) -> bool {
    let _ranges = RANGES.lock();
    let blocks = |range: &Range| {
        let is_own = range.is_of(asker) && range.key == asker.key;
        range.meets(start, end) && if range.is_exclusive { !is_own } else { writes }
    };
    !unsafe { any(lock, blocks) }
}

pub(super) unsafe extern "win64" fn may_read(
    lock: *mut FileLock,
    start: *const u64,
    len: *const u64,
    key: u32,
    file: *mut FileObject,
    process: u64,
) -> u8 {
    unsafe {
        let (start, len) = (start.read(), len.read());
        let asker = Asker { file, process, key };
        may_pass(lock, (start, start.saturating_add(len)), asker, false).into()
    }
}

pub(super) unsafe extern "win64" fn may_write(
    lock: *mut FileLock,
    start: *const u64,
    len: *const u64,
    key: u32,
    file: *mut FileObject,
    process: u64,
) -> u8 {
    unsafe {
        let (start, len) = (start.read(), len.read());
        let asker = Asker { file, process, key };
        may_pass(lock, (start, start.saturating_add(len)), asker, true).into()
    }
}

pub(super) unsafe extern "win64" fn lock_range(
    lock: *mut FileLock,
    file: *mut FileObject,
    start: *const u64,
    len: *const u64,
    process: u64,
    key: u32,
    _fails_at_once: u8,
    is_exclusive: u8,
    block: *mut [u64; 2],
    irp: *mut Irp,
    _context: *mut u8,
    _was_waited_for: u8,
) -> u8 {
    unsafe {
        let start = start.read();
        let end = start.saturating_add(len.read());
        let is_exclusive = is_exclusive != 0;
        let is_free = {
            let _ranges = RANGES.lock();
            !any(lock, |range| {
                range.meets(start, end) && (range.is_exclusive || is_exclusive)
            })
        };
        let made = memory::take(size_of::<Range>(), TAG).filter(|_| is_free);
        let status = if let Some(made) = made {
            let _ranges = RANGES.lock();
            let range = made.cast::<Range>().as_ptr();
            range.write(Range {
                next: (*lock).ranges,
                start,
                end,
                key,
                process,
                file,
                is_exclusive,
            });
            (*lock).ranges = range;
            (*lock).is_questionable = 1;
            SUCCESS
        } else {
            LOCK_NOT_GRANTED
        };
        if let Some(block) = block.as_mut() {
            *block = [status.into(), 0];
        }
        if !irp.is_null() {
            Irp::finish_with(irp, status);
        }
        (status == SUCCESS || irp.is_null()).into()
    }
}

pub(super) unsafe extern "win64" fn unlock_range(
    lock: *mut FileLock,
    file: *mut FileObject,
    start: *const u64,
    len: *const u64,
    process: u64,
    key: u32,
    _context: *mut u8,
    _is_known: u8,
) -> u32 {
    unsafe {
        let start = start.read();
        let end = start.saturating_add(len.read());
        let asker = Asker { file, process, key };
        let is_it = |range: &Range| {
            range.is_of(asker) && range.key == key && (range.start, range.end) == (start, end)
        };
        if drop_ranges(lock, true, is_it) {
            SUCCESS
        } else {
            RANGE_NOT_LOCKED
        }
    }
}

pub(super) unsafe extern "win64" fn unlock_all(
    lock: *mut FileLock,
    file: *mut FileObject,
    process: u64,
    _context: *mut u8,
) -> u32 {
    let asker = Asker {
        file,
        process,
        key: 0,
    };
    unsafe { drop_ranges(lock, false, |range| range.is_of(asker)) };
    SUCCESS
}

pub(super) unsafe extern "win64" fn unlock_all_of_key(
    lock: *mut FileLock,
    file: *mut FileObject,
    process: u64,
    key: u32,
    _context: *mut u8,
) -> u32 {
    let asker = Asker { file, process, key };
    let is_it = |range: &Range| range.is_of(asker) && range.key == key;
    unsafe { drop_ranges(lock, false, is_it) };
    SUCCESS
}

pub(super) unsafe extern "win64" fn grant_no_oplock(
    _oplock: *mut u8,
    irp: *mut Irp,
    _count: u32,
    _flags: u32,
) -> u32 {
    if !irp.is_null() {
        unsafe { Irp::finish_with(irp, OPLOCK_NOT_GRANTED) };
    }
    OPLOCK_NOT_GRANTED
}

pub(super) unsafe extern "win64" fn create_section(
    handle: *mut u64,
    section: *mut *mut u8,
    len: *mut u64,
    file: *mut FileObject,
    access: u32,
    attributes: u64,
    most: u64,
    protection: u32,
    kind: u32,
    _flags: u32,
) -> u32 {
    unsafe {
        let Some(from) = FileObject::handle(file) else {
            return INVALID_DEVICE_REQUEST;
        };
        let given = [
            handle as u64,
            access.into(),
            attributes,
            most,
            protection.into(),
            kind.into(),
            from,
        ];
        let status = system::invoke(zw!("ZwCreateSection"), &given);
        if status != SUCCESS {
            return status;
        }
        if let Some(len) = len.as_mut() {
            const STANDARD: u64 = 5;
            let (mut block, mut facts) = ([0_u64; 2], [0_u64; 3]);
            let told = (&raw mut block) as u64;
            let to = facts.as_mut_ptr() as u64;
            system::invoke(
                zw!("ZwQueryInformationFile"),
                &[from, told, to, 24, STANDARD],
            );
            *len = facts[1];
        }
        if let Some(section) = section.as_mut() {
            match bring_of(handle.read(), &object::SECTION) {
                Ok(found) => *section = found.as_ptr(),
                Err(status) => return status,
            }
        }
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn query_by_name(
    attributes: u64,
    block: *mut [u64; 2],
    to: u64,
    len: u32,
    class: u32,
    options: u32,
    _context: *mut u8,
) -> u32 {
    const READS_ATTRIBUTES: u64 = 0x80;
    const SHARES_ALL: u64 = 7;
    let mut handle = 0_u64;
    let place = (&raw mut handle) as u64;
    let told = block as u64;
    let given = [
        place,
        READS_ATTRIBUTES,
        attributes,
        told,
        SHARES_ALL,
        options.into(),
    ];
    let status = system::invoke(zw!("ZwOpenFile"), &given);
    if status != SUCCESS {
        return status;
    }
    let given = [handle, told, to, len.into(), class.into()];
    let status = system::invoke(zw!("ZwQueryInformationFile"), &given);
    system::invoke(zw!("ZwClose"), &[handle]);
    status
}

pub(super) unsafe extern "win64" fn no_filters(
    _list: *mut *mut u8,
    _len: u32,
    count: *mut u32,
) -> u32 {
    unsafe { count.write(0) };
    SUCCESS
}

pub(super) unsafe extern "win64" fn no_provider(
    _device: *mut Device,
    _file: *mut FileObject,
) -> u32 {
    NOT_FOUND
}

pub(super) unsafe extern "win64" fn is_short_name(
    name: *const UnicodeString,
    _narrow: *mut u8,
    has_spaces: *mut u8,
) -> u8 {
    const BASE: usize = 8;
    const EXTENSION: usize = 3;
    const FORBIDDEN: &[u8] = b"\"*+,/:;<=>?[\\]|";
    unsafe {
        let len = usize::from((*name).len / 2);
        let letters = core::slice::from_raw_parts((*name).letters, len);
        let is_allowed = |&letter: &u16| match u8::try_from(letter) {
            Ok(letter) => (b' '..0x7f).contains(&letter) && !FORBIDDEN.contains(&letter),
            Err(_) => false,
        };
        if let Some(has_spaces) = has_spaces.as_mut() {
            *has_spaces = letters.contains(&u16::from(b' ')).into();
        }
        let dot = letters.iter().position(|&letter| letter == u16::from(b'.'));
        let (base, extension) = match dot {
            Some(dot) => (&letters[..dot], &letters[dot + 1..]),
            None => (letters, &[][..]),
        };
        let fits = (1..=BASE).contains(&base.len()) && extension.len() <= EXTENSION;
        let has_one_dot = !extension.contains(&u16::from(b'.'));
        (fits && has_one_dot && letters.iter().all(is_allowed)).into()
    }
}
