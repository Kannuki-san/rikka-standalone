use core::mem::{MaybeUninit, offset_of, size_of};
use core::ptr::{self, NonNull};
use core::slice;

use rikka_nt_executive::Tag;
use rikka_nt_ring0_abi::{ObjectFacts, ObjectKind, SYSTEM_HANDLES, Service, SystemCall};

use crate::dispatcher::{self, Header, Mutant, Semaphore, Timer, kind};
use crate::driver::UnicodeString;
use crate::exports::zw;
use crate::level::{self, DISPATCH, Spin};
use crate::list::ListEntry;
use crate::object::{self, Type};
use crate::process;
use crate::status::{INSUFFICIENT_RESOURCES, INVALID_HANDLE, NOT_SUPPORTED, TIMEOUT};
use crate::thread::Thread;
use crate::{exports, io, machine, memory, time};

const TAG: Tag = Tag(u32::from_le_bytes(*b"Frgn"));
const BODY_LEN: usize = 0x80;
const LIMIT: i32 = i32::MAX;

#[repr(C)]
struct Foreign {
    body: [u64; BODY_LEN / 8],
    entry: ListEntry,
    kind: u64,
    id: u64,
    handle: u64,
    access: u32,
    name: UnicodeString,
}

struct Known(ListEntry);

unsafe impl Send for Known {}

static KNOWN: Spin<Known> = Spin::new(Known(ListEntry::NONE));

pub(crate) fn begin() {
    let mut known = KNOWN.lock();
    unsafe { ListEntry::begin(&raw mut known.0) };
}

unsafe fn foreign_in(entry: *mut ListEntry) -> *mut Foreign {
    unsafe { entry.byte_sub(offset_of!(Foreign, entry)).cast() }
}

fn type_for(kind: u64) -> &'static Type {
    const TOKEN: u64 = ObjectKind::Token as u64;
    const EVENT: u64 = ObjectKind::Event as u64;
    const SEMAPHORE: u64 = ObjectKind::Semaphore as u64;
    const MUTANT: u64 = ObjectKind::Mutant as u64;
    const SECTION: u64 = ObjectKind::Section as u64;
    const KEY: u64 = ObjectKind::Key as u64;
    const TIMER: u64 = ObjectKind::Timer as u64;
    const JOB: u64 = ObjectKind::Job as u64;
    const COMPLETION: u64 = ObjectKind::Completion as u64;
    match kind {
        TOKEN => &object::TOKEN,
        EVENT => &object::EVENT,
        SEMAPHORE => &object::SEMAPHORE,
        MUTANT => &object::MUTANT,
        SECTION => &object::SECTION,
        KEY => &object::KEY,
        TIMER => &object::TIMER,
        JOB => &object::JOB,
        COMPLETION => &object::COMPLETION,
        _ => &object::OTHER,
    }
}

unsafe fn begin_body(foreign: *mut Foreign, facts: &ObjectFacts) {
    unsafe {
        let body = foreign.cast::<Header>();
        let kind = type_for(facts.kind);
        if ptr::eq(kind, &object::EVENT) {
            Header::begin(body, kind::NOTIFICATION_EVENT + facts.detail as u8, 0);
        } else if ptr::eq(kind, &object::SEMAPHORE) {
            Semaphore::begin(body.cast(), 0, LIMIT);
        } else if ptr::eq(kind, &object::MUTANT) {
            Mutant::begin(body.cast());
        } else if ptr::eq(kind, &object::TIMER) {
            Timer::begin(body.cast(), kind::NOTIFICATION_TIMER + facts.detail as u8);
        } else {
            return;
        }
        Header::mark_foreign(body);
    }
}

fn close(handle: u64) {
    if handle != 0 {
        exports::invoke(zw!("ZwClose"), &[handle]);
    }
}

unsafe fn stand_in(facts: &ObjectFacts) -> Result<NonNull<u8>, u32> {
    let is_same = |foreign: *mut Foreign| unsafe {
        facts.id != 0 && (*foreign).id == facts.id && (*foreign).kind == facts.kind
    };
    let look = |known: &mut Known| unsafe {
        let mut entries = ListEntry::iterate(&raw mut known.0);
        let found = entries.find(|&entry| is_same(foreign_in(entry)))?;
        let found = NonNull::new_unchecked(foreign_in(found).cast::<u8>());
        object::reference(found);
        Some(found)
    };
    let found = look(&mut KNOWN.lock());
    if let Some(found) = found {
        close(facts.handle);
        return Ok(found);
    }
    let len = facts.name_len as usize * 2;
    let made = object::create(type_for(facts.kind), size_of::<Foreign>() + len + 2);
    let made = made.ok_or(INSUFFICIENT_RESOURCES)?;
    unsafe {
        let foreign = made.cast::<Foreign>().as_ptr();
        begin_body(foreign, facts);
        (*foreign).kind = facts.kind;
        (*foreign).id = facts.id;
        (*foreign).handle = facts.handle;
        (*foreign).access = facts.access as u32;
        let letters = foreign.add(1).cast::<u16>();
        ptr::copy_nonoverlapping(facts.name.as_ptr(), letters, len / 2);
        (*foreign).name = UnicodeString {
            len: len as u16,
            room: len as u16 + 2,
            letters,
        };
        let entry = &raw mut (*foreign).entry;
        ListEntry::begin(entry);
        let first = {
            let mut known = KNOWN.lock();
            let first = look(&mut known);
            if first.is_none() {
                ListEntry::insert_before(&raw mut known.0, entry);
            }
            first
        };
        if let Some(first) = first {
            object::dereference(made);
            return Ok(first);
        }
    }
    Ok(made)
}

