use core::mem::transmute;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use rikka_nt_ring0_abi::{Notice, NoticeKind, Service};

use super::object::{ClientId, TypePointer};
use super::{alarms, filters, power};
use crate::driver::UnicodeString;
use crate::io::{FileDeed, FileOpening};
use crate::level::Spin;
use crate::log;
use crate::object::{self, Type};
use crate::process::{self, Process};
use crate::status::{INVALID_PARAMETER, SUCCESS};
use crate::{client, foreign, io, machine};
use rikka_nt_ring0_abi::registry_deed;

const PROCEDURE_NOT_FOUND: u32 = 0xc000_007a;
const TOO_MANY: u32 = 0xc000_009a;
const ALTITUDE_COLLISION: u32 = 0xc01c_0011;
const MOST: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Process,
    ProcessDetailed,
    Thread,
    Image,
    Handles,
    Registry,
}

#[derive(Clone, Copy)]
struct Wish {
    kind: Kind,
    routine: u64,
    context: u64,
    more: [u64; 3],
    cookie: u64,
}

static WISHES: Spin<[Option<Wish>; MOST]> = Spin::new([None; MOST]);
static NEXT_COOKIE: AtomicU64 = AtomicU64::new(1);
static CALLS_IN_PROGRESS: AtomicI64 = AtomicI64::new(0);

fn bits_of(kind: Kind) -> u64 {
    match kind {
        Kind::Process | Kind::ProcessDetailed => {
            NoticeKind::ProcessBegins.bit() | NoticeKind::ProcessEnds.bit()
        }
        Kind::Thread => NoticeKind::ThreadBegins.bit() | NoticeKind::ThreadEnds.bit(),
        Kind::Image => NoticeKind::ImageMapped.bit(),
        Kind::Handles => NoticeKind::HandleAsked.bit() | NoticeKind::HandleMade.bit(),
        Kind::Registry => NoticeKind::Registry.bit(),
    }
}

pub(crate) fn tell_wanted() {
    let wanted = {
        let wishes = WISHES.lock();
        let kinds = wishes.iter().flatten().map(|wish| bits_of(wish.kind));
        kinds.fold(0, |all, bits| all | bits)
    };
    let others = [
        (io::volumes_are_filtered(), NoticeKind::FileAsked),
        (alarms::is_end_wanted(), NoticeKind::SystemEnds),
        (power::is_wanted(), NoticeKind::PowerChanged),
    ];
    let others = others.into_iter().filter(|(is_wanted, _)| *is_wanted);
    let wanted = others.fold(wanted, |wanted, (_, kind)| wanted | kind.bit());
    let wanted = wanted | filters::wanted();
    if let Err(status) = machine::serve(Service::WantNotices, [wanted, 0, 0, 0]) {
        log!("drivers do not hear what they want: {status:#x}");
    }
}

fn add(kind: Kind, routine: u64, context: u64, more: [u64; 3]) -> Result<u64, u32> {
    let cookie = NEXT_COOKIE.fetch_add(1, Ordering::Relaxed);
    {
        let mut wishes = WISHES.lock();
        let is_known = |wish: &Wish| wish.kind == kind && wish.routine == routine;
        if kind != Kind::Handles && kind != Kind::Registry && wishes.iter().flatten().any(is_known)
        {
            return Err(INVALID_PARAMETER);
        }
        let free = wishes.iter_mut().find(|wish| wish.is_none());
        *free.ok_or(TOO_MANY)? = Some(Wish {
            kind,
            routine,
            context,
            more,
            cookie,
        });
    }
    tell_wanted();
    Ok(cookie)
}

fn remove(is_it: impl Fn(&Wish) -> bool) -> Option<()> {
    {
        let mut wishes = WISHES.lock();
        let found = wishes
            .iter_mut()
            .find(|wish| wish.as_ref().is_some_and(&is_it));
        *found? = None;
    }
    tell_wanted();
    let still_runs = || CALLS_IN_PROGRESS.load(Ordering::Acquire) != 0;
    while still_runs() {
        crate::gate::wait_while(&raw const CALLS_IN_PROGRESS as u64, still_runs);
    }
    Some(())
}

struct Calls;

