use core::cell::UnsafeCell;
use core::mem::{MaybeUninit, offset_of, size_of};
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering};

use rikka_nt_executive::Tag;
use rikka_nt_executive::dump::ProcessShape;
use rikka_nt_ring0_abi::{ProcessFacts, Service, ThreadFacts};

use crate::dispatcher::{self, Header, kind};
use crate::driver::UnicodeString;
use crate::level::Spin;
use crate::list::ListEntry;
use crate::status::NO_MEMORY;
use crate::thread::{self, Thread};
use crate::{cpu, machine, memory, object, processor, space, time, user};

const TAG: Tag = Tag(u32::from_le_bytes(*b"Proc"));
const OWN_AT: usize = 0xa00;
const SYSTEM: u64 = 4;
const SYSTEM_NAME: &[u8] = b"System";
const STILL_ACTIVE: u32 = 0x103;
const NORMAL_PRIORITY: i8 = 8;
const IS_EXITING: u32 = 1 << 2;
const BUCKETS: usize = 256;
const ID_STEP: u64 = 4;
pub(crate) const NAME_LEN: usize = 15;

#[repr(C)]
pub(crate) struct Process {
    header: Header,
    reserved_0: [u64; 2],
    tables: u64,
    threads_of_kernel: ListEntry,
    reserved_1: [u8; 0x90 - 0x40],
    priority: i8,
    reserved_2: [u8; 0x1d0 - 0x91],
    id: u64,
    entry: ListEntry,
    reserved_3: [u8; 0x1f4 - 0x1e8],
    flags: u32,
    pub(crate) created: u64,
    reserved_4: [u8; 0x248 - 0x200],
    token: u64,
    reserved_5: [u8; 0x2b0 - 0x250],
    pub(crate) image_base: u64,
    reserved_6: [u8; 0x2d0 - 0x2b8],
    pub(crate) parent: u64,
    reserved_7: u64,
    pub(crate) peb: u64,
    reserved_8: [u8; 0x310 - 0x2e8],
    narrow: *mut u64,
    reserved_9: [u8; 0x338 - 0x318],
    name: [u8; NAME_LEN],
    priority_class: u8,
    reserved_10: [u8; 0x350 - 0x348],
    pub(crate) image: *mut UnicodeString,
    reserved_11: [u8; 0x368 - 0x358],
    highest_address: u64,
    threads: ListEntry,
    thread_count: u32,
    reserved_12: [u8; 0x554 - 0x384],
    exit_status: u32,
    reserved_13: [u8; 0x5c0 - 0x558],
    ended: u64,
    reserved_14: [u8; 0x5f8 - 0x5c8],
    signature_levels: [u8; 2],
    pub(crate) protection: u8,
    reserved_15: [u8; 0x678 - 0x5fb],
    pub(crate) sequence: u64,
    reserved_16: [u8; OWN_AT - 0x680],
    pub(crate) users: AtomicI32,
    pub(crate) has_snapshots: AtomicBool,
    pub(crate) session: u32,
    narrow_peb: u64,
}

const _: () = {
    assert!(offset_of!(Process, tables) == 0x28);
    assert!(offset_of!(Process, id) == 0x1d0);
    assert!(offset_of!(Process, flags) == 0x1f4);
    assert!(offset_of!(Process, token) == 0x248);
    assert!(offset_of!(Process, image_base) == 0x2b0);
    assert!(offset_of!(Process, parent) == 0x2d0);
    assert!(offset_of!(Process, peb) == 0x2e0);
    assert!(offset_of!(Process, narrow) == 0x310);
    assert!(offset_of!(Process, name) == 0x338);
    assert!(offset_of!(Process, image) == 0x350);
    assert!(offset_of!(Process, threads) == 0x370);
    assert!(offset_of!(Process, exit_status) == 0x554);
    assert!(offset_of!(Process, ended) == 0x5c0);
    assert!(offset_of!(Process, protection) == 0x5fa);
    assert!(offset_of!(Process, sequence) == 0x678);
    assert!(offset_of!(Process, users) == OWN_AT);
};

pub(crate) static INITIAL: AtomicPtr<Process> = AtomicPtr::new(ptr::null_mut());

struct Known {
    processes: UnsafeCell<ListEntry>,
    threads: UnsafeCell<[ListEntry; BUCKETS]>,
}

