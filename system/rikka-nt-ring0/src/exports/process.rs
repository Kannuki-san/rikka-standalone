use core::mem::MaybeUninit;
use core::ptr::{self, NonNull};

use rikka_nt_executive::Tag;

use super::object::ClientId;
use super::system;
use crate::asynchronous::{self, Call, KernelRoutine, NormalRoutine, Routines, RundownRoutine};
use crate::attributes::Attributes;
use crate::driver::UnicodeString;
use crate::exception;
use crate::exports::SystemCallNumber;
use crate::exports::zw;
use crate::object::{self};
use crate::process::{self, Process};
use crate::status::{ACCESS_VIOLATION, INSUFFICIENT_RESOURCES, NOT_FOUND, SUCCESS};
use crate::thread::{self, Routine, Thread};
use crate::user::{self, Inside};
use crate::{foreign, io, memory};

const TAG: Tag = Tag(u32::from_le_bytes(*b"PsEx"));
const PROCESS_IS_TERMINATING: u32 = 0xc000_010a;
const NORMAL_PRIORITY: i8 = 8;
const PROTECTION_KIND: u8 = 7;

pub(super) unsafe extern "win64" fn look_up(id: u64, to: *mut *mut Process) -> u32 {
    match process::find(id) {
        Ok(found) => {
            unsafe { to.write(found.as_ptr()) };
            SUCCESS
        }
        Err(status) => status,
    }
}

pub(super) unsafe extern "win64" fn look_up_thread(id: u64, to: *mut *mut Thread) -> u32 {
    match process::find_thread(id) {
        Ok(found) => {
            unsafe { to.write(found.as_ptr()) };
            SUCCESS
        }
        Err(status) => status,
    }
}

pub(super) unsafe extern "win64" fn look_up_client(
    client: *const ClientId,
    process: *mut *mut Process,
    thread: *mut *mut Thread,
) -> u32 {
    unsafe {
        let ClientId { thread: id, .. } = client.read();
        let status = look_up_thread(id, thread);
        if status == SUCCESS && !process.is_null() {
            let found = (**thread).process;
            object::reference(NonNull::new_unchecked(found.cast()));
            process.write(found);
        }
        status
    }
}

macro_rules! facts {
    ($($name:ident: $kind:ty = $from:expr;)*) => {
        $(pub(super) unsafe extern "win64" fn $name(process: *mut Process) -> $kind {
            let get: unsafe fn(*mut Process) -> $kind = $from;
            unsafe { get(process) }
        })*
    };
}

facts! {
    id: u64 = |process| unsafe { Process::id(process) };
    parent: u64 = |process| unsafe { (*process).parent };
    created: u64 = |process| unsafe { (*process).created };
    peb: u64 = |process| unsafe { (*process).peb };
    narrow_peb: u64 = |process| unsafe { Process::narrow_peb(process) };
    image_base: u64 = |process| unsafe { (*process).image_base };
    session: u32 = |process| unsafe { (*process).session };
    exit_status: u32 = |process| unsafe { Process::exit_status(process) };
    name: *mut u8 = |process| unsafe { Process::name(process) };
    sequence: u64 = |process| unsafe { (*process).sequence };
    is_exiting: u8 = |process| unsafe { Process::is_exiting(process) }.into();
    is_protected: u8 = |process| unsafe { (*process).protection & PROTECTION_KIND != 0 }.into();
    protection: u8 = |process| unsafe { (*process).protection };
    is_system: u8 = |process| ptr::eq(process, process::system()).into();
}

pub(super) unsafe extern "win64" fn begin_staying(process: *mut Process) -> u32 {
    if unsafe { Process::is_exiting(process) } {
        PROCESS_IS_TERMINATING
    } else {
        SUCCESS
    }
}

pub(super) extern "win64" fn current_session() -> u32 {
    unsafe { (*process::current()).session }
}

pub(super) unsafe extern "win64" fn thread_id(thread: *const Thread) -> u64 {
    unsafe { (*thread).client.thread }
}

pub(super) unsafe extern "win64" fn thread_process_id(thread: *const Thread) -> u64 {
    unsafe { (*thread).client.process }
}

pub(super) unsafe extern "win64" fn thread_process(thread: *const Thread) -> *mut Process {
    unsafe { (*thread).process }
}

pub(super) unsafe extern "win64" fn thread_session(thread: *const Thread) -> u32 {
    unsafe { (*(*thread).process).session }
}