impl Calls {
    fn begin() -> Self {
        CALLS_IN_PROGRESS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for Calls {
    fn drop(&mut self) {
        if CALLS_IN_PROGRESS.fetch_sub(1, Ordering::AcqRel) == 1 {
            crate::gate::open(&raw const CALLS_IN_PROGRESS as u64);
        }
    }
}

fn wishes(is_wanted: impl Fn(Kind) -> bool) -> impl DoubleEndedIterator<Item = Wish> {
    let wishes = *WISHES.lock();
    let wanted = move |wish: &Wish| is_wanted(wish.kind);
    wishes.into_iter().flatten().filter(wanted)
}

fn change(kind: Kind, routine: u64, removes: bool) -> u32 {
    if removes {
        let is_it = |wish: &Wish| wish.kind == kind && wish.routine == routine;
        return remove(is_it).map_or(PROCEDURE_NOT_FOUND, |()| SUCCESS);
    }
    add(kind, routine, 0, [0; 3]).err().unwrap_or(SUCCESS)
}

pub(super) unsafe extern "win64" fn want_processes(routine: u64, removes: u8) -> u32 {
    change(Kind::Process, routine, removes != 0)
}

pub(super) unsafe extern "win64" fn want_processes_detailed(routine: u64, removes: u8) -> u32 {
    change(Kind::ProcessDetailed, routine, removes != 0)
}

pub(super) unsafe extern "win64" fn want_processes_of_kind(
    _kind: u32,
    routine: u64,
    removes: u8,
) -> u32 {
    change(Kind::ProcessDetailed, routine, removes != 0)
}

pub(super) unsafe extern "win64" fn want_threads(routine: u64) -> u32 {
    change(Kind::Thread, routine, false)
}

pub(super) unsafe extern "win64" fn want_threads_of_kind(_kind: u32, routine: u64) -> u32 {
    change(Kind::Thread, routine, false)
}

pub(super) unsafe extern "win64" fn unwant_threads(routine: u64) -> u32 {
    change(Kind::Thread, routine, true)
}

pub(super) unsafe extern "win64" fn want_images(routine: u64) -> u32 {
    change(Kind::Image, routine, false)
}

pub(super) unsafe extern "win64" fn want_images_extended(routine: u64, _flags: u64) -> u32 {
    change(Kind::Image, routine, false)
}

pub(super) unsafe extern "win64" fn unwant_images(routine: u64) -> u32 {
    change(Kind::Image, routine, true)
}

#[repr(C)]
pub(super) struct HandleRegistration {
    version: u16,
    count: u16,
    altitude: UnicodeString,
    context: u64,
    operations: *const HandleOperation,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct HandleOperation {
    kind: *const TypePointer,
    operations: u32,
    before: u64,
    after: u64,
}

const IS_FOR_THREADS: u64 = 1 << 32;

pub(super) unsafe extern "win64" fn want_handles(
    registration: *const HandleRegistration,
    to: *mut u64,
) -> u32 {
    const VERSION: u16 = 0x0100;
    unsafe {
        let registration = &*registration;
        if registration.version != VERSION || registration.count == 0 {
            return INVALID_PARAMETER;
        }
        let altitude = altitude_of(&registration.altitude);
        if wishes(|kind| kind == Kind::Handles).any(|wish| wish.context >> 32 == altitude) {
            return ALTITUDE_COLLISION;
        }
        let group = NEXT_COOKIE.fetch_add(1, Ordering::Relaxed);
        for index in 0..usize::from(registration.count) {
            let operation = registration.operations.add(index).read();
            let kind = (*operation.kind).0;
            let is_for_threads = ptr::eq(kind, &object::THREAD);
            if !is_for_threads && !ptr::eq(kind, &object::PROCESS) {
                forget_handles(group);
                return INVALID_PARAMETER;
            }
            let which = if is_for_threads { IS_FOR_THREADS } else { 0 };
            let more = [
                operation.after,
                u64::from(operation.operations) | which,
                registration.context,
            ];
            let context = altitude << 32 | group;
            if let Err(status) = add(Kind::Handles, operation.before, context, more) {
                forget_handles(group);
                return status;
            }
        }
        to.write(group);
    }
    SUCCESS
}

unsafe fn altitude_of(text: &UnicodeString) -> u64 {
    const SCALE: u64 = 1000;
    let len = usize::from(text.len / 2);
    let mut whole = 0_u64;
    for index in 0..len {
        let letter = unsafe { text.letters.add(index).read() };
        match u8::try_from(letter) {
            Ok(digit @ b'0'..=b'9') => {
                whole = whole.wrapping_mul(10) + u64::from(digit - b'0');
            }
            _ => whole = whole.wrapping_mul(SCALE).wrapping_add(index as u64),
        }
    }
    whole & u64::from(u32::MAX)
}

fn forget_handles(group: u64) {
    let is_of_group =
        |wish: &Wish| wish.kind == Kind::Handles && wish.context & u64::from(u32::MAX) == group;
    while remove(is_of_group).is_some() {}
}

pub(super) unsafe extern "win64" fn unwant_handles(group: u64) {
    forget_handles(group);
}

pub(super) extern "win64" fn handle_version() -> u16 {
    0x0100
}

pub(super) unsafe extern "win64" fn want_registry_plainly(
    routine: u64,
    context: u64,
    cookie: *mut u64,
) -> u32 {
    match add(Kind::Registry, routine, context, [0; 3]) {
        Ok(made) => {
            unsafe { cookie.write(made) };
            SUCCESS
        }
        Err(status) => status,
    }
}

pub(super) unsafe extern "win64" fn want_registry_extended(
    routine: u64,
    _altitude: *const UnicodeString,
    _driver: *const u8,
    context: u64,
    cookie: *mut u64,
    _reserved: u64,
) -> u32 {
    unsafe { want_registry_plainly(routine, context, cookie) }
}

pub(super) unsafe extern "win64" fn unwant_registry(cookie: u64) -> u32 {
    let is_it = |wish: &Wish| wish.kind == Kind::Registry && wish.cookie == cookie;
    remove(is_it).map_or(INVALID_PARAMETER, |()| SUCCESS)
}

fn text([letters, len]: [u64; 2]) -> UnicodeString {
    UnicodeString {
        len: len as u16,
        room: len as u16 + 2,
        letters: letters as *mut u16,
    }
}

struct Held<T>(NonNull<T>);

impl<T> Drop for Held<T> {
    fn drop(&mut self) {
        unsafe { object::dereference(self.0.cast()) };
    }
}

#[repr(C)]
struct Creation {
    len: usize,
    flags: u64,
    parent: u64,
    creator: ClientId,
    file: *mut u8,
    image: *const UnicodeString,
    command_line: *const UnicodeString,
    status: u32,
}

unsafe fn process_begins(notice: &Notice) -> u64 {
    type Plain = unsafe extern "win64" fn(u64, u64, u8);
    type Detailed = unsafe extern "win64" fn(*mut Process, u64, *mut Creation);
    const HAS_NAME: u64 = 1;
    let [id, parent, ..] = notice.subject;
    let (image, command_line) = (text(notice.texts[0]), text(notice.texts[1]));
    unsafe {
        let Ok(process) = process::find(id).map(Held) else {
            return SUCCESS.into();
        };
        let wants_details = wishes(|kind| kind == Kind::ProcessDetailed)
            .next()
            .is_some();
        let file = wants_details
            .then(|| io::file_of_path(&image).ok())
            .flatten();
        let mut creation = Creation {
            len: size_of::<Creation>(),
            flags: HAS_NAME,
            parent,
            creator: ClientId {
                process: notice.process,
                thread: notice.thread,
            },
            file: file.map_or(ptr::null_mut(), NonNull::as_ptr),
            image: &raw const image,
            command_line: &raw const command_line,
            status: SUCCESS,
        };
        for wish in wishes(|kind| matches!(kind, Kind::Process | Kind::ProcessDetailed)) {
            if wish.kind == Kind::Process {
                let routine: Plain = transmute(wish.routine);
                routine(parent, id, 1);
            } else {
                let routine: Detailed = transmute(wish.routine);
                routine(process.0.as_ptr(), id, &raw mut creation);
            }
        }
        if let Some(file) = file {
            object::dereference(file);
        }
        creation.status.into()
    }
}

unsafe fn process_ends(notice: &Notice) {
    type Plain = unsafe extern "win64" fn(u64, u64, u8);
    type Detailed = unsafe extern "win64" fn(*mut Process, u64, *mut Creation);
    let [id, status, ..] = notice.subject;
    let is_wanted = |kind| matches!(kind, Kind::Process | Kind::ProcessDetailed);
    let known = process::known(id).map(Held);
    let found = known.or_else(|| {
        wishes(is_wanted).next()?;
        process::find(id).ok().map(Held)
    });
    let Some(process) = found else {
        return;
    };
    unsafe {
        process::note_ending(process.0, status as u32);
        let this = process.0.as_ptr();
        for wish in wishes(is_wanted) {
            if wish.kind == Kind::Process {
                let routine: Plain = transmute(wish.routine);
                routine((*this).parent, id, 0);
            } else {
                let routine: Detailed = transmute(wish.routine);
                routine(this, id, ptr::null_mut());
            }
        }
        process::note_ended(process.0);
    }
}

unsafe fn thread_changes(notice: &Notice, begins: bool) {
    type Routine = unsafe extern "win64" fn(u64, u64, u8);
    let [process, thread, status, ..] = notice.subject;
    for wish in wishes(|kind| kind == Kind::Thread) {
        let routine: Routine = unsafe { transmute(wish.routine) };
        unsafe { routine(process, thread, begins.into()) };
    }
    if !begins {
        unsafe { client::end(thread, status as u32) };
    }
}

#[repr(C)]
struct ImageInformation {
    len: usize,
    properties: u32,
    base: u64,
    selector: u32,
    size: u64,
    section: u32,
    file: *mut u8,
}

const _: () = assert!(size_of::<ImageInformation>() == 0x38);

unsafe fn image_mapped(notice: &Notice) {
    type Routine = unsafe extern "win64" fn(*const UnicodeString, u64, *const u64);
    const IS_64_BIT: u32 = 3;
    const IS_EXTENDED: u32 = 1 << 10;
    let [id, base, size, ..] = notice.subject;
    let path = text(notice.texts[0]);
    unsafe {
        let file = io::file_of_path(&path).ok();
        let information = ImageInformation {
            len: size_of::<ImageInformation>(),
            properties: IS_64_BIT | IS_EXTENDED,
            base,
            selector: 0,
            size,
            section: 0,
            file: file.map_or(ptr::null_mut(), NonNull::as_ptr),
        };
        for wish in wishes(|kind| kind == Kind::Image) {
            let routine: Routine = transmute(wish.routine);
            let information = (&raw const information).cast::<u64>().add(1);
            routine(&raw const path, id, information);
        }
        if let Some(file) = file {
            object::dereference(file);
        }
    }
}

#[repr(C)]
struct HandleParameters {
    access: u32,
    original: u32,
    from: *mut u8,
    to: *mut u8,
}

#[repr(C)]
struct BeforeHandle {
    operation: u32,
    flags: u32,
    object: *mut u8,
    kind: *const Type,
    context: u64,
    parameters: *mut HandleParameters,
}

#[repr(C)]
struct AfterHandle {
    operation: u32,
    flags: u32,
    object: *mut u8,
    kind: *const Type,
    context: u64,
    status: u32,
    parameters: *const u32,
}

unsafe fn subject_of(is_thread: bool, id: u64) -> Option<Held<u8>> {
    let found = if is_thread {
        process::find_thread(id).map(NonNull::cast)
    } else {
        process::find(id).map(NonNull::cast)
    };
    found.ok().map(Held)
}

unsafe fn handle_changes(notice: &Notice, is_made: bool) -> u64 {
    type Before = unsafe extern "win64" fn(u64, *mut BeforeHandle) -> u32;
    type After = unsafe extern "win64" fn(u64, *mut AfterHandle);
    let [operation, is_thread, id, access, from, to] = notice.subject;
    let is_thread = is_thread != 0;
    unsafe {
        let Some(subject) = subject_of(is_thread, id) else {
            return access;
        };
        let object = subject.0.as_ptr();
        let kind = object::type_of(subject.0);
        let which = if is_thread { IS_FOR_THREADS } else { 0 };
        let wants = move |wish: &Wish| {
            wish.more[1] & IS_FOR_THREADS == which && wish.more[1] & operation != 0
        };
        let wanted = wishes(|kind| kind == Kind::Handles).filter(wants);
        if is_made {
            let granted = access as u32;
            for wish in wanted.rev().filter(|wish| wish.more[0] != 0) {
                let mut after = AfterHandle {
                    operation: operation as u32,
                    flags: 0,
                    object,
                    kind,
                    context: 0,
                    status: from as u32,
                    parameters: &raw const granted,
                };
                let routine: After = transmute(wish.more[0]);
                routine(wish.more[2], &raw mut after);
            }
            return access;
        }
        let owners = [from, to].map(|id| process::find(id).ok().map(Held));
        let owner = |index: usize| {
            let held = owners[index].as_ref();
            held.map_or(ptr::null_mut(), |held| held.0.cast().as_ptr())
        };
        let mut parameters = HandleParameters {
            access: access as u32,
            original: access as u32,
            from: owner(0),
            to: owner(1),
        };
        for wish in wanted.filter(|wish| wish.routine != 0) {
            let mut before = BeforeHandle {
                operation: operation as u32,
                flags: 0,
                object,
                kind,
                context: 0,
                parameters: &raw mut parameters,
            };
            let routine: Before = transmute(wish.routine);
            routine(wish.more[2], &raw mut before);
        }
        (parameters.access & parameters.original).into()
    }
}

unsafe fn registry_asked(notice: &Notice) -> u64 {
    type Routine = unsafe extern "win64" fn(u64, u64, *mut u64) -> u32;
    const CALLBACK_BYPASS: u32 = 0xc000_0503;
    let [class, kind, len, ..] = notice.subject;
    let (path, name) = (text(notice.texts[0]), text(notice.texts[1]));
    unsafe {
        let Some(key) = foreign::key_of(&path).map(Held) else {
            return SUCCESS.into();
        };
        let object = key.0.as_ptr() as u64;
        let named = &raw const name as u64;
        let mut words = [0_u64; 16];
        let given: &[u64] = match class {
            registry_deed::SET_VALUE => &[object, named, kind << 32, notice.data, len],
            registry_deed::DELETE_VALUE | registry_deed::RENAME_KEY => &[object, named],
            registry_deed::QUERY_VALUE => &[object, named, kind, 0, len],
            registry_deed::ENUMERATE_KEY | registry_deed::ENUMERATE_VALUE => {
                &[object, kind, 0, len]
            }
            registry_deed::CREATE_KEY | registry_deed::OPEN_KEY => {
                &[named, object, 0, 0, 0, 0, 0, len]
            }
            registry_deed::DELETE_KEY | registry_deed::QUERY_KEY => &[object, kind],
            _ => &[object],
        };
        words[..given.len()].copy_from_slice(given);
        for wish in wishes(|kind| kind == Kind::Registry) {
            let routine: Routine = transmute(wish.routine);
            let status = routine(wish.context, class, words.as_mut_ptr());
            if status == CALLBACK_BYPASS {
                return SUCCESS.into();
            }
            if io::is_error(status) {
                return status.into();
            }
        }
    }
    SUCCESS.into()
}

unsafe fn file_asked(notice: &Notice) -> u64 {
    let [access, sharing, options, attributes, ..] = notice.subject;
    let opening = FileOpening {
        access: access as u32,
        sharing: sharing as u16,
        options: options as u32,
        attributes: attributes as u16,
    };
    let path = text(notice.texts[0]);
    unsafe { io::ask_filters(&path, &opening) }.unwrap_or_else(u64::from)
}

unsafe fn file_used(notice: &Notice) -> u64 {
    let [file, major, len, class, offset, buffer] = notice.subject;
    let deed = FileDeed {
        major,
        len,
        class,
        offset,
        buffer,
        data: notice.data,
    };
    unsafe { io::ask_about_deed(file, &deed) }.into()
}

pub(crate) unsafe fn tell(notice: &Notice) -> u64 {
    let _calls = Calls::begin();
    unsafe {
        match NoticeKind::of(notice.kind) {
            Some(NoticeKind::ProcessBegins) => return process_begins(notice),
            Some(NoticeKind::ProcessEnds) => process_ends(notice),
            Some(NoticeKind::ThreadBegins) => thread_changes(notice, true),
            Some(NoticeKind::ThreadEnds) => thread_changes(notice, false),
            Some(NoticeKind::ImageMapped) => image_mapped(notice),
            Some(NoticeKind::HandleAsked) => return handle_changes(notice, false),
            Some(NoticeKind::HandleMade) => return handle_changes(notice, true),
            Some(NoticeKind::Registry) => return registry_asked(notice),
            Some(NoticeKind::FileAsked) => return file_asked(notice),
            Some(NoticeKind::SystemEnds) => alarms::tell_of_end(),
            Some(NoticeKind::PowerChanged) => power::tell_of_change(),
            Some(NoticeKind::FileUsed) => return file_used(notice),
            Some(NoticeKind::FileClosed) => io::close_watched(notice.subject[0]),
            None => {}
        }
    }
    SUCCESS.into()
}

pub(super) unsafe extern "win64" fn key_name(
    _cookie: *const u64,
    object: NonNull<u8>,
    id: *mut u64,
    name: *mut *mut UnicodeString,
    _flags: u32,
) -> u32 {
    unsafe {
        if !object::is(object, &object::KEY) {
            return INVALID_PARAMETER;
        }
        if let Some(id) = id.as_mut() {
            *id = object.as_ptr() as u64;
        }
        if let Some(name) = name.as_mut() {
            *name = foreign::name_place(object);
        }
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn keep_name(_name: *const UnicodeString) {}

pub(super) unsafe extern "win64" fn key_name_as_is(
    cookie: *const u64,
    object: NonNull<u8>,
    id: *mut u64,
    name: *mut *mut UnicodeString,
) -> u32 {
    unsafe { key_name(cookie, object, id, name, 0) }
}