unsafe impl Send for Known {}

static KNOWN: Spin<Known> = Spin::new(Known {
    processes: UnsafeCell::new(ListEntry::NONE),
    threads: UnsafeCell::new([const { ListEntry::NONE }; BUCKETS]),
});

impl Known {
    fn processes(&self) -> *mut ListEntry {
        self.processes.get()
    }

    fn threads(&self, id: u64) -> *mut ListEntry {
        let bucket = (id / ID_STEP) as usize % BUCKETS;
        unsafe { self.threads.get().cast::<ListEntry>().add(bucket) }
    }

    unsafe fn process(&self, id: u64) -> Option<NonNull<Process>> {
        let mut entries = unsafe { ListEntry::iterate(self.processes()) };
        let found = entries.find(|&entry| unsafe { (*process_in(entry)).id } == id)?;
        NonNull::new(unsafe { process_in(found) })
    }

    unsafe fn thread(&self, id: u64) -> Option<NonNull<Thread>> {
        let mut entries = unsafe { ListEntry::iterate(self.threads(id)) };
        let found = entries.find(|&entry| unsafe { (*known_thread(entry)).client.thread } == id)?;
        NonNull::new(unsafe { known_thread(found) })
    }
}

unsafe fn process_in(entry: *mut ListEntry) -> *mut Process {
    unsafe { entry.byte_sub(offset_of!(Process, entry)).cast() }
}

unsafe fn known_thread(entry: *mut ListEntry) -> *mut Thread {
    unsafe { entry.byte_sub(offset_of!(Thread, known)).cast() }
}

unsafe fn thread_in(entry: *mut ListEntry) -> *mut Thread {
    unsafe { entry.byte_sub(offset_of!(Thread, entry)).cast() }
}

impl Process {
    pub(crate) fn shape() -> ProcessShape {
        ProcessShape {
            len: size_of::<Self>() as u16,
            peb_at: offset_of!(Self, peb) as u16,
            parent_at: offset_of!(Self, parent) as u16,
            tables_at: offset_of!(Self, tables) as u16,
        }
    }

    pub(crate) unsafe fn id(this: *const Self) -> u64 {
        unsafe { (*this).id }
    }

    pub(crate) unsafe fn tables(this: *const Self) -> u64 {
        unsafe { (*this).tables }
    }

    pub(crate) unsafe fn name(this: *mut Self) -> *mut u8 {
        unsafe { (&raw mut (*this).name).cast() }
    }

    pub(crate) unsafe fn exit_status(this: *const Self) -> u32 {
        unsafe { (*this).exit_status }
    }

    pub(crate) unsafe fn is_exiting(this: *const Self) -> bool {
        unsafe { (*this).flags & IS_EXITING != 0 }
    }

    pub(crate) unsafe fn narrow_peb(this: *const Self) -> u64 {
        unsafe { (*this).narrow_peb }
    }

    pub(crate) unsafe fn enter(this: *mut Self) {
        unsafe {
            if !this.is_null() && cpu::tables() != (*this).tables {
                cpu::set_tables((*this).tables);
            }
        }
    }

    pub(crate) unsafe fn add_user(this: *mut Self) {
        unsafe { (*this).users.fetch_add(1, Ordering::AcqRel) };
    }

    pub(crate) unsafe fn remove_user(this: *mut Self) {
        unsafe {
            if (*this).users.fetch_sub(1, Ordering::AcqRel) == 1 {
                user::drop_snapshots(this);
            }
        }
    }
}

unsafe fn create(id: u64, tables: u64) -> Option<NonNull<Process>> {
    let made = object::create(&object::PROCESS, size_of::<Process>())?.cast::<Process>();
    let process = made.as_ptr();
    unsafe {
        Header::begin(&raw mut (*process).header, kind::PROCESS, 0);
        (*process).tables = tables;
        (*process).id = id;
        (*process).priority = NORMAL_PRIORITY;
        (*process).exit_status = STILL_ACTIVE;
        (*process).highest_address = user::HIGHEST_ADDRESS;
        ListEntry::begin(&raw mut (*process).threads_of_kernel);
        ListEntry::begin(&raw mut (*process).threads);
        ListEntry::begin(&raw mut (*process).entry);
    }
    Some(made)
}