pub(crate) unsafe fn forget(object: NonNull<u8>) {
    unsafe {
        let foreign = object.cast::<Foreign>().as_ptr();
        {
            let _known = KNOWN.lock();
            ListEntry::remove(&raw mut (*foreign).entry);
        }
        close((*foreign).handle);
    }
}

pub(crate) unsafe fn is(object: NonNull<u8>) -> bool {
    let kinds = [
        &object::TOKEN,
        &object::JOB,
        &object::COMPLETION,
        &object::EVENT,
        &object::MUTANT,
        &object::SEMAPHORE,
        &object::TIMER,
        &object::SECTION,
        &object::KEY,
        &object::OTHER,
    ];
    kinds
        .into_iter()
        .any(|kind| unsafe { object::is(object, kind) })
}

pub(crate) unsafe fn name(object: NonNull<u8>) -> UnicodeString {
    unsafe { (*object.cast::<Foreign>().as_ptr()).name }
}

pub(crate) unsafe fn name_place(object: NonNull<u8>) -> *mut UnicodeString {
    unsafe { &raw mut (*object.cast::<Foreign>().as_ptr()).name }
}

pub(crate) unsafe fn handle(object: NonNull<u8>) -> u64 {
    unsafe { (*object.cast::<Foreign>().as_ptr()).handle }
}

pub(crate) unsafe fn key_of(name: &UnicodeString) -> Option<NonNull<u8>> {
    let mut facts = MaybeUninit::<ObjectFacts>::zeroed();
    unsafe {
        let to = facts.as_mut_ptr();
        (*to).kind = ObjectKind::Key as u64;
        let len = usize::from(name.len / 2).min((*to).name.len());
        (*to).name_len = len as u64;
        ptr::copy_nonoverlapping(name.letters, (&raw mut (*to).name).cast(), len);
        stand_in(&*to).ok()
    }
}

pub(crate) unsafe fn bring(handle: u64, access: u32) -> Result<(NonNull<u8>, u32), u32> {
    let mut facts = MaybeUninit::<ObjectFacts>::zeroed();
    let owner = if handle >= SYSTEM_HANDLES {
        0
    } else {
        unsafe { process::Process::id(process::current()) }
    };
    let to = facts.as_mut_ptr() as u64;
    machine::serve(Service::BringHandle, [owner, handle, access.into(), to])?;
    let facts = unsafe { facts.assume_init_ref() };
    const PROCESS: u64 = ObjectKind::Process as u64;
    const THREAD: u64 = ObjectKind::Thread as u64;
    const FILE: u64 = ObjectKind::File as u64;
    const DRIVER_FILE: u64 = ObjectKind::DriverFile as u64;
    let object = match facts.kind {
        PROCESS => process::find(facts.id)?.cast(),
        THREAD => process::find_thread(facts.id)?.cast(),
        FILE => unsafe { io::stand_in_for_file(facts) }?,
        DRIVER_FILE => {
            let file = NonNull::new(facts.id as *mut u8).ok_or(INVALID_HANDLE)?;
            unsafe { object::reference(file) };
            file
        }
        _ => unsafe { stand_in(facts) }?,
    };
    Ok((object, facts.access as u32))
}

unsafe fn handle_of(object: *mut Header) -> u64 {
    unsafe { (*object.cast::<Foreign>()).handle }
}

pub(crate) unsafe fn set_signal(event: *mut Header, signal: i32) -> i32 {
    let mut before = 0_i32;
    let name = if signal > 0 {
        zw!("ZwSetEvent")
    } else {
        zw!("ZwResetEvent")
    };
    let handle = unsafe { handle_of(event) };
    exports::invoke(name, &[handle, (&raw mut before) as u64]);
    before
}

pub(crate) unsafe fn signal(object: *const Header) -> i32 {
    const LEN: u64 = 8;
    let mut state = [0_i32; 2];
    let handle = unsafe { handle_of(object.cast_mut()) };
    exports::invoke(
        zw!("ZwQueryEvent"),
        &[handle, 0, state.as_mut_ptr() as u64, LEN, 0],
    );
    state[1]
}

pub(crate) unsafe fn release(semaphore: *mut Header, count: i32) -> i32 {
    let mut before = 0_i32;
    let handle = unsafe { handle_of(semaphore) };
    let to = (&raw mut before) as u64;
    exports::invoke(zw!("ZwReleaseSemaphore"), &[handle, count as u64, to]);
    before
}