pub(super) unsafe extern "win64" fn thread_teb(thread: *const Thread) -> u64 {
    unsafe { (*thread).teb }
}

pub(super) unsafe extern "win64" fn thread_created(thread: *const Thread) -> u64 {
    unsafe { (*thread).created }
}

pub(super) unsafe extern "win64" fn win32_thread(thread: *const Thread) -> u64 {
    unsafe { (*thread).win32_thread() }
}

pub(super) unsafe extern "win64" fn is_terminating(thread: *const Thread) -> u8 {
    unsafe { Thread::is_terminated(thread) }.into()
}

pub(super) unsafe extern "win64" fn is_system_thread(thread: *const Thread) -> u8 {
    unsafe { Thread::is_of_system(thread) }.into()
}

pub(super) unsafe extern "win64" fn thread_exit_status(thread: *const Thread) -> u32 {
    unsafe { Thread::exit_status(thread) }
}

pub(super) unsafe extern "win64" fn previous_mode() -> u8 {
    unsafe { (*Thread::current()).previous_mode }
}

pub(super) unsafe extern "win64" fn next_process(after: *mut Process) -> *mut Process {
    let found = unsafe { process::next(after) };
    if let Some(after) = NonNull::new(after.cast()) {
        unsafe { object::dereference(after) };
    }
    found.map_or(ptr::null_mut(), NonNull::as_ptr)
}

pub(super) unsafe extern "win64" fn next_thread(
    process: *mut Process,
    after: *mut Thread,
) -> *mut Thread {
    let found = unsafe { process::next_thread(process, after) };
    if let Some(after) = NonNull::new(after.cast()) {
        unsafe { object::dereference(after) };
    }
    found.map_or(ptr::null_mut(), NonNull::as_ptr)
}