pub(crate) fn begin() {
    unsafe {
        {
            let known = KNOWN.lock();
            ListEntry::begin(known.processes());
            for bucket in 0..BUCKETS as u64 {
                ListEntry::begin(known.threads(bucket * ID_STEP));
            }
        }
        let made = create(SYSTEM, cpu::tables()).expect("memory for a process");
        let process = made.as_ptr();
        ptr::copy_nonoverlapping(
            SYSTEM_NAME.as_ptr(),
            Process::name(process),
            SYSTEM_NAME.len(),
        );
        (*process).created = time::system_time();
        ListEntry::insert_before(KNOWN.lock().processes(), &raw mut (*process).entry);
        INITIAL.store(process, Ordering::Release);
        processor::adopt_idle_threads(process);
    }
}

pub(crate) fn all() -> *mut ListEntry {
    KNOWN.lock().processes()
}

pub(crate) fn system() -> *mut Process {
    INITIAL.load(Ordering::Acquire)
}

unsafe fn stand_in(id: u64) -> Result<NonNull<Process>, u32> {
    let mut facts = MaybeUninit::<ProcessFacts>::zeroed();
    machine::serve(
        Service::DescribeProcess,
        [id, facts.as_mut_ptr() as u64, 0, 0],
    )?;
    let facts = unsafe { facts.assume_init() };
    let tables = space::begin_program().ok_or(NO_MEMORY)?;
    unsafe {
        let made = create(id, tables).ok_or(NO_MEMORY)?;
        let process = made.as_ptr();
        (*process).created = facts.created;
        (*process).parent = facts.parent;
        (*process).peb = facts.peb;
        (*process).narrow_peb = facts.narrow_peb;
        (*process).image_base = facts.image_base;
        (*process).session = facts.session as u32;
        (*process).sequence = facts.sequence;
        if facts.narrow_peb != 0 {
            (*process).narrow = &raw mut (*process).narrow_peb;
        }
        let name = Process::name(process);
        ptr::copy_nonoverlapping(facts.name.as_ptr(), name, NAME_LEN);
        let len = facts.path_len as usize * 2;
        let head = size_of::<UnicodeString>();
        let text = memory::take(head + len + 2, TAG).ok_or(NO_MEMORY)?;
        let letters = text.add(head).cast::<u16>().as_ptr();
        ptr::copy_nonoverlapping(facts.path.as_ptr(), letters, len / 2);
        letters.add(len / 2).write(0);
        text.cast::<UnicodeString>().write(UnicodeString {
            len: len as u16,
            room: len as u16 + 2,
            letters,
        });
        (*process).image = text.cast().as_ptr();
        Ok(made)
    }
}

pub(crate) fn find(id: u64) -> Result<NonNull<Process>, u32> {
    let look = || unsafe {
        let known = KNOWN.lock();
        let found = known.process(id)?;
        object::reference(found.cast());
        Some(found)
    };
    if let Some(found) = look() {
        return Ok(found);
    }
    let made = unsafe { stand_in(id) }?;
    let first = {
        let known = KNOWN.lock();
        let first = unsafe { known.process(id) };
        let entry = unsafe { &raw mut (*made.as_ptr()).entry };
        if first.is_none() {
            unsafe { ListEntry::insert_before(known.processes(), entry) };
        }
        unsafe { object::reference(first.unwrap_or(made).cast()) };
        first
    };
    if let Some(first) = first {
        unsafe { object::dereference(made.cast()) };
        return Ok(first);
    }
    Ok(made)
}

pub(crate) fn known(id: u64) -> Option<NonNull<Process>> {
    let known = KNOWN.lock();
    unsafe {
        let found = known.process(id)?;
        object::reference(found.cast());
        Some(found)
    }
}

pub(crate) fn known_client(id: u64) -> Option<NonNull<Thread>> {
    let known = KNOWN.lock();
    unsafe {
        let found = known.thread(id)?;
        object::reference(found.cast());
        Some(found)
    }
}