struct Watch {
    call: SystemCall,
    handles: NonNull<u64>,
    count: usize,
}

impl Watch {
    unsafe fn begin(objects: &[*mut Header], for_all: bool) -> Option<NonNull<Self>> {
        let len = size_of::<Self>() + (objects.len() + 1) * size_of::<u64>();
        let made = memory::take(len, TAG)?.cast::<Self>();
        unsafe {
            let handles = made.add(1).cast::<u64>();
            for (index, &object) in objects.iter().enumerate() {
                handles.add(index).write(handle_of(object));
            }
            let mut stop = 0_u64;
            const ALL_ACCESS: u64 = 0x001f_0003;
            exports::invoke(
                zw!("ZwCreateEvent"),
                &[(&raw mut stop) as u64, ALL_ACCESS, 0, 0, 0],
            );
            handles.add(objects.len()).write(stop);
            made.write(Self {
                call: SystemCall::default(),
                handles,
                count: objects.len(),
            });
            let this = made.as_ptr();
            let event = (&raw mut (*this).call.event).cast::<Header>();
            Header::begin(event, kind::NOTIFICATION_EVENT, 0);
            let token = (&raw mut (*this).call) as u64;
            let place = handles.as_ptr() as u64;
            let thread = (*Thread::current()).client.thread;
            let manner = u64::from(for_all) | thread << 32;
            let question = [place, objects.len() as u64, manner];
            machine::serve_later(Service::WaitForHandles, question, token);
        }
        Some(made)
    }

    unsafe fn event(this: NonNull<Self>) -> *mut Header {
        unsafe { (&raw mut (*this.as_ptr()).call.event).cast() }
    }

    unsafe fn end(this: NonNull<Self>) -> Result<Option<u64>, u32> {
        unsafe {
            let Self { handles, count, .. } = this.read();
            let stop = handles.add(count).read();
            exports::invoke(zw!("ZwSetEvent"), &[stop, 0]);
            dispatcher::wait_for(Self::event(this));
            let result = (&raw const (*this.as_ptr()).call.result).read_volatile();
            let status = (&raw const (*this.as_ptr()).call.status).read_volatile();
            close(stop);
            memory::give_back(this.cast());
            match status as u32 {
                0 => Ok((result < count as u64).then_some(result)),
                status => Err(status),
            }
        }
    }
}

pub(crate) fn any(objects: &[*mut Header]) -> bool {
    let is_foreign = |&object: &*mut Header| unsafe { Header::is_foreign(object) };
    objects.iter().any(is_foreign)
}

unsafe fn is_signalled(object: *mut Header) -> u32 {
    let now = [0_i64];
    let handle = unsafe { handle_of(object) };
    if level::current() >= DISPATCH {
        let is_set = unsafe { signal(object) } != 0;
        return if is_set { 0 } else { TIMEOUT };
    }
    exports::invoke(
        zw!("ZwWaitForSingleObject"),
        &[handle, 0, now.as_ptr() as u64],
    )
}

pub(crate) unsafe fn wait(objects: &[*mut Header], for_all: bool, limit: Option<u64>) -> u32 {
    const MOST: usize = 64;
    unsafe {
        if let [only] = objects
            && limit.is_some_and(|due| due <= time::interrupt_time())
        {
            return is_signalled(*only);
        }
        let mut order = [0_usize; MOST];
        let mut others = [ptr::null_mut::<Header>(); MOST];
        let mut locals = [ptr::null_mut::<Header>(); MOST + 1];
        let mut kept = [0_usize; MOST];
        let (mut foreign_count, mut local_count) = (0, 0);
        for (index, &object) in objects.iter().enumerate().take(MOST) {
            if Header::is_foreign(object) {
                others[foreign_count] = object;
                order[foreign_count] = index;
                foreign_count += 1;
            } else {
                locals[local_count] = object;
                kept[local_count] = index;
                local_count += 1;
            }
        }
        if for_all && local_count != 0 {
            return NOT_SUPPORTED;
        }
        let Some(watch) = Watch::begin(&others[..foreign_count], for_all) else {
            return INSUFFICIENT_RESOURCES;
        };
        locals[local_count] = Watch::event(watch);
        let count = local_count + 1;
        let len = count * size_of::<dispatcher::WaitBlock>();
        let Some(blocks) = memory::take(len, TAG) else {
            let _ = Watch::end(watch);
            return INSUFFICIENT_RESOURCES;
        };
        blocks.write_bytes(0, len);
        let first = slice::from_raw_parts(locals.as_ptr(), count);
        let status = dispatcher::wait(first, false, blocks.cast().as_ptr(), limit);
        memory::give_back(blocks);
        let found = Watch::end(watch);
        match (status as usize, found) {
            (index, _) if index < local_count => kept[index] as u32,
            (_, Ok(Some(_))) if for_all => 0,
            (_, Ok(Some(index))) => order[index as usize] as u32,
            (_, Ok(None)) => status,
            (_, Err(failure)) => failure,
        }
    }
}