pub(super) unsafe extern "win64" fn locate_image(
    process: *mut Process,
    to: *mut *mut UnicodeString,
) -> u32 {
    unsafe {
        let from = (*process).image;
        let UnicodeString { len, letters, .. } = if from.is_null() {
            UnicodeString::EMPTY
        } else {
            from.read()
        };
        let head = size_of::<UnicodeString>();
        let Some(made) = memory::take(head + usize::from(len) + 2, TAG) else {
            return INSUFFICIENT_RESOURCES;
        };
        let copy = made.add(head).cast::<u16>().as_ptr();
        let count = usize::from(len / 2);
        if count != 0 {
            ptr::copy_nonoverlapping(letters, copy, count);
        }
        copy.add(count).write(0);
        made.cast::<UnicodeString>().write(UnicodeString {
            len,
            room: len + 2,
            letters: copy,
        });
        to.write(made.cast().as_ptr());
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn image_file(process: *mut Process, to: *mut *mut u8) -> u32 {
    unsafe {
        let image = (*process).image;
        if image.is_null() {
            return NOT_FOUND;
        }
        match io::file_of_path(&*image) {
            Ok(file) => {
                to.write(file.as_ptr());
                SUCCESS
            }
            Err(status) => status,
        }
    }
}

#[repr(C)]
pub(super) struct Attachment {
    lists: [u64; 4],
    process: *mut Process,
    more: u64,
}

const IS_ALREADY_THERE: *mut Process = ptr::without_provenance_mut(1);

pub(super) unsafe extern "win64" fn attach(process: *mut Process, kept: *mut Attachment) {
    unsafe {
        let thread = Thread::current();
        let current = (*thread).apc_state.process;
        if ptr::eq(current, process) {
            (*kept).process = IS_ALREADY_THERE;
            return;
        }
        (*kept).process = current;
        (*kept).more = (*thread).apc_state_index.into();
        if (*thread).apc_state_index == 0 {
            (*thread).saved_apc_state.process = current;
        }
        core::mem::forget(Inside::enter(process));
        (*thread).apc_state_index = 1;
    }
}

pub(super) unsafe extern "win64" fn detach(kept: *mut Attachment) {
    unsafe {
        let before = (*kept).process;
        if ptr::eq(before, IS_ALREADY_THERE) {
            return;
        }
        let thread = Thread::current();
        let process = (*thread).apc_state.process;
        (*thread).apc_state_index = (*kept).more as u8;
        drop(Inside::resume(process, before));
    }
}

pub(super) unsafe extern "win64" fn attach_plainly(process: *mut Process) {
    unsafe {
        let mut kept = MaybeUninit::<Attachment>::zeroed();
        attach(process, kept.as_mut_ptr());
    }
}

pub(super) unsafe extern "win64" fn detach_plainly() {
    unsafe {
        let thread = Thread::current();
        if (*thread).apc_state_index != 0 {
            let process = (*thread).apc_state.process;
            (*thread).apc_state_index = 0;
            drop(Inside::resume(process, (*thread).saved_apc_state.process));
        }
    }
}

pub(super) unsafe extern "win64" fn copy_memory(
    from_process: *mut Process,
    from: *const u8,
    to_process: *mut Process,
    to: *mut u8,
    len: usize,
    mode: u8,
    copied: *mut usize,
) -> u32 {
    const PART: usize = 0x1000;
    let is_program = |address: u64| address.saturating_add(len as u64) <= user::HIGHEST_ADDRESS + 1;
    if mode != 0 && !(is_program(from as u64) && is_program(to as u64)) {
        return ACCESS_VIOLATION;
    }
    let Some(room) = memory::take(PART, TAG) else {
        return INSUFFICIENT_RESOURCES;
    };
    let mut done = 0;
    let mut status = SUCCESS;
    while done < len && status == SUCCESS {
        let part = (len - done).min(PART);
        status = unsafe {
            let read = {
                let _inside = Inside::enter(from_process);
                exception::copy_safely(room.as_ptr(), from.add(done), part)
            };
            if read {
                let _inside = Inside::enter(to_process);
                if exception::copy_safely(to.add(done), room.as_ptr(), part) {
                    SUCCESS
                } else {
                    ACCESS_VIOLATION
                }
            } else {
                ACCESS_VIOLATION
            }
        };
        if status == SUCCESS {
            done += part;
        }
    }
    unsafe {
        memory::give_back(room);
        if let Some(copied) = copied.as_mut() {
            *copied = done;
        }
    }
    status
}

pub(super) unsafe extern "win64" fn create_system_thread(
    handle: *mut u64,
    _access: u32,
    _attributes: *const u8,
    owner: u64,
    client: *mut ClientId,
    routine: Routine,
    context: *mut u8,
) -> u32 {
    unsafe {
        let owner = if owner == 0 {
            process::system()
        } else {
            match super::object::bring_of(owner, &object::PROCESS) {
                Ok(found) => found.cast().as_ptr(),
                Err(status) => return status,
            }
        };
        let made = thread::create_in(owner, routine, context, NORMAL_PRIORITY);
        if !ptr::eq(owner, process::system()) {
            object::dereference(NonNull::new_unchecked(owner.cast()));
        }
        let Some(made) = made else {
            return INSUFFICIENT_RESOURCES;
        };
        if let Some(client) = client.as_mut() {
            *client = made.as_ref().client.into();
        }
        const ALL_ACCESS: u32 = 0x001f_ffff;
        let opened = object::open(made.cast(), ALL_ACCESS);
        object::dereference(made.cast());
        let Some(opened) = opened else {
            return INSUFFICIENT_RESOURCES;
        };
        handle.write(opened);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn primary_token(process: *mut Process) -> *mut u8 {
    const READS: u64 = 0x0002_0008;
    let mut token = 0_u64;
    let to = (&raw mut token) as u64;
    let status = with_process(process, |handle| {
        system::invoke(zw!("ZwOpenProcessTokenEx"), &[handle, READS, 0, to])
    });
    if status != SUCCESS {
        return ptr::null_mut();
    }
    let found = unsafe { foreign::bring(token, 0) };
    system::invoke(zw!("ZwClose"), &[token]);
    found.map_or(ptr::null_mut(), |(token, _)| token.as_ptr())
}

const ALL_ACCESS: u64 = 0x001f_ffff;

fn open_client(call: SystemCallNumber, client: [u64; 2]) -> Result<u64, u32> {
    let mut handle = 0_u64;
    let status = system::invoke(
        call,
        &[
            (&raw mut handle) as u64,
            ALL_ACCESS,
            Attributes::NONE.address(),
            client.as_ptr() as u64,
        ],
    );
    if status == SUCCESS {
        Ok(handle)
    } else {
        Err(status)
    }
}

pub(super) unsafe fn open_process(process: *mut Process) -> Result<u64, u32> {
    open_client(zw!("ZwOpenProcess"), [unsafe { Process::id(process) }, 0])
}

pub(super) unsafe fn open_thread(thread: *mut Thread) -> Result<u64, u32> {
    open_client(zw!("ZwOpenThread"), [0, unsafe { (*thread).client.thread }])
}

pub(super) fn with_process(process: *mut Process, act: impl FnOnce(u64) -> u32) -> u32 {
    match unsafe { open_process(process) } {
        Ok(handle) => {
            let status = act(handle);
            system::invoke(zw!("ZwClose"), &[handle]);
            status
        }
        Err(status) => status,
    }
}

pub(super) fn with_thread(thread: *mut Thread, act: impl FnOnce(u64) -> u32) -> u32 {
    match unsafe { open_thread(thread) } {
        Ok(handle) => {
            let status = act(handle);
            system::invoke(zw!("ZwClose"), &[handle]);
            status
        }
        Err(status) => status,
    }
}

unsafe fn tell_of_token(flags: [*mut u8; 2], place: *mut u32, level: u32) {
    unsafe {
        for flag in flags {
            if let Some(flag) = flag.as_mut() {
                *flag = 0;
            }
        }
        if let Some(place) = place.as_mut() {
            *place = level;
        }
    }
}

pub(super) unsafe extern "win64" fn thread_token(
    thread: *mut Thread,
    copies: *mut u8,
    effective_only: *mut u8,
    level: *mut u32,
) -> *mut u8 {
    const READS: u64 = 0x0002_0008;
    const IMPERSONATES: u32 = 2;
    unsafe {
        let assumed = Thread::assumed_token(thread);
        if !assumed.is_null() || Thread::is_of_system(thread) {
            if let Some(token) = NonNull::new(assumed) {
                object::reference(token);
            }
            tell_of_token([copies, effective_only], level, IMPERSONATES);
            return assumed;
        }
    }
    let mut token = 0_u64;
    let to = (&raw mut token) as u64;
    let status = with_thread(thread, |handle| {
        system::invoke(zw!("ZwOpenThreadTokenEx"), &[handle, READS, 1, 0, to])
    });
    if status != SUCCESS {
        return ptr::null_mut();
    }
    let found = unsafe { foreign::bring(token, 0) };
    system::invoke(zw!("ZwClose"), &[token]);
    unsafe {
        tell_of_token([copies, effective_only], level, IMPERSONATES);
    }
    found.map_or(ptr::null_mut(), |(token, _)| token.as_ptr())
}

pub(super) unsafe extern "win64" fn begin_apc(
    call: *mut Call,
    thread: *mut Thread,
    state: i32,
    kernel: KernelRoutine,
    rundown: Option<RundownRoutine>,
    normal: Option<NormalRoutine>,
    mode: i8,
    context: u64,
) {
    let routines = Routines {
        kernel,
        rundown,
        normal,
    };
    unsafe { Call::begin(call, thread, state, routines, mode, context) };
}

pub(super) unsafe extern "win64" fn queue_apc(
    call: *mut Call,
    first: u64,
    second: u64,
    _boost: i32,
) -> u8 {
    unsafe { asynchronous::queue(call, first, second) }.into()
}

pub(super) unsafe extern "win64" fn remove_apc(call: *mut Call) -> u8 {
    unsafe { asynchronous::remove(call) }.into()
}

pub(super) extern "win64" fn current_narrow_peb() -> u64 {
    unsafe { Process::narrow_peb(process::current()) }
}

pub(super) extern "win64" fn current_teb() -> u64 {
    unsafe { (*Thread::current()).teb }
}

pub(super) extern "win64" fn current_win32_thread() -> u64 {
    unsafe { (*Thread::current()).win32_thread() }
}

pub(super) unsafe extern "win64" fn debug_port(process: *mut Process) -> u64 {
    const DEBUG_PORT: u64 = 7;
    if ptr::eq(process, process::system()) {
        return 0;
    }
    let mut port = 0_u64;
    let to = (&raw mut port) as u64;
    with_process(process, |handle| {
        system::invoke(
            zw!("ZwQueryInformationProcess"),
            &[handle, DEBUG_PORT, to, size_of::<u64>() as u64, 0],
        )
    });
    port
}

pub(super) unsafe extern "win64" fn is_debugged(process: *mut Process) -> u8 {
    (unsafe { debug_port(process) } != 0).into()
}