pub(crate) fn find_thread(id: u64) -> Result<NonNull<Thread>, u32> {
    if let Some(found) = known_client(id) {
        return Ok(found);
    }
    let mut facts = MaybeUninit::<ThreadFacts>::zeroed();
    machine::serve(
        Service::DescribeThread,
        [id, facts.as_mut_ptr() as u64, 0, 0],
    )?;
    let facts = unsafe { facts.assume_init() };
    let process = find(facts.process)?;
    let made = unsafe { thread::stand_in(process.as_ptr(), id, &facts) };
    unsafe { object::dereference(process.cast()) };
    let made = made.ok_or(NO_MEMORY)?;
    let known = KNOWN.lock();
    let first = unsafe { known.thread(id) }.unwrap_or(made);
    unsafe { object::reference(first.cast()) };
    drop(known);
    if first != made {
        unsafe {
            discharge(made.as_ptr());
            object::dereference(made.cast());
        }
    }
    Ok(first)
}

pub(crate) unsafe fn enlist(process: *mut Process, thread: *mut Thread) {
    let known = KNOWN.lock();
    unsafe {
        object::reference(NonNull::new_unchecked(process.cast()));
        (*process).thread_count += 1;
        ListEntry::insert_before(&raw mut (*process).threads, &raw mut (*thread).entry);
        ListEntry::insert_before(
            &raw mut (*process).threads_of_kernel,
            &raw mut (*thread).entry_of_kernel,
        );
        let id = (*thread).client.thread;
        ListEntry::insert_before(known.threads(id), &raw mut (*thread).known);
    }
}

pub(crate) unsafe fn discharge(thread: *mut Thread) {
    let _known = KNOWN.lock();
    unsafe {
        if ListEntry::is_empty(&raw const (*thread).known) {
            return;
        }
        (*(*thread).process).thread_count -= 1;
        ListEntry::remove(&raw mut (*thread).entry);
        ListEntry::remove(&raw mut (*thread).entry_of_kernel);
        ListEntry::remove(&raw mut (*thread).known);
    }
}

pub(crate) unsafe fn delete_thread(thread: NonNull<u8>) {
    let process = unsafe { (*thread.cast::<Thread>().as_ptr()).process };
    if let Some(process) = NonNull::new(process.cast::<u8>()) {
        unsafe { object::dereference(process) };
    }
}

pub(crate) unsafe fn delete(process: NonNull<u8>) {
    unsafe {
        let process = process.cast::<Process>().as_ptr();
        space::end_program((*process).tables);
        if let Some(image) = NonNull::new((*process).image) {
            memory::give_back(image.cast());
        }
    }
}

pub(crate) unsafe fn note_ending(process: NonNull<Process>, status: u32) {
    unsafe {
        let this = process.as_ptr();
        (*this).exit_status = status;
        (*this).ended = time::system_time();
        (*this).flags |= IS_EXITING;
    }
}

pub(crate) unsafe fn note_ended(process: NonNull<Process>) {
    unsafe {
        let this = process.as_ptr();
        dispatcher::set_signal(&raw mut (*this).header, 1);
        let known = KNOWN.lock();
        let was_known = !ListEntry::is_empty(&raw const (*this).entry);
        ListEntry::remove(&raw mut (*this).entry);
        drop(known);
        if was_known {
            object::dereference(process.cast());
        }
    }
}

pub(crate) unsafe fn next(after: *mut Process) -> Option<NonNull<Process>> {
    let known = KNOWN.lock();
    unsafe {
        let head = known.processes();
        let entry = if after.is_null() {
            (*head).next
        } else {
            (*after).entry.next
        };
        if ptr::eq(entry, head) || ptr::eq(entry, &raw const (*after).entry) {
            return None;
        }
        let found = NonNull::new(process_in(entry))?;
        object::reference(found.cast());
        Some(found)
    }
}

pub(crate) unsafe fn next_thread(
    process: *mut Process,
    after: *mut Thread,
) -> Option<NonNull<Thread>> {
    let _known = KNOWN.lock();
    unsafe {
        let head = &raw mut (*process).threads;
        let entry = if after.is_null() {
            (*head).next
        } else {
            (*after).entry.next
        };
        if ptr::eq(entry, head) || !after.is_null() && ptr::eq(entry, &raw const (*after).entry) {
            return None;
        }
        let found = NonNull::new(thread_in(entry))?;
        object::reference(found.cast());
        Some(found)
    }
}

pub(crate) fn current() -> *mut Process {
    let process = unsafe { (*Thread::current()).apc_state.process };
    if process.is_null() { system() } else { process }
}
